//! 3D frames on the graphics card (board GPU3D, HANDOFF §7.41).
//!
//! The same input and the same picture as [`crate::render_with`] and the
//! CPU ray marcher in the app, drawn off screen with wgpu and read back as
//! a [`Frame`] (the window, GPUI, composites it as an image as before):
//!
//! * meshes: vertices are pulled from storage buffers, so a fragment knows
//!   its triangle and takes the label and opacity of the nearest corner,
//!   as the CPU does. Chunks stay on the card between frames (keyed by
//!   their contents); colours are re-sent only when they change.
//! * see-through surfaces: the nearest four layers are peeled off one pass
//!   at a time and blended front to back, the CPU's definition.
//! * read back: colour, depth and label. The world point under a pixel is
//!   the pixel's ray at that depth (the camera is orthographic), so it is
//!   worked out from the depth rather than read back.
//! * MIP and GLASS ([`Gpu::raymarch`]): the grid as a storage buffer, the
//!   rays in a fragment shader.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use wgpu::util::DeviceExt;

use crate::Chunk;
use crate::draw::Cutaway;
use crate::render::{Camera, Frame, Look};

const LAYERS: usize = 4;
/// Depths at or past this are "nothing drawn" (shader `EMPTY`).
const EMPTY: f32 = 1e30;
/// Chunks kept on the card before the least recently used go.
const KEEP_BYTES: u64 = 1 << 30;

static SHARED: OnceLock<Option<Mutex<Gpu>>> = OnceLock::new();

/// The process's graphics card, opened on first use (None: there is none).
pub fn shared() -> Option<&'static Mutex<Gpu>> {
    SHARED
        .get_or_init(|| match Gpu::new() {
            Ok(g) => Some(Mutex::new(g)),
            Err(e) => {
                eprintln!("voxelbase: no graphics card for 3D, drawing on the CPU: {e}");
                None
            }
        })
        .as_ref()
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FrameU {
    right: [f32; 4],
    up: [f32; 4],
    fwd: [f32; 4],
    target: [f32; 4],
    view: [f32; 4],
    view2: [f32; 4],
    eye: [f32; 4],
    light: [f32; 4],
    half: [f32; 4],
    shade: [f32; 4],
    cut_at: [f32; 4],
    cut_away: [f32; 4],
    cut_n: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CompU {
    n: [u32; 4],
    bg: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct RayU {
    right: [f32; 4],
    up: [f32; 4],
    fwd: [f32; 4],
    target: [f32; 4],
    view: [f32; 4],
    view2: [f32; 4],
    params: [f32; 4],
    inv0: [f32; 4],
    inv1: [f32; 4],
    inv2: [f32; 4],
    dims: [u32; 4],
    cut_at: [f32; 4],
    cut_away: [f32; 4],
    cut_n: [f32; 4],
    bg: [f32; 4],
    /// GLASS colours from FROM to TO (`target.w` 1: in use).
    colors: [[f32; 4]; RAMP_STOPS],
}

/// Colours a GLASS ramp carries to the card.
pub const RAMP_STOPS: usize = 16;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Geo {
    p: [f32; 3],
    lab: u32,
    n: [f32; 3],
    pad: u32,
}

/// The ribbon's uniform (`RibU` in gpu.wgsl).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct RibU {
    flags: [u32; 4],
    sel: [u32; 4],
    off: [u32; 4],
    vd: [u32; 4],
    hd: [u32; 4],
    kd: [u32; 4],
    v: [[f32; 4]; 3],
    h: [[f32; 4]; 3],
    k: [[f32; 4]; 3],
    own: [f32; 4],
    hang: [f32; 4],
    rib: [u32; 4],
}

/// A ribbon's grids and colours on the card, and the white / pial points
/// of the chunks it was last drawn with.
struct RibbonOnCard {
    key: u64,
    data: wgpu::Buffer,
    u: RibU,
    verts_for: Option<(u64, Vec<u64>)>,
    verts: Option<wgpu::Buffer>,
    /// Per drawn chunk: its first vertex in `verts`, or `u32::MAX`.
    starts: Vec<u32>,
}

fn grid_rows(inv: &vb_core::Affine) -> [[f32; 4]; 3] {
    std::array::from_fn(|r| std::array::from_fn(|c| inv.0[r][c] as f32))
}

fn test_vec(t: &crate::ribbon::Test, w: f32) -> [f32; 4] {
    [
        t.threshold,
        if t.positive { 1.0 } else { 0.0 },
        if t.negative { 1.0 } else { 0.0 },
        w,
    ]
}

/// One chunk on the card.
struct Resident {
    geo: wgpu::Buffer,
    col: wgpu::Buffer,
    bind: wgpu::BindGroup,
    indices: u32,
    /// Distinct labels; a vertex's opacity is `labels[local]`.
    labels: Vec<u16>,
    lo: [f32; 3],
    hi: [f32; 3],
    /// Triangles whose winding agrees / disagrees with the normals.
    agree: i64,
    colors: u64,
    bytes: u64,
    used: u64,
}

/// Targets of one size.
struct Targets {
    size: (u32, u32),
    depth: wgpu::TextureView,
    layer_color: Vec<wgpu::TextureView>,
    layer_z: Vec<wgpu::TextureView>,
    layer_label: Vec<wgpu::TextureView>,
    out_color: wgpu::Texture,
    out_z: wgpu::Texture,
    out_label: wgpu::Texture,
}

/// A grid on the card (MIP / GLASS).
struct GridOnCard {
    key: u64,
    data: wgpu::Buffer,
    layer: wgpu::Buffer,
    layer_key: u64,
}

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub adapter: String,
    frame_layout: wgpu::BindGroupLayout,
    chunk_layout: wgpu::BindGroupLayout,
    comp_layout: wgpu::BindGroupLayout,
    ray_layout: wgpu::BindGroupLayout,
    /// Front faces wound counter-clockwise / clockwise.
    mesh_ccw: wgpu::RenderPipeline,
    mesh_cw: wgpu::RenderPipeline,
    comp: wgpu::RenderPipeline,
    ray: wgpu::RenderPipeline,
    chunks: HashMap<u64, Resident>,
    /// The last frame's colours version and chunks (`Look::colours`).
    last_colours: Option<(u64, Vec<u64>)>,
    /// Read-back buffers kept for the next frame of the same size.
    spare_reads: Vec<wgpu::Buffer>,
    tick: u64,
    /// `tick` when the frame being drawn began.
    frame_tick: u64,
    /// Set when wgpu reports an error: from then on the CPU draws.
    broken: std::sync::Arc<std::sync::atomic::AtomicBool>,
    targets: Option<Targets>,
    grid: Option<GridOnCard>,
    ribbon: Option<RibbonOnCard>,
}

