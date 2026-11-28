//! Viewer state and interaction, independent of the UI toolkit.
//!
//! The GPUI shell only shows the image produced by [`Viewer::compose`] and
//! forwards input in *device pixels*. Everything that decides what is on
//! screen lives here, so it can be unit-tested and visually regression
//! tested without a window.

use vb_core::{Volume, Voxel};
use vb_render::{Colormap, Image, Plane, View};

/// Pixel rectangle in the composed frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x as f64
            && y >= self.y as f64
            && x < (self.x + self.w) as f64
            && y < (self.y + self.h) as f64
    }
}

/// 2×2 grid: axial | coronal / sagittal | info.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub panes: [(Plane, Rect); 3],
    pub info: Rect,
}

pub const GAP: u32 = 2;
pub const BACKGROUND: [u8; 4] = [24, 24, 28, 255];

impl Layout {
    pub fn new(width: u32, height: u32) -> Self {
        let w0 = width.saturating_sub(GAP) / 2;
        let h0 = height.saturating_sub(GAP) / 2;
        let (x1, y1) = (w0 + GAP, h0 + GAP);
        let (w1, h1) = (width.saturating_sub(x1), height.saturating_sub(y1));
        Self {
            panes: [
                (
                    Plane::Axial,
                    Rect {
                        x: 0,
                        y: 0,
                        w: w0,
                        h: h0,
                    },
                ),
                (
                    Plane::Coronal,
                    Rect {
                        x: x1,
                        y: 0,
                        w: w1,
                        h: h0,
                    },
                ),
                (
                    Plane::Sagittal,
                    Rect {
                        x: 0,
                        y: y1,
                        w: w0,
                        h: h1,
                    },
                ),
            ],
            info: Rect {
                x: x1,
                y: y1,
                w: w1,
                h: h1,
            },
        }
    }

    pub fn pane_at(&self, x: f64, y: f64) -> Option<(Plane, Rect)> {
        self.panes.iter().copied().find(|(_, r)| r.contains(x, y))
    }
}

