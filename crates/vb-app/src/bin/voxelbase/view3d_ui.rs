//! The 3D card's DRAW / LEVEL / CUT rows (board Volume3D 04 T2): what 3D
//! draws without (or besides) a segmentation, the level of its surface,
//! and how the crosshair cuts it. And (board Solo3D, in every layout): the
//! PLANE knife's DEPTH, the LIGHT ball, the labels' OPACITY, and the six
//! sides on the 3D strip.

use super::*;
use vb_app::solo3d::Side;
use vb_app::volume3d::{Cut, Draw};

/// The light ball's side (logical px).
const BALL: f32 = 56.0;
/// Dots of the OPACITY row (5 % each).
const OPACITY_DOTS: usize = 20;
/// Dots of the LEVEL, DEPTH, SOFT and GLOSS rows (DEPTH's middle is one
/// of them; SOFT and GLOSS go by 5 %).
const STRIP: usize = 21;
/// Every strip of the card is this long, whatever its number says.
pub(crate) const STRIP_W: f32 = 152.0;
/// The number after a strip of the card: a column this wide, the number
/// at its right, so the strip never moves as the number grows.
pub(crate) const FIGURE_W: f32 = 58.0;
/// The end of a LEVEL row: `auto` on the first, × on the others.
const LEVEL_END_W: f32 = 34.0;
/// The ≥ / ≤ before a LEVEL strip, with its gap (board WhiteBg 01 A).
const SIGN_W: f32 = 18.0;
/// The name column of the card's rows.
pub(crate) const NAME_W: f32 = 62.0;

/// A row of the card: its name on the left, the control after it.
/// The steps a LEVEL's opacity takes, a click at a time.
const LEVEL_OPACITY: [f32; 5] = [1.0, 0.7, 0.5, 0.3, 0.15];

pub(crate) fn row(name: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_h(px(26.0))
        .child(ui::caption(name).w(px(NAME_W)).flex_none())
}

/// A DETAIL step in millimetres: at most two decimals, no trailing zeros.
pub(crate) fn detail_mm(mm: f64) -> String {
    let s = format!("{mm:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

/// One choice of a row: a word, the chosen one on paper.
fn seg(id: SharedString, word: &str, on: bool) -> Stateful<Div> {
    let base = ui::probe_button(div(), id.to_string())
        .id(id)
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(3.0))
        .cursor_pointer()
        .child(ui::tracked(word, ui::MONO, 10.0, 0.08));
    if on {
        base.bg(c(TEXT)).text_color(c(INK))
    } else {
        base.text_color(c(TEXT_4))
            .hover(|s| s.text_color(c(TEXT)).bg(line(0.06)))
    }
}

/// [`seg`] for a name that may be long (a layer's file): it fades at the
/// end of its box and says the whole on hover (names.md F2, F3).
fn seg_name(id: String, name: String, on: bool) -> Stateful<Div> {
    let need: ui::Need = {
        let t = name.clone();
        std::rc::Rc::new(move |cx| ui::tracked_width(cx, &t, ui::MONO, 10.0, 0.08))
    };
    let ground = if on { c(TEXT) } else { c(ui::FROSTED) };
    let label = ui::faded_tip(
        format!("{id}-name"),
        ui::tracked(&name, ui::MONO, 10.0, 0.08).whitespace_nowrap(),
        need,
        name.clone(),
        ground,
        true,
    )
    .min_w_0()
    .overflow_hidden();
    let base = ui::probe_button(div(), id.clone())
        .id(SharedString::from(id))
        .max_w(px(160.0))
        .min_w_0()
        .flex_shrink(1.0)
        .overflow_hidden()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(3.0))
        .cursor_pointer()
        .child(label);
    if on {
        base.bg(c(TEXT)).text_color(c(INK))
    } else {
        base.text_color(c(TEXT_4)).hover(|s| s.text_color(c(TEXT)))
    }
}

/// A value in dot figures, with its unit in a caption.
fn figure(n: String, unit: Option<&'static str>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .child(ui::dots(n, 13.0).text_color(c(TEXT)))
        .children(unit.map(ui::caption))
}

/// Picks a strip's dot: the app, the dot, whether it was a double click.
pub(crate) type Pick = Rc<dyn Fn(&mut VoxelBase, usize, bool)>;

/// A dot strip being dragged (board Look3D 01 A).
#[derive(Clone)]
pub(crate) struct ScrubDrag {
    pub id: SharedString,
    pub n: usize,
    pub bounds: Bounds<Pixels>,
    pub last: usize,
    pub pick: Pick,
}

/// The dot under `x` of a strip of `n` dots laid out in `b`.
pub(crate) fn scrub_index(x: Pixels, b: Bounds<Pixels>, n: usize) -> usize {
    let w = f32::from(b.size.width).max(1.0);
    let t = (f32::from(x - b.origin.x) / w).clamp(0.0, 0.9999);
    ((t * n as f32) as usize).min(n.saturating_sub(1))
}

/// What a dot strip shows.
pub(crate) struct Strip {
    pub id: SharedString,
    pub n: usize,
    /// The value's dot; None: nothing (0, hidden).
    pub at: Option<usize>,
    /// A grey middle dot (DEPTH): then only the value's dot is lit.
    pub mark: Option<usize>,
    /// The value follows the level above (board Look3D 04 A): drawn dim.
    pub follows: bool,
    /// The strip says where (DEPTH, LEVEL, a threshold): the value's dot
    /// is red. Otherwise it says how much: lit up to the value, which ends
    /// in a white dot 2 px larger (board DotSliders 00′).
    pub red: bool,
    /// Lit on the far side of the value (a threshold keeps what is above
    /// it, board DotSliders 02 A).
    pub after: bool,
    pub dot: f32,
    /// The strip's length, and the width of the number's column.
    pub w: f32,
    pub figure_w: f32,
    /// The number can be typed (board ThreshMore 04 A): a click turns it
    /// into a field where it is.
    pub edit: Option<super::thresh_more::NumField>,
}

use std::rc::Rc;
use gpui::{Bounds, Pixels};

impl VoxelBase {
    /// A dot strip: the brush scale's row of dots (the same hover that
    /// swells the dot under the pointer and lights the way to it), the
    /// value's dot red (board Look3D 01 A). The whole strip is the handle
    /// and the pointer keeps its shape; a press goes there, a drag keeps
    /// going, a double click is `pick(…, true)`. The strip is `w` long and
    /// the number sits in a column of its own, so neither moves the other.
    pub(crate) fn scrub(
        &self,
        st: Strip,
        now: String,
        text: impl Fn(usize) -> String,
        unit: Option<&'static str>,
        pick: impl Fn(&mut vb_app::Viewer, usize, bool) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        self.scrub_app(st, now, text, unit, move |a, i, t| pick(&mut a.viewer, i, t), cx)
    }