/// The input of a MIP / GLASS frame.
pub struct Volume<'a> {
    /// Changes whenever `data` does.
    pub key: u64,
    pub dims: [u32; 3],
    /// World mm → grid voxel (rows of a 3×4 matrix).
    pub inv: [[f64; 4]; 3],
    pub data: &'a [f32],
    /// Per voxel RGB and strength (0: none); `layer_key` changes with it.
    pub layer: Option<&'a [[u8; 4]]>,
    pub layer_key: u64,
}

/// What a MIP / GLASS frame shows.
pub struct March {
    pub glass: bool,
    pub window: (f32, f32),
    /// GLASS: below `.0` clear, above `.1` at full density (FROM / TO,
    /// board I3DColorBy 04 B).
    pub ramp: (f32, f32),
    /// GLASS: colours from FROM to TO (None: the window's grey).
    pub colors: Option<[[u8; 3]; RAMP_STOPS]>,
    pub t0: f64,
    pub step: f64,
    pub steps: u32,
}

fn v4(a: [f64; 3], w: f32) -> [f32; 4] {
    [a[0] as f32, a[1] as f32, a[2] as f32, w]
}

fn cut_uniform(cut: Option<&Cutaway>) -> ([f32; 4], [f32; 4], [f32; 4]) {
    match cut {
        None => ([0.0; 4], [0.0; 4], [0.0; 4]),
        Some(Cutaway::Corner { at, away }) => (v4(*at, 1.0), v4(*away, 0.0), [0.0; 4]),
        Some(Cutaway::Half { at, away, axis }) => {
            (v4(*at, 2.0), v4(*away, (*axis).min(2) as f32), [0.0; 4])
        }
        Some(Cutaway::Plane { at, normal }) => (v4(*at, 3.0), [0.0; 4], v4(*normal, 0.0)),
        Some(Cutaway::Sphere { at, radius, keep_inside }) => (
            v4(*at, 4.0),
            [0.0, 0.0, 0.0, if *keep_inside { 1.0 } else { 0.0 }],
            [0.0, 0.0, 0.0, *radius as f32],
        ),
    }
}

/// A cheap fingerprint of a chunk: where its arrays live, how long they
/// are and a spread of their values (a chunk is replaced, not edited, so
/// new contents come with new arrays).
fn fingerprint(ch: &Chunk) -> u64 {
    let mut h = Fnv::new();
    h.u64(ch.positions.as_ptr() as u64);
    h.u64(ch.positions.len() as u64);
    h.u64(ch.indices.as_ptr() as u64);
    h.u64(ch.indices.len() as u64);
    let step = (ch.positions.len() / 64).max(1);
    for p in ch.positions.iter().step_by(step) {
        for v in p {
            h.u64(v.to_bits() as u64);
        }
    }
    let step = (ch.indices.len() / 64).max(1);
    for &i in ch.indices.iter().step_by(step) {
        h.u64(i as u64);
    }
    h.0
}

