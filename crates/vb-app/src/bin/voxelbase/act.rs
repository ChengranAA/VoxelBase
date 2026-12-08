//! The shell side of the command table (board Ctl 02′ G1): every
//! operation, from a button, a key, ⌘K or `voxelbase ctl`, is carried out
//! here, in `perform`. The `match` has no wildcard, so a new verb in `vb_app::ctl` does
//! not build until it has an arm; verbs not wired up yet answer
//! `NotYet` by name, and moving one off that list is the work of the
//! three batches in HANDOFF.

use super::*;
use vb_app::commands::{self, Cmd, ShellCmd};
use vb_app::ctl::{Action, CtlError, Reply, Verb};
use vb_app::quick::QuickAction;

type Done = Result<Reply, CtlError>;

impl VoxelBase {
    /// An action from the window: a refusal shows as a toast.
    pub(crate) fn perform_ui(&mut self, a: Action, cx: &mut Context<Self>) {
        if let Err(e) = self.perform(a, cx) {
            let zh = self.lang_zh();
            self.show_toast(e.text(zh), false, cx);
        }
    }

    /// A ⌘K command, through the table.
    pub(crate) fn perform_cmd(&mut self, cmd: Cmd, cx: &mut Context<Self>) {
        self.perform_ui(Action::cmd(cmd), cx);
    }

    /// No flat map by that name: say which there are.
    fn no_flat(&self, name: &str) -> CtlError {
        let have: Vec<String> = self.viewer.flat_groups().into_iter().map(|g| g.0).collect();
        CtlError::failed(
            format!("没有叫 {name} 的展平图（叠上的：{}）", have.join(", ")),
            format!("No flat map named {name} (laid on: {})", have.join(", ")),
        )
    }

    pub(crate) fn lang_zh(&self) -> bool {
        matches!(self.preferences.language, workspace_menu::Language::Chinese)
    }

    /// Carry out one action. A 3D one draws the 3D view again: many of
    /// them change only what it shows, and the shell redraws it only when
    /// told (the 3D view in the main pane stayed on the old picture after
    /// `3d source seg`).
    pub(crate) fn perform(&mut self, a: Action, cx: &mut Context<Self>) -> Done {
        let three_d = a.verb.spec().pattern.starts_with("3d ");
        let done = self.perform_verb(a, cx);
        if three_d && done.is_ok() {
            self.surface_dirty = true;
            cx.notify();
        }
        done
    }

