//! Headless wgpu slice renderer.

use wgpu::util::DeviceExt;

use vb_core::{Affine, BRICK_VOXELS, BrickCoord, BrickGrid, LabelSource, Volume};

use crate::image::Image;
use crate::shade::Params;
use crate::view::View;

#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    #[error("no GPU adapter available: {0}")]
    NoAdapter(String),
    #[error("device request failed: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("readback failed: {0}")]
    Readback(String),
    #[error(
        "volume too large for one storage buffer ({bytes} bytes > {limit}); brick streaming is not implemented yet"
    )]
    TooLarge { bytes: u64, limit: u64 },
}

/// Device + queue without any window or surface.
pub struct GpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter_info: wgpu::AdapterInfo,
}

impl GpuContext {
    pub fn headless() -> Result<Self, GpuError> {
        pollster::block_on(async {
            let instance = wgpu::Instance::new(
                wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
            );
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    ..Default::default()
                })
                .await
                .map_err(|e| GpuError::NoAdapter(e.to_string()))?;
            let adapter_info = adapter.get_info();
            let limits = adapter.limits();
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("vb-render"),
                    required_limits: wgpu::Limits {
                        max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
                        max_buffer_size: limits.max_buffer_size,
                        ..wgpu::Limits::downlevel_defaults()
                    },
                    ..Default::default()
                })
                .await?;
            Ok(Self {
                device,
                queue,
                adapter_info,
            })
        })
    }
}

/// Renders 2D views of one intensity volume plus an optional label volume.
///
/// Volumes live in storage buffers (not 3D textures), which avoids the 2048
/// per-axis texture limit and maps directly onto the planned brick pool.
pub struct SliceRenderer {
    ctx: GpuContext,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    image: wgpu::Buffer,
    labels: Option<wgpu::Buffer>,
    dummy_labels: wgpu::Buffer,
    dims: [u32; 3],
    affine: Affine,
}

impl SliceRenderer {
    pub fn new(ctx: GpuContext, volume: &Volume<f32>) -> Result<Self, GpuError> {
        let device = &ctx.device;
        let limit = device.limits().max_storage_buffer_binding_size;
        let bytes = (volume.data.len() * 4) as u64;
        if bytes > limit {
            return Err(GpuError::TooLarge { bytes, limit });
        }
        let module = device.create_shader_module(wgpu::include_wgsl!("slice.wgsl"));
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let storage = |read_only| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("slice"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(1, storage(true)),
                entry(2, storage(true)),
                entry(3, storage(false)),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("slice"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("slice"),
            layout: Some(&pl),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let image = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("image"),
            contents: bytemuck::cast_slice(&volume.data),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let dummy_labels = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("no-labels"),
            contents: &[0; 4],
            usage: wgpu::BufferUsages::STORAGE,
        });
        Ok(Self {
            pipeline,
            layout,
            image,
            labels: None,
            dummy_labels,
            dims: volume.dims.0,
            affine: volume.affine,
            ctx,
        })
    }

    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.ctx.adapter_info
    }

    /// Upload a label volume on the same voxel grid (`None` removes it).
    ///
    /// Labels are stored on the GPU as 32³ bricks (u16, two per word), so an
    /// edit only needs [`SliceRenderer::update_label_bricks`] for the bricks
    /// it touched.
    pub fn set_labels(&mut self, labels: Option<&dyn LabelSource>) {
        self.labels = labels.map(|l| {
            assert_eq!(l.dims().0, self.dims, "labels must share the image grid");
            let grid = BrickGrid::new(l.dims());
            let mut all = vec![0u16; grid.brick_count() * BRICK_VOXELS];
            for (i, chunk) in all.chunks_exact_mut(BRICK_VOXELS).enumerate() {
                l.copy_brick(brick_coord(&grid, i), chunk);
            }
            self.ctx
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("labels"),
                    contents: bytemuck::cast_slice(&all),
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                })
        });
    }

    /// Re-upload the given bricks after an edit. No-op without labels.
    pub fn update_label_bricks(
        &self,
        labels: &dyn LabelSource,
        bricks: impl IntoIterator<Item = BrickCoord>,
    ) {
        let Some(buf) = &self.labels else { return };
        let grid = BrickGrid::new(labels.dims());
        let mut scratch = vec![0u16; BRICK_VOXELS];
        for c in bricks {
            labels.copy_brick(c, &mut scratch);
            let offset = (grid.brick_index(c) * BRICK_VOXELS * 2) as u64;
            self.ctx
                .queue
                .write_buffer(buf, offset, bytemuck::cast_slice(&scratch));
        }
    }

    pub fn render(&self, view: &View) -> Result<Image, GpuError> {
        let device = &self.ctx.device;
        let params = Params::new(view, self.dims, &self.affine, self.labels.is_some());
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("params"),
            contents: bytemuck::bytes_of(&params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let out_size = (view.width as u64 * view.height as u64 * 4).max(4);
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("out"),
            size: out_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: out_size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let labels = self.labels.as_ref().unwrap_or(&self.dummy_labels);
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("slice"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.image.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: labels.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: out.as_entire_binding(),
                },
            ],
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(view.width.div_ceil(8), view.height.div_ceil(8), 1);
        }
        enc.copy_buffer_to_buffer(&out, 0, &readback, 0, out_size);
        self.ctx.queue.submit([enc.finish()]);

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| GpuError::Readback(e.to_string()))?
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        let data = slice
            .get_mapped_range()
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        let px: &[u32] = bytemuck::cast_slice(&data);
        let n = (view.width * view.height) as usize;
        let img = Image::from_packed(view.width, view.height, &px[..n]);
        drop(data);
        readback.unmap();
        Ok(img)
    }
}

fn brick_coord(grid: &BrickGrid, i: usize) -> BrickCoord {
    let [gx, gy, _] = grid.bricks.map(|b| b as usize);
    BrickCoord([
        (i % gx) as u32,
        ((i / gx) % gy) as u32,
        (i / (gx * gy)) as u32,
    ])
}
