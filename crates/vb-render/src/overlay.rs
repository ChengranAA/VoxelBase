//! Statistical overlays composited over a rendered slice.
//!
//! A slice is first rendered as usual (underlay, labels, crosshair). Each
//! overlay layer is then resampled from its own grid onto the slice's
//! pixels and blended on top, bottom layer first. Overlays are usually
//! functional maps on a coarser grid than the anatomy, so they are not part
//! of the GPU brick pool: the pass is cheap (one sample per pixel and layer)
//! and its output is exactly what the screen shows.
//!
//! Threshold model (after AFNI):
//! * `sign` picks positive, negative or both tails;
//! * `|v| >= threshold` is shown in full, coloured by where `|v|` lies
//!   between `threshold` and `max`;
//! * below threshold, `Edge::Hard` hides the value, `Edge::Fade` keeps it
//!   faintly (opacity falling with the square of `|v| / threshold`) and
//!   draws a thin light line along the edge of the supra-threshold region.
//!
//! Crosshair pixels are never painted over.

use rayon::prelude::*;
use vb_core::IntensitySource;

use crate::image::Image;
use crate::shade::ROUND;
use crate::view::View;

/// Colour map of an overlay. Each has a positive ramp and a companion
/// negative ramp, both running dark → light, so luminance rises with |v|.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OverlayMap {
    Hot,
    Coolwarm,
    Viridis,
    Magma,
}

impl OverlayMap {
    pub const ALL: [OverlayMap; 4] = [Self::Hot, Self::Coolwarm, Self::Viridis, Self::Magma];

    /// Upper-case display name (interface labels are mono capitals).
    pub fn name(self) -> &'static str {
        match self {
            Self::Hot => "HOT",
            Self::Coolwarm => "COOLWARM",
            Self::Viridis => "VIRIDIS",
            Self::Magma => "MAGMA",
        }
    }

    /// The next map, for cycling with one key.
    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|&m| m == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    fn stops(self, positive: bool) -> &'static [[u8; 3]; 4] {
        match (self, positive) {
            (Self::Hot, true) => &[
                [0x7A, 0x1A, 0x0C],
                [0xE0, 0x52, 0x1F],
                [0xFF, 0xB3, 0x47],
                [0xFF, 0xF1, 0xC9],
            ],
            (Self::Hot, false) => &[
                [0x0C, 0x2A, 0x6B],
                [0x2F, 0x66, 0xD8],
                [0x7F, 0xB2, 0xFF],
                [0xE1, 0xEE, 0xFF],
            ],
            (Self::Coolwarm, true) => &[
                [0x6E, 0x1F, 0x14],
                [0xC8, 0x55, 0x3D],
                [0xEE, 0x9A, 0x7A],
                [0xF7, 0xD3, 0xC2],
            ],
            (Self::Coolwarm, false) => &[
                [0x16, 0x30, 0x6E],
                [0x3B, 0x6B, 0xD0],
                [0x8A, 0xAE, 0xEF],
                [0xD6, 0xE2, 0xFA],
            ],
            (Self::Viridis, true) => &[
                [0x3B, 0x52, 0x8B],
                [0x21, 0x91, 0x8C],
                [0x5E, 0xC9, 0x62],
                [0xFD, 0xE7, 0x25],
            ],
            (Self::Viridis, false) => &[
                [0x44, 0x01, 0x54],
                [0x46, 0x32, 0x7E],
                [0x36, 0x5C, 0x8D],
                [0x27, 0x7F, 0x8E],
            ],
            (Self::Magma, true) => &[
                [0x51, 0x12, 0x7C],
                [0xB7, 0x37, 0x79],
                [0xFC, 0x89, 0x61],
                [0xFC, 0xFD, 0xBF],
            ],
            (Self::Magma, false) => &[
                [0x1A, 0x0A, 0x3A],
                [0x2C, 0x11, 0x5F],
                [0x51, 0x12, 0x7C],
                [0x72, 0x1F, 0x81],
            ],
        }
    }

    /// Colour at `t` in 0..=1 along the positive or negative ramp.
    pub fn color(self, positive: bool, t: f32) -> [u8; 3] {
        let s = self.stops(positive);
        let f = t.clamp(0.0, 1.0) * 3.0;
        let i = (f.floor() as usize).min(2);
        let w = f - i as f32;
        [0, 1, 2].map(|c| (s[i][c] as f32 * (1.0 - w) + s[i + 1][c] as f32 * w).round() as u8)
    }
}

