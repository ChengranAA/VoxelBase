//! ⌘K command palette, pinned options, and the folding inspector.

use super::*;
use vb_app::commands::{self, Cmd, ShellCmd};
use vb_app::quick::QuickAction;

/// The open palette.
pub(crate) struct Palette {
    pub query: String,
    pub sel: usize,
}

/// Tool-card options and where they show for a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opt {
    Size,
    Scope,
    Label,
    Range,
    Protect,
    LabelOps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Vis {
    Shown,
    /// Under "more options".
    More,
    Hidden,
}

/// Which options a tool uses (the design's tool × option matrix).
pub(crate) fn vis(tool: Tool, erase: bool, opt: Opt) -> Vis {
    use Opt::*;
    use Vis::*;
    if opt == LabelOps {
        return More;
    }
    let paint = matches!(tool, Tool::Paint(_));
    if erase && paint {
        return match opt {
            Size | Scope => Shown,
            Label => Hidden,
            _ => More,
        };
    }
    match (tool, opt) {
        (Tool::Navigate, Label) => More,
        (Tool::Navigate, _) => Hidden,
        (Tool::Paint(BrushKind::Sphere), Size | Scope | Label) => Shown,
        (Tool::Paint(BrushKind::Sphere), _) => More,
        (Tool::Paint(BrushKind::Adaptive), Protect) => More,
        (Tool::Paint(BrushKind::Adaptive), _) => Shown,
        (Tool::Paint(BrushKind::Geodesic), Scope) => Hidden,
        (Tool::Paint(BrushKind::Geodesic), Protect) => More,
        (Tool::Paint(BrushKind::Geodesic), _) => Shown,
        (Tool::Grow | Tool::Shrink, Range) => More,
        (Tool::Grow | Tool::Shrink, _) => Shown,
        (Tool::Fill, Size) => Hidden,
        (Tool::Fill, _) => Shown,
        (Tool::Lasso, Size | Scope) => Hidden,
        (Tool::Lasso, Range) => More,
        (Tool::Lasso, _) => Shown,
    }
}

pub(crate) fn pins_path() -> std::path::PathBuf {
    vb_app::config::path("pins.json")
}

/// The pinned commands' codes (`pins.json`; before JSON, `pins.txt` with
/// one per line). None yet: keep-others is pinned.
pub(crate) fn load_pins() -> Vec<Cmd> {
    let legacy = |t: &str| -> Vec<String> { t.lines().map(|l| l.trim().to_string()).collect() };
    match vb_app::config::load(&pins_path(), legacy) {
        Some(codes) => codes
            .iter()
            .filter_map(|c| Cmd::parse(c))
            .filter(|c| c.pinnable())
            .collect(),
        None => vec![Cmd::Quick(QuickAction::ToggleKeepOthers)],
    }
}

/// Toggle the intensity range, starting around the value at the crosshair.
pub(crate) fn toggle_intensity(v: &mut Viewer) {
    let (lo, hi) = v.window;
    let step = ((hi - lo) / 40.0).max(1e-6);
    v.edit.intensity = match v.edit.intensity {
        Some(_) => None,
        None => {
            let x = v
                .cursor_voxel()
                .map_or((lo + hi) / 2.0, |c| v.image.value(c));
            Some((x - 4.0 * step, x + 4.0 * step))
        }
    };
}