    /// [`Self::scrub`] for a value the app keeps rather than the viewer.
    pub(crate) fn scrub_app(
        &self,
        st: Strip,
        now: String,
        text: impl Fn(usize) -> String,
        unit: Option<&'static str>,
        pick: impl Fn(&mut VoxelBase, usize, bool) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        use vb_app::dots::{DotField, Ink, LIVE_RGB};
        let pick: Pick = Rc::new(pick);
        let dragging = self.scrub_drag.as_ref().is_some_and(|d| d.id == st.id);
        let hover = self
            .scrub_hover
            .as_ref()
            .filter(|(id, _)| *id == st.id && !dragging)
            .map(|(_, i)| *i);
        let at = st.at;
        let marks = DotField::row((0..st.n).map(|i| {
            let toward = |h: usize| match at {
                Some(a) => i > a.min(h) && i <= a.max(h) && i != a,
                None => i <= h,
            };
            match hover {
                Some(h) if toward(h) => Ink::Faint(0.45),
                _ if at == Some(i) => match (st.red, st.follows) {
                    (true, true) => Ink::Tint(LIVE_RGB, 0.55),
                    (true, false) => Ink::Live,
                    (false, f) => Ink::Paper(if f { 0.42 } else { 1.0 }),
                },
                _ if st.mark == Some(i) => Ink::Paper(0.6),
                _ if st.mark.is_none()
                    && at.is_some_and(|a| if st.after { i > a } else { i < a }) =>
                {
                    Ink::Paper(if st.follows { 0.42 } else { 1.0 })
                }
                _ => Ink::Faint(0.16),
            }
        }));
        let marks = marks.with_knob(at.filter(|_| !st.red));
        let pitch = st.w / st.n.max(1) as f32;
        let drawn = match hover {
            Some(_) => self.scrub_dot.draw(marks, 2.25, self.motion.reduced),
            None => ui::field(marks),
        }
        .dot(st.dot)
        .knob(if st.red { st.dot } else { st.dot + 2.0 })
        .pitch(pitch);
        let mut dots = div()
            .relative()
            .w(px(st.w))
            .flex_none()
            .h(px(18.0))
            .flex()
            .items_center()
            .child(drawn);
        let bounds = Rc::new(std::cell::Cell::new(Bounds::default()));
        let measure = bounds.clone();
        dots = dots.child(
            canvas(|_, _, _| (), move |b, _, _, _| measure.set(b))
                .absolute()
                .inset_0(),
        );
        let n = st.n;
        let (id1, id2, id3) = (st.id.clone(), st.id.clone(), st.id.clone());
        let (b1, b2) = (bounds.clone(), bounds);
        let handle = ui::probe_button(div(), st.id.to_string())
            .id(st.id.clone())
            .flex_none()
            .flex()
            .items_center()
            .child(dots)
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                let i = scrub_index(e.position.x, b1.get(), n);
                if this.scrub_hover.as_ref() != Some(&(id1.clone(), i)) {
                    this.scrub_hover = Some((id1.clone(), i));
                    this.scrub_dot.set(Some(i));
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                if !*on && this.scrub_hover.as_ref().is_some_and(|(id, _)| *id == id2) {
                    this.scrub_hover = None;
                    this.scrub_dot.set(None);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.motion.input();
                    this.num_edit = None;
                    let b = b2.get();
                    let i = scrub_index(e.position.x, b, n);
                    pick(this, i, e.click_count >= 2);
                    this.scrub_drag = (e.click_count < 2).then(|| ScrubDrag {
                        id: id3.clone(),
                        n,
                        bounds: b,
                        last: i,
                        pick: pick.clone(),
                    });
                    this.changed(cx);
                }),
            );
        let shown = match hover {
            Some(h) => figure(text(h), unit).opacity(0.45),
            None => figure(now.clone(), unit),
        };
        let column = match st.edit {
            Some(f) => self.num_column(f, shown, now, unit, cx),
            None => shown.when(st.follows, |d| d.opacity(0.45)).into_any_element(),
        };
        div()
            .flex()
            .flex_1()
            .items_center()
            .gap(px(8.0))
            .child(handle)
            .child(
                div()
                    .w(px(st.figure_w))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .child(column),
            )
    }

    /// A strip drag under way: the dot under the pointer, when it changed.
    pub(crate) fn scrub_move(&mut self, x: Pixels) -> bool {
        let Some(d) = &mut self.scrub_drag else {
            return false;
        };
        let i = scrub_index(x, d.bounds, d.n);
        if i == d.last {
            return true;
        }
        d.last = i;
        let pick = d.pick.clone();
        pick(self, i, false);
        true
    }

    /// The SURFACE strip: all five words, PIAL to FLAT; dots run from
    /// the first laid shape to the last, four to a step; a shape not laid
    /// on is a hollow ring and a dim word, a click lays on the file beside
    /// it (board SurfLayers 02 A).
    fn surface_strip(&self, stops: &[vb_app::morph::Stop], cx: &mut Context<Self>) -> Div {
        use vb_app::morph::{ShapeNote, Stop};
        const PER: usize = 4;
        // The pitch of the whole strip, PIAL to FLAT.
        let pitch = STRIP_W / (4 * PER + 1) as f32;
        let first = stops[0].at();
        let last = stops[stops.len() - 1].at();
        let n = ((last - first).round() as usize) * PER + 1;
        let at = self.viewer.surface_at();
        let i_at = (((at - first) * PER as f32).round().max(0.0) as usize).min(n - 1);
        let strip = self.scrub(
            Strip {
                id: "d3-surface".into(),
                n,
                at: Some(i_at),
                mark: None,
                red: true,
                after: false,
                follows: false,
                dot: 4.0,
                w: pitch * n as f32,
                figure_w: 0.0,
                edit: None,
            },
            String::new(),
            |_| String::new(),
            None,
            move |v, i, twice| {
                if twice {
                    if let Some(&s) = v.surface_stops().first() {
                        v.glide_surface(s, true);
                    }
                } else {
                    v.finish_surface_glide();
                    v.set_surface_at(first + i as f32 / PER as f32);
                }
            },
            cx,
        );
        let x_of = |k: Stop| k.at() * PER as f32 * pitch + 2.0;
        let mut track = div()
            .relative()
            .w(px(STRIP_W))
            .h(px(18.0))
            .child(div().absolute().top_0().left(px(first * PER as f32 * pitch)).child(strip));
        // What is beside each shape not laid on (its hover).
        let notes = self.viewer.surface_notes();
        let file = |p: &std::path::Path| vb_app::source3d::file_name(p);
        let reduced = self.motion.reduced;
        let mut words = div().relative().w(px(STRIP_W)).h(px(14.0));
        for k in Stop::ALL {
            let x = x_of(k);
            let laid = stops.contains(&k);
            let on = laid && (k.at() - at).abs() < 1e-4;
            if !laid {
                track = track.child(
                    div()
                        .absolute()
                        .top(px(7.0))
                        .left(px(x - 2.0))
                        .size(px(4.0))
                        .rounded_full()
                        .border_1()
                        .border_color(line(0.32)),
                );
            }
            let id = format!("d3-fs-{}", k.word().to_lowercase());
            let mut word = ui::probe_button(div(), id.clone())
                .id(SharedString::from(id))
                .cursor_pointer()
                .text_color(c(if on { TEXT } else { TEXT_4 }))
                .when(!laid, |d| d.opacity(0.55))
                .hover(|s| s.text_color(c(TEXT)).opacity(1.0))
                .child(ui::tracked(k.word(), ui::MONO, 9.0, 0.06));
            if laid {
                word = word.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.viewer.glide_surface(k, reduced);
                    this.changed(cx);
                }));
            } else {
                let beside: Vec<String> = notes
                    .iter()
                    .filter(|(_, n)| match n {
                        ShapeNote::Beside(s, _) => *s == k,
                        ShapeNote::PatchBeside(_) => k == Stop::Flat,
                        _ => false,
                    })
                    .map(|(_, n)| file(n.path()))
                    .collect();
                let tip = if beside.is_empty() {
                    self.tr("没叠上 · 旁边没有找到", "Not laid on · nothing found beside").to_string()
                } else {
                    format!("{} · {}", self.tr("点一下叠上", "Click to lay on"), beside.join(", "))
                };
                let verb = k.word().to_lowercase();
                word = word
                    .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.clone().into(), "".into())).into())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Ok(a) = vb_app::ctl::Action::parse(&["layer", "shape", &verb]) {
                            this.perform_ui(a, cx);
                        }
                    }));
            }
            words = words.child(
                div().absolute().top_0().left(px(x - 22.0)).w(px(44.0)).flex().justify_center().child(word),
            );
        }
        div().flex().flex_col().gap(px(3.0)).child(track).child(words)
    }

    pub(crate) fn view3d_rows(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let draw = v.draw_3d();
        // SOURCE: what is drawn, only the sources that are open, ⌘ for a
        // second beside it (board Source3D 01 A); under it, how.
        use vb_app::source3d::{FsColor, Hemi, Source};
        let open = v.sources_open();
        let sources = v.sources_3d();
        let mut source_row = div().flex().items_center().gap(px(2.0));
        for s in Source::ALL.into_iter().filter(|s| open.has(*s)) {
            source_row = source_row.child(
                seg(
                    SharedString::from(format!("d3-source-{}", s.word().to_lowercase())),
                    s.word(),
                    sources.has(s),
                )
                .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                    this.viewer.pick_source_3d(s, ui::cmd_held(&e.modifiers()));
                    this.changed(cx);
                })),
            );
        }
        let choice = |id: String, word: &'static str, on: bool| {
            seg(SharedString::from(id), word, on)
        };
        let mut draws = div().flex().items_center().gap(px(2.0));
        for d in [Draw::Surface, Draw::Mip, Draw::Glass] {
            // Tissue dark: MIP takes the darkest (board WhiteBg 01 A).
            let word = match d {
                Draw::Surface => "ISO",
                Draw::Mip if v.dark_3d() => "MinIP",
                d => d.word(),
            };
            draws = draws.child(
                choice(format!("d3-draw-{}", d.word().to_lowercase()), word, draw == d)
                    .on_click(Self::act(cx, move |v| v.set_draw_3d(d))),
            );
        }
        let fs_rows = sources.has(Source::Fs).then(|| {
            let mut rows = div().flex().flex_col().gap(px(2.0));
            // SURFACE: the five shapes on one dot strip, PIAL to FLAT
            // (boards I3DFlatmap 03 A, I3DConflicts 1): a dot puts the
            // surface there (a drag stops anywhere between), a word glides
            // to it, a double click goes back to PIAL.
            let stops = v.surface_stops();
            if !stops.is_empty() {
                // Its name says on hover where each stop comes from, and
                // what beside the open surface was not used (board
                // FsShapes 01 A, 02).
                let lines = self.surface_tip_lines();
                let name = div()
                    .id("d3-surface-name")
                    .w(px(NAME_W))
                    .flex_none()
                    .child(ui::caption("SURFACE"))
                    .tooltip(move |_, cx| cx.new(|_| ShapesTip(lines.clone())).into());
                rows = rows.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_h(px(26.0))
                        .child(name)
                        .child(self.surface_strip(&stops, cx)),
                );
            }
            if v.fs_hemis() {
                let now = v.hemi();
                let mut r = div().flex().items_center().gap(px(2.0));
                for h in Hemi::ALL {
                    r = r.child(
                        choice(format!("d3-hemi-{}", h.word().to_lowercase()), h.word(), now == h)
                            .on_click(Self::act(cx, move |v| v.set_hemi(h))),
                    );
                }
                rows = rows.child(row("HEMI").child(r));
            }
            let colors = v.fs_colors();
            if !colors.is_empty() {
                let now = v.fs_color();
                let mut r = div().flex().items_center().gap(px(2.0));
                for k in FsColor::ALL.into_iter().filter(|k| colors.contains(k)) {
                    r = r.child(
                        choice(format!("d3-color-{}", k.word().to_lowercase()), k.word(), now == Some(k))
                            .on_click(Self::act(cx, move |v| v.set_fs_color(k))),
                    );
                }
                rows = rows.child(row("COLOR").child(r));
            }
            rows
        });
        let mesh_files = sources.has(Source::Mesh).then(|| {
            let names: Vec<String> = v
                .meshes
                .iter()
                .filter(|m| vb_app::source3d::fs_kind(&m.file_name()).is_none())
                .map(|m| m.file_name())
                .collect();
            let joined = names.join(" · ");
            row("FILES").child(ui::long_name("d3-mesh-files", joined.clone(), joined, 11.0, c(ui::FROSTED)))
        });
        let mut cuts = div().flex().items_center().gap(px(2.0));
        for k in Cut::ALL {
            cuts = cuts.child(
                seg(
                    SharedString::from(format!("d3-cut-{}", k.word().to_lowercase())),
                    k.word(),
                    v.cut_3d() == k,
                )
                .on_click(Self::act(cx, move |v| v.set_cut_3d(k))),
            );
        }
        // Meshes alone: nothing else to draw (board MeshAlone).
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .when(open.len() > 1, |d| {
                d.child(row(self.tr("来源", "SOURCE")).child(source_row))
            })
            .when(sources.has(Source::Image), |d| d.child(row("DRAW").child(draws)))
            .children(self.detail_control(cx))
            .children(fs_rows)
            .children(mesh_files);
        if matches!(draw, Draw::Surface | Draw::Glass) {
            match v.grid_3d() {
                Some(_) if draw == Draw::Surface => {
                    // LEVEL: one row per level, each its own surface (board
                    // I3DStructures 01 A): swatch (in / out of 3D), strip,
                    // value; + adds one (at most four).
                    let levels = v.levels_3d();
                    let n = levels.len();
                    for (i, l) in levels.into_iter().enumerate() {
                        let key = if i == 0 { "LEVEL" } else { "" };
                        body = body.child(row(key).child(self.level_row(i, l, n, cx)));
                    }
                    if n < vb_app::view3d::MAX_LEVELS {
                        body = body.child(
                            row("").child(
                                seg("d3-level-add".into(), self.tr("+ 加一层", "+ ADD LEVEL"), false)
                                    .on_click(Self::act(cx, |v| {
                                        v.add_level_3d();
                                    })),
                            ),
                        );
                    }
                    // COLOR: the surface takes a layer's own colours, the
                    // labels', or stays grey (board I3DColorBy 03 A).
                    {
                        use vb_app::view3d::ColorBy;
                        let now = v.color_by_3d();
                        let mut r = div().min_w_0().flex().flex_wrap().items_center().gap(px(2.0)).child(
                            seg("d3-colorby-gray".into(), "GRAY", now == Some(ColorBy::Gray))
                                .on_click(Self::act(cx, |v| v.set_color_by_3d(Some(ColorBy::Gray)))),
                        );
                        if v.seg.labels.dims().0.iter().all(|&n| n > 2) {
                            r = r.child(
                                seg("d3-colorby-label".into(), "LABEL", now == Some(ColorBy::Label))
                                    .on_click(Self::act(cx, |v| v.set_color_by_3d(Some(ColorBy::Label)))),
                            );
                        }
                        for (i, l) in v.overlays.iter().enumerate().filter(|(_, l)| !l.missing && !l.held) {
                            let on = now == Some(ColorBy::Layer(i)) || (now.is_none() && l.visible && i == v.current_overlay);
                            let name = vb_app::names::short(&l.name);
                            r = r.child(
                                seg_name(format!("d3-colorby-layer-{i}"), name, on)
                                    .on_click(Self::act(cx, move |v| v.set_color_by_3d(Some(ColorBy::Layer(i))))),
                            );
                        }
                        body = body.child(row("COLOR").child(r));
                    }
                    // CLEAN: islands left out (board I3DStructures 02 A).
                    use vb_app::volume3d::Clean;
                    let now = v.clean_3d();
                    let mut r = div().flex().items_center().gap(px(2.0));
                    for (k, c) in [Clean::Off, Clean::Min(200), Clean::Largest].into_iter().enumerate() {
                        let on = std::mem::discriminant(&now) == std::mem::discriminant(&c);
                        r = r.child(
                            seg(format!("d3-clean-{k}").into(), c.word(), on).on_click(Self::act(cx, move |v| {
                                if !(on && matches!(c, Clean::Min(_))) {
                                    v.set_clean_3d(c);
                                }
                            })),
                        );
                    }
                    body = body.child(row("CLEAN").child(r));
                    if let Clean::Min(min) = now {
                        body = body.child(row("").child(self.clean_strip(min, cx)));
                    }
                }
                Some(g) => {
                    // COLOR: GLASS in grey or along a colour map, the
                    // ones the maps page offers (board I3DColorBy 04 B).
                    {
                        let now = v.glass_map_3d();
                        let mut r = div().flex().flex_wrap().items_center().gap(px(2.0)).child(
                            seg("d3-glass-gray".into(), "GRAY", now.is_none())
                                .on_click(Self::act(cx, |v| v.set_glass_map_3d(None))),
                        );
                        let mut maps = vec![vb_render::OverlayMap::Inferno, vb_render::OverlayMap::Viridis];
                        if let Some(m) = now.filter(|m| !maps.contains(m)) {
                            maps.push(m);
                        }
                        for m in maps {
                            r = r.child(
                                seg(format!("d3-glass-map-{}", m.name().to_lowercase()).into(), &m.name(), now == Some(m))
                                    .on_click(Self::act(cx, move |v| v.set_glass_map_3d(Some(m)))),
                            );
                        }
                        body = body.child(row("COLOR").child(r));
                    }
                    // GLASS: FROM (clear below) and TO (full above), board
                    // I3DColorBy 04 B; a double click goes back to the
                    // ramp about the level.
                    let (lo, span) = (g.range.0, (g.range.1 - g.range.0).max(1e-6));
                    let (a, b) = v.glass_ramp_3d().unwrap_or((lo, lo + span));
                    let fmt = |l: f32| if l.abs() >= 100.0 { format!("{l:.0}") } else { format!("{l:.2}") };
                    // Turned over: the strip still runs dark to light in
                    // the image's own values (board WhiteBg 01 A).
                    let flip = g.flip;
                    let shown = move |x: f32| flip.map_or(x, |c| c - x);
                    let mirror = move |k: usize| if flip.is_some() { STRIP - 1 - k } else { k };
                    for (key, to, value) in [("FROM", false, a), ("TO", true, b)] {
                        let at = mirror((((value - lo) / span).clamp(0.0, 1.0) * (STRIP - 1) as f32).round() as usize);
                        let strip = self.scrub(
                            Strip {
                                id: format!("d3-glass-{}", key.to_lowercase()).into(),
                                n: STRIP,
                                at: Some(at),
                                mark: None,
                                red: true,
                                after: to,
                                follows: !v.glass_set_3d(),
                                dot: 4.0,
                                w: STRIP_W,
                                figure_w: FIGURE_W,
                                edit: None,
                            },
                            fmt(shown(value)),
                            move |k| fmt(shown(lo + span * mirror(k) as f32 / (STRIP - 1) as f32)),
                            None,
                            move |v, k, twice| {
                                v.set_glass_3d(to, (!twice).then_some(mirror(k) as f32 / (STRIP - 1) as f32));
                            },
                            cx,
                        );
                        body = body.child(row(key).child(strip));
                    }
                }
                None => {
                    body = body.child(row("LEVEL").child(ui::waiting_dots(5, 4.0, 3.0, true)));
                }
            }
        }
        // FLAT is a map, not a scene: no knife, no light (board
        // I3DConflicts 3).
        if v.on_flat() {
            return body;
        }
        body = body.child(row("CUT").child(cuts));
        if v.cut_3d() == Cut::Sphere {
            // A ball about the crosshair (board I3DCutLook 05 A): its
            // radius on a log strip, which side stays.
            let (radius, inside) = v.sphere_3d();
            let to_mm = |k: usize| 2.0 * 60f64.powf(k as f64 / (STRIP - 1) as f64);
            let at = ((radius / 2.0).ln() / 60f64.ln() * (STRIP - 1) as f64).round().clamp(0.0, (STRIP - 1) as f64) as usize;
            let strip = self.scrub(
                Strip {
                    id: "d3-sphere-radius".into(),
                    n: STRIP,
                    at: Some(at),
                    mark: None,
                    red: false,
                    after: false,
                    follows: false,
                    dot: 4.0,
                    w: STRIP_W,
                    figure_w: FIGURE_W,
                    edit: None,
                },
                format!("{radius:.0}"),
                move |k| format!("{:.0}", to_mm(k)),
                Some("MM"),
                move |v, k, twice| v.set_sphere_radius_3d(if twice { 32.0 } else { to_mm(k) }),
                cx,
            );
            let mut keep = div().flex().items_center().gap(px(2.0));
            for (word, i) in [("OUTSIDE", false), ("INSIDE", true)] {
                keep = keep.child(
                    seg(format!("d3-keep-{}", word.to_lowercase()).into(), word, inside == i)
                        .on_click(Self::act(cx, move |v| v.set_sphere_inside_3d(i))),
                );
            }
            body = body.child(row("RADIUS").child(strip)).child(row("KEEP").child(keep));
        }
        // BY: only what lies in a label (board I3DCutLook 05 B; the 2D
        // "cut by" word, I3DConflicts 23): ALL or the label in hand.
        if draw != Draw::Seg && !v.mesh_only && v.seg.labels.dims().0.iter().all(|&n| n > 2) {
            let by = v.by_3d();
            let label = v.edit.label;
            let name = if label == 0 { String::new() } else { v.label_name(label) };
            let mut r = div().flex().items_center().gap(px(2.0)).child(
                seg("d3-by-all".into(), self.tr("全部", "ALL"), by.is_none())
                    .on_click(Self::act(cx, |v| v.set_by_3d(None))),
            );
            if let Some(l) = by.filter(|&l| l != label) {
                let n = v.label_name(l);
                r = r.child(seg("d3-by-held".into(), &n, true).on_click(Self::act(cx, |_| {})));
            }
            if label != 0 {
                r = r.child(
                    seg("d3-by-label".into(), &name, by == Some(label))
                        .on_click(Self::act(cx, move |v| v.set_by_3d(Some(label)))),
                );
            }
            body = body.child(row(self.tr("由", "BY")).child(r));
        }
        if v.cut_3d() == Cut::Plane {
            // The knife on its own (VIEW: set from the camera, tilted by
            // its ring) or along a slice (board Look3D 06 A + B).
            use vb_render::Plane;
            let along = v.solo().knife_along.map(|(p, _)| p);
            let mut alongs = div().flex().items_center().gap(px(2.0));
            for (word, p) in [
                ("VIEW", None),
                ("AX", Some(Plane::Axial)),
                ("COR", Some(Plane::Coronal)),
                ("SAG", Some(Plane::Sagittal)),
            ] {
                alongs = alongs.child(
                    seg(
                        SharedString::from(format!("d3-along-{}", word.to_lowercase())),
                        word,
                        along == p,
                    )
                    .on_click(Self::act(cx, move |v| v.set_knife_along(p))),
                );
            }
            body = body
                .child(row("ALONG").child(alongs))
                .child(row("DEPTH").child(self.depth_control(cx)));
        }
        // The scene's own rows, under a hairline: whenever 3D is on, in
        // every layout (the user, 2026-12-02).
        body = body
            .child(div().h(px(1.0)).my(px(6.0)).bg(line(0.08)))
            .child(
                row("LIGHT")
                    .items_start()
                    .pt(px(4.0))
                    .child(self.light_control(cx)),
            )
            .child(row("SOFT").child(self.light_amount(true, cx)))
            .child(row("GLOSS").child(self.light_amount(false, cx)));
        // LOOK: lit, outlined or a halftone (board I3DCutLook 06 A + B).
        {
            use vb_app::look3d::Look;
            let now = v.solo().look;
            let mut r = div().flex().items_center().gap(px(2.0));
            for k in Look::ALL {
                r = r.child(
                    seg(format!("d3-look-{}", k.word().to_lowercase()).into(), k.word(), now == k)
                        .on_click(Self::act(cx, move |v| v.set_look_3d(k))),
                );
            }
            body = body.child(row("LOOK").child(r));
        }
        if draw == Draw::Seg {
            body = body.child(row("OPACITY").child(self.opacity_control(cx)));
        }
        body
    }

    /// Write what 3D shows as meshes beside where edits go (board
    /// I3DOutIn 07 A; formats rule 6, a secondary action: ⌘K).
    /// The volume 3D draws from the image, as OpenVDB beside the save
    /// (board I3DOutIn 07 B).
    pub(crate) fn export_vdb(&mut self, cx: &mut Context<Self>) {
        let Some((dims, affine, data)) = self.viewer.volume_for_vdb() else {
            let text = self.tr("没有影像体积可以导出。", "No image volume to export.").to_string();
            self.show_toast(text, false, cx);
            return;
        };
        let dir = self.save_path.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
        let name = self.image_path.as_deref().map(vb_app::source3d::file_name).unwrap_or_else(|| "voxelbase".into());
        let target = vb_app::files::fresh_beside(&dir.join(format!("{}_3d.vdb", vb_app::names::stem(&name))));
        let (text, ok) = match vb_app::vdb::write(&target, "density", dims, &affine, &data) {
            Ok(()) => (format!("{} · {}", self.tr("已导出", "Exported"), vb_app::source3d::file_name(&target)), true),
            Err(e) => (e, false),
        };
        self.show_toast(text, ok, cx);
    }

    pub(crate) fn export_mesh(&mut self, format: vb_app::mesh_export::MeshFormat, cx: &mut Context<Self>) {
        let parts = self.viewer.parts_3d();
        let (dir, stem) = if self.viewer.mesh_only {
            let p = self.viewer.meshes.first().map(|m| m.path.clone()).unwrap_or_default();
            (p.parent().map(std::path::Path::to_path_buf).unwrap_or_default(), vb_app::source3d::file_name(&p))
        } else {
            let dir = self.save_path.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
            let name = self
                .image_path
                .as_deref()
                .map(vb_app::source3d::file_name)
                .unwrap_or_else(|| "voxelbase".into());
            (dir, vb_app::names::stem(&name).to_string())
        };
        let target = vb_app::files::fresh_beside(&dir.join(format!("{stem}_3d.{}", format.extension())));
        let (text, ok) = match vb_app::mesh_export::write(&parts, format, &target) {
            Ok(files) => {
                let shown = files.first().map(|p| vb_app::source3d::file_name(p)).unwrap_or_default();
                let more = if files.len() > 1 { format!(" +{}", files.len() - 1) } else { String::new() };
                (format!("{} · {shown}{more}", self.tr("已导出", "Exported")), true)
            }
            Err(e) => (e, false),
        };
        self.show_toast(text, ok, cx);
    }

    /// ≥ or ≤ before the first LEVEL: which part is tissue (board WhiteBg
    /// 01 A). ≥ sits nearly unseen; ≤ says the image is turned over. A
    /// click turns it.
    fn level_sign(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let slot = div().w(px(SIGN_W - 6.0)).flex_none().flex().justify_center();
        if i > 0 {
            return slot;
        }
        let dark = self.viewer.dark_3d();
        let tip = if dark {
            self.tr("暗的是组织 · 点一下反过来", "Darker is tissue · click to flip")
        } else {
            self.tr("亮的是组织 · 点一下反过来", "Brighter is tissue · click to flip")
        };
        slot.child(
            ui::hit("d3-level-sign")
                .px(px(2.0))
                .cursor_pointer()
                .when(dark, |d| d.border_b_1().border_color(c(TEXT)))
                .child(ui::mono(if dark { "≤" } else { "≥" }, 11.0).text_color(c(if dark { TEXT } else { TEXT_4 })))
                .hover(|s| s.text_color(c(TEXT)))
                .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.into(), "".into())).into())
                .on_click(Self::act(cx, |v| v.flip_3d())),
        )
    }

    /// One LEVEL: its swatch (a click takes it in or out of 3D; only with
    /// more than one), its strip (a double click: the first back to the
    /// automatic value, another taken away).
    /// DETAIL: the 3D grid's spacing in millimetres, coarse to fine
    /// (board Detail3D 01 A); a step only a cut makes possible is dashed
    /// until there is one (02 A); the step being built breathes (03 A).
    fn detail_control(&self, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.viewer.detail_row_3d()?;
        let mut r = div().flex().items_center().gap(px(4.0));
        for st in &d.steps {
            let word = detail_mm(st.mm);
            let on = st.factor == d.factor;
            let size = |n: u64| {
                let b = n as f64 * 8.0;
                if b >= 1e9 { format!("{:.1} GB", b / 1e9) } else { format!("{:.0} MB", (b / 1e6).max(1.0)) }
            };
            let tip = if !st.usable {
                format!(
                    "{} mm · {} {} · {}",
                    word,
                    self.tr("整幅约", "whole image about"),
                    size(st.points),
                    self.tr("SPHERE 只留里面、球小一点就能用", "SPHERE keeping its inside, small enough, makes it possible"),
                )
            } else if let Some(n) = st.cut_points {
                format!("{} mm · {} · {} {}", word, self.tr("只算切开的那一块", "only the part the cut keeps"), self.tr("约", "about"), size(n))
            } else if d.seg {
                format!("{} mm · {}", word, if st.factor == 1 { self.tr("每个体素", "every voxel") } else { self.tr("每 2×2×2 个体素一格", "one cell per 2×2×2 voxels") })
            } else {
                format!("{} mm · {} {}", word, self.tr("约", "about"), size(st.points))
            };
            let id = SharedString::from(format!("d3-detail-{}", st.factor));
            let mut b = ui::probe_button(div(), id.to_string())
                .id(id)
                .px(px(3.0))
                .border_b_1()
                .child(ui::tracked(&word, ui::DOT, 13.0, 0.0));
            b = if on {
                let b = b.text_color(c(TEXT)).border_color(line(0.6));
                if d.building && !self.motion.reduced { b.opacity(crate::compute_ui::breath()) } else { b }
            } else if st.usable {
                b.text_color(c(TEXT_3)).border_color(gpui::transparent_black()).cursor_pointer().hover(|s| s.text_color(c(TEXT)))
            } else {
                b.text_color(c(TEXT_4)).border_color(line(0.25)).border_dashed()
            };
            let b = b.tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.clone().into(), "".into())).into());
            let b = if st.usable && !on {
                let arg = if st.factor == 1 { "native".to_string() } else { word.clone() };
                b.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Ok(a) = vb_app::ctl::Action::parse(&["3d", "detail", &arg]) {
                        this.perform_ui(a, cx);
                    }
                }))
            } else {
                b
            };
            r = r.child(b);
        }
        r = r.child(ui::tracked("mm", ui::MONO, 10.0, 0.08).text_color(c(TEXT_4)));
        Some(row("DETAIL").child(r))
    }

    fn level_row(&self, i: usize, l: vb_app::view3d::Level3d, n: usize, cx: &mut Context<Self>) -> Div {
        let Some(g) = self.viewer.grid_3d() else {
            return div();
        };
        let (lo, span) = (g.range.0, (g.range.1 - g.range.0).max(1e-6));
        // Turned over (board WhiteBg 01 A): the strip still runs dark to
        // light and the figure is the image's own value.
        let flip = g.flip;
        let shown = move |x: f32| flip.map_or(x, |c| c - x);
        let mirror = move |k: usize| if flip.is_some() { STRIP - 1 - k } else { k };
        let frac = ((l.level - lo) / span).clamp(0.0, 1.0);
        let at = mirror((frac * (STRIP - 1) as f32).round() as usize);
        let fmt = |l: f32| if l.abs() >= 100.0 { format!("{l:.0}") } else { format!("{l:.2}") };
        let strip = self.scrub(
            Strip {
                id: format!("d3-level-{i}").replace("d3-level-0", "d3-level").into(),
                n: STRIP,
                at: Some(at),
                mark: None,
                red: true,
                after: false,
                follows: false,
                dot: 4.0,
                w: STRIP_W - if n > 1 { 54.0 } else { 0.0 } - LEVEL_END_W - SIGN_W,
                figure_w: FIGURE_W,
                edit: None,
            },
            fmt(shown(l.level)),
            move |k| fmt(shown(lo + span * mirror(k) as f32 / (STRIP - 1) as f32)),
            None,
            move |v, k, twice| match (twice, i) {
                (true, 0) => v.nudge_level_3d(0),
                (true, _) => v.remove_level_3d(i),
                (false, _) => v.set_level_3d_at(i, mirror(k) as f32 / (STRIP - 1) as f32),
            },
            cx,
        );
        let [r, gg, b] = l.color;
        let rgb = (u32::from(r) << 16) | (u32::from(gg) << 8) | u32::from(b);
        let pct = format!("{:.0}%", l.opacity * 100.0);
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .when(n > 1, |d| {
                d.child(
                    ui::hit(SharedId(format!("d3-level-swatch-{i}")))
                        .size(px(12.0))
                        .flex_none()
                        .rounded(px(3.0))
                        .cursor_pointer()
                        .when(l.shown, |d| d.bg(c(rgb)))
                        .when(!l.shown, |d| d.border_1().border_color(c(rgb)))
                        .tooltip({
                            let tip = format!("{} · {pct}", self.tr("进出 3D", "In / out of 3D"));
                            move |_, cx| cx.new(|_| ui::Tip(tip.clone().into(), "".into())).into()
                        })
                        .on_click(Self::act(cx, move |v| v.toggle_level_3d(i))),
                )
            })
            .child(self.level_sign(i, cx))
            .child(strip)
            .when(n > 1, |d| {
                // Opacity as a figure: a click steps it down, 100 → 15
                // and round again (board I3DStructures 01 A: “30%”).
                let next = LEVEL_OPACITY
                    .iter()
                    .copied()
                    .find(|&o| o < l.opacity - 0.01)
                    .unwrap_or(LEVEL_OPACITY[0]);
                d.child(
                    ui::hit(SharedId(format!("d3-level-opacity-{i}")))
                        .w(px(30.0))
                        .flex_none()
                        .cursor_pointer()
                        .child(ui::caption(pct))
                        .on_click(Self::act(cx, move |v| v.set_level_opacity_3d(i, next))),
                )
            })
            // Its end: the first level back to its own value when moved
            // (as WINDOW's auto), any other taken away (×).
            .child({
                let slot = div().w(px(LEVEL_END_W)).flex_none().flex().justify_end();
                if i == 0 && !self.viewer.level_3d_auto() {
                    let tip = self.tr("回到自动的值", "Back to the automatic value");
                    slot.child(
                        ui::hit("d3-level-auto")
                            .px(px(4.0))
                            .cursor_pointer()
                            .border_b_1()
                            .border_color(c(TEXT))
                            .child(ui::mono("auto", 9.0).text_color(c(TEXT)))
                            .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.into(), "".into())).into())
                            .on_click(Self::act(cx, |v| v.nudge_level_3d(0))),
                    )
                } else if i > 0 {
                    let tip = self.tr("去掉这一层", "Remove this level");
                    slot.child(
                        ui::hit(SharedId(format!("d3-level-remove-{i}")))
                            .size(px(20.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.0))
                            .cursor_pointer()
                            .text_color(c(TEXT_4))
                            .hover(|s| s.bg(line(0.10)).text_color(c(TEXT)))
                            .child(ui::mono("×", 12.0))
                            .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.into(), "".into())).into())
                            .on_click(Self::act(cx, move |v| v.remove_level_3d(i))),
                    )
                } else {
                    slot
                }
            })
    }

    /// CLEAN MIN: islands under this many voxels are not drawn, 10 to 10⁵
    /// on a log strip.
    fn clean_strip(&self, min: u32, cx: &mut Context<Self>) -> AnyElement {
        let to_n = |k: usize| 10f64.powf(1.0 + 4.0 * k as f64 / (STRIP - 1) as f64).round() as u32;
        let at = (((f64::from(min.max(10))).log10() - 1.0) / 4.0 * (STRIP - 1) as f64).round().clamp(0.0, (STRIP - 1) as f64) as usize;
        self.scrub(
            Strip {
                id: "d3-clean-min".into(),
                n: STRIP,
                at: Some(at),
                mark: None,
                red: true,
                after: false,
                follows: false,
                dot: 4.0,
                w: STRIP_W,
                figure_w: FIGURE_W,
                edit: None,
            },
            format!("{min}"),
            move |k| format!("{}", to_n(k)),
            Some("VOX"),
            move |v, k, twice| {
                let n = if twice { 200 } else { to_n(k) };
                v.set_clean_3d(vb_app::volume3d::Clean::Min(n));
            },
            cx,
        )
        .into_any_element()
    }

    /// DEPTH: the crosshair (and the knife) along the knife's normal. The
    /// middle of the volume is a grey dot, where the knife is a red one; a
    /// dot moves it there, a double click back to the middle.
    fn depth_control(&self, cx: &mut Context<Self>) -> Div {
        let (d, span) = self.viewer.knife_depth();
        let frac = ((d + span) / (2.0 * span)).clamp(0.0, 1.0) as f32;
        let at = (frac * (STRIP - 1) as f32).round() as usize;
        let to_mm = move |i: usize| (i as f64 / (STRIP - 1) as f64 * 2.0 - 1.0) * span;
        self.scrub(
            Strip {
                id: "d3-depth".into(),
                n: STRIP,
                at: Some(at),
                mark: Some(STRIP / 2),
                red: true,
                after: false,
                follows: false,
                dot: 4.0,
                w: STRIP_W,
                figure_w: FIGURE_W,
                edit: None,
            },
            format!("{d:.0}"),
            move |i| format!("{:.0}", to_mm(i)),
            Some("MM"),
            move |v, i, twice| {
                let (_, span) = v.knife_depth();
                let to = if twice {
                    0.0
                } else {
                    (i as f64 / (STRIP - 1) as f64 * 2.0 - 1.0) * span
                };
                v.set_knife_depth(to);
            },
            cx,
        )
    }

    /// The light ball: a small lit sphere of dots; drag the white point
    /// (past the rim onto the back for a light from behind), double click
    /// for the key light; WITH CAMERA holds it by the camera or the head.
    fn light_control(&self, cx: &mut Context<Self>) -> Div {
        let cam = self.viewer.surface.camera;
        let light = self.viewer.solo().light;
        let l = light.on_ball(&cam);
        let (soft, gloss) = (light.soft, light.gloss);
        let bounds = std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
        let measure = bounds.clone();
        let ball = canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                measure.set(b);
                let side = f32::from(b.size.width).min(f32::from(b.size.height));
                let r = side / 2.0;
                let pitch = 4.5f32;
                let o = b.origin;
                let mut y = pitch / 2.0;
                while y < side {
                    let mut x = pitch / 2.0;
                    while x < side {
                        let (nx, ny) = ((x - r) / r, (y - r) / r);
                        let d = nx * nx + ny * ny;
                        if d <= 1.0 {
                            let nz = (1.0 - d).sqrt();
                            // As the surfaces are shaded (vb-mesh): the
                            // light wraps round as it is soft, the
                            // highlight is as small as it is glossy.
                            let ndl = (nx as f64 * l[0] - ny as f64 * l[1] + nz as f64 * l[2]) as f32;
                            let wrap = soft * 1.1;
                            let d = ((ndl + wrap) / (1.0 + wrap)).max(0.0);
                            let (hx, hy, hz) = (l[0] as f32, l[1] as f32, l[2] as f32 + 1.0);
                            let hn = (hx * hx + hy * hy + hz * hz).sqrt().max(1e-6);
                            let sp = ((nx * hx - ny * hy + nz * hz) / hn)
                                .max(0.0)
                                .powf(6.0 + 50.0 * gloss)
                                * 0.6
                                * gloss;
                            let lam = ((0.25 * soft + 0.8 * d) * (1.0 - 0.3 * gloss) + sp).min(1.0);
                            let s = 1.2 + 1.4 * lam;
                            let q = gpui::Bounds::new(
                                o + gpui::point(px(x - s / 2.0), px(y - s / 2.0)),
                                size(px(s), px(s)),
                            );
                            window.paint_quad(
                                gpui::fill(q, ca(TEXT, 0.1 + 0.85 * lam)).corner_radii(px(s / 2.0)),
                            );
                        }
                        x += pitch;
                    }
                    y += pitch;
                }
                // The light itself: bright in front, faint behind.
                let (lx, ly) = (r + l[0] as f32 * r * 0.86, r - l[1] as f32 * r * 0.86);
                let front = l[2] >= 0.0;
                for (d, a) in [(13.0f32, 0.12f32), (6.0, 1.0)] {
                    let a = if front { a } else { a * 0.4 };
                    let q = gpui::Bounds::new(
                        o + gpui::point(px(lx - d / 2.0), px(ly - d / 2.0)),
                        size(px(d), px(d)),
                    );
                    window.paint_quad(gpui::fill(q, ca(TEXT, a)).corner_radii(px(d / 2.0)));
                }
            },
        )
        .size(px(BALL));
        let press = bounds.clone();
        let with = light.with_camera;
        let ball = ui::probe_button(div(), "d3-light")
            .id("d3-light")
            .size(px(BALL))
            .flex_none()
            .cursor(gpui::CursorStyle::PointingHand)
            .child(ball)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.motion.input();
                    let b = press.get();
                    if e.click_count >= 2 {
                        let cam = this.viewer.surface.camera;
                        let now = this.viewer.solo().light;
                        let mut l = vb_app::solo3d::Light {
                            soft: now.soft,
                            gloss: now.gloss,
                            ..Default::default()
                        };
                        l.set_with_camera(now.with_camera, &cam);
                        this.viewer.solo_mut().light = l;
                        this.light_drag = None;
                    } else {
                        this.light_drag = Some(b);
                        this.light_to(e.position, b);
                    }
                    this.changed(cx);
                }),
            );
        let toggle = ui::hit("d3-light-camera")
            .pr(px(4.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .child(ui::dot(if with { c(TEXT) } else { line(0.28) }, 5.0))
            .child(ui::mono("WITH CAMERA", 10.0).text_color(c(if with { TEXT_2 } else { TEXT_4 })))
            .on_click(Self::act(cx, move |v| {
                let cam = v.surface.camera;
                v.solo_mut().light.set_with_camera(!with, &cam);
            }));
        div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(ball)
            .child(toggle)
    }

    /// SOFT or GLOSS: a strip of dots, 5 % each, the value in per cent; a
    /// double click goes back to the default (board Look3D 05 A).
    fn light_amount(&self, soft: bool, cx: &mut Context<Self>) -> Div {
        const N: usize = STRIP;
        let l = self.viewer.solo().light;
        let v = if soft { l.soft } else { l.gloss };
        let at = (v * (N - 1) as f32).round() as usize;
        let value = |i: usize| i as f32 / (N - 1) as f32;
        self.scrub(
            Strip {
                id: if soft { "d3-soft" } else { "d3-gloss" }.into(),
                n: N,
                at: Some(at),
                mark: None,
                red: false,
                after: false,
                follows: false,
                dot: 4.0,
                w: STRIP_W,
                figure_w: FIGURE_W,
                edit: None,
            },
            format!("{:.0}", v * 100.0),
            move |i| format!("{:.0}", value(i) * 100.0),
            Some("%"),
            move |v, i, twice| {
                let key = vb_app::solo3d::Light::default();
                let light = &mut v.solo_mut().light;
                let to = |k: f32| if twice { k } else { value(i) };
                if soft {
                    light.soft = to(key.soft);
                } else {
                    light.gloss = to(key.gloss);
                }
            },
            cx,
        )
    }

    /// The light from a pointer position over the ball `b`.
    pub(crate) fn light_to(&mut self, at: gpui::Point<gpui::Pixels>, b: gpui::Bounds<gpui::Pixels>) {
        let w = f32::from(b.size.width).max(1.0);
        let x = (f32::from(at.x - b.origin.x) / w * 2.0 - 1.0) as f64;
        let y = (f32::from(at.y - b.origin.y) / w * 2.0 - 1.0) as f64;
        let p = vb_app::solo3d::ball_point(x, y);
        let cam = self.viewer.surface.camera;
        self.viewer.solo_mut().light.set_on_ball(p, &cam);
    }

    /// OPACITY of every label: a strip of dots, lit up to the value, red
    /// at it; the last dot is solid, and a double click goes back to it.
    fn opacity_control(&self, cx: &mut Context<Self>) -> Div {
        let o = self.viewer.solo().opacity.unwrap_or(1.0);
        let at = ((o * OPACITY_DOTS as f32).round() as usize).clamp(1, OPACITY_DOTS) - 1;
        let value = |i: usize| (i + 1) as f32 / OPACITY_DOTS as f32;
        self.scrub(
            Strip {
                id: "d3-opacity".into(),
                n: OPACITY_DOTS,
                at: Some(at),
                mark: None,
                red: false,
                after: false,
                follows: false,
                dot: 4.0,
                w: STRIP_W,
                figure_w: FIGURE_W,
                edit: None,
            },
            format!("{:.0}", o * 100.0),
            move |i| format!("{:.0}", value(i) * 100.0),
            Some("%"),
            move |v, i, twice| {
                let o = if twice || i + 1 == OPACITY_DOTS {
                    None
                } else {
                    Some(value(i))
                };
                v.set_opacity_3d(o);
            },
            cx,
        )
    }

    /// The side the 3D view is seen from, one word on its strip; a click
    /// opens the six (board Look3D 07 C).
    pub(crate) fn view3d_from(&self, word: SharedString, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self.sides_menu.is_some();
        ui::hit("d3-from")
            .flex_none()
            .h(px(16.0))
            .px(px(4.0))
            .flex()
            .items_center()
            .rounded(px(3.0))
            .cursor_pointer()
            .text_color(c(if open { TEXT } else { TEXT_4 }))
            .hover(|s| s.text_color(c(TEXT)).bg(line(0.08)))
            .child(ui::mono(word.clone(), 10.0))
            // What 3D draws from the image is a coarser grid than the
            // slices (board I3DOutIn 08): said on hover.
            // FLAT: where the map comes from (board FsShapes 03 A).
            .when_some(self.flat_tip(), |d, text| {
                d.tooltip(move |_, cx| cx.new(|_| FlatTip(text.clone(), word.clone())).into())
            })
            .when_some(
                self.viewer
                    .grid_3d()
                    .filter(|_| !self.viewer.on_flat())
                    .filter(|_| self.viewer.draw_3d().from_image())
                    .map(|g| g.dims.0),
                |d, [x, y, z]| {
                    let tip = format!("3D · {x}×{y}×{z} {}", self.tr("网格", "grid"));
                    d.tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.clone().into(), "".into())).into())
                },
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                let p = ev.position();
                this.sides_menu = if this.sides_menu.is_some() {
                    None
                } else {
                    Some((f32::from(p.x) - 12.0, f32::from(p.y) + 12.0))
                };
                cx.notify();
            }))
    }

    /// The six sides, under the strip's word; the one seen from now is lit.
    pub(crate) fn sides_menu_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let at = self.sides_menu?;
        let near = Side::nearest(&self.viewer.surface.camera);
        let mut list = ui::probe(ui::glass(8.0), ui::Probe::Float, "sides-menu")
            .id("sides-menu")
            .occlude()
            .w(px(150.0))
            .p(px(4.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for side in Side::ALL {
            let (zh, en) = side.words();
            let on = side == near;
            list = list.child(
                ui::hit(SharedString::from(format!("d3-side-{}", side.letter())))
                    .h(px(28.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.08)))
                    .child(ui::dot(if on { c(TEXT) } else { line(0.0) }, 4.0))
                    .child(ui::mono(self.tr(zh, en), 10.0).text_color(c(if on { TEXT } else { TEXT_2 })))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.sides_menu = None;
                        let reduced = this.motion.reduced;
                        this.viewer.look_from(side, reduced);
                        this.changed(cx);
                    })),
            );
        }
        let scale = self.scale as f32;
        let (win_w, win_h) = (self.frame_size.0 as f32 / scale, self.frame_size.1 as f32 / scale);
        let x = at.0.min(win_w - 150.0 - 8.0).max(8.0);
        let y = at.1.min(win_h - 6.0 * 30.0 - 16.0).max(8.0);
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("sides-menu-dismiss")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.sides_menu = None;
                                cx.notify();
                            }),
                        ),
                )
                .child(div().absolute().left(px(x)).top(px(y)).child(list)),
        )
    }

    /// ⋯ on the 3D strip: exports that do not earn a place of their own
    /// (board I3DOutIn 07 A, format rule 6).
    pub(crate) fn view3d_more(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self.export_3d_menu.is_some();
        ui::hit("d3-more")
            .flex_none()
            .h(px(16.0))
            .px(px(4.0))
            .flex()
            .items_center()
            .rounded(px(3.0))
            .cursor_pointer()
            .text_color(c(if open { TEXT } else { TEXT_4 }))
            .hover(|s| s.text_color(c(TEXT)).bg(line(0.08)))
            .child(ui::mono("⋯", 12.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                let p = ev.position();
                this.export_3d_menu = if this.export_3d_menu.is_some() {
                    None
                } else {
                    Some((f32::from(p.x) - 12.0, f32::from(p.y) + 12.0))
                };
                cx.notify();
            }))
    }

    /// The shapes side by side: each tile's word at its top left (the
    /// SURFACE strip's words).
    pub(crate) fn shape_captions(&self, layout: &vb_app::Layout) -> Vec<AnyElement> {
        let k = self.scale as f32;
        let lp = |v: u32| px(v as f32 / k);
        self.viewer
            .shape_tiles(layout.surface)
            .into_iter()
            .map(|(stop, r)| {
                div()
                    .absolute()
                    .left(lp(r.x) + px(8.0))
                    .top(lp(r.y) + px(6.0))
                    .child(ui::caption(stop.word()))
                    .into_any_element()
            })
            .collect()
    }

    /// The list under the 3D strip's ⋯: the surfaces as GLB, OBJ or STL.
    pub(crate) fn export_3d_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        use vb_app::mesh_export::MeshFormat;
        let at = self.export_3d_menu?;
        const W: f32 = 190.0;
        let mut list = ui::probe(ui::glass(8.0), ui::Probe::Float, "export-3d-menu")
            .id("export-3d-menu")
            .occlude()
            .w(px(W))
            .p(px(4.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let entries = [
            (MeshFormat::Glb, "glb"),
            (MeshFormat::Obj, "obj"),
            (MeshFormat::Stl, "stl"),
        ];
        // The shapes of the surface side by side (board I3DConflicts 16):
        // only with FreeSurfer surfaces of more than one shape.
        if self.viewer.sources_3d().has(vb_app::source3d::Source::Fs) && self.viewer.surface_stops().len() > 1 {
            let on = self.viewer.shapes_side_3d();
            list = list.child(
                ui::hit("d3-shapes-side")
                    .h(px(28.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.08)))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.0))
                            .text_color(c(TEXT_2))
                            .child(if on {
                                self.tr("回到一个形态", "One shape again")
                            } else {
                                self.tr("各形态并排", "Shapes side by side")
                            }),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.export_3d_menu = None;
                        this.viewer.set_shapes_side_3d(!on);
                        this.changed(cx);
                    })),
            );
        }
        for (format, key) in entries {
            list = list.child(
                ui::hit(SharedString::from(format!("d3-export-{key}")))
                    .h(px(28.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.08)))
                    .child(div().flex_1().text_size(px(12.0)).text_color(c(TEXT_2)).child(self.tr("导出表面", "Export surfaces")))
                    .child(ui::mono(key.to_uppercase(), 10.0).text_color(c(TEXT_4)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.export_3d_menu = None;
                        this.export_mesh(format, cx);
                    })),
            );
        }
        // The volume, when 3D draws one from the image.
        if self.viewer.grid_3d().is_some() && !self.viewer.mesh_only {
            list = list.child(
                ui::hit("d3-export-vdb")
                    .h(px(28.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.08)))
                    .child(div().flex_1().text_size(px(12.0)).text_color(c(TEXT_2)).child(self.tr("导出体积", "Export volume")))
                    .child(ui::mono("VDB", 10.0).text_color(c(TEXT_4)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.export_3d_menu = None;
                        this.export_vdb(cx);
                    })),
            );
        }
        let scale = self.scale as f32;
        let (win_w, win_h) = (self.frame_size.0 as f32 / scale, self.frame_size.1 as f32 / scale);
        let x = at.0.min(win_w - W - 8.0).max(8.0);
        let y = at.1.min(win_h - 5.0 * 30.0 - 16.0).max(8.0);
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("export-3d-dismiss")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.export_3d_menu = None;
                                cx.notify();
                            }),
                        ),
                )
                .child(div().absolute().left(px(x)).top(px(y)).child(list)),
        )
    }
}

