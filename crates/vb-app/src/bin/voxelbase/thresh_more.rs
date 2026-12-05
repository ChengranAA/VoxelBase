//! The threshold's details (board ThreshMore): folded under the word
//! THRESHOLD on the LAYERS page, six rows open on a thin line when it is
//! pressed (01 A) — BY, RANGE, EDGE, OUTLINE, MIN, GRID (02) — the line
//! growing first and the rows dropping in one after another (05 A). A
//! row that is not as a layer opens carries a red dot, and so does the
//! word while folded (R2). Numbers can be typed where they are (04 A): a
//! click turns the figure into a field of the same width.

use super::*;
use std::rc::Rc;
use vb_app::overlays::{By, Range, Typed};
use vb_render::{Edge, Sampling};

/// A number that can be typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NumField {
    Threshold,
    Lo,
    Hi,
    Min,
    /// The name and a stop's #hex in the colour map editor (ColorMaps 04).
    MapName,
    MapHex,
}

impl NumField {
    fn id(self) -> u32 {
        match self {
            NumField::Threshold => 4,
            NumField::Lo => 5,
            NumField::Hi => 6,
            NumField::Min => 7,
            NumField::MapName => 8,
            NumField::MapHex => 9,
        }
    }
}

/// The number being typed: which, its text, and whether the last ↵ could
/// not be read (red line, the value as it was).
pub(crate) struct NumEdit {
    pub field: NumField,
    pub text: String,
    pub bad: bool,
}

/// Height of a detail row and of its segmented control.
pub(crate) const ROW_H: f32 = 28.0;
pub(crate) const SEG_H: f32 = 24.0;
/// Dots of the MIN strip, and the voxels at its end.
const MIN_DOTS: usize = 28;
const MIN_TOP: f32 = 100.0;
/// The P (and Q) strip (board ColorMaps T2 A): one 1-2-5 step a dot,
/// .1 to 1e-6, so the usual p sit on a dot.
pub(crate) const P_STEPS: [f64; 16] = [
    0.1, 0.05, 0.02, 0.01, 0.005, 0.002, 0.001, 5e-4, 2e-4, 1e-4, 5e-5, 2e-5, 1e-5, 5e-6, 2e-6, 1e-6,
];
pub(crate) const P_DOTS: usize = P_STEPS.len();
/// Where the thin line hangs, from the card's edge.
const LINE_X: f32 = 18.0;

/// The p (or q) of dot `k` of the P strip.
pub(crate) fn p_of_dot(k: usize) -> f64 {
    P_STEPS[k.min(P_DOTS - 1)]
}

/// The dot of the P strip nearest to p (on a log scale).
pub(crate) fn dot_of_p(p: f64) -> usize {
    let l = p.max(1e-12).log10();
    (0..P_DOTS)
        .min_by(|&a, &b| {
            let d = |k: usize| (P_STEPS[k].log10() - l).abs();
            d(a).total_cmp(&d(b))
        })
        .unwrap_or(0)
}

fn min_of_dot(k: usize) -> usize {
    (k as f32 * MIN_TOP / (MIN_DOTS - 1) as f32).round() as usize
}

fn dot_of_min(m: usize) -> usize {
    ((m as f32 / MIN_TOP) * (MIN_DOTS - 1) as f32)
        .round()
        .clamp(0.0, (MIN_DOTS - 1) as f32) as usize
}

