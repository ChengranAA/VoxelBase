//! Maps on surfaces in LAYERS (board SurfaceData 01 A, 02 A): each
//! statistic or region laid on a surface is a row like a volume layer's,
//! saying which surface it is on (→ lh.pial), the two hemispheres'
//! namesakes in one row; a statistic chosen there gets the threshold strip.
//! A volume layer sampled onto the surface (ON SURFACE) is a row too.

use super::*;
use vb_app::meshes::{MapGroup, map_groups};

const THRESHOLD_DOTS: usize = 28;

impl VoxelBase {
    /// The rows for the surface maps, then the projected layer.
    pub(crate) fn surface_map_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let groups = map_groups(&self.viewer.meshes);
        let mut out: Vec<AnyElement> = Vec::new();
        for (g_i, g) in groups.into_iter().enumerate() {
            let on = self.surface_map.as_deref() == Some(g.key.as_str()) && !g.roi;
            let key = g.key.clone();
            let members = g.members.clone();
            let roi = g.roi;
            let eye = eye_dot(SharedId(format!("surface-map-eye-{g_i}")), g.visible, on).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let show = !members.iter().any(|&(k, j)| {
                        let m = &this.viewer.meshes[k];
                        if roi { m.rois[j].visible } else { m.stats[j].visible }
                    });
                    for &(k, j) in &members {
                        let m = &mut this.viewer.meshes[k];
                        if roi {
                            m.rois[j].visible = show;
                        } else {
                            m.stats[j].visible = show;
                        }
                    }
                    this.viewer.meshes_generation += 1;
                    this.changed(cx);
                }),
            );
            let kind = if g.roi { "roi" } else { "stat" };
            // A region: its own colour, a red dot while not written, and
            // a click chooses it to draw into (board I3DConflicts 6).
            let first = g.members.first().copied();
            let (swatch, dirty) = match (roi, first) {
                (true, Some((k, j))) => {
                    let r = &self.viewer.meshes[k].rois[j];
                    (Some(r.color), g.members.iter().any(|&(k, j)| self.viewer.meshes[k].rois[j].dirty))
                }
                _ => (None, false),
            };
            let chosen = roi && g.members.iter().any(|m| self.viewer.surface_rois.current == Some(*m));
            // Made on a template, carried here (SurfStats 02 A).
            let via = first
                .filter(|_| !roi)
                .and_then(|(k, j)| self.viewer.meshes[k].stats[j].via.clone());
            let kind: SharedString = match via {
                Some(t) => format!("{t} → {}", self.tr("本人", "subject")).into(),
                None => kind.into(),
            };
            out.push(
                map_row(SharedId(format!("surface-map-{g_i}")), &g, kind, on || chosen, swatch, dirty)
                    .child(eye)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if roi {
                            if let Some((k, j)) = first {
                                this.viewer.choose_surface_roi(k, j);
                            }
                        } else {
                            this.surface_map = Some(key.clone());
                        }
                        this.changed(cx);
                    }))
                    .into_any_element(),
            );
            if chosen && let Some((k, j)) = first {
                out.push(self.roi_detail(g_i, k, j, cx).into_any_element());
            }
            if on && let Some(b) = self.surface_bricks(&g.members, cx) {
                out.push(b.into_any_element());
            }
        }
        // Maps no loaded mesh fits: dimmed, the reason on hover (02 A).
        for (w_i, (path, why)) in self.viewer.surface_waiting.iter().enumerate() {
            let g = MapGroup {
                key: String::new(),
                title: vb_app::source3d::file_name(path),
                roi: false,
                members: Vec::new(),
                visible: false,
            };
            let tip = why.clone();
            out.push(
                map_row(
                    SharedId(format!("surface-waiting-{w_i}")),
                    &g,
                    self.tr("等表面", "no mesh").into(),
                    false,
                    None,
                    false,
                )
                .opacity(0.4)
                .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.clone().into(), "".into())).into())
                .into_any_element(),
            );
        }
        // ON SURFACE as a layer of its own: the current volume layer
        // sampled at a depth (02 A).
        if !self.viewer.meshes.is_empty()
            && let Some(l) = self.current_layer()
            && self.on_surface
        {
            let host = self
                .viewer
                .meshes
                .first()
                .map(|m| vb_app::meshes::without_hemi(&m.name))
                .unwrap_or_default();
            // The way it is read (07): "经 xfm.h5", "≈"; none: dimmed,
            // why on hover, and "仍然叠上" for this pair (8 A, 9 A).
            let route = self.surface_route.clone();
            let blocked = route.as_ref().is_some_and(|r| r.route.is_none());
            let words = route.as_ref().map(|r| r.words.clone()).unwrap_or_default();
            let g = MapGroup {
                key: String::new(),
                title: format!("{} → {host} {}", l.name, self.surface_layers_words()),
                roi: false,
                members: Vec::new(),
                visible: true,
            };
            let why = route.as_ref().map(|r| r.why.clone()).unwrap_or_default();
            let path = l.path.clone();
            let eye = eye_dot(SharedId("surface-projected-eye".into()), true, false).on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if let Ok(a) = vb_app::ctl::Action::parse(&["layer", "surface", "off"]) {
                        this.perform_ui(a, cx);
                    }
                }),
            );
            let kind: SharedString = if words.is_empty() { "stat".into() } else { words.into() };
            let mut row = map_row(SharedId("surface-projected".into()), &g, kind, false, None, false)
                .when(blocked, |d| d.opacity(0.5))
                .when(!why.is_empty(), |d| {
                    d.tooltip(move |_, cx| cx.new(|_| ui::Tip(why.clone().into(), "".into())).into())
                })
                .child(eye);
            let anyway = path.as_ref().is_some_and(|p| self.space_shown_anyway(p));
            if (blocked || anyway) && let Some(p) = path {
                let word = if anyway { self.tr("拦下", "hold back") } else { self.tr("仍然叠上", "show anyway") };
                row = row.child(
                    ui::hit(SharedId("surface-projected-anyway".into()))
                        .flex_none()
                        .cursor_pointer()
                        .child(ui::mono(word, 9.0).text_color(c(TEXT_2)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.toggle_space_anyway(p.clone(), cx);
                        })),
                );
            }
            out.push(row.into_any_element());
        }
        // The parcellations beside the surfaces sit in the ATLAS group:
        // read only, a dashed square, the eye draws their borders (board
        // I3DConflicts 5; §7.48).
        let annots = self.viewer.surface_annots();
        if !annots.is_empty() {
            out.push(
                div()
                    .px(px(6.0))
                    .pt(px(8.0))
                    .pb(px(2.0))
                    .child(ui::mono(self.tr("ATLAS · 只读", "ATLAS · READ ONLY"), 9.0).text_color(c(TEXT_4)))
                    .into_any_element(),
            );
        }
        for (a_i, (_, path)) in annots.into_iter().enumerate() {
            let shown = self.viewer.surface_rois.annot_shown.contains(&path);
            let name = vb_app::source3d::file_name(&path);
            let p2 = path.clone();
            let eye = eye_dot(SharedId(format!("surface-annot-eye-{a_i}")), shown, false).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.viewer.toggle_annot(&p2);
                    this.changed(cx);
                }),
            );
            out.push(
                ui::hit(SharedId(format!("surface-annot-{a_i}")))
                    .h(px(28.0))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(5.0))
                    .text_color(c(TEXT))
                    .child(
                        div()
                            .w(px(22.0))
                            .h(px(6.0))
                            .flex_none()
                            .border_1()
                            .border_dashed()
                            .border_color(c(TEXT_3)),
                    )
                    .child(ui::long_name("layer-row-name", name.clone(), name, 12.0, c(ui::FROSTED)))
                    .child(ui::mono(self.tr("本被试 · FS", "SUBJECT · FS"), 9.0).flex_none().opacity(0.7))
                    .child(eye)
                    .into_any_element(),
            );
        }
        out
    }

    /// Under the chosen region: CAPT and ABOVE against the statistic shown
    /// (board I3DConflicts 15), and how slices draw it, FILL or LINE (18).
    fn roi_detail(&self, g_i: usize, k: usize, j: usize, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let fill = v.meshes[k].rois[j].fill;
        // FILL needs both white and pial of the hemisphere.
        let ribbon = v.roi_ribbon(k).is_some();
        let seg_word = |id: String, word: &'static str, on: bool, live: bool| {
            ui::probe_button(div(), id.clone())
                .id(SharedString::from(id))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(3.0))
                .when(live, |d| d.cursor_pointer())
                .child(ui::tracked(word, ui::MONO, 10.0, 0.08))
                .when(on && live, |d| d.bg(c(TEXT)).text_color(c(INK)))
                .when(!(on && live), |d| d.text_color(c(TEXT_4)))
                .when(!live, |d| d.opacity(0.4))
        };
        let mut row = div().pl(px(36.0)).pr(px(14.0)).h(px(24.0)).flex().items_center().gap(px(8.0));
        if let Some((capt, above)) = v.roi_capt_above(k, j) {
            let pct = |x: f32| format!("{:.0}%", x * 100.0);
            row = row
                .child(ui::caption(self.tr("收进", "CAPT")))
                .child(ui::dots(pct(capt), 12.0).text_color(c(TEXT)))
                .child(ui::caption(self.tr("过阈", "ABOVE")))
                .child(ui::dots(pct(above), 12.0).text_color(c(TEXT)));
        }
        row.child(div().flex_1()).child(
            seg_word(format!("roi-fill-{g_i}"), "FILL", fill, ribbon).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    if this.viewer.roi_ribbon(k).is_some() {
                        this.viewer.meshes[k].rois[j].fill = true;
                        this.viewer.meshes_generation += 1;
                        this.changed(cx);
                    }
                },
            )),
        )
        .child(
            seg_word(format!("roi-line-{g_i}"), "LINE", !fill || !ribbon, true).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.viewer.meshes[k].rois[j].fill = false;
                    this.viewer.meshes_generation += 1;
                    this.changed(cx);
                },
            )),
        )
    }

    /// A surface map's sub-bricks under its row (SurfStats 01 A), as a
    /// volume bucket's: the frame coloured (色) and the frame that decides
    /// where it shows (切), both hemispheres together.
    fn surface_bricks(&self, members: &[(usize, usize)], cx: &mut Context<Self>) -> Option<Div> {
        let &(k0, j0) = members.first()?;
        let s = &self.viewer.meshes[k0].stats[j0];
        if s.series || s.frames.len() < 2 {
            return None;
        }
        let n = s.frames.len();
        let column = |cut: bool, at: usize| {
            let head = format!(
                "{} · {}/{n}",
                if cut { self.tr("切", "cut") } else { self.tr("色", "colour") },
                at + 1
            );
            let mut col = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(ui::mono(head, 9.0).text_color(c(TEXT_4)).h(px(18.0)));
            for f in 0..n {
                let lit = f == at;
                let members = members.to_vec();
                let id = format!("surface-brick-{}-{f}", if cut { "cut" } else { "colour" });
                col = col.child(
                    ui::hit(SharedId(id))
                        .h(px(20.0))
                        .px(px(6.0))
                        .flex()
                        .items_center()
                        .rounded(px(3.0))
                        .cursor_pointer()
                        .when(lit, |d| d.bg(c(TEXT)).text_color(c(INK)))
                        .when(!lit, |d| d.text_color(c(TEXT_3)).hover(|h| h.bg(line(0.06))))
                        .child(ui::mono(s.frame_name(f), 10.0).whitespace_nowrap().overflow_hidden())
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            for &(m, j) in &members {
                                let s = &mut this.viewer.meshes[m].stats[j];
                                if cut {
                                    s.set_cut(f);
                                } else {
                                    let keep = s.test_frame();
                                    s.set_colour(f);
                                    s.set_cut(keep);
                                }
                            }
                            this.viewer.meshes_generation += 1;
                            this.changed(cx);
                        })),
                );
            }
            col
        };
        Some(
            div()
                .pl(px(36.0))
                .pr(px(14.0))
                .pb(px(4.0))
                .flex()
                .gap(px(12.0))
                .child(column(false, s.frame))
                .child(column(true, s.test_frame())),
        )
    }

    /// The chosen surface statistic's threshold: the volume layer's strip
    /// (red dot, lit to its right, double click back to automatic).
    pub(crate) fn surface_threshold(&self, cx: &mut Context<Self>) -> Option<Div> {
        let key = self.surface_map.clone()?;
        let g = map_groups(&self.viewer.meshes)
            .into_iter()
            .find(|g| !g.roi && g.key == key)?;
        let (k0, j0) = *g.members.first()?;
        let s = &self.viewer.meshes[k0].stats[j0];
        let peak = g
            .members
            .iter()
            .map(|&(k, j)| self.viewer.meshes[k].stats[j].test_peak())
            .fold(s.threshold, f32::max)
            .max(1e-6);
        let at_dot = move |k: usize| peak * (k as f32 + 0.5) / THRESHOLD_DOTS as f32;
        let knob = ((s.threshold / peak) * THRESHOLD_DOTS as f32 - 0.5)
            .round()
            .clamp(0.0, (THRESHOLD_DOTS - 1) as f32) as usize;
        let members = g.members.clone();
        let name = s.name.clone();
        let strip = self.scrub_app(
            view3d_ui::Strip {
                id: "surface-thr".into(),
                n: THRESHOLD_DOTS,
                at: Some(knob),
                mark: None,
                follows: false,
                red: true,
                after: true,
                dot: 3.5,
                w: view3d_ui::STRIP_W,
                figure_w: view3d_ui::FIGURE_W,
                edit: None,
            },
            format!("{:.2}", s.threshold),
            move |k| format!("{:.2}", at_dot(k)),
            None,
            move |this, k, twice| {
                for &(m, j) in &members {
                    let s = &mut this.viewer.meshes[m].stats[j];
                    s.threshold = if twice {
                        let lo = s.test_values().iter().copied().fold(f32::INFINITY, f32::min);
                        let hi = s.test_values().iter().copied().fold(f32::NEG_INFINITY, f32::max);
                        if name.to_ascii_lowercase().contains("sig") {
                            2.0f32.min(s.test_peak() * 0.5)
                        } else {
                            vb_app::overlays::automatic_threshold(&name, (lo, hi))
                        }
                    } else {
                        at_dot(k)
                    };
                }
                this.viewer.meshes_generation += 1;
            },
            cx,
        );
        Some(
            div()
                .px(px(14.0))
                .h(px(24.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    ui::mono("threshold", 10.0)
                        .w(px(64.0))
                        .flex_none()
                        .text_color(c(TEXT_4)),
                )
                .child(strip),
        )
    }
}

