//! The time drawer (HANDOFF §7.21 P2, board TimeDrawer): the 4D timeline
//! grows into a drawer with three pages, always about the crosshair —
//! GRID (the N×N voxels around it, one time course each; a click moves the
//! crosshair), TRACE (the voxel, the model of the task, condition bands, β
//! and R², framewise displacement) and CARPET (voxels sorted by tissue, in
//! grey; FD and DVARS under it; a click goes to that frame). INSTA lays
//! InstaCorr on (`corr_ui`): ⌘-click puts the seed.

use std::sync::Arc;
use std::sync::mpsc::Receiver;

use super::*;

/// The most a condition's name in the legend takes before it fades.
const LEGEND_W: f32 = 132.0;
/// Room for a condition's percent signal change (`+12.3%`) in the trace legend.
const PCT_W: f32 = 52.0;
use vb_app::timecourse::{self, Carpet, Fit};
use vb_core::Voxel;

/// Height of the open drawer, logical px.
pub(crate) const DRAWER_H: f64 = 360.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Grid,
    Trace,
    Carpet,
}

/// Drawer state, kept on the 4D run.
/// The GRID's time courses, row by row (None outside the volume).
type GridCourses = Arc<Vec<Option<Vec<f32>>>>;
/// TRACE: the voxel's time course and its fit to the task.
type TraceFit = Arc<(Vec<f32>, Option<Fit>)>;

#[derive(Default)]
pub(crate) struct Drawer {
    pub page: Option<Page>,
    /// GRID size: 1, 3 or 5.
    pub n: usize,
    grid: Option<(Voxel, usize, vb_render::Plane, GridCourses)>,
    trace: Option<(Voxel, TraceFit)>,
    carpet: Option<Arc<Carpet>>,
    carpet_job: Option<Receiver<Carpet>>,
}

impl Drawer {
    /// A page still being worked out off the window thread (CARPET).
    pub(crate) fn working(&self) -> bool {
        self.carpet_job.is_some()
    }
}

/// The voxel axes one GRID cell right and down step along, as the plane
/// is drawn (issues #29, #30).
fn grid_axes(plane: vb_render::Plane, affine: &vb_core::Affine) -> timecourse::GridAxes {
    let view = vb_render::View::orthogonal(plane, [0.0; 3], 1.0, 1, 1);
    timecourse::grid_axes(affine, view.u, view.v)
}

/// CARPET's rows share one time axis (issue #28): each row is a label
/// column, the plot, then an end column, all the same widths, so a frame's
/// carpet column, FD dot and DVARS dot sit at one x.
const ROW_LABEL_W: f32 = 40.0;
const ROW_END_W: f32 = 56.0;
const ROW_GAP: f32 = 8.0;

fn rgb(c: u32) -> gpui::Rgba {
    gpui::rgb(c)
}