impl VoxelBase {
    /// Which rows of the current layer's look are not as it opened, by
    /// name (R2): BY and MIN of the layer that decides, the rest its own.
    fn changed_rows(&self) -> Vec<&'static str> {
        let Some(own) = self.current_layer() else {
            return Vec::new();
        };
        let l = own.cutter();
        let mut out = Vec::new();
        if l.by != By::Stat {
            out.push("by");
        }
        if own.range_mode != Range::Auto {
            out.push("range");
        }
        if own.style.edge != Edge::Hard {
            out.push("edge");
        }
        if own.style.outline {
            out.push("outline");
        }
        if l.cutter().min_on() {
            out.push("min");
        }
        if own.style.sampling != Sampling::Nearest && !own.is_mask() {
            out.push("grid");
        }
        out
    }

    /// THRESHOLD, the word that opens the details: ▸ / ▾ after it, a red
    /// dot while anything below differs from how the layer opened.
    pub(crate) fn thresh_word(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self.thresh_open;
        let marked = !self.changed_rows().is_empty();
        ui::probe_button(div(), "thr-more")
            .id("thr-more")
            // Room for the word, the red dot and ▸, with 4 px to click in
            // on either side; the margin keeps the word on the labels' line.
            .w(px(88.0))
            .ml(px(-4.0))
            .px(px(4.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .cursor_pointer()
            .text_color(c(TEXT_4))
            .hover(|s| s.text_color(c(TEXT)))
            .child(ui::mono("threshold", 10.0))
            .when(marked, |d| {
                d.child(div().size(px(4.0)).rounded(px(2.0)).flex_none().bg(c(LIVE)))
            })
            .child(ui::mono(if open { "▾" } else { "▸" }, 9.0).text_color(c(TEXT_4)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.thresh_open = !this.thresh_open;
                this.thresh_fold.set(this.thresh_open);
                this.changed(cx);
            }))
    }

    /// The six detail rows, folding (05 A): None while folded and still.
    pub(crate) fn thresh_more(&self, cx: &mut Context<Self>) -> Option<Div> {
        let reduced = self.motion.reduced;
        let p = self.thresh_fold.eased(reduced);
        if p <= 0.001 && !self.thresh_fold.moving() {
            return None;
        }
        let own = self.current_layer()?;
        let l = own.cutter();
        let changed = self.changed_rows();
        let mut rows: Vec<AnyElement> = Vec::new();
        let row = |name: &'static str, control: AnyElement| -> AnyElement {
            div()
                .relative()
                .h(px(ROW_H))
                .flex()
                .items_center()
                .gap(px(8.0))
                .pl(px(28.0))
                .pr(px(14.0))
                .when(changed.contains(&name), |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(8.0))
                            .top(px(ROW_H / 2.0 - 2.0))
                            .size(px(4.0))
                            .rounded(px(2.0))
                            .bg(c(LIVE)),
                    )
                })
                .child(ui::caption(name).w(px(50.0)).flex_none())
                .child(control)
                .into_any_element()
        };
        let segs = |items: Vec<Stateful<Div>>| -> AnyElement {
            let mut s = ui::segmented().h(px(SEG_H)).p(px(2.0)).flex_1();
            for i in items {
                s = s.child(i.text_size(px(10.0)));
            }
            s.into_any_element()
        };
        let set = |f: Rc<dyn Fn(&mut vb_app::overlays::Layer)>| {
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                let i = this.viewer.current_overlay;
                if let Some(l) = this.viewer.overlays.get_mut(i) {
                    f(l);
                }
                this.num_edit = None;
                this.changed(cx);
            }
        };
        // BY: the statistic, its p or its q (of the layer that decides).
        let has_p = l.has_p();
        let by = l.by;
        let mut by_segs = Vec::new();
        // The statistic with its degrees of freedom; ≈ on P and Q when p
        // is only estimated (board ColorMaps T1 A).
        let first = match l.dof_text() {
            Some(d) => format!("{} · {d}", l.stat.symbol()),
            None => l.stat.symbol().to_string(),
        };
        let near = if l.p_estimated() { " ≈" } else { "" };
        // Limited to a mask, q counts only the tests inside (MaskFD 02 A).
        let q_word = if own.limited() {
            format!("Q{near} · {}", self.tr("限", "IN"))
        } else {
            format!("Q{near}")
        };
        let words = [first, format!("P{near}"), q_word];
        for (k, (b, word)) in [By::Stat, By::P, By::Q].into_iter().zip(words.iter()).enumerate() {
            let seg = ui::segment(SharedString::from(format!("by-{k}")), word, by == b);
            let seg = if b != By::Stat && !has_p {
                seg.opacity(0.35).cursor_default()
            } else {
                seg.on_click(cx.listener(set(Rc::new(move |l| l.cutter_mut().by = b))))
            };
            by_segs.push(seg);
        }
        rows.push(row("by", segs(by_segs)));
        // RANGE: from the threshold, fixed, from 0 (±).
        let range = own.range_mode;
        let range_segs = vec![
            ui::segment("range-0", "AUTO", range == Range::Auto)
                .on_click(cx.listener(set(Rc::new(|l| l.set_range(Range::Auto))))),
            ui::segment("range-1", "FIXED", matches!(range, Range::Fixed(..)))
                .on_click(cx.listener(set(Rc::new(|l| {
                    if !matches!(l.range_mode, Range::Fixed(..)) {
                        let r = l.fixed_now();
                        l.set_range(r);
                    }
                })))),
            ui::segment("range-2", "±", range == Range::Zero)
                .on_click(cx.listener(set(Rc::new(|l| l.set_range(Range::Zero))))),
        ];
        rows.push(row("range", segs(range_segs)));
        if let Range::Fixed(lo, hi) = range {
            rows.push(self.fixed_row(own, lo, hi, cx).into_any_element());
            if let Some(h) = self.num_hint(&[NumField::Lo, NumField::Hi]) {
                rows.push(h.into_any_element());
            }
        }
        // EDGE: below the threshold, hidden, faint by |v| / t, or its square.
        let edge = own.style.edge;
        let mut edge_segs = Vec::new();
        for (k, (e, word)) in [(Edge::Hard, "HARD"), (Edge::Linear, "LINEAR"), (Edge::Fade, "QUAD")]
            .into_iter()
            .enumerate()
        {
            edge_segs.push(
                ui::segment(SharedString::from(format!("edge-{k}")), word, edge == e)
                    .on_click(cx.listener(set(Rc::new(move |l| l.style.edge = e)))),
            );
        }
        rows.push(row("edge", segs(edge_segs)));
        // OUTLINE: only the edge of what passes.
        let outline = own.style.outline;
        rows.push(row(
            "outline",
            segs(vec![
                ui::segment("outline-0", "OFF", !outline)
                    .on_click(cx.listener(set(Rc::new(|l| l.style.outline = false)))),
                ui::segment("outline-1", "ON", outline)
                    .on_click(cx.listener(set(Rc::new(|l| l.style.outline = true)))),
            ]),
        ));
        // MIN: clusters smaller than this many voxels go; on a surface
        // with a SurfClustSim table, typed "α 0.05" (SurfStats 05 A).
        let min = l.cutter().min_cluster;
        let alpha = l.cutter().min_alpha.filter(|_| l.cutter().on_mesh.is_some());
        let strip = self.scrub(
            view3d_ui::Strip {
                id: "min".into(),
                n: MIN_DOTS,
                at: (min > 0).then(|| dot_of_min(min)),
                mark: None,
                follows: false,
                red: false,
                after: false,
                dot: 3.5,
                w: view3d_ui::STRIP_W,
                figure_w: view3d_ui::FIGURE_W,
                edit: Some(NumField::Min),
            },
            match (alpha, min) {
                (Some(a), _) => format!("α {a}"),
                (None, 0) => "ANY".into(),
                (None, m) => format!("{m}"),
            },
            |k| {
                let m = min_of_dot(k);
                if m == 0 { "ANY".into() } else { format!("{m}") }
            },
            (min > 0 && alpha.is_none()).then_some("vx"),
            move |v, k, twice| {
                let i = v.current_overlay;
                if let Some(l) = v.overlays.get_mut(i) {
                    let c = l.cutter_mut();
                    c.min_cluster = if twice { 0 } else { min_of_dot(k) };
                    c.min_alpha = None;
                }
            },
            cx,
        );
        rows.push(row("min", strip.into_any_element()));
        if let Some(h) = self.num_hint(&[NumField::Min]) {
            rows.push(h.into_any_element());
        }
        // GRID: in voxels, smooth, or AUTO by the zoom (a mask always in
        // voxels); AUTO says in grey which it draws now (ColorMaps T4).
        let sampling = if own.is_mask() { Sampling::Nearest } else { own.style.sampling };
        let mask = own.is_mask();
        let grid_seg = |id: &'static str, word: &'static str, to: Sampling| {
            let on = sampling == to;
            let s = ui::segment(id, word, on);
            if mask {
                s.opacity(if on { 1.0 } else { 0.35 }).cursor_default()
            } else {
                s.on_click(cx.listener(set(Rc::new(move |l| l.style.sampling = to))))
            }
        };
        let grid = segs(vec![
            grid_seg("grid-0", "BLOCK", Sampling::Nearest),
            grid_seg("grid-1", "SMOOTH", Sampling::Linear),
            grid_seg("grid-2", "AUTO", Sampling::Auto),
        ]);
        let grid = match (sampling == Sampling::Auto).then(|| self.auto_grid(own)).flatten() {
            Some(now) => div()
                .flex_1()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(div().flex_1().flex().child(grid))
                .child(
                    ui::mono(format!("→ {now}"), 9.0)
                        .text_color(c(TEXT_4))
                        .whitespace_nowrap(),
                )
                .into_any_element(),
            None => grid,
        };
        rows.push(row("grid", grid));
        Some(self.thresh_folding(p, rows))
    }

    /// What GRID AUTO draws at this zoom, as the renderer decides it:
    /// BLOCK while a voxel covers more than a screen pixel, else SMOOTH.
    fn auto_grid(&self, l: &vb_app::overlays::Layer) -> Option<&'static str> {
        let (plane, rect, _) = self.panes.first()?;
        let mm = self.viewer.view(*plane, *rect).mm_per_pixel;
        let s = l.volume.affine.spacing();
        let voxel = (s[0] + s[1] + s[2]) / 3.0;
        (voxel > 0.0).then_some(if mm / voxel < 1.0 { "BLOCK" } else { "SMOOTH" })
    }

    /// The rows on their way (05 A): see [`fold_rows`].
    fn thresh_folding(&self, p: f32, rows: Vec<AnyElement>) -> Div {
        fold_rows(p, rows, &self.thresh_heights, self.thresh_fold.moving())
    }

    /// RANGE FIXED's ends: a strip lit between them, a press moving the
    /// nearer end there; both numbers typed in place.
    fn fixed_row(&self, l: &vb_app::overlays::Layer, lo: f32, hi: f32, cx: &mut Context<Self>) -> Div {
        use vb_app::dots::{DotField, Ink};
        const N: usize = 28;
        let peak = l.range.0.abs().max(l.range.1.abs()).max(hi).max(1e-6);
        let at = move |v: f32| ((v / peak) * (N - 1) as f32).round().clamp(0.0, (N - 1) as f32) as usize;
        let (a, b) = (at(lo), at(hi));
        let marks = DotField::row((0..N).map(|i| {
            if i == a || i == b {
                Ink::Live
            } else if i > a && i < b {
                Ink::Paper(1.0)
            } else {
                Ink::Faint(0.16)
            }
        }));
        let w = view3d_ui::STRIP_W;
        let bounds = Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
        let measure = bounds.clone();
        let dots = div()
            .relative()
            .w(px(w))
            .h(px(18.0))
            .flex()
            .items_center()
            .child(ui::field(marks).dot(3.5).knob(3.5).pitch(w / N as f32))
            .child(
                canvas(|_, _, _| (), move |b, _, _, _| measure.set(b))
                    .absolute()
                    .inset_0(),
            );
        let strip = ui::probe_button(div(), "range-strip")
            .id("range-strip")
            .flex_none()
            .child(dots)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let k = view3d_ui::scrub_index(e.position.x, bounds.get(), N);
                    let v = peak * k as f32 / (N - 1) as f32;
                    let i = this.viewer.current_overlay;
                    if let Some(l) = this.viewer.overlays.get_mut(i) {
                        let r = if (v - lo).abs() <= (v - hi).abs() {
                            Range::Fixed(v, hi)
                        } else {
                            Range::Fixed(lo, v)
                        };
                        l.set_range(r);
                    }
                    this.num_edit = None;
                    this.changed(cx);
                }),
            );
        let mut fig = |f: NumField, v: f32| {
            let shown = div().child(ui::dots(format!("{v:.1}"), 13.0).text_color(c(TEXT)));
            div()
                .w(px(36.0))
                .flex_none()
                .flex()
                .justify_end()
                .child(self.num_column(f, shown, format!("{v:.1}"), None, cx))
        };
        div()
            .h(px(ROW_H))
            .flex()
            .items_center()
            .gap(px(8.0))
            .pl(px(28.0))
            .pr(px(14.0))
            .child(fig(NumField::Lo, lo).w(px(50.0)).justify_start())
            .child(strip)
            .child(
                div()
                    .w(px(view3d_ui::FIGURE_W))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .child(fig(NumField::Hi, hi)),
            )
    }

    /// A number's column (04 A): the figure, which a click makes a field
    /// in the same place; while typed, the field with its caret.
    pub(crate) fn num_column(
        &self,
        f: NumField,
        shown: Div,
        now: String,
        unit: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(e) = self.num_edit.as_ref().filter(|e| e.field == f) {
            return div()
                .h(px(20.0))
                .min_w(px(44.0))
                // The caret's end sits close to the edge: a typed P
                // (“P .001”) fits the column whole.
                .pl(px(4.0))
                .pr(px(2.0))
                .flex()
                .items_center()
                .justify_end()
                // Longer than the field: its start goes under the edge,
                // the end with the caret stays in view (§7.58 8).
                .overflow_hidden()
                .rounded(px(4.0))
                .bg(c(INK))
                .border_1()
                .border_color(if e.bad { c(LIVE) } else { line(0.45) })
                .child(
                    ui::mono(self.with_caret(&e.text), 11.0)
                        .flex_none()
                        .text_color(c(TEXT))
                        .whitespace_nowrap(),
                )
                .into_any_element();
        }
        let start = match f {
            NumField::Threshold => self.threshold_text(),
            NumField::Min if now == "ANY" => String::new(),
            _ => now,
        };
        ui::probe_button(div(), format!("num-{}", f.id()))
            .id(SharedString::from(format!("num-{}", f.id())))
            .px(px(4.0))
            .rounded(px(3.0))
            .cursor(gpui::CursorStyle::IBeam)
            .hover(|s| s.bg(line(0.10)))
            .child(shown)
            .children(unit.filter(|_| false).map(ui::caption))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.num_edit = Some(NumEdit {
                        field: f,
                        text: start.clone(),
                        bad: false,
                    });
                    this.caret = (0, f.id());
                    this.preedit.clear();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// The threshold as a field starts: in what BY says.
    fn threshold_text(&self) -> String {
        let Some(l) = self.current_layer().map(|l| l.cutter()) else {
            return String::new();
        };
        match l.by {
            By::P => l.p().map(|p| format!("p {}", vb_app::overlays::show_p(p))),
            By::Q => l.q().map(|q| format!("q {}", vb_app::overlays::show_p(q))),
            By::Stat => None,
        }
        .unwrap_or_else(|| format!("{:.2}", l.style.threshold))
    }

    /// Under a field being typed: what ↵ would do, or why it cannot.
    pub(crate) fn num_hint(&self, fields: &[NumField]) -> Option<Div> {
        let e = self.num_edit.as_ref().filter(|e| fields.contains(&e.field))?;
        let l = self.current_layer()?.cutter();
        let (text, bad) = match e.field {
            NumField::Threshold => match self.typed_threshold(&e.text) {
                Some(Typed::P(p)) => match l.threshold_for_p(p) {
                    Some(t) => (format!("p {} → {} {t:.2}", vb_app::overlays::show_p(p), l.stat.symbol().to_lowercase()), false),
                    None => (self.tr("这张图没有 p", "No p for this map").to_string(), true),
                },
                Some(Typed::Q(q)) => match l.threshold_for_q(q) {
                    Some(t) => (format!("q {} → {} {t:.2}", vb_app::overlays::show_p(q), l.stat.symbol().to_lowercase()), false),
                    None => (self.tr("这张图没有 q", "No q for this map").to_string(), true),
                },
                Some(Typed::Value(v)) => match l.p_at(v) {
                    Some(p) => (format!("{v} → p {}", vb_app::overlays::show_p(p)), false),
                    None => (String::new(), false),
                },
                None => (self.tr("要一个数，或 p .001", "A number, or p .001").to_string(), true),
            },
            NumField::Min => match e.text.trim() {
                "" => ("ANY".into(), false),
                t if t.parse::<usize>().is_ok() => (String::new(), false),
                _ => (self.tr("要一个整数", "A whole number").to_string(), true),
            },
            NumField::MapName => match e.text.trim() {
                "" => (self.tr("要一个名字", "A name").to_string(), true),
                _ => (String::new(), false),
            },
            NumField::MapHex => match map_more::parse_hex(&e.text) {
                Some(_) => (String::new(), false),
                None => (self.tr("要 #RRGGBB", "#RRGGBB").to_string(), true),
            },
            _ => match e.text.trim().parse::<f32>() {
                Ok(v) if v >= 0.0 => (String::new(), false),
                _ => (self.tr("要一个数", "A number").to_string(), true),
            },
        };
        if text.is_empty() {
            return None;
        }
        Some(
            div()
                .h(px(16.0))
                .pr(px(14.0))
                .flex()
                .justify_end()
                .child(ui::mono(text, 10.0).text_color(if bad && e.bad { c(LIVE) } else { c(TEXT_4) })),
        )
    }

    /// What was typed as a threshold: under BY P or Q a bare number below
    /// 1 is a p or a q.
    fn typed_threshold(&self, text: &str) -> Option<Typed> {
        let typed = vb_app::overlays::parse_threshold(text)?;
        let by = self.current_layer().map_or(By::Stat, |l| l.cutter().by);
        Some(match (typed, by) {
            (Typed::Value(v), By::P) if v > 0.0 && v < 1.0 => Typed::P(v as f64),
            (Typed::Value(v), By::Q) if v > 0.0 && v < 1.0 => Typed::Q(v as f64),
            (t, _) => t,
        })
    }

    /// The text being typed into a number, if any.
    pub(crate) fn num_text(&mut self) -> Option<&mut String> {
        self.num_edit.as_mut().map(|e| {
            e.bad = false;
            &mut e.text
        })
    }

    /// Which typed number this is, for the caret.
    pub(crate) fn num_typing_id(&self) -> Option<u32> {
        self.num_edit.as_ref().map(|e| e.field.id())
    }

    /// Keys while a number is typed: ↵ takes it, Esc lets it go, Tab
    /// takes it and goes to the next number, ↑ ↓ step it (⇧ ten steps).
    pub(crate) fn num_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(field) = self.num_edit.as_ref().map(|n| n.field) else {
            return false;
        };
        let m = e.keystroke.modifiers;
        match e.keystroke.key.as_str() {
            "enter" => {
                if self.num_take() {
                    self.num_edit = None;
                }
            }
            "escape" => self.num_edit = None,
            "tab" => {
                if self.num_take() {
                    let order = self.num_order();
                    let k = order.iter().position(|f| *f == field).unwrap_or(0);
                    let step = if m.shift { order.len() - 1 } else { 1 };
                    let next = order[(k + step) % order.len()];
                    self.num_edit = Some(NumEdit {
                        field: next,
                        text: self.num_now(next),
                        bad: false,
                    });
                    self.caret = (0, next.id());
                }
            }
            k @ ("up" | "down") => {
                let d = if k == "up" { 1 } else { -1 } * if m.shift { 10 } else { 1 };
                self.num_step(field, d);
                if let Some(n) = self.num_edit.as_mut() {
                    n.text = String::new();
                }
                let text = self.num_now(field);
                if let Some(n) = self.num_edit.as_mut() {
                    n.text = text;
                    n.bad = false;
                }
                self.caret = (0, field.id());
            }
            _ if m.control || m.platform => return false,
            _ => return true,
        }
        self.changed(cx);
        true
    }

    /// The numbers that can be typed now, in order.
    fn num_order(&self) -> Vec<NumField> {
        let mut out = vec![NumField::Threshold];
        if self.thresh_open {
            if self.current_layer().is_some_and(|l| matches!(l.range_mode, Range::Fixed(..))) {
                out.extend([NumField::Lo, NumField::Hi]);
            }
            out.push(NumField::Min);
        }
        out
    }

    /// A number as its field starts.
    fn num_now(&self, f: NumField) -> String {
        let Some(own) = self.current_layer() else {
            return String::new();
        };
        match (f, own.range_mode) {
            (NumField::Threshold, _) => self.threshold_text(),
            (NumField::MapName | NumField::MapHex, _) => self.map_edit_text(f),
            (NumField::Lo, Range::Fixed(lo, _)) => format!("{lo:.1}"),
            (NumField::Hi, Range::Fixed(_, hi)) => format!("{hi:.1}"),
            (NumField::Min, _) => match (own.cutter().min_alpha, own.cutter().min_cluster) {
                (Some(a), _) if own.cutter().on_mesh.is_some() => format!("α {a}"),
                (_, 0) => String::new(),
                (_, m) => m.to_string(),
            },
            _ => String::new(),
        }
    }

    /// ↑ ↓ on a number: one step of its strip.
    fn num_step(&mut self, f: NumField, d: i32) {
        let i = self.viewer.current_overlay;
        let Some(own) = self.viewer.overlays.get_mut(i) else {
            return;
        };
        match f {
            NumField::Threshold => {
                let l = own.cutter_mut();
                match (l.by, l.p()) {
                    (By::P | By::Q, Some(p)) => {
                        let k = dot_of_p(p) as i32 + d;
                        let p = p_of_dot(k.clamp(0, P_DOTS as i32 - 1) as usize);
                        let typed = if l.by == By::P { Typed::P(p) } else { Typed::Q(p) };
                        l.type_threshold(typed);
                    }
                    _ => l.nudge_threshold(d),
                }
            }
            NumField::Min => {
                let l = own.cutter_mut();
                l.min_cluster = (l.min_cluster as i64 + d as i64).max(0) as usize;
            }
            NumField::Lo | NumField::Hi => {
                if let Range::Fixed(lo, hi) = own.range_mode {
                    let s = own.stat.step() * d as f32;
                    let r = if f == NumField::Lo {
                        Range::Fixed((lo + s).max(0.0), hi)
                    } else {
                        Range::Fixed(lo, (hi + s).max(0.0))
                    };
                    own.set_range(r);
                }
            }
            NumField::MapName | NumField::MapHex => {}
        }
    }

    /// Take what was typed; false (and the red line) when it cannot be
    /// read, the value left as it was.
    fn num_take(&mut self) -> bool {
        let Some(e) = self.num_edit.as_ref() else {
            return true;
        };
        let (field, text) = (e.field, e.text.clone());
        if matches!(field, NumField::MapName | NumField::MapHex) {
            let ok = self.map_edit_take(field, &text);
            if !ok && let Some(e) = self.num_edit.as_mut() {
                e.bad = true;
            }
            return ok;
        }
        let typed = self.typed_threshold(&text);
        let i = self.viewer.current_overlay;
        let Some(own) = self.viewer.overlays.get_mut(i) else {
            return true;
        };
        let ok = match field {
            NumField::Threshold => typed.is_some_and(|t| own.cutter_mut().type_threshold(t)),
            NumField::Min => {
                let c = own.cutter_mut();
                let t = text.trim();
                // "α 0.05", "a0.05", or on a surface a bare fraction.
                let a = t
                    .trim_start_matches(['α', 'a', 'A'])
                    .trim_end_matches('α')
                    .trim();
                let alpha = (t != a || (c.on_mesh.is_some() && t.contains('.')))
                    .then(|| a.parse::<f64>().ok())
                    .flatten()
                    .filter(|a| *a > 0.0 && *a < 1.0);
                match (t, alpha) {
                    ("", _) => {
                        c.min_cluster = 0;
                        c.min_alpha = None;
                        true
                    }
                    (_, Some(a)) if c.on_mesh.is_some() => {
                        c.min_alpha = Some(a);
                        true
                    }
                    (t, _) => t
                        .parse::<usize>()
                        .map(|m| {
                            c.min_cluster = m;
                            c.min_alpha = None;
                        })
                        .is_ok(),
                }
            }
            NumField::Lo | NumField::Hi => match (text.trim().parse::<f32>(), own.range_mode) {
                (Ok(v), Range::Fixed(lo, hi)) if v >= 0.0 && v.is_finite() => {
                    own.set_range(if field == NumField::Lo {
                        Range::Fixed(v, hi)
                    } else {
                        Range::Fixed(lo, v)
                    });
                    true
                }
                _ => false,
            },
            // Taken by the colour map editor above.
            NumField::MapName | NumField::MapHex => true,
        };
        if !ok && let Some(e) = self.num_edit.as_mut() {
            e.bad = true;
        }
        ok
    }
}