impl VoxelBase {
    /// Whether a command is a mode that is on now.
    pub(crate) fn cmd_on(&self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Quick(a) => a.is_on(&self.viewer),
            Cmd::Shell(ShellCmd::ToggleIntensity) => self.viewer.edit.intensity.is_some(),
            Cmd::Shell(ShellCmd::ToggleFiles) => self.nav.open,
            Cmd::Shell(ShellCmd::SegShow(show)) => self.has_labels() && self.seg_show() == show,
            Cmd::Shell(ShellCmd::Coverage) => self.coverage_laid(),
            Cmd::Shell(ShellCmd::Statistic) => self.statistic_laid(),
            Cmd::Shell(ShellCmd::InstaCorr) => self.corr.is_some(),
            Cmd::Shell(ShellCmd::Draw3d(d)) => self.viewer.draw_3d() == d,
            Cmd::Shell(ShellCmd::Subjects) => self.viewer.subjects_shown().is_some(),
            Cmd::Shell(ShellCmd::Cut3d(k)) => self.viewer.cut_3d() == k,
            _ => false,
        }
    }

    /// Carry out any command.
    pub(crate) fn run_cmd(&mut self, cmd: Cmd, cx: &mut Context<Self>) {
        let v = &mut self.viewer;
        match cmd {
            Cmd::Quick(a) => return self.run_quick(a, cx),
            Cmd::Shell(s) => match s {
                ShellCmd::Save => return self.save_pressed(cx),
                ShellCmd::SaveAll => {
                    self.save_all(cx);
                    return;
                }
                ShellCmd::SaveAs => return self.save_name_begin(cx),
                ShellCmd::OpenFile => return self.open_file_prompt(cx),
                ShellCmd::OpenFolder => return self.open_folder(cx),
                ShellCmd::AddFolder => return self.add_folder(cx),
                ShellCmd::UnloadFolder => {
                    if let Some(root) = self.nav.ws.as_ref().map(|w| w.root.clone()) {
                        return self.unload_folder(root, cx);
                    }
                }
                ShellCmd::LayoutQuad => return self.set_arrangement(vb_app::Arrangement::Quad, cx),
                ShellCmd::LayoutMain => return self.set_arrangement(vb_app::Arrangement::Main, cx),
                ShellCmd::LayoutSingle => {
                    return self.set_arrangement(vb_app::Arrangement::Single, cx);
                }
                ShellCmd::LayoutMontage => {
                    return self.set_arrangement(vb_app::Arrangement::Montage, cx);
                }
                ShellCmd::LayoutPair => return self.set_arrangement(vb_app::Arrangement::Pair, cx),
                ShellCmd::ToggleStrip => v.strip = !v.strip,
                ShellCmd::MontageWider => v.montage_step = (v.montage_step + 1).min(20),
                ShellCmd::MontageCloser => v.montage_step = v.montage_step.saturating_sub(1).max(1),
                ShellCmd::NextSubject => return self.switch_subject(1, true, cx),
                ShellCmd::PrevSubject => return self.switch_subject(-1, true, cx),
                ShellCmd::NextSubjectUnderlay => return self.switch_subject(1, false, cx),
                ShellCmd::ExportNifti => {
                    match self.current_entry() {
                        Some(i) => self.start_export(i, vb_app::export::Format::Gzip, cx),
                        None => {
                            let t = self.tr(
                                "导出需要从文件夹打开的文件",
                                "Export needs a file opened from a folder",
                            );
                            self.show_toast(t.into(), false, cx);
                        }
                    }
                    return;
                }
                ShellCmd::PrevImage => return self.step_image(-1, cx),
                ShellCmd::NextImage => return self.step_image(1, cx),
                ShellCmd::ToggleFiles => {
                    self.toggle_navigator();
                }
                ShellCmd::ToggleIntensity => toggle_intensity(v),
                ShellCmd::CycleColoring => {
                    let next = v.surface_coloring().next();
                    v.set_surface_coloring(next);
                }
                ShellCmd::ToggleDetail => {
                    let full = v.surface.full_detail();
                    v.surface.set_full_detail(!full);
                }
                ShellCmd::CycleSurfaceLabels => {
                    let ids: Vec<u16> = v.label_table().iter().map(|(id, _)| id).collect();
                    v.surface.cycle_labels(&ids);
                }
                ShellCmd::ResetSurface => v.surface.reset_camera(),
                ShellCmd::Draw3d(d) => v.set_draw_3d(d),
                ShellCmd::Cut3d(k) => v.set_cut_3d(k),
                ShellCmd::Level3dAuto => v.levels_auto_3d(),
                ShellCmd::LookFrom(side) => {
                    let reduced = self.motion.reduced;
                    self.viewer.look_from(side, reduced);
                }
                ShellCmd::Light3dReset => v.solo_mut().light = Default::default(),
                ShellCmd::Subjects => {
                    if self.viewer.subjects.as_ref().is_some_and(|s| !s.side.is_empty()) {
                        return self.subjects_show(cx);
                    }
                    if let Some(i) = self.current_entry() {
                        return self.subjects_side_by_side(i, cx);
                    }
                }
                ShellCmd::SubjectsClose => return self.subjects_close(cx),
                ShellCmd::ImageUnder => return self.open_file_prompt(cx),
                ShellCmd::MergeBlob => {
                    v.merge_label_at_cursor(true);
                }
                ShellCmd::ReplaceAll => {
                    v.merge_label_at_cursor(false);
                }
                ShellCmd::ImportTable => return self.import_label_table(cx),
                ShellCmd::ExportTable => return self.export_label_table(cx),
                ShellCmd::CycleColormap => {
                    v.colormap = match v.colormap {
                        Colormap::Gray => Colormap::Hot,
                        Colormap::Hot => Colormap::Gray,
                        Colormap::Rgb => Colormap::Rgb,
                    }
                }
                ShellCmd::ToggleLayerMethod => {
                    let mut p = v.layer_params;
                    p.method = match p.method {
                        Method::Equivolume => Method::Equidistant,
                        Method::Equidistant => Method::Equivolume,
                    };
                    v.set_layer_params(p);
                }
                ShellCmd::ToggleVoxelGrid => v.voxel_grid = !v.voxel_grid,
                ShellCmd::SegShow(show) => return self.set_seg_show(show, cx),
                ShellCmd::Coverage => return self.toggle_coverage(cx),
                ShellCmd::Statistic => return self.toggle_statistic(cx),
                ShellCmd::InstaCorr => return self.toggle_corr(cx),
                ShellCmd::InstaCorrRun => return self.next_corr_run(cx),
                ShellCmd::Pointer => return self.pointer_toggle(None, cx),
                ShellCmd::CopyRegion => return self.copy_region(cx),
                ShellCmd::ExportMesh(format) => return self.export_mesh(format, cx),
                ShellCmd::ExportVdb => return self.export_vdb(cx),
                ShellCmd::ShapesSide3d => {
                    // Only with FreeSurfer surfaces of more than one shape,
                    // as in the 3D title's ⋯.
                    if v.sources_3d().has(vb_app::source3d::Source::Fs) && v.surface_stops().len() > 1 {
                        let on = v.shapes_side_3d();
                        v.set_shapes_side_3d(!on);
                    }
                }
                ShellCmd::Level3dAdd => {
                    v.add_level_3d();
                }
                ShellCmd::Flip3d => v.flip_3d(),
                ShellCmd::RoiFromRegion | ShellCmd::RoiFromCluster => {
                    let r = if matches!(cmd, Cmd::Shell(ShellCmd::RoiFromRegion)) {
                        v.roi_from_region()
                    } else {
                        v.roi_from_cluster()
                    };
                    let (text, ok) = match r {
                        Ok(name) => (format!("{} · {name}", self.tr("新 ROI", "New ROI")), true),
                        Err(e) => (e, false),
                    };
                    self.show_toast(text, ok, cx);
                    return self.changed(cx);
                }
                ShellCmd::ToggleCompute => return self.toggle_compute(cx),
                ShellCmd::ImportCommand => return self.compute_import_from_palette(cx),
                ShellCmd::ZoomIn => v.zoom_by(1.25),
                ShellCmd::ZoomOut => v.zoom_by(0.8),
                ShellCmd::About => {
                    let en = vb_app::i18n::english();
                    let backend = match self.backend.slots() {
                        Some(n) if en => format!("GPU · {n} bricks"),
                        Some(n) => format!("GPU · {n} 块"),
                        None => vb_app::i18n::tr("CPU 渲染", "CPU rendering").to_string(),
                    };
                    let (undo, redo) = (v.seg.undo_depth(), v.seg.redo_depth());
                    let version = env!("CARGO_PKG_VERSION");
                    let text = if en {
                        format!("VoxelBase {version} · {backend} · undo {undo} · redo {redo}")
                    } else {
                        format!("VoxelBase {version} · {backend} · 撤销 {undo} · 重做 {redo}")
                    };
                    return self.show_toast(text, true, cx);
                }
                ShellCmd::Gestures => {
                    return self.show_toast(
                        self.tr(
                            "左键 十字线 / 绘制 · 中键或空格 快捷环 · ; 记录 · ⇧右键拖动 斜切 · ⌘滚轮 放大",
                            "Left click crosshair / draw · middle or Space ring · ; note · ⇧right drag tilt · ⌘wheel zoom",
                        )
                        .into(),
                        true,
                        cx,
                    );
                }
            },
        }
        self.changed(cx);
    }

    pub(crate) fn toggle_pin(&mut self, cmd: Cmd) {
        if !cmd.pinnable() {
            return;
        }
        if let Some(i) = self.pins.iter().position(|p| *p == cmd) {
            self.pins.remove(i);
        } else {
            self.pins.push(cmd);
        }
        let codes: Vec<String> = self.pins.iter().map(|c| c.code()).collect();
        let _ = vb_app::config::save(&pins_path(), &codes);
    }

    fn palette_hits(&self) -> Vec<usize> {
        match &self.palette {
            Some(p) => commands::search(&self.commands, &p.query)
                .into_iter()
                .filter(|&i| {
                    self.compute.settings.enabled
                        || !matches!(self.commands[i].cmd, commands::Cmd::Shell(s) if s.compute())
                })
                .collect(),
            None => Vec::new(),
        }
    }

    /// Keys while the palette is open. Returns true if consumed.
    pub(crate) fn palette_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.palette.is_none() {
            return false;
        }
        let hits = self.palette_hits();
        // Regions found by name come first (board Pointer 04 A).
        let regions = self.region_hits(&self.palette.as_ref().unwrap().query);
        let nr = regions.len();
        let p = self.palette.as_mut().unwrap();
        if e.keystroke.key == "enter" && p.sel < nr {
            let h = regions[p.sel].clone();
            self.palette = None;
            self.go_to_region(&h, e.keystroke.modifiers.shift, cx);
            return true;
        }
        match e.keystroke.key.as_str() {
            "escape" => self.palette = None,
            "up" => p.sel = p.sel.saturating_sub(1),
            "down" => p.sel = (p.sel + 1).min((nr + hits.len()).saturating_sub(1)),
            "backspace" => {
                if self.preedit.is_empty() {
                    p.query.pop();
                    p.sel = 0;
                }
            }
            "enter" => {
                if let Some(&i) = hits.get(p.sel - nr) {
                    let cmd = self.commands[i].cmd;
                    if e.keystroke.modifiers.alt {
                        self.toggle_pin(cmd);
                    } else {
                        self.palette = None;
                        self.perform_cmd(cmd, cx);
                    }
                }
            }
            _ if (e.keystroke.modifiers.control || e.keystroke.modifiers.platform)
                // ⌘K again closes.
                && e.keystroke.key == "k" =>
            {
                self.palette = None;
            }
            _ => {}
        }
        true
    }

    pub(crate) fn palette_overlay(
        &self,
        layout: &Layout,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = self.palette.as_ref()?;
        let s = self.scale as f32;
        let hits = self.palette_hits();
        let regions = self.region_hits(&p.query);
        let nr = regions.len();
        let w = 560.0f32;
        let cxm = (layout.width as f32 / s) / 2.0;
        let top = (layout.header.y + layout.header.h) as f32 / s + 40.0;
        // A window of rows around the selection.
        let rows = 9usize.saturating_sub(nr).max(3);
        let csel = p.sel.saturating_sub(nr);
        let start = csel
            .saturating_sub(rows - 1)
            .min(hits.len().saturating_sub(rows));
        let mut list = div().p(px(6.0)).flex().flex_col().gap(px(2.0));
        if nr > 0 {
            let group = |t: &'static str| {
                div()
                    .px(px(10.0))
                    .pt(px(4.0))
                    .child(ui::mono(t, 9.0).text_color(c(TEXT_4)))
            };
            list = list.child(group("REGIONS"));
            for (k, h) in regions.iter().enumerate() {
                let sel = k == p.sel;
                let fg = if sel { c(INK) } else { c(TEXT) };
                let sub = if sel { ca(INK, 0.6) } else { c(TEXT_4) };
                let r = vb_app::names::region(&h.name);
                let far = self.region_distances(h);
                let hit = h.clone();
                list = list.child(
                    ui::hit(SharedId(format!("region-hit-{k}")))
                        .h(px(34.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .when(sel, |d| d.bg(c(TEXT)))
                        .when(!sel, |d| d.hover(|s| s.bg(line(0.06))))
                        .text_color(fg)
                        .child(ui::mono(h.atlas.check.short.clone(), 9.0).w(px(56.0)).flex_none().text_color(sub))
                        .child(
                            ui::long_name(
                                format!("region-hit-name-{k}"),
                                r.core,
                                h.name.clone(),
                                13.0,
                                if sel { c(TEXT) } else { c(ui::FROSTED) },
                            ),
                        )
                        .child(ui::mono(far, 9.0).flex_none().text_color(sub))
                        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                            this.palette = None;
                            let _ = window;
                            this.go_to_region(&hit, e.modifiers().shift, cx);
                        })),
                );
            }
            if !hits.is_empty() {
                list = list.child(group("COMMANDS"));
            }
        }
        for (k, &i) in hits.iter().enumerate().skip(start).take(rows) {
            let cm = self.commands[i];
            let sel = k + nr == p.sel;
            let on = self.cmd_on(cm.cmd);
            let pinned = self.pins.contains(&cm.cmd);
            // What the files do not allow says what it needs.
            let needs = match cm.cmd {
                Cmd::Shell(c) => self.cmd_needs(c),
                _ => None,
            };
            let fg = if sel {
                c(INK)
            } else if needs.is_some() {
                c(TEXT_3)
            } else {
                c(TEXT)
            };
            let sub = if sel { ca(INK, 0.6) } else { c(TEXT_4) };
            list = list.child(
                ui::hit(SharedId(format!("cmd-{i}")))
                    .h(px(38.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .when(sel, |d| d.bg(c(TEXT)))
                    .when(!sel, |d| d.hover(|s| s.bg(line(0.06))))
                    .text_color(fg)
                    .child(ui::mono(cm.group, 9.0).w(px(56.0)).text_color(sub))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .child(self.tr(cm.name, cm.english)),
                    )
                    .child(div().flex_1())
                    .children(needs.map(|n| ui::prose(n).text_size(px(11.0)).text_color(sub)))
                    .when(pinned, |d| d.child(ui::mono("pinned", 9.0).text_color(sub)))
                    .when(on, |d| {
                        d.child(ui::dot(if sel { c(INK) } else { c(TEXT) }, 6.0))
                    })
                    .when(!cm.key.is_empty(), |d| {
                        d.child(
                            div()
                                .min_w(px(22.0))
                                .px(px(5.0))
                                .py(px(1.0))
                                .flex()
                                .justify_center()
                                .rounded(px(3.0))
                                .border_1()
                                .border_color(if sel { ca(INK, 0.3) } else { line(0.16) })
                                .font_family(ui::MONO)
                                .text_size(px(10.0))
                                .child(cm.key),
                        )
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.palette = None;
                        this.perform_cmd(cm.cmd, cx);
                    })),
            );
        }
        if hits.is_empty() && nr == 0 {
            list = list.child(
                div()
                    .p(px(10.0))
                    .text_size(px(12.0))
                    .text_color(c(TEXT_3))
                    .child(self.tr("没有匹配的操作", "No matching commands.")),
            );
        }
        let hint = |k: &'static str, what: &'static str| {
            div()
                .flex()
                .gap(px(5.0))
                .child(ui::mono(k, 10.0).text_color(c(TEXT)))
                .child(ui::mono(what, 10.0).text_color(c(TEXT_4)))
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .id("palette-scrim")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.palette = None;
                        cx.notify();
                    }),
                )
                .child(
                    ui::probe(div(), ui::Probe::Float, "palette")
                        .id("palette")
                        .absolute()
                        .left(px(cxm - w / 2.0))
                        .top(px(top))
                        .w(px(w))
                        .rounded(px(8.0))
                        .bg(c(ui::FROSTED))
                        .border_1()
                        .border_color(line(0.14))
                        .shadow(vec![gpui::BoxShadow {
                            color: gpui::hsla(0.0, 0.0, 0.0, 0.55),
                            offset: gpui::point(px(0.0), px(24.0)),
                            blur_radius: px(60.0),
                            spread_radius: px(0.0),
                            inset: false,
                        }])
                        .overflow_hidden()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .h(px(52.0))
                                .px(px(14.0))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .border_b_1()
                                .border_color(line(0.08))
                                .child(ui::mono("⌘k", 10.0).text_color(c(TEXT_4)))
                                .child(div().flex_1().text_size(px(15.0)).child(
                                    if p.query.is_empty() && self.preedit.is_empty() {
                                        div().text_color(c(TEXT_4)).child(self.tr(
                                            "▏搜索操作…  强度 · 厚度 · 下一张",
                                            "▏Search commands…  intensity · thickness · next image",
                                        ))
                                    } else {
                                        div()
                                            .text_color(c(TEXT))
                                            .child(self.with_caret(&p.query))
                                    },
                                ))
                                .child(ui::mono("esc", 10.0).text_color(c(TEXT_4))),
                        )
                        .child(list)
                        .child(
                            div()
                                .px(px(14.0))
                                .py(px(10.0))
                                .flex()
                                .gap(px(16.0))
                                .border_t_1()
                                .border_color(line(0.08))
                                .child(hint("↵", "run"))
                                .when(nr > 0, |d| d.child(hint("⇧↵", "other side")))
                                .child(hint("⌥↵", "pin to tool card"))
                                .child(hint("↑↓", "choose")),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Pinned options as chips (inverted when on).
    pub(crate) fn pinned_chips(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.pins.is_empty() {
            return None;
        }
        let mut row = div().flex().flex_wrap().gap(px(6.0));
        for &cmd in &self.pins {
            let on = self.cmd_on(cmd);
            let name = match cmd {
                Cmd::Shell(ShellCmd::ToggleIntensity) => match self.viewer.edit.intensity {
                    Some((a, b)) => format!("intensity {a:.0}–{b:.0}"),
                    None => "intensity".into(),
                },
                Cmd::Quick(QuickAction::ToggleKeepOthers) => "protect K".into(),
                Cmd::Quick(QuickAction::ToggleErase) => "erase E".into(),
                Cmd::Quick(QuickAction::ToggleThreeD) => "3D D".into(),
                _ => cmd.code(),
            };
            row = row.child(
                ui::hit(SharedId(format!("pin-{}", cmd.code())))
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .when(on, |d| d.bg(c(TEXT)).text_color(c(INK)))
                    .when(!on, |d| {
                        d.border_1()
                            .border_color(line(0.14))
                            .text_color(c(TEXT))
                            .hover(|s| s.bg(line(0.06)))
                    })
                    .child(ui::mono(name, 10.0))
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.perform_cmd(cmd, cx)),
                    ),
            );
        }
        Some(row)
    }

    /// An open inspector page: its card, with the header as the close
    /// target (click the title to fold it back to the page dots).
    pub(crate) fn page(&self, n: u8, card: Div, cx: &mut Context<Self>) -> AnyElement {
        self.page_with(n, card, None, cx)
    }

    /// A page whose head holds a control of its own (`right`): drawn over
    /// the fold strip at the head's right end, so a click on it is not
    /// also a click that folds the page.
    pub(crate) fn page_with(
        &self,
        n: u8,
        card: Div,
        right: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        card.child(
            ui::hit(SharedId(format!("fold-{n}")))
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(42.0))
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.open_section = 0;
                    cx.notify();
                })),
        )
        .children(right.map(|r| {
            div()
                .absolute()
                .top(px(7.0))
                .right(px(14.0))
                .occlude()
                .child(r)
        }))
        .into_any_element()
    }
}
