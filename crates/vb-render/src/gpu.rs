//! Headless wgpu slice renderer over a streamed brick pool.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use wgpu::util::DeviceExt;

use vb_core::{
    Affine, BRICK_SIZE, BRICK_VOXELS, BrickCoord, BrickGrid, BrickSource, Dims, LabelSource,
    level_dims,
};

use crate::image::Image;
use crate::shade::{MAX_LEVELS, Params};
use crate::streamer::{BrickKey, Streamer};
use crate::view::View;

#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    #[error("no GPU adapter available: {0}")]
    NoAdapter(String),
    #[error("device request failed: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("readback failed: {0}")]
    Readback(String),
    #[error("pyramid has {0} levels; at most {MAX_LEVELS} are supported")]
    TooManyLevels(u32),
    #[error("label volume needs {bytes} bytes, more than one storage buffer allows ({limit})")]
    LabelsTooLarge { bytes: u64, limit: u64 },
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
                        max_storage_buffers_per_shader_stage: 6,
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

/// Default GPU memory for resident bricks.
pub const DEFAULT_POOL_BYTES: u64 = 512 << 20;

/// Time [`SliceRenderer::prepare`] spends uploading bricks in a frame when
/// it does not wait.
const UPLOAD_BUDGET: Duration = Duration::from_millis(4);

/// Result of [`SliceRenderer::prepare`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Residency {
    /// Bricks the current views want that are not on the GPU yet.
    pub missing: usize,
    /// Bricks uploaded during this call.
    pub uploaded: usize,
}

impl Residency {
    pub fn complete(&self) -> bool {
        self.missing == 0
    }
}

struct Slot {
    key: Option<BrickKey>,
    last_used: u64,
}

/// Renders 2D views of a multiresolution volume (any [`BrickSource`]) plus
/// an optional label volume.
///
/// Only the bricks the current views need live on the GPU, in a fixed-size
/// pool indexed by per-level page tables. A view samples its wanted level
/// (chosen from the zoom) and falls back to the finest coarser level that is
/// resident; the coarsest level is always resident, so something sensible
/// is always drawn while bricks stream in.
pub struct SliceRenderer {
    ctx: GpuContext,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    source: Arc<dyn BrickSource>,
    streamer: Streamer,
    level_dims: Vec<Dims>,
    page_offsets: Vec<u32>,
    pool: wgpu::Buffer,
    page: wgpu::Buffer,
    /// The page table as last written here, and the range of entries not
    /// yet sent to the GPU (sent once a frame, not once a brick).
    page_cpu: Vec<u32>,
    page_dirty: Option<(usize, usize)>,
    slots: Vec<Slot>,
    resident: HashMap<BrickKey, u32>,
    pinned: HashSet<BrickKey>,
    frame: u64,
    /// Levels coarser than the zoom asks for, when the views would need
    /// more bricks than the pool holds (set by [`SliceRenderer::prepare`]).
    bias: u32,
    /// Bricks that arrived after a frame's upload budget ran out.
    backlog: Vec<(BrickKey, Arc<[f32]>)>,
    labels: Option<LabelPool>,
    dummy: wgpu::Buffer,
    palette: wgpu::Buffer,
    affine: Affine,
}