fn line_c() -> gpui::Rgba {
    line(0.14)
}

/// Rows folding open under a thin line (ThreshMore 05 A, also the MAP
/// list): the height and the line grow with `p`, each row a little later,
/// dropping 4 px as it fades in; folding, the other way round. Heights are
/// the rows' own, measured into `heights`.
pub(crate) fn fold_rows(
    p: f32,
    rows: Vec<AnyElement>,
    heights: &Rc<std::cell::Cell<f32>>,
    moving: bool,
) -> Div {
    let n = rows.len();
    let full = heights.get().max(ROW_H * n as f32);
    let h = full * (p / 0.8).min(1.0);
    let line = full * p.min(1.0);
    let step = 0.25 / (n.max(2) - 1) as f32;
    let rows = rows.into_iter().enumerate().map(|(i, e)| {
        let a = ((p - 0.3 - step * i as f32) / 0.45).clamp(0.0, 1.0);
        div()
            .relative()
            .top(px(-4.0 * (1.0 - a)))
            .opacity(a)
            .child(e)
    });
    let heights = heights.clone();
    let still = p >= 0.999 && !moving;
    div()
        .relative()
        .when(!still, |d| d.h(px(h)).overflow_hidden())
        .child(
            div()
                .absolute()
                .left(px(LINE_X))
                .top_0()
                .w(px(1.0))
                .h(px(line))
                .bg(line_c()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .children(rows)
                .on_children_prepainted(move |b, _, _| {
                    let sum: f32 = b.iter().map(|r| f32::from(r.size.height)).sum();
                    if sum > 0.0 {
                        heights.set(sum);
                    }
                }),
        )
}
