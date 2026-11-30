//! Screen layout in device pixels, following the design grid.
//!
//! Logical sizes (multiplied by the display scale), the layout of the
//! "Balanced workspace" board: a slim header and rail, a narrow inspector,
//! and a quiet 24 px status line without a panel under everything.
//!
//! ```text
//! ┌──────────────────── header 44 ─────────────────────┐   margin 8 all round,
//! ├rail 48┬──── viewports (2×2, gap 8) ───┬─ inspector ┤   gap 8 between blocks
//! │       │ ┌ title 26 ┐ ┌ title 26 ┐     │    328     │
//! │       │ │  image   │ │  image   │     │            │
//! │       │ └──────────┘ └──────────┘     │            │
//! │       │ ┌ title 26 ┐ ┌ 3D        ┐    │            │
//! ├───────┴──────── status line 24 ───────┴────────────┤
//! ```
//!
//! Images never sit under any overlay: titles are a strip above each image.

use vb_render::Plane;

/// Design constants, logical px.
pub mod chrome {
    pub const MARGIN: f64 = 8.0;
    pub const GAP: f64 = 8.0;
    pub const HEADER_H: f64 = 44.0;
    pub const RAIL_W: f64 = 48.0;
    pub const INSPECTOR_W: f64 = 328.0;
    pub const PANE_HEAD: f64 = 26.0;
    /// The status line: text on the ground, no panel.
    pub const FOOTER_H: f64 = 24.0;
    pub const PANE_BORDER: f64 = 1.0;
    /// File navigator drawer, between the rail and the views.
    pub const DRAWER_W: f64 = 300.0;
}

/// Pixel rectangle in the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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

    fn from_f(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        let (x0, y0) = (x0.round().max(0.0), y0.round().max(0.0));
        let (x1, y1) = (x1.round().max(x0), y1.round().max(y0));
        Rect {
            x: x0 as u32,
            y: y0 as u32,
            w: (x1 - x0) as u32,
            h: (y1 - y0) as u32,
        }
    }
}

/// Where everything goes, in device pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// Image area of each slice view (what the renderer draws).
    pub panes: [(Plane, Rect); 3],
    /// Frames of the four viewport cells (title strip + image); the 4th is
    /// reserved for the 3D view.
    pub frames: [Rect; 4],
    /// Image area of the 3D surface view (4th cell).
    pub surface: Rect,
    pub header: Rect,
    pub rail: Rect,
    /// File navigator (zero width when closed).
    pub drawer: Rect,
    /// 4D timeline under the views (zero height when none).
    pub timeline: Rect,
    pub inspector: Rect,
    /// The status line along the bottom.
    pub footer: Rect,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

/// Window ground behind the panels: ink #040404.
pub const BACKGROUND: [u8; 4] = [4, 4, 4, 255];

impl Layout {
    /// Layout at scale 1 (one device pixel per logical pixel).
    pub fn new(width: u32, height: u32) -> Self {
        Self::scaled(width, height, 1.0)
    }

    pub fn scaled(width: u32, height: u32, scale: f64) -> Self {
        Self::with_drawer(width, height, scale, false)
    }

    /// Layout with the file navigator open (`drawer`) or closed.
    pub fn with_drawer(width: u32, height: u32, scale: f64, drawer: bool) -> Self {
        Self::with_options(width, height, scale, drawer, 0.0, 0.0)
    }