struct Fnv(u64);
impl Fnv {
    fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
    fn u64(&mut self, v: u64) {
        for b in v.to_le_bytes() {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn bytes(&mut self, b: &[u8]) {
        for &x in b {
            self.0 ^= x as u64;
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
}

fn storage(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uniform(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn texture(binding: u32, sample: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: sample,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

const COLOR_LAYER: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const Z: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
const LABEL: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;
const OUT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

fn target(f: wgpu::TextureFormat) -> Option<wgpu::ColorTargetState> {
    Some(wgpu::ColorTargetState {
        format: f,
        blend: None,
        write_mask: wgpu::ColorWrites::ALL,
    })
}

/// The shader file's common part and one of its sections.
fn source(section: &str) -> String {
    let all = include_str!("gpu.wgsl");
    let part = |name: &str| -> &str {
        let start = all.find(&format!("// @{name}\n")).unwrap_or(0);
        let rest = &all[start..];
        let end = rest[1..].find("\n// @").map_or(rest.len(), |e| e + 2);
        &rest[..end]
    };
    let header = &all[..all.find("// @common\n").unwrap_or(0)];
    format!("{header}{}\n{}", part("common"), part(section))
}

impl Gpu {
    pub fn new() -> Result<Gpu, String> {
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
                .map_err(|e| e.to_string())?;
            let info = adapter.get_info();
            if info.device_type == wgpu::DeviceType::Cpu {
                return Err(format!("{} is a software renderer", info.name));
            }
            let limits = adapter.limits();
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("vb-mesh 3D"),
                    required_limits: wgpu::Limits {
                        max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
                        max_buffer_size: limits.max_buffer_size,
                        max_storage_buffers_per_shader_stage: 8,
                        max_texture_dimension_2d: limits.max_texture_dimension_2d,
                        max_sampled_textures_per_shader_stage: 16,
                        ..wgpu::Limits::downlevel_defaults()
                    },
                    ..Default::default()
                })
                .await
                .map_err(|e| e.to_string())?;
            Ok(Gpu::with(
                device,
                queue,
                format!("{} ({:?})", info.name, info.backend),
            ))
        })
    }

    fn with(device: wgpu::Device, queue: wgpu::Queue, adapter: String) -> Gpu {
        // An error on the card is never a crash: it is said once and the
        // CPU takes over.
        let broken = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = broken.clone();
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if !flag.swap(true, std::sync::atomic::Ordering::Relaxed) {
                eprintln!(
                    "voxelbase: the graphics card reported an error, 3D goes back to the CPU: {e}"
                );
            }
        }));
        use wgpu::ShaderStages as S;
        let vf = S::VERTEX | S::FRAGMENT;
        let float = wgpu::TextureSampleType::Float { filterable: false };
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[
                uniform(0, vf),
                storage(1, S::FRAGMENT),
                storage(2, S::FRAGMENT),
                texture(3, float),
                uniform(4, S::FRAGMENT),
                uniform(5, S::FRAGMENT),
                storage(6, S::FRAGMENT),
                storage(7, S::FRAGMENT),
            ],
        });
        let chunk_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("chunk"),
            entries: &[storage(0, vf), storage(1, S::FRAGMENT), storage(2, vf)],
        });
        let mut comp_entries = vec![uniform(0, S::FRAGMENT)];
        for i in 0..LAYERS as u32 {
            comp_entries.push(texture(1 + i, float));
        }
        for i in 0..LAYERS as u32 {
            comp_entries.push(texture(5 + i, float));
        }
        for i in 0..LAYERS as u32 {
            comp_entries.push(texture(9 + i, wgpu::TextureSampleType::Uint));
        }
        let comp_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("comp"),
            entries: &comp_entries,
        });
        let ray_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ray"),
            entries: &[
                uniform(0, S::FRAGMENT),
                storage(1, S::FRAGMENT),
                storage(2, S::FRAGMENT),
            ],
        });
        let module = |name: &str, section: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(name),
                source: wgpu::ShaderSource::Wgsl(source(section).into()),
            })
        };
        let mesh = module("mesh", "mesh");
        let compm = module("comp", "comp");
        let raym = module("ray", "ray");
        let layout = |l: &[&wgpu::BindGroupLayout]| {
            let l: Vec<Option<&wgpu::BindGroupLayout>> = l.iter().map(|x| Some(*x)).collect();
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &l,
                immediate_size: 0,
            })
        };
        let mesh_layout = layout(&[&frame_layout, &chunk_layout]);
        let mesh_pipeline = |front: wgpu::FrontFace| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("mesh"),
                layout: Some(&mesh_layout),
                vertex: wgpu::VertexState {
                    module: &mesh,
                    entry_point: Some("vs_mesh"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: front,
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &mesh,
                    entry_point: Some("fs_mesh"),
                    compilation_options: Default::default(),
                    targets: &[target(COLOR_LAYER), target(Z), target(LABEL)],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let full = |m: &wgpu::ShaderModule,
                    l: &wgpu::PipelineLayout,
                    fs: &str,
                    t: &[Option<wgpu::ColorTargetState>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(l),
                vertex: wgpu::VertexState {
                    module: m,
                    entry_point: Some("vs_full"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: m,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: t,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let comp = full(
            &compm,
            &layout(&[&comp_layout]),
            "fs_comp",
            &[target(OUT), target(Z), target(LABEL)],
        );
        let ray = full(
            &raym,
            &layout(&[&ray_layout]),
            "fs_ray",
            &[target(OUT), target(Z)],
        );
        Gpu {
            mesh_ccw: mesh_pipeline(wgpu::FrontFace::Ccw),
            mesh_cw: mesh_pipeline(wgpu::FrontFace::Cw),
            comp,
            ray,
            frame_layout,
            chunk_layout,
            comp_layout,
            ray_layout,
            device,
            queue,
            adapter,
            chunks: HashMap::new(),
            last_colours: None,
            spare_reads: Vec::new(),
            tick: 0,
            frame_tick: 0,
            broken,
            targets: None,
            grid: None,
            ribbon: None,
        }
    }

    /// The ribbon's grids and colours on the card (again only when its
    /// key changes), and the white / pial points of the chunks drawn.
    fn ribbon_on_card(
        &mut self,
        r: &crate::ribbon::Ribbon,
        drawn: &[(usize, &Chunk)],
        keys: &[u64],
    ) -> Result<(), String> {
        use wgpu::util::DeviceExt;
        let limit = self.device.limits().max_storage_buffer_binding_size;
        if self.ribbon.as_ref().is_none_or(|c| c.key != r.key) {
            let mut data: Vec<f32> = Vec::new();
            let mut put = |g: &crate::ribbon::Grid| {
                let at = data.len() as u32;
                data.extend_from_slice(&g.volume.data);
                (at, g.volume.dims.0)
            };
            let (vo, vd) = put(&r.value);
            let hang = r.hang.as_ref().map(|(g, _)| put(g));
            let kept = r.kept.as_ref().map(put);
            let lo = data.len() as u32;
            data.extend(r.lut.iter().map(|c| {
                f32::from_bits(c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16)
            }));
            if (data.len() * 4) as u64 > limit {
                return Err("the ribbon's volumes are too large for the card".into());
            }
            let dims = |d: [u32; 3]| [d[0], d[1], d[2], 0];
            let no = ([0u32; 4], [[0f32; 4]; 3]);
            let (hd, h) = match (&hang, &r.hang) {
                (Some((_, d)), Some((g, _))) => (dims(*d), grid_rows(&g.inv)),
                _ => no,
            };
            let (kd, k) = match (&kept, &r.kept) {
                (Some((_, d)), Some(g)) => (dims(*d), grid_rows(&g.inv)),
                _ => no,
            };
            let u = RibU {
                flags: [
                    1,
                    u32::from(r.hang.is_some()),
                    u32::from(r.kept.is_some()),
                    r.combine.code(),
                ],
                sel: [
                    r.layers.0.min(crate::ribbon::DEPTHS.len() - 1) as u32,
                    r.layers.1.min(crate::ribbon::DEPTHS.len() - 1) as u32,
                    u32::from(r.hang.as_ref().is_some_and(|(g, _)| g.nearest)),
                    u32::from(r.value.nearest),
                ],
                off: [vo, hang.map_or(0, |h| h.0), kept.map_or(0, |k| k.0), lo],
                vd: dims(vd),
                hd,
                kd,
                v: grid_rows(&r.value.inv),
                h,
                k,
                own: test_vec(&r.own, r.lut_max),
                hang: r.hang.as_ref().map_or([0.0; 4], |(_, t)| test_vec(t, 0.0)),
                rib: [0; 4],
            };
            let buf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("ribbon"),
                contents: bytemuck::cast_slice(&data),
                usage: wgpu::BufferUsages::STORAGE,
            });
            self.ribbon = Some(RibbonOnCard {
                key: r.key,
                data: buf,
                u,
                verts_for: None,
                verts: None,
                starts: Vec::new(),
            });
        }
        let card = self.ribbon.as_mut().expect("ribbon");
        let want = (r.key, keys.to_vec());
        if card.verts_for.as_ref() != Some(&want) {
            let mut verts: Vec<[f32; 4]> = Vec::new();
            card.starts = drawn
                .iter()
                .map(|(k, ch)| match r.meshes.get(*k).and_then(|m| m.as_ref()) {
                    Some(m) if m.white.len() == ch.positions.len() && m.pial.len() == m.white.len() => {
                        let at = verts.len() as u32;
                        for i in 0..m.white.len() {
                            let (w, p) = (m.white[i], m.pial[i]);
                            verts.push([w[0], w[1], w[2], m.white_area[i]]);
                            verts.push([p[0], p[1], p[2], m.pial_area[i]]);
                        }
                        at
                    }
                    _ => u32::MAX,
                })
                .collect();
            if verts.is_empty() {
                verts.push([0.0; 4]);
            }
            if (verts.len() * 16) as u64 > limit {
                return Err("the ribbon's meshes are too large for the card".into());
            }
            card.verts = Some(self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("ribbon points"),
                contents: bytemuck::cast_slice(&verts),
                usage: wgpu::BufferUsages::STORAGE,
            }));
            card.verts_for = Some(want);
        }
        Ok(())
    }

    fn view(
        &self,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    }

    fn targets(&mut self, size: (u32, u32)) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        use wgpu::TextureUsages as U;
        let layer = U::RENDER_ATTACHMENT | U::TEXTURE_BINDING;
        let out = U::RENDER_ATTACHMENT | U::COPY_SRC;
        let v = |t: wgpu::Texture| t.create_view(&Default::default());
        let t = Targets {
            size,
            depth: v(self.view(size, DEPTH, U::RENDER_ATTACHMENT)),
            layer_color: (0..LAYERS)
                .map(|_| v(self.view(size, COLOR_LAYER, layer)))
                .collect(),
            layer_z: (0..LAYERS).map(|_| v(self.view(size, Z, layer))).collect(),
            layer_label: (0..LAYERS)
                .map(|_| v(self.view(size, LABEL, layer)))
                .collect(),
            out_color: self.view(size, OUT, out),
            out_z: self.view(size, Z, out),
            out_label: self.view(size, LABEL, out),
        };
        self.targets = Some(t);
    }

    /// Put `ch` on the card (or find it there).
    fn resident(&mut self, ch: &Chunk) -> u64 {
        let key = fingerprint(ch);
        self.tick += 1;
        if let Some(r) = self.chunks.get_mut(&key) {
            r.used = self.tick;
            return key;
        }
        let mut labels: Vec<u16> = Vec::new();
        let mut local: HashMap<u16, u32> = HashMap::new();
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        let geo: Vec<Geo> = (0..ch.positions.len())
            .map(|i| {
                let l = ch.labels.get(i).copied().unwrap_or(0);
                let k = *local.entry(l).or_insert_with(|| {
                    labels.push(l);
                    labels.len() as u32 - 1
                });
                let p = ch.positions[i];
                for a in 0..3 {
                    lo[a] = lo[a].min(p[a]);
                    hi[a] = hi[a].max(p[a]);
                }
                Geo {
                    p,
                    lab: l as u32 | (k.min(65535) << 16),
                    n: ch.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]),
                    pad: 0,
                }
            })
            .collect();
        // Which way the triangles are wound against their normals
        // (render.rs votes the same per frame).
        let mut agree = 0i64;
        for t in ch.indices.as_chunks::<3>().0.iter().step_by(7) {
            let [a, b, c] = t.map(|i| ch.positions[i as usize]);
            let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let g = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ];
            let n = [0, 1, 2].map(|k| {
                t.iter()
                    .map(|&i| ch.normals.get(i as usize).map_or(0.0, |v| v[k]))
                    .sum::<f32>()
            });
            let d = g[0] * n[0] + g[1] * n[1] + g[2] * n[2];
            if d > 0.0 {
                agree += 1;
            } else if d < 0.0 {
                agree -= 1;
            }
        }
        let geo_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("geo"),
                contents: bytemuck::cast_slice(&geo),
                usage: wgpu::BufferUsages::STORAGE,
            });
        let col = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("colour"),
            size: (4 * ch.positions.len()).max(4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let idx = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("indices"),
                contents: bytemuck::cast_slice(&ch.indices),
                usage: wgpu::BufferUsages::STORAGE,
            });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("chunk"),
            layout: &self.chunk_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: geo_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: col.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: idx.as_entire_binding(),
                },
            ],
        });
        let bytes = (32 + 4) * ch.positions.len() as u64 + 4 * ch.indices.len() as u64;
        self.chunks.insert(
            key,
            Resident {
                geo: geo_buf,
                col,
                bind,
                indices: ch.indices.len() as u32,
                labels,
                lo,
                hi,
                agree,
                colors: 0,
                bytes,
                used: self.tick,
            },
        );
        self.forget_old();
        key
    }

    /// Whether wgpu has reported an error (the CPU draws from then on).
    pub fn broken(&self) -> bool {
        self.broken.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Drop the least recently used chunks past [`KEEP_BYTES`].
    fn forget_old(&mut self) {
        let mut total: u64 = self.chunks.values().map(|r| r.bytes).sum();
        if total <= KEEP_BYTES {
            return;
        }
        let mut by_age: Vec<(u64, u64)> = self.chunks.iter().map(|(k, r)| (r.used, *k)).collect();
        by_age.sort_unstable();
        for (used, k) in by_age {
            // Never what the frame being drawn uses.
            if total <= KEEP_BYTES * 3 / 4 || used >= self.frame_tick {
                break;
            }
            if let Some(r) = self.chunks.remove(&k) {
                total -= r.bytes;
                drop((r.geo, r.col));
            }
        }
    }

    /// [`crate::render_with`] on the card.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        chunks: &[&Chunk],
        camera: &Camera,
        width: u32,
        height: u32,
        background: [u8; 3],
        color: &(dyn Fn(usize, &Chunk, usize) -> [u8; 3] + Sync),
        cut: Option<&Cutaway>,
        look: Look<'_>,
    ) -> Result<Frame, String> {
        use rayon::prelude::*;
        if self.broken() {
            return Err("an earlier error on the card".into());
        }
        self.frame_tick = self.tick + 1;
        let size = (width.max(1), height.max(1));
        self.targets(size);
        let (right, up, forward) = camera.basis();
        let s = camera.scale(size.0, size.1);
        // The chunks on the card, their colours up to date.
        let drawn: Vec<(usize, &Chunk)> = chunks
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.indices.is_empty() && !c.positions.is_empty())
            .map(|(k, c)| (k, *c))
            .collect();
        let t_res = crate::stage::start();
        let keys: Vec<u64> = drawn.iter().map(|(_, c)| self.resident(c)).collect();
        crate::stage::mark("3d.resident", t_res);
        let t_col = crate::stage::start();
        // Only the camera moved: the colours on the card stand.
        let same = look.colours.is_some()
            && self.last_colours.as_ref().is_some_and(|(v, k)| Some(*v) == look.colours && *k == keys)
            && keys.iter().all(|k| self.chunks[k].colors != 0);
        self.last_colours = look.colours.map(|v| (v, keys.clone()));
        let colors: Vec<(Vec<u32>, u64)> = if same { Vec::new() } else { drawn
            .par_iter()
            .map(|&(k, ch)| {
                let c: Vec<u32> = (0..ch.positions.len())
                    .map(|i| {
                        let [r, g, b] = color(k, ch, i);
                        r as u32 | (g as u32) << 8 | (b as u32) << 16
                    })
                    .collect();
                let mut h = Fnv::new();
                h.bytes(bytemuck::cast_slice(&c));
                (c, h.0)
            })
            .collect() };
        for (key, (c, h)) in keys.iter().zip(&colors) {
            let r = self.chunks.get_mut(key).expect("resident");
            if r.colors != *h {
                self.queue.write_buffer(&r.col, 0, bytemuck::cast_slice(c));
                r.colors = *h;
            }
        }
        crate::stage::mark("3d.colours", t_col);
        let t_gpu = crate::stage::start();
        // Depth range, front-face winding, opacity table.
        let (mut zmin, mut zmax) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut agree = 0i64;
        let mut table: Vec<f32> = Vec::new();
        let mut bases: Vec<u32> = Vec::new();
        for (&key, &(k, _)) in keys.iter().zip(&drawn) {
            let r = &self.chunks[&key];
            for c in 0..8 {
                let p = [
                    if c & 1 == 0 { r.lo[0] } else { r.hi[0] },
                    if c & 2 == 0 { r.lo[1] } else { r.hi[1] },
                    if c & 4 == 0 { r.lo[2] } else { r.hi[2] },
                ];
                let z: f64 = (0..3)
                    .map(|a| (p[a] as f64 - camera.target[a]) * forward[a])
                    .sum();
                zmin = zmin.min(z);
                zmax = zmax.max(z);
            }
            agree += r.agree;
            bases.push(table.len() as u32);
            match look.opacity {
                Some(o) => table.extend(r.labels.iter().map(|&l| o(k, l).clamp(0.0, 1.0))),
                None => table.push(1.0),
            }
        }
        if !zmin.is_finite() {
            zmin = -1.0;
            zmax = 1.0;
        }
        let pad = ((zmax - zmin) * 0.01).max(1.0);
        let (zmin, zmax) = (zmin - pad, zmax + pad);
        table.push(1.0);
        bases.push(0);
        // The ribbon: where each draw's white / pial points start, after
        // the opacity bases.
        let ribbon = match look.ribbon {
            Some(r) => {
                self.ribbon_on_card(r, &drawn, &keys)?;
                let card = self.ribbon.as_ref().expect("ribbon");
                let mut u = card.u;
                u.rib = [bases.len() as u32, 0, 0, 0];
                bases.extend(&card.starts);
                Some(u)
            }
            None => None,
        };
        let layers = if look.opacity.is_some() { LAYERS } else { 1 };
        let eye = forward.map(|v| -v);
        let light = look.light;
        let half = light.map(|l| {
            let hv = [l[0] + eye[0], l[1] + eye[1], l[2] + eye[2]];
            let n = (hv[0] * hv[0] + hv[1] * hv[1] + hv[2] * hv[2])
                .sqrt()
                .max(1e-6);
            hv.map(|v| v / n)
        });
        let (cut_at, cut_away, cut_n) = cut_uniform(cut);
        let fu = FrameU {
            right: v4(right, 0.0),
            up: v4(up, 0.0),
            fwd: v4(forward, 0.0),
            target: v4(camera.target, 0.0),
            view: [size.0 as f32, size.1 as f32, s as f32, size.0 as f32 / 2.0],
            view2: [
                size.1 as f32 / 2.0,
                zmin as f32,
                (1.0 / (zmax - zmin)) as f32,
                if look.opacity.is_some() { 1.0 } else { 0.0 },
            ],
            eye: v4(eye, 0.0),
            light: light.map_or([0.0; 4], |l| v4(l, 1.0)),
            half: half.map_or([0.0; 4], |h| v4(h, 0.0)),
            shade: [
                look.soft.clamp(0.0, 1.0),
                look.gloss.clamp(0.0, 1.0),
                0.0,
                0.0,
            ],
            cut_at,
            cut_away,
            cut_n,
        };
        let dev = &self.device;
        let init = |label: &str, bytes: &[u8], usage: wgpu::BufferUsages| {
            dev.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytes,
                usage,
            })
        };
        let fbuf = init(
            "frame",
            bytemuck::bytes_of(&fu),
            wgpu::BufferUsages::UNIFORM,
        );
        let tbuf = init(
            "opacity",
            bytemuck::cast_slice(&table),
            wgpu::BufferUsages::STORAGE,
        );
        let bbuf = init(
            "bases",
            bytemuck::cast_slice(&bases),
            wgpu::BufferUsages::STORAGE,
        );
        let rib_u = init(
            "ribbon uniform",
            bytemuck::bytes_of(&ribbon.unwrap_or(bytemuck::Zeroable::zeroed())),
            wgpu::BufferUsages::UNIFORM,
        );
        let none = init("none", &[0u8; 16], wgpu::BufferUsages::STORAGE);
        let card = self.ribbon.as_ref().filter(|_| ribbon.is_some());
        let rib_data = card.map_or(&none, |c| &c.data);
        let rib_verts = card.and_then(|c| c.verts.as_ref()).unwrap_or(&none);
        let t = self.targets.as_ref().expect("targets");
        let pipeline = if agree >= 0 {
            &self.mesh_ccw
        } else {
            &self.mesh_cw
        };
        let mut enc = dev.create_command_encoder(&Default::default());
        for layer in 0..LAYERS {
            let pass_buf = init(
                "pass",
                bytemuck::bytes_of(&[layer as u32, 0, 0, 0]),
                wgpu::BufferUsages::UNIFORM,
            );
            // Layer 0 reads nothing (layer 3's z stands in).
            let prev = &t.layer_z[if layer == 0 { LAYERS - 1 } else { layer - 1 }];
            let bind = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("frame"),
                layout: &self.frame_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: fbuf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: tbuf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: bbuf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(prev),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: pass_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: rib_u.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: rib_data.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: rib_verts.as_entire_binding(),
                    },
                ],
            });
            let empty = wgpu::Color {
                r: EMPTY as f64 * 10.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("peel"),
                color_attachments: &[
                    clear(&t.layer_color[layer], wgpu::Color::TRANSPARENT),
                    clear(&t.layer_z[layer], empty),
                    clear(&t.layer_label[layer], wgpu::Color::TRANSPARENT),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if layer < layers {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &bind, &[]);
                for (d, key) in keys.iter().enumerate() {
                    let r = &self.chunks[key];
                    pass.set_bind_group(1, &r.bind, &[]);
                    pass.draw(0..r.indices, d as u32..d as u32 + 1);
                }
            }
        }
        let cu = CompU {
            n: [layers as u32, 0, 0, 0],
            bg: [
                background[0] as f32,
                background[1] as f32,
                background[2] as f32,
                0.0,
            ],
        };
        let cbuf = init("comp", bytemuck::bytes_of(&cu), wgpu::BufferUsages::UNIFORM);
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: cbuf.as_entire_binding(),
        }];
        for (i, v) in t
            .layer_color
            .iter()
            .chain(&t.layer_z)
            .chain(&t.layer_label)
            .enumerate()
        {
            entries.push(wgpu::BindGroupEntry {
                binding: 1 + i as u32,
                resource: wgpu::BindingResource::TextureView(v),
            });
        }
        let cbind = dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("comp"),
            layout: &self.comp_layout,
            entries: &entries,
        });
        let oc = t.out_color.create_view(&Default::default());
        let oz = t.out_z.create_view(&Default::default());
        let ol = t.out_label.create_view(&Default::default());
        full_pass(&mut enc, &self.comp, &cbind, &[&oc, &oz, &ol]);
        // Timing: the drawing waited for on its own, then the copy back.
        let (mut enc, t_read) = if t_gpu.is_some() {
            self.queue.submit([enc.finish()]);
            dev.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
            crate::stage::mark("3d.card", t_gpu);
            (dev.create_command_encoder(&Default::default()), crate::stage::start())
        } else {
            (enc, None)
        };
        let planes_wanted: &[&wgpu::Texture] = if look.picture_only {
            &[&t.out_color, &t.out_z]
        } else {
            &[&t.out_color, &t.out_z, &t.out_label]
        };
        let read = Readback::new(dev, &mut enc, size, planes_wanted, &mut self.spare_reads);
        self.queue.submit([enc.finish()]);
        let mut planes = read.wait(dev, &mut self.spare_reads)?;
        crate::stage::mark("3d.readback", t_read);
        if self.broken() {
            return Err("the card reported an error".into());
        }
        let t_unpack = crate::stage::start();
        let label: Vec<u16> = if look.picture_only {
            Vec::new()
        } else {
            planes
                .pop()
                .expect("label")
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes(*b) as u16)
                .collect()
        };
        let depth = depths(&planes.pop().expect("depth"));
        let rgba = planes.pop().expect("colour");
        let world = if look.picture_only { Vec::new() } else { worlds(camera, size, &depth) };
        crate::stage::mark("3d.unpack", t_unpack);
        Ok(Frame {
            width: size.0,
            height: size.1,
            rgba,
            depth,
            world,
            label,
        })
    }

    /// MIP or GLASS of `vol`, as the app's CPU ray marcher draws it.
    #[allow(clippy::too_many_arguments)]
    pub fn raymarch(
        &mut self,
        vol: &Volume<'_>,
        camera: &Camera,
        width: u32,
        height: u32,
        march: &March,
        cut: Option<&Cutaway>,
        background: [u8; 3],
    ) -> Result<Frame, String> {
        if self.broken() {
            return Err("an earlier error on the card".into());
        }
        let size = (width.max(1), height.max(1));
        self.targets(size);
        let n = vol.dims.iter().map(|&d| d as usize).product::<usize>();
        if vol.data.len() < n {
            return Err("grid smaller than its dimensions".into());
        }
        if self.grid.as_ref().is_none_or(|g| g.key != vol.key) {
            let data = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("grid"),
                    contents: bytemuck::cast_slice(&vol.data[..n.max(1)]),
                    usage: wgpu::BufferUsages::STORAGE,
                });
            let layer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("grid layer"),
                size: (4 * n).max(4) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.grid = Some(GridOnCard {
                key: vol.key,
                data,
                layer,
                layer_key: 0,
            });
        }
        let g = self.grid.as_mut().expect("grid");
        if let Some(l) = vol.layer
            && g.layer_key != vol.layer_key
            && l.len() >= n
        {
            self.queue
                .write_buffer(&g.layer, 0, bytemuck::cast_slice(&l[..n]));
            g.layer_key = vol.layer_key;
        }
        let (right, up, forward) = camera.basis();
        let s = camera.scale(size.0, size.1);
        let (cut_at, cut_away, cut_n) = cut_uniform(cut);
        let row = |r: [f64; 4]| [r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32];
        let ru = RayU {
            right: v4(right, 0.0),
            up: v4(up, 0.0),
            fwd: v4(forward, 0.0),
            target: v4(camera.target, if march.colors.is_some() { 1.0 } else { 0.0 }),
            view: [size.0 as f32, size.1 as f32, s as f32, size.0 as f32 / 2.0],
            view2: [
                size.1 as f32 / 2.0,
                march.t0 as f32,
                march.step as f32,
                march.steps as f32,
            ],
            params: [
                if march.glass { 2.0 } else { 1.0 },
                march.window.0,
                march.window.1,
                march.ramp.0,
            ],
            inv0: row(vol.inv[0]),
            inv1: row(vol.inv[1]),
            inv2: row(vol.inv[2]),
            dims: [
                vol.dims[0],
                vol.dims[1],
                vol.dims[2],
                vol.layer.is_some() as u32,
            ],
            cut_at,
            cut_away,
            cut_n,
            bg: [
                background[0] as f32,
                background[1] as f32,
                background[2] as f32,
                march.ramp.1,
            ],
            colors: march
                .colors
                .map_or([[0.0; 4]; RAMP_STOPS], |c| c.map(|[r, g, b]| [r as f32, g as f32, b as f32, 0.0])),
        };
        let dev = &self.device;
        let rbuf = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ray"),
            contents: bytemuck::bytes_of(&ru),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let g = self.grid.as_ref().expect("grid");
        let bind = dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ray"),
            layout: &self.ray_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: rbuf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: g.data.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: g.layer.as_entire_binding(),
                },
            ],
        });
        let t = self.targets.as_ref().expect("targets");
        let oc = t.out_color.create_view(&Default::default());
        let oz = t.out_z.create_view(&Default::default());
        let mut enc = dev.create_command_encoder(&Default::default());
        full_pass(&mut enc, &self.ray, &bind, &[&oc, &oz]);
        let read = Readback::new(dev, &mut enc, size, &[&t.out_color, &t.out_z], &mut self.spare_reads);
        self.queue.submit([enc.finish()]);
        let mut planes = read.wait(dev, &mut self.spare_reads)?;
        if self.broken() {
            return Err("the card reported an error".into());
        }
        let depth = depths(&planes.pop().expect("depth"));
        let rgba = planes.pop().expect("colour");
        let world = worlds(camera, size, &depth);
        Ok(Frame {
            width: size.0,
            height: size.1,
            rgba,
            depth,
            world,
            label: vec![0; (size.0 * size.1) as usize],
        })
    }
}