    fn perform_verb(&mut self, a: Action, cx: &mut Context<Self>) -> Done {
        let zh = self.lang_zh();
        match a.verb {
            // ---- session
            Verb::Help => help(&a, zh).map(Reply::text),
            // ---- input (tests): events for the window, sent between ticks
            Verb::InputMove | Verb::InputClick | Verb::InputDown | Verb::InputUp | Verb::InputWheel => {
                let position = gpui::point(px(a.num::<f32>(0)?), px(a.num::<f32>(1)?));
                let modifiers = super::ctl_ui::input_mods(&a);
                let button = if a.flag("--right") { gpui::MouseButton::Right } else { gpui::MouseButton::Left };
                let mv = |pressed| gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent { position, pressed_button: pressed, modifiers });
                let down = |n| gpui::PlatformInput::MouseDown(gpui::MouseDownEvent { button, position, modifiers, click_count: n, first_mouse: false });
                let up = |n| gpui::PlatformInput::MouseUp(gpui::MouseUpEvent { button, position, modifiers, click_count: n });
                let events = match a.verb {
                    Verb::InputMove => vec![mv(a.flag("--held").then_some(button))],
                    Verb::InputDown => vec![mv(None), down(1)],
                    // A drag ends where the pointer is, button still held.
                    Verb::InputUp => vec![mv(Some(button)), up(1)],
                    Verb::InputWheel => {
                        let n: f32 = a.num(2)?;
                        vec![mv(None), gpui::PlatformInput::Scroll(gpui::ScrollEvent { position, delta: gpui::ScrollDelta::Lines(gpui::point(0.0, n)), modifiers, ..Default::default() })]
                    }
                    _ if a.flag("--double") => vec![mv(None), down(1), up(1), down(2), up(2)],
                    _ => vec![mv(None), down(1), up(1)],
                };
                let Some(s) = self.ctl.as_mut() else {
                    return Err(CtlError::failed("命令行控制没开", "Command-line control is off"));
                };
                s.inputs.extend(events.into_iter().map(super::ctl_ui::InputOp::Event));
                Ok(Reply::none())
            }
            Verb::InputKey | Verb::InputType | Verb::WindowSize => {
                let op = match a.verb {
                    Verb::InputKey => super::ctl_ui::InputOp::Key(super::ctl_ui::keystroke(a.arg(0)?)?),
                    Verb::InputType => super::ctl_ui::InputOp::Type(a.rest().join(" ")),
                    _ => super::ctl_ui::InputOp::Size(a.num(0)?, a.num(1)?),
                };
                let Some(s) = self.ctl.as_mut() else {
                    return Err(CtlError::failed("命令行控制没开", "Command-line control is off"));
                };
                s.inputs.push(op);
                Ok(Reply::none())
            }
            Verb::Version => Ok(Reply::text(format!(
                "VoxelBase {}",
                env!("CARGO_PKG_VERSION")
            ))),
            Verb::Commands => {
                let group = a.value("--group").map(str::to_lowercase);
                let mut out = String::new();
                for c in commands::all() {
                    if group.as_ref().is_some_and(|g| c.group.to_lowercase() != *g) {
                        continue;
                    }
                    let name = if zh { c.name } else { c.english };
                    out.push_str(&format!("{:<24} {:<8} {}\n", c.cmd.code(), c.group, name));
                }
                Ok(Reply::text(out))
            }
            Verb::Do => {
                let code = a.arg(0)?;
                let cmd = Cmd::parse(code).ok_or_else(|| {
                    CtlError::Usage(a.verb, format!("no ⌘K command with code {code} (see: commands)"))
                })?;
                self.run_cmd(cmd, cx);
                Ok(Reply::none())
            }

            // ---- open and files
            Verb::Image => self.run(
                Cmd::Shell(if a.arg(0)? == "next" { ShellCmd::NextImage } else { ShellCmd::PrevImage }),
                cx,
            ),
            Verb::Subject => {
                let delta = if a.arg(0)? == "next" { 1 } else { -1 };
                self.switch_subject(delta, !a.flag("--underlay-only"), cx);
                Ok(Reply::none())
            }

            // ---- slices
            Verb::ViewReset => self.run(Cmd::Quick(QuickAction::ResetView), cx),
            Verb::Layout => {
                use vb_app::Arrangement as A;
                let to = match a.arg(0)? {
                    "single" => A::Single,
                    "quad" => A::Quad,
                    "main" => A::Main,
                    "montage" => A::Montage,
                    _ => A::Pair,
                };
                self.set_arrangement(to, cx);
                Ok(Reply::none())
            }
            Verb::MontageStep => {
                let n: i64 = a.num(0)?;
                self.viewer.montage_step = n.clamp(1, 20) as _;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Strip => {
                self.viewer.strip = a.arg(0)? == "on";
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Grid => {
                self.viewer.voxel_grid = a.arg(0)? == "on";
                cx.notify();
                Ok(Reply::none())
            }
            Verb::ObliqueReset => self.run(Cmd::Quick(QuickAction::ResetTilt), cx),
            Verb::Colormap => {
                self.viewer.colormap = if a.arg(0)? == "hot" { Colormap::Hot } else { Colormap::Gray };
                cx.notify();
                Ok(Reply::none())
            }

            // ---- readout
            Verb::Copy => {
                if self.copy_readout(cx) {
                    Ok(Reply::none())
                } else {
                    Err(CtlError::failed("没有可复制的读数", "No readout to copy"))
                }
            }

            // ---- segmentation
            Verb::SegShow => {
                use vb_app::laid::SegShow as S;
                let show = match a.arg(0)? {
                    "filled" => S::Fill,
                    "outline" => S::Outline,
                    _ => S::Off,
                };
                self.run(Cmd::Shell(ShellCmd::SegShow(show)), cx)
            }
            Verb::Tool => {
                use vb_app::{BrushKind as B, Tool as T};
                let tool = match a.arg(0)? {
                    "navigate" => T::Navigate,
                    "brush" => T::Paint(B::Sphere),
                    "adaptive" => T::Paint(B::Adaptive),
                    "geodesic" => T::Paint(B::Geodesic),
                    "grow" => T::Grow,
                    "shrink" => T::Shrink,
                    "fill" => T::Fill,
                    _ => T::Lasso,
                };
                self.run(Cmd::Quick(QuickAction::Tool(tool)), cx)
            }
            Verb::Erase => self.set_quick(QuickAction::ToggleErase, a.arg(0)? == "on", cx),
            Verb::BrushDim => self.set_quick(QuickAction::ToggleThreeD, a.arg(0)? == "3d", cx),
            Verb::Protect => self.set_quick(QuickAction::ToggleKeepOthers, a.arg(0)? == "on", cx),
            Verb::Interpolate => self.run(Cmd::Quick(QuickAction::Interpolate), cx),
            Verb::ReplaceAll => self.run(Cmd::Shell(ShellCmd::ReplaceAll), cx),
            Verb::Undo => self.run(Cmd::Quick(QuickAction::Undo), cx),
            Verb::Redo => self.run(Cmd::Quick(QuickAction::Redo), cx),

            // ---- save and export
            Verb::Save => self.run(Cmd::Shell(ShellCmd::Save), cx),
            Verb::SaveAll => self.run(Cmd::Shell(ShellCmd::SaveAll), cx),
            Verb::ExportNifti => self.run(Cmd::Shell(ShellCmd::ExportNifti), cx),
            Verb::ExportMesh => {
                use vb_app::mesh_export::MeshFormat as F;
                let f = match a.arg(0)? {
                    "glb" => F::Glb,
                    "obj" => F::Obj,
                    _ => F::Stl,
                };
                self.run(Cmd::Shell(ShellCmd::ExportMesh(f)), cx)
            }
            Verb::ExportVdb => self.run(Cmd::Shell(ShellCmd::ExportVdb), cx),

            // ---- 3D
            Verb::D3From => {
                use vb_app::solo3d::Side as S;
                let side = match a.arg(0)? {
                    "right" => S::R,
                    "left" => S::L,
                    "front" => S::A,
                    "back" => S::P,
                    "above" => S::S,
                    _ => S::I,
                };
                self.run(Cmd::Shell(ShellCmd::LookFrom(side)), cx)
            }
            Verb::D3Draw => {
                use vb_app::volume3d::Draw as D;
                let d = match a.arg(0)? {
                    "iso" => D::Surface,
                    "mip" => D::Mip,
                    _ => D::Glass,
                };
                self.run(Cmd::Shell(ShellCmd::Draw3d(d)), cx)
            }
            Verb::D3LevelAuto => self.run(Cmd::Shell(ShellCmd::Level3dAuto), cx),
            Verb::D3Flip => self.run(Cmd::Shell(ShellCmd::Flip3d), cx),
            Verb::D3LightReset => self.run(Cmd::Shell(ShellCmd::Light3dReset), cx),
            Verb::D3Topology => self.run(Cmd::Quick(QuickAction::TopologyCheck), cx),
            Verb::RoiFromRegion => self.run(Cmd::Shell(ShellCmd::RoiFromRegion), cx),

            // ---- 4D, compare, atlas
            Verb::Coverage => self.set_shell(ShellCmd::Coverage, a.arg(0)? == "on", cx),
            Verb::InstaOff => self.set_shell(ShellCmd::InstaCorr, false, cx),
            Verb::InstaRunNext => {
                if self.corr.is_none() {
                    return Err(CtlError::failed("InstaCorr 没开（insta seed X Y Z）", "InstaCorr is off (insta seed X Y Z)"));
                }
                if self.fourd.is_some() {
                    return Err(CtlError::failed("打开的是一个 4D：InstaCorr 只用这一个 run（换 run 用 open）", "One 4D is open: InstaCorr uses this run only (open another run to switch)"));
                }
                if self.corr_runs().len() < 2 {
                    return Err(CtlError::failed("这个被试只有一个 run", "This subject has only one run"));
                }
                self.run(Cmd::Shell(ShellCmd::InstaCorrRun), cx)
            }
            Verb::CompareSubjects => {
                if a.opt(0).is_some() {
                    return Err(CtlError::NotYet(a.verb));
                }
                self.set_shell(ShellCmd::Subjects, true, cx)
            }
            Verb::CompareOff => self.run(Cmd::Shell(ShellCmd::SubjectsClose), cx),
            Verb::RegionCopyToSeg => self.run(Cmd::Shell(ShellCmd::CopyRegion), cx),

            // Streams and files: `voxelbase ctl` handles these itself.
            Verb::Wait | Verb::Watch | Verb::Run | Verb::Shot => Err(CtlError::Usage(a.verb, "only from voxelbase ctl".into())),

            // ---- batch ①: session, open, look, read
            Verb::Status => {
                // The space is read once per file and lazily: read it now.
                self.image_space();
                Ok(self.ctl_status())
            }
            Verb::Open => {
                let path = a.path(0)?;
                if !path.exists() {
                    return Err(CtlError::failed(format!("没有这个文件：{}", path.display()), format!("No such file: {}", path.display())));
                }
                // Layers to lay on once it is in (BUG-32).
                let mut extra: Vec<PathBuf> = a.values("--overlay").into_iter().map(|f| a.resolve(f)).collect();
                extra.extend(a.value("--mesh").map(|f| a.resolve(f)));
                if let Some(f) = extra.iter().find(|f| !f.exists()) {
                    return Err(CtlError::failed(format!("没有这个文件：{}", f.display()), format!("No such file: {}", f.display())));
                }
                let seg = a.value("--labels").map(|l| nav::SegChoice::File(a.resolve(l)));
                // The same image with unsaved edits: they are not dropped
                // for another segmentation behind the user's back.
                if self.unsaved() && self.image_path.as_deref() == Some(path.as_path()) {
                    if seg.is_some() {
                        return Err(CtlError::failed(
                            "这张影像的分割有改动没存：先 save（或 undo 掉），再换分割",
                            "This image's segmentation has unsaved edits: save (or undo) them before switching segmentation",
                        ));
                    }
                    return Ok(Reply { text: self.tr("已经开着，改动还在", "Already open; the edits are kept").into(), json: None });
                }
                self.nav.layers_after_open = (!extra.is_empty()).then(|| (path.clone(), extra));
                self.open_path_with(&path, seg, cx);
                Ok(Reply::none())
            }
            Verb::Files => {
                let filter = a.value("--filter").map(str::to_lowercase);
                let Some(ws) = self.nav.ws.as_ref() else {
                    return Err(CtlError::failed("没有打开文件夹", "No folder is open"));
                };
                let mut lines = Vec::new();
                let mut list = Vec::new();
                for e in &ws.images {
                    let p = e.path.display().to_string();
                    if filter.as_ref().is_some_and(|f| !p.to_lowercase().contains(f.as_str())) {
                        continue;
                    }
                    lines.push(p.clone());
                    list.push(serde_json::json!({ "path": p }));
                }
                Ok(Reply { text: lines.join("\n"), json: Some(serde_json::json!({ "files": list })) })
            }
            Verb::Crosshair => {
                let p = [a.num::<f64>(0)?, a.num::<f64>(1)?, a.num::<f64>(2)?];
                let w = if a.flag("--voxel") { self.viewer.image.affine().apply(p) } else { p };
                self.viewer.cursor = w;
                self.changed(cx);
                Ok(self.ctl_where())
            }
            Verb::Step => {
                let d = [a.num::<i64>(0)?, a.num::<i64>(1)?, a.num::<i64>(2)?];
                self.ctl_move_voxel(|v| [0, 1, 2].map(|i| v[i] + d[i]))?;
                self.changed(cx);
                Ok(self.ctl_where())
            }
            Verb::Slice | Verb::SliceGo => {
                let plane = self.ctl_plane(a.value("--pane"))?;
                let a_ = self.ctl_axis(plane);
                let k: i64 = a.num(0)?;
                let go = a.verb == Verb::SliceGo;
                self.ctl_move_voxel(|mut v| {
                    v[a_] = if go { k - 1 } else { v[a_] + k };
                    v
                })?;
                self.changed(cx);
                Ok(self.ctl_where())
            }
            Verb::Zoom => {
                let f: f64 = a.num(0)?;
                if f.is_nan() || f <= 0.0 {
                    return Err(CtlError::Usage(a.verb, "zoom must be above 0".into()));
                }
                let by = f / self.viewer.zoom;
                self.viewer.zoom_by(by);
                self.dirty = true;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::PaneMain => {
                // As dragging a view into the large frame: that view is the
                // main one (in SINGLE the one shown), 3D turned on for it.
                use vb_app::MainView as M;
                use vb_render::Plane as P;
                let next = match a.arg(0)? {
                    "ax" => M::Slice(P::Axial),
                    "cor" => M::Slice(P::Coronal),
                    "sag" => M::Slice(P::Sagittal),
                    _ => {
                        if !self.viewer.surface.shown {
                            self.set_quick(QuickAction::ToggleSurface, true, cx)?;
                        }
                        M::Surface
                    }
                };
                if let Some(p) = next.plane() {
                    self.viewer.active_plane = p;
                }
                self.prev_main = Some(self.main_view);
                self.main_view = next;
                self.dirty = true;
                self.surface_dirty = true;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::PairLink => {
                self.viewer.link_pair(a.arg(0)? == "on");
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Value => {
                let at = match a.num_opt::<f64>(0)? {
                    Some(x) => Some([x, a.num(1)?, a.num(2)?]),
                    None => None,
                };
                let keep = self.viewer.cursor;
                if let Some(p) = at {
                    self.viewer.cursor = p;
                }
                let r = self.ctl_value();
                self.viewer.cursor = keep;
                Ok(r)
            }
            Verb::Window | Verb::WindowAuto if a.value("--layer").is_some() => {
                // A layer's window is its colour range (LAYERS card).
                use vb_app::overlays::Range;
                let n: usize = a.value("--layer").unwrap_or("").parse().map_err(|_| CtlError::Usage(a.verb, "--layer takes a number".into()))?;
                let m = self.viewer.overlays.len();
                if n == 0 || n > m {
                    return Err(CtlError::failed(format!("没有第 {n} 层（共 {m} 层）"), format!("No layer {n} (there are {m})")));
                }
                let l = self.viewer.overlays[n - 1].cutter_mut();
                let mut look = l.look();
                look.range = if a.verb == Verb::Window { Range::Fixed(a.num(0)?, a.num(1)?) } else { Range::Auto };
                l.set_look(&look);
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::Window => {
                let (lo, hi) = (a.num::<f32>(0)?, a.num::<f32>(1)?);
                self.viewer.set_window_of(false, (lo, hi));
                cx.notify();
                Ok(Reply::none())
            }
            Verb::WindowAuto => {
                self.viewer.auto_window_of(false);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Unsaved => Ok(Reply {
                text: if self.unsaved() { "yes".into() } else { "no".into() },
                json: Some(serde_json::json!({ "unsaved": self.unsaved() })),
            }),
            Verb::D3OnOff => self.set_quick(QuickAction::ToggleSurface, a.arg(0)? == "on", cx),

            // ---- layers
            Verb::LayerList => {
                let r = self.ctl_status();
                let layers = r.json.as_ref().and_then(|j| j.get("layers")).cloned();
                let text = r.text.lines().filter(|l| l.starts_with("layer ")).collect::<Vec<_>>().join("\n");
                Ok(Reply { text, json: layers.map(|l| serde_json::json!({ "layers": l })) })
            }
            Verb::LayerAdd => {
                let path = a.path(0)?;
                if !path.exists() {
                    return Err(CtlError::failed(format!("没有这个文件：{}", path.display()), format!("No such file: {}", path.display())));
                }
                if self.add_layer_file(&path, super::layers_ui::layer_class(&path), cx) {
                    Ok(Reply::none())
                } else {
                    Err(CtlError::failed("没能叠上（看 App 里的提示）", "Could not lay it on (see the app's message)"))
                }
            }
            Verb::LayerRemove => {
                let k = self.ctl_layer(&a, 0)?;
                self.remove_layer(k, cx);
                Ok(Reply::none())
            }
            Verb::LayerShowHide => {
                let show = a.arg(0)? == "show";
                if a.arg(1)? == "all" {
                    for l in &mut self.viewer.overlays {
                        l.visible = show;
                    }
                } else {
                    let k = self.ctl_layer(&a, 1)?;
                    self.viewer.overlays[k].visible = show;
                }
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::LayerCurrent => {
                let k = self.ctl_layer(&a, 0)?;
                self.viewer.current_overlay = k;
                self.changed(cx);
                Ok(Reply::none())
            }
            // ---- segmentation
            Verb::Labels => {
                let v = &self.viewer;
                // With each label its volume, as the table promises: the
                // number a researcher reports (hippocampus, lesion load).
                // Labels in the image but not in the table come too.
                let counts: std::collections::HashMap<u16, u64> = vb_app::cortex::counts(&v.labels()).into_iter().collect();
                let mut ids: Vec<u16> = v.label_table().iter().map(|(id, _)| id).collect();
                for id in counts.keys() {
                    if !ids.contains(id) {
                        ids.push(*id);
                    }
                }
                ids.sort_unstable();
                let s = v.image.spacing();
                let cc = s[0] * s[1] * s[2];
                let mut text = vec![format!("{:>5}  {:>9}  {:>11}  name", "id", "voxels", "mm3")];
                let mut list = Vec::new();
                for id in ids {
                    let name = v.label_name(id);
                    let n = counts.get(&id).copied().unwrap_or(0);
                    let mm3 = n as f64 * cc;
                    text.push(format!("{id:>5}  {n:>9}  {mm3:>11.1}  {name}"));
                    list.push(serde_json::json!({ "id": id, "name": name, "voxels": n, "mm3": mm3 }));
                }
                Ok(Reply { text: text.join("\n"), json: Some(serde_json::json!({ "labels": list, "voxel_mm3": cc })) })
            }
            Verb::LabelSet => {
                self.viewer.edit.label = a.num(0)?;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::BrushSize => {
                let r: f64 = a.num(0)?;
                if r.is_nan() || r <= 0.0 {
                    return Err(CtlError::Usage(a.verb, "radius must be above 0".into()));
                }
                self.viewer.edit.radius_mm = r;
                cx.notify();
                Ok(Reply::none())
            }

            // ---- settings
            Verb::Lang => {
                let mut p = self.preferences;
                p.language = if a.arg(0)? == "zh" { workspace_menu::Language::Chinese } else { workspace_menu::Language::English };
                self.apply_preferences(p, cx);
                Ok(Reply::none())
            }
            Verb::Motion => {
                let mut p = self.preferences;
                p.motion = match a.arg(0)? {
                    "off" => workspace_menu::MotionLevel::Off,
                    "light" => workspace_menu::MotionLevel::Reduced,
                    _ => workspace_menu::MotionLevel::Full,
                };
                self.apply_preferences(p, cx);
                Ok(Reply::none())
            }

            // ---- batch ②: files, layers, segmentation, 3D
            Verb::FolderRescan => {
                self.rescan();
                cx.notify();
                Ok(Reply::none())
            }
            Verb::FolderAdd => {
                let dir = a.path(0)?;
                if !dir.is_dir() {
                    return Err(CtlError::failed(format!("不是文件夹：{}", dir.display()), format!("Not a folder: {}", dir.display())));
                }
                self.join_folders(vec![dir], cx);
                Ok(Reply::none())
            }
            Verb::FolderUnload => {
                let root = match a.opt(0) {
                    Some(p) => a.resolve(p),
                    None => self
                        .nav
                        .ws
                        .as_ref()
                        .map(|w| w.root.clone())
                        .ok_or_else(|| CtlError::failed("没有打开文件夹", "No folder is open"))?,
                };
                self.unload_folder(root, cx);
                Ok(Reply::none())
            }
            Verb::Recent => {
                // Opens write the list to disk; the Start page reads it back.
                self.recents = Self::recent_entries();
                let mut text = Vec::new();
                let mut list = Vec::new();
                for (i, r) in self.recents.iter().enumerate() {
                    text.push(format!("{:>3}  {:<6} {}", i + 1, r.kind, r.path.display()));
                    list.push(serde_json::json!({ "n": i + 1, "kind": r.kind, "name": r.name, "path": r.path }));
                }
                Ok(Reply { text: text.join("\n"), json: Some(serde_json::json!({ "recent": list })) })
            }
            Verb::RecentForget => {
                self.recents = Self::recent_entries();
                let n: usize = a.num(0)?;
                if n == 0 || n > self.recents.len() {
                    return Err(CtlError::failed(format!("最近里没有第 {n} 个"), format!("No recent entry {n}")));
                }
                self.drop_recent(n - 1, a.flag("--folder"), cx);
                Ok(Reply::none())
            }
            Verb::BlockDup => {
                if self.duplicate_block(cx) {
                    Ok(Reply::none())
                } else {
                    Err(CtlError::failed("现在没有能复制的块", "No block to duplicate now"))
                }
            }
            Verb::Browse => {
                if a.arg(0)? == "keep" {
                    self.keep_browse(cx);
                } else {
                    self.browse_off(cx);
                }
                Ok(Reply::none())
            }
            Verb::FilesSelect => {
                for f in a.rest() {
                    self.pick_toggle(&a.resolve(f));
                }
                cx.notify();
                Ok(Reply::none())
            }
            Verb::FilesSelectAll => {
                self.pick_all();
                cx.notify();
                Ok(Reply::none())
            }
            Verb::FilesPlace => {
                self.pick_place(a.value("--to").is_some(), cx);
                Ok(Reply::none())
            }
            Verb::SegChoose => {
                let w = a.arg(0)?;
                let choice = if w == "none" { nav::SegChoice::Empty } else { nav::SegChoice::File(a.resolve(w)) };
                self.use_labels(choice);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Home => {
                self.return_to_start(cx);
                Ok(Reply::none())
            }

            Verb::LayerMove | Verb::LayerMoveTo => {
                let k = self.ctl_layer(&a, 0)?;
                let n = self.viewer.overlays.len();
                let to = if a.verb == Verb::LayerMoveTo {
                    let t: usize = a.num(1)?;
                    if t < 1 || t > n {
                        return Err(CtlError::failed(format!("没有第 {t} 个位置（共 {n} 层）"), format!("No place {t} (there are {n} layers)")));
                    }
                    t - 1
                } else if a.arg(1)? == "up" {
                    k.saturating_sub(1)
                } else {
                    (k + 1).min(n - 1)
                };
                let v = &mut self.viewer;
                let l = v.overlays.remove(k);
                v.overlays.insert(to, l);
                if v.current_overlay == k {
                    v.current_overlay = to;
                }
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::LayerFrame => {
                let k = self.ctl_layer(&a, 0)?;
                let t: usize = a.num(1)?;
                self.viewer.overlays[k]
                    .set_frame(t.saturating_sub(1))
                    .map_err(|e| CtlError::failed(e.clone(), e))?;
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::LayerTakeUnder => {
                self.take_image_away(cx);
                Ok(Reply::none())
            }
            Verb::LayerSetThreshold => {
                let k = self.ctl_layer(&a, 0)?;
                let text = a.arg(1)?;
                let Some(typed) = vb_app::overlays::parse_threshold(text) else {
                    return Err(CtlError::Usage(a.verb, format!("not a threshold: {text} (write 3.1, \"p .001\" or \"q .05\": p or q first)")));
                };
                // As the field reads it: under BY P or Q a bare number
                // below 1 is a p or a q.
                let typed = {
                    use vb_app::overlays::{By, Typed};
                    match (typed, self.viewer.overlays.get(k).map(|l| l.cutter().by)) {
                        (Typed::Value(v), Some(By::P)) if v > 0.0 && v < 1.0 => Typed::P(v as f64),
                        (Typed::Value(v), Some(By::Q)) if v > 0.0 && v < 1.0 => Typed::Q(v as f64),
                        (t, _) => t,
                    }
                };
                if !self.viewer.overlays[k].cutter_mut().type_threshold(typed) {
                    return Err(CtlError::failed("这一层算不出这个 p / q", "This layer cannot turn that p / q into a threshold"));
                }
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::LayerSetBy
            | Verb::LayerSetRange
            | Verb::LayerSetRangeFixed
            | Verb::LayerSetEdge
            | Verb::LayerSetOutline
            | Verb::LayerSetMin
            | Verb::LayerSetGrid
            | Verb::LayerSetJoin
            | Verb::LayerSetMap => {
                use vb_app::overlays::{By, Range};
                let k = self.ctl_layer(&a, 0)?;
                let l = self.viewer.overlays[k].cutter_mut();
                let mut look = l.look();
                match a.verb {
                    Verb::LayerSetBy => {
                        look.by = match a.arg(1)? {
                            "p" => By::P,
                            "q" => By::Q,
                            _ => By::Stat,
                        }
                    }
                    Verb::LayerSetRange => look.range = if a.arg(1)? == "sym" { Range::Zero } else { Range::Auto },
                    Verb::LayerSetRangeFixed => look.range = Range::Fixed(a.num(1)?, a.num(2)?),
                    Verb::LayerSetEdge => look.edge = a.arg(1)?.to_string(),
                    Verb::LayerSetOutline => look.outline = a.arg(1)? == "on",
                    Verb::LayerSetMin => look.min = a.num(1)?,
                    Verb::LayerSetGrid => look.grid = a.arg(1)?.to_string(),
                    Verb::LayerSetJoin => {
                        look.join = match a.arg(1)? {
                            "6" => 6,
                            "18" => 18,
                            "26" => 0,
                            j => return Err(CtlError::Usage(a.verb, format!("6, 18 or 26, not {j}"))),
                        }
                    }
                    _ => {
                        let name = a.arg(1)?;
                        // A map of the user's is stored as my:NAME; `map list`
                        // shows it by its name.
                        let key = [name.to_string(), format!("my:{name}")].into_iter().find(|k| vb_render::OverlayMap::from_key(k).is_some());
                        let Some(key) = key else {
                            return Err(CtlError::failed(format!("没有这个色带：{name}"), format!("No such colour map: {name}")));
                        };
                        look.map = key;
                        look.reverse = a.flag("--reverse");
                        if let Some(b) = a.value("--bands") {
                            look.bands = b.parse().map_err(|_| CtlError::Usage(a.verb, format!("not a number: {b}")))?;
                        }
                        if let Some(o) = a.value("--opacity") {
                            look.opacity = Some(o.parse().map_err(|_| CtlError::Usage(a.verb, format!("not a number: {o}")))?);
                        }
                    }
                }
                l.set_look(&look);
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::LayerSetSign => {
                use vb_render::Sign as S;
                let k = self.ctl_layer(&a, 0)?;
                self.viewer.overlays[k].cutter_mut().style.sign = match a.arg(1)? {
                    "+" => S::Positive,
                    "−" | "-" => S::Negative,
                    _ => S::Both,
                };
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::Clusters | Verb::ClustersGoto | Verb::ClustersExport => {
                let k = match (a.verb, a.opt(0)) {
                    (Verb::Clusters, Some(_)) => self.ctl_layer(&a, 0)?,
                    _ => self.viewer.current_overlay,
                };
                let Some(l) = self.viewer.overlays.get(k) else {
                    return Err(CtlError::failed("没有图层", "No layers"));
                };
                let cl = l.cutter().clusters();
                if a.verb == Verb::ClustersGoto {
                    let i: usize = a.num(0)?;
                    let Some(c) = i.checked_sub(1).and_then(|i| cl.get(i)) else {
                        return Err(CtlError::failed(format!("没有第 {i} 个团（共 {} 个）", cl.len()), format!("No cluster {i} (there are {})", cl.len())));
                    };
                    self.viewer.cursor = c.at;
                    self.changed(cx);
                    return Ok(self.ctl_where());
                }
                // mm³ beside voxels and the rule under the table: what a
                // table from another tool needs to be compared with this.
                let s = l.volume.spacing();
                let cc = s[0] * s[1] * s[2];
                let threshold = l.cutter().style.threshold;
                // Which neighbours join (board ClusterJoin): 6, 18 or 26.
                let join = l.cutter().join;
                let (join_zh, join_en) = match join {
                    6 => (self.tr("面", "faces"), "faces"),
                    18 => (self.tr("面和边", "faces and edges"), "faces and edges"),
                    _ => (self.tr("面、边和角", "faces, edges and corners"), "faces, edges and corners"),
                };
                // The label at each peak when a segmentation or atlas is
                // open: where a cluster is, in the words a table reports.
                // Not for a map held in another space (its peaks are not
                // places on this image).
                let named = self.has_labels() && !l.held;
                let peak_label = |at: [f64; 3]| -> Option<String> {
                    let v = &self.viewer;
                    let id = v.voxel_at(at).map(|x| v.labels().label(x)).filter(|&id| id != 0)?;
                    Some(v.label_name(id))
                };
                let labels: Vec<Option<String>> = cl.iter().map(|c| if named { peak_label(c.at) } else { None }).collect();
                let mut text = vec![format!("{:>3}  {:>8}  {:>9}  {:>8}  {:>7} {:>7} {:>7}{}", "#", "voxels", "mm3", "peak", "x", "y", "z", if named { "  label" } else { "" })];
                let mut list = Vec::new();
                for (i, c) in cl.iter().enumerate() {
                    let mm3 = c.voxels as f64 * cc;
                    let at_label = labels[i].clone();
                    text.push(format!(
                        "{:>3}  {:>8}  {:>9.0}  {:>8.2}  {:>7.1} {:>7.1} {:>7.1}{}",
                        i + 1,
                        c.voxels,
                        mm3,
                        c.peak,
                        c.at[0],
                        c.at[1],
                        c.at[2],
                        // A peak on no label says so, as the readouts do.
                        if named { format!("  {}", at_label.as_deref().unwrap_or("—")) } else { String::new() }
                    ));
                    list.push(serde_json::json!({ "n": i + 1, "voxels": c.voxels, "mm3": mm3, "peak": c.peak, "at": c.at, "area": c.area, "hemi": c.hemi, "label": at_label }));
                }
                if a.verb == Verb::ClustersExport {
                    // A table a paper or pandas reads as it is; what it
                    // was cut at goes in a JSON beside it (as BIDS does).
                    let path = a.path(0)?;
                    let na = |x: Option<String>| x.unwrap_or_else(|| "n/a".into());
                    let mut rows = vec!["cluster\tvoxels\tmm3\tpeak\tx\ty\tz\themi\tarea_mm2\tpeak_label".to_string()];
                    for (i, c) in cl.iter().enumerate() {
                        rows.push(format!(
                            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                            i + 1,
                            c.voxels,
                            c.voxels as f64 * cc,
                            c.peak,
                            c.at[0],
                            c.at[1],
                            c.at[2],
                            na(c.hemi.as_ref().map(|h| h.to_string())),
                            na(c.area.map(|x| x.to_string())),
                            na(labels[i].clone()),
                        ));
                    }
                    let fail = |e: std::io::Error| CtlError::failed(format!("写不了：{e}"), format!("Could not write: {e}"));
                    std::fs::write(&path, rows.join("\n") + "\n").map_err(fail)?;
                    let side = serde_json::json!({
                        "Source": l.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()),
                        "Statistic": super::ctl_ui::stat_word(l.cutter()),
                        // As typed, not the f32 printed as f64 (3.0999999…).
                        "Threshold": threshold.to_string().parse::<f64>().unwrap_or(threshold as f64),
                        "P": l.cutter().has_p().then(|| l.cutter().p()).flatten(),
                        "PEstimated": l.cutter().p_estimated(),
                        "Sign": format!("{:?}", l.cutter().style.sign),
                        "Connectivity": join,
                        "ConnectivityRule": format!("{} ({join} neighbours); positive and negative apart", join_en),
                        "VoxelVolumeMm3": cc,
                        "Coordinates": "world mm of the map's own affine (sform, else qform)",
                    });
                    let json = path.with_extension("json");
                    std::fs::write(&json, serde_json::to_string_pretty(&side).unwrap_or_default() + "\n").map_err(fail)?;
                    return Ok(Reply { text: path.display().to_string(), json: Some(serde_json::json!({ "path": path, "sidecar": json, "clusters": cl.len() })) });
                }
                text.push(
                    self.tr(
                        "阈值 |值| ≥ {t}，按{how}相连（{n} 邻接），正负分开；一个体素 {cc} mm³",
                        "threshold |value| ≥ {t}, joined by {how} ({n} neighbours), positive and negative apart; a voxel is {cc} mm³",
                    )
                    .replace("{how}", join_zh)
                    .replace("{n}", &join.to_string())
                    .replace("{t}", &threshold.to_string())
                    .replace("{cc}", &format!("{cc:.2}")),
                );
                Ok(Reply {
                    text: text.join("\n"),
                    json: Some(serde_json::json!({ "layer": k + 1, "threshold": threshold, "connectivity": join, "voxel_mm3": cc, "clusters": list })),
                })
            }
            Verb::BrushRange => {
                let (lo, hi) = (a.num::<f32>(0)?, a.num::<f32>(1)?);
                self.viewer.edit.intensity = Some((lo.min(hi), lo.max(hi)));
                cx.notify();
                Ok(Reply::none())
            }
            Verb::BrushRangeOff => {
                self.viewer.edit.intensity = None;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Merge => {
                self.viewer.cursor = self.ctl_point(&a, 0)?;
                self.run(Cmd::Shell(ShellCmd::MergeBlob), cx)
            }

            Verb::D3Source => {
                use vb_app::source3d::Source as S;
                let s = match a.arg(0)? {
                    "seg" => S::Seg,
                    "image" => S::Image,
                    "fs" => S::Fs,
                    _ => S::Mesh,
                };
                self.viewer.pick_source_3d(s, false);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3Camera | Verb::D3Turn | Verb::D3Target => {
                let c = &mut self.viewer.surface.camera;
                match a.verb {
                    Verb::D3Camera => {
                        c.yaw = a.num::<f64>(0)?.to_radians();
                        c.pitch = a.num::<f64>(1)?.to_radians();
                        if let Some(r) = a.num_opt::<f64>(2)? {
                            c.radius = r;
                        }
                    }
                    Verb::D3Turn => {
                        c.yaw += a.num::<f64>(0)?.to_radians();
                        c.pitch += a.num::<f64>(1)?.to_radians();
                    }
                    _ => c.target = [a.num(0)?, a.num(1)?, a.num(2)?],
                }
                let c = *c;
                cx.notify();
                Ok(Reply {
                    text: format!("yaw {:.1}  pitch {:.1}  dist {:.1}", c.yaw.to_degrees(), c.pitch.to_degrees(), c.radius),
                    json: Some(serde_json::json!({ "yaw": c.yaw.to_degrees(), "pitch": c.pitch.to_degrees(), "dist": c.radius, "target": c.target })),
                })
            }
            Verb::D3Reset => {
                let reduced = self.motion.reduced;
                self.viewer.home_3d(reduced);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3Cut => {
                use vb_app::volume3d::Cut as C;
                let k = match a.arg(0)? {
                    "off" => C::Off,
                    "corner" => C::Corner,
                    "half" => C::Half,
                    "plane" => C::Plane,
                    "sphere" => C::Sphere,
                    w => return Err(CtlError::failed(format!("这个切法还没有：{w}"), format!("No such cut yet: {w}"))),
                };
                self.viewer.set_cut_3d(k);
                if let Some(r) = a.value("--radius") {
                    let r: f64 = r.parse().map_err(|_| CtlError::Usage(a.verb, format!("not a number: {r}")))?;
                    self.viewer.set_sphere_radius_3d(r);
                }
                if let Some(keep) = a.value("--keep") {
                    self.viewer.set_sphere_inside_3d(keep == "in");
                }
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3PlaneTilt => {
                self.viewer.tilt_knife(a.num(0)?, a.num(1)?);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3PlaneDepth => {
                self.viewer.set_knife_depth(a.num(0)?);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3PlaneReset => {
                self.viewer.reset_knife();
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3Look => {
                use vb_app::look3d::Look as L;
                let l = match a.arg(0)? {
                    "shaded" => L::Shaded,
                    "line" => L::Line,
                    _ => L::Dots,
                };
                self.viewer.set_look_3d(l);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3LightSoftGloss => {
                let (soft, gloss) = (a.num::<f32>(0)?, a.num::<f32>(1)?);
                let light = &mut self.viewer.solo_mut().light;
                light.soft = soft.clamp(0.0, 1.0);
                light.gloss = gloss.clamp(0.0, 1.0);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3Opacity => {
                let o: f32 = a.num(0)?;
                let o = Some(o.clamp(0.0, 1.0));
                if let Some(f) = a.value("--file") {
                    self.viewer.set_mesh_opacity(f, o);
                } else if let Some(l) = a.value("--label") {
                    let l: u16 = l.parse().map_err(|_| CtlError::Usage(a.verb, format!("not a label: {l}")))?;
                    self.viewer.set_label_opacity(l, o);
                } else {
                    self.viewer.set_opacity_3d(o);
                }
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3Resolution | Verb::D3Detail => {
                let w = a.arg(0)?;
                let v = &mut self.viewer;
                let steps = v.detail_row_3d().map(|r| r.steps).unwrap_or_default();
                let factor = match (a.verb, w) {
                    (_, "auto") => None,
                    (_, "native" | "full") => Some(1),
                    (Verb::D3Resolution, "half") => Some(2),
                    _ => {
                        let mm: f64 = w.trim_end_matches("mm").parse().map_err(|_| CtlError::failed(format!("不认得的精度：{w}"), format!("Not a detail: {w}")))?;
                        steps
                            .iter()
                            .min_by(|x, y| (x.mm - mm).abs().total_cmp(&(y.mm - mm).abs()))
                            .map(|s| s.factor)
                    }
                };
                v.set_detail_3d(factor);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3LevelRemove | Verb::D3LevelOpacity => {
                let k: usize = a.num(0)?;
                if k == 0 {
                    return Err(CtlError::Usage(a.verb, "levels count from 1".into()));
                }
                let have = self.viewer.levels_3d().len();
                if k > have {
                    return Err(CtlError::failed(format!("没有第 {k} 个 LEVEL（共 {have} 个）"), format!("No LEVEL {k} (there are {have})")));
                }
                if a.verb == Verb::D3LevelRemove {
                    self.viewer.remove_level_3d(k - 1);
                } else {
                    self.viewer.set_level_opacity_3d(k - 1, a.num::<f32>(1)?.clamp(0.0, 1.0));
                }
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3Clean | Verb::D3CleanMin => {
                use vb_app::volume3d::Clean as C;
                let c = match (a.verb, a.opt(0)) {
                    (Verb::D3CleanMin, _) => C::Min(a.num(0)?),
                    (_, Some("largest")) => C::Largest,
                    _ => C::Off,
                };
                self.viewer.set_clean_3d(c);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3Fs => {
                // As a click on the SURFACE strip: glide there; the answer
                // waits for the glide (ctl_busy).
                use vb_app::morph::Stop as S;
                let w = a.arg(0)?;
                let k = match w {
                    "pial" => S::Pial,
                    "white" => S::White,
                    "infl" => S::Inflated,
                    "sphere" => S::Sphere,
                    _ => S::Flat,
                };
                if k == S::Flat && !self.viewer.surface_stops().contains(&k) {
                    return Err(CtlError::failed(
                        "没有叠上展平图（layer add 一张 patch，或 layer flat project）",
                        "No flat map laid on (layer add a patch, or layer flat project)",
                    ));
                }
                if !self.viewer.surface_stops().contains(&k) {
                    return Err(CtlError::failed(
                        format!("没有叠上 {w} 表面（layer shape {w}）"),
                        format!("No {w} surface laid on (layer shape {w})"),
                    ));
                }
                self.viewer.glide_surface(k, self.motion.reduced);
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::D3FsMorph => {
                let t: f32 = a.num(0)?;
                self.viewer.set_surface_at(t.clamp(0.0, 4.0));
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3FsColor => {
                use vb_app::source3d::FsColor as F;
                let k = match a.arg(0)? {
                    "curv" => F::Curv,
                    "thick" => F::Thick,
                    _ => F::Annot,
                };
                self.viewer.set_fs_color(k);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3Hemi => {
                use vb_app::source3d::Hemi as H;
                let h = match a.arg(0)? {
                    "lh" => H::Lh,
                    "rh" => H::Rh,
                    _ => H::Both,
                };
                self.viewer.set_hemi(h);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3Shapes => {
                self.viewer.set_shapes_side_3d(a.arg(0)? == "on");
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3TopologyNext => {
                if self.viewer.next_topology_issue() {
                    self.changed(cx);
                    Ok(self.ctl_where())
                } else {
                    Err(CtlError::failed("没有下一处", "No further issue"))
                }
            }
            Verb::D3TopologyClear => {
                self.viewer.clear_topology();
                cx.notify();
                Ok(Reply::none())
            }

            // ---- batch ③: 4D, notes, atlas, share, settings, compute
            Verb::Frame | Verb::FrameStep => {
                let Some(f) = self.fourd.as_ref() else {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                };
                let (now, n) = (f.frame, f.series.frames);
                let t = match (a.verb, a.opt(0)) {
                    (Verb::Frame, _) => {
                        let k = a.num::<usize>(0)?;
                        if k < 1 || k > n {
                            return Err(CtlError::Usage(a.verb, format!("frame must be 1–{n}")));
                        }
                        k - 1
                    }
                    (_, Some("next")) => (now + 1).min(n - 1),
                    _ => now.saturating_sub(1),
                };
                self.fourd_set_frame(t);
                cx.notify();
                Ok(Reply { text: format!("frame {} / {n}", t + 1), json: Some(serde_json::json!({ "frame": t + 1, "frames": n })) })
            }
            Verb::Play | Verb::Pause => {
                let Some(f) = self.fourd.as_ref() else {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                };
                if f.playing != (a.verb == Verb::Play) {
                    self.fourd_play(cx);
                }
                Ok(Reply::none())
            }
            Verb::Underlay => {
                use fourd::Show as S;
                if self.fourd.is_none() {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                }
                let s = match a.arg(0)? {
                    "frame" => S::Frame,
                    "mean" => S::Mean,
                    "tsnr" => S::Tsnr,
                    "sample-mean" => S::SampleMean,
                    _ => {
                        if self.fourd.as_ref().is_some_and(|f| f.sbref.is_none()) {
                            return Err(CtlError::failed("这个 run 旁边没有 _sbref", "This run has no _sbref beside it"));
                        }
                        S::Sbref
                    }
                };
                self.fourd_show(s);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Sample => {
                if self.fourd.is_none() {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                }
                let on = a.arg(0)? == "add";
                let n = self.fourd.as_ref().map_or(0, |f| f.series.frames);
                let mut frames = Vec::new();
                for w in a.rest() {
                    let t: usize = w.parse().map_err(|_| CtlError::Usage(a.verb, format!("not a frame: {w}")))?;
                    if t < 1 || t > n {
                        return Err(CtlError::Usage(a.verb, format!("frames are 1–{n}")));
                    }
                    frames.push(t - 1);
                }
                for t in frames {
                    self.fourd_toggle_sample(t, Some(on));
                }
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Drawer => {
                use drawer::Page as P;
                if a.arg(0)? == "insta" {
                    return self.set_shell(ShellCmd::InstaCorr, true, cx);
                }
                let page = match a.arg(0)? {
                    "grid" => Some(P::Grid),
                    "trace" => Some(P::Trace),
                    "carpet" => Some(P::Carpet),
                    _ => None,
                };
                self.set_drawer(page, cx);
                Ok(Reply::none())
            }
            Verb::InstaSeed => {
                let p = self.ctl_point(&a, 0)?;
                // A seed means InstaCorr: turn it on rather than drop the seed.
                if self.corr.is_none() {
                    self.set_shell(ShellCmd::InstaCorr, true, cx)?;
                }
                self.set_corr_seed(p, cx);
                Ok(Reply::none())
            }
            Verb::InstaRadius => {
                self.set_corr_radius(a.num(0)?, cx);
                Ok(Reply::none())
            }
            Verb::Notes => {
                let mut text = Vec::new();
                let mut list = Vec::new();
                for (i, (_, n)) in self.viewer.notes().iter().enumerate() {
                    text.push(format!(
                        "{:>3}  {}{}  @ {:.1} {:.1} {:.1}  — {}",
                        i + 1,
                        if n.resolved { "✓ " } else { "" },
                        n.text,
                        n.at[0],
                        n.at[1],
                        n.at[2],
                        n.author_name
                    ));
                    list.push(serde_json::json!({ "n": i + 1, "text": n.text, "at": n.at, "author": n.author_name, "to": n.to, "resolved": n.resolved }));
                }
                Ok(Reply { text: text.join("\n"), json: Some(serde_json::json!({ "notes": list })) })
            }
            Verb::NoteAdd => {
                let text = a.rest().join(" ");
                if self.viewer.add_note(&text).is_none() {
                    return Err(CtlError::failed("这里不能写记录", "Notes cannot be written here"));
                }
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::NoteGo | Verb::NoteResolve => {
                let k: usize = a.num(0)?;
                let notes = self.viewer.notes();
                let Some(id) = k.checked_sub(1).and_then(|i| notes.get(i)).map(|(id, _)| *id) else {
                    return Err(CtlError::failed(format!("没有第 {k} 条记录"), format!("No note {k}")));
                };
                if a.verb == Verb::NoteGo {
                    self.viewer.go_to_note(id);
                } else {
                    self.viewer.resolve_note(id, true);
                }
                self.changed(cx);
                Ok(if a.verb == Verb::NoteGo { self.ctl_where() } else { Reply::none() })
            }
            Verb::Region => {
                let at = match a.num_opt::<f64>(0)? {
                    Some(x) => Some([x, a.num(1)?, a.num(2)?]),
                    None => None,
                };
                let keep = self.viewer.cursor;
                if let Some(p) = at {
                    self.viewer.cursor = p;
                }
                let here = self.region_here().map(|(_, id, name)| (id, name));
                self.viewer.cursor = keep;
                Ok(match here {
                    Some((id, name)) => Reply { text: name.clone(), json: Some(serde_json::json!({ "id": id, "name": name })) },
                    None => Reply { text: "-".into(), json: Some(serde_json::json!({ "name": null })) },
                })
            }
            Verb::Pointer => {
                if self.pointer_shown() != (a.arg(0)? == "on") {
                    self.pointer_toggle(None, cx);
                }
                Ok(Reply::none())
            }
            Verb::ShareStop => {
                self.end_share(cx);
                Ok(Reply::none())
            }
            Verb::ShareSaveCopy => {
                self.save_their_copy(cx);
                Ok(Reply::none())
            }
            Verb::Conflict => match a.arg(0)? {
                "next" => self.run(Cmd::Quick(QuickAction::NextConflict), cx),
                _ => Err(CtlError::NotYet(a.verb)),
            },
            Verb::DeviceForget => {
                self.forget_device(a.arg(0)?.to_string(), cx);
                Ok(Reply::none())
            }
            Verb::ServerForget => {
                self.forget_server(a.arg(0)?.to_string(), cx);
                Ok(Reply::none())
            }
            Verb::RingList => {
                let codes: Vec<&str> = self.quick.slots.iter().map(|q| q.code()).collect();
                let text = codes.iter().enumerate().map(|(i, c)| format!("{:>2}  {c}", i + 1)).collect::<Vec<_>>().join("\n");
                Ok(Reply { text, json: Some(serde_json::json!({ "ring": codes })) })
            }
            Verb::Pin => {
                let code = a.arg(1)?;
                let cmd = Cmd::parse(code).ok_or_else(|| CtlError::Usage(a.verb, format!("no ⌘K command with code {code}")))?;
                if self.pins.contains(&cmd) != (a.arg(0)? == "add") {
                    self.toggle_pin(cmd);
                }
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Compute => {
                self.compute_set_enabled(a.arg(0)? == "on", cx);
                Ok(Reply::none())
            }
            Verb::ComputeOpen => {
                if !self.compute.settings.enabled {
                    return Err(CtlError::failed("计算单元没启用（compute on）", "The compute unit is off (compute on)"));
                }
                if self.compute.open != (a.arg(0)? == "open") {
                    self.toggle_compute(cx);
                }
                Ok(Reply::none())
            }
            Verb::ProcQc => self.ctl_proc_qc(a.opt(0)),
            Verb::ProcQcShow => {
                let sub = self.qc_subject(a.arg(0)?)?;
                let k: usize = a.num(1)?;
                let n = self.compute.qc[&sub].figures.len();
                if k == 0 || k > n {
                    return Err(CtlError::failed(format!("{sub} 只有 {n} 张图"), format!("{sub} has {n} figures")));
                }
                self.compute.figure = Some((sub.clone(), k - 1));
                let f = &self.compute.qc[&sub].figures[k - 1];
                let text = format!("{k} / {n}  {}  {}", f.title, f.path.display());
                cx.notify();
                Ok(Reply::text(text))
            }
            Verb::ProcQcClose => {
                self.compute.figure = None;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::ProcStop => {
                self.compute_stop();
                cx.notify();
                Ok(Reply::none())
            }
            Verb::ProcSave => {
                self.ctl_proc()?;
                self.compute_save_proc();
                cx.notify();
                Ok(Reply::none())
            }
            Verb::ProcRecipe => {
                self.ctl_proc()?;
                self.compute_set_recipe(Some(a.arg(0)?.to_string()));
                cx.notify();
                Ok(Reply::none())
            }
            Verb::ProcVersion => {
                self.ctl_proc()?;
                if a.arg(0)? == "file" {
                    self.compute_use_file_version(cx);
                } else {
                    self.compute_upgrade();
                }
                cx.notify();
                Ok(Reply::none())
            }
            Verb::ProcSubjects => {
                let check = self.ctl_dataset()?;
                if let Some(s) = a.rest().iter().find(|s| !check.subjects.iter().any(|t| t.name == **s)) {
                    return Err(CtlError::failed(format!("数据集里没有被试 {s}（data check）"), format!("No subject {s} in the dataset (data check)")));
                }
                for s in a.rest() {
                    self.compute_toggle_subject(s, false);
                }
                cx.notify();
                Ok(Reply::none())
            }
            Verb::ProcSet => {
                self.ctl_proc()?;
                let (key, raw) = (a.arg(0)?, a.arg(1)?);
                // A TOML value as typed; a bare word is a string.
                let value = format!("v = {raw}")
                    .parse::<toml::Table>()
                    .ok()
                    .and_then(|t| t.get("v").cloned())
                    .unwrap_or_else(|| toml::Value::String(raw.to_string()));
                self.compute_set(key, Some(value));
                cx.notify();
                Ok(Reply::none())
            }
            Verb::ToolsStop => {
                self.tools_stop();
                cx.notify();
                Ok(Reply::none())
            }
            Verb::ToolsRefresh => {
                self.tools_refresh();
                cx.notify();
                Ok(Reply::none())
            }

            // ---- painting and labels
            Verb::Stroke | Verb::Line | Verb::Fill | Verb::GrowShrink => {
                let nums = match a.verb {
                    Verb::Stroke => a.rest_nums()?,
                    _ => (0..if a.verb == Verb::Line { 6 } else { 3 })
                        .map(|i| a.num::<f64>(i + usize::from(a.verb == Verb::GrowShrink)).map(|x| x as f32))
                        .collect::<Result<Vec<f32>, _>>()?,
                };
                if nums.len() % 3 != 0 || nums.is_empty() {
                    return Err(CtlError::Usage(a.verb, "points come as X Y Z triples".into()));
                }
                let voxel = a.flag("--voxel");
                let affine = self.viewer.image.affine();
                let points: Vec<[f64; 3]> = nums
                    .chunks(3)
                    .map(|c| {
                        let p = [c[0] as f64, c[1] as f64, c[2] as f64];
                        if voxel { affine.apply(p) } else { p }
                    })
                    .collect();
                let plane = self.ctl_plane(a.value("--pane"))?;
                if self.viewer.read_only {
                    return Err(CtlError::failed("这里只能看，不能画", "This is view-only"));
                }
                if points.iter().all(|p| self.viewer.voxel_at(*p).is_none()) {
                    return Err(CtlError::failed("这些点都在影像外面", "Every point is outside the image"));
                }
                let keep = self.viewer.edit.tool;
                let (tool, times) = match a.verb {
                    Verb::Fill => (vb_app::Tool::Fill, 1),
                    Verb::GrowShrink => (
                        if a.arg(0)? == "grow" { vb_app::Tool::Grow } else { vb_app::Tool::Shrink },
                        a.value("--steps").map_or(Ok(1), |k| k.parse::<usize>()).map_err(|_| CtlError::Usage(a.verb, "--steps takes a number".into()))?,
                    ),
                    _ => (keep, 1),
                };
                if matches!(tool, vb_app::Tool::Navigate | vb_app::Tool::Lasso) {
                    return Err(CtlError::failed("先选一支笔（tool brush）", "Pick a pen first (tool brush)"));
                }
                self.viewer.edit.tool = tool;
                let mut changed = false;
                for _ in 0..times {
                    changed |= self.viewer.stroke_world(plane, &points).is_some();
                }
                self.viewer.edit.tool = keep;
                self.changed(cx);
                Ok(Reply {
                    text: if changed { String::new() } else { "nothing changed".into() },
                    json: Some(serde_json::json!({ "changed": changed })),
                })
            }
            Verb::Pick => {
                let p = self.ctl_point(&a, 0)?;
                let Some(l) = self.viewer.label_at(p) else {
                    return Err(CtlError::failed("那一点不在影像里", "That point is outside the image"));
                };
                self.viewer.edit.label = l;
                cx.notify();
                Ok(Reply { text: l.to_string(), json: Some(serde_json::json!({ "label": l })) })
            }
            Verb::SaveAs => {
                self.save_name_begin(cx);
                if self.save_ui.naming.is_none() {
                    return Err(CtlError::failed("现在没有能另存的", "Nothing to save under another name now"));
                }
                self.save_ui.naming = Some(a.arg(0)?.to_string());
                self.save_name_take(cx);
                // Refused (a file of that name, a bad name): the name field
                // stays open for typing in the window; from ctl it closes
                // again, or the next plain save would ask for a name.
                if self.save_ui.naming.take().is_some() {
                    self.save_ui.name_bad = false;
                    return Err(CtlError::failed("没有另存：已有同名的文件，或名字不能用", "Not saved: a file of that name exists, or the name cannot be used"));
                }
                Ok(Reply::none())
            }
            Verb::LabelNew => {
                let color = a.value("--color").map(|h| hex(a.verb, h)).transpose()?;
                let Some(id) = self.viewer.add_label(Some(a.arg(0)?)) else {
                    return Err(CtlError::failed("标签号用完了", "No free label id"));
                };
                if let Some(c) = color {
                    self.viewer.edit_label(id, |i| i.color = c);
                }
                self.changed(cx);
                Ok(Reply { text: id.to_string(), json: Some(serde_json::json!({ "label": id })) })
            }
            Verb::LabelRename | Verb::LabelColor => {
                let id: u16 = a.num(0)?;
                let ok = if a.verb == Verb::LabelRename {
                    let name = a.arg(1)?.to_string();
                    self.viewer.edit_label(id, |i| i.name = name)
                } else {
                    let c = hex(a.verb, a.arg(1)?)?;
                    self.viewer.edit_label(id, |i| i.color = c)
                };
                if !ok && id == 0 {
                    return Err(CtlError::failed("0 是背景，不能改", "0 is the background"));
                }
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::LabelRemove => {
                if !self.viewer.remove_label(a.num(0)?) {
                    return Err(CtlError::failed("表里没有这个标签", "No such label in the table"));
                }
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::SegLoad => {
                let seg = a.path(0)?;
                if !seg.exists() {
                    return Err(CtlError::failed(format!("没有这个文件：{}", seg.display()), format!("No such file: {}", seg.display())));
                }
                let Some(image) = self.image_path.clone() else {
                    return Err(CtlError::failed("先打开一张影像", "Open an image first"));
                };
                self.open_path_with(&image, Some(nav::SegChoice::File(seg)), cx);
                Ok(Reply::none())
            }

            // ---- atlases and regions
            Verb::AtlasList => {
                let shown: Vec<std::path::PathBuf> = self.regions.atlases.iter().map(|a| a.check.path.clone()).collect();
                let mut text = Vec::new();
                let mut list = Vec::new();
                for (i, c) in self.regions.checks.iter().enumerate() {
                    let on = shown.contains(&c.path);
                    let state = atlas_state(c.verdict);
                    let why = if c.verdict == vb_app::atlas::Verdict::Atlas { String::new() } else { format!("  ({})", atlas_unusable(c).text(zh)) };
                    text.push(format!("{:>3}  {}  {}  {}{why}", i + 1, if on { "●" } else { "○" }, c.short, c.path.display()));
                    list.push(serde_json::json!({ "n": i + 1, "name": c.short, "path": c.path, "in_use": on, "state": state }));
                }
                Ok(Reply { text: text.join("\n"), json: Some(serde_json::json!({ "atlases": list })) })
            }
            Verb::AtlasTakeOut | Verb::AtlasPutBack | Verb::AtlasAsSeg | Verb::AtlasMoveBefore => {
                let p = self.ctl_atlas(&a, 0)?;
                match a.verb {
                    Verb::AtlasTakeOut => self.atlas_take_out(&p, cx),
                    Verb::AtlasPutBack => {
                        // One that cannot be used says why, not nothing.
                        if let Some(c) = self.regions.checks.iter().find(|c| c.path == p)
                            && c.verdict != vb_app::atlas::Verdict::Atlas
                        {
                            return Err(atlas_unusable(c));
                        }
                        self.atlas_put_back(&p, cx)
                    }
                    Verb::AtlasAsSeg => self.open_atlas_as_seg(p, cx),
                    _ => {
                        let before = self.ctl_atlas(&a, 1)?;
                        // The order is the group's: both must be in it.
                        let group: Vec<std::path::PathBuf> = self.group_checks().into_iter().map(|c| c.path).collect();
                        if !group.contains(&p) || !group.contains(&before) {
                            return Err(CtlError::failed(
                                "排序只在用着的图谱之间（atlas list 里 ● 的）",
                                "Only atlases in use can be reordered (● in atlas list)",
                            ));
                        }
                        self.move_atlas(&p, &before, cx);
                    }
                }
                Ok(Reply::none())
            }
            Verb::RegionFind => {
                let q = a.rest().join(" ");
                let hits = self.region_hits(&q);
                if a.flag("--go") {
                    let Some(h) = hits.first() else {
                        return Err(CtlError::failed(format!("没找到：{q}"), format!("Not found: {q}")));
                    };
                    let h = h.clone();
                    self.go_to_region(&h, false, cx);
                    return Ok(self.ctl_where());
                }
                let text = hits.iter().map(|h| format!("{}  ({})", h.name, h.atlas.check.short)).collect::<Vec<_>>().join("\n");
                let list: Vec<serde_json::Value> = hits
                    .iter()
                    .map(|h| serde_json::json!({ "name": h.name, "atlas": h.atlas.check.short, "left": h.left, "right": h.right }))
                    .collect();
                Ok(Reply { text, json: Some(serde_json::json!({ "regions": list })) })
            }
            Verb::RegionThreshold => {
                let p: f32 = a.num(0)?;
                let p = if p > 1.0 { p / 100.0 } else { p };
                self.regions.settings.prob.min = p.clamp(0.0, 1.0);
                self.regions_settings_changed(false, cx);
                Ok(Reply::none())
            }

            // ---- sharing (reading only; letting people in needs a person)
            Verb::Members => {
                let mut text = Vec::new();
                let mut list = Vec::new();
                for (id, p) in &self.viewer.peers {
                    text.push(format!("{id:>4}  {}", p.name));
                    list.push(serde_json::json!({ "id": id, "name": p.name, "cursor": p.cursor }));
                }
                Ok(Reply { text: text.join("\n"), json: Some(serde_json::json!({ "members": list, "sharing": self.share.is_some(), "joined": self.joined })) })
            }
            Verb::Nearby => {
                let Some(n) = self.nearby.as_ref() else {
                    return Err(CtlError::failed("没在听附近的分享（协作要启用，起始页或 COLLAB 页开着）", "Not listening for shares nearby (collaboration on, start page or COLLAB tab open)"));
                };
                let shares = n.shares();
                let text = shares.iter().map(|s| format!("{}  {}", s.name, s.subject)).collect::<Vec<_>>().join("\n");
                let list: Vec<serde_json::Value> = shares.iter().map(|s| serde_json::json!({ "name": s.name, "subject": s.subject })).collect();
                Ok(Reply { text, json: Some(serde_json::json!({ "nearby": list })) })
            }
            Verb::NearbyOn => {
                if a.arg(0)? == "off" {
                    self.nearby = None;
                } else {
                    self.listen_nearby(cx);
                }
                cx.notify();
                Ok(Reply::none())
            }

            // ---- 4D readouts
            Verb::SampleList => {
                let Some(f) = self.fourd.as_ref() else {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                };
                let frames: Vec<usize> = f.sample.iter().enumerate().filter(|(_, on)| **on).map(|(i, _)| i + 1).collect();
                Ok(Reply {
                    text: frames.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(" "),
                    json: Some(serde_json::json!({ "samples": frames })),
                })
            }
            Verb::Course => {
                let Some(series) = self.fourd.as_ref().map(|f| f.series.clone()) else {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                };
                let p = match a.num_opt::<f64>(0)? {
                    Some(x) => [x, a.num(1)?, a.num(2)?],
                    None => self.viewer.cursor,
                };
                let Some(v) = self.viewer.voxel_at(p) else {
                    return Err(CtlError::failed("那一点不在影像里", "That point is outside the image"));
                };
                let course = series.time_course(v).map_err(|e| CtlError::failed(e.to_string(), e.to_string()))?;
                let n = course.len().max(1) as f64;
                let mean = course.iter().map(|&x| x as f64).sum::<f64>() / n;
                let sd = (course.iter().map(|&x| (x as f64 - mean).powi(2)).sum::<f64>() / n).sqrt();
                let tsnr = if sd > 0.0 { mean / sd } else { 0.0 };
                Ok(Reply {
                    text: format!(
                        "voxel {} {} {}  mean {mean:.2}  tsnr {tsnr:.1}\n{}",
                        v[0],
                        v[1],
                        v[2],
                        course.iter().map(|x| format!("{x}")).collect::<Vec<_>>().join(" ")
                    ),
                    json: Some(serde_json::json!({ "voxel": v, "mean": mean, "tsnr": tsnr, "course": course })),
                })
            }
            Verb::InstaClean => {
                let on = a.arg(0)? == "on";
                self.set_corr_clean(vb_app::corr::Clean { global: on, bandpass: on, motion: on }, cx);
                Ok(Reply::none())
            }
            Verb::InstaCleanOne => {
                let Some(c) = self.corr.as_ref() else {
                    return Err(CtlError::failed("InstaCorr 没开（insta seed）", "InstaCorr is off (insta seed)"));
                };
                let mut clean = c.clean;
                let on = a.arg(1)? == "on";
                match a.arg(0)? {
                    "gs" => clean.global = on,
                    "band" => clean.bandpass = on,
                    _ => {
                        if on && c.motion.is_empty() {
                            return Err(CtlError::failed("这个 run 没有运动参数", "This run has no motion parameters"));
                        }
                        clean.motion = on;
                    }
                }
                self.set_corr_clean(clean, cx);
                Ok(Reply::none())
            }

            // ---- 3D labels and levels
            Verb::D3Hide | Verb::D3Show => {
                let l: u16 = a.num(0)?;
                let hidden = self.viewer.surface.hidden_3d().contains(&l);
                if hidden == (a.verb == Verb::D3Show) {
                    self.viewer.surface.toggle_3d(l);
                }
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3Labels => {
                if a.arg(0)? == "one" {
                    // As the key x: the current label alone.
                    let l = self.viewer.edit.label;
                    self.viewer.surface.set_labels(vb_app::LabelSet::Only(vec![l]));
                    cx.notify();
                    return Ok(Reply::none());
                }
                self.viewer.surface.all_labels_3d();
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3LevelAdd => {
                let Some(i) = self.viewer.add_level_3d_value(a.num(0)?) else {
                    return Err(CtlError::failed("加不了：IMAGE 来源没开，或 LEVEL 已经满了", "Cannot add: IMAGE source off, or the LEVELs are full"));
                };
                cx.notify();
                Ok(Reply { text: format!("level {}", i + 1), json: Some(serde_json::json!({ "level": i + 1 })) })
            }
            Verb::D3LevelOnOff => {
                let k: usize = a.num(0)?;
                let levels = self.viewer.levels_3d();
                let Some(l) = k.checked_sub(1).and_then(|i| levels.get(i)) else {
                    return Err(CtlError::failed(format!("没有第 {k} 层 LEVEL"), format!("No LEVEL {k}")));
                };
                if l.shown != (a.arg(1)? == "on") {
                    self.viewer.toggle_level_3d(k - 1);
                }
                cx.notify();
                Ok(Reply::none())
            }

            // ---- quitting, subjects, blocks
            Verb::Quit => {
                if !self.may_close(cx) {
                    return Err(CtlError::failed("有没存的改动：App 里在问", "Unsaved edits: the app is asking"));
                }
                // After the answer has gone out.
                cx.spawn(async move |_: gpui::WeakEntity<VoxelBase>, cx| {
                    cx.background_executor().timer(Duration::from_millis(300)).await;
                    cx.update(|cx| cx.quit());
                })
                .detach();
                Ok(Reply::none())
            }
            Verb::Subjects => {
                let list = self.nav.ws.as_ref().map(|ws| ws.subjects()).unwrap_or_default();
                Ok(Reply { text: list.join("\n"), json: Some(serde_json::json!({ "subjects": list })) })
            }
            Verb::BlockKeep => {
                if self.browse_path().is_none() {
                    return Err(CtlError::failed("现在没有可留下的预览", "No preview to keep now"));
                }
                self.keep_browse(cx);
                Ok(Reply::none())
            }
            Verb::BlockList => {
                let Some(s) = &self.viewer.subjects else {
                    return Ok(Reply { text: String::new(), json: Some(serde_json::json!({ "blocks": [] })) });
                };
                let mut text = Vec::new();
                let mut list = Vec::new();
                for (i, c) in s.cells.iter().enumerate() {
                    let on = s.at == Some(c.id);
                    text.push(format!("{:>3}  {}  {}  {}", i + 1, if on { "●" } else { "○" }, c.name, c.path.display()));
                    list.push(serde_json::json!({ "n": i + 1, "name": c.name, "path": c.path, "focus": on, "kept": c.kept }));
                }
                Ok(Reply { text: text.join("\n"), json: Some(serde_json::json!({ "blocks": list })) })
            }
            Verb::BlockGo | Verb::BlockClose | Verb::BlockRename => {
                let n: usize = a.num(0)?;
                let id = self
                    .viewer
                    .subjects
                    .as_ref()
                    .and_then(|s| n.checked_sub(1).and_then(|i| s.cells.get(i)))
                    .map(|c| c.id)
                    .ok_or_else(|| CtlError::failed(format!("没有第 {n} 块（block list）"), format!("No block {n} (block list)")))?;
                match a.verb {
                    Verb::BlockGo => self.open_block(id, cx),
                    Verb::BlockClose => self.desk_take_off(n - 1, cx),
                    _ => {
                        let name = a.arg(1)?.to_string();
                        if let Some(c) = self.viewer.subjects.as_mut().and_then(|s| s.cells.get_mut(n - 1)) {
                            c.name = name;
                        }
                        self.subjects_changed(cx);
                    }
                }
                Ok(Reply::none())
            }

            // ---- the file
            Verb::FileKind => {
                let Some(path) = self.image_path.clone() else {
                    return Err(CtlError::failed("先打开一张影像", "Open an image first"));
                };
                let as_labels = self.labels_path.as_deref() == Some(path.as_path());
                match a.arg(0)? {
                    "image" => {
                        if self.viewer.colormap == Colormap::Rgb {
                            self.viewer.colormap = Colormap::Gray;
                        }
                        if as_labels {
                            self.use_labels(nav::SegChoice::Empty);
                        }
                    }
                    "labels" => {
                        if self.viewer.colormap == Colormap::Rgb {
                            self.viewer.colormap = Colormap::Gray;
                        }
                        self.use_labels(nav::SegChoice::File(path));
                    }
                    _ => {
                        if as_labels {
                            self.use_labels(nav::SegChoice::Empty);
                        }
                        self.viewer.colormap = Colormap::Rgb;
                    }
                }
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::Page => {
                let w = a.arg(0)?.to_lowercase();
                if w == "close" {
                    self.open_section = 0;
                    cx.notify();
                    return Ok(Reply::none());
                }
                // COMPUTE has its own window (`compute open`).
                let pages: Vec<_> = self.inspector_pages().into_iter().filter(|p| p.0 != 13).collect();
                let Some(&(n, _, _)) = pages.iter().find(|p| p.1 == w) else {
                    let have = pages.iter().map(|p| p.1).collect::<Vec<_>>().join(", ");
                    return Err(CtlError::failed(
                        format!("这里没有 {w} 页，有：{have}"),
                        format!("No {w} page here; there are: {have}"),
                    ));
                };
                self.open_section = n;
                self.listen_nearby(cx);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Header => {
                let Some(info) = self.file_info.clone() else {
                    return Err(CtlError::failed("先打开一张影像", "Open an image first"));
                };
                Ok(file_card(&info))
            }
            Verb::FileInfo => {
                let path = a.path(0)?;
                if !path.exists() {
                    return Err(CtlError::failed(format!("没有这个文件：{}", path.display()), format!("No such file: {}", path.display())));
                }
                let ws = self.nav.ws.as_ref();
                let entry = ws.and_then(|ws| ws.images.iter().find(|e| e.path == path));
                let opened = (self.image_path.as_ref() == Some(&path)).then(|| {
                    let frames = self.fourd.as_ref().map_or(1, |f| f.series.frames);
                    (self.viewer.image.dims(), self.viewer.image.affine(), frames)
                });
                Ok(file_card(&vb_app::fileinfo::describe(ws, entry, &path, opened)))
            }
            Verb::FileReveal => {
                let path = a.path(0)?;
                if !path.exists() {
                    return Err(CtlError::failed(format!("没有这个文件：{}", path.display()), format!("No such file: {}", path.display())));
                }
                Self::reveal(&path);
                Ok(Reply::none())
            }

            // ---- the view, more
            Verb::Pan => {
                let plane = self.ctl_plane(a.value("--pane"))?;
                let (dx, dy) = (a.num::<f64>(0)?, a.num::<f64>(1)?);
                let (u, v, _) = self.viewer.pane_frame(plane);
                let p = self.viewer.pan;
                self.viewer.pan = [0, 1, 2].map(|k| p[k] + dx * u[k] + dy * v[k]);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::MontageColumns => {
                let n: u32 = a.num(0)?;
                self.viewer.montage_size = n.clamp(1, 12);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::ObliqueTilt => {
                let plane = self.ctl_plane(a.value("--pane"))?;
                let deg: f64 = a.num(1)?;
                let r = deg.to_radians();
                if a.arg(0)? == "yaw" {
                    self.viewer.tilt_pane(plane, r, 0.0);
                } else {
                    self.viewer.tilt_pane(plane, 0.0, r);
                }
                self.dirty = true;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Space => {
                use vb_app::atlas::Space as S;
                let sp = match a.arg(0)? {
                    "mni" => S::Mni,
                    "tal" => S::Talairach,
                    _ => S::Native,
                };
                if self.image_path.is_none() {
                    return Err(CtlError::failed("先打开一张影像", "Open an image first"));
                }
                self.pick_image_space(sp, cx);
                Ok(Reply::none())
            }
            Verb::Histogram => {
                let n: usize = a.value("--bins").map_or(Ok(64), |b| b.parse()).map_err(|_| CtlError::Usage(a.verb, "--bins takes a number".into()))?;
                let values = vb_app::window::sample(&*self.viewer.image);
                let h = vb_app::window::histogram(values, n.clamp(2, 1024), self.viewer.window);
                let text = (0..h.counts.len()).map(|k| format!("{:>12.4}  {}", h.value(k), h.counts[k])).collect::<Vec<_>>().join("\n");
                Ok(Reply { text, json: Some(serde_json::json!({ "lo": h.lo, "hi": h.hi, "counts": h.counts, "window": [self.viewer.window.0, self.viewer.window.1] })) })
            }

            // ---- layers, more
            Verb::LayerCandidates => {
                let list = self.ctl_candidates_all();
                let text = list.iter().enumerate().map(|(i, (name, p))| format!("{:>3}  {name}  {}", i + 1, p.as_ref().map(|p| p.display().to_string()).unwrap_or_default())).collect::<Vec<_>>().join("\n");
                let json: Vec<serde_json::Value> = list.iter().enumerate().map(|(i, (name, p))| serde_json::json!({ "n": i + 1, "name": name, "path": p })).collect();
                Ok(Reply { text, json: Some(serde_json::json!({ "candidates": json })) })
            }
            Verb::LayerLay => {
                let want = a.arg(0)?;
                let list = self.ctl_candidates_all();
                let hit = match want.parse::<usize>() {
                    Ok(n) => n.checked_sub(1).and_then(|i| list.get(i)).cloned(),
                    Err(_) => list.iter().find(|(name, p)| name.eq_ignore_ascii_case(want) || p.as_ref().and_then(|p| p.file_name()).is_some_and(|f| f.to_string_lossy() == want)).cloned(),
                };
                let Some((_, path)) = hit else {
                    return Err(CtlError::failed(format!("候选里没有：{want}（layer candidates）"), format!("Not a candidate: {want} (layer candidates)")));
                };
                // A shape or flat map beside the surfaces (board SurfLayers 05).
                if let Some(p) = path.as_ref().filter(|p| self.viewer.surface_candidates().contains(p)) {
                    let class = super::layers_ui::layer_class(p);
                    if !self.add_layer_file(p, class, cx) {
                        return Err(CtlError::failed("没能叠上（看 App 里的提示）", "Could not lay it on (see the app's message)"));
                    }
                    return Ok(Reply::none());
                }
                match (path, self.image_path.clone()) {
                    (Some(seg), Some(image)) => self.pick_segmentation(image, nav::SegChoice::File(seg), cx),
                    (None, _) if !self.coverage_laid() => self.toggle_coverage(cx),
                    _ => {}
                }
                Ok(Reply::none())
            }
            Verb::LayerUnder => {
                let k = self.ctl_layer(&a, 0)?;
                if self.viewer.overlays[k].path.is_none() {
                    return Err(CtlError::failed("这一层没有文件，当不了底图", "This layer has no file to be the underlay"));
                }
                self.make_base(k, cx);
                Ok(Reply::none())
            }
            Verb::LayerHangOn => {
                let from = self.ctl_layer(&a, 0)?;
                let onto = self.ctl_layer(&a, 1)?;
                let Some(i) = vb_app::overlays::hang(&mut self.viewer.overlays, from, onto, from == onto) else {
                    return Err(CtlError::failed("挂不上：这一层下面已经挂着一层，或文件缺了", "Cannot hang: that layer has one under it already, or its file is missing"));
                };
                if a.flag("--cut") || a.flag("--limit") {
                    self.viewer.overlays[i].set_limit(a.flag("--limit"));
                }
                self.viewer.current_overlay = i;
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::LayerUnhang => {
                let k = self.ctl_layer(&a, 0)?;
                if self.viewer.overlays[k].on.is_none() {
                    return Err(CtlError::failed("这一层下面没挂东西", "Nothing hangs under this layer"));
                }
                self.pull_out(k, cx);
                Ok(Reply::none())
            }
            Verb::LayerShape => {
                use vb_app::morph::Stop;
                let w = a.arg(0)?;
                let stops: Vec<Stop> = match w {
                    "pial" => vec![Stop::Pial],
                    "white" => vec![Stop::White],
                    "infl" => vec![Stop::Inflated],
                    "sphere" => vec![Stop::Sphere],
                    "flat" => vec![Stop::Flat],
                    _ => vec![Stop::Pial, Stop::White, Stop::Inflated, Stop::Sphere],
                };
                let mut paths = Vec::new();
                for &k in &stops {
                    for (_, ps) in self.viewer.beside_stop(k) {
                        match (k, ps.len()) {
                            (Stop::Flat, n) if n > 1 => {
                                let names: Vec<String> = ps.iter().map(|p| vb_app::source3d::file_name(p)).collect();
                                return Err(CtlError::failed(
                                    format!("旁边有 {n} 张展平图，在 LAYERS 的候选里选一张（layer candidates）：{}", names.join(", ")),
                                    format!("{n} flat maps beside it: pick one among LAYERS' candidates (layer candidates): {}", names.join(", ")),
                                ));
                            }
                            _ => paths.extend(ps),
                        }
                    }
                }
                if paths.is_empty() {
                    if stops == [Stop::Flat] {
                        // No patch: the sphere's projection, by hand (board
                        // SurfLayers 04 A).
                        return match self.viewer.project_flat() {
                            Ok(name) => {
                                self.viewer.glide_surface(Stop::Flat, self.motion.reduced);
                                self.layer_added(Ok(name), cx);
                                Ok(Reply::none())
                            }
                            Err(_) => Err(CtlError::failed(
                                "没有找到展平图（旁边没有 patch；叠上 sphere 后可以投影一张）",
                                "No flat map found (no patch beside it; with the sphere laid on, one can be projected)",
                            )),
                        };
                    }
                    return Err(CtlError::failed(format!("没有找到 {w}（旁边没有这个文件）"), format!("No {w} found (no such file beside it)")));
                }
                let mut names = Vec::new();
                for p in &paths {
                    let r = if stops == [Stop::Flat] { self.viewer.add_flat(p) } else { self.add_mesh(p) };
                    match r {
                        Ok(n) => names.push(n),
                        Err(e) => {
                            self.layer_added(Err(e.clone()), cx);
                            return Err(CtlError::failed(e.clone(), e));
                        }
                    }
                }
                if stops != [Stop::Flat] {
                    self.mesh_joined(cx);
                }
                // A click on a hollow word goes there once it is laid on.
                if let [k] = stops[..]
                    && self.viewer.surface_stops().contains(&k)
                {
                    self.viewer.glide_surface(k, self.motion.reduced);
                }
                self.layer_added(Ok(names.join(", ")), cx);
                Ok(Reply::none())
            }
            Verb::LayerFlat => {
                let name = a.arg(0)?;
                if !self.viewer.choose_flat(name) {
                    return Err(self.no_flat(name));
                }
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::LayerFlatProject => {
                let name = self.viewer.project_flat().map_err(|e| CtlError::failed(e.clone(), e))?;
                self.layer_added(Ok(name), cx);
                Ok(Reply::none())
            }
            Verb::LayerFlatRemove => {
                let name = a.arg(0)?;
                if !self.viewer.remove_flat(name) {
                    return Err(self.no_flat(name));
                }
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::LayerSurface => {
                self.on_surface = match a.arg(0)? {
                    "on" => true,
                    "off" => false,
                    _ => return Err(CtlError::failed("写 on 或 off", "Say on or off")),
                };
                self.dirty = true;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::LayerAnyway => {
                let k = self.ctl_layer(&a, 0)?;
                let Some(path) = self.viewer.overlays[k].path.clone() else {
                    return Err(CtlError::failed("这一层没有文件", "This layer has no file"));
                };
                self.toggle_space_anyway(path, cx);
                Ok(Reply::none())
            }

            // ---- colour maps
            Verb::MapList => {
                let mut text = Vec::new();
                let mut list = Vec::new();
                for m in vb_render::OverlayMap::BUILT_IN {
                    text.push(format!("  {}", m.key()));
                    list.push(serde_json::json!({ "name": m.key(), "mine": false }));
                }
                for m in &self.colormaps.maps {
                    let stops: Vec<String> = m.stops.iter().map(|c| format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])).collect();
                    text.push(format!("● my:{}  {}", m.name, stops.join(" ")));
                    list.push(serde_json::json!({ "name": format!("my:{}", m.name), "mine": true, "stops": stops }));
                }
                Ok(Reply { text: text.join("\n"), json: Some(serde_json::json!({ "maps": list })) })
            }
            Verb::MapImport => {
                let path = a.path(0)?;
                let map = vb_app::colormaps::from_file(&path, &self.colormaps).map_err(|e| CtlError::failed(format!("读不了这个色带：{e}"), format!("Could not read the map: {e}")))?;
                let name = map.name.clone();
                self.colormaps.put(map);
                let _ = self.colormaps.save(&vb_app::colormaps::Colormaps::file());
                cx.notify();
                Ok(Reply { text: format!("my:{name}"), json: Some(serde_json::json!({ "name": format!("my:{name}") })) })
            }
            Verb::MapNew | Verb::MapEdit => {
                let (name, hexes) = if a.verb == Verb::MapNew {
                    (self.colormaps.free_name("mine"), a.rest())
                } else {
                    let want = a.arg(0)?.trim_start_matches("my:").to_string();
                    if !self.colormaps.maps.iter().any(|m| m.name.eq_ignore_ascii_case(&want)) {
                        return Err(CtlError::failed(format!("没有这个我的色带：{want}（map list）"), format!("No map of yours named {want} (map list)")));
                    }
                    (want, a.rest())
                };
                let stops = hexes.iter().map(|h| hex(a.verb, h)).collect::<Result<Vec<_>, _>>()?;
                if stops.len() < 2 {
                    return Err(CtlError::Usage(a.verb, "a map needs two colours or more".into()));
                }
                let family = vb_app::colormaps::guess_family(&stops);
                let name = match self.colormaps.maps.iter().find(|m| m.name.eq_ignore_ascii_case(&name)) {
                    Some(m) => m.name.clone(),
                    None => name,
                };
                self.colormaps.put(vb_render::CustomMap { name: name.clone(), family, stops });
                let _ = self.colormaps.save(&vb_app::colormaps::Colormaps::file());
                self.changed(cx);
                Ok(Reply { text: format!("my:{name}"), json: Some(serde_json::json!({ "name": format!("my:{name}") })) })
            }
            Verb::MapDelete => {
                let want = a.arg(0)?.trim_start_matches("my:");
                let Some(k) = self.colormaps.maps.iter().position(|m| m.name.eq_ignore_ascii_case(want)) else {
                    return Err(CtlError::failed(format!("没有这个我的色带：{want}（map list）"), format!("No map of yours named {want} (map list)")));
                };
                let hit = self.delete_map(k, cx);
                Ok(Reply { text: format!("{hit} layer(s) back to HOT"), json: Some(serde_json::json!({ "back_to_hot": hit })) })
            }

            // ---- the label table
            Verb::LabeltableImport => {
                let path = a.path(0)?;
                let n = self.viewer.load_label_table(&path).map_err(|e| CtlError::failed(format!("导入失败：{e}"), format!("Import failed: {e}")))?;
                self.changed(cx);
                Ok(Reply { text: format!("{n} labels"), json: Some(serde_json::json!({ "labels": n })) })
            }
            Verb::LabeltableExport => {
                let path = a.path(0)?;
                self.viewer.save_label_table(&path).map_err(|e| CtlError::failed(format!("导出失败：{e}"), format!("Export failed: {e}")))?;
                Ok(Reply { text: path.display().to_string(), json: Some(serde_json::json!({ "path": path })) })
            }

            // ---- lasso, 3D, more
            Verb::Lasso => {
                let nums = a.rest_nums()?;
                if nums.len() < 9 || nums.len() % 3 != 0 {
                    return Err(CtlError::Usage(a.verb, "three points or more, as X Y Z triples".into()));
                }
                if self.viewer.read_only {
                    return Err(CtlError::failed("这里只能看，不能画", "This is view-only"));
                }
                let voxel = a.flag("--voxel");
                let affine = self.viewer.image.affine();
                let points: Vec<[f64; 3]> = nums
                    .chunks(3)
                    .map(|c| {
                        let p = [c[0] as f64, c[1] as f64, c[2] as f64];
                        if voxel { affine.apply(p) } else { p }
                    })
                    .collect();
                let plane = self.ctl_plane(a.value("--pane"))?;
                let layout = self.layout();
                if !layout.panes.iter().any(|(p, _)| *p == plane) {
                    return Err(CtlError::failed("这个布局里没有那一格", "That pane is not in this layout"));
                }
                let changed = self.viewer.lasso_world(&layout, plane, &points).is_some();
                self.changed(cx);
                Ok(Reply { text: if changed { String::new() } else { "nothing changed".into() }, json: Some(serde_json::json!({ "changed": changed })) })
            }
            Verb::D3At => {
                let (u, v) = (a.num::<f64>(0)?, a.num::<f64>(1)?);
                let layout = self.layout();
                let r = layout.surface;
                let (x, y) = (r.x as f64 + u.clamp(0.0, 1.0) * r.w as f64, r.y as f64 + v.clamp(0.0, 1.0) * r.h as f64);
                let Some(p) = self.viewer.world_under_3d(&layout, x, y) else {
                    return Err(CtlError::failed("那里没有表面（3D 开着吗？）", "No surface there (is 3D on?)"));
                };
                self.viewer.cursor = p;
                self.changed(cx);
                Ok(self.ctl_where())
            }
            Verb::D3Color => {
                use vb_app::view3d::ColorBy;
                let c = match a.arg(0)? {
                    "gray" => ColorBy::Gray,
                    "label" => ColorBy::Label,
                    _ => ColorBy::Layer(self.ctl_layer(&a, 0)?),
                };
                self.viewer.set_color_by_3d(Some(c));
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3By => {
                let l = match a.arg(0)? {
                    "all" => None,
                    _ => Some(a.num::<u16>(0)?),
                };
                self.viewer.set_by_3d(l);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3Glass => {
                let color = a.arg(0)?;
                let map = if color.eq_ignore_ascii_case("gray") || color.eq_ignore_ascii_case("grey") {
                    None
                } else {
                    Some(vb_render::OverlayMap::from_key(&color.to_lowercase()).ok_or_else(|| CtlError::failed(format!("没有这个色带：{color}（map list）"), format!("No such map: {color} (map list)")))?)
                };
                let frac = |s: &str| -> Result<Option<f32>, CtlError> {
                    if s == "auto" {
                        return Ok(None);
                    }
                    let x: f32 = s.trim_end_matches('%').parse().map_err(|_| CtlError::Usage(a.verb, format!("not a number: {s} (0–1, a percentage, or auto)")))?;
                    Ok(Some(if s.ends_with('%') || x > 1.0 { x / 100.0 } else { x }))
                };
                let (from, to) = (frac(a.arg(1)?)?, frac(a.arg(2)?)?);
                self.viewer.set_glass_map_3d(map);
                if from.is_none() || to.is_none() {
                    self.viewer.set_glass_3d(false, None);
                } else {
                    self.viewer.set_glass_3d(true, to);
                    self.viewer.set_glass_3d(false, from);
                }
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3FsAnnot => {
                let on = a.arg(0)? == "on";
                let annots = self.viewer.surface_annots();
                if annots.is_empty() {
                    return Err(CtlError::failed("表面旁边没有分区文件（.annot）", "No parcellation (.annot) beside the surfaces"));
                }
                for (_, p) in annots {
                    if self.viewer.surface_rois.annot_shown.contains(&p) != on {
                        self.viewer.toggle_annot(&p);
                    }
                }
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::D3PaintDepth => {
                self.viewer.edit.skin_3d = a.arg(0)? == "skin";
                cx.notify();
                Ok(Reply::none())
            }
            Verb::D3LassoThrough => {
                self.viewer.edit.through_all = a.arg(0)? == "all";
                cx.notify();
                Ok(Reply::none())
            }

            // ---- regions on a surface
            Verb::RoiStroke => {
                let ids: Vec<usize> = a.rest().iter().map(|w| w.parse::<usize>()).collect::<Result<_, _>>().map_err(|_| CtlError::Usage(a.verb, "vertex ids are whole numbers".into()))?;
                let want = if a.value("--surface") == Some("rh") { vb_app::source3d::Hemi::Rh } else { vb_app::source3d::Hemi::Lh };
                let Some(m) = self.viewer.meshes.iter().position(|m| vb_app::source3d::fs_kind(&m.file_name()).is_some_and(|k| k.0 == want)) else {
                    return Err(CtlError::failed("没有打开这个半球的 FreeSurfer 表面", "No FreeSurfer surface of that hemisphere is open"));
                };
                let n = self.viewer.mark_surface_roi(m, &ids, a.flag("--erase"));
                self.changed(cx);
                Ok(Reply { text: format!("{n} vertices"), json: Some(serde_json::json!({ "changed": n })) })
            }
            Verb::RoiFillLine => {
                let Some((m, r)) = self.viewer.surface_rois.current else {
                    return Err(CtlError::failed("没有选中的表面 ROI（roi select K）", "No surface ROI chosen (roi select K)"));
                };
                let fill = a.arg(0)? == "fill";
                if fill && self.viewer.roi_ribbon(m).is_none() {
                    return Err(CtlError::failed("填充要白质和软膜两个表面都开着", "Fill needs both the white and the pial surface"));
                }
                if let Some(roi) = self.viewer.meshes.get_mut(m).and_then(|x| x.rois.get_mut(r)) {
                    roi.fill = fill;
                }
                self.viewer.meshes_generation += 1;
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::RoiMotion => {
                use vb_app::surface_roi::RoiMotion as M;
                self.viewer.surface_rois.motion = match a.arg(0)? {
                    "off" => M::Off,
                    "pen" => M::Pen,
                    _ => M::On,
                };
                cx.notify();
                Ok(Reply::none())
            }
            Verb::RoiTable => {
                let of = a.value("--of").map(|s| s.parse::<usize>().map_err(|_| CtlError::Usage(a.verb, format!("not a number: {s}")))).transpose()?;
                self.ctl_roi_table(of)
            }
            Verb::RoiTableOf => {
                let of: usize = a.num(0)?;
                if of > self.viewer.overlays.len() {
                    return Err(CtlError::failed(format!("没有来源 {of}（0 是影像）"), format!("No source {of} (0 is the image)")));
                }
                self.roi.of = of;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::RoiTableFilter => {
                self.roi.query = a.rest().join(" ");
                self.roi.filtering = false;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::RoiTableGoto => {
                let id: u16 = a.num(0)?;
                self.ctl_roi_goto(id, cx)
            }
            Verb::RoiTableExport => self.ctl_roi_export(std::path::PathBuf::from(a.arg(0)?)),
            Verb::RoiStats | Verb::RoiSelect => {
                let all: Vec<(usize, usize)> = self
                    .viewer
                    .meshes
                    .iter()
                    .enumerate()
                    .flat_map(|(m, x)| (0..x.rois.len()).map(move |r| (m, r)))
                    .collect();
                if a.verb == Verb::RoiSelect {
                    let k: usize = a.num(0)?;
                    let Some(&(m, r)) = k.checked_sub(1).and_then(|i| all.get(i)) else {
                        return Err(CtlError::failed(format!("没有第 {k} 个表面 ROI（roi stats）"), format!("No surface ROI {k} (roi stats)")));
                    };
                    self.viewer.choose_surface_roi(m, r);
                    cx.notify();
                    return Ok(Reply::none());
                }
                let mut text = Vec::new();
                let mut list = Vec::new();
                for (i, &(m, r)) in all.iter().enumerate() {
                    let roi = &self.viewer.meshes[m].rois[r];
                    let n = roi.inside.iter().filter(|x| **x).count();
                    let ca = self.viewer.roi_capt_above(m, r);
                    let chosen = self.viewer.surface_rois.current == Some((m, r));
                    text.push(format!(
                        "{:>3} {} {}  {} vertices{}",
                        i + 1,
                        if chosen { "●" } else { "○" },
                        roi.name,
                        n,
                        ca.map(|(c, b)| format!("  capt {:.0}%  above {:.0}%", c * 100.0, b * 100.0)).unwrap_or_default()
                    ));
                    list.push(serde_json::json!({ "n": i + 1, "name": roi.name, "vertices": n, "capt": ca.map(|x| x.0), "above": ca.map(|x| x.1), "chosen": chosen, "surface": self.viewer.meshes[m].file_name() }));
                }
                Ok(Reply { text: text.join("\n"), json: Some(serde_json::json!({ "rois": list })) })
            }
            Verb::RoiFromCluster => {
                let k = self.viewer.current_overlay;
                let cl = self.viewer.overlays.get(k).map(|l| l.cutter().clusters()).unwrap_or_default();
                let i: usize = a.num(0)?;
                let Some(c) = i.checked_sub(1).and_then(|i| cl.get(i)) else {
                    return Err(CtlError::failed(format!("没有第 {i} 个团（clusters）"), format!("No cluster {i} (clusters)")));
                };
                self.viewer.cursor = c.at;
                let name = self.viewer.roi_from_cluster().map_err(|e| CtlError::failed(e.clone(), e))?;
                self.changed(cx);
                Ok(Reply { text: name.clone(), json: Some(serde_json::json!({ "roi": name })) })
            }

            // ---- cortical layers and depth
            Verb::Cortex => {
                if self.viewer.layers_shown() != (a.arg(0)? == "on") {
                    self.viewer.toggle_layers();
                }
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::CortexFrom => {
                let seg = a.path(0)?;
                if !seg.exists() {
                    return Err(CtlError::failed(format!("没有这个文件：{}", seg.display()), format!("No such file: {}", seg.display())));
                }
                let Some(image) = self.image_path.clone() else {
                    return Err(CtlError::failed("先打开一张影像", "Open an image first"));
                };
                self.pick_segmentation(image, nav::SegChoice::File(seg), cx);
                Ok(Reply::none())
            }
            Verb::CortexLabels => {
                let labels: Vec<u16> = a.rest().iter().map(|w| w.parse::<u16>()).collect::<Result<_, _>>().map_err(|_| CtlError::Usage(a.verb, "labels are numbers".into()))?;
                if !self.has_labels() {
                    return Err(CtlError::failed("没有分割", "No segmentation"));
                }
                let present = self.cortex_present();
                if let Some(l) = labels.iter().find(|&&l| !present.iter().any(|&(k, _)| k == l)) {
                    return Err(CtlError::failed(format!("分割里没有标签 {l}"), format!("The segmentation has no label {l}")));
                }
                self.viewer.layer_labels(&labels, &present);
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::CortexEquivolume | Verb::CortexLayers => {
                let mut p = self.viewer.layer_params;
                if a.verb == Verb::CortexLayers {
                    let n = a.num::<u16>(0)?;
                    if !(2..=20).contains(&n) {
                        return Err(CtlError::Usage(a.verb, "layers must be 2–20".into()));
                    }
                    p.layers = n as _;
                } else {
                    p.method = if a.arg(0)? == "equivolume" { Method::Equivolume } else { Method::Equidistant };
                }
                self.viewer.set_layer_params(p);
                self.changed(cx);
                Ok(Reply::none())
            }
            Verb::Depth => {
                if let Some(r) = a.value("--radius") {
                    self.depth_radius = r.parse().map_err(|_| CtlError::Usage(a.verb, "--radius takes 3, 5 or 10".into()))?;
                }
                let Some((region, series)) = self.depth_profiles() else {
                    return Err(CtlError::failed("没有分层（cortex on），或十字线附近没有分层的灰质", "No layers (cortex on), or no layered grey matter near the crosshair"));
                };
                let region = match region {
                    vb_app::depth::Region::Roi { name, value } => format!("roi {name} = {value}"),
                    vb_app::depth::Region::Patch { radius_mm } => format!("patch r {radius_mm:.0} mm"),
                };
                let mut text = vec![region.clone()];
                let mut list = Vec::new();
                for (name, bins) in &series {
                    text.push(name.clone());
                    for b in bins {
                        if b.n == 0 {
                            text.push(format!("  layer {:>2}  depth {:.2}  mean –  se –  n 0", b.layer, b.depth));
                        } else {
                            text.push(format!("  layer {:>2}  depth {:.2}  mean {:.4}  se {:.4}  n {}", b.layer, b.depth, b.mean, b.se, b.n));
                        }
                    }
                    let bins: Vec<serde_json::Value> = bins.iter().map(|b| serde_json::json!({ "layer": b.layer, "depth": b.depth, "mean": (b.n > 0).then_some(b.mean), "se": (b.n > 0).then_some(b.se), "n": b.n })).collect();
                    list.push(serde_json::json!({ "name": name, "bins": bins }));
                }
                Ok(Reply { text: text.join("\n"), json: Some(serde_json::json!({ "region": region, "series": list })) })
            }
            Verb::DepthExport => {
                let path = a.path(0)?;
                self.depth_write(&path).map_err(|e| CtlError::failed(format!("导出失败：{e}"), format!("Export failed: {e}")))?;
                Ok(Reply { text: path.display().to_string(), json: Some(serde_json::json!({ "path": path, "settings": path.with_extension("json") })) })
            }

            // ---- 4D, more
            Verb::DrawerGrid => {
                let n: usize = a.num(0)?;
                let Some(f) = self.fourd.as_mut() else {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                };
                f.drawer.n = n;
                self.set_drawer(Some(drawer::Page::Grid), cx);
                Ok(Reply::none())
            }
            Verb::DrawerFrame => {
                let n: usize = a.num(0)?;
                let Some(frames) = self.fourd.as_ref().map(|f| f.series.frames) else {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                };
                if n == 0 || n > frames {
                    return Err(CtlError::failed(format!("帧从 1 到 {frames}"), format!("Frames go from 1 to {frames}")));
                }
                self.fourd_set_frame(n - 1);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Trace => {
                let Some(f) = self.fourd.as_ref() else {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                };
                let Some(v) = self.viewer.voxel_at(self.viewer.cursor) else {
                    return Err(CtlError::failed("十字线不在影像里", "The crosshair is outside the image"));
                };
                let tc = f.series.time_course(v).map_err(|e| CtlError::failed(e.to_string(), e.to_string()))?;
                let Some(events) = f.tables.events.as_ref() else {
                    return Err(CtlError::failed("这个 run 旁边没有 events.tsv", "No events.tsv beside this run"));
                };
                let conditions = f.tables.conditions.clone();
                let xs = vb_app::timecourse::regressors(events, conditions.len().max(1), f.series.tr);
                let Some(fit) = vb_app::timecourse::fit(&tc, &xs, f.series.tr) else {
                    return Err(CtlError::failed("拟合不了（帧太少？）", "Could not fit (too few frames?)"));
                };
                // Percent signal change as the trace shows it.
                let pct = vb_app::timecourse::percent_change(&tc, &fit, &xs);
                let mut text = vec![format!("voxel {} {} {}  R² {:.3}", v[0], v[1], v[2], fit.r2)];
                for (i, b) in fit.betas.iter().enumerate() {
                    let p = pct[i].map(|p| format!("  {p:+.2}%")).unwrap_or_default();
                    text.push(format!("  β {}  {:.4}{p}", conditions.get(i).map(String::as_str).unwrap_or("?"), b));
                }
                Ok(Reply { text: text.join("\n"), json: Some(serde_json::json!({ "voxel": v, "r2": fit.r2, "betas": fit.betas, "percent": pct, "conditions": conditions })) })
            }
            Verb::Carpet | Verb::CarpetExport | Verb::FourdExport => {
                let Some(f) = self.fourd.as_ref() else {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                };
                let (dvars, fd) = (f.series.dvars.clone(), f.tables.fd.clone());
                let cell = |x: Option<f32>| x.map_or_else(|| "n/a".to_string(), |x| format!("{x}"));
                let mut rows = Vec::new();
                if a.verb == Verb::FourdExport {
                    let Some(v) = self.viewer.voxel_at(self.viewer.cursor) else {
                        return Err(CtlError::failed("十字线不在影像里", "The crosshair is outside the image"));
                    };
                    let tc = f.series.time_course(v).map_err(|e| CtlError::failed(e.to_string(), e.to_string()))?;
                    rows.push("frame\tvalue\tsampled\tdvars\tfd".to_string());
                    for t in 0..f.series.frames {
                        rows.push(format!(
                            "{}\t{}\t{}\t{}\t{}",
                            t + 1,
                            cell(tc.get(t).copied()),
                            u8::from(f.sample.get(t).copied().unwrap_or(false)),
                            cell(dvars.get(t).copied()),
                            cell(fd.as_ref().and_then(|x| x.get(t).copied()))
                        ));
                    }
                } else {
                    rows.push("frame\tdvars\tfd".to_string());
                    for t in 0..f.series.frames {
                        rows.push(format!("{}\t{}\t{}", t + 1, cell(dvars.get(t).copied()), cell(fd.as_ref().and_then(|x| x.get(t).copied()))));
                    }
                }
                let table = rows.join("\n") + "\n";
                if a.verb == Verb::Carpet {
                    return Ok(Reply { text: table, json: Some(serde_json::json!({ "dvars": dvars, "fd": fd, "fd_from": f.tables.fd_from })) });
                }
                let path = a.path(0)?;
                std::fs::write(&path, table).map_err(|e| CtlError::failed(format!("写不了：{e}"), format!("Could not write: {e}")))?;
                Ok(Reply { text: path.display().to_string(), json: Some(serde_json::json!({ "path": path })) })
            }
            Verb::SegmentMode => {
                let segment = a.arg(0)? == "on";
                let Some(f) = self.fourd.as_mut() else {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                };
                f.sample_mode = !segment;
                if segment {
                    f.drawer.page = None;
                    f.show_menu = false;
                    f.hover.set(None);
                }
                self.dirty = true;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Depth4dRadius => {
                let Some(f) = self.fourd.as_mut() else {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                };
                f.radius_mm = a.num(0)?;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Depth4dExport => {
                let path = a.path(0)?;
                let Some(f) = self.fourd.as_ref() else {
                    return Err(CtlError::failed("现在打开的不是 4D", "What is open is not 4D"));
                };
                let Some(field) = self.viewer.layer_field() else {
                    return Err(CtlError::failed("先打开皮层分层（cortex on）", "Turn the cortical layers on first (cortex on)"));
                };
                let region = vb_app::series::region_by_layer(field, &f.series.affine, self.viewer.cursor, f.radius_mm);
                let t = vb_app::series::layer_timeseries(&f.series, &region).map_err(|e| CtlError::failed(e.to_string(), e.to_string()))?;
                if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(d).map_err(|e| CtlError::failed(e.to_string(), e.to_string()))?;
                }
                std::fs::write(&path, vb_app::series::timeseries_tsv(&f.series, &t, &f.sample)).map_err(|e| CtlError::failed(format!("写不了：{e}"), format!("Could not write: {e}")))?;
                Ok(Reply { text: path.display().to_string(), json: Some(serde_json::json!({ "path": path })) })
            }

            // ---- comparing
            Verb::Pair => {
                let path = a.path(0)?;
                if !path.exists() {
                    return Err(CtlError::failed(format!("没有这个文件：{}", path.display()), format!("No such file: {}", path.display())));
                }
                if self.image_path.is_none() {
                    return Err(CtlError::failed("先打开一张影像", "Open an image first"));
                }
                if let Some(i) = self.nav.ws.as_ref().and_then(|ws| ws.images.iter().position(|e| e.path == path)) {
                    self.pair_with(i, cx);
                    return Ok(Reply::none());
                }
                let v = vb_app::volumes::read_frame(&path, 0).map_err(|e| CtlError::failed(format!("无法并排：{e}"), format!("Could not compare: {e}")))?;
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.pair_file = self.image_path.clone().map(|image| (image, path.clone(), name.clone()));
                self.show_pair(name, std::sync::Arc::new(v), Some(path));
                self.set_arrangement(vb_app::Arrangement::Pair, cx);
                self.dirty = true;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::PairOff => {
                self.viewer.pair = None;
                self.pair_path = None;
                self.pair_file = None;
                if self.arrangement == vb_app::Arrangement::Pair {
                    self.set_arrangement(vb_app::Arrangement::Quad, cx);
                }
                self.dirty = true;
                cx.notify();
                Ok(Reply::none())
            }
            Verb::CompareSide => {
                let k: usize = a.num(0)?;
                let n = self.viewer.subjects.as_ref().map_or(0, |s| s.cells.len());
                if k == 0 || k > n {
                    return Err(CtlError::failed(format!("没有第 {k} 块（block list）"), format!("No block {k} (block list)")));
                }
                self.desk_side_toggle(k - 1, cx);
                Ok(Reply::none())
            }
            Verb::ImageUnder => {
                let path = a.path(0)?;
                if !path.exists() {
                    return Err(CtlError::failed(format!("没有这个文件：{}", path.display()), format!("No such file: {}", path.display())));
                }
                // Under a mesh opened alone (MESH card); with an image open
                // this would replace it, which is `open`.
                if !self.viewer.mesh_only {
                    return Err(CtlError::failed("只开了网格时才能垫影像；换影像用 open", "An image goes under a mesh opened alone; to switch images use open"));
                }
                self.open_path(&path, cx);
                Ok(Reply::none())
            }
            Verb::AtlasNames => {
                let atlas = self.ctl_atlas(&a, 0)?;
                let names = a.path(1)?;
                if !names.exists() {
                    return Err(CtlError::failed(format!("没有这个文件：{}", names.display()), format!("No such file: {}", names.display())));
                }
                self.regions.settings.file_mut(&atlas).names = Some(names);
                self.regions_settings_changed(true, cx);
                Ok(Reply::none())
            }

            // ---- sharing, more
            Verb::ShareLeave => {
                if self.joined.is_none() {
                    return Err(CtlError::failed("没有加入别人的分享", "Not in someone else's share"));
                }
                self.end_share(cx);
                Ok(Reply::none())
            }
            Verb::FollowBack | Verb::Follow | Verb::FollowOff => {
                let who = match a.verb {
                    Verb::Follow => {
                        let name = a.arg(0)?;
                        Some(
                            self.viewer
                                .peers
                                .iter()
                                .find(|(_, p)| p.name.eq_ignore_ascii_case(name))
                                .map(|(id, _)| *id)
                                .ok_or_else(|| CtlError::failed(format!("没有这个人：{name}（members）"), format!("No one named {name} (members)")))?,
                        )
                    }
                    _ => None,
                };
                let Some(s) = self.session.as_mut() else {
                    return Err(CtlError::failed("没在分享里", "Not in a share"));
                };
                match a.verb {
                    Verb::Follow => s.follow(who),
                    Verb::FollowOff => s.follow(None),
                    _ => {
                        if s.following.is_none() {
                            return Err(CtlError::failed("没在跟随谁", "Not following anyone"));
                        }
                        s.come_back();
                    }
                }
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Conflicts => {
                let groups = self.viewer.conflict_groups();
                let text = groups
                    .iter()
                    .enumerate()
                    .map(|(i, g)| format!("{:>3}  {} voxels  {}  at {} {} {}", i + 1, g.voxels.len(), if g.mine_won { "mine shown" } else { "theirs shown" }, g.center[0], g.center[1], g.center[2]))
                    .collect::<Vec<_>>()
                    .join("\n");
                let list: Vec<serde_json::Value> = groups.iter().map(|g| serde_json::json!({ "voxels": g.voxels.len(), "mine_won": g.mine_won, "center": g.center })).collect();
                Ok(Reply { text, json: Some(serde_json::json!({ "conflicts": list })) })
            }
            Verb::Devices => {
                let servers = vb_app::known_server_list();
                let devices = vb_app::known::devices();
                let mut text = Vec::new();
                for d in &devices {
                    text.push(format!("device  {}  {}", d.name, d.key.get(..16).unwrap_or(&d.key)));
                }
                for s in &servers {
                    text.push(format!("server  {}  {}", s.address, s.code));
                }
                let d: Vec<serde_json::Value> = devices.iter().map(|d| serde_json::json!({ "name": d.name, "key": d.key })).collect();
                let s: Vec<serde_json::Value> = servers.iter().map(|s| serde_json::json!({ "address": s.address, "code": s.code })).collect();
                Ok(Reply { text: text.join("\n"), json: Some(serde_json::json!({ "devices": d, "servers": s })) })
            }
            Verb::DevicesCode => {
                let me = vb_app::this_device().map_err(|e| CtlError::failed(format!("读不到这台设备的钥匙：{e}"), format!("Could not read this device's key: {e}")))?;
                Ok(Reply { text: me.fingerprint.clone(), json: Some(serde_json::json!({ "code": me.fingerprint, "keychain": me.in_keychain })) })
            }

            // ---- settings, more
            Verb::RingSet => {
                let slot: usize = a.num(0)?;
                let n = self.quick.slots.len();
                if slot == 0 || slot > n {
                    return Err(CtlError::Usage(a.verb, format!("slots go from 1 to {n}")));
                }
                let code = a.arg(1)?;
                let q = QuickAction::parse(code).ok_or_else(|| CtlError::Usage(a.verb, format!("no ring action with code {code} (ring list shows codes)")))?;
                // An action already on the ring moves: the two slots swap,
                // so no action shows twice.
                let old = self.quick.slots[slot - 1];
                if let Some(j) = self.quick.slots.iter().position(|&x| x == q) {
                    self.quick.slots[j] = old;
                }
                self.quick.slots[slot - 1] = q;
                let _ = self.quick.save(&self.quick_path);
                cx.notify();
                Ok(Reply::none())
            }
            Verb::Column => {
                let rail = a.arg(0)? == "rail";
                if self.column.target() != rail {
                    self.toggle_column();
                }
                cx.notify();
                Ok(Reply::none())
            }

            // ---- compute, more
            Verb::DataCheck => {
                let check = self.ctl_dataset()?;
                let text = if check.gaps.is_empty() {
                    "nothing missing".to_string()
                } else {
                    check.gaps.iter().map(|g| format!("{}  stage {}  {}", g.field, g.stage, g.subjects.join(" "))).collect::<Vec<_>>().join("\n")
                };
                let list: Vec<serde_json::Value> = check.gaps.iter().map(|g| serde_json::json!({ "field": g.field, "stage": g.stage, "subjects": g.subjects, "option": g.option })).collect();
                Ok(Reply { text, json: Some(serde_json::json!({ "root": check.root, "gaps": list })) })
            }
            Verb::DataFix => {
                let field = a.arg(0)?.to_string();
                // What is filled in is kept in code/voxelbase/proc.toml.
                self.ctl_proc()?;
                if !self.compute.check.as_ref().is_some_and(|c| c.gaps.iter().any(|g| g.field == field)) {
                    return Err(CtlError::failed(format!("没缺这个字段：{field}（data check）"), format!("Not a missing field: {field} (data check)")));
                }
                self.compute.filling = Some(field.clone());
                self.compute.fill_all = a.flag("--all");
                self.compute.editing = Some((compute_ui::Edit::Fill(field), a.rest().join(" ")));
                self.compute_commit_edit(cx);
                Ok(Reply::none())
            }
            Verb::ProcImport => {
                if self.compute.commit().is_none() {
                    return Err(CtlError::failed("先装好计算环境", "Install the environment first"));
                }
                self.compute.editing = Some((compute_ui::Edit::Import, a.rest().join(" ")));
                self.compute_commit_edit(cx);
                Ok(Reply { text: "reading the command…".into(), json: None })
            }
            Verb::ToolsList => {
                let Some(all) = self.compute.tools.tools.clone() else {
                    return Err(CtlError::failed("ffs 的命令还没读出来（compute open，等一会儿）", "ffs's commands are not read yet (compute open, then wait)"));
                };
                let tools: Vec<&vb_app::compute::tools::Tool> = match a.opt(0) {
                    Some(w) => {
                        let verb = vb_app::compute::tools::Verb::ALL
                            .into_iter()
                            .find(|v| v.key().eq_ignore_ascii_case(w) || v.word().eq_ignore_ascii_case(w))
                            .ok_or_else(|| CtlError::Usage(a.verb, format!("no such verb: {w} (clean align fit test split util)")))?;
                        let (picks, groups) = all.under(verb);
                        picks.into_iter().chain(groups.into_iter().flat_map(|g| g.1)).collect()
                    }
                    None => all.tools.iter().collect(),
                };
                let text = tools.iter().map(|t| format!("{:<28} {}", t.name, t.sentence())).collect::<Vec<_>>().join("\n");
                let list: Vec<serde_json::Value> = tools.iter().map(|t| serde_json::json!({ "name": t.name, "about": t.sentence(), "options": t.count() })).collect();
                Ok(Reply { text, json: Some(serde_json::json!({ "tools": list })) })
            }
            Verb::ToolsSet => {
                let (cmd, flag) = (a.arg(0)?.to_string(), a.arg(1)?.to_string());
                if !self.compute.tools.tools.as_ref().and_then(|t| t.get(&cmd)).is_some_and(|t| t.by_flag(&flag).is_some()) {
                    return Err(CtlError::failed(format!("{cmd} 没有选项 {flag}（tools list）"), format!("{cmd} has no option {flag} (tools list)")));
                }
                self.tools_commit_edit(compute_ui::Edit::ToolOpt(cmd, flag), a.rest().join(" "), cx);
                Ok(Reply::none())
            }
            Verb::Runs => {
                let mut text = Vec::new();
                let mut list = Vec::new();
                for (sub, r) in &self.compute.records {
                    text.push(format!("proc   {sub:<12} {:?}  {:.0} s{}", r.status, r.secs, r.error.as_ref().map(|e| format!("  {e}")).unwrap_or_default()));
                    list.push(serde_json::json!({ "kind": "proc", "subject": sub, "status": format!("{:?}", r.status), "secs": r.secs, "started": r.started, "error": r.error }));
                }
                for r in &self.compute.tools.done {
                    text.push(format!("tool   {:<12} {:?}  {:.0} s  {}", r.cmd, r.status, r.secs, r.out.display()));
                    list.push(serde_json::json!({ "kind": "tool", "cmd": r.cmd, "subject": r.subject, "status": format!("{:?}", r.status), "secs": r.secs, "started": r.started, "out": r.out, "error": r.error }));
                }
                Ok(Reply { text: text.join("\n"), json: Some(serde_json::json!({ "runs": list })) })
            }
            Verb::RunsCompare => {
                let (ra, rb) = (a.path(0)?, a.path(1)?);
                for p in [&ra, &rb] {
                    if !p.is_dir() {
                        return Err(CtlError::failed(format!("不是运行的文件夹：{}", p.display()), format!("Not a run folder: {}", p.display())));
                    }
                }
                let same = self.compare.as_ref().is_some_and(|c| c.a == ra && c.b == rb);
                if !same {
                    let subject = ra
                        .components()
                        .filter_map(|c| c.as_os_str().to_str())
                        .find(|c| c.starts_with("sub-"))
                        .unwrap_or("run")
                        .to_string();
                    self.compare_start(subject, ra.clone(), rb.clone(), cx);
                }
                let Some(found) = self.compare.as_ref().and_then(|c| c.found.clone()) else {
                    if a.value("--step").is_some() {
                        return Err(CtlError::failed("还在读两次运行；等一下再给 --step", "Still reading both runs; give --step again in a moment"));
                    }
                    return Ok(Reply { text: "reading both runs…".into(), json: None });
                };
                if let Some(k) = a.value("--step") {
                    let k: usize = k.parse().map_err(|_| CtlError::Usage(a.verb, "--step takes a number".into()))?;
                    if k == 0 || k > found.pairing.matched.len() {
                        return Err(CtlError::failed(format!("没有第 {k} 个配对的子块"), format!("No matched sub-brick {k}")));
                    }
                    self.compare_show(k - 1, cx);
                }
                let mut text = Vec::new();
                if let Some(r) = &found.refused {
                    text.push(format!("not compared: {r}"));
                }
                for st in &found.stages {
                    text.push(format!("stage  {}", st.name));
                }
                for (i, (name, _, _)) in found.pairing.matched.iter().enumerate() {
                    text.push(format!("{:>3}  {name}", i + 1));
                }
                let stages: Vec<&str> = found.stages.iter().map(|s| s.name.as_str()).collect();
                let bricks: Vec<&str> = found.pairing.matched.iter().map(|m| m.0.as_str()).collect();
                Ok(Reply {
                    text: text.join("\n"),
                    json: Some(serde_json::json!({
                        "stages": stages,
                        "bricks": bricks,
                        "refused": found.refused,
                        "first_differing_stage": vb_app::compare::first_differing(&found.stages).map(|k| found.stages[k].name.clone()),
                    })),
                })
            }
            Verb::RunsExport => {
                let path = a.path(0)?;
                let json = self.compare_write(&path).map_err(|e| CtlError::failed(format!("导出失败：{e}（先 runs compare A B --step K）"), format!("Export failed: {e} (runs compare A B --step K first)")))?;
                Ok(Reply { text: path.display().to_string(), json: Some(serde_json::json!({ "path": path, "json": json })) })
            }

            // ---- not wired up yet (board Ctl 08 decision 2: batches ①–③)
            Verb::AtlasGet
            | Verb::AtlasPathsAdd
            | Verb::Collab
            | Verb::ShareStart
            | Verb::Role
            | Verb::Kick
            | Verb::Knock
            | Verb::Join
            | Verb::ServerKey
            | Verb::ComputeInstall
            | Verb::ComputeUpdate
            | Verb::ComputeRemoveEnv
            | Verb::ComputeRollback
            | Verb::ProcRun
            | Verb::ToolsRun => Err(CtlError::NotYet(a.verb)),
        }
    }

    /// A ⌘K command, as if picked there.
    /// The BIDS dataset open on the left, checked as it is now, window open
    /// or not (a field filled by hand since is no longer missing).
    fn ctl_dataset(&mut self) -> Result<&vb_app::compute::bids::Check, CtlError> {
        if !self.compute.settings.enabled {
            return Err(CtlError::failed("计算单元没启用（compute on）", "The compute unit is off (compute on)"));
        }
        self.compute_refresh(false);
        self.compute.check = self.compute.folder.as_deref().map(vb_app::compute::bids::check);
        self.compute.check.as_ref().ok_or_else(|| CtlError::failed("左边没有打开 BIDS 数据集", "No BIDS dataset open on the left"))
    }

    /// The dataset's processing file, code/voxelbase/proc.toml: it is made
    /// from the installed environment's options, so without one nothing
    /// set here could be kept (it used to answer ok and keep nothing).
    fn ctl_proc(&mut self) -> Result<(), CtlError> {
        self.ctl_dataset()?;
        if self.compute.proc.is_none() {
            return Err(CtlError::failed("先装好计算环境：设置记在 code/voxelbase/proc.toml 里，它要按环境的选项来建", "Install the environment first: settings are kept in code/voxelbase/proc.toml, made from the environment's options"));
        }
        Ok(())
    }

    fn run(&mut self, cmd: Cmd, cx: &mut Context<Self>) -> Done {
        self.run_cmd(cmd, cx);
        cx.notify();
        Ok(Reply::none())
    }

    /// A ⌘K toggle brought to `on` (a no-op when it already is).
    fn set_quick(&mut self, q: QuickAction, on: bool, cx: &mut Context<Self>) -> Done {
        if q.is_on(&self.viewer) != on {
            self.run(Cmd::Quick(q), cx)?;
        }
        Ok(Reply::none())
    }

    /// A shell toggle brought to `on`.
    fn set_shell(&mut self, s: ShellCmd, on: bool, cx: &mut Context<Self>) -> Done {
        if self.cmd_on(Cmd::Shell(s)) != on {
            self.run(Cmd::Shell(s), cx)?;
            // A switch that did not move is not offered here (COVERAGE
            // with no anatomy, …): say so instead of answering done.
            if self.cmd_on(Cmd::Shell(s)) != on {
                return Err(CtlError::failed("这里用不了这一项（⌘K 里它也是灰的）", "Not available here (greyed out in ⌘K too)"));
            }
        }
        Ok(Reply::none())
    }
}

/// The FILE page as text: its fields in order (PATIENT stays HIDDEN).
fn file_card(info: &vb_app::fileinfo::FileInfo) -> Reply {
    let mut text = vec![format!("{}  {}", info.name, info.class)];
    let mut fields = serde_json::Map::new();
    for f in &info.fields {
        text.push(format!("{:<10} {}", f.key, f.value));
        fields.insert(f.key.to_lowercase(), serde_json::Value::String(f.value.clone()));
    }
    Reply { text: text.join("\n"), json: Some(serde_json::json!({ "name": info.name, "class": info.class, "fields": fields })) }
}

/// `#RRGGBB` (or `RRGGBB`) as a colour.
fn hex(v: Verb, h: &str) -> Result<[u8; 3], CtlError> {
    let t = h.trim_start_matches('#');
    let bad = || CtlError::Usage(v, format!("not a colour: {h} (#RRGGBB)"));
    if t.len() != 6 {
        return Err(bad());
    }
    let n = u32::from_str_radix(t, 16).map_err(|_| bad())?;
    Ok([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// `help`: one command's usage, or all of them by group.
fn help(a: &Action, zh: bool) -> Result<String, CtlError> {
    use vb_app::ctl::Group;
    if !a.rest().is_empty() {
        // Word by word against the pattern; `add|remove` matches either.
        let want = a.rest();
        let fits = |v: &Verb| {
            let pat: Vec<&str> = v.spec().pattern.split_whitespace().collect();
            want.len() <= pat.len()
                && want.iter().zip(&pat).enumerate().all(|(i, (w, p))| {
                    let last = i + 1 == want.len();
                    p.split('|').any(|alt| alt == w || (last && alt.starts_with(w.as_str())))
                })
        };
        let hits: Vec<Verb> = Verb::ALL.iter().copied().filter(fits).collect();
        if hits.is_empty() {
            let w = want.join(" ");
            return Err(CtlError::failed(format!("没有这条命令：{w}（help 列出全部）"), format!("No such command: {w} (help lists them all)")));
        }
        return Ok(hits.iter().map(|v| line(*v, zh)).collect::<Vec<_>>().join("\n"));
    }
    let mut out = String::new();
    for &g in Group::ALL {
        out.push_str(if zh { g.zh() } else { g.en() });
        out.push('\n');
        for v in Verb::ALL.iter().filter(|v| v.spec().group == g) {
            out.push_str("  ");
            out.push_str(&line(*v, zh));
            out.push('\n');
        }
    }
    Ok(out)
}

fn line(v: Verb, zh: bool) -> String {
    let s = v.spec();
    format!("{}{:<52} {}", if s.consent { "● " } else { "  " }, s.pattern, v.help(zh))
}

/// An atlas's state for `atlas list`'s JSON.
fn atlas_state(v: vb_app::atlas::Verdict) -> &'static str {
    use vb_app::atlas::Verdict;
    match v {
        Verdict::Atlas => "atlas",
        Verdict::NoNames => "no-names",
        Verdict::SpaceUnknown => "space-unknown",
        _ => "not-an-atlas",
    }
}

/// Why a file found as an atlas cannot be used yet, and what to do.
fn atlas_unusable(c: &vb_app::atlas::Check) -> CtlError {
    use vb_app::atlas::Verdict;
    match c.verdict {
        Verdict::NoNames => CtlError::failed(
            "这张图谱没有名字表：先给它一张（atlas names N FILE）",
            "This atlas has no name table: give it one first (atlas names N FILE)",
        ),
        Verdict::SpaceUnknown => CtlError::failed(
            "不知道这张图谱在哪个空间，用不了",
            "This atlas's space is not known, so it cannot be used",
        ),
        _ => CtlError::failed(
            format!("这不是图谱：{}", c.reason.0),
            format!("This is not an atlas: {}", c.reason.1),
        ),
    }
}
