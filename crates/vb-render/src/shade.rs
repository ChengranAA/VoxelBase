//! Per-pixel shading shared (by construction) with `slice.wgsl`.
//! Keep the two in lockstep: the GPU output is tested against this.

/// Most pyramid levels a renderer handles (level 0 at 2048³ needs 7).
pub const MAX_LEVELS: usize = 12;

use crate::view::View;
use vb_core::Affine;

/// Nearest-voxel rounding: `floor(x + ROUND)`. Just over one half, so a
/// pixel centre that lands exactly on a voxel boundary (common at whole
/// pixels per voxel) always goes to the same side, on the CPU and the GPU
/// alike, despite rounding error in the coordinates (well under 1/4096 of
/// a voxel for any volume). Must match `ROUND` in slice.wgsl.
pub(crate) const ROUND: f32 = 0.5 + 1.0 / 4096.0;

/// Crosshair: signal red #C8102E (live marker; colour is otherwise data).
pub(crate) const CROSSHAIR: [f32; 3] = [0.784, 0.063, 0.180];
pub(crate) const CROSSHAIR_ALPHA: f32 = 0.85;

/// Four pixels on, three off, mirrored from a lit intersection.
pub(crate) fn crosshair_at([cx, cy]: [i32; 2], x: i32, y: i32) -> bool {
    let dash = |at: i32, origin: i32| (at.abs_diff(origin) + 1) % 7 < 4;
    (x == cx && dash(y, cy)) || (y == cy && dash(x, cx))
}

/// Uniform block, laid out exactly like `Params` in the shader.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Params {
    pub m: [[f32; 4]; 3],
    /// nx, ny, nz, has_labels
    pub dims: [u32; 4],
    /// width, height, colormap, labels as 1px outlines (1) or filled (0)
    pub size: [u32; 4],
    /// lo, hi, label_opacity, sequential label steps
    pub window: [f32; 4],
    /// crosshair column, row (-1 = none), voxel grid opacity ‰, unused
    pub cross: [i32; 4],
    /// Label brick grid: bricks along x, y, z, unused.
    pub grid: [u32; 4],
    /// Wanted level, number of levels, brick element type (see
    /// `BrickType` codes in slice.wgsl), unused.
    pub level: [u32; 4],
    /// Raw element to value: slope, intercept, unused, unused.
    pub scale: [f32; 4],
    /// Per level: dims x, y, z, unused.
    pub ldims: [[u32; 4]; MAX_LEVELS],
    /// Per level: brick grid x, y, z, offset of the level in the page table.
    pub lgrid: [[u32; 4]; MAX_LEVELS],
}

impl Params {
    pub fn new(view: &View, dims: [u32; 3], affine: &Affine, has_labels: bool) -> Self {
        let c = view.crosshair_pixel();
        let mut ldims = [[0; 4]; MAX_LEVELS];
        ldims[0] = [dims[0], dims[1], dims[2], 0];
        let mut lgrid = [[0; 4]; MAX_LEVELS];
        lgrid[0] = [
            dims[0].div_ceil(vb_core::BRICK_SIZE),
            dims[1].div_ceil(vb_core::BRICK_SIZE),
            dims[2].div_ceil(vb_core::BRICK_SIZE),
            0,
        ];
        Self {
            m: view.pixel_to_voxel(affine),
            dims: [dims[0], dims[1], dims[2], has_labels as u32],
            size: [
                view.width,
                view.height,
                view.colormap.code(),
                view.label_outline as u32,
            ],
            window: [
                view.window.0,
                view.window.1,
                view.label_opacity,
                view.label_steps as f32,
            ],
            cross: [
                c[0],
                c[1],
                (view.voxel_grid.clamp(0.0, 1.0) * 1000.0) as i32,
                0,
            ],
            grid: [
                dims[0].div_ceil(vb_core::BRICK_SIZE),
                dims[1].div_ceil(vb_core::BRICK_SIZE),
                dims[2].div_ceil(vb_core::BRICK_SIZE),
                0,
            ],
            level: [0, 1, 0, 0],
            scale: [1.0, 0.0, 0.0, 0.0],
            ldims,
            lgrid,
        }
    }