    /// [`Layout::with_drawer`] leaving `top_inset` logical px free at the
    /// top (macOS: the transparent title bar with the traffic lights).
    /// `timeline` logical px are kept under the views for a 4D timeline.
    pub fn with_options(
        width: u32,
        height: u32,
        scale: f64,
        drawer: bool,
        top_inset: f64,
        timeline: f64,
    ) -> Self {
        use chrome::*;
        let s = scale;
        // Every edge on a whole logical pixel that is also a whole device
        // pixel: the toolkit rounds layout to logical pixels, and an image
        // moved or stretched by a fraction of a pixel is resampled (half
        // pixels, smeared voxel edges). At scale 1.5 that is every 2
        // logical px, at 1.25 every 4.
        let unit = (1..=8)
            .map(|n| n as f64)
            .find(|n| ((n * s) - (n * s).round()).abs() < 1e-6)
            .unwrap_or(1.0);
        let snap = |d: f64| ((d / s / unit).round() * unit * s).round();
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
            Rect::from_f(snap(x0), snap(y0), snap(x1), snap(y1))
        };
        let (w, h) = (width as f64, height as f64);
        let m = MARGIN * s;
        let g = GAP * s;
        let t = top_inset * s;
        let header = rect(m, t + m, w - m, t + m + HEADER_H * s);
        let top = t + m + HEADER_H * s + g;
        let footer = rect(m, h - m - FOOTER_H * s, w - m, h - m);
        let bottom = h - m - FOOTER_H * s - g;
        let rail = rect(m, top, m + RAIL_W * s, bottom);
        let inspector = rect(w - m - INSPECTOR_W * s, top, w - m, bottom);
        let dx0 = m + RAIL_W * s + g;
        let drawer_w = if drawer { DRAWER_W * s } else { 0.0 };
        let drawer = rect(dx0, top, dx0 + drawer_w, if drawer { bottom } else { top });
        let vx0 = if drawer_w > 0.0 {
            dx0 + drawer_w + g
        } else {
            dx0
        };
        let vx1 = w - m - INSPECTOR_W * s - g;
        let tl = timeline * s;
        let timeline = if tl > 0.0 {
            rect(vx0, bottom - tl, vx1, bottom)
        } else {
            rect(vx0, bottom, vx1, bottom)
        };
        let (vy0, vy1) = (top, if tl > 0.0 { bottom - tl - g } else { bottom });
        let cw = ((vx1 - vx0 - g) / 2.0).max(0.0);
        let chh = ((vy1 - vy0 - g) / 2.0).max(0.0);
        let cell = |col: f64, row: f64| {
            let x0 = vx0 + col * (cw + g);
            let y0 = vy0 + row * (chh + g);
            rect(x0, y0, x0 + cw, y0 + chh)
        };
        let frames = [
            cell(0.0, 0.0),
            cell(1.0, 0.0),
            cell(0.0, 1.0),
            cell(1.0, 1.0),
        ];
        let image = |f: Rect| {
            let b = PANE_BORDER * s;
            rect(
                f.x as f64 + b,
                f.y as f64 + PANE_HEAD * s,
                (f.x + f.w) as f64 - b,
                (f.y + f.h) as f64 - b,
            )
        };
        Self {
            panes: [
                (Plane::Axial, image(frames[0])),
                (Plane::Coronal, image(frames[1])),
                (Plane::Sagittal, image(frames[2])),
            ],
            surface: image(frames[3]),
            frames,
            header,
            rail,
            drawer,
            timeline,
            inspector,
            footer,
            width,
            height,
            scale,
        }
    }

    pub fn pane_at(&self, x: f64, y: f64) -> Option<(Plane, Rect)> {
        self.panes.iter().copied().find(|(_, r)| r.contains(x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_design_grid() {
        let l = Layout::new(1440, 900);
        let r = |x, y, w, h| Rect { x, y, w, h };
        assert_eq!(l.header, r(8, 8, 1424, 44));
        assert_eq!(l.rail, r(8, 60, 48, 800));
        assert_eq!(l.inspector, r(1104, 60, 328, 800));
        assert_eq!(l.footer, r(8, 868, 1424, 24));
        // Viewports between rail and inspector, 2×2 with 8 px gaps.
        assert_eq!(l.frames[0].x, 64);
        assert_eq!(l.frames[1].x + l.frames[1].w, 1096);
        // The views end a gap above the status line.
        assert_eq!(l.frames[2].y + l.frames[2].h, 860);
        assert_eq!(l.frames[1].x - (l.frames[0].x + l.frames[0].w), 8);
        // Image = frame minus title strip and border.
        let (_, ax) = l.panes[0];
        assert_eq!((ax.x, ax.y), (65, 86));
        assert_eq!(l.drawer.w, 0);
        // With the navigator open the views start after it.
        let d = Layout::with_drawer(1440, 900, 1.0, true);
        assert_eq!(d.drawer, r(64, 60, 300, 800));
        assert_eq!(d.frames[0].x, 372);
        assert_eq!(d.frames[1].x + d.frames[1].w, 1096);
        assert_eq!(ax.w, l.frames[0].w - 2);
        assert_eq!(
            l.pane_at(ax.x as f64 + 5.0, ax.y as f64 + 5.0).unwrap().0,
            Plane::Axial
        );
        assert_eq!(
            l.pane_at(ax.x as f64 + 5.0, ax.y as f64 - 5.0),
            None,
            "title strip"
        );
        assert_eq!(
            l.pane_at(l.frames[3].x as f64 + 50.0, l.frames[3].y as f64 + 50.0),
            None,
            "3D cell"
        );
    }

    #[test]
    fn scales_with_the_display() {
        let a = Layout::new(1000, 700);
        let b = Layout::scaled(2000, 1400, 2.0);
        for i in 0..3 {
            let (ra, rb) = (a.panes[i].1, b.panes[i].1);
            assert!((rb.x as i64 - 2 * ra.x as i64).abs() <= 1);
            assert!((rb.w as i64 - 2 * ra.w as i64).abs() <= 2);
        }
    }
}
