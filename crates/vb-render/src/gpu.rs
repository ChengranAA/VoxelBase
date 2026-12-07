//! Headless wgpu slice renderer over a streamed brick pool.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;
use std::time::{Duration, Instant};

use wgpu::util::DeviceExt;

use vb_core::{
    Affine, BRICK_SIZE, BRICK_VOXELS, BrickCoord, BrickGrid, BrickSource, Dims, Encoding,
    LabelSource,
    level_dims,
};

use crate::image::Image;
use crate::shade::{MAX_LEVELS, Params};
use crate::streamer::{Arrival, BrickKey, Streamer};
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

/// Page-table entry of a brick known to be all zero: it takes no slot and
/// the shader reads it as 0.
const EMPTY: u32 = u32::MAX;

/// Bytes one staging buffer carries (64 `f32` bricks, 128 of 16 bits),
/// and how many staging buffers there may be at once (32 MiB): uploads go
/// through buffers the CPU writes directly (on several threads), copied
/// into the pool on the GPU, at a fraction of the cost of one
/// `write_buffer` per brick. A buffer comes back as soon as its copy is
/// done, often within the same frame.
const STAGE_BYTES: usize = 8 << 20;
const MAX_STAGES: usize = 4;

/// Staging buffers: mapped and ready to fill, or on their way back
/// (copied out on the GPU, being mapped again).
#[derive(Default)]
struct Stages {
    ready: Vec<wgpu::Buffer>,
    busy: Vec<(wgpu::Buffer, Arc<AtomicBool>)>,
}

/// What a frame's views need, in the order to fetch it.
#[derive(Default)]
struct Plan {
    /// The geometry it was made for (sizes, centres, axes, zoom, colormap).
    for_views: Vec<[f64; 14]>,
    order: Vec<BrickKey>,
    set: HashSet<BrickKey>,
}