/// Which tails of the overlay are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sign {
    Both,
    Positive,
    Negative,
}

impl Sign {
    pub fn allows(self, v: f32) -> bool {
        match self {
            Self::Both => v != 0.0,
            Self::Positive => v > 0.0,
            Self::Negative => v < 0.0,
        }
    }

    /// ± → + → − → ±.
    pub fn next(self) -> Self {
        match self {
            Self::Both => Self::Positive,
            Self::Positive => Self::Negative,
            Self::Negative => Self::Both,
        }
    }
}

/// What happens below threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Edge {
    /// Hidden.
    Hard,
    /// Faint, with a light line along the threshold boundary.
    Fade,
}

/// How the overlay grid is sampled at a pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sampling {
    Nearest,
    /// Trilinear; smooth threshold boundaries when the overlay is coarse.
    Linear,
}

/// Display settings of one overlay layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayStyle {
    pub map: OverlayMap,
    /// Smallest |value| shown in full.
    pub threshold: f32,
    /// |value| at the light end of the ramp.
    pub max: f32,
    pub sign: Sign,
    pub edge: Edge,
    /// Opacity of supra-threshold values, 0..=1.
    pub opacity: f32,
    pub sampling: Sampling,
}

impl Default for OverlayStyle {
    fn default() -> Self {
        Self {
            map: OverlayMap::Hot,
            threshold: 3.1,
            max: 8.0,
            sign: Sign::Both,
            edge: Edge::Fade,
            opacity: 0.9,
            sampling: Sampling::Linear,
        }
    }
}

/// Opacity of a faded sub-threshold value relative to `opacity`.
const FADE: f32 = 0.6;
/// How far the boundary line is mixed towards paper white.
const OUTLINE: f32 = 0.55;
/// Where the ramp starts at threshold: past its darkest stop, so the edge
/// of a blob reads as colour rather than as a dark smudge on grey.
const RAMP_START: f32 = 0.3;
const PAPER: [f32; 3] = [0xF4 as f32, 0xF4 as f32, 0xF4 as f32];

/// One overlay layer: a volume and how to show it.
pub struct Overlay<'a> {
    pub source: &'a dyn IntensitySource,
    pub style: OverlayStyle,
}

/// Value of `source` at continuous voxel coordinate `c`, if inside.
fn sample(source: &dyn IntensitySource, c: [f32; 3], sampling: Sampling) -> Option<f32> {
    let d = source.dims().0;
    match sampling {
        Sampling::Nearest => {
            let v = c.map(|x| (x + ROUND).floor());
            (0..3)
                .all(|a| v[a] >= 0.0 && v[a] < d[a] as f32)
                .then(|| source.value(v.map(|x| x as u32)))
        }
        Sampling::Linear => {
            // Inside means within half a voxel of the grid, like Nearest.
            if (0..3).any(|a| c[a] < -0.5 || c[a] >= d[a] as f32 - 0.5) {
                return None;
            }
            let base = [0, 1, 2].map(|a| c[a].floor().clamp(0.0, (d[a] - 1) as f32));
            let w = [0, 1, 2].map(|a| (c[a] - base[a]).clamp(0.0, 1.0));
            let at = |o: [u32; 3]| {
                let v = [0, 1, 2].map(|a| (base[a] as u32 + o[a]).min(d[a] - 1));
                source.value(v)
            };
            let mut acc = 0.0;
            for k in 0..2u32 {
                for j in 0..2u32 {
                    for i in 0..2u32 {
                        let f = [i, j, k];
                        let wt: f32 = (0..3)
                            .map(|a| if f[a] == 1 { w[a] } else { 1.0 - w[a] })
                            .product();
                        if wt > 0.0 {
                            acc += wt * at(f);
                        }
                    }
                }
            }
            Some(acc)
        }
    }
}

