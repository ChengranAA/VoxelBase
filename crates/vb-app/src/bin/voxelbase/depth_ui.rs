//! DEPTH on the CORTEX page (board "Depth", P3): the depth profile of the
//! layers at the crosshair, by equi-volume layer, WM on the left.

use super::*;
use std::path::Path;
use vb_app::depth::{self, Bin, Region};
use vb_app::dots::{DotField, Ink};
use vb_core::Voxel;

/// Data colours for the series after the first (which is paper white).
const SERIES: [u32; 3] = [0xFF8A3D, 0x4DA3FF, 0x7BD88F];
/// Named profiles, one per map.
type Series = Vec<(String, Vec<Bin>)>;

/// Rows of the dot plot.
const ROWS: usize = 13;

impl VoxelBase {
    /// ON SURFACE: colour the surfaces with the current layer, read across
    /// the ribbon at the chosen equivolume depths and combined (board
    /// SurfStats 03′ A; on the surface itself without a white and pial
    /// pair), in the slices' colours and threshold, a hanging layer cutting
    /// or limiting as on the slices; only when something changed.
    pub(crate) fn sync_on_surface(&mut self) {
        let v = &self.viewer;
        let layer = v
            .overlays
            .get(v.current_overlay)
            .filter(|l| self.on_surface && l.visible && !l.missing && !v.meshes.is_empty());
        let key = layer.map(|l| {
            let meshes: Vec<String> = v
                .meshes
                .iter()
                .map(|m| format!("{}:{}:{}", m.name, m.vertices(), m.placed()))
                .collect();
            let anyway = l.path.as_ref().is_some_and(|p| self.space_shown_anyway(p));
            format!(
                "{:p}|{:?}|{}|{:?}|{:?}|{}|{anyway}|{:?}",
                Arc::as_ptr(&l.volume),
                l.style,
                l.surface_key(),
                self.surface_layers,
                self.surface_combine,
                meshes.join(","),
                self.image_path,
            )
        });
        if key == self.surface_key {
            return;
        }
        // The way the layer is read on the surfaces (07, 8 A, 9 A).
        let route = layer.map(|l| self.layer_route(l));
        let ribbon_key = key.as_ref().map(|k| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            k.hash(&mut h);
            h.finish()
        });
        self.surface_key = key;
        let ribbon = layer.zip(ribbon_key).and_then(|(l, rk)| {
            use vb_app::surfroute::Route;
            let per_mesh = match route.as_ref()?.route.as_ref()? {
                Route::Same { .. } => vb_app::meshes::ribbon_meshes(&v.meshes),
                Route::Through { carry, .. } => vb_app::meshes::ribbon_meshes_via(&v.meshes, &**carry),
            };
            Some(vb_app::meshes::SurfaceRibbon {
                ribbon: l.ribbon(rk, self.surface_layers, self.surface_combine)?,
                per_mesh,
            })
        });
        self.surface_route = route;
        // Under the ribbon: the curvature's two greys (no other colouring
        // competes with a statistic), as ON SURFACE always showed.
        let under = ribbon.is_some();
        for m in self.viewer.meshes.iter_mut() {
            m.projection = under.then(|| vec![None; m.vertices()]);
        }
        self.viewer.surface_ribbon = ribbon;
        self.viewer.meshes_generation += 1;
        self.dirty = true;
    }

    /// How layer `l` is read on the surfaces (SurfStats 07).
    pub(crate) fn layer_route(&self, l: &vb_app::overlays::Layer) -> vb_app::surfroute::RouteCheck {
        use vb_app::space::Space;
        use vb_app::surfroute::{Ask, Grid, route};
        let v = &self.viewer;
        let unknown = Space::Unknown;
        let base = self.image_path.as_deref().filter(|_| !v.mesh_only);
        let base_grid = if base.is_some() {
            Grid {
                dims: v.image.dims().0,
                affine: v.image.affine(),
            }
        } else {
            // Meshes alone: the layer is its own anatomy.
            Grid {
                dims: l.volume.dims.0,
                affine: l.volume.affine,
            }
        };
        route(&Ask {
            base,
            base_space: base.and_then(|p| self.spaces.get(p)).unwrap_or(&unknown),
            base_grid,
            layer: l.path.as_deref(),
            layer_space: l.path.as_ref().and_then(|p| self.spaces.get(p)).unwrap_or(&unknown),
            layer_grid: Grid {
                dims: l.volume.dims.0,
                affine: l.volume.affine,
            },
            meshes: &v.meshes,
            anyway: l.path.as_ref().is_some_and(|p| self.space_shown_anyway(p)),
        })
    }

    /// The depths read, in words for the projected row: "0.1–0.9 MEAN",
    /// "0.5".
    pub(crate) fn surface_layers_words(&self) -> String {
        let r = vb_app::meshes::RIBBON;
        let (lo, hi) = self.surface_layers;
        if lo == hi {
            format!("{:.1}", r[lo])
        } else {
            format!("{:.1}–{:.1} {}", r[lo], r[hi], self.surface_combine.word())
        }
    }

    /// ON SURFACE in the layer card (only with a surface loaded): on or
    /// off, and DEPTH across the ribbon: five equivolume depths W … P, the
    /// ones read white; press and drag across them to narrow (one is one
    /// depth), a double click reads them all again; MEAN, a click away
    /// from MAX and MEDIAN, when more than one is read.
    pub(crate) fn surface_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let v = &self.viewer;
        if v.meshes.is_empty() {
            return None;
        }
        let paired =
            (0..v.meshes.len()).any(|k| vb_app::meshes::white_pial(&v.meshes, k).is_some());
        let on = self.on_surface;
        let (lo, hi) = self.surface_layers;
        let n = vb_app::meshes::RIBBON.len();
        let depth = paired.then(|| {
            let dot = |i: usize| {
                let read = (lo..=hi).contains(&i);
                let ink = match (read, on) {
                    (true, true) => c(TEXT),
                    (true, false) => c(TEXT_4),
                    (false, _) => gpui::transparent_black().into(),
                };
                div()
                    .id(SharedString::from(format!("surface-depth-{i}")))
                    .w(px(16.0))
                    .h(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(7.0))
                            .rounded_full()
                            .bg(ink)
                            .border_1()
                            .border_color(if read { ink } else { c(TEXT_4) }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.surface_layers = if e.click_count >= 2 {
                                this.surface_layers_drag = None;
                                (0, n - 1)
                            } else {
                                this.surface_layers_drag = Some(i);
                                (i, i)
                            };
                            this.on_surface = true;
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                        let Some(from) = this.surface_layers_drag else {
                            return;
                        };
                        if e.pressed_button != Some(MouseButton::Left) {
                            this.surface_layers_drag = None;
                            return;
                        }
                        let span = (from.min(i), from.max(i));
                        if this.surface_layers != span {
                            this.surface_layers = span;
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, _| {
                            this.surface_layers_drag = None;
                        }),
                    )
            };
            let end = |t: &'static str| ui::mono(t, 9.0).text_color(c(TEXT_4));
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(end("W"))
                .child(ui::probe_button(
                    div().flex().items_center().children((0..n).map(dot)),
                    "surface-depth",
                ))
                .child(end("P"))
                .when(hi > lo, |d| {
                    d.child(div().w(px(8.0))).child(
                        div()
                            .id("surface-combine")
                            .cursor_pointer()
                            .child(
                                ui::mono(self.surface_combine.word(), 10.0)
                                    .text_color(c(if on { TEXT_2 } else { TEXT_4 })),
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.surface_combine = this.surface_combine.next();
                                this.on_surface = true;
                                cx.notify();
                            })),
                    )
                })
        });
        let key = |t: &'static str| ui::mono(t, 10.0).w(px(64.0)).flex_none().text_color(c(TEXT_4));
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(key("surface"))
                        .child(
                            ui::probe_button(ui::switch("surface-on", on), "surface-on")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    let to = if on { "off" } else { "on" };
                                    if let Ok(a) = vb_app::ctl::Action::parse(&["layer", "surface", to]) {
                                        this.perform_ui(a, cx);
                                    }
                                })),
                        )
                        .child(div().flex_1())
                        .when(!paired, |d| {
                            d.child(ui::mono("on the surface", 10.0).text_color(c(TEXT_3)))
                        }),
                )
                .children(depth.map(|strip| {
                    div()
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(key("depth"))
                        .child(strip)
                })),
        )
    }

    /// Where the profile is taken: the ROI under the crosshair (a mask
    /// layer that is non-zero there), else the grey-matter patch.
    fn depth_region(&self) -> (Region, Option<usize>) {
        let v = &self.viewer;
        for (k, l) in v.overlays.iter().enumerate() {
            if l.missing || l.held || !depth::is_mask(&l.volume) {
                continue;
            }
            if let Some(x) = l.value_at(v.cursor).filter(|x| *x != 0.0) {
                return (
                    Region::Roi {
                        name: l.name.clone(),
                        value: x,
                    },
                    Some(k),
                );
            }
        }
        (
            Region::Patch {
                radius_mm: self.depth_radius,
            },
            None,
        )
    }

    /// Each map's profile: the layers that are not masks, else the image.
    pub(crate) fn depth_profiles(&self) -> Option<(Region, Series)> {
        let v = &self.viewer;
        let field = v.layer_field()?;
        let affine = v.image.affine();
        let (region, roi) = self.depth_region();
        let voxels = depth::region_voxels(
            field,
            &affine,
            v.cursor,
            &region,
            roi.map(|k| v.overlays[k].volume.as_ref()),
        );
        let world = |p: Voxel| affine.apply(p.map(|c| c as f64));
        let mut series: Series = v
            .overlays
            .iter()
            .enumerate()
            .filter(|(k, l)| Some(*k) != roi && !l.missing && !l.held && !depth::is_mask(&l.volume))
            .map(|(_, l)| {
                (
                    l.name.clone(),
                    depth::profile(&voxels, |p| l.value_at(world(p))),
                )
            })
            .collect();
        if series.is_empty() {
            let name = self
                .image_path
                .as_ref()
                .and_then(|p| p.file_name())
                .map_or_else(|| "image".to_string(), |n| n.to_string_lossy().to_string());
            let image = v.image.clone();
            series.push((name, depth::profile(&voxels, |p| Some(image.value(p)))));
        }
        Some((region, series))
    }

    /// The DEPTH block of the CORTEX page, when layers are on.
    pub(crate) fn depth_section(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.viewer.layers_shown() || self.layers_progress().is_some() {
            return None;
        }
        let (region, series) = self.depth_profiles()?;
        let any = series.iter().any(|(_, b)| b.iter().any(|b| b.n > 0));
        let note = |t: &str| {
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(c(TEXT_3))
                .child(ui::prose(t))
        };
        // The region's name fades at the card's edge (names.md F3); the
        // whole one is in its tip.
        let (where_, where_full) = match &region {
            Region::Roi { name, value } => (
                format!("roi · {} = {value}", vb_app::names::short(name)),
                format!("{name} = {value}"),
            ),
            Region::Patch { radius_mm } => {
                let t = format!("patch · r {radius_mm:.0} mm");
                (t.clone(), t)
            }
        };
        let mut body = div().flex().flex_col().gap(px(10.0)).child(
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(ui::caption("depth"))
                .child(
                    ui::faded(
                        "depth-where",
                        div()
                            .font_family(ui::MONO)
                            .text_size(px(10.0))
                            .text_color(c(TEXT_3))
                            .child(where_.clone()),
                        ui::need_plain(where_, ui::MONO, 10.0),
                        where_full,
                        c(ui::FROSTED),
                    ),
                ),
        );
        if any {
            body = body.child(plot(&series)).child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3))
                    .child(self.tr("WM 0", "WM 0"))
                    .child(n_line(&series))
                    .child(self.tr("1 CSF", "1 CSF")),
            );
            for (k, (name, bins)) in series.iter().enumerate() {
                let ink = if k == 0 {
                    c(TEXT)
                } else {
                    c(SERIES[(k - 1) % SERIES.len()])
                };
                let range = bins.iter().filter(|b| b.n > 0).map(|b| b.mean);
                let (lo, hi) = range.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(12.0))
                        .child(ui::dot(ink, 6.0))
                        .child(
                            ui::long_name(
                                format!("depth-series-{k}"),
                                vb_app::names::short(name),
                                name.clone(),
                                12.0,
                                c(ui::FROSTED),
                            )
                            .text_color(c(TEXT_2)),
                        )
                        .child(
                            ui::mono(format!("{lo:+.2} … {hi:+.2}"), 10.0)
                                .flex_none()
                                .text_color(c(TEXT_3)),
                        ),
                );
            }
        } else {
            body = body.child(note(match region {
                Region::Roi { .. } => self.tr(
                    "这个 ROI 里没有分好层的灰质。",
                    "No layered grey matter in this ROI.",
                ),
                Region::Patch { .. } => self.tr(
                    "十字线附近没有分好层的灰质：把十字线移到皮层上，或加大半径。",
                    "No layered grey matter near the crosshair: move it onto the cortex or widen the radius.",
                ),
            }));
        }
        let radius = self.depth_radius;
        let tab = |id: &'static str, label: &'static str, mm: f64| {
            ui::segment(id, label, (radius - mm).abs() < 1e-9).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.depth_radius = mm;
                    cx.notify();
                },
            ))
        };
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    ui::segmented()
                        .flex_1()
                        .h(px(30.0))
                        .child(tab("depth-r3", "3 MM", 3.0))
                        .child(tab("depth-r5", "5 MM", 5.0))
                        .child(tab("depth-r10", "10 MM", 10.0)),
                )
                .when(any, |d| {
                    d.child(
                        ui::raised("depth-csv", 4.0)
                            .h(px(30.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .child(ui::mono("csv", 10.0))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.export_depth_csv(cx);
                            })),
                    )
                }),
        );
        Some(body)
    }

    /// The profile as CSV beside where edits are saved, with its settings
    /// in a JSON of the same name (issue #12); never overwrites.
    fn export_depth_csv(&mut self, cx: &mut Context<Self>) {
        if self.depth_profiles().is_none() || self.viewer.layer_field().is_none() {
            return;
        }
        let dir = self
            .save_path
            .parent()
            .map(Path::to_path_buf)
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| {
                self.image_path
                    .as_ref()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
            })
            .unwrap_or_else(|| PathBuf::from("."));
        let stem = self
            .image_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .map(|n| vb_core::nifti::file_stem(&n).unwrap_or(&n).to_string())
            .unwrap_or_else(|| "phantom".into());
        let mut path = dir.join(format!("{stem}_depth-profile.csv"));
        let mut k = 2;
        while path.exists() || path.with_extension("json").exists() {
            path = dir.join(format!("{stem}_depth-profile-{k}.csv"));
            k += 1;
        }
        let result = self.depth_write(&path);
        match result {
            Ok(()) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let prefix = self.tr("已导出剖面", "Profile exported");
                self.show_toast(format!("{prefix} · {name}"), true, cx);
            }
            Err(e) => {
                let prefix = self.tr("无法导出剖面：", "Could not export the profile: ");
                self.show_toast(format!("{prefix}{e}"), false, cx);
            }
        }
    }

    /// The depth profile at the crosshair as CSV at `path`, its settings
    /// beside it as JSON.
    pub(crate) fn depth_write(&self, path: &Path) -> Result<(), String> {
        let (region, series) = self.depth_profiles().ok_or("no layered grey matter")?;
        let params = self.viewer.layer_field().map(|f| f.params()).ok_or("layers are off")?;
        let files: Vec<(String, Option<PathBuf>)> = series
            .iter()
            .map(|(name, _)| {
                let file = self
                    .viewer
                    .overlays
                    .iter()
                    .find(|l| &l.name == name)
                    .and_then(|l| l.path.clone())
                    .or_else(|| self.image_path.clone());
                (name.clone(), file)
            })
            .collect();
        let roi_file = self.depth_region().1.and_then(|k| self.viewer.overlays[k].path.clone());
        let settings = depth::sidecar(&depth::Settings {
            image: self.image_path.as_deref(),
            labels: self.labels_path.as_deref(),
            params,
            region: &region,
            roi_file: roi_file.as_deref(),
            seed: self.viewer.cursor,
            series: files,
        });
        let json = serde_json::to_string_pretty(&settings).unwrap_or_default();
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, depth::csv(&series)).map_err(|e| e.to_string())?;
        std::fs::write(path.with_extension("json"), json + "\n").map_err(|e| e.to_string())
    }
}