fn clear(view: &wgpu::TextureView, c: wgpu::Color) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        resolve_target: None,
        depth_slice: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(c),
            store: wgpu::StoreOp::Store,
        },
    })
}

fn full_pass(
    enc: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    bind: &wgpu::BindGroup,
    out: &[&wgpu::TextureView],
) {
    let attachments: Vec<Option<wgpu::RenderPassColorAttachment>> = out
        .iter()
        .map(|v| {
            Some(wgpu::RenderPassColorAttachment {
                view: v,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })
        })
        .collect();
    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("full"),
        color_attachments: &attachments,
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind, &[]);
    pass.draw(0..3, 0..1);
}

/// Depths as the CPU keeps them: infinity where nothing was drawn.
fn depths(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| {
            let z = f32::from_le_bytes(*b);
            if z >= EMPTY { f32::INFINITY } else { z }
        })
        .collect()
}

/// The world point under each pixel: its ray at the pixel's depth.
fn worlds(camera: &Camera, size: (u32, u32), depth: &[f32]) -> Vec<[f32; 3]> {
    use rayon::prelude::*;
    let (r, u, f) = camera.basis();
    let s = camera.scale(size.0, size.1);
    let (cx, cy) = (size.0 as f64 / 2.0, size.1 as f64 / 2.0);
    let t = camera.target;
    let w = size.0 as usize;
    let mut out = vec![[0f32; 3]; depth.len()];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let z = depth[y * w + x];
            if !z.is_finite() {
                continue;
            }
            let dx = (x as f64 + 0.5 - cx) / s;
            let dy = (cy - (y as f64 + 0.5)) / s;
            let z = z as f64;
            *o = [0, 1, 2].map(|a| (t[a] + r[a] * dx + u[a] * dy + f[a] * z) as f32);
        }
    });
    out
}