    /// Set the pyramid: level dims, page-table offsets and the wanted level.
    pub fn with_levels(mut self, dims: &[vb_core::Dims], want: u32) -> Self {
        assert!(dims.len() <= MAX_LEVELS, "too many pyramid levels");
        let mut offset = 0;
        for (l, d) in dims.iter().enumerate() {
            let g = vb_core::BrickGrid::new(*d);
            self.ldims[l] = [d.0[0], d.0[1], d.0[2], 0];
            self.lgrid[l] = [g.bricks[0], g.bricks[1], g.bricks[2], offset];
            offset += g.brick_count() as u32;
        }
        self.level = [want.min(dims.len() as u32 - 1), dims.len() as u32, 0, 0];
        self
    }

    /// Set how the brick pool's raw elements map to values.
    pub fn with_encoding(mut self, e: vb_core::Encoding) -> Self {
        use vb_core::BrickType as T;
        // Keep in sync with `sample` in slice.wgsl.
        self.level[2] = match e.ty {
            T::F32 => 0,
            T::U8 => 1,
            T::I8 => 2,
            T::U16 => 3,
            T::I16 => 4,
        };
        self.scale = [e.slope, e.inter, 0.0, 0.0];
        self
    }

    /// Continuous level-0 voxel coordinate at the centre of pixel `(x, y)`.
    #[inline]
    pub fn pixel_voxel(&self, x: u32, y: u32) -> [f32; 3] {
        let fx = x as f32 + 0.5;
        let fy = y as f32 + 0.5;
        [0, 1, 2].map(|a| self.m[0][a] * fx + self.m[1][a] * fy + self.m[2][a])
    }

    /// Whether the nearest level-0 voxel to `c` is inside the volume.
    #[inline]
    pub fn inside(&self, c: [f32; 3]) -> Option<[u32; 3]> {
        let v = c.map(|x| (x + ROUND).floor());
        (0..3)
            .all(|a| v[a] >= 0.0 && v[a] < self.dims[a] as f32)
            .then(|| v.map(|x| x as u32))
    }

    /// For each axis, whether the nearest level-0 voxel to `c` is before
    /// the volume (-1), in it (0) or past it (1); all 0 exactly when
    /// [`Params::inside`] is `Some`.
    #[inline]
    pub fn side(&self, c: [f32; 3]) -> [i8; 3] {
        [0, 1, 2].map(|a| {
            let v = (c[a] + ROUND).floor();
            if v < 0.0 {
                -1
            } else if v >= self.dims[a] as f32 {
                1
            } else {
                0
            }
        })
    }

    /// Nearest voxel of level `l` to continuous level-0 coordinate `c`.
    #[inline]
    pub fn level_voxel(&self, c: [f32; 3], vox0: [u32; 3], l: u32) -> [u32; 3] {
        if l == 0 {
            return vox0;
        }
        let s = (1u32 << l) as f32;
        let t = (s - 1.0) / 2.0;
        let d = self.ldims[l as usize];
        [0, 1, 2].map(|a| {
            ((c[a] - t) / s + ROUND)
                .floor()
                .clamp(0.0, (d[a] - 1) as f32) as u32
        })
    }
}

fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