fn add(a: [f64; 3], b: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normal(plane: Plane) -> [f64; 3] {
    match plane {
        Plane::Axial => [0.0, 0.0, 1.0],
        Plane::Coronal => [0.0, 1.0, 0.0],
        Plane::Sagittal => [1.0, 0.0, 0.0],
    }
}

/// Everything that determines the picture.
pub struct Viewer {
    pub image: Volume<f32>,
    pub labels: Option<Volume<u16>>,
    /// Crosshair position, world mm.
    pub cursor: [f64; 3],
    /// Point the panes are centred on (in-plane), world mm.
    pub pan: [f64; 3],
    /// 1 = whole volume fits the pane.
    pub zoom: f64,
    pub window: (f32, f32),
    pub colormap: Colormap,
    pub label_opacity: f32,
    pub show_labels: bool,
    /// Largest world extent of the volume, mm.
    extent: f64,
    step: f64,
}

impl Viewer {
    pub fn new(image: Volume<f32>, labels: Option<Volume<u16>>) -> Self {
        let [nx, ny, nz] = image.dims.0.map(|d| d as f64 - 1.0);
        let corners: Vec<[f64; 3]> = (0..8)
            .map(|c| {
                image.affine.apply([
                    if c & 1 != 0 { nx } else { 0.0 },
                    if c & 2 != 0 { ny } else { 0.0 },
                    if c & 4 != 0 { nz } else { 0.0 },
                ])
            })
            .collect();
        let lo = [0, 1, 2].map(|a| corners.iter().map(|p| p[a]).fold(f64::INFINITY, f64::min));
        let hi = [0, 1, 2].map(|a| {
            corners
                .iter()
                .map(|p| p[a])
                .fold(f64::NEG_INFINITY, f64::max)
        });
        let center = [0, 1, 2].map(|a| (lo[a] + hi[a]) / 2.0);
        let extent = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max).max(1.0);
        let step = image
            .spacing()
            .iter()
            .cloned()
            .fold(f64::INFINITY, f64::min);
        let window = auto_window(&image);
        Self {
            image,
            labels,
            cursor: center,
            pan: center,
            zoom: 1.0,
            window,
            colormap: Colormap::Gray,
            label_opacity: 0.45,
            show_labels: true,
            extent: extent * 1.05,
            step,
        }
    }

    /// The view shown in `rect` for `plane`.
    pub fn view(&self, plane: Plane, rect: Rect) -> View {
        let n = normal(plane);
        let center = add(
            self.pan,
            n,
            dot([0, 1, 2].map(|a| self.cursor[a] - self.pan[a]), n),
        );
        let mm = self.extent / (rect.w.min(rect.h).max(1) as f64) / self.zoom;
        let mut v = View::orthogonal(plane, center, mm, rect.w.max(1), rect.h.max(1));
        v.window = self.window;
        v.colormap = self.colormap;
        v.label_opacity = if self.show_labels {
            self.label_opacity
        } else {
            0.0
        };
        v.crosshair = Some(self.cursor);
        v
    }

    /// Click or drag at device pixel `(x, y)`: move the crosshair there.
    pub fn point(&mut self, layout: &Layout, x: f64, y: f64) -> bool {
        let Some((plane, r)) = layout.pane_at(x, y) else {
            return false;
        };
        let view = self.view(plane, r);
        self.cursor = view.pixel_to_world((x - r.x as f64).floor(), (y - r.y as f64).floor());
        true
    }

    /// Scroll over a pane: move through slices of that pane.
    pub fn scroll(&mut self, layout: &Layout, x: f64, y: f64, slices: i32) -> bool {
        let Some((plane, _)) = layout.pane_at(x, y) else {
            return false;
        };
        self.cursor = add(self.cursor, normal(plane), slices as f64 * self.step);
        true
    }

    /// Zoom towards the crosshair.
    pub fn zoom_by(&mut self, factor: f64) {
        self.zoom = (self.zoom * factor).clamp(0.5, 64.0);
        self.pan = self.cursor;
    }

    pub fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.pan = self.volume_center();
    }

    fn volume_center(&self) -> [f64; 3] {
        let d = self.image.dims.0.map(|d| (d as f64 - 1.0) / 2.0);
        self.image.affine.apply(d)
    }

    /// Voxel under the crosshair, if inside the volume.
    pub fn cursor_voxel(&self) -> Option<Voxel> {
        let inv = self.image.affine.inverse()?;
        let v = inv.apply(self.cursor).map(|x| (x + 0.5).floor() as i64);
        self.image.dims.contains(v).then(|| v.map(|x| x as u32))
    }

    pub fn status(&self) -> String {
        let c = self.cursor;
        let mut s = format!("world  {:7.2} {:7.2} {:7.2} mm\n", c[0], c[1], c[2]);
        match self.cursor_voxel() {
            Some(v) => {
                s += &format!(
                    "voxel  {} {} {}\nvalue  {:.1}",
                    v[0],
                    v[1],
                    v[2],
                    self.image.get(v)
                );
                if let Some(l) = &self.labels {
                    s += &format!("\nlabel  {}", l.get(v));
                }
            }
            None => s += "outside volume",
        }
        s += &format!(
            "\nwindow {:.0} – {:.0}\nzoom   {:.2}×",
            self.window.0, self.window.1, self.zoom
        );
        s
    }

    /// Render the whole frame. `render` draws one pane (GPU or CPU).
    pub fn compose(
        &self,
        width: u32,
        height: u32,
        mut render: impl FnMut(&View) -> Image,
    ) -> Image {
        let layout = Layout::new(width, height);
        let mut out = Image {
            width,
            height,
            rgba: BACKGROUND.repeat((width * height) as usize),
        };
        for (plane, r) in layout.panes {
            if r.w == 0 || r.h == 0 {
                continue;
            }
            let pane = render(&self.view(plane, r));
            for y in 0..r.h {
                let src = (4 * y * r.w) as usize;
                let dst = (4 * ((r.y + y) * width + r.x)) as usize;
                out.rgba[dst..dst + 4 * r.w as usize]
                    .copy_from_slice(&pane.rgba[src..src + 4 * r.w as usize]);
            }
        }
        out
    }

    /// CPU rendering of the whole frame.
    pub fn compose_cpu(&self, width: u32, height: u32) -> Image {
        let labels = self.labels.as_ref().filter(|_| self.show_labels);
        self.compose(width, height, |v| {
            vb_render::render_cpu(&self.image, labels, v)
        })
    }
}

