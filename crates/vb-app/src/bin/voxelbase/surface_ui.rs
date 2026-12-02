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
            out.push(
                map_row(SharedId(format!("surface-map-{g_i}")), &g, kind, on)
                    .child(eye)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !roi {
                            this.surface_map = Some(key.clone());
                        }
                        cx.notify();
                    }))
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
            let g = MapGroup {
                key: String::new(),
                title: format!("{} → {host} {:.2}", l.name, self.surface_depth),
                roi: false,
                members: Vec::new(),
                visible: true,
            };
            let eye = eye_dot(SharedId("surface-projected-eye".into()), true, false).on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.on_surface = false;
                    cx.notify();
                }),
            );
            out.push(
                map_row(SharedId("surface-projected".into()), &g, "stat", false)
                    .child(eye)
                    .into_any_element(),
            );
        }
        out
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
            .map(|&(k, j)| self.viewer.meshes[k].stats[j].peak)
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
                        let lo = s.values.iter().copied().fold(f32::INFINITY, f32::min);
                        let hi = s.values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                        if name.to_ascii_lowercase().contains("sig") {
                            2.0f32.min(s.peak * 0.5)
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

/// A row as the layer rows are drawn: ramp, name, kind.
fn map_row(id: SharedId, g: &MapGroup, kind: &'static str, on: bool) -> Stateful<Div> {
    let ramp = if g.roi {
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
        .child(ui::mono(kind, 9.0).flex_none().opacity(0.7))
}