/// The FLAT title's hover: where the map comes from, over the word.
pub(crate) struct FlatTip(pub String, pub SharedString);

impl gpui::Render for FlatTip {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        ui::probe(div(), ui::Probe::Tip, "tip")
            .w(px(280.0))
            .px(px(10.0))
            .py(px(8.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .rounded(px(4.0))
            .bg(c(TEXT))
            .text_color(c(INK))
            .child(div().text_size(px(12.0)).line_height(px(16.0)).child(ui::prose(&self.0)))
            .child(ui::mono(self.1.clone(), 9.0).opacity(0.6))
    }
}

/// The SURFACE row's hover: a key and a file or a sentence per line.
pub(crate) struct ShapesTip(pub Vec<(String, String)>);

impl gpui::Render for ShapesTip {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        ui::probe(div(), ui::Probe::Tip, "tip")
            .w(px(300.0))
            .px(px(10.0))
            .py(px(8.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .rounded(px(4.0))
            .bg(c(TEXT))
            .text_color(c(INK))
            .children(self.0.iter().map(|(k, v)| {
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(ui::mono(k.clone(), 9.0).w(px(64.0)).flex_none().opacity(0.6))
                    .child(ui::breakable(v).font_family(ui::MONO).text_size(px(10.0)).min_w_0())
            }))
    }
}

impl VoxelBase {
    /// On FLAT, where the map comes from, per drawn hemisphere (the 3D
    /// title's hover, board FsShapes 03 A).
    pub(crate) fn flat_tip(&self) -> Option<String> {
        use vb_app::morph::ShapeNote;
        use vb_app::source3d::Hemi;
        if !self.viewer.on_flat() {
            return None;
        }
        let notes = self.viewer.surface_notes();
        let both = notes.iter().any(|(h, _)| *h != notes[0].0);
        let file = |p: &std::path::Path| vb_app::source3d::file_name(p);
        let mut parts = Vec::new();
        for (h, n) in &notes {
            let text = match n {
                ShapeNote::Patch(p) => self.tr("展平图：{f}。", "Flat map: {f}.").replace("{f}", &file(p)),
                ShapeNote::Projected(p) => self
                    .tr(
                        "{f} 的等面积投影，以外侧为中心：内侧被拉开，面积不变。",
                        "The equal-area projection of {f} about the lateral side: the medial side is stretched, areas are kept.",
                    )
                    .replace("{f}", &file(p)),
                _ => continue,
            };
            parts.push(if both {
                format!("{}: {text}", if *h == Hemi::Rh { "RH" } else { "LH" })
            } else {
                text
            });
        }
        (!parts.is_empty()).then(|| parts.join(" "))
    }