/// Per-pixel result of one layer before blending.
#[derive(Clone, Copy)]
struct Hit {
    rgb: [u8; 3],
    alpha: f32,
    supra: bool,
}

/// The slice colour of a supra-threshold value under `style` (None at or
/// below threshold, of the hidden sign, or not finite): what a surface
/// shows for the same map.
pub fn supra_color(v: f32, s: &OverlayStyle) -> Option<[u8; 3]> {
    hit(v, s).filter(|h| h.supra).map(|h| h.rgb)
}

/// Classify one value under `style`.
fn hit(v: f32, s: &OverlayStyle) -> Option<Hit> {
    if !v.is_finite() || !s.sign.allows(v) {
        return None;
    }
    let a = v.abs();
    let thr = s.threshold.max(0.0);
    let positive = v > 0.0;
    if a >= thr {
        let t = (a - thr) / (s.max - thr).max(1e-12);
        let t = RAMP_START + (1.0 - RAMP_START) * t.clamp(0.0, 1.0);
        return Some(Hit {
            rgb: s.map.color(positive, t),
            alpha: s.opacity.clamp(0.0, 1.0),
            supra: true,
        });
    }
    match s.edge {
        Edge::Hard => None,
        Edge::Fade => {
            let r = a / thr;
            Some(Hit {
                rgb: s.map.color(positive, RAMP_START),
                alpha: s.opacity.clamp(0.0, 1.0) * FADE * r * r,
                supra: false,
            })
        }
    }
}

