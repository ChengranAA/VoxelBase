//! The secondary menu of a file (formats.md §4E, board Formats): opened from
//! a navigator row's `⋯`, a right click on the row, or the 08 FILE page's
//! `⋯`. A frosted float (T2): open, export as ▸, reveal, copy path. Export
//! runs in the background and shows on the status line like other jobs.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use vb_app::export::Format;

/// An open file menu: which entry, where (logical px in the window).
pub(crate) struct FileMenu {
    pub entry: usize,
    pub at: (f32, f32),
    /// The open submenu.
    pub sub: Option<Sub>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sub {
    Export,
    Subject,
}

/// An export under way.
pub(crate) struct Exporting {
    pub progress: Arc<AtomicU32>,
}

impl VoxelBase {
    pub(crate) fn open_file_menu(&mut self, entry: usize, at: (f32, f32), cx: &mut Context<Self>) {
        self.nav.file_menu = Some(FileMenu {
            entry,
            at,
            sub: None,
        });
        cx.notify();
    }

    pub(crate) fn close_file_menu(&mut self) {
        self.nav.file_menu = None;
    }

    /// Export entry `i` in the background; the original is never written.
    pub(crate) fn start_export(&mut self, i: usize, format: Format, cx: &mut Context<Self>) {
        let Some(ws) = self.nav.ws.clone() else {
            return;
        };
        if self.nav.exporting.is_some() {
            return;
        }
        let progress = Arc::new(AtomicU32::new(0));
        let prog = progress.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = vb_app::export::export(&ws, i, format, |p| {
                prog.store((p * 1000.0) as u32, Ordering::Relaxed)
            });
            let _ = tx.send(result);
        });
        self.nav.exporting = Some(Exporting { progress });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let done = rx.try_recv();
                let more = this.update(cx, |this: &mut VoxelBase, cx| match done {
                    Ok(result) => {
                        this.nav.exporting = None;
                        match result {
                            Ok(path) => {
                                let name = path
                                    .file_name()
                                    .map_or_else(String::new, |n| n.to_string_lossy().to_string());
                                let prefix = this.tr("已导出", "Exported");
                                this.show_toast(format!("{prefix} · {name}"), true, cx);
                                this.rescan();
                            }
                            Err(e) => {
                                let prefix = this.tr("导出失败：", "Export failed: ");
                                this.show_toast(format!("{prefix}{e}"), false, cx);
                            }
                        }
                        false
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        cx.notify();
                        true
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        this.nav.exporting = None;
                        false
                    }
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Show the file in Finder (or the system file manager).
    pub(crate) fn reveal(path: &Path) {
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn();
        #[cfg(not(target_os = "macos"))]
        if let Some(dir) = path.parent() {
            let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
        }
    }

    /// The float, when open.
    pub(crate) fn file_menu_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let menu = self.nav.file_menu.as_ref()?;
        let ws = self.nav.ws.as_ref()?;
        let e = ws.images.get(menu.entry)?;
        let i = menu.entry;
        let exportable = vb_app::export::can_export(e) && self.nav.exporting.is_none();
        let item = |id: String, label: &'static str, enabled: bool| {
            ui::hit(SharedId(id))
                .h(px(30.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .rounded(px(4.0))
                .text_size(px(12.0))
                .text_color(if enabled { c(TEXT) } else { c(TEXT_4) })
                .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(line(0.08))))
                .child(div().flex_1().child(label))
        };
        let current = self.current_entry() == Some(i);
        let path = e.path.clone();
        let p2 = e.path.clone();
        let open = item(
            "fm-open".into(),
            if current {
                self.tr("已打开", "Open")
            } else {
                self.tr("打开", "Open")
            },
            !current,
        )
        .when(!current, |d| {
            d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.close_file_menu();
                this.request_open(path.clone(), nav::SegChoice::Default, cx);
            }))
        });
        // Images, and surfaces, meshes, maps and annotations (onto their
        // surface) too.
        let layerable = !current
            && (self.image_path.is_some() || self.viewer.mesh_only)
            && e.issue().is_none()
            && (vb_app::export::can_export(e) || layers_onto_surface(e));
        let add_layer = item(
            "fm-layer".into(),
            self.tr("加为图层", "Add as layer"),
            layerable,
        )
        .when(layerable, |d| {
            d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.close_file_menu();
                this.add_layer(i, cx);
            }))
        });
        let pairable = !current && self.image_path.is_some() && vb_app::export::can_export(e);
        let compare = item(
            "fm-pair".into(),
            self.tr("并排比较", "Compare side by side"),
            pairable,
        )
        .when(pairable, |d| {
            d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.close_file_menu();
                this.pair_with(i, cx);
            }))
        });
        // The same file from every subject (board Volume3D 03 A).
        let side = self.subjects_offered(i);
        let subjects = item(
            "fm-subjects".into(),
            self.tr("在所有被试里并排", "Side by side in every subject"),
            side,
        )
        .when(side, |d| {
            d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.close_file_menu();
                this.subjects_side_by_side(i, cx);
            }))
        });
        let export = item(
            "fm-export".into(),
            self.tr("导出为 …", "Export as …"),
            exportable,
        )
        .child(ui::mono("▸", 10.0).text_color(c(TEXT_3)))
        .when(menu.sub == Some(Sub::Export), |d| d.bg(line(0.08)))
        .when(exportable, |d| {
            d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(m) = &mut this.nav.file_menu {
                    m.sub = if m.sub == Some(Sub::Export) {
                        None
                    } else {
                        Some(Sub::Export)
                    };
                }
                cx.notify();
            }))
        });
        let unassigned = ws.is_bids() && e.subject.is_empty() && !ws.subjects().is_empty();
        let assign = unassigned.then(|| {
            item(
                "fm-assign".into(),
                self.tr("归到被试 …", "Assign to subject …"),
                true,
            )
            .child(ui::mono("▸", 10.0).text_color(c(TEXT_3)))
            .when(menu.sub == Some(Sub::Subject), |d| d.bg(line(0.08)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(m) = &mut this.nav.file_menu {
                    m.sub = if m.sub == Some(Sub::Subject) {
                        None
                    } else {
                        Some(Sub::Subject)
                    };
                }
                cx.notify();
            }))
        });
        let reveal = item(
            "fm-reveal".into(),
            if cfg!(target_os = "macos") {
                self.tr("在访达中显示", "Show in Finder")
            } else {
                self.tr("在文件夹中显示", "Show in folder")
            },
            true,
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            Self::reveal(&p2);
            this.close_file_menu();
            cx.notify();
        }));
        let p3 = e.path.clone();
        let copy = item("fm-copy".into(), self.tr("复制路径", "Copy path"), true).on_click(
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(p3.display().to_string()));
                this.close_file_menu();
                let done = this.tr("已复制路径", "Path copied");
                this.show_toast(done.into(), true, cx);
            }),
        );
        let main = ui::probe(ui::glass(8.0), ui::Probe::Float, "file-menu")
            .id("file-menu")
            .occlude()
            .w(px(210.0))
            .p(px(4.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(open)
            .child(add_layer)
            .child(compare)
            .child(subjects)
            .child(export)
            .children(assign)
            .child(div().h(px(1.0)).mx(px(6.0)).my(px(2.0)).bg(line(0.10)))
            .child(reveal)
            .child(copy);
        let subjects = (menu.sub == Some(Sub::Subject)).then(|| {
            let mut list = ui::probe(ui::glass(8.0), ui::Probe::Float, "subject-menu")
                .id("subject-menu")
                .occlude()
                .w(px(160.0))
                .p(px(4.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            for sub in ws.subjects() {
                let s2 = sub.clone();
                list = list.child(
                    ui::hit(SharedId(format!("fm-sub-{sub}")))
                        .h(px(30.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(line(0.08)))
                        .child(ui::mono(format!("sub-{sub}"), 11.0))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_file_menu();
                            if let Some(ws) = &mut this.nav.ws
                                && let Err(e) = ws.link_subject(i, &s2)
                            {
                                let prefix = this.tr("无法保存归属：", "Could not save the link: ");
                                this.show_toast(format!("{prefix}{e}"), false, cx);
                            }
                            cx.notify();
                        })),
                );
            }
            list
        });
        let sub = (menu.sub == Some(Sub::Export)).then(|| {
            let dest = vb_app::export::target(ws, i, Format::Gzip);
            let dir = dest
                .parent()
                .map(|p| {
                    if let Ok(r) = p.strip_prefix(&ws.root) {
                        format!("{}/", r.display())
                    } else if let Some(r) = ws.root.parent().and_then(|up| p.strip_prefix(up).ok())
                    {
                        format!("../{}/", r.display())
                    } else {
                        format!("{}/", nav::short_path(p))
                    }
                })
                .unwrap_or_default();
            let mut list = ui::probe(ui::glass(8.0), ui::Probe::Float, "export-menu")
                .id("export-menu")
                .occlude()
                .w(px(230.0))
                .p(px(4.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            for (k, f) in Format::ALL.into_iter().enumerate() {
                list = list.child(
                    ui::hit(SharedId(format!("fm-export-{k}")))
                        .h(px(34.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        // The default is lit.
                        .when(k == 0, |d| d.bg(c(TEXT)).text_color(c(INK)))
                        .when(k != 0, |d| {
                            d.text_color(c(TEXT)).hover(|s| s.bg(line(0.08)))
                        })
                        .child(ui::mono(f.label(), 10.0).flex_1())
                        .child(ui::mono(f.note(), 9.0).opacity(0.7))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_file_menu();
                            this.start_export(i, f, cx);
                        })),
                );
            }
            list.child(div().h(px(1.0)).mx(px(6.0)).my(px(2.0)).bg(line(0.10)))
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(6.0))
                        .flex()
                        .gap(px(6.0))
                        .child(ui::mono("to", 9.0).flex_none().text_color(c(TEXT_4)))
                        .child({
                            // The end of the path says where it lands; a
                            // long one keeps its end and the tip has all.
                            const ROOM: usize = 24;
                            let n = dir.chars().count();
                            let shown = if n > ROOM {
                                let tail: String = dir.chars().skip(n - (ROOM - 1)).collect();
                                format!("…{tail}")
                            } else {
                                dir.clone()
                            };
                            let full = dir.clone();
                            ui::probe(div(), ui::Probe::Clip, "export-dir")
                                .id("export-dir")
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(ui::mono(shown, 9.0).text_color(c(TEXT_2)))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| ui::Tip(full.clone().into(), "".into())).into()
                                })
                        }),
                )
        });
        // Keep the float inside the window.
        let scale = self.scale as f32;
        let (win_w, win_h) = (
            self.frame_size.0 as f32 / scale,
            self.frame_size.1 as f32 / scale,
        );
        // The main menu stays where it opened; a submenu goes to whichever
        // side has room, level with the row that opened it, and never
        // pushes the main menu (it used to jump left when one opened).
        let rows = 6 + unassigned as usize;
        let main_h = 8.0 + rows as f32 * 32.0 + 5.0;
        let x = menu.at.0.min(win_w - 210.0 - 8.0).max(8.0);
        let y = menu.at.1.min(win_h - main_h - 8.0).max(8.0);
        let (sub_w, sub_h, row) = match menu.sub {
            Some(Sub::Export) => (230.0, 8.0 + Format::ALL.len() as f32 * 36.0 + 30.0, 3.0),
            Some(Sub::Subject) => (160.0, 8.0 + ws.subjects().len() as f32 * 32.0, 4.0),
            None => (0.0, 0.0, 0.0),
        };
        let sub_x = if x + 214.0 + sub_w <= win_w - 8.0 {
            x + 214.0
        } else {
            (x - 4.0 - sub_w).max(8.0)
        };
        let sub_y = (y + 4.0 + row * 32.0 - 4.0)
            .min(win_h - sub_h - 8.0)
            .max(8.0);
        let float = |d: gpui::Stateful<Div>, fx: f32, fy: f32| {
            div().absolute().left(px(fx)).top(px(fy)).child(d)
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("file-menu-dismiss")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.close_file_menu();
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                this.close_file_menu();
                                cx.notify();
                            }),
                        ),
                )
                .child(float(main, x, y))
                .children(sub.map(|d| float(d, sub_x, sub_y)))
                .children(subjects.map(|d| float(d, sub_x, sub_y))),
        )
    }

    /// Show entry `i` beside the open image (PAIR), crosshair and zoom
    /// linked.
    pub(crate) fn pair_with(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(e) = self
            .nav
            .ws
            .as_ref()
            .and_then(|ws| ws.images.get(i))
            .cloned()
        else {
            return;
        };
        let volume = match &e.dicom {
            Some(series) => vb_app::dicom::read(series, |_| {}),
            None => vb_app::volumes::read_frame(&e.path, 0),
        };
        match volume {
            Ok(v) => {
                self.pair_file = match (&e.dicom, &self.image_path) {
                    (None, Some(image)) => Some((image.clone(), e.path.clone(), e.name.stem.clone())),
                    _ => None,
                };
                let path = e.dicom.is_none().then(|| e.path.clone());
                self.show_pair(e.name.stem.clone(), std::sync::Arc::new(v), path);
                self.set_arrangement(vb_app::Arrangement::Pair, cx);
                self.dirty = true;
                cx.notify();
            }
            Err(err) => {
                let prefix = self.tr("无法并排：", "Could not compare: ");
                self.show_toast(format!("{prefix}{err}"), false, cx);
            }
        }
    }

    /// Progress of an export, for the status line.
    pub(crate) fn export_progress(&self) -> Option<f32> {
        self.nav
            .exporting
            .as_ref()
            .map(|e| e.progress.load(Ordering::Relaxed) as f32 / 1000.0)
    }
}

/// Not an image, yet a layer: a surface or mesh, a per-vertex map, an
/// annotation.
fn layers_onto_surface(e: &vb_app::files::Entry) -> bool {
    use vb_app::files::Class;
    let lower = e.path.to_string_lossy().to_ascii_lowercase();
    match e.class {
        Class::Surface | Class::Mesh | Class::SurfaceMap => true,
        Class::Label => {
            lower.ends_with(".annot")
                || lower.ends_with(".label")
                || lower.ends_with(".label.gii")
                || lower.ends_with(".dlabel.nii")
        }
        _ => false,
    }
}
