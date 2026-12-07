//! One layer cut by another (board ThreshOn): in LAYERS a layer row
//! dragged onto another hangs under it and from then on decides which of
//! its voxels show; pulled out it lands in place, right under the layer it
//! hung from. Both ways move (`nest.*`), and the views fade between the
//! looks (`nest.cut`). With frames on either side, the frame pair list
//! (03 A) shows which frame colours and which frame cuts, linked by a
//! line: solid when the cut frame steps with the colour frame, dashed when
//! it stays.

use super::clock::Instant;
use super::*;
use vb_app::ease::{GLIDE, SETTLE};
use vb_app::motion::{FRAME_GLIDE, NEST_CUT, NEST_LINE, NEST_SETTLE, NEST_SLOT};
use vb_app::overlays;

/// Height of a layer row and of a hung row.
pub(crate) const ROW_H: f32 = 28.0;
pub(crate) const HUNG_H: f32 = 24.0;
/// How far a hung row is indented.
pub(crate) const INDENT: f32 = 22.0;
/// The frame pair list: row height, frames shown per column, column width.
const FRAME_H: f32 = 17.0;
const FRAME_ROWS: usize = 6;
/// The two-line head over the columns: kind and place, then the file.
const FRAME_HEAD: f32 = 30.0;
const FRAME_W: f32 = 120.0;
const FRAME_GAP: f32 = 62.0;

/// A layer row carried in LAYERS: layer `k`, or the one hanging under it.
#[derive(Clone)]
pub(crate) struct DragLayer {
    pub k: usize,
    pub hung: bool,
    pub name: SharedString,
}

/// What follows the pointer: the row, lifted off the list.
pub(crate) struct LayerGhost(pub SharedString);

