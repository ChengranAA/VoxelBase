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
    /// The inspector folded away: a rail as wide as the left one (board
    /// Column A).
    pub const COLUMN_RAIL_W: f64 = RAIL_W;
    /// Between the views and the inspector: wider than the other gaps, so
    /// the fold handle in it is not hit by mistake (board Column A).
    pub const COLUMN_GAP: f64 = 16.0;
    pub const PANE_HEAD: f64 = 26.0;
    /// The status line: text on the ground, no panel.
    pub const FOOTER_H: f64 = 24.0;
    pub const PANE_BORDER: f64 = 1.0;
    /// File navigator drawer, between the rail and the views.
    pub const DRAWER_W: f64 = 300.0;
    /// Narrower than this beside the drawer, the views stay where they are
    /// and the drawer floats over them (board Narrow A): a half-screen
    /// window with a folder open keeps its views instead of folding into
    /// the compact screen.
    pub const VIEWS_BESIDE_DRAWER: f64 = 240.0;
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
    /// The drawer floats over the views instead of pushing them aside
    /// (too narrow for both side by side; board Narrow A).
    pub drawer_floats: bool,
    /// 4D timeline under the views (zero height when none).
    pub timeline: Rect,
    pub inspector: Rect,
    /// The status line along the bottom.
    pub footer: Rect,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub arrangement: Arrangement,
    /// The slice pane drawn as a montage (Montage arrangement).
    pub montage: Option<Plane>,
    /// Image area of the paired image (Pair arrangement; else empty).
    pub pair: Rect,
    /// The neighbour strip under the views (K; else empty).
    pub strip: Rect,
}

/// What the large frame shows (board MainView): a slice, or 3D.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainView {
    Slice(Plane),
    Surface,
}

impl MainView {
    /// Its frame: 0–2 the slices, 3 the 3D view.
    pub fn frame(self) -> usize {
        match self {
            MainView::Slice(Plane::Axial) => 0,
            MainView::Slice(Plane::Coronal) => 1,
            MainView::Slice(Plane::Sagittal) => 2,
            MainView::Surface => 3,
        }
    }

    pub fn plane(self) -> Option<Plane> {
        match self {
            MainView::Slice(p) => Some(p),
            MainView::Surface => None,
        }
    }
}

impl From<Plane> for MainView {
    fn from(p: Plane) -> Self {
        MainView::Slice(p)
    }
}

/// How the view area is divided (board Layouts; the header's layout bar).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Arrangement {
    /// 2×2: three slices and 3D.
    #[default]
    Quad,
    /// 1+3: the current view large, the others in a column (BrainVoyager,
    /// Freeview).
    Main,
    /// The current view alone.
    Single,
    /// The current view as a grid of neighbouring slices (AFNI).
    Montage,
    /// Two images side by side: the image and the current layer, crosshair
    /// and zoom linked.
    Pair,
}

impl Arrangement {
    pub const ALL: [Arrangement; 5] = [
        Arrangement::Quad,
        Arrangement::Main,
        Arrangement::Single,
        Arrangement::Montage,
        Arrangement::Pair,
    ];