/// Blend `layers` (bottom first) over `img`, rendered for `view`.
pub fn composite(img: &mut Image, view: &View, layers: &[Overlay]) {
    assert_eq!(
        (img.width, img.height),
        (view.width, view.height),
        "image is not this view"
    );
    let cross = view.crosshair_pixel();
    let (w, h) = (view.width as usize, view.height as usize);
    for layer in layers {
        let m = view.pixel_to_voxel(&layer.source.affine());
        let style = layer.style;
        let hits: Vec<Option<Hit>> = (0..h)
            .into_par_iter()
            .flat_map_iter(|y| {
                (0..w).map(move |x| {
                    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let c = [0, 1, 2].map(|a| m[0][a] * fx + m[1][a] * fy + m[2][a]);
                    sample(layer.source, c, style.sampling).and_then(|v| hit(v, &style))
                })
            })
            .collect();
        let supra = |x: i64, y: i64| {
            x >= 0
                && y >= 0
                && (x as usize) < w
                && (y as usize) < h
                && hits[y as usize * w + x as usize].is_some_and(|h| h.supra)
        };
        let (px, _) = img.rgba.as_chunks_mut::<4>();
        px.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, p) in row.iter_mut().enumerate() {
                if crate::shade::crosshair_at(cross, x as i32, y as i32) {
                    continue;
                }
                let Some(hp) = hits[y * w + x] else { continue };
                let mut c = [0, 1, 2].map(|i| p[i] as f32);
                if hp.alpha > 0.0 {
                    c = [0, 1, 2].map(|i| c[i] + (hp.rgb[i] as f32 - c[i]) * hp.alpha);
                }
                if style.edge == Edge::Fade && hp.supra {
                    let (xi, yi) = (x as i64, y as i64);
                    let edge = !supra(xi - 1, yi)
                        || !supra(xi + 1, yi)
                        || !supra(xi, yi - 1)
                        || !supra(xi, yi + 1);
                    if edge {
                        c = [0, 1, 2].map(|i| c[i] + (PAPER[i] - c[i]) * OUTLINE);
                    }
                }
                for i in 0..3 {
                    p[i] = c[i].round().clamp(0.0, 255.0) as u8;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Plane, render_cpu};
    use vb_core::{Affine, Dims, Volume};

    /// 8×8×1 underlay at mid grey and an overlay on the same grid.
    fn scene(values: &[([u32; 2], f32)]) -> (Volume<f32>, Volume<f32>, View) {
        let under = Volume::filled(Dims([8, 8, 1]), Affine::IDENTITY, 0.5f32);
        let mut over = Volume::filled(Dims([8, 8, 1]), Affine::IDENTITY, 0f32);
        for &([i, j], v) in values {
            over.set([i, j, 0], v);
        }
        let view = View::orthogonal(Plane::Axial, [3.5, 3.5, 0.0], 1.0, 8, 8);
        (under, over, view)
    }

    /// Screen pixel of voxel (i, j) in `scene` (screen-down is −y).
    fn px(i: u32, j: u32) -> (u32, u32) {
        (i, 7 - j)
    }

    fn style(edge: Edge) -> OverlayStyle {
        OverlayStyle {
            threshold: 3.0,
            max: 6.0,
            edge,
            sampling: Sampling::Nearest,
            ..Default::default()
        }
    }

    fn draw(under: &Volume<f32>, over: &Volume<f32>, view: &View, s: OverlayStyle) -> Image {
        let mut img = render_cpu(under, None, view);
        composite(
            &mut img,
            view,
            &[Overlay {
                source: over,
                style: s,
                cut: None,
            }],
        );
        img
    }

    #[test]
    fn hard_threshold_hides_sub_threshold_values() {
        let (u, o, v) = scene(&[([1, 1], 1.0), ([5, 5], 5.0)]);
        let base = render_cpu(&u, None, &v);
        let img = draw(&u, &o, &v, style(Edge::Hard));
        let (x, y) = px(1, 1);
        assert_eq!(img.pixel(x, y), base.pixel(x, y));
        let (x, y) = px(5, 5);
        assert_ne!(img.pixel(x, y), base.pixel(x, y));
    }

    #[test]
    fn sign_selects_a_tail() {
        let (u, o, v) = scene(&[([2, 2], 5.0), ([5, 5], -5.0)]);
        let base = render_cpu(&u, None, &v);
        let s = OverlayStyle {
            sign: Sign::Positive,
            ..style(Edge::Hard)
        };
        let img = draw(&u, &o, &v, s);
        let (x, y) = px(5, 5);
        assert_eq!(img.pixel(x, y), base.pixel(x, y));
        let (x, y) = px(2, 2);
        assert_ne!(img.pixel(x, y), base.pixel(x, y));
        // Positive and negative tails use different ramps.
        let both = draw(&u, &o, &v, style(Edge::Hard));
        let (a, b) = (px(2, 2), px(5, 5));
        assert_ne!(both.pixel(a.0, a.1), both.pixel(b.0, b.1));
    }

    #[test]
    fn fade_keeps_sub_threshold_values_faint_and_outlines_the_edge() {
        // A 3×3 supra block with a sub-threshold voxel beside it.
        let mut vals: Vec<_> = (2..5)
            .flat_map(|i| (2..5).map(move |j| ([i, j], 5.0)))
            .collect();
        vals.push(([6, 3], 2.0));
        let (u, o, v) = scene(&vals);
        let base = render_cpu(&u, None, &v);
        let img = draw(&u, &o, &v, style(Edge::Fade));
        let diff = |p: [u8; 4], q: [u8; 4]| (0..3).map(|i| p[i].abs_diff(q[i]) as u32).sum::<u32>();
        let (sx, sy) = px(6, 3);
        let faint = diff(img.pixel(sx, sy), base.pixel(sx, sy));
        let (cx, cy) = px(3, 3);
        let full = diff(img.pixel(cx, cy), base.pixel(cx, cy));
        assert!(faint > 0 && faint < full, "faint {faint} full {full}");
        // Edge of the block is lighter than its centre (outline towards paper).
        let (ex, ey) = px(2, 3);
        let lum = |p: [u8; 4]| p[0] as u32 + p[1] as u32 + p[2] as u32;
        assert!(lum(img.pixel(ex, ey)) > lum(img.pixel(cx, cy)));
    }

    #[test]
    fn crosshair_is_never_covered() {
        let vals: Vec<_> = (0..8)
            .flat_map(|i| (0..8).map(move |j| ([i, j], 6.0)))
            .collect();
        let (u, o, mut v) = scene(&vals);
        v.crosshair = Some([3.0, 3.0, 0.0]);
        let base = render_cpu(&u, None, &v);
        let img = draw(&u, &o, &v, style(Edge::Hard));
        let [cx, cy] = v.crosshair_pixel();
        let base_without_crosshair = {
            let mut view = v;
            view.crosshair = None;
            draw(&u, &o, &view, style(Edge::Hard))
        };
        assert_eq!(
            img.pixel(cx as u32, cy as u32),
            base.pixel(cx as u32, cy as u32)
        );
        let gap = (cx + 3) as u32;
        assert_eq!(
            img.pixel(gap, cy as u32),
            base_without_crosshair.pixel(gap, cy as u32)
        );
        assert_ne!(img.pixel(gap, cy as u32), base.pixel(gap, cy as u32));
    }

    #[test]
    fn overlay_on_a_coarser_grid_lands_in_world_space() {
        // Underlay 1 mm, overlay 2 mm: overlay voxel (1, 1) is centred at 2 mm
        // and covers world 1..3 mm, i.e. underlay voxels 1 and 2.
        let under = Volume::filled(Dims([8, 8, 1]), Affine::IDENTITY, 0.5f32);
        let mut over = Volume::filled(Dims([4, 4, 1]), Affine::from_spacing([2.0, 2.0, 1.0]), 0f32);
        over.set([1, 1, 0], 5.0);
        let view = View::orthogonal(Plane::Axial, [3.5, 3.5, 0.0], 1.0, 8, 8);
        let base = render_cpu(&under, None, &view);
        let img = draw(&under, &over, &view, style(Edge::Hard));
        for (i, j, on) in [(1, 1, true), (2, 2, true), (0, 0, false), (3, 3, false)] {
            let (x, y) = px(i, j);
            assert_eq!(img.pixel(x, y) != base.pixel(x, y), on, "voxel {i},{j}");
        }
    }

    #[test]
    fn ramps_get_lighter_with_magnitude() {
        let lum = |c: [u8; 3]| 0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32;
        for m in OverlayMap::ALL {
            for pos in [true, false] {
                let l: Vec<f32> = (0..=10)
                    .map(|k| lum(m.color(pos, k as f32 / 10.0)))
                    .collect();
                assert!(
                    l.windows(2).all(|w| w[1] >= w[0] - 0.5),
                    "{m:?} {pos}: {l:?}"
                );
            }
        }
    }

    #[test]
    fn linear_sampling_is_smooth_and_stays_inside() {
        let mut o = Volume::filled(Dims([2, 1, 1]), Affine::IDENTITY, 0f32);
        o.set([1, 0, 0], 4.0);
        assert_eq!(sample(&o, [0.5, 0.0, 0.0], Sampling::Linear), Some(2.0));
        assert_eq!(sample(&o, [-0.6, 0.0, 0.0], Sampling::Linear), None);
        assert_eq!(sample(&o, [1.4, 0.0, 0.0], Sampling::Linear), Some(4.0));
    }
}