fn geometry(v: &View) -> [f64; 14] {
    let c = v.crosshair.unwrap_or(v.center);
    [
        v.width as f64,
        v.height as f64,
        v.center[0],
        v.center[1],
        v.center[2],
        v.u[0],
        v.u[1],
        v.u[2],
        v.v[0],
        v.v[1],
        v.v[2],
        v.mm_per_pixel,
        if v.colormap == crate::Colormap::Rgb { 1.0 } else { 0.0 },
        // The focus moves the order, not the set: kept coarse.
        (c[0] + c[1] + c[2]).round(),
    ]
}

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
    /// The source's raw brick type and scaling, as the pool keeps them.
    encoding: Encoding,
    /// Bytes of one pool slot (one raw brick).
    brick_bytes: usize,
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
    backlog: Vec<Arrival>,
    plan: Plan,
    stages: Stages,
    stage_count: usize,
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
        let encoding = source.encoding();
        let brick_bytes = encoding.ty.brick_bytes() as u64;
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
            encoding,
            brick_bytes: brick_bytes as usize,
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
            plan: Plan::default(),
            stages: Stages::default(),
            stage_count: 0,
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
            match r.source.raw_brick(key.0, key.1) {
                Some(data) => {
                    r.upload(key, &data, &mut victims);
                }
                None => {
                    r.resident.insert(key, EMPTY);
                    r.write_page(key, EMPTY);
                }
            }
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
        self.level_at(view, self.bias)
    }

    fn level_at(&self, view: &View, bias: u32) -> u32 {
        // Packed colours do not average: always the finest level.
        if view.colormap == crate::Colormap::Rgb {
            return 0;
        }
        (self.zoom_level(view) + bias).min(self.level_count() - 1)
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
        .with_encoding(self.encoding)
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
        self.needed(view, level).into_keys().collect()
    }

    /// [`SliceRenderer::needed_bricks`], each with its squared distance in
    /// pixels from the view's crosshair (or centre): what to fetch first.
    fn needed(&self, view: &View, level: u32) -> HashMap<BrickCoord, f32> {
        needed_with(&self.params(view, level), view, level)
    }

    /// Every brick `views` want at `bias` levels coarser than their zoom,
    /// in fetch order, nearest the crosshair first. With `guards`, first
    /// the two levels above each view's (a quarter and a sixteenth as many
    /// bricks, and as the crosshair moves they change half and a quarter
    /// as often), so a slice never waits long with only the coarsest level
    /// to show.
    fn plan_at(&self, views: &[View], bias: u32, guards: bool) -> Vec<BrickKey> {
        let top = self.level_count() - 1;
        let jobs: Vec<(usize, u32, u32)> = views
            .iter()
            .enumerate()
            .flat_map(|(i, v)| {
                let l = self.level_at(v, bias);
                let mut levels = vec![(0, (l + 2).min(top)), (1, (l + 1).min(top)), (2, l)];
                levels.retain(|&(r, k)| (k < top || l == top) && (guards || r == 2));
                levels.dedup_by_key(|x| x.1);
                levels.into_iter().map(move |(rank, k)| (i, rank, k))
            })
            .collect();
        let jobs: Vec<(Params, usize, u32, u32)> = jobs
            .into_iter()
            .map(|(i, rank, l)| (self.params(&views[i], l), i, rank, l))
            .collect();
        let mut all: Vec<(u32, f32, BrickKey)> = jobs
            .par_iter()
            .flat_map_iter(|(p, i, rank, l)| {
                let (rank, l) = (*rank, *l);
                needed_with(p, &views[*i], l)
                    .into_iter()
                    .map(move |(c, d)| (rank, d, (l, c)))
            })
            .collect();
        all.sort_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap());
        let mut seen = HashSet::with_capacity(all.len());
        all.into_iter()
            .map(|x| x.2)
            .filter(|k| seen.insert(*k))
            .collect()
    }

    /// Plan for `views` (kept while they do not move). The bias goes up
    /// as soon as the views would not fit in the pool, but down only with
    /// a little room to spare, so views at the edge of fitting do not flip
    /// between two levels and reload everything each time. The guard
    /// levels come along when they fit too. Returns whether the plan
    /// changed.
    fn replan(&mut self, views: &[View]) -> bool {
        let geo: Vec<[f64; 14]> = views.iter().map(geometry).collect();
        if geo == self.plan.for_views {
            return false;
        }
        let room = self.slots.len() - self.pinned.len();
        let max_bias = self.level_count() - 1;
        let mut b = self.bias.min(max_bias);
        let mut order = self.plan_at(views, b, false);
        while order.len() > room && b < max_bias {
            b += 1;
            order = self.plan_at(views, b, false);
        }
        while b > 0 && order.len() * 3 < room {
            let finer = self.plan_at(views, b - 1, false);
            if finer.len() > room - room / 16 {
                break;
            }
            b -= 1;
            order = finer;
        }
        let guarded = self.plan_at(views, b, true);
        if guarded.len() <= room {
            order = guarded;
        }
        self.bias = b;
        self.plan = Plan {
            for_views: geo,
            set: order.iter().copied().collect(),
            order,
        };
        true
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
        // Staging buffers whose copies are done come back mapped.
        let _ = self.ctx.device.poll(wgpu::PollType::Poll);
        self.reclaim_stages();
        let mut ask = self.replan(views);
        for k in &self.plan.order {
            if let Some(&s) = self.resident.get(k)
                && s != EMPTY
            {
                self.slots[s as usize].last_used = self.frame;
            }
        }
        let mut uploaded = 0;
        let deadline = wait.map(|d| Instant::now() + d);
        // Without waiting, uploads stop after a few milliseconds so a burst
        // of arrivals does not hold up the frame; the rest go next frame.
        let budget = wait.is_none().then(|| Instant::now() + UPLOAD_BUDGET);
        let mut first = true;
        loop {
            let arrived = match deadline {
                Some(t) if !first => {
                    let left = t.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        Vec::new()
                    } else {
                        self.streamer.wait(left.min(Duration::from_millis(50)))
                    }
                }
                _ => self.streamer.poll(),
            };
            first = false;
            let _ = self.ctx.device.poll(wgpu::PollType::Poll);
            self.reclaim_stages();
            let mut arrived: Vec<Arrival> = std::mem::take(&mut self.backlog)
                .into_iter()
                .chain(arrived)
                .collect();
            // What the views want now before anything they wanted before.
            arrived.sort_by_key(|(k, _)| !self.plan.set.contains(k));
            uploaded += self.take(arrived, budget);
            let missing: Vec<BrickKey> = {
                let queued: HashSet<BrickKey> = self.backlog.iter().map(|a| a.0).collect();
                self.plan
                    .order
                    .iter()
                    .copied()
                    .filter(|k| !self.resident.contains_key(k) && !queued.contains(k))
                    .collect()
            };
            // The loader keeps its queue while the views stand still; it is
            // replaced when they move (or topped up when it ran dry).
            if ask || (!missing.is_empty() && !self.streamer.busy()) {
                self.streamer.request(missing.iter().copied());
                ask = false;
            }
            let still = missing.len() + self.backlog.len();
            let timed_out = deadline.is_none_or(|t| Instant::now() >= t);
            if still == 0 || timed_out {
                self.flush_pages();
                let still = self
                    .plan
                    .order
                    .iter()
                    .filter(|k| !self.resident.contains_key(k))
                    .count();
                return Residency {
                    missing: still,
                    uploaded,
                };
            }
        }
    }

    /// Put arrived bricks on the GPU until `budget` (if any) runs out; the
    /// rest wait in the backlog, unless the views no longer want them.
    /// Returns how many went up.
    fn take(&mut self, arrived: Vec<Arrival>, budget: Option<Instant>) -> usize {
        let mut victims: Option<Vec<usize>> = None;
        let mut uploaded = 0;
        let mut it = arrived.into_iter().peekable();
        while it.peek().is_some() {
            let over = budget.is_some_and(|t| Instant::now() >= t);
            let buf = if over { None } else { self.next_stage(budget.is_none()) };
            let Some(buf) = buf else {
                // Out of time or staging room: keep what is still wanted.
                let set = &self.plan.set;
                self.backlog.extend(it.filter(|(k, _)| set.contains(k)));
                break;
            };
            let per_stage = STAGE_BYTES / self.brick_bytes;
            let mut batch: Vec<(Arc<[u8]>, usize)> = Vec::with_capacity(per_stage);
            let mut full = false;
            while batch.len() < per_stage {
                let Some((key, data)) = it.next() else { break };
                if self.resident.contains_key(&key) {
                    continue;
                }
                let Some(data) = data else {
                    self.resident.insert(key, EMPTY);
                    self.write_page(key, EMPTY);
                    continue;
                };
                let victims = victims.get_or_insert_with(|| self.victims());
                let Some(slot) = victims.pop() else {
                    full = true; // every slot holds something this frame needs
                    break;
                };
                self.assign(key, slot);
                if !self.plan.set.contains(&key) {
                    // Stale arrival: keep it, but let wanted bricks evict it.
                    self.slots[slot].last_used = self.frame - 1;
                }
                batch.push((data, slot));
            }
            uploaded += batch.len();
            self.submit_stage(buf, &batch);
            if full {
                break;
            }
        }
        uploaded
    }

    /// A staging buffer to fill: one returned, one new while there are
    /// fewer than [`MAX_STAGES`], or one whose copy finishes now (waiting
    /// for it if `block`).
    fn next_stage(&mut self, block: bool) -> Option<wgpu::Buffer> {
        if let Some(b) = self.stage() {
            return Some(b);
        }
        let _ = self.ctx.device.poll(wgpu::PollType::Poll);
        self.reclaim_stages();
        if let Some(b) = self.stage() {
            return Some(b);
        }
        if block {
            let _ = self.ctx.device.poll(wgpu::PollType::wait_indefinitely());
            self.reclaim_stages();
        }
        self.stage()
    }

    /// A mapped staging buffer: a returned one, or a new one while there
    /// are fewer than [`MAX_STAGES`].
    fn stage(&mut self) -> Option<wgpu::Buffer> {
        if let Some(b) = self.stages.ready.pop() {
            return Some(b);
        }
        if self.stage_count >= MAX_STAGES {
            return None;
        }
        self.stage_count += 1;
        Some(self.ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("brick staging"),
            size: STAGE_BYTES as u64,
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        }))
    }

    /// Write `batch` (brick, slot) into staging buffer `buf` (on several
    /// threads), copy each to its slot on the GPU, then map `buf` again.
    fn submit_stage(&mut self, buf: wgpu::Buffer, batch: &[(Arc<[u8]>, usize)]) {
        let bb = self.brick_bytes;
        if !batch.is_empty() {
            let mut view = buf
                .slice(..(batch.len() * bb) as u64)
                .get_mapped_range_mut()
                .expect("staging buffer is mapped");
            // The address, as a number: the mapping outlives the copies.
            let base = view.slice(..).as_raw_element_ptr().as_ptr() as usize;
            batch.par_iter().enumerate().for_each(|(j, (data, _))| {
                let src: &[u8] = data;
                assert_eq!(src.len(), bb, "raw brick of the wrong size");
                // SAFETY: `view` maps `batch.len() * bb` bytes and is alive
                // until after this loop; each brick writes its own `bb`.
                unsafe {
                    std::ptr::copy_nonoverlapping(src.as_ptr(), (base + j * bb) as *mut u8, bb)
                };
            });
            drop(view);
        }
        buf.unmap();
        if !batch.is_empty() {
            let mut enc = self.ctx.device.create_command_encoder(&Default::default());
            for (j, (_, slot)) in batch.iter().enumerate() {
                enc.copy_buffer_to_buffer(
                    &buf,
                    (j * bb) as u64,
                    &self.pool,
                    (slot * bb) as u64,
                    bb as u64,
                );
            }
            self.ctx.queue.submit([enc.finish()]);
        }
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        buf.slice(..).map_async(wgpu::MapMode::Write, move |r| {
            flag.store(r.is_ok(), Ordering::Release);
        });
        self.stages.busy.push((buf, done));
    }

    fn reclaim_stages(&mut self) {
        let (done, busy): (Vec<_>, Vec<_>) = std::mem::take(&mut self.stages.busy)
            .into_iter()
            .partition(|(_, d)| d.load(Ordering::Acquire));
        self.stages.busy = busy;
        self.stages.ready.extend(done.into_iter().map(|(b, _)| b));
    }

    /// Record that slot `i` now holds `key` (evicting what it held).
    fn assign(&mut self, key: BrickKey, i: usize) {
        if let Some(old) = self.slots[i].key.take() {
            self.resident.remove(&old);
            self.write_page(old, 0);
        }
        self.slots[i] = Slot {
            key: Some(key),
            last_used: self.frame,
        };
        self.resident.insert(key, i as u32);
        self.write_page(key, i as u32 + 1);
    }

    /// Put a brick in the best of `victims` (from [`SliceRenderer::victims`])
    /// directly (used once, for the pinned coarsest level). Returns false
    /// if every slot is in use.
    fn upload(&mut self, key: BrickKey, data: &[u8], victims: &mut Vec<usize>) -> bool {
        let Some(i) = victims.pop() else { return false };
        assert_eq!(data.len(), self.brick_bytes, "raw brick of the wrong size");
        self.ctx
            .queue
            .write_buffer(&self.pool, (i * self.brick_bytes) as u64, data);
        self.assign(key, i);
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
                pool.flush(&self.ctx);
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
        pool.flush(&self.ctx);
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

/// [`SliceRenderer::needed_bricks`] with the pixels' squared distance from
/// the crosshair, given the view's [`Params`] at `level`.
fn needed_with(p: &Params, view: &View, level: u32) -> HashMap<BrickCoord, f32> {
    let (fx, fy) = match view.crosshair {
        Some(c) => {
            let (x, y) = view.world_to_pixel(c);
            (x as f32, y as f32)
        }
        None => (view.width as f32 / 2.0, view.height as f32 / 2.0),
    };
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
    // Distance from the focus to [lo, hi].
    let off = |f: f32, lo: u32, hi: u32| (lo as f32 - f).max(f - hi as f32).max(0.0);
    let mut out: HashMap<BrickCoord, f32> = HashMap::new();
    let mut y = 0;
    while y < view.height {
        let runs = row(y);
        let y1 = gallop(y, view.height, &|j| row(j) == runs);
        let dy = off(fy, y, y1);
        for (i, (x0, k)) in runs.iter().enumerate() {
            let Some(b) = k.1 else { continue };
            let x1 = runs.get(i + 1).map_or(view.width, |r| r.0) - 1;
            let dx = off(fx, *x0, x1);
            let d = dx * dx + dy * dy;
            out.entry(b).and_modify(|e| *e = e.min(d)).or_insert(d);
        }
        y = y1 + 1;
    }
    out
}

/// Sparse GPU pool of label bricks (u16, two per word) with a page table
/// over the level-0 brick grid (0 = no labels in that brick).
struct LabelPool {
    buffer: wgpu::Buffer,
    page: wgpu::Buffer,
    /// The page table as on the GPU; changed entries go up as one range.
    page_cpu: Vec<u32>,
    page_dirty: Option<(usize, usize)>,
    /// Bricks written since the last flush, back to back, and the slot
    /// each goes to: one staging buffer for all of them. A write_buffer
    /// a brick made hundreds of buffers per stroke, and Metal took a
    /// third of a second to submit them (a large stroke on a large image).
    staged: Vec<u16>,
    staged_slots: Vec<u32>,
    slots: u32,
    used: HashMap<usize, u32>,
    free: Vec<u32>,
    grid: BrickGrid,
}

/// Flush the staged bricks once they reach this many bytes.
const LABEL_STAGE_BYTES: usize = 64 << 20;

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
            page_cpu: vec![0u32; grid.brick_count().max(1)],
            page_dirty: None,
            staged: Vec::new(),
            staged_slots: Vec::new(),
            slots,
            used: HashMap::new(),
            free: (0..slots).rev().collect(),
            grid,
        }
    }

    fn set_page(&mut self, idx: usize, value: u32) {
        self.page_cpu[idx] = value;
        self.page_dirty = Some(match self.page_dirty {
            Some((lo, hi)) => (lo.min(idx), hi.max(idx + 1)),
            None => (idx, idx + 1),
        });
    }

    /// Send what [`LabelPool::write`] staged: the bricks in one buffer and
    /// one submission, the page table as one range.
    fn flush(&mut self, ctx: &GpuContext) {
        if !self.staged_slots.is_empty() {
            let staging = ctx.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("label bricks staged"),
                contents: bytemuck::cast_slice(&self.staged),
                usage: wgpu::BufferUsages::COPY_SRC,
            });
            let mut enc = ctx.device.create_command_encoder(&Default::default());
            for (k, &slot) in self.staged_slots.iter().enumerate() {
                enc.copy_buffer_to_buffer(
                    &staging,
                    k as u64 * LABEL_BRICK_BYTES,
                    &self.buffer,
                    slot as u64 * LABEL_BRICK_BYTES,
                    LABEL_BRICK_BYTES,
                );
            }
            ctx.queue.submit([enc.finish()]);
            self.staged.clear();
            self.staged_slots.clear();
        }
        if let Some((lo, hi)) = self.page_dirty.take() {
            ctx.queue
                .write_buffer(&self.page, (lo * 4) as u64, bytemuck::cast_slice(&self.page_cpu[lo..hi]));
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

    /// Stage brick `c` (sent by [`LabelPool::flush`]).
    fn write(&mut self, ctx: &GpuContext, c: BrickCoord, data: &[u16]) -> Result<(), GpuError> {
        let idx = self.grid.brick_index(c);
        let empty = data.iter().all(|&l| l == 0);
        match (self.used.get(&idx).copied(), empty) {
            (None, true) => {}
            (Some(slot), true) => {
                self.used.remove(&idx);
                self.free.push(slot);
                self.set_page(idx, 0);
            }
            (existing, false) => {
                let slot = match existing {
                    Some(s) => s,
                    None => {
                        if self.free.is_empty() {
                            // Grow copies the pool as it is on the GPU:
                            // what is staged goes first.
                            self.flush(ctx);
                            self.grow(ctx)?;
                        }
                        let s = self.free.pop().expect("grown");
                        self.used.insert(idx, s);
                        self.set_page(idx, s + 1);
                        s
                    }
                };
                self.staged.extend_from_slice(data);
                self.staged_slots.push(slot);
                if self.staged.len() * 2 >= LABEL_STAGE_BYTES {
                    self.flush(ctx);
                }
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