/// The eye of a row: a 7 px dot, filled while shown.
fn eye_dot(id: SharedId, visible: bool, on: bool) -> Stateful<Div> {
    let ink = if on { c(INK) } else { c(TEXT) };
    ui::hit(id)
        .size(px(20.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(
            div()
                .size(px(7.0))
                .rounded(px(3.5))
                .border_1()
                .border_color(ink)
                .when(visible, |d| d.bg(ink)),
        )
}

/// A row as the layer rows are drawn: ramp (a region's swatch), name,
/// kind.
fn map_row(
    id: SharedId,
    g: &MapGroup,
    kind: SharedString,
    on: bool,
    swatch: Option<[u8; 3]>,
    dirty: bool,
) -> Stateful<Div> {
    let ramp = if let Some([r, gg, b]) = swatch {
        div().bg(c((u32::from(r) << 16) | (u32::from(gg) << 8) | u32::from(b)))
    } else if g.roi {
        div().border_1().border_color(c(TEXT))
    } else {
        div().bg(gpui::linear_gradient(
            90.0,
            gpui::linear_color_stop(c(0x8A1C00), 0.0),
            gpui::linear_color_stop(c(0xFFE36B), 1.0),
        ))
    };
    ui::hit(id)
        .h(px(28.0))
        .px(px(6.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .rounded(px(5.0))
        .cursor_pointer()
        .when(on, |d| d.bg(c(TEXT)).text_color(c(INK)))
        .when(!on, |d| d.text_color(c(TEXT)).hover(|s| s.bg(line(0.06))))
        .child(ramp.w(px(22.0)).h(px(6.0)).rounded(px(3.0)).flex_none())
        .child(ui::long_name(
            "layer-row-name",
            g.title.clone(),
            g.title.clone(),
            12.0,
            c(if on { TEXT } else { ui::FROSTED }),
        ))
        .when(dirty, |d| {
            d.child(div().size(px(4.0)).rounded(px(2.0)).flex_none().bg(c(ui::LIVE)))
        })
        .child(ui::mono(kind, 9.0).flex_none().opacity(0.7))
}