impl VoxelBase {
    /// Keep the drawer's data current (called with the 4D update).
    pub(crate) fn drawer_update(&mut self, cx: &mut Context<Self>) {
        let voxel = self.viewer.cursor_voxel();
        let plane = self.viewer.active_plane;
        let Some(f) = &mut self.fourd else { return };
        let d = &mut f.drawer;
        let dims = f.series.dims.0;
        let (Some(page), Some(v)) = (d.page, voxel) else {
            return;
        };
        if d.n == 0 {
            d.n = 3;
        }
        match page {
            // Keyed by the plane too (issue #29): another plane, other
            // neighbours.
            Page::Grid if d.grid.as_ref().is_none_or(|(c, n, p, _)| *c != v || *n != d.n || *p != plane) => {
                let axes = grid_axes(plane, &f.series.affine);
                let cells = timecourse::grid_voxels(v, axes, d.n, dims);
                // Every cell's course at once: each brick of each frame read once.
                let inside: Vec<_> = cells.iter().flatten().copied().collect();
                let mut courses = f.series.time_courses(&inside).ok().map(Vec::into_iter);
                let cells = cells
                    .into_iter()
                    .map(|c| c.and_then(|_| courses.as_mut().and_then(Iterator::next)))
                    .collect();
                d.grid = Some((v, d.n, plane, Arc::new(cells)));
            }
            Page::Trace if d.trace.as_ref().is_none_or(|(c, _)| *c != v) => {
                if let Ok(tc) = f.series.time_course(v) {
                    let fit = f.tables.events.as_ref().and_then(|ev| {
                        let xs = timecourse::regressors(
                            ev,
                            // Every condition is modelled: one left out would
                            // count as baseline and bias the rest.
                            f.tables.conditions.len().max(1),
                            f.series.tr,
                        );
                        timecourse::fit(&tc, &xs, f.series.tr)
                    });
                    d.trace = Some((v, Arc::new((tc, fit))));
                }
            }
            Page::Carpet if d.carpet.is_none() && d.carpet_job.is_none() => {
                let series = f.series.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let groups = timecourse::groups_by_mean(&series);
                    let _ = tx.send(timecourse::carpet(&series, &groups, 160));
                });
                d.carpet_job = Some(rx);
                self.poll_drawer_jobs(cx);
            }
            _ => {}
        }
    }

    /// Poll the carpet job until it is done.
    fn poll_drawer_jobs(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let more = this.update(cx, |this: &mut VoxelBase, cx| {
                    let Some(f) = &mut this.fourd else {
                        return false;
                    };
                    let d = &mut f.drawer;
                    if let Some(rx) = &d.carpet_job
                        && let Ok(c) = rx.try_recv()
                    {
                        d.carpet = Some(Arc::new(c));
                        d.carpet_job = None;
                    }
                    let busy = this
                        .fourd
                        .as_ref()
                        .is_some_and(|f| f.drawer.carpet_job.is_some());
                    this.dirty = true;
                    cx.notify();
                    busy
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn set_drawer(&mut self, page: Option<Page>, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.fourd {
            f.drawer.page = page;
            f.sample_mode = true;
        }
        self.dirty = true;
        self.surface_dirty = true;
        cx.notify();
    }

    /// The open drawer, in the timeline's place.
    pub(crate) fn drawer_view(
        &self,
        layout: &Layout,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let f = self.fourd.as_ref()?;
        let page = f.drawer.page?;
        let s = self.scale as f32;
        let r = layout.timeline;
        let n = f.series.frames;
        let frame = f.frame;
        // Narrow drawers drop the run's length first.
        let wide = r.w as f32 / s >= 760.0;
        let tab = |id: &'static str, name: &'static str, p: Page| {
            ui::segment(id, name, page == p).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.set_drawer(Some(p), cx);
                },
            ))
        };
        // Narrow drawers (a small window with the file list open) put the
        // controls on a second row.
        let narrow = (r.w as f32 / s) < 620.0;
        let row = || {
            div()
                .h(px(40.0))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(12.0))
        };
        let first = row()
            .child(
                ui::hit("drawer-play")
                    .flex_none()
                    .size(px(24.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(line(0.2))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .text_size(px(9.0))
                            .child(if f.playing { "❚❚" } else { "▶" }),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.fourd_play(cx))),
            )
            .child(ui::dots(format!("{:03}", frame + 1), 17.0).text_color(c(TEXT)))
            .when(wide, |d| {
                d.child(
                    ui::mono(format!("/ {n} · tr {:.1} s", f.series.tr), 10.0)
                        .flex_none()
                        .text_color(c(TEXT_4)),
                )
            })
            .child(
                ui::segmented()
                    .h(px(30.0))
                    .w(px(204.0))
                    .flex_none()
                    .child(tab("drawer-grid", "GRID", Page::Grid))
                    .child(tab("drawer-trace", "TRACE", Page::Trace))
                    .child(tab("drawer-carpet", "CARPET", Page::Carpet)),
            );
        let mut second = row();
        if page == Page::Grid {
            let mut ns = ui::segmented().h(px(30.0)).w(px(132.0)).flex_none();
            for (k, name) in [(1, "1×1"), (3, "3×3"), (5, "5×5")] {
                ns = ns.child(
                    ui::segment(
                        SharedString::from(format!("drawer-n{k}")),
                        name,
                        f.drawer.n == k,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            if let Some(f) = &mut this.fourd {
                                f.drawer.n = k;
                            }
                            cx.notify();
                        },
                    )),
                );
            }
            second = second.child(ns);
        }
        let insta = self.corr_on_self();
        second = second
            .child(div().flex_1())
            .child(
                ui::hit("drawer-insta")
                    .flex_none()
                    .h(px(26.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .when(insta, |d| d.bg(c(TEXT)).text_color(c(INK)))
                    .when(!insta, |d| {
                        d.border_1().border_color(line(0.14)).text_color(c(TEXT_2))
                    })
                    .child(ui::dot(if insta { c(LIVE) } else { ca(TEXT, 0.35) }, 5.0))
                    .child(ui::mono("insta", 10.0))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_corr(cx))),
            )
            .child(
                ui::hit("drawer-close")
                    .flex_none()
                    .h(px(26.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.06)))
                    .child(ui::mono("▾", 12.0).text_color(c(TEXT_3)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_drawer(None, cx))),
            );
        let head = div()
            .flex_none()
            .px(px(10.0))
            .border_b_1()
            .border_color(line(0.08));
        let head = if narrow {
            head.flex().flex_col().child(first).child(second)
        } else {
            head.child(first.child(second.flex_1()))
        };
        let body = match page {
            Page::Grid => {
                // The room under the head: every row fits in it (#27).
                let room = r.h as f32 / s - if narrow { 80.0 } else { 40.0 } - 20.0;
                self.drawer_grid(room, cx)
            }
            Page::Trace => self.drawer_trace(cx),
            Page::Carpet => self.drawer_carpet(cx),
        };
        Some(
            ui::probe(ui::glass(8.0), ui::Probe::Panel, "drawer")
                .id("drawer")
                .absolute()
                .left(px(r.x as f32 / s))
                .top(px(r.y as f32 / s))
                .w(px(r.w as f32 / s))
                .h(px(r.h as f32 / s))
                .occlude()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(head)
                .child(body.flex_1().min_h_0())
                .into_any_element(),
        )
    }

    fn drawer_grid(&self, room: f32, cx: &mut Context<Self>) -> Div {
        let f = self.fourd.as_ref().unwrap();
        // The voxels the courses were read for: drawn and clicked alike.
        let Some((center, k, plane, cells)) = f.drawer.grid.clone() else {
            return div();
        };
        let axes = grid_axes(plane, &f.series.affine);
        let voxels = timecourse::grid_voxels(center, axes, k, f.series.dims.0);
        let frame = f.frame;
        let n = f.series.frames;
        // Rows share the height (issue #27: a short window kept the last
        // rows below the drawer); a short cell drops its label for the
        // course.
        let cell_h = (room - 4.0 * (k as f32 - 1.0)) / k as f32;
        let short = cell_h < 34.0;
        let mut grid = div()
            .p(px(10.0))
            .size_full()
            .grid()
            .grid_cols(k as u16)
            .grid_rows(k as u16)
            .gap(px(4.0));
        let half = (k as i32 - 1) / 2;
        for (i, (tc, v)) in cells.iter().zip(voxels).enumerate() {
            let (di, dj) = (i as i32 % k as i32 - half, i as i32 / k as i32 - half);
            let centre = di == 0 && dj == 0;
            let label = if centre {
                "center".to_string()
            } else {
                format!("{di:+} {dj:+}")
            };
            let tc = tc.clone();
            let plot = canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let Some(tc) = &tc else { return };
                    plot_dots(
                        window,
                        bounds,
                        tc,
                        frame,
                        if centre { TEXT } else { TEXT_3 },
                        n,
                    );
                },
            )
            .size_full();
            grid = grid.child(
                ui::hit(SharedId(format!("grid-{i}")))
                    .relative()
                    .min_h_0()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(if centre { line(0.5) } else { line(0.08) })
                    .when(centre, |d| d.bg(c(SURFACE)))
                    .cursor_pointer()
                    .child(
                        div()
                            .absolute()
                            .inset(px(if short { 2.0 } else { 4.0 }))
                            .bottom(px(if short { 2.0 } else { 14.0 }))
                            .child(plot),
                    )
                    .when(!short, |d| {
                        d.child(
                            ui::mono(label, 9.0)
                                .absolute()
                                .left(px(5.0))
                                .bottom(px(2.0))
                                .text_color(c(TEXT_4)),
                        )
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(v) = v {
                            let w = this.viewer.image.affine().apply(v.map(|x| x as f64));
                            this.viewer.cursor = w;
                            this.changed(cx);
                        }
                    })),
            );
        }
        grid
    }

    fn drawer_trace(&self, cx: &mut Context<Self>) -> Div {
        let f = self.fourd.as_ref().unwrap();
        let Some((_, data)) = f.drawer.trace.clone() else {
            return div();
        };
        let (frame, n) = (f.frame, f.series.frames);
        let events = f.tables.events.clone();
        // Each condition's modelled peak beside its name, as percent
        // signal change (timecourse::percent_change). It used to show the
        // first condition's raw β alone, unnamed.
        let pct: Vec<Option<f64>> = match (&data.1, &f.tables.events) {
            (Some(fit), Some(ev)) => {
                let xs = timecourse::regressors(ev, f.tables.conditions.len().max(1), f.series.tr);
                timecourse::percent_change(&data.0, fit, &xs)
            }
            _ => Vec::new(),
        };
        let fit_text = match &data.1 {
            Some(fit) => format!("R² {:.2}", fit.r2),
            None => self
                .tr("没有事件表：无模型", "No events table: no model")
                .to_string(),
        };
        let legend_item = |colour: gpui::Rgba, name: String| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(ui::dot(colour, 5.0))
                .child(ui::mono(name, 10.0))
        };
        let mut legend = div()
            .flex()
            .items_center()
            .gap(px(16.0))
            .text_color(c(TEXT_3))
            .child(legend_item(c(TEXT), "voxel".into()))
            .child(legend_item(c(TEXT_3), "fit".into()));
        let room = (self.layout().timeline.w as f32 / self.scale as f32) >= 700.0;
        for (k, (full, name)) in f
            .tables
            .conditions
            .iter()
            .zip(vb_app::tables::short_names(&f.tables.conditions))
            .take(if room { 4 } else { 0 })
            .enumerate()
        {
            // A long condition name fades in its own room (names.md F3)
            // and is whole in its tip.
            legend = legend.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    // The name keeps its room; the percent beside it gets its own.
                    .max_w(px(LEGEND_W + if pct.get(k).copied().flatten().is_some() { PCT_W } else { 0.0 }))
                    .child(ui::dot(rgb(vb_app::tables::CONDITION_COLORS[k]), 5.0))
                    .child(ui::faded(
                        format!("condition-{k}"),
                        ui::mono(name.clone(), 10.0),
                        ui::need_mono(name.clone(), 10.0),
                        full.clone(),
                        c(ui::FROSTED),
                    ))
                    .when_some(pct.get(k).copied().flatten(), |d, p| {
                        d.child(ui::mono(format!("{p:+.1}%"), 10.0).flex_none().text_color(c(TEXT_2)))
                    }),
            );
        }
        legend = legend
            .child(div().flex_1())
            .child(ui::mono(fit_text, 10.0).text_color(c(TEXT_2)));
        let plot = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let (tc, fit) = &*data;
                // Condition bands under everything, faint.
                if let Some(ev) = &events {
                    let w = f32::from(bounds.size.width);
                    for (t, &e) in ev.iter().enumerate().take(n) {
                        if e == 0 {
                            continue;
                        }
                        let col = rgb(vb_app::tables::CONDITION_COLORS[(e as usize - 1).min(3)]);
                        let x = t as f32 * w / n as f32;
                        window.paint_quad(gpui::fill(
                            gpui::Bounds::new(
                                bounds.origin + gpui::point(px(x), px(0.0)),
                                gpui::size(px((w / n as f32).max(1.0)), bounds.size.height),
                            ),
                            gpui::Rgba { a: 0.12, ..col },
                        ));
                    }
                }
                let lo = tc.iter().cloned().fold(f32::INFINITY, f32::min);
                let hi = tc.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
                if let Some(fit) = fit {
                    let fv: Vec<f32> = fit.fitted.iter().map(|&v| v as f32).collect();
                    plot_dots_range(window, bounds, &fv, usize::MAX, TEXT_3, n, (lo, hi), 2.0);
                }
                plot_dots_range(window, bounds, tc, frame, TEXT, n, (lo, hi), 2.5);
            },
        )
        .size_full();
        let lay = self.layout();
        div()
            .px(px(14.0))
            .py(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(legend)
            .child(
                // On the FD row's axis (issue #28).
                div()
                    .flex_1()
                    .min_h(px(60.0))
                    .flex()
                    .gap(px(ROW_GAP))
                    .child(div().w(px(ROW_LABEL_W)).flex_none())
                    .child(
                        ui::hit("drawer-trace-plot")
                            .flex_1()
                            .min_w_0()
                            .cursor_pointer()
                            .child(plot)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    this.drawer_pick_frame(&lay, e.position, cx)
                                }),
                            ),
                    )
                    .child(div().w(px(ROW_END_W)).flex_none()),
            )
            .children(self.fd_row())
    }

    fn drawer_carpet(&self, cx: &mut Context<Self>) -> Div {
        let f = self.fourd.as_ref().unwrap();
        let Some(carpet) = f.drawer.carpet.clone() else {
            return div()
                .p(px(14.0))
                .child(ui::waiting_dots(12, 3.0, 3.0, self.motion.ambient));
        };
        let (frame, n) = (f.frame, f.series.frames);
        let dvars = f.series.dvars.clone();
        // What the groups are, on demand: without a segmentation the rows
        // are sorted by each voxel's mean, a stand-in for tissue.
        let groups_tip = self.tr(
            "按每个体素的平均强度分四组（没打开分割时代替组织）",
            "Four groups by each voxel's mean intensity (a stand-in for tissue without a segmentation)",
        );
        let mut names = div()
            .id("carpet-groups")
            .w(px(64.0))
            .flex_none()
            .flex()
            .flex_col()
            .text_color(c(TEXT_4))
            .tooltip(move |_, cx| cx.new(|_| ui::Tip(groups_tip.into(), "".into())).into());
        let total: usize = carpet.groups.iter().map(|(_, k)| *k).sum::<usize>().max(1);
        for (name, k) in &carpet.groups {
            names = names.child(
                div()
                    .flex_grow(1.0)
                    .flex_basis(px(0.0))
                    .h(px(0.0))
                    .min_h(px(0.0))
                    .flex_1()
                    .when(*k * 4 >= total / 4, |d| {
                        d.child(ui::mono(name.clone(), 9.0))
                    }),
            );
        }
        let data = carpet.clone();
        let plot = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let rows = data.rows.len().max(1);
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                let (cw, rh) = (w / n as f32, h / rows as f32);
                for (r, row) in data.rows.iter().enumerate() {
                    for (t, &z) in row.iter().enumerate().take(n) {
                        let g = (0.46 + z * 0.22).clamp(0.08, 0.92);
                        window.paint_quad(gpui::fill(
                            gpui::Bounds::new(
                                bounds.origin + gpui::point(px(t as f32 * cw), px(r as f32 * rh)),
                                gpui::size(px(cw.max(1.0)), px(rh.max(1.0))),
                            ),
                            gpui::Rgba {
                                r: g,
                                g,
                                b: g,
                                a: 1.0,
                            },
                        ));
                    }
                }
                // The frame shown: a red line (the one accent), through
                // the middle of its column, as its FD dot is.
                window.paint_quad(gpui::fill(
                    gpui::Bounds::new(
                        bounds.origin + gpui::point(px((frame as f32 + 0.5) * cw - 0.5), px(0.0)),
                        gpui::size(px(1.0), bounds.size.height),
                    ),
                    c(LIVE),
                ));
            },
        )
        .size_full();
        let spikes = f.series.spikes.clone();
        let dv_plot = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| plot_dvars(window, bounds, &dvars, &spikes, n),
        )
        .size_full();
        let lay = self.layout();
        div()
            .px(px(14.0))
            .py(px(10.0))
            .flex()
            .gap(px(10.0))
            .child(names)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(40.0))
                            .flex()
                            .gap(px(ROW_GAP))
                            .child(div().w(px(ROW_LABEL_W)).flex_none())
                            .child(
                                ui::hit("drawer-carpet-plot")
                                    .flex_1()
                                    .min_w_0()
                                    .cursor_pointer()
                                    .child(plot)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                            this.drawer_pick_frame(&lay, e.position, cx)
                                        }),
                                    ),
                            )
                            .child(div().w(px(ROW_END_W)).flex_none()),
                    )
                    .children(self.fd_row())
                    .child(
                        div()
                            .h(px(14.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(ROW_GAP))
                            .child(ui::mono("dvars", 9.0).w(px(ROW_LABEL_W)).flex_none().text_color(c(TEXT_4)))
                            .child(div().flex_1().min_w_0().h_full().child(dv_plot))
                            .child(div().w(px(ROW_END_W)).flex_none()),
                    ),
            )
    }

    /// One dot per frame: framewise displacement (red above 0.5 mm).
    fn fd_row(&self) -> Option<Div> {
        let f = self.fourd.as_ref()?;
        let fd = f.tables.fd.clone()?;
        let word = vb_app::tables::RunTables::fd_source_word(&f.tables.fd_from);
        let frame = f.frame;
        let row = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                let n = fd.len().max(1);
                for (t, &v) in fd.iter().enumerate() {
                    let bad = v > 0.5;
                    let d = if bad { 6.0 } else { (v * 10.0).clamp(2.0, 5.0) };
                    let col = if bad {
                        c(LIVE)
                    } else if t == frame {
                        c(TEXT)
                    } else {
                        ca(TEXT, 0.35)
                    };
                    let x = (t as f32 + 0.5) * w / n as f32 - d / 2.0;
                    window.paint_quad(
                        gpui::fill(
                            gpui::Bounds::new(
                                bounds.origin + gpui::point(px(x), px(h / 2.0 - d / 2.0)),
                                gpui::size(px(d), px(d)),
                            ),
                            col,
                        )
                        .corner_radii(px(d / 2.0)),
                    );
                }
            },
        )
        .size_full();
        Some(
            div()
                .h(px(12.0))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(ROW_GAP))
                .child(ui::mono("fd", 9.0).w(px(ROW_LABEL_W)).flex_none().text_color(c(TEXT_4)))
                .child(div().flex_1().min_w_0().h_full().child(row))
                // Where the FD came from (board FDSource F1), in the end
                // column every row keeps, so the axis stays one.
                .child(
                    ui::mono(word, 9.0)
                        .w(px(ROW_END_W))
                        .flex_none()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(c(TEXT_4)),
                ),
        )
    }

    /// A click in TRACE or CARPET: the frame under it.
    fn drawer_pick_frame(
        &mut self,
        layout: &Layout,
        pos: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(f) = &self.fourd else { return };
        let s = self.scale as f32;
        let r = layout.timeline;
        // The plots span the drawer less its side padding, the rows' label
        // and end columns (and the carpet's names column).
        // Both keep the rows' label and end columns (issue #28).
        let left = r.x as f32 / s
            + 14.0
            + if f.drawer.page == Some(Page::Carpet) { 74.0 } else { 0.0 }
            + ROW_LABEL_W
            + ROW_GAP;
        let right = (r.x + r.w) as f32 / s - 14.0 - ROW_GAP - ROW_END_W;
        let k = ((f32::from(pos.x) - left) / (right - left).max(1.0)).clamp(0.0, 0.999);
        let t = (k * f.series.frames as f32) as usize;
        self.fourd_set_frame(t);
        cx.notify();
    }
}