impl Render for LayerGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(ROW_H))
            .w(px(240.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .rounded(px(5.0))
            .bg(c(ui::PANEL))
            .border_1()
            .border_color(ca(TEXT, 0.35))
            .text_size(px(12.0))
            .text_color(c(TEXT))
            .shadow(vec![gpui::BoxShadow {
                color: ca(INK, 0.7).into(),
                offset: gpui::point(px(0.0), px(10.0)),
                blur_radius: px(26.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .child(self.0.clone())
    }
}

/// A carried row and where it would land.
pub(crate) struct LayerCarry {
    pub drag: DragLayer,
    /// The layer row it would hang under.
    pub target: Option<usize>,
    /// The last target, kept while its slot closes.
    pub shown: Option<usize>,
    pub slot: rows::Fold,
    /// Over the UNDER row: dropped there, it becomes the block's base
    /// (board FilesOnly 03 B).
    pub under: bool,
}

/// A row settling in or out (`nest.settle`, `nest.line`).
pub(crate) struct Nest {
    /// The layer the row hangs under (in) or hung under (out).
    pub parent: usize,
    pub into: bool,
    pub at: Instant,
}

impl VoxelBase {
    /// The row under the carried one changed (from a row's drag move).
    pub(crate) fn layer_drag_over(&mut self, d: &DragLayer, k: usize, inside: bool) -> bool {
        let copy = false;
        let carry = self.layer_carry.get_or_insert_with(|| LayerCarry {
            drag: d.clone(),
            target: None,
            shown: None,
            slot: rows::Fold::new(&NEST_SLOT),
            under: false,
        });
        carry.under = false;
        let before = carry.target;
        let ok = |list: &[vb_app::overlays::Layer]| {
            if d.hung {
                // A hung layer onto another layer (not back onto its own).
                k != d.k && list.get(k).is_some_and(|l| !l.missing)
            } else {
                overlays::can_hang(list, d.k, k, copy || k == d.k)
            }
        };
        if inside && ok(&self.viewer.overlays) {
            carry.target = Some(k);
        } else if carry.target == Some(k) {
            carry.target = None;
        }
        if carry.target.is_some() {
            carry.shown = carry.target;
        }
        carry.slot.set(carry.target.is_some());
        before != carry.target
    }

    /// The carried row is over the UNDER row (`inside`) or left it:
    /// returns whether that changed. Only a volume of its own goes under.
    pub(crate) fn layer_over_under(&mut self, d: &DragLayer, inside: bool) -> bool {
        let ok = !d.hung
            && self
                .viewer
                .overlays
                .get(d.k)
                .is_some_and(|l| l.path.is_some() && !l.missing);
        let carry = self.layer_carry.get_or_insert_with(|| LayerCarry {
            drag: d.clone(),
            target: None,
            shown: None,
            slot: rows::Fold::new(&NEST_SLOT),
            under: false,
        });
        let before = carry.under;
        carry.under = inside && ok;
        if carry.under {
            carry.target = None;
            carry.slot.set(false);
        }
        before != carry.under
    }

    /// Whether a carried row would become the base if dropped now.
    pub(crate) fn under_targeted(&self) -> bool {
        self.layer_carry.as_ref().is_some_and(|c| c.under)
    }

    /// Layer `k` becomes the block's base (FilesOnly 03 B): it opens as
    /// the image, and the old base stays in the block, its eye closed.
    pub(crate) fn make_base(&mut self, k: usize, cx: &mut Context<Self>) {
        let Some(path) = self.viewer.overlays.get(k).and_then(|l| l.path.clone()) else {
            return;
        };
        self.viewer.overlays.remove(k);
        self.viewer.current_overlay = self.viewer.current_overlay.min(self.viewer.overlays.len().saturating_sub(1));
        self.nav.keep_base = !self.viewer.mesh_only;
        self.nav.carry_seg = true;
        self.request_open(path, nav::SegChoice::Default, cx);
        self.changed(cx);
    }

    /// The carried row came down: hang it, pull it out, or nothing.
    pub(crate) fn layer_dropped(&mut self, d: &DragLayer, window: &Window, cx: &mut Context<Self>) {
        let copy = window.modifiers().alt;
        if self.layer_carry.as_ref().is_some_and(|c| c.under) {
            self.layer_carry = None;
            self.make_base(d.k, cx);
            return;
        }
        let target = self.layer_carry.take().and_then(|c| c.target);
        let v = &mut self.viewer;
        let hung_to = match (target, d.hung) {
            (Some(onto), false) => overlays::hang(&mut v.overlays, d.k, onto, copy || onto == d.k),
            (Some(onto), true) => {
                // From under one layer to under another.
                overlays::unhang(&mut v.overlays, d.k, true).and_then(|child| {
                    let onto = if onto > d.k { onto + 1 } else { onto };
                    overlays::hang(&mut v.overlays, child, onto, false)
                })
            }
            (None, true) => {
                self.pull_out(d.k, cx);
                return;
            }
            (None, false) => None,
        };
        if let Some(i) = hung_to {
            self.viewer.current_overlay = i;
            self.nest_started(i, true);
        }
        self.changed(cx);
    }

    /// Take the layer hanging under layer `k` out, in place.
    pub(crate) fn pull_out(&mut self, k: usize, cx: &mut Context<Self>) {
        let before = self.viewer.overlays.get(k).is_some_and(|l| l.on.is_some());
        match overlays::unhang(&mut self.viewer.overlays, k, false) {
            Some(_) => self.nest_started(k, false),
            // A copy of the same file let go: only the views fade.
            None if before => {
                self.cut_fade = Some(Instant::now());
                if self.motion.reduced {
                    self.cut_fade = None;
                    for l in &mut self.viewer.overlays {
                        l.mix = 1.0;
                        l.was = None;
                    }
                }
            }
            None => {}
        }
        self.changed(cx);
    }

    /// Layer `k`'s hanging layer: from cutting to limiting or back, the
    /// views fading across (`nest.cut`).
    pub(crate) fn switch_limit(&mut self, k: usize, cx: &mut Context<Self>) {
        let Some(l) = self.viewer.overlays.get_mut(k) else {
            return;
        };
        let to = !l.limited();
        l.set_limit(to);
        self.viewer.current_overlay = k;
        self.cut_fade = Some(Instant::now());
        if self.motion.reduced {
            self.cut_fade = None;
            for l in &mut self.viewer.overlays {
                l.mix = 1.0;
                l.was = None;
            }
        }
        self.changed(cx);
    }

    fn nest_started(&mut self, parent: usize, into: bool) {
        let now = Instant::now();
        self.nest = Some(Nest {
            parent,
            into,
            at: now,
        });
        self.cut_fade = Some(now);
        if self.motion.reduced {
            self.nest = None;
            self.cut_fade = None;
            for l in &mut self.viewer.overlays {
                l.mix = 1.0;
                l.was = None;
            }
        }
    }

    /// Settle in or out: 0 → 1 (1 when nothing moves for row `parent`).
    pub(crate) fn nest_progress(&self, parent: usize, into: bool) -> f32 {
        match &self.nest {
            Some(n) if n.parent == parent && n.into == into && !self.motion.reduced => {
                let t = n.at.elapsed().as_secs_f64() / NEST_SETTLE.secs();
                GLIDE.at(t.min(1.0)) as f32
            }
            _ => 1.0,
        }
    }

    /// The hanging line's length, 0 → 1, an eighth of a beat late.
    fn nest_line(&self, parent: usize) -> f32 {
        match &self.nest {
            Some(n) if n.parent == parent && n.into && !self.motion.reduced => {
                let beat = NEST_LINE.secs() / NEST_LINE.beats;
                let t = (n.at.elapsed().as_secs_f64() - beat / 8.0) / NEST_LINE.secs();
                SETTLE.at(t.clamp(0.0, 1.0)) as f32
            }
            _ => 1.0,
        }
    }

    /// Move the hanging animations on; whether any still runs.
    pub(crate) fn thresh_tick(&mut self) -> bool {
        let mut running = false;
        if let Some(at) = self.cut_fade {
            let t = at.elapsed().as_secs_f64() / NEST_CUT.secs();
            let done = t >= 1.0 || self.motion.reduced;
            let p = if done { 1.0 } else { SETTLE.at(t) as f32 };
            for l in &mut self.viewer.overlays {
                if l.was.is_some() {
                    l.mix = p;
                    if done {
                        l.was = None;
                    }
                }
            }
            self.dirty = true;
            if done {
                self.cut_fade = None;
            } else {
                running = true;
            }
        }
        if let Some(n) = &self.nest {
            let end = NEST_SETTLE.secs().max(NEST_LINE.secs() * 1.5);
            if n.at.elapsed().as_secs_f64() >= end {
                self.nest = None;
            } else {
                running = true;
            }
        }
        if let Some((at, _)) = self.frame_glide
            && at.elapsed().as_secs_f64() >= FRAME_GLIDE.secs()
        {
            self.frame_glide = None;
        }
        running
            || self.frame_glide.is_some()
            || self
                .layer_carry
                .as_ref()
                .is_some_and(|c| c.slot.moving())
    }

    /// Step the current layer's frame (and a following cut frame).
    pub(crate) fn step_layer_frame(&mut self, d: i32) -> bool {
        let i = self.viewer.current_overlay;
        let from = self.frame_pair_ys();
        let Some(l) = self.viewer.overlays.get_mut(i) else {
            return false;
        };
        if l.frames.len() < 2 {
            return false;
        }
        if let Err(e) = l.step_frame(d) {
            eprintln!("voxelbase: {e}");
        }
        self.frame_moved(from);
        true
    }

    fn frame_moved(&mut self, from: Option<[f32; 2]>) {
        if let Some(from) = from
            && !self.motion.reduced
        {
            self.frame_glide = Some((Instant::now(), from));
        }
        self.dirty = true;
    }

    /// Where the lit frame of each column is drawn now (px from the top of
    /// the list), for a glide to start from.
    fn frame_pair_ys(&self) -> Option<[f32; 2]> {
        let l = self.current_layer()?;
        let on = l.on.as_deref()?;
        let now = [
            frame_y(l.frame, l.frames.len()),
            frame_y(on.frame, on.frames.len()),
        ];
        Some(match &self.frame_glide {
            Some((at, from)) => {
                let p = GLIDE.at((at.elapsed().as_secs_f64() / FRAME_GLIDE.secs()).min(1.0)) as f32;
                [0, 1].map(|s| from[s] + (now[s] - from[s]) * p)
            }
            None => now,
        })
    }

    /// The rows for layer `k`'s hanging layer, under its row: the hung
    /// row on its line, or the slot it leaves while carried.
    pub(crate) fn hung_rows(&self, k: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.viewer.overlays.get(k)?;
        let on = l.on.as_deref()?;
        let carried = self
            .layer_carry
            .as_ref()
            .is_some_and(|c| c.drag.hung && c.drag.k == k);
        if carried {
            // Its place while it is away: a dashed slot.
            return Some(
                div()
                    .ml(px(INDENT))
                    .h(px(HUNG_H))
                    .rounded(px(4.0))
                    .border_1()
                    .border_dashed()
                    .border_color(line(0.4))
                    .into_any_element(),
            );
        }
        let p = self.nest_progress(k, true);
        let q = self.nest_line(k);
        let lo = rgb(on.style.map.color(true, 0.3));
        let hi = rgb(on.style.map.color(true, 1.0));
        let name = on.name.clone();
        // Its last word says how it hangs: 限 limits (a mask), 切 cuts;
        // a click switches (board MaskFD 01). Dragged away, it comes out.
        let limited = l.limited();
        let word = if limited { self.tr("限", "in") } else { self.tr("切", "cut") };
        let tip = if limited {
            self.tr(
                "只在它里面显示，阈值还是上面那层的 · 点一下改成切 · 拖出来拿走",
                "Shown only inside it, the threshold stays the layer's · click to cut by it instead · drag it out to take it away",
            )
        } else {
            self.tr(
                "它是上面那层的阈值 · 点一下改成限 · 拖出来拿走",
                "It is the layer's threshold · click to limit to it instead · drag it out to take it away",
            )
        };
        let row = ui::hit(SharedId(format!("layer-on-{k}")))
            .ml(px(INDENT * p))
            .h(px(ROW_H + (HUNG_H - ROW_H) * p))
            .pl(px(4.0))
            .pr(px(6.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(4.0))
            .text_color(c(TEXT_2))
            .hover(|s| s.bg(line(0.06)))
            .child(
                div()
                    .w(px(16.0))
                    .h(px(4.0))
                    .rounded(px(2.0))
                    .flex_none()
                    .bg(gpui::linear_gradient(
                        90.0,
                        gpui::linear_color_stop(c(lo), 0.0),
                        gpui::linear_color_stop(c(hi), 1.0),
                    )),
            )
            .child(ui::long_name(
                "layer-on-name",
                vb_app::names::short(&name),
                name.clone(),
                11.0,
                c(ui::FROSTED),
            ))
            .child(
                ui::hit(SharedId(format!("layer-on-word-{k}")))
                    .h(px(18.0))
                    .px(px(5.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .text_color(c(TEXT_4))
                    .hover(|s| s.bg(line(0.10)).text_color(c(TEXT)))
                    .child(ui::mono(word, 9.0))
                    .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.into(), "".into())).into())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.switch_limit(k, cx);
                    })),
            )
            .on_drag(
                DragLayer {
                    k,
                    hung: true,
                    name: name.clone().into(),
                },
                |d, _, _, cx| {
                    let n = d.name.clone();
                    cx.new(|_| LayerGhost(n))
                },
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.viewer.current_overlay = k;
                this.changed(cx);
            }));
        Some(
            div()
                .relative()
                .child(
                    div()
                        .absolute()
                        .left(px(13.0))
                        .top(px(-2.0))
                        .w(px(1.0))
                        .h(px((HUNG_H + 2.0) * q))
                        .bg(line(0.22)),
                )
                .child(row)
                .into_any_element(),
        )
    }

    /// The slot opening under layer `k` while a carried row is over it.
    pub(crate) fn hang_slot(&self, k: usize) -> Option<AnyElement> {
        let carry = self.layer_carry.as_ref()?;
        if carry.shown != Some(k) {
            return None;
        }
        let p = carry.slot.eased(self.motion.reduced);
        if p <= 0.01 {
            return None;
        }
        let onto = self.viewer.overlays.get(k)?;
        let what = vb_app::names::short(&carry.drag.name);
        let whom = vb_app::names::short(&onto.name);
        let words = format!(
            "{}{what}{}{whom}",
            self.tr("放下 = 用 ", "Drop: "),
            self.tr(" 切 ", " cuts ")
        );
        Some(
            div()
                .ml(px(INDENT))
                .h(px(HUNG_H * p))
                .overflow_hidden()
                .rounded(px(4.0))
                .border_1()
                .border_dashed()
                .border_color(ca(TEXT, 0.4 * p.min(1.0)))
                .flex()
                .items_center()
                .px(px(8.0))
                .child(
                    ui::mono(words, 9.0)
                        .text_color(c(TEXT))
                        .opacity(((p - 0.5) * 2.0).clamp(0.0, 1.0)),
                )
                .into_any_element(),
        )
    }

    /// How lit layer `k`'s row is as a drop target (0 – 1).
    pub(crate) fn hang_target(&self, k: usize) -> f32 {
        match &self.layer_carry {
            Some(c) if c.shown == Some(k) => c.slot.eased(self.motion.reduced).min(1.0),
            _ => 0.0,
        }
    }

    /// Whether layer `k`'s own row is the one being carried.
    pub(crate) fn layer_carried(&self, k: usize) -> bool {
        self.layer_carry
            .as_ref()
            .is_some_and(|c| !c.drag.hung && c.drag.k == k)
    }

    /// Each column's scroll (px), kept so the lit frame stays in view when
    /// it moves; centred when the layer changes (LayersTidy 02 A).
    fn frame_scrolls(&self, i: usize, lit: [(usize, usize); 2]) -> [f32; 2] {
        let (was, mut s) = self.frame_scroll.get();
        for side in 0..2 {
            let (k, n) = lit[side];
            let view = FRAME_ROWS.min(n) as f32 * FRAME_H;
            let top = k as f32 * FRAME_H;
            let (mut at, seen) = s[side];
            if was != i || seen == usize::MAX {
                at = top - view / 2.0 + FRAME_H / 2.0;
            } else if seen != k && (top < at || top + FRAME_H > at + view) {
                // Stepped out of view: bring it in by the side it left.
                at = if top < at { top } else { top + FRAME_H - view };
            }
            let most = (n as f32 * FRAME_H - view).max(0.0);
            s[side] = (at.clamp(0.0, most), k);
        }
        self.frame_scroll.set((i, s));
        [s[0].0, s[1].0]
    }

    /// The frame pair list (board ThreshOn 03 A) for the current layer,
    /// when it has a layer hanging under it and either has frames. Each
    /// column scrolls on its own, six rows high (LayersTidy 02 A).
    pub(crate) fn frame_pairs(&self, cx: &mut Context<Self>) -> Option<Div> {
        let i = self.viewer.current_overlay;
        let l = self.viewer.overlays.get(i)?;
        let on = l.on.as_deref()?;
        if l.frames.len() < 2 && on.frames.len() < 2 {
            return None;
        }
        let ys = self.frame_pair_ys()?;
        let follows = l.follows;
        let scroll = self.frame_scrolls(
            i,
            [(l.frame, l.frames.len()), (on.frame, on.frames.len())],
        );
        let column = |side: usize, layer: &vb_app::overlays::Layer, x: f32, cx: &mut Context<Self>| {
            let n = layer.frames.len();
            let s = scroll[side];
            let view = FRAME_ROWS.min(n) as f32 * FRAME_H;
            let most = (n as f32 * FRAME_H - view).max(0.0);
            let first = (s / FRAME_H).floor() as usize;
            let last = (((s + view) / FRAME_H).ceil() as usize).min(n);
            let mut col = div()
                .id(SharedId(format!("frame-col-{side}")))
                .absolute()
                .left(px(x))
                .top(px(FRAME_HEAD))
                .w(px(FRAME_W))
                .h(px(view))
                .overflow_hidden()
                .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                    let dy = match e.delta {
                        ScrollDelta::Lines(p) => p.y * FRAME_H,
                        ScrollDelta::Pixels(p) => f32::from(p.y),
                    };
                    cx.stop_propagation();
                    if most <= 0.0 {
                        return;
                    }
                    let (k, mut sc) = this.frame_scroll.get();
                    sc[side].0 = (sc[side].0 - dy).clamp(0.0, most);
                    this.frame_scroll.set((k, sc));
                    cx.notify();
                }));
            for k in first..last {
                let name = layer.frames[k].clone();
                col = col.child(
                    ui::hit(SharedId(format!("frame-{side}-{k}")))
                        .absolute()
                        .top(px(k as f32 * FRAME_H - s))
                        .h(px(FRAME_H))
                        .w(px(FRAME_W))
                        .px(px(6.0))
                        .flex()
                        .items_center()
                        .rounded(px(3.0))
                        .cursor_pointer()
                        .text_color(c(TEXT_4))
                        .hover(|s| s.bg(line(0.06)).text_color(c(TEXT_2)))
                        // The lit frame's name is on its pill.
                        .when(k != layer.frame, |d| d.child(ui::mono(name, 10.0)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let from = this.frame_pair_ys();
                            let i = this.viewer.current_overlay;
                            if let Some(l) = this.viewer.overlays.get_mut(i) {
                                let target = if side == 0 { Some(l) } else { l.on.as_deref_mut() };
                                if let Some(t) = target
                                    && let Err(e) = t.set_frame(k)
                                {
                                    eprintln!("voxelbase: {e}");
                                }
                            }
                            this.frame_moved(from);
                            this.changed(cx);
                        })),
                );
            }
            // The lit frame, gliding: a white pill with its name in ink.
            let lit = layer.frames[layer.frame].clone();
            col = col.child(
                div()
                    .absolute()
                    .top(px(ys[side] - s))
                    .h(px(FRAME_H))
                    .w(px(FRAME_W))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .rounded(px(3.0))
                    .bg(c(TEXT))
                    .text_color(c(INK))
                    .child(ui::mono(lit, 10.0)),
            );
            // More above or below: the edge fades (as other lists do).
            let fade = |top: bool| {
                let (a, b) = if top { (1.0, 0.0) } else { (0.0, 1.0) };
                let id = format!("frame-col-{side}-fade{}", if top { "-top" } else { "" });
                ui::probe(div(), ui::Probe::Overlay, id)
                    .absolute()
                    .left_0()
                    .right_0()
                    .h(px(ui::EDGE_FADE))
                    .when(top, |d| d.top_0())
                    .when(!top, |d| d.bottom_0())
                    .bg(gpui::linear_gradient(
                        180.0,
                        gpui::linear_color_stop(ca(ui::FROSTED, a), 0.0),
                        gpui::linear_color_stop(ca(ui::FROSTED, b), 1.0),
                    ))
            };
            col.when(s > 0.5, |d| d.child(fade(true)))
                .when(s < most - 0.5, |d| d.child(fade(false)))
        };
        let left = column(0, l, 0.0, cx);
        let right = column(1, on, FRAME_W + FRAME_GAP, cx);
        let views = [l.frames.len(), on.frames.len()].map(|n| FRAME_ROWS.min(n) as f32 * FRAME_H);
        let h = FRAME_HEAD + views[0].max(views[1]);
        // The link's ends: on the lit frames, or stopped at the edge a lit
        // frame scrolled past, as a small arrow (▴ ▾).
        let end = |side: usize| {
            let y = ys[side] - scroll[side] + FRAME_H / 2.0;
            let off = if y < 0.0 {
                -1.0
            } else if y > views[side] {
                1.0
            } else {
                0.0
            };
            (FRAME_HEAD + y.clamp(0.0, views[side]), off)
        };
        let ((ly, loff), (ry, roff)) = (end(0), end(1));
        let link = gpui::canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                let o = b.origin;
                let a = (FRAME_W + 4.0, ly);
                let z = (FRAME_W + FRAME_GAP - 4.0, ry);
                let pt = |x: f32, y: f32| o + gpui::point(px(x), px(y));
                let colour = c(TEXT);
                let dash = if follows { 1.0 } else { 3.0 / 6.0 };
                // Solid, or dashes of 3 px every 6.
                let len = ((z.0 - a.0).powi(2) + (z.1 - a.1).powi(2)).sqrt();
                let pieces = if follows { 1 } else { (len / 6.0).ceil() as usize };
                for n in 0..pieces {
                    let t0 = n as f32 / pieces as f32;
                    let t1 = (t0 + dash / pieces as f32).min(1.0);
                    let mut path = gpui::PathBuilder::stroke(px(1.0));
                    path.move_to(pt(a.0 + (z.0 - a.0) * t0, a.1 + (z.1 - a.1) * t0));
                    path.line_to(pt(a.0 + (z.0 - a.0) * t1, a.1 + (z.1 - a.1) * t1));
                    if let Ok(p) = path.build() {
                        window.paint_path(p, colour);
                    }
                }
                for ((x, y), off) in [(a, loff), (z, roff)] {
                    if off == 0.0 {
                        let r = 2.0;
                        window.paint_quad(
                            gpui::fill(
                                gpui::Bounds::new(pt(x - r, y - r), gpui::size(px(2.0 * r), px(2.0 * r))),
                                colour,
                            )
                            .corner_radii(px(r)),
                        );
                    } else {
                        // Pointing the way the lit frame went.
                        let mut path = gpui::PathBuilder::fill();
                        path.move_to(pt(x, y + 3.5 * off));
                        path.line_to(pt(x - 3.0, y - 1.5 * off));
                        path.line_to(pt(x + 3.0, y - 1.5 * off));
                        path.close();
                        if let Ok(p) = path.build() {
                            window.paint_path(p, colour);
                        }
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        // A click on the link turns following on or off.
        let toggle = ui::hit("frame-link")
            .absolute()
            .left(px(FRAME_W))
            .top(px(FRAME_HEAD))
            .w(px(FRAME_GAP))
            .h(px(h - FRAME_HEAD))
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                let i = this.viewer.current_overlay;
                if let Some(l) = this.viewer.overlays.get_mut(i) {
                    l.follows = !l.follows;
                }
                this.changed(cx);
            }));
        // Two lines, nothing over anything (R1): "COLOUR · 1/14", then the
        // file, quiet; the cut's file is "the same file" when it is.
        let head = |id: &'static str, kind: String, file: String, full: String, x: f32| {
            div()
                .absolute()
                .left(px(x + 6.0))
                .top(px(0.0))
                .w(px(FRAME_W - 6.0))
                .flex()
                .flex_col()
                .child(ui::mono(kind, 9.0).text_color(c(TEXT_4)).whitespace_nowrap())
                .child(ui::long_name(id, file, full, 10.0, c(ui::FROSTED)).text_color(c(TEXT_4)))
        };
        let count = |layer: &vb_app::overlays::Layer| {
            format!("{}/{}", layer.frame + 1, layer.frames.len())
        };
        let colour = format!("{} · {}", self.tr("色", "colour"), count(l));
        let cut = format!("{} · {}", self.tr("切", "cut"), count(on));
        let same = l.path.is_some() && l.path == on.path;
        let lname = vb_app::names::short(&l.name);
        let rname = if same {
            self.tr("同一个文件", "same file").to_string()
        } else {
            vb_app::names::short(&on.name)
        };
        let (word, hint) = if follows {
            (
                self.tr("━ 跟着", "━ follows"),
                self.tr(", . 一次走一对", ", . step the pair"),
            )
        } else {
            (
                self.tr("┄ 固定", "┄ fixed"),
                self.tr(", . 只走色", ", . step the colour"),
            )
        };
        Some(
            div()
                .px(px(14.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .relative()
                        .w(px(2.0 * FRAME_W + FRAME_GAP))
                        .h(px(h))
                        .child(head("frame-head-0", colour, lname, l.name.clone(), 0.0))
                        .child(head(
                            "frame-head-1",
                            cut,
                            rname,
                            on.name.clone(),
                            FRAME_W + FRAME_GAP,
                        ))
                        .child(left)
                        .child(right)
                        .child(link)
                        .child(toggle),
                )
                .child(
                    div()
                        .h(px(20.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(ui::mono(word, 9.0).text_color(c(TEXT_2)))
                        .child(div().flex_1())
                        .child(ui::mono(hint, 9.0).text_color(c(TEXT_4))),
                ),
        )
    }
}

/// The lit frame's top, counted from the column's first frame.
fn frame_y(k: usize, _n: usize) -> f32 {
    k as f32 * FRAME_H
}

fn rgb(c3: [u8; 3]) -> u32 {
    ((c3[0] as u32) << 16) | ((c3[1] as u32) << 8) | c3[2] as u32
}
