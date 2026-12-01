//! The 3D card's DRAW / LEVEL / CUT rows (board Volume3D 04 T2): what 3D
//! draws without (or besides) a segmentation, the level of its surface,
//! and how the crosshair cuts it.

use super::*;
use vb_app::volume3d::{Cut, Draw};

impl VoxelBase {
    pub(crate) fn view3d_rows(&self, cx: &mut Context<Self>) -> Div {
        let v = &self.viewer;
        let draw = v.draw_3d();
        // The name over its control: the card is narrow.
        let row = |name: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(ui::caption(name))
        };
        // SEG only when there is something to draw from it.
        let has_seg = v.seg.labels.allocated_bricks() > 0 || !v.meshes.is_empty();
        let mut draws = ui::segmented();
        for d in Draw::ALL {
            if d == Draw::Seg && !has_seg {
                continue;
            }
            draws = draws.child(
                ui::segment(
                    SharedString::from(format!("d3-draw-{}", d.word().to_lowercase())),
                    d.word(),
                    draw == d,
                )
                .on_click(Self::act(cx, move |v| v.set_draw_3d(d))),
            );
        }
        let mut cuts = ui::segmented();
        for k in Cut::ALL {
            cuts = cuts.child(
                ui::segment(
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
            .gap(px(12.0))
            .when(!v.mesh_only, |d| d.child(row("DRAW").child(draws)));
        if matches!(draw, Draw::Surface | Draw::Glass) {
            let mut nudge = |id: &'static str, t: &'static str, steps: i32| {
                ui::raised(id, 4.0)
                    .size(px(28.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .child(ui::mono(t, 12.0))
                    .on_click(Self::act(cx, move |v| v.nudge_level_3d(steps)))
            };
            let level = match (v.level_3d(), v.grid_3d()) {
                (Some(l), Some(g)) => {
                    let span = (g.range.1 - g.range.0).max(1e-6);
                    let frac = ((l - g.range.0) / span).clamp(0.0, 1.0);
                    let n = if l.abs() >= 100.0 {
                        format!("{l:.0}")
                    } else {
                        format!("{l:.2}")
                    };
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(nudge("d3-level-down", "−", -1))
                        .child(div().flex_1().child(ui::dot_bar(frac, 16, 4.0).gap(3.0)))
                        .child(nudge("d3-level-up", "+", 1))
                        .child(ui::mono(n, 11.0).text_color(ui::c(ui::TEXT)))
                        .when(!v.level_3d_auto(), |d| {
                            d.child(
                                ui::hit("d3-level-auto")
                                    .px(px(4.0))
                                    .cursor_pointer()
                                    .child(ui::mono("AUTO", 10.0).text_color(ui::c(ui::TEXT_3)))
                                    .on_click(Self::act(cx, |v| v.nudge_level_3d(0))),
                            )
                        })
                        .into_any_element()
                }
                _ => ui::waiting_dots(5, 4.0, 3.0, true).into_any_element(),
            };
            body = body.child(row("LEVEL").child(level));
        }
        body.child(row("CUT").child(cuts))
    }
}

impl VoxelBase {
    /// The 3D pane's head when it draws the image: the mode, its level,
    /// the cut.
    pub(crate) fn view3d_head(&self) -> String {
        let v = &self.viewer;
        let draw = v.draw_3d();
        // Meshes alone: how much there is (board MeshAlone).
        let mut out = if v.mesh_only {
            let n: usize = v
                .meshes
                .iter()
                .filter(|m| m.visible)
                .map(|m| m.vertices())
                .sum();
            format!("{} vertices", super::mesh_alone::grouped(n))
        } else {
            draw.word().to_lowercase()
        };
        if matches!(draw, Draw::Surface | Draw::Glass)
            && let Some(l) = v.level_3d()
        {
            if l.abs() >= 100.0 {
                out += &format!(" · {l:.0}");
            } else {
                out += &format!(" · {l:.2}");
            }
        }
        if v.cut_3d() != Cut::Off {
            out += &format!(" · {}", v.cut_3d().word().to_lowercase());
        }
        out
    }
}
