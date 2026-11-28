//! Per-pixel shading shared (by construction) with `slice.wgsl`.
//! Keep the two in lockstep: the GPU output is tested against this.

use crate::view::View;
use vb_core::Affine;

pub(crate) const CROSSHAIR: [f32; 3] = [1.0, 0.85, 0.2];
pub(crate) const CROSSHAIR_ALPHA: f32 = 0.7;

/// Uniform block, laid out exactly like `Params` in the shader.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Params {
    pub m: [[f32; 4]; 3],
    /// nx, ny, nz, has_labels
    pub dims: [u32; 4],
    /// width, height, colormap, unused
    pub size: [u32; 4],
    /// lo, hi, label_opacity, unused
    pub window: [f32; 4],
    /// crosshair column, row (-1 = none), unused, unused
    pub cross: [i32; 4],
    /// Label brick grid: bricks along x, y, z, unused.
    pub grid: [u32; 4],
}

impl Params {
    pub fn new(view: &View, dims: [u32; 3], affine: &Affine, has_labels: bool) -> Self {
        let c = view.crosshair_pixel();
        Self {
            m: view.pixel_to_voxel(affine),
            dims: [dims[0], dims[1], dims[2], has_labels as u32],
            size: [view.width, view.height, view.colormap.code(), 0],
            window: [view.window.0, view.window.1, view.label_opacity, 0.0],
            cross: [c[0], c[1], 0, 0],
            grid: [
                dims[0].div_ceil(vb_core::BRICK_SIZE),
                dims[1].div_ceil(vb_core::BRICK_SIZE),
                dims[2].div_ceil(vb_core::BRICK_SIZE),
                0,
            ],
        }
    }
}

fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

fn colormap(code: u32, t: f32) -> [f32; 3] {
    match code {
        1 => [
            clamp01(3.0 * t),
            clamp01(3.0 * t - 1.0),
            clamp01(3.0 * t - 2.0),
        ],
        _ => [t, t, t],
    }
}

fn fract(x: f32) -> f32 {
    x - x.floor()
}

pub(crate) fn label_color(l: u32) -> [f32; 3] {
    match l {
        1 => [0.25, 0.55, 1.0], // CSF border
        2 => [1.0, 0.35, 0.3],  // WM border
        3 => [0.3, 0.9, 0.4],   // GM
        _ => {
            let h = fract(l as f32 * 0.618_034);
            let k = [1.0, 2.0 / 3.0, 1.0 / 3.0];
            k.map(|k| {
                let p = clamp01((fract(h + k) * 6.0 - 3.0).abs() - 1.0);
                1.0 + (p - 1.0) * 0.65
            })
        }
    }
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] * (1.0 - t) + b[i] * t)
}

/// Shade one pixel. Returns packed RGBA8 (little-endian `r | g<<8 | b<<16 | a<<24`).
pub(crate) fn shade(
    p: &Params,
    x: u32,
    y: u32,
    sample: impl Fn(usize) -> f32,
    label: impl Fn([u32; 3]) -> u32,
) -> u32 {
    let fx = x as f32 + 0.5;
    let fy = y as f32 + 0.5;
    let mut c = [0.0f32; 3];
    let vox = [0, 1, 2].map(|a| (p.m[0][a] * fx + p.m[1][a] * fy + p.m[2][a] + 0.5).floor());
    let inside = (0..3).all(|a| vox[a] >= 0.0 && vox[a] < p.dims[a] as f32);
    if inside {
        let [i, j, k] = vox.map(|v| v as usize);
        let idx = i + p.dims[0] as usize * (j + p.dims[1] as usize * k);
        let (lo, hi) = (p.window[0], p.window[1]);
        let t = clamp01((sample(idx) - lo) / (hi - lo).max(1e-20));
        c = colormap(p.size[2], t);
        if p.dims[3] != 0 {
            let l = label([i as u32, j as u32, k as u32]);
            if l != 0 {
                c = mix(c, label_color(l), p.window[2]);
            }
        }
    }
    if x as i32 == p.cross[0] || y as i32 == p.cross[1] {
        c = mix(c, CROSSHAIR, CROSSHAIR_ALPHA);
    }
    let q = |v: f32| (clamp01(v) * 255.0 + 0.5).floor() as u32;
    q(c[0]) | q(c[1]) << 8 | q(c[2]) << 16 | 255 << 24
}