/// Dots for a time course across `bounds`, the current frame larger.
fn plot_dots(
    window: &mut Window,
    bounds: gpui::Bounds<gpui::Pixels>,
    v: &[f32],
    frame: usize,
    colour: u32,
    n: usize,
) {
    let lo = v.iter().cloned().fold(f32::INFINITY, f32::min);
    let hi = v.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    plot_dots_range(window, bounds, v, frame, colour, n, (lo, hi), 2.0);
}

/// DVARS, one dot a frame. The first frame has no frame before it (its
/// 0 is not a value): left out, so it neither shows as a dip nor flattens
/// the rest against the scale. The spikes found in it are red, as FD's
/// frames above 0.5 mm are.
fn plot_dvars(window: &mut Window, bounds: gpui::Bounds<gpui::Pixels>, v: &[f32], spikes: &[usize], n: usize) {
    let rest = v.get(1..).unwrap_or_default();
    let lo = rest.iter().cloned().fold(f32::INFINITY, f32::min);
    let hi = rest.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let span = (hi - lo).max(1e-6);
    let n = n.max(1);
    for (t, &y) in v.iter().enumerate().take(n).skip(1) {
        let bad = spikes.contains(&t);
        let size = if bad { 4.0 } else { 2.0 };
        let x = (t as f32 + 0.5) * w / n as f32 - size / 2.0;
        let yy = (1.0 - (y - lo) / span) * (h - size);
        window.paint_quad(
            gpui::fill(gpui::Bounds::new(bounds.origin + gpui::point(px(x), px(yy)), gpui::size(px(size), px(size))), c(if bad { LIVE } else { TEXT_3 }))
                .corner_radii(px(size / 2.0)),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn plot_dots_range(
    window: &mut Window,
    bounds: gpui::Bounds<gpui::Pixels>,
    v: &[f32],
    frame: usize,
    colour: u32,
    n: usize,
    (lo, hi): (f32, f32),
    d: f32,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let span = (hi - lo).max(1e-6);
    let n = n.max(1);
    for (t, &y) in v.iter().enumerate().take(n) {
        let size = if t == frame { d * 2.0 } else { d };
        let x = (t as f32 + 0.5) * w / n as f32 - size / 2.0;
        let yy = (1.0 - (y - lo) / span) * (h - size);
        window.paint_quad(
            gpui::fill(
                gpui::Bounds::new(
                    bounds.origin + gpui::point(px(x), px(yy)),
                    gpui::size(px(size), px(size)),
                ),
                c(colour),
            )
            .corner_radii(px(size / 2.0)),
        );
    }
}