    /// The SURFACE hover's lines (board FsShapes 01 A, 02, 03).
    pub(crate) fn surface_tip_lines(&self) -> Vec<(String, String)> {
        use vb_app::morph::ShapeNote;
        use vb_app::source3d::Hemi;
        let notes = self.viewer.surface_notes();
        let both = notes.iter().any(|(h, _)| *h != notes[0].0);
        let hemi = |h: Hemi| match h {
            Hemi::Rh => "RH",
            _ => "LH",
        };
        let key = |h: Hemi, word: &str| if both { format!("{} · {word}", hemi(h)) } else { word.to_string() };
        let file = |p: &std::path::Path| vb_app::source3d::file_name(p);
        notes
            .iter()
            .map(|(h, n)| match n {
                ShapeNote::Open(stop, p) => (key(*h, stop.word()), file(p)),
                ShapeNote::Beside(stop, p) => (
                    key(*h, stop.word()),
                    self.tr("{f} · 在旁边，点一下叠上", "{f} · beside it, click to lay on").replace("{f}", &file(p)),
                ),
                ShapeNote::Patch(p) => (key(*h, "FLAT"), file(p)),
                ShapeNote::PatchBeside(p) => (
                    key(*h, "FLAT"),
                    self.tr("{f} · 在旁边，没叠上", "{f} · beside it, not laid on").replace("{f}", &file(p)),
                ),
                ShapeNote::Projected(p) => (
                    key(*h, "FLAT"),
                    self.tr("{f} 的等面积投影", "equal-area projection of {f}").replace("{f}", &file(p)),
                ),
                ShapeNote::Differs { path, counts, want } => (
                    key(*h, "—"),
                    match counts {
                        Some((v, f)) if *v != want.0 => self
                            .tr("{f} 顶点数不同（{a} ≠ {b}），没用", "{f}: other vertices ({a} ≠ {b}), not used")
                            .replace("{a}", &v.to_string())
                            .replace("{b}", &want.0.to_string()),
                        Some((_, f)) => self
                            .tr("{f} 面数不同（{a} ≠ {b}），没用", "{f}: other faces ({a} ≠ {b}), not used")
                            .replace("{a}", &f.to_string())
                            .replace("{b}", &want.1.to_string()),
                        None => self.tr("{f} 读不了，没用", "{f}: unreadable, not used").to_string(),
                    }
                    .replace("{f}", &file(path)),
                ),
            })
            .collect()
    }
}