    /// Header tag.
    pub fn name(self) -> &'static str {
        match self {
            Arrangement::Quad => "2×2",
            Arrangement::Main => "1+3",
            Arrangement::Single => "SINGLE",
            Arrangement::Montage => "MONTAGE",
            Arrangement::Pair => "PAIR",
        }
    }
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
        Self::with_reveal(
            width,
            height,
            scale,
            if drawer { 1.0 } else { 0.0 },
            0.0,
            top_inset,
            timeline,
        )
    }

    /// [`Layout::with_options`] with the navigator `reveal` of the way open
    /// (0 closed … 1 open): the drawer keeps its full width while the views
    /// beside it make room by that fraction, so opening and closing ease
    /// the views aside instead of jumping (board Picks 04). `column` is how
    /// far the inspector is folded to its rail (0 open … 1 folded; board
    /// Column A): the views widen by that fraction.
    pub fn with_reveal(
        width: u32,
        height: u32,
        scale: f64,
        reveal: f64,
        column: f64,
        top_inset: f64,
        timeline: f64,
    ) -> Self {
        use chrome::*;
        let reveal = reveal.clamp(0.0, 1.0);
        let drawer = reveal > 0.0;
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
        let column = column.clamp(0.0, 1.0);
        let iw = (INSPECTOR_W + (COLUMN_RAIL_W - INSPECTOR_W) * column) * s;
        let inspector = rect(w - m - iw, top, w - m, bottom);
        let dx0 = m + RAIL_W * s + g;
        let drawer_w = if drawer { DRAWER_W * s } else { 0.0 };
        let drawer = rect(dx0, top, dx0 + drawer_w, if drawer { bottom } else { top });
        let vx1 = w - m - iw - COLUMN_GAP * s;
        let drawer_floats = drawer_w > 0.0 && vx1 - (dx0 + drawer_w + g) < VIEWS_BESIDE_DRAWER * s;
        let vx0 = if drawer_floats {
            dx0
        } else {
            dx0 + (drawer_w + g) * reveal
        };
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
            drawer_floats,
            timeline,
            inspector,
            footer,
            width,
            height,
            scale,
            arrangement: Arrangement::Quad,
            montage: None,
            pair: Rect::default(),
            strip: Rect::default(),
        }
    }

    /// Room for the neighbour strip (logical px) under the views.
    pub const STRIP_H: f64 = 92.0;

    /// The same layout with the neighbour strip along the bottom of the
    /// view area; the views keep their arrangement in the rest.
    pub fn with_strip(mut self, on: bool) -> Self {
        if !on {
            return self;
        }
        let s = self.scale;
        let g = (chrome::GAP * s).round();
        let visible: Vec<Rect> = self.frames.iter().copied().filter(|f| f.w > 0).collect();
        let Some(x0) = visible.iter().map(|f| f.x).min() else {
            return self;
        };
        let x1 = visible.iter().map(|f| f.x + f.w).max().unwrap();
        let y0 = visible.iter().map(|f| f.y).min().unwrap() as f64;
        let y1 = visible.iter().map(|f| f.y + f.h).max().unwrap() as f64;
        let sh = (Self::STRIP_H * s).round();
        if y1 - y0 < 3.0 * sh {
            return self;
        }
        let k = (y1 - y0 - sh - g) / (y1 - y0);
        let squeeze = |r: &mut Rect| {
            if r.w == 0 {
                return;
            }
            let top = y0 + (r.y as f64 - y0) * k;
            let bottom = y0 + ((r.y + r.h) as f64 - y0) * k;
            r.y = top.round() as u32;
            r.h = (bottom.round() - top.round()).max(0.0) as u32;
        };
        for f in &mut self.frames {
            squeeze(f);
        }
        // Image areas keep their title strip: re-derive from the frames.
        let b = (chrome::PANE_BORDER * s).round() as u32;
        let head = (chrome::PANE_HEAD * s).round() as u32;
        let image = |f: Rect| Rect {
            x: f.x + b,
            y: f.y + head,
            w: f.w.saturating_sub(2 * b),
            h: f.h.saturating_sub(head + b),
        };
        for (i, (_, r)) in self.panes.iter_mut().enumerate() {
            if r.w > 0 {
                *r = image(self.frames[i]);
            }
        }
        if self.pair.w > 0 {
            self.pair = image(self.frames[3]);
        } else if self.surface.w > 0 {
            self.surface = image(self.frames[3]);
        }
        self.strip = Rect {
            x: x0,
            y: (y1 - sh) as u32,
            w: x1 - x0,
            h: sh as u32,
        };
        self
    }

    /// The same layout with the view area divided by `arrangement` around
    /// `main`: the large frame of 1+3, the one view of SINGLE (3D there is
    /// a page of 3D alone). MONTAGE and PAIR need a slice; given 3D they
    /// use the axial one.
    pub fn arranged(mut self, arrangement: Arrangement, main: impl Into<MainView>) -> Self {
        let mut main: MainView = main.into();
        if matches!(arrangement, Arrangement::Montage | Arrangement::Pair)
            && main == MainView::Surface
        {
            main = MainView::Slice(Plane::Axial);
        }
        self.arrangement = arrangement;
        if arrangement == Arrangement::Quad {
            return self;
        }
        let s = self.scale;
        let g = (chrome::GAP * s).round();
        let (x0, y0) = (self.frames[0].x as f64, self.frames[0].y as f64);
        let x1 = (self.frames[1].x + self.frames[1].w) as f64;
        let y1 = (self.frames[2].y + self.frames[2].h) as f64;
        let r = |a: f64, b: f64, c: f64, d: f64| Rect::from_f(a, b, c, d);
        let none = Rect {
            x: x0 as u32,
            y: y0 as u32,
            w: 0,
            h: 0,
        };
        let m = main.frame();
        let mut frames = [none; 4];
        match arrangement {
            Arrangement::Quad => {}
            Arrangement::Main => {
                let split = x0 + ((x1 - x0 - g) * 2.0 / 3.0).round();
                frames[m] = r(x0, y0, split, y1);
                let ch = ((y1 - y0 - 2.0 * g) / 3.0).max(0.0);
                let others = (0..4).filter(|&i| i != m);
                for (k, i) in others.enumerate() {
                    let top = y0 + k as f64 * (ch + g);
                    frames[i] = r(split + g, top, x1, top + ch);
                }
            }
            Arrangement::Single | Arrangement::Montage => frames[m] = r(x0, y0, x1, y1),
            Arrangement::Pair => {
                let half = x0 + ((x1 - x0 - g) / 2.0).round();
                frames[m] = r(x0, y0, half, y1);
                frames[3] = r(half + g, y0, x1, y1);
            }
        }
        let image = |f: Rect| {
            if f.w == 0 {
                return f;
            }
            let b = (chrome::PANE_BORDER * s).round() as u32;
            let head = (chrome::PANE_HEAD * s).round() as u32;
            Rect {
                x: f.x + b,
                y: f.y + head,
                w: f.w.saturating_sub(2 * b),
                h: f.h.saturating_sub(head + b),
            }
        };
        for (i, (_, rect)) in self.panes.iter_mut().enumerate() {
            *rect = image(frames[i]);
        }
        if arrangement == Arrangement::Pair {
            self.pair = image(frames[3]);
            self.surface = Rect { w: 0, h: 0, ..none };
        } else {
            self.surface = image(frames[3]);
        }
        self.montage = main.plane().filter(|_| arrangement == Arrangement::Montage);
        self.frames = frames;
        self
    }

    /// With the 3D view off (`off`), its room goes to the images (board
    /// Empty, 01 B): 2×2 and 1+3 become 1+2, `main` large on the left and
    /// the other two slices stacked on the right. Other arrangements have
    /// no 3D view and stay as they are.
    pub fn without_surface(mut self, off: bool, main: Plane) -> Self {
        if !off || !matches!(self.arrangement, Arrangement::Quad | Arrangement::Main) {
            return self;
        }
        let s = self.scale;
        let g = (chrome::GAP * s).round();
        let shown: Vec<Rect> = self.frames.iter().copied().filter(|f| f.w > 0).collect();
        let (Some(x0), Some(y0)) = (
            shown.iter().map(|f| f.x).min(),
            shown.iter().map(|f| f.y).min(),
        ) else {
            return self;
        };
        let x1 = shown.iter().map(|f| f.x + f.w).max().unwrap_or(x0) as f64;
        let y1 = shown.iter().map(|f| f.y + f.h).max().unwrap_or(y0) as f64;
        let (x0, y0) = (x0 as f64, y0 as f64);
        let m = match main {
            Plane::Axial => 0,
            Plane::Coronal => 1,
            Plane::Sagittal => 2,
        };
        let split = x0 + ((x1 - x0 - g) * 2.0 / 3.0).round();
        let ch = ((y1 - y0 - g) / 2.0).max(0.0);
        let mut frames = [Rect {
            x: x0 as u32,
            y: y0 as u32,
            w: 0,
            h: 0,
        }; 4];
        frames[m] = Rect::from_f(x0, y0, split, y1);
        for (k, i) in (0..3).filter(|&i| i != m).enumerate() {
            let top = y0 + k as f64 * (ch + g);
            frames[i] = Rect::from_f(split + g, top, x1, top + ch);
        }
        let b = (chrome::PANE_BORDER * s).round() as u32;
        let head = (chrome::PANE_HEAD * s).round() as u32;
        for (i, (_, rect)) in self.panes.iter_mut().enumerate() {
            let f = frames[i];
            *rect = Rect {
                x: f.x + b,
                y: f.y + head,
                w: f.w.saturating_sub(2 * b),
                h: f.h.saturating_sub(head + b),
            };
        }
        self.surface = Rect {
            w: 0,
            h: 0,
            ..frames[3]
        };
        self.frames = frames;
        self
    }

    /// The slice pane under `(x, y)`. The paired image answers as the
    /// current plane (its crosshair is linked).
    pub fn pane_at(&self, x: f64, y: f64) -> Option<(Plane, Rect)> {
        self.panes
            .iter()
            .copied()
            .filter(|(_, r)| r.w > 0)
            .find(|(_, r)| r.contains(x, y))
            .or_else(|| {
                (self.pair.contains(x, y) || self.strip.contains(x, y)).then(|| {
                    let main = self
                        .panes
                        .iter()
                        .find(|(_, r)| r.w > 0)
                        .map_or(Plane::Axial, |(p, _)| *p);
                    (
                        main,
                        if self.pair.contains(x, y) {
                            self.pair
                        } else {
                            self.strip
                        },
                    )
                })
            })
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
        // Viewports between rail and inspector, 2×2 with 8 px gaps; 16
        // before the inspector (its fold handle).
        assert_eq!(l.frames[0].x, 64);
        assert_eq!(l.frames[1].x + l.frames[1].w, 1088);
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
        assert_eq!(d.frames[1].x + d.frames[1].w, 1088);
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
    fn a_half_screen_window_floats_the_drawer() {
        // 756 × 942 logical (half a 1512 screen) at scale 2, folder open:
        // side by side the views would get a few dozen px.
        let l = Layout::with_drawer(1512, 1884, 2.0, true);
        assert!(l.drawer_floats);
        assert!(l.drawer.w > 0);
        let views = l.frames[1].x + l.frames[1].w - l.frames[0].x;
        assert!(views as f64 / 2.0 > 300.0, "{views}");
        // Wide enough, the drawer still pushes the views aside.
        let wide = Layout::with_drawer(2048, 1400, 2.0, true);
        assert!(!wide.drawer_floats);
        assert!(wide.frames[0].x >= wide.drawer.x + wide.drawer.w);
    }

    #[test]
    fn three_d_can_take_the_large_frame() {
        let q = Layout::new(1440, 900);
        // 1+3 around 3D: 3D large at the left, the three slices stacked.
        let main = q.arranged(Arrangement::Main, MainView::Surface);
        assert_eq!(main.frames[3].x, q.frames[0].x);
        assert!(main.surface.w > 2 * main.panes[0].1.w);
        assert!(main.panes.iter().all(|(_, r)| r.w > 0));
        assert!(main.panes[0].1.y < main.panes[1].1.y && main.panes[1].1.y < main.panes[2].1.y);
        // SINGLE around 3D: a page of 3D alone.
        let single = q.arranged(Arrangement::Single, MainView::Surface);
        assert!(single.panes.iter().all(|(_, r)| r.w == 0));
        assert!(single.surface.w > q.surface.w * 2);
        // MONTAGE and PAIR need a slice.
        let montage = q.arranged(Arrangement::Montage, MainView::Surface);
        assert_eq!(montage.montage, Some(Plane::Axial));
        assert_eq!(montage.surface.w, 0);
    }

    #[test]
    fn arrangements_share_the_view_area() {
        let q = Layout::new(1440, 900);
        let area = |l: &Layout| {
            l.frames
                .iter()
                .filter(|f| f.w > 0)
                .map(|f| (f.w as u64) * (f.h as u64))
                .sum::<u64>()
        };
        let main = q.arranged(Arrangement::Main, Plane::Coronal);
        // The coronal view is the big one, at the left.
        assert_eq!(main.frames[1].x, q.frames[0].x);
        // Two thirds of the width, to the pixel.
        assert!(main.frames[1].w + 1 >= 2 * main.frames[0].w);
        assert_eq!(
            main.frames[1].h,
            q.frames[2].y + q.frames[2].h - q.frames[0].y
        );
        // 3D off: its room goes to the images (1+2), the main view large.
        for base in [q, q.arranged(Arrangement::Main, Plane::Coronal)] {
            let off = base.without_surface(true, Plane::Coronal);
            assert_eq!(off.surface.w, 0);
            assert_eq!(off.frames[3].w, 0);
            let (a, c, sg) = (off.panes[0].1, off.panes[1].1, off.panes[2].1);
            assert!(c.w > a.w && c.h > a.h, "coronal is the large one");
            assert_eq!(a.w, sg.w);
            assert!(a.y < sg.y, "axial above sagittal");
            assert!(
                a.h + 1 >= q.panes[0].1.h,
                "the small views keep their height"
            );
            assert!(
                c.w > q.panes[1].1.w && c.h > q.panes[1].1.h,
                "the main one grows"
            );
        }
        assert_eq!(
            q.arranged(Arrangement::Single, Plane::Axial)
                .without_surface(true, Plane::Axial)
                .panes,
            q.arranged(Arrangement::Single, Plane::Axial).panes
        );
        assert_eq!(q.without_surface(false, Plane::Axial).frames, q.frames);
        let single = q.arranged(Arrangement::Single, Plane::Sagittal);
        assert_eq!(single.panes[0].1.w, 0);
        assert!(single.panes[2].1.w > q.panes[2].1.w);
        assert_eq!(single.pane_at(700.0, 400.0).unwrap().0, Plane::Sagittal);
        let montage = q.arranged(Arrangement::Montage, Plane::Axial);
        assert_eq!(montage.montage, Some(Plane::Axial));
        let pair = q.arranged(Arrangement::Pair, Plane::Axial);
        assert!(pair.pair.w > 0 && pair.surface.w == 0);
        let (p, r) = pair
            .pane_at(pair.pair.x as f64 + 3.0, pair.pair.y as f64 + 3.0)
            .unwrap();
        assert_eq!((p, r), (Plane::Axial, pair.pair));
        assert!(area(&main) <= area(&q) + 10_000);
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

    #[test]
    fn the_views_ease_aside_with_the_navigator() {
        let at = |t: f64| Layout::with_reveal(1440, 900, 1.0, t, 0.0, 0.0, 0.0);
        let (closed, half, open) = (at(0.0), at(0.5), at(1.0));
        let x = |l: &Layout| l.frames[0].x;
        assert!(x(&closed) < x(&half) && x(&half) < x(&open));
        // The drawer keeps its full width while it opens.
        assert_eq!(half.drawer.w, open.drawer.w);
        assert_eq!(closed.drawer.w, 0);
        // The ends are the bool layouts.
        assert_eq!(
            x(&open),
            Layout::with_drawer(1440, 900, 1.0, true).frames[0].x
        );
        assert_eq!(
            x(&closed),
            Layout::with_drawer(1440, 900, 1.0, false).frames[0].x
        );
    }

    #[test]
    fn the_views_widen_as_the_column_folds() {
        let at = |k: f64| Layout::with_reveal(1440, 900, 1.0, 0.0, k, 0.0, 0.0);
        let (open, half, folded) = (at(0.0), at(0.5), at(1.0));
        let right = |l: &Layout| l.frames[1].x + l.frames[1].w;
        assert!(right(&open) < right(&half) && right(&half) < right(&folded));
        assert_eq!(open.inspector, Layout::new(1440, 900).inspector);
        // Folded: a rail as wide as the left one, the same gap before it.
        assert_eq!(folded.inspector.w, chrome::COLUMN_RAIL_W as u32);
        assert_eq!(right(&folded) + chrome::COLUMN_GAP as u32, folded.inspector.x);
    }
}
