//! Dragging a view's title strip onto another view (boards MainView B and
//! SwapMotion A). A press on a strip only arms it; after a few pixels of
//! travel it is picked up (`swap.lift`): its frame steps back and the
//! view's name follows the pointer. Over a frame it can swap with, that
//! frame's border lights and a landing outline appears (`swap.target`).
//! Released there, the two frames slide to each other's place
//! (`swap.glide`), each carrying the image it already has, scaled (soft
//! when enlarged, nothing goes dark, nothing is drawn on the way), drawn
//! sharp at its new size when they land;
//! released anywhere else, the name goes back to its strip
//! (`swap.return`). The crosshair never moves while a strip is held.

use super::clock::Instant;
use super::*;
use vb_app::MainView;
use vb_app::ease::{GLIDE, LEAVE};

/// Pointer travel (logical px) before a pressed strip is picked up.
const PICK_UP: f64 = 4.0;
/// Room for a view's name beside SINGLE's view dots ("SAGITTAL").
const NAME_SLOT: f32 = 60.0;
/// How dim the picked-up view's frame gets.
const LIFTED: f32 = 0.45;

/// A strip on its way somewhere.
pub(crate) struct StripDrag {
    view: MainView,
    name: SharedString,
    /// The view's frame when it was picked up, for the way back.
    frame: usize,
    lift: rows::Fold,
    /// Where it would land, if anywhere.
    target: Option<Drop>,
    /// The last target, kept while its highlight fades.
    shown: Option<Drop>,
    over: rows::Fold,
}

/// Where a carried strip lands.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Drop {
    /// A small view's strip on the large frame: the two swap.
    View(MainView),
    /// The large frame's strip anywhere on the column of small views
    /// (board SwapColumn 01): it goes back in the column's fixed order.
    Column,
}

/// A name going back to its strip after a drop on nothing.
pub(crate) struct StripReturn {
    view: MainView,
    name: SharedString,
    from: (f32, f32),
    frame: usize,
    at: Instant,
}

/// After a drop: the frames as they were, gliding to their new places.
pub(crate) struct SwapGlide {
    at: Instant,
    from: [Rect; 4],
}