impl SliceRenderer {
    /// `pool_bytes` bounds the GPU memory used for intensity bricks.
    pub fn new(
        ctx: GpuContext,
        source: Arc<dyn BrickSource>,
        pool_bytes: u64,
    ) -> Result<Self, GpuError> {
        let n_levels = source.level_count();
        if n_levels as usize > MAX_LEVELS {
            return Err(GpuError::TooManyLevels(n_levels));
        }
        let base = source.base_dims();
        let level_dims: Vec<Dims> = (0..n_levels).map(|l| level_dims(base, l)).collect();
        let mut page_offsets = Vec::new();
        let mut total = 0u32;
        for d in &level_dims {
            page_offsets.push(total);
            total += BrickGrid::new(*d).brick_count() as u32;
        }

        let device = &ctx.device;
        let brick_bytes = (BRICK_VOXELS * 4) as u64;
        let limit = device
            .limits()
            .max_storage_buffer_binding_size
            .min(device.limits().max_buffer_size);
        let coarsest = BrickGrid::new(level_dims[n_levels as usize - 1]).brick_count() as u64;
        let slots = (pool_bytes.min(limit) / brick_bytes).max(coarsest + 1);
        let pool = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("brick pool"),
            size: slots * brick_bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let page = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("page table"),
            contents: bytemuck::cast_slice(&vec![0u32; total.max(1) as usize]),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });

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
                entry(4, storage(true)),
                entry(5, storage(true)),
                entry(6, storage(true)),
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
        let dummy = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("no-labels"),
            contents: &[0; 4],
            usage: wgpu::BufferUsages::STORAGE,
        });
        let palette = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("palette"),
            contents: bytemuck::cast_slice(crate::Palette::default_ref().entries()),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });

        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8));
        let mut r = Self {
            pipeline,
            layout,
            streamer: Streamer::new(source.clone(), threads),
            affine: source.base_affine(),
            source,
            level_dims,
            page_offsets,
            pool,
            page,
            page_cpu: vec![0; total.max(1) as usize],
            page_dirty: None,
            slots: (0..slots)
                .map(|_| Slot {
                    key: None,
                    last_used: 0,
                })
                .collect(),
            resident: HashMap::new(),
            pinned: HashSet::new(),
            frame: 0,
            bias: 0,
            backlog: Vec::new(),
            labels: None,
            dummy,
            palette,
            ctx,
        };
        // Pin the coarsest level so every pixel always has a fallback.
        let top = n_levels - 1;
        let g = BrickGrid::new(r.level_dims[top as usize]);
        let mut victims = r.victims();
        for i in 0..g.brick_count() {
            let key = (top, brick_coord(&g, i));
            let data = r.source.brick(key.0, key.1);
            r.upload(key, &data, &mut victims);
            r.pinned.insert(key);
        }
        r.flush_pages();
        Ok(r)
    }

    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.ctx.adapter_info
    }

    pub fn level_count(&self) -> u32 {
        self.level_dims.len() as u32
    }

    pub fn pool_slots(&self) -> usize {
        self.slots.len()
    }

    /// Level a view samples: the coarsest whose voxels are still no larger
    /// than one screen pixel, so zoomed-out views read far fewer bricks;
    /// coarser still while the views would not fit in the pool.
    pub fn level_for(&self, view: &View) -> u32 {
        // Packed colours do not average: always the finest level.
        if view.colormap == crate::Colormap::Rgb {
            return 0;
        }
        (self.zoom_level(view) + self.bias).min(self.level_count() - 1)
    }

    /// [`SliceRenderer::level_for`] from the zoom alone.
    fn zoom_level(&self, view: &View) -> u32 {
        let voxel = self
            .affine
            .spacing()
            .iter()
            .cloned()
            .fold(f64::INFINITY, f64::min);
        let ratio = view.mm_per_pixel / voxel;
        let l = if ratio < 2.0 {
            0
        } else {
            ratio.log2().floor() as u32
        };
        l.min(self.level_count() - 1)
    }

    fn params(&self, view: &View, level: u32) -> Params {
        Params::new(
            view,
            self.level_dims[0].0,
            &self.affine,
            self.labels.is_some(),
        )
        .with_levels(&self.level_dims, level)
    }

    /// Bricks of `level` that pixels of `view` sample (exactly, using the
    /// shader's own arithmetic).
    ///
    /// Not pixel by pixel: every coordinate is an affine function of the
    /// pixel rounded down, so along a row (and down a column) a pixel's
    /// brick, and on which side of the volume it falls, changes only at a
    /// few points. Equal at two pixels means equal between them, so each
    /// row is a few runs found by galloping, and runs of equal rows are
    /// skipped the same way.
    pub fn needed_bricks(&self, view: &View, level: u32) -> BTreeSet<BrickCoord> {
        let p = self.params(view, level);
        type Key = ([i8; 3], Option<BrickCoord>);
        let key = |x: u32, y: u32| -> Key {
            let c = p.pixel_voxel(x, y);
            match p.inside(c) {
                Some(v0) => ([0; 3], Some(BrickCoord::of(p.level_voxel(c, v0, level)))),
                None => (p.side(c), None),
            }
        };
        // The last index in `from..n` where `same` still holds, given it
        // holds at `from` and is true on a prefix.
        let gallop = |from: u32, n: u32, same: &dyn Fn(u32) -> bool| -> u32 {
            let (mut lo, mut step) = (from, 1u32);
            while lo + step < n && same(lo + step) {
                lo += step;
                step *= 2;
            }
            let mut hi = (lo + step).min(n);
            while hi - lo > 1 {
                let mid = lo + (hi - lo) / 2;
                if same(mid) { lo = mid } else { hi = mid }
            }
            lo
        };
        let row = |y: u32| -> Vec<(u32, Key)> {
            let mut runs = Vec::new();
            let mut x = 0;
            while x < view.width {
                let k = key(x, y);
                runs.push((x, k));
                x = gallop(x, view.width, &|i| key(i, y) == k) + 1;
            }
            runs
        };
        let mut out = BTreeSet::new();
        let mut y = 0;
        while y < view.height {
            let runs = row(y);
            out.extend(runs.iter().filter_map(|(_, k)| k.1));
            y = gallop(y, view.height, &|j| row(j) == runs) + 1;
        }
        out
    }

    /// Slots a new brick may go to, the best last: empty ones, then those
    /// used longest ago (never pinned ones or ones this frame needs).
    fn victims(&self) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.slots.len())
            .filter(|&i| match self.slots[i].key {
                None => true,
                Some(k) => self.slots[i].last_used < self.frame && !self.pinned.contains(&k),
            })
            .collect();
        v.sort_by_key(|&i| std::cmp::Reverse((self.slots[i].key.is_some(), self.slots[i].last_used)));
        v
    }

    /// Make the bricks `views` need resident: queue missing ones on the
    /// background loader and upload whatever has arrived. With `wait`, block
    /// until everything is resident or `timeout` passes.
    pub fn prepare(&mut self, views: &[View], wait: Option<Duration>) -> Residency {
        self.frame += 1;
        // The finest levels whose bricks all fit in the pool at once (more
        // would evict each other every frame and never finish).
        let room = self.slots.len() - self.pinned.len();
        self.bias = 0;
        let wanted = loop {
            let mut wanted: Vec<BrickKey> = Vec::new();
            for v in views {
                let l = self.level_for(v);
                wanted.extend(self.needed_bricks(v, l).into_iter().map(|c| (l, c)));
            }
            let mut seen = HashSet::new();
            wanted.retain(|k| seen.insert(*k));
            let coarsest = views.iter().all(|v| self.level_for(v) + 1 >= self.level_count());
            if wanted.len() <= room || coarsest {
                break wanted;
            }
            self.bias += 1;
        };
        for k in &wanted {
            if let Some(&s) = self.resident.get(k) {
                self.slots[s as usize].last_used = self.frame;
            }
        }
        let mut uploaded = 0;
        let deadline = wait.map(|d| Instant::now() + d);
        // Without waiting, uploads stop after a few milliseconds so a burst
        // of arrivals does not hold up the frame; the rest go next frame.
        let budget = Instant::now() + UPLOAD_BUDGET;
        loop {
            let missing: Vec<BrickKey> = wanted
                .iter()
                .copied()
                .filter(|k| !self.resident.contains_key(k))
                .collect();
            self.streamer.request(missing.iter().copied());
            let arrived = match deadline {
                Some(t) if !missing.is_empty() => {
                    let left = t.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        Vec::new()
                    } else {
                        self.streamer.wait(left.min(Duration::from_millis(50)))
                    }
                }
                _ => self.streamer.poll(),
            };
            let mut arrived = std::mem::take(&mut self.backlog).into_iter().chain(arrived);
            let wanted_now: HashSet<BrickKey> = missing.iter().copied().collect();
            let mut victims = self.victims();
            while let Some((key, data)) = arrived.next() {
                if wait.is_none() && Instant::now() >= budget {
                    self.backlog.push((key, data));
                    self.backlog.extend(arrived);
                    break;
                }
                if self.resident.contains_key(&key) {
                    continue;
                }
                // Keep bricks the current views want; drop stale arrivals if the pool is tight.
                if self.upload(key, &data, &mut victims) {
                    uploaded += 1;
                    if !wanted_now.contains(&key) {
                        // Stale arrival: keep it, but let wanted bricks evict it.
                        let s = self.resident[&key];
                        self.slots[s as usize].last_used = self.frame - 1;
                    }
                }
            }
            let still = wanted
                .iter()
                .filter(|k| !self.resident.contains_key(k))
                .count();
            let timed_out = deadline.is_none_or(|t| Instant::now() >= t);
            if still == 0 || timed_out {
                if still == 0 {
                    self.streamer.request([]); // nothing left to fetch for these views
                }
                self.flush_pages();
                return Residency {
                    missing: still,
                    uploaded,
                };
            }
        }
    }

    /// Put a brick in the best of `victims` (from [`SliceRenderer::victims`]):
    /// a free or least-recently-used slot that the current frame does not
    /// need. Returns false if every slot is in use.
    fn upload(&mut self, key: BrickKey, data: &[f32], victims: &mut Vec<usize>) -> bool {
        let Some(i) = victims.pop() else { return false };
        if let Some(old) = self.slots[i].key.take() {
            self.resident.remove(&old);
            self.write_page(old, 0);
        }
        let q = &self.ctx.queue;
        q.write_buffer(
            &self.pool,
            (i * BRICK_VOXELS * 4) as u64,
            bytemuck::cast_slice(data),
        );
        self.slots[i] = Slot {
            key: Some(key),
            last_used: self.frame,
        };
        self.resident.insert(key, i as u32);
        self.write_page(key, i as u32 + 1);
        true
    }

    fn write_page(&mut self, (level, c): BrickKey, value: u32) {
        let g = BrickGrid::new(self.level_dims[level as usize]);
        let idx = self.page_offsets[level as usize] as usize + g.brick_index(c);
        self.page_cpu[idx] = value;
        self.page_dirty = Some(match self.page_dirty {
            Some((lo, hi)) => (lo.min(idx), hi.max(idx + 1)),
            None => (idx, idx + 1),
        });
    }

    /// Send the page-table entries changed since the last flush.
    fn flush_pages(&mut self) {
        if let Some((lo, hi)) = self.page_dirty.take() {
            self.ctx.queue.write_buffer(
                &self.page,
                (lo * 4) as u64,
                bytemuck::cast_slice(&self.page_cpu[lo..hi]),
            );
        }
    }

    /// Whether the background loader still has work queued.
    pub fn loading(&self) -> bool {
        self.streamer.busy()
    }

    /// Upload a label volume on the level-0 grid (`None` removes it).
    ///
    /// Labels live on the GPU as a sparse pool of 32³ u16 bricks with a page
    /// table: bricks without any label take no memory, so an empty or
    /// partial segmentation of a huge volume costs almost nothing. After an
    /// edit, [`SliceRenderer::update_label_bricks`] re-uploads only the
    /// touched bricks.
    /// Label colours (and per-label opacity / visibility).
    pub fn set_palette(&mut self, palette: &crate::Palette) {
        self.ctx
            .queue
            .write_buffer(&self.palette, 0, bytemuck::cast_slice(palette.entries()));
    }

    pub fn set_labels(&mut self, labels: Option<&dyn LabelSource>) -> Result<(), GpuError> {
        self.labels = match labels {
            None => None,
            Some(l) => {
                assert_eq!(
                    l.dims(),
                    self.level_dims[0],
                    "labels must share the image grid"
                );
                let grid = BrickGrid::new(l.dims());
                let mut pool = LabelPool::new(&self.ctx, grid);
                let mut scratch = vec![0u16; BRICK_VOXELS];
                for i in 0..grid.brick_count() {
                    let c = brick_coord(&grid, i);
                    l.copy_brick(c, &mut scratch);
                    pool.write(&self.ctx, c, &scratch)?;
                }
                Some(pool)
            }
        };
        Ok(())
    }

    /// Re-upload the given label bricks after an edit. No-op without labels.
    pub fn update_label_bricks(
        &mut self,
        labels: &dyn LabelSource,
        bricks: impl IntoIterator<Item = BrickCoord>,
    ) -> Result<(), GpuError> {
        let Some(pool) = &mut self.labels else {
            return Ok(());
        };
        let mut scratch = vec![0u16; BRICK_VOXELS];
        for c in bricks {
            labels.copy_brick(c, &mut scratch);
            pool.write(&self.ctx, c, &scratch)?;
        }
        Ok(())
    }

    /// Label bricks currently on the GPU.
    pub fn label_bricks(&self) -> usize {
        self.labels.as_ref().map_or(0, |p| p.used.len())
    }

    /// Render with whatever is resident (call [`SliceRenderer::prepare`] first).
    pub fn render(&self, view: &View) -> Result<Image, GpuError> {
        self.render_level(view, self.level_for(view))
    }

    /// Render sampling `level` (or coarser where `level` is not resident).
    pub fn render_level(&self, view: &View, level: u32) -> Result<Image, GpuError> {
        let mut enc = self.ctx.device.create_command_encoder(&Default::default());
        let readback = self.encode(&mut enc, view, level);
        self.ctx.queue.submit([enc.finish()]);
        Ok(self.read_back(&[(view, readback)])?.remove(0))
    }

    /// Render several views with one submission and one wait (each at
    /// [`SliceRenderer::level_for`]): a frame's panes cost one round trip
    /// to the GPU, not one each.
    pub fn render_views(&self, views: &[View]) -> Result<Vec<Image>, GpuError> {
        let mut enc = self.ctx.device.create_command_encoder(&Default::default());
        let reads: Vec<(&View, wgpu::Buffer)> = views
            .iter()
            .map(|v| (v, self.encode(&mut enc, v, self.level_for(v))))
            .collect();
        self.ctx.queue.submit([enc.finish()]);
        self.read_back(&reads)
    }

    /// Record `view`'s render into `enc`; returns the buffer it is read
    /// back from.
    fn encode(&self, enc: &mut wgpu::CommandEncoder, view: &View, level: u32) -> wgpu::Buffer {
        let device = &self.ctx.device;
        let params = self.params(view, level);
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
        let (lab_pool, lab_page) = match &self.labels {
            Some(p) => (&p.buffer, &p.page),
            None => (&self.dummy, &self.dummy),
        };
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
                    resource: self.pool.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: lab_pool.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: out.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.page.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: lab_page.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: self.palette.as_entire_binding(),
                },
            ],
        });
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(view.width.div_ceil(8), view.height.div_ceil(8), 1);
        }
        enc.copy_buffer_to_buffer(&out, 0, &readback, 0, out_size);
        readback
    }

    /// Wait for `reads` (submitted already) and turn them into images.
    fn read_back(&self, reads: &[(&View, wgpu::Buffer)]) -> Result<Vec<Image>, GpuError> {
        let (tx, rx) = std::sync::mpsc::channel();
        for (i, (_, readback)) in reads.iter().enumerate() {
            let tx = tx.clone();
            readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send((i, r));
            });
        }
        drop(tx);
        self.ctx
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        for (_, r) in rx.iter() {
            r.map_err(|e| GpuError::Readback(e.to_string()))?;
        }
        let mut images = Vec::with_capacity(reads.len());
        for (view, readback) in reads {
            let slice = readback.slice(..);
            let data = slice
                .get_mapped_range()
                .map_err(|e| GpuError::Readback(e.to_string()))?;
            let px: &[u32] = bytemuck::cast_slice(&data);
            let n = (view.width * view.height) as usize;
            images.push(Image::from_packed(view.width, view.height, &px[..n]));
            drop(data);
            readback.unmap();
        }
        Ok(images)
    }

}