/// 0.5–99.5 percentile window of the image (sampled), robust to MP2RAGE's
/// salt-and-pepper background.
pub fn auto_window(image: &Volume<f32>) -> (f32, f32) {
    let stride = (image.data.len() / 200_000).max(1);
    let mut s: Vec<f32> = image
        .data
        .iter()
        .step_by(stride)
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    if s.is_empty() {
        return (0.0, 1.0);
    }
    s.sort_unstable_by(f32::total_cmp);
    let q = |p: f64| s[((s.len() - 1) as f64 * p) as usize];
    let (lo, hi) = (q(0.005), q(0.995));
    if hi > lo { (lo, hi) } else { (lo, lo + 1.0) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vb_core::synthetic::mp2rage_phantom;

    fn viewer() -> Viewer {
        let (img, lab) = mp2rage_phantom();
        Viewer::new(img, Some(lab))
    }

    #[test]
    fn layout_is_a_2x2_grid() {
        let l = Layout::new(802, 602);
        assert_eq!(
            l.panes[0].1,
            Rect {
                x: 0,
                y: 0,
                w: 400,
                h: 300
            }
        );
        assert_eq!(
            l.panes[1].1,
            Rect {
                x: 402,
                y: 0,
                w: 400,
                h: 300
            }
        );
        assert_eq!(
            l.panes[2].1,
            Rect {
                x: 0,
                y: 302,
                w: 400,
                h: 300
            }
        );
        assert_eq!(l.pane_at(401.0, 10.0), None, "gap");
        assert_eq!(l.pane_at(500.0, 500.0), None, "info pane");
    }

    #[test]
    fn clicking_moves_crosshair_within_the_plane() {
        let mut v = viewer();
        let l = Layout::new(600, 600);
        let z0 = v.cursor[2];
        let (_, r) = l.panes[0]; // axial
        // Click right of and above centre.
        assert!(v.point(&l, (r.w / 2 + 40) as f64, (r.h / 2 - 20) as f64));
        assert_eq!(v.cursor[2], z0, "axial click keeps z");
        let mm = v.view(Plane::Axial, r).mm_per_pixel;
        assert!((v.cursor[0] - (v.pan[0] + 40.5 * mm)).abs() < mm);
        assert!(v.cursor[1] > v.pan[1], "up on screen is anterior");

        // The crosshair is drawn where we clicked.
        let view = v.view(Plane::Axial, r);
        assert_eq!(
            view.world_to_pixel(v.cursor),
            ((r.w / 2 + 40) as i64, (r.h / 2 - 20) as i64)
        );
    }

    #[test]
    fn scrolling_moves_through_slices() {
        let mut v = viewer();
        let l = Layout::new(600, 600);
        let before = v.cursor_voxel().unwrap();
        let (_, r) = l.panes[2]; // sagittal
        v.scroll(&l, (r.x + 5) as f64, (r.y + 5) as f64, 3);
        let after = v.cursor_voxel().unwrap();
        // Sagittal normal is world x; the grid is rotated 12° so voxel i changes most.
        assert!(after[0] > before[0]);
        assert_eq!(after[2], before[2]);
    }

    #[test]
    fn zoom_centres_on_crosshair() {
        let mut v = viewer();
        let l = Layout::new(600, 600);
        v.point(&l, 50.0, 60.0);
        v.zoom_by(4.0);
        let (_, r) = l.panes[0];
        let (x, y) = v.view(Plane::Axial, r).world_to_pixel(v.cursor);
        assert!((x - (r.w / 2) as i64).abs() <= 1 && (y - (r.h / 2) as i64).abs() <= 1);
    }

    #[test]
    fn auto_window_ignores_extremes() {
        let v = viewer();
        let (lo, hi) = auto_window(&v.image);
        let (min, max) = v.image.range();
        assert!(
            lo > min && hi < max && hi > 3000.0,
            "{lo} {hi} ({min} {max})"
        );
    }
}