/// Per layer a column: the mean lit, ±1 SE dim; series side by side.
fn plot(series: &[(String, Vec<Bin>)]) -> impl IntoElement {
    let n = series.iter().map(|(_, b)| b.len()).max().unwrap_or(0);
    let s = series.len().max(1);
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for (_, bins) in series {
        for b in bins.iter().filter(|b| b.n > 0) {
            lo = lo.min(b.mean - b.se);
            hi = hi.max(b.mean + b.se);
        }
    }
    if hi - lo < 1e-9 {
        lo -= 1.0;
        hi += 1.0;
    }
    let row = |y: f64| {
        (((hi - y) / (hi - lo)) * (ROWS - 1) as f64)
            .round()
            .clamp(0.0, (ROWS - 1) as f64) as usize
    };
    let cols = n * (s + 1) - 1;
    let mut f = DotField::new(cols.max(1), ROWS);
    // A faint baseline at zero when zero is in range.
    if lo < 0.0 && hi > 0.0 {
        let r0 = row(0.0);
        for col in 0..f.cols {
            f.ink[r0 * f.cols + col] = Ink::Faint(0.25);
        }
    }
    for (k, (_, bins)) in series.iter().enumerate() {
        let lit = if k == 0 {
            Ink::Paper(1.0)
        } else {
            Ink::Data(SERIES[(k - 1) % SERIES.len()])
        };
        let dim = if k == 0 {
            Ink::Paper(0.35)
        } else {
            Ink::Tint(SERIES[(k - 1) % SERIES.len()], 0.4)
        };
        for (b, bin) in bins.iter().enumerate().filter(|(_, b)| b.n > 0) {
            let col = b * (s + 1) + k;
            let (top, mid, bottom) = (
                row(bin.mean + bin.se),
                row(bin.mean),
                row(bin.mean - bin.se),
            );
            for r in top..=bottom {
                f.ink[r * f.cols + col] = dim;
            }
            f.ink[mid * f.cols + col] = lit;
        }
    }
    // About 290 px across the card: many layers × series get smaller dots.
    let pitch = (290.0 / f.cols.max(1) as f32).min(26.0);
    let dot = (pitch * 0.62).clamp(2.0, 5.0);
    ui::probe(div(), ui::Probe::Region, "depth-plot")
        .child(ui::field(f).dot(dot).gaps(pitch - dot, 3.0))
}

/// The voxels per layer, as a range.
fn n_line(series: &[(String, Vec<Bin>)]) -> String {
    let ns: Vec<usize> = series
        .first()
        .map(|(_, b)| b.iter().map(|b| b.n).collect())
        .unwrap_or_default();
    let lo = ns.iter().min().copied().unwrap_or(0);
    let hi = ns.iter().max().copied().unwrap_or(0);
    if lo == hi {
        format!("n {lo}")
    } else {
        format!("n {lo}–{hi}")
    }
}