/// A packed RGB24 value (`r << 16 | g << 8 | b`) as colour.
fn unpack_rgb(v: f32) -> [f32; 3] {
    let k = v.max(0.0) as u32;
    [(k >> 16) & 255, (k >> 8) & 255, k & 255].map(|b| b as f32 / 255.0)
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

/// Sequential palette for `SEQUENTIAL_LABEL_BASE + k`, k = 1..=steps:
/// deep purple (k = 1, e.g. next to WM) → teal → yellow.
fn sequential_color(k: u32, steps: f32) -> [f32; 3] {
    const C0: [f32; 3] = [0.27, 0.0, 0.33];
    const C1: [f32; 3] = [0.13, 0.57, 0.55];
    const C2: [f32; 3] = [0.99, 0.91, 0.14];
    let t = clamp01((k as f32 - 1.0) / (steps - 1.0).max(1.0));
    if t < 0.5 {
        mix(C0, C1, t * 2.0)
    } else {
        mix(C1, C2, (t - 0.5) * 2.0)
    }
}

/// Colour of a sequential label (e.g. a cortical layer).
pub(crate) fn sequential_label_color(l: u32, steps: f32) -> [f32; 3] {
    sequential_color(l - vb_core::SEQUENTIAL_LABEL_BASE as u32, steps)
}

/// Built-in colour of a (non-sequential) label: the default palette.
pub(crate) fn builtin_label_color(l: u32) -> [f32; 3] {
    match l {
        1 => [0.298, 0.604, 1.0],   // CSF border #4C9AFF
        2 => [1.0, 0.42, 0.29],     // WM border #FF6B4A
        3 => [0.224, 0.753, 0.541], // GM #39C08A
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
    sample: impl Fn([f32; 3], [u32; 3]) -> f32,
    label: impl Fn([u32; 3]) -> u32,
    palette: &[u32],
) -> u32 {
    let mut c = [0.0f32; 3];
    let cont = p.pixel_voxel(x, y);
    if let Some(vox) = p.inside(cont) {
        let (lo, hi) = (p.window[0], p.window[1]);
        let v = sample(cont, vox);
        if p.size[2] == 2 {
            c = unpack_rgb(v);
        } else {
            let t = clamp01((v - lo) / (hi - lo).max(1e-20));
            c = colormap(p.size[2], t);
        }
        if p.dims[3] != 0 {
            let l = label(vox);
            // Outlines: only where a pixel's neighbour (left, right, up,
            // down) is another label, and there at full strength.
            let mut opacity = p.window[2];
            if p.size[3] != 0 && l != 0 {
                let same = |d: usize, s: f32| {
                    p.inside([0, 1, 2].map(|a| cont[a] + s * p.m[d][a]))
                        .is_some_and(|n| label(n) == l)
                };
                let edge = !(same(0, 1.0) && same(0, -1.0) && same(1, 1.0) && same(1, -1.0));
                opacity = if edge { 1.0 } else { 0.0 };
            }
            if l >= vb_core::SEQUENTIAL_LABEL_BASE as u32 {
                c = mix(c, sequential_label_color(l, p.window[3]), opacity);
            } else if l != 0 {
                // unpack4x8unorm, as in the shader.
                let e = palette[l as usize];
                let u = |s: u32| ((e >> s) & 0xff) as f32 / 255.0;
                let a = u(24);
                if a > 0.0 {
                    c = mix(c, [u(0), u(8), u(16)], opacity * a);
                }
            }
        }
        // Voxel grid: a line where the next pixel right or down is another
        // voxel (exact for oblique planes too).
        if p.cross[2] > 0 {
            let other =
                |d: usize| (0..3).any(|a| ((cont[a] + p.m[d][a]) + ROUND).floor() != vox[a] as f32);
            if other(0) || other(1) {
                c = mix(c, [0.0; 3], p.cross[2] as f32 / 1000.0);
            }
        }
    }
    if crosshair_at([p.cross[0], p.cross[1]], x as i32, y as i32) {
        c = mix(c, CROSSHAIR, CROSSHAIR_ALPHA);
    }
    let q = |v: f32| (clamp01(v) * 255.0 + 0.5).floor() as u32;
    q(c[0]) | q(c[1]) << 8 | q(c[2]) << 16 | 255 << 24
}

#[cfg(test)]
mod rgb_tests {
    #[test]
    fn a_packed_colour_unpacks_to_its_channels() {
        assert_eq!(super::unpack_rgb(0xFF8000 as f32), [1.0, 128.0 / 255.0, 0.0]);
        assert_eq!(super::unpack_rgb(-3.0), [0.0; 3]);
    }
}