/// Sparse GPU pool of label bricks (u16, two per word) with a page table
/// over the level-0 brick grid (0 = no labels in that brick).
struct LabelPool {
    buffer: wgpu::Buffer,
    page: wgpu::Buffer,
    slots: u32,
    used: HashMap<usize, u32>,
    free: Vec<u32>,
    grid: BrickGrid,
}

const LABEL_BRICK_BYTES: u64 = (BRICK_VOXELS * 2) as u64;

impl LabelPool {
    fn new(ctx: &GpuContext, grid: BrickGrid) -> Self {
        let slots = 64;
        Self {
            buffer: Self::alloc(ctx, slots),
            page: ctx
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("label page table"),
                    contents: bytemuck::cast_slice(&vec![0u32; grid.brick_count().max(1)]),
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                }),
            slots,
            used: HashMap::new(),
            free: (0..slots).rev().collect(),
            grid,
        }
    }

    fn alloc(ctx: &GpuContext, slots: u32) -> wgpu::Buffer {
        ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("label pool"),
            size: slots as u64 * LABEL_BRICK_BYTES,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    /// Double the pool (copying what is there), up to the binding limit.
    fn grow(&mut self, ctx: &GpuContext) -> Result<(), GpuError> {
        let limit = ctx
            .device
            .limits()
            .max_storage_buffer_binding_size
            .min(ctx.device.limits().max_buffer_size);
        let max_slots = (limit / LABEL_BRICK_BYTES) as u32;
        if self.slots >= max_slots {
            return Err(GpuError::LabelsTooLarge {
                bytes: (self.slots as u64 + 1) * LABEL_BRICK_BYTES,
                limit,
            });
        }
        let new_slots = (self.slots * 2).min(max_slots);
        let bigger = Self::alloc(ctx, new_slots);
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(
            &self.buffer,
            0,
            &bigger,
            0,
            self.slots as u64 * LABEL_BRICK_BYTES,
        );
        ctx.queue.submit([enc.finish()]);
        self.buffer = bigger;
        self.free.extend((self.slots..new_slots).rev());
        self.slots = new_slots;
        Ok(())
    }

    fn write(&mut self, ctx: &GpuContext, c: BrickCoord, data: &[u16]) -> Result<(), GpuError> {
        let idx = self.grid.brick_index(c);
        let empty = data.iter().all(|&l| l == 0);
        match (self.used.get(&idx).copied(), empty) {
            (None, true) => {}
            (Some(slot), true) => {
                self.used.remove(&idx);
                self.free.push(slot);
                ctx.queue
                    .write_buffer(&self.page, (idx * 4) as u64, bytemuck::bytes_of(&0u32));
            }
            (existing, false) => {
                let slot = match existing {
                    Some(s) => s,
                    None => {
                        if self.free.is_empty() {
                            self.grow(ctx)?;
                        }
                        let s = self.free.pop().expect("grown");
                        self.used.insert(idx, s);
                        ctx.queue.write_buffer(
                            &self.page,
                            (idx * 4) as u64,
                            bytemuck::bytes_of(&(s + 1)),
                        );
                        s
                    }
                };
                ctx.queue.write_buffer(
                    &self.buffer,
                    slot as u64 * LABEL_BRICK_BYTES,
                    bytemuck::cast_slice(data),
                );
            }
        }
        Ok(())
    }
}

pub(crate) fn brick_coord(grid: &BrickGrid, i: usize) -> BrickCoord {
    let [gx, gy, _] = grid.bricks.map(|b| b as usize);
    BrickCoord([
        (i % gx) as u32,
        ((i / gx) % gy) as u32,
        (i / (gx * gy)) as u32,
    ])
}

const _: () = assert!(BRICK_SIZE == 32);
