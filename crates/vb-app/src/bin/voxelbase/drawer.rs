//! The time drawer (HANDOFF §7.21 P2, board TimeDrawer): the 4D timeline
//! grows into a drawer with three pages, always about the crosshair —
//! GRID (the N×N voxels around it, one time course each; a click moves the
//! crosshair), TRACE (the voxel, the model of the task, condition bands, β
//! and R², framewise displacement) and CARPET (voxels sorted by tissue, in
//! grey; FD and DVARS under it; a click goes to that frame). INSTA makes
//! the crosshair a seed: the correlation map is a layer (InstaCorr).

use std::sync::Arc;
use std::sync::mpsc::Receiver;

use super::*;
use vb_app::timecourse::{self, Carpet, Fit};
use vb_core::{Volume, Voxel};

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
    grid: Option<(Voxel, usize, GridCourses)>,
    trace: Option<(Voxel, TraceFit)>,
    carpet: Option<Arc<Carpet>>,
    carpet_job: Option<Receiver<Carpet>>,
    pub insta: bool,
    insta_seed: Option<Voxel>,
    insta_job: Option<(Voxel, Receiver<std::io::Result<Volume<f32>>>)>,
}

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
            Page::Grid if d.grid.as_ref().is_none_or(|(c, n, _)| *c != v || *n != d.n) => {
                let axes = match plane {
                    vb_render::Plane::Axial => (0, 1),
                    vb_render::Plane::Coronal => (0, 2),
                    vb_render::Plane::Sagittal => (1, 2),
                };
                let cells = timecourse::grid_voxels(v, axes, d.n, dims)
                    .into_iter()
                    .map(|c| c.and_then(|c| f.series.time_course(c).ok()))
                    .collect();
                d.grid = Some((v, d.n, Arc::new(cells)));
            }
            Page::Trace if d.trace.as_ref().is_none_or(|(c, _)| *c != v) => {
                if let Ok(tc) = f.series.time_course(v) {
                    let fit = f.tables.events.as_ref().and_then(|ev| {
                        let xs = timecourse::regressors(
                            ev,
                            f.tables.conditions.len().clamp(1, 4),
                            f.series.tr,
                        );
                        timecourse::fit(&tc, &xs)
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
        // InstaCorr follows the seed.
        let f = self.fourd.as_mut().unwrap();
        let d = &mut f.drawer;
        if d.insta && d.insta_seed != Some(v) && d.insta_job.is_none() {
            let series = f.series.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(timecourse::instacorr(&series, v, |_| {}));
            });
            d.insta_job = Some((v, rx));
            self.poll_drawer_jobs(cx);
        }
    }

    /// Poll the carpet and InstaCorr jobs until they are done.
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
                    let mut layer = None;
                    if let Some((seed, rx)) = &d.insta_job
                        && let Ok(result) = rx.try_recv()
                    {
                        let seed = *seed;
                        d.insta_job = None;
                        d.insta_seed = Some(seed);
                        if d.insta {
                            layer = result.ok().map(|v| (seed, v));
                        }
                    }
                    if let Some((seed, v)) = layer {
                        this.set_insta_layer(seed, v);
                    }
                    let busy = this.fourd.as_ref().is_some_and(|f| {
                        f.drawer.carpet_job.is_some() || f.drawer.insta_job.is_some()
                    });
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

    /// The InstaCorr map as a layer (replacing the last one).
    fn set_insta_layer(&mut self, seed: Voxel, v: Volume<f32>) {
        let name = format!("InstaCorr · {} {} {}", seed[0], seed[1], seed[2]);
        let mut layer = vb_app::overlays::Layer::new(name, None, v);
        layer.stat = vb_app::overlays::Stat::R;
        layer.style.map = vb_render::OverlayMap::Coolwarm;
        layer.style.threshold = 0.3;
        layer.style.max = 1.0;
        layer.style.sign = vb_render::Sign::Both;
        let overlays = &mut self.viewer.overlays;
        match overlays
            .iter()
            .position(|l| l.name.starts_with("InstaCorr"))
        {
            Some(i) => {
                layer.style = overlays[i].style;
                overlays[i] = layer;
            }
            None => {
                overlays.push(layer);
                self.viewer.current_overlay = overlays.len() - 1;
            }
        }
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

    fn toggle_insta(&mut self, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.fourd {
            f.drawer.insta = !f.drawer.insta;
            f.drawer.insta_seed = None;
            if !f.drawer.insta {
                self.viewer
                    .overlays
                    .retain(|l| !l.name.starts_with("InstaCorr"));
                self.viewer.current_overlay = 0;
            }
        }
        self.dirty = true;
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
        let insta = f.drawer.insta;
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
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_insta(cx))),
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
            Page::Grid => self.drawer_grid(cx),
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

    fn drawer_grid(&self, cx: &mut Context<Self>) -> Div {
        let f = self.fourd.as_ref().unwrap();
        let Some((center, k, cells)) = f.drawer.grid.clone() else {
            return div();
        };
        let plane = self.viewer.active_plane;
        let axes = match plane {
            vb_render::Plane::Axial => (0, 1),
            vb_render::Plane::Coronal => (0, 2),
            vb_render::Plane::Sagittal => (1, 2),
        };
        let voxels = timecourse::grid_voxels(center, axes, k, f.series.dims.0);
        let frame = f.frame;
        let n = f.series.frames;
        let mut grid = div().p(px(10.0)).grid().grid_cols(k as u16).gap(px(4.0));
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
                    .min_h(px(30.0))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(if centre { line(0.5) } else { line(0.08) })
                    .when(centre, |d| d.bg(c(SURFACE)))
                    .cursor_pointer()
                    .child(div().absolute().inset(px(4.0)).bottom(px(14.0)).child(plot))
                    .child(
                        ui::mono(label, 9.0)
                            .absolute()
                            .left(px(5.0))
                            .bottom(px(2.0))
                            .text_color(c(TEXT_4)),
                    )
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
        let fit_text = match &data.1 {
            Some(fit) => format!(
                "β {:.2} · R² {:.2}",
                fit.betas.first().copied().unwrap_or(0.0),
                fit.r2
            ),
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
        for (k, name) in f
            .tables
            .conditions
            .iter()
            .take(if room { 4 } else { 0 })
            .enumerate()
        {
            legend = legend.child(legend_item(
                rgb(vb_app::tables::CONDITION_COLORS[k]),
                vb_app::i18n::clip(name, 14),
            ));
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
                ui::hit("drawer-trace-plot")
                    .flex_1()
                    .min_h(px(60.0))
                    .cursor_pointer()
                    .child(plot)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.drawer_pick_frame(&lay, e.position, cx)
                        }),
                    ),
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
        let mut names = div()
            .w(px(64.0))
            .flex_none()
            .flex()
            .flex_col()
            .text_color(c(TEXT_4));
        let total: usize = carpet.groups.iter().map(|(_, k)| *k).sum::<usize>().max(1);
        for (name, k) in &carpet.groups {
            names = names.child(
                div()
                    .flex_grow()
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
                // The frame shown: a red line (the one accent).
                window.paint_quad(gpui::fill(
                    gpui::Bounds::new(
                        bounds.origin + gpui::point(px(frame as f32 * cw), px(0.0)),
                        gpui::size(px(1.0), bounds.size.height),
                    ),
                    c(LIVE),
                ));
            },
        )
        .size_full();
        let dv_plot = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| plot_dots(window, bounds, &dvars, usize::MAX, TEXT_3, n),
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
                        ui::hit("drawer-carpet-plot")
                            .flex_1()
                            .min_h(px(40.0))
                            .cursor_pointer()
                            .child(plot)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    this.drawer_pick_frame(&lay, e.position, cx)
                                }),
                            ),
                    )
                    .children(self.fd_row())
                    .child(
                        div()
                            .h(px(14.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(ui::mono("dvars", 9.0).w(px(40.0)).text_color(c(TEXT_4)))
                            .child(div().flex_1().h_full().child(dv_plot)),
                    ),
            )
    }

    /// One dot per frame: framewise displacement (red above 0.5 mm).
    fn fd_row(&self) -> Option<Div> {
        let f = self.fourd.as_ref()?;
        let fd = f.tables.fd.clone()?;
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
                .gap(px(8.0))
                .child(ui::mono("fd", 9.0).w(px(40.0)).text_color(c(TEXT_4)))
                .child(div().flex_1().h_full().child(row)),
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
        // The plots span the drawer less its side padding (and the carpet's
        // names column).
        let left = r.x as f32 / s
            + 14.0
            + if f.drawer.page == Some(Page::Carpet) {
                74.0
            } else {
                0.0
            };
        let right = (r.x + r.w) as f32 / s - 14.0;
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
