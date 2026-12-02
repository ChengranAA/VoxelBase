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
/// The name column of the card's rows.
pub(crate) const NAME_W: f32 = 62.0;

/// A row of the card: its name on the left, the control after it.
pub(crate) fn row(name: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_h(px(26.0))
        .child(ui::caption(name).w(px(NAME_W)).flex_none())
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

    pub(crate) fn view3d_rows(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let draw = v.draw_3d();
        // SOURCE: what is drawn, only the sources that are open, ⌘ for a
        // second beside it (board Source3D 01 A); under it, how.
        use vb_app::source3d::{FsColor, FsSurface, Hemi, Source};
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
                    this.viewer.pick_source_3d(s, e.modifiers().platform);
                    this.changed(cx);
                })),
            );
        }
        let choice = |id: String, word: &'static str, on: bool| {
            seg(SharedString::from(id), word, on)
        };
        let mut draws = div().flex().items_center().gap(px(2.0));
        for d in [Draw::Surface, Draw::Mip, Draw::Glass] {
            let word = if d == Draw::Surface { "ISO" } else { d.word() };
            draws = draws.child(
                choice(format!("d3-draw-{}", d.word().to_lowercase()), word, draw == d)
                    .on_click(Self::act(cx, move |v| v.set_draw_3d(d))),
            );
        }
        let fs_rows = sources.has(Source::Fs).then(|| {
            let mut rows = div().flex().flex_col().gap(px(2.0));
            let have = v.fs_surfaces();
            if have.len() > 1 {
                let now = v.fs_surface();
                let mut r = div().flex().items_center().gap(px(2.0));
                for k in FsSurface::ALL.into_iter().filter(|k| have.contains(k)) {
                    r = r.child(
                        choice(format!("d3-fs-{}", k.word().to_lowercase()), k.word(), now == Some(k))
                            .on_click(Self::act(cx, move |v| v.set_fs_surface(k))),
                    );
                }
                rows = rows.child(row("SURFACE").child(r));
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
            .children(fs_rows)
            .children(mesh_files);
        if matches!(draw, Draw::Surface | Draw::Glass) {
            let level = match (v.level_3d(), v.grid_3d()) {
                (Some(l), Some(g)) => {
                    let span = (g.range.1 - g.range.0).max(1e-6);
                    let frac = ((l - g.range.0) / span).clamp(0.0, 1.0);
                    let at = (frac * (STRIP - 1) as f32).round() as usize;
                    let fmt = |l: f32| {
                        if l.abs() >= 100.0 {
                            format!("{l:.0}")
                        } else {
                            format!("{l:.2}")
                        }
                    };
                    let lo = g.range.0;
                    // A dot puts the level there; a double click goes back
                    // to the automatic one.
                    self.scrub(
                        Strip {
                            id: "d3-level".into(),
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
                        fmt(l),
                        move |i| fmt(lo + span * i as f32 / (STRIP - 1) as f32),
                        None,
                        |v, i, twice| {
                            if twice {
                                v.nudge_level_3d(0);
                            } else {
                                v.set_level_3d_frac(i as f32 / (STRIP - 1) as f32);
                            }
                        },
                        cx,
                    )
                    .into_any_element()
                }
                _ => ui::waiting_dots(5, 4.0, 3.0, true).into_any_element(),
            };
            body = body.child(row("LEVEL").child(level));
        }
        body = body.child(row("CUT").child(cuts));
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
        if draw == Draw::Seg {
            body = body.child(row("OPACITY").child(self.opacity_control(cx)));
        }
        body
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
    pub(crate) fn view3d_from(&self, word: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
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
            .child(ui::mono(word, 10.0))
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
}