/// Textures copied to mappable buffers, rows padded to 256 bytes.
struct Readback {
    bufs: Vec<(wgpu::Buffer, u32)>,
    size: (u32, u32),
}

impl Readback {
    fn new(
        dev: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        size: (u32, u32),
        textures: &[&wgpu::Texture],
        spare: &mut Vec<wgpu::Buffer>,
    ) -> Readback {
        let row = (4 * size.0).div_ceil(256) * 256;
        let bytes = row as u64 * size.1 as u64;
        // Last frame's buffers again, while the size holds.
        spare.retain(|b| b.size() == bytes);
        let bufs = textures
            .iter()
            .map(|tex| {
                let buf = spare.pop().unwrap_or_else(|| {
                    dev.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("readback"),
                        size: bytes,
                        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                });
                enc.copy_texture_to_buffer(
                    tex.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &buf,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(row),
                            rows_per_image: Some(size.1),
                        },
                    },
                    wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                );
                (buf, row)
            })
            .collect();
        Readback { bufs, size }
    }

    /// The planes, 4 bytes a pixel, rows packed.
    fn wait(self, dev: &wgpu::Device, spare: &mut Vec<wgpu::Buffer>) -> Result<Vec<Vec<u8>>, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        for (i, (buf, _)) in self.bufs.iter().enumerate() {
            let tx = tx.clone();
            buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send((i, r));
            });
        }
        drop(tx);
        dev.poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        for _ in 0..self.bufs.len() {
            let (_, r) = rx.recv().map_err(|e| e.to_string())?;
            r.map_err(|e| e.to_string())?;
        }
        let w = 4 * self.size.0 as usize;
        let mut out = Vec::with_capacity(self.bufs.len());
        for (buf, row) in &self.bufs {
            let data = buf
                .slice(..)
                .get_mapped_range()
                .map_err(|e| e.to_string())?;
            let mut plane = Vec::with_capacity(w * self.size.1 as usize);
            for y in 0..self.size.1 as usize {
                let at = y * *row as usize;
                plane.extend_from_slice(&data[at..at + w]);
            }
            drop(data);
            buf.unmap();
            out.push(plane);
        }
        spare.extend(self.bufs.into_iter().map(|(b, _)| b));
        Ok(out)
    }
}
