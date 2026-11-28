//! Screen layout in device pixels, following the design grid.
//!
//! Logical sizes (multiplied by the display scale):
//!
//! ```text
//! ┌──────────────────── header 50 ─────────────────────┐   margin 10 all round,
//! ├─rail 62─┬──── viewports (2×2, gap 10) ──┬─ inspector ┤   gap 10 between blocks
//! │         │ ┌ title 30 ┐ ┌ title 30 ┐     │    318     │
//! │         │ │  image   │ │  image   │     │            │
//! │         │ └──────────┘ └──────────┘     │            │
//! │         │ ┌ title 30 ┐ ┌ 3D (later) ┐   │            │
//! ├─────────┴──────────── footer 32 ──────────────────────┤
//! ```
//!
//! Images never sit under any overlay: titles are a strip above each image.

use vb_render::Plane;

/// Design constants, logical px.
pub mod chrome {
    pub const MARGIN: f64 = 10.0;
    pub const GAP: f64 = 10.0;
    pub const HEADER_H: f64 = 50.0;
    pub const RAIL_W: f64 = 62.0;
    pub const INSPECTOR_W: f64 = 318.0;
    pub const FOOTER_H: f64 = 32.0;
    pub const PANE_HEAD: f64 = 30.0;
    pub const PANE_BORDER: f64 = 1.0;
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
    pub inspector: Rect,
    pub footer: Rect,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

/// Window background behind the panels: neutral grey #1A1C1F.
pub const BACKGROUND: [u8; 4] = [26, 28, 31, 255];

impl Layout {
    /// Layout at scale 1 (one device pixel per logical pixel).
    pub fn new(width: u32, height: u32) -> Self {
        Self::scaled(width, height, 1.0)
    }

    pub fn scaled(width: u32, height: u32, scale: f64) -> Self {
        use chrome::*;
        let s = scale;
        let (w, h) = (width as f64, height as f64);
        let m = MARGIN * s;
        let g = GAP * s;
        let header = Rect::from_f(m, m, w - m, m + HEADER_H * s);
        let footer = Rect::from_f(m, h - m - FOOTER_H * s, w - m, h - m);
        let top = m + HEADER_H * s + g;
        let bottom = h - m - FOOTER_H * s - g;
        let rail = Rect::from_f(m, top, m + RAIL_W * s, bottom);
        let inspector = Rect::from_f(w - m - INSPECTOR_W * s, top, w - m, bottom);
        let (vx0, vx1) = (m + RAIL_W * s + g, w - m - INSPECTOR_W * s - g);
        let (vy0, vy1) = (top, bottom);
        let cw = ((vx1 - vx0 - g) / 2.0).max(0.0);
        let chh = ((vy1 - vy0 - g) / 2.0).max(0.0);
        let cell = |col: f64, row: f64| {
            let x0 = vx0 + col * (cw + g);
            let y0 = vy0 + row * (chh + g);
            Rect::from_f(x0, y0, x0 + cw, y0 + chh)
        };
        let frames = [
            cell(0.0, 0.0),
            cell(1.0, 0.0),
            cell(0.0, 1.0),
            cell(1.0, 1.0),
        ];
        let image = |f: Rect| {
            let b = PANE_BORDER * s;
            Rect::from_f(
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
        assert_eq!(
            l.header,
            Rect {
                x: 10,
                y: 10,
                w: 1420,
                h: 50
            }
        );
        assert_eq!(
            l.rail,
            Rect {
                x: 10,
                y: 70,
                w: 62,
                h: 778
            }
        );
        assert_eq!(
            l.inspector,
            Rect {
                x: 1112,
                y: 70,
                w: 318,
                h: 778
            }
        );
        assert_eq!(
            l.footer,
            Rect {
                x: 10,
                y: 858,
                w: 1420,
                h: 32
            }
        );
        // Viewports between rail and inspector, 2×2 with 10 px gaps.
        assert_eq!(l.frames[0].x, 82);
        assert_eq!(l.frames[1].x + l.frames[1].w, 1102);
        assert_eq!(l.frames[2].y + l.frames[2].h, 848);
        assert_eq!(l.frames[1].x - (l.frames[0].x + l.frames[0].w), 10);
        // Image = frame minus title strip and border.
        let (_, ax) = l.panes[0];
        assert_eq!((ax.x, ax.y), (83, 100));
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