/// The view a layout frame shows (frame 3 is 3D, or the paired image,
/// which is none).
fn frame_view(layout: &Layout, i: usize) -> Option<MainView> {
    match i {
        0 => Some(MainView::Slice(Plane::Axial)),
        1 => Some(MainView::Slice(Plane::Coronal)),
        2 => Some(MainView::Slice(Plane::Sagittal)),
        _ if layout.pair.w > 0 => None,
        _ => Some(MainView::Surface),
    }
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn glide_secs() -> f64 {
    vb_app::motion::SWAP_GLIDE.secs()
}

impl VoxelBase {
    /// Whether dropping `dragged` on `onto` swaps them: one of the two
    /// must be the large frame.
    pub(crate) fn swaps(&self, dragged: MainView, onto: MainView) -> bool {
        self.big_frame()
            .is_some_and(|big| dragged != onto && (dragged == big || onto == big))
    }

    /// A press on frame `i`'s strip (logical px): arms a drag when the
    /// view can swap with something.
    pub(crate) fn strip_pressed(&mut self, i: usize, at: (f64, f64)) {
        self.strip_held = true;
        let layout = self.layout();
        self.strip_press = frame_view(&layout, i)
            .filter(|_| self.big_frame().is_some())
            .map(|v| (v, i, at));
    }

    /// The view under the pointer (logical px).
    fn view_at(&self, x: f64, y: f64) -> Option<MainView> {
        let layout = self.layout();
        let (dx, dy) = (x * self.scale, y * self.scale);
        layout
            .frames
            .iter()
            .enumerate()
            .find(|(_, f)| f.w > 0 && f.contains(dx, dy))
            .and_then(|(i, _)| frame_view(&layout, i))
    }

    /// The pointer moved with a strip held: pick it up once it has moved
    /// far enough, then follow what it is over. Returns whether to redraw.
    pub(crate) fn strip_moved(&mut self) -> bool {
        let (x, y) = self.pointer;
        if self.strip_drag.is_none() {
            let Some((view, frame, (sx, sy))) = self.strip_press else {
                return false;
            };
            if (x - sx).hypot(y - sy) < PICK_UP {
                return false;
            }
            let name = match view {
                MainView::Slice(Plane::Axial) => self.tr("轴位", "Axial"),
                MainView::Slice(Plane::Coronal) => self.tr("冠状", "Coronal"),
                MainView::Slice(Plane::Sagittal) => self.tr("矢状", "Sagittal"),
                MainView::Surface => "3D",
            };
            let mut lift = rows::Fold::new(&vb_app::motion::SWAP_LIFT);
            lift.set(true);
            self.strip_return = None;
            self.strip_drag = Some(StripDrag {
                view,
                name: SharedString::from(name.to_string()),
                frame,
                lift,
                target: None,
                shown: None,
                over: rows::Fold::new(&vb_app::motion::SWAP_TARGET),
            });
        }
        let under = self.view_at(x, y);
        let big = self.big_frame();
        let on_column = self
            .column_rect()
            .is_some_and(|r| r.contains(x * self.scale, y * self.scale));
        let target = match (&self.strip_drag, under) {
            // Out of the large frame: the whole column is one target.
            (Some(d), _) if Some(d.view) == big && on_column => Some(Drop::Column),
            (Some(d), Some(u)) if Some(d.view) != big && self.swaps(d.view, u) => {
                Some(Drop::View(u))
            }
            _ => None,
        };
        if let Some(d) = self.strip_drag.as_mut() {
            d.target = target;
            if target.is_some() {
                d.shown = target;
            }
            d.over.set(target.is_some());
        }
        true
    }

    /// The button came up: swap with the target, or send the name home.
    pub(crate) fn strip_released(&mut self, cx: &mut Context<Self>) {
        self.strip_held = false;
        self.strip_press = None;
        let Some(d) = self.strip_drag.take() else {
            return;
        };
        match d.target {
            Some(Drop::View(onto)) => self.swap_views(d.view, onto, cx),
            Some(Drop::Column) => self.drop_on_column(d.view, cx),
            None if !self.motion.reduced => {
                self.strip_return = Some(StripReturn {
                    view: d.view,
                    name: d.name,
                    from: (self.pointer.0 as f32, self.pointer.1 as f32),
                    frame: d.frame,
                    at: Instant::now(),
                });
                cx.notify();
            }
            None => cx.notify(),
        }
    }

    /// Swap `dragged` and `onto` (one of them the large frame): the large
    /// frame gets the other one, the frames glide to their new places.
    pub(crate) fn swap_views(&mut self, dragged: MainView, onto: MainView, cx: &mut Context<Self>) {
        let Some(big) = self.big_frame() else {
            return;
        };
        if !self.swaps(dragged, onto) {
            return;
        }
        let next = if onto == big { dragged } else { onto };
        if let Some(p) = dragged.plane() {
            self.viewer.active_plane = p;
        }
        self.glide_to(big, next, cx);
    }

    /// The large frame's view dropped on the column: it goes back to its
    /// place there (the order is fixed), and the large frame takes the
    /// view it had before, else the current slice (board SwapColumn 01).
    pub(crate) fn drop_on_column(&mut self, dragged: MainView, cx: &mut Context<Self>) {
        let Some(big) = self.big_frame() else {
            return;
        };
        if dragged != big {
            return;
        }
        let drawable =
            |v: &MainView| *v != dragged && (v.plane().is_some() || self.surface_in_layout());
        let next = self
            .prev_main
            .filter(drawable)
            .or_else(|| Some(MainView::Slice(self.viewer.active_plane)).filter(drawable))
            .or_else(|| {
                [Plane::Axial, Plane::Coronal, Plane::Sagittal]
                    .map(MainView::Slice)
                    .into_iter()
                    .find(drawable)
            });
        let Some(next) = next else {
            return;
        };
        if let Some(p) = next.plane() {
            self.viewer.active_plane = p;
        }
        self.glide_to(big, next, cx);
    }

    /// Put `next` in the large frame (it had `big`); the frames glide.
    fn glide_to(&mut self, big: MainView, next: MainView, cx: &mut Context<Self>) {
        let from = self.layout().frames;
        self.prev_main = Some(big);
        self.main_view = next;
        if self.motion.reduced {
            self.dirty = true;
            self.surface_dirty = true;
        } else {
            // While the frames glide the views keep the images already
            // drawn, scaled (soft when enlarged); each is drawn again at
            // its new size once, when the glide ends.
            self.swap_glide = Some(SwapGlide {
                at: Instant::now(),
                from,
            });
        }
        cx.notify();
    }

    /// Frames glide from `from` to the current layout (3D came or went).
    pub(crate) fn glide_from(&mut self, from: [Rect; 4]) {
        if !self.motion.reduced {
            self.swap_glide = Some(SwapGlide {
                at: Instant::now(),
                from,
            });
        }
    }

    /// Drop finished animations; whether any is still running.
    pub(crate) fn swap_tick(&mut self) -> bool {
        let landed = self
            .swap_glide
            .as_ref()
            .is_some_and(|g| g.at.elapsed().as_secs_f64() >= glide_secs());
        if landed {
            // Arrived: draw each view sharp at its new size.
            self.swap_glide = None;
            self.dirty = true;
            self.surface_dirty = true;
        }
        if self
            .strip_return
            .as_ref()
            .is_some_and(|r| r.at.elapsed().as_secs_f64() >= vb_app::motion::SWAP_RETURN.secs())
        {
            self.strip_return = None;
        }
        landed
            || self.swap_glide.is_some()
            || self.strip_return.is_some()
            || self
                .strip_drag
                .as_ref()
                .is_some_and(|d| d.lift.moving() || d.over.moving())
    }

    /// Frame `i` as drawn: on its way from where it was during a glide.
    pub(crate) fn glide_rect(&self, i: usize, to: Rect) -> Rect {
        let Some(g) = &self.swap_glide else {
            return to;
        };
        let t = (g.at.elapsed().as_secs_f64() / glide_secs()).min(1.0);
        let p = GLIDE.at(t);
        let mut a = g.from[i];
        if to.w == 0 {
            return to;
        }
        if a.w == 0 || a.h == 0 {
            // A frame that was not there (3D turned on) grows from its
            // bottom edge.
            a = Rect {
                x: to.x,
                y: to.y + to.h,
                w: to.w,
                h: 0,
            };
        }
        let x0 = lerp(a.x as f64, to.x as f64, p).round();
        let y0 = lerp(a.y as f64, to.y as f64, p).round();
        let x1 = lerp((a.x + a.w) as f64, (to.x + to.w) as f64, p).round();
        let y1 = lerp((a.y + a.h) as f64, (to.y + to.h) as f64, p).round();
        Rect {
            x: x0 as u32,
            y: y0 as u32,
            w: (x1 - x0).max(1.0) as u32,
            h: (y1 - y0).max(1.0) as u32,
        }
    }

    /// Whether frames are gliding after a swap.
    pub(crate) fn swap_gliding(&self) -> bool {
        self.swap_glide.is_some()
    }

    /// Frame `i`'s image as drawn during a glide: where it sits in the new
    /// layout, carried along with its frame (the image keeps its aspect).
    pub(crate) fn glide_image(&self, i: usize, layout: &Layout, r: Rect) -> Rect {
        let frame = layout.frames[i];
        let to = if i == 3 {
            layout.surface
        } else {
            layout
                .panes
                .iter()
                .find(|(p, _)| *p as usize == i)
                .map_or(r, |(_, r)| *r)
        };
        if frame.w == 0 || frame.h == 0 || to.w == 0 {
            return r;
        }
        let f = self.glide_rect(i, frame);
        let (sx, sy) = (f.w as f64 / frame.w as f64, f.h as f64 / frame.h as f64);
        let x0 = f.x as f64 + (to.x as f64 - frame.x as f64) * sx;
        let y0 = f.y as f64 + (to.y as f64 - frame.y as f64) * sy;
        Rect {
            x: x0.round().max(0.0) as u32,
            y: y0.round().max(0.0) as u32,
            w: (to.w as f64 * sx).round().max(1.0) as u32,
            h: (to.h as f64 * sy).round().max(1.0) as u32,
        }
    }

    /// The opacity of `view`'s frame: lower while its strip is picked up.
    pub(crate) fn lifted(&self, view: Option<MainView>) -> f32 {
        let reduced = self.motion.reduced;
        let p = match (&self.strip_drag, &self.strip_return) {
            (Some(d), _) if Some(d.view) == view => d.lift.eased(reduced),
            (_, Some(r)) if Some(r.view) == view => {
                let t = r.at.elapsed().as_secs_f64() / vb_app::motion::SWAP_RETURN.secs();
                1.0 - LEAVE.at(t.min(1.0)) as f32
            }
            _ => 0.0,
        };
        1.0 - (1.0 - LIFTED) * p
    }

    /// How lit `view`'s frame is as a drop target (0..1).
    pub(crate) fn target_lit(&self, view: Option<MainView>) -> f32 {
        match (&self.strip_drag, view) {
            (Some(d), Some(v)) if d.shown == Some(Drop::View(v)) => {
                d.over.eased(self.motion.reduced)
            }
            _ => 0.0,
        }
    }

    /// The column of small views beside the large frame (device px): the
    /// frames that are not the large one, together.
    fn column_rect(&self) -> Option<Rect> {
        let big = self.big_frame()?;
        let layout = self.layout();
        let mut out: Option<(u32, u32, u32, u32)> = None;
        for (i, f) in layout.frames.iter().enumerate() {
            if f.w == 0 || f.h == 0 || frame_view(&layout, i) == Some(big) {
                continue;
            }
            let (x1, y1) = (f.x + f.w, f.y + f.h);
            out = Some(match out {
                None => (f.x, f.y, x1, y1),
                Some((a, b, c, d)) => (a.min(f.x), b.min(f.y), c.max(x1), d.max(y1)),
            });
        }
        out.map(|(x0, y0, x1, y1)| Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }

    /// The ring round the column while the large frame's strip is over it.
    fn column_ring(&self) -> Option<AnyElement> {
        let d = self.strip_drag.as_ref()?;
        if d.shown != Some(Drop::Column) {
            return None;
        }
        let p = d.over.eased(self.motion.reduced);
        if p <= 0.0 {
            return None;
        }
        let r = self.column_rect()?;
        let s = self.scale as f32;
        Some(
            div()
                .absolute()
                .left(px(r.x as f32 / s - 4.0))
                .top(px(r.y as f32 / s - 4.0))
                .w(px(r.w as f32 / s + 8.0))
                .h(px(r.h as f32 / s + 8.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(ca(TEXT, 0.6 * p))
                .into_any_element(),
        )
    }

    /// The name tag following the pointer, or going back to its strip.
    pub(crate) fn swap_overlay(&self) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = self.column_ring().into_iter().collect();
        if self.strip_drag.is_some() {
            // The held hand over everything while a strip is carried.
            out.push(
                div()
                    .id("strip-carry")
                    .absolute()
                    .inset_0()
                    .cursor(gpui::CursorStyle::ClosedHand)
                    .into_any_element(),
            );
        }
        out.extend(self.name_tag());
        out
    }

    fn name_tag(&self) -> Option<AnyElement> {
        let tag = |name: SharedString, x: f32, y: f32, o: f32| {
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .h(px(22.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(ca(TEXT, 0.35))
                .bg(c(SURFACE))
                .text_size(px(11.0))
                .text_color(c(TEXT))
                .opacity(o)
                .child(name)
                .into_any_element()
        };
        if let Some(d) = &self.strip_drag {
            let o = d.lift.eased(self.motion.reduced);
            let (x, y) = self.pointer;
            return Some(tag(d.name.clone(), x as f32 + 12.0, y as f32 + 8.0, o));
        }
        let r = self.strip_return.as_ref()?;
        let f = self.layout().frames[r.frame];
        let s = self.scale as f32;
        // The view's name on its strip: after the border, padding and dot.
        let home = (f.x as f32 / s + 18.0, f.y as f32 / s + 2.0);
        let t = r.at.elapsed().as_secs_f64() / vb_app::motion::SWAP_RETURN.secs();
        let p = LEAVE.at(t.min(1.0)) as f32;
        let x = r.from.0 + 12.0 + (home.0 - r.from.0 - 12.0) * p;
        let y = r.from.1 + 8.0 + (home.1 - r.from.1 - 8.0) * p;
        Some(tag(r.name.clone(), x, y, 1.0 - p))
    }

    /// Trace values for the swap cards (motion traces).
    pub(crate) fn swap_trace(&self) {
        if let Some(d) = &self.strip_drag {
            if let Some(p) = d.lift.trace() {
                ui::probe_anim("swap-lift", &[("p", p)]);
            }
            if let Some(p) = d.over.trace() {
                ui::probe_anim("swap-target", &[("p", p)]);
            }
        }
        if let Some(g) = &self.swap_glide {
            let t = g.at.elapsed().as_secs_f64() / glide_secs();
            if t < 1.0 {
                ui::probe_anim("swap-glide", &[("p", GLIDE.at(t) as f32)]);
            }
        }
        if let Some(r) = &self.strip_return {
            let t = r.at.elapsed().as_secs_f64() / vb_app::motion::SWAP_RETURN.secs();
            if t < 1.0 {
                ui::probe_anim("swap-return", &[("p", LEAVE.at(t) as f32)]);
            }
        }
    }

    /// SINGLE only (board SwapColumn 02 B): a dot per view at the strip's
    /// right end (axial, coronal, sagittal, and 3D when there is one), the
    /// one shown lit; a click shows that view; the name of the dot under
    /// the pointer is written to its left.
    pub(crate) fn view_dots(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        // Side by side is drawn as SINGLE: the dots change every cell
        // together (Workspace 03 A).
        if self.shown_arrangement() != vb_app::Arrangement::Single {
            return None;
        }
        let shown = self.layout_main();
        let mut views = vec![
            (MainView::Slice(Plane::Axial), self.tr("轴位", "Axial")),
            (MainView::Slice(Plane::Coronal), self.tr("冠状", "Coronal")),
            (
                MainView::Slice(Plane::Sagittal),
                self.tr("矢状", "Sagittal"),
            ),
        ];
        if self.surface_in_layout() {
            views.push((MainView::Surface, "3D"));
        }
        let name = self
            .view_dot_hover
            .and_then(|h| views.iter().find(|(v, _)| *v == h))
            .map(|(_, n)| *n);
        // The name has a slot of its own left of the dots, as wide as the
        // longest name and empty until a dot is pointed at: nothing on the
        // strip moves or is covered. It empties only when the pointer
        // leaves the row of dots, not between two dots.
        let mut row = div()
            .id("view-dots")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !*over && this.view_dot_hover.take().is_some() {
                    cx.notify();
                }
            }))
            .child(
                div()
                    .w(px(NAME_SLOT))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .pr(px(4.0))
                    .children(
                        name.map(|n| ui::mono(n, 9.0).whitespace_nowrap().text_color(c(TEXT_3))),
                    ),
            );
        for (v, _) in views {
            let lit = v == shown;
            let id = match v {
                MainView::Slice(Plane::Axial) => "view-dot-axial",
                MainView::Slice(Plane::Coronal) => "view-dot-coronal",
                MainView::Slice(Plane::Sagittal) => "view-dot-sagittal",
                MainView::Surface => "view-dot-3d",
            };
            row = row.child(
                ui::hit(id)
                    .size(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(ui::dot(if lit { c(TEXT) } else { line(0.3) }, 5.0))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over && this.view_dot_hover != Some(v) {
                            this.view_dot_hover = Some(v);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.show_single(v, cx);
                    })),
            );
        }
        Some(row)
    }

    /// Show `v` as the single view.
    pub(crate) fn show_single(&mut self, v: MainView, cx: &mut Context<Self>) {
        if self.layout_main() == v {
            return;
        }
        self.main_view = v;
        if let Some(p) = v.plane() {
            self.viewer.active_plane = p;
        }
        self.dirty = true;
        self.surface_dirty = true;
        cx.notify();
    }
}
