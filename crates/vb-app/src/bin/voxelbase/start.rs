//! Start screen (nothing open yet), the loading panel while the first image
//! of a folder opens, recent workspaces, and opening by file dialog or by
//! dropping files on the window.

use std::path::{Path, PathBuf};

use super::*;
use nav::SegChoice;
use vb_app::files::Workspace;

/// What the start screen shows for a recent entry.
#[derive(Clone)]
pub(crate) struct RecentInfo {
    pub path: PathBuf,
    pub kind: &'static str,
    pub name: String,
    /// 2 edited, 1 labelled, 0 to do: one per subject (BIDS) or image.
    pub dots: Vec<u8>,
    pub when: u64,
}

fn info(r: &vb_app::recent::Recent) -> RecentInfo {
    let name = r.path.file_name().map_or_else(
        || r.path.display().to_string(),
        |n| n.to_string_lossy().to_string(),
    );
    if r.path.is_dir() {
        let ws = Workspace::scan(&r.path);
        let st = |e: &vb_app::files::Entry| {
            if e.edited().is_some() {
                2
            } else if e.segmentations.is_empty() {
                0
            } else {
                1
            }
        };
        let dots = if ws.is_bids() {
            ws.groups()
                .iter()
                .map(|(_, idx)| idx.iter().map(|&i| st(&ws.images[i])).max().unwrap_or(0))
                .collect()
        } else {
            ws.images.iter().map(st).collect()
        };
        RecentInfo {
            path: r.path.clone(),
            kind: if ws.is_bids() { "bids" } else { "folder" },
            name: ws.title(),
            dots,
            when: r.when,
        }
    } else {
        RecentInfo {
            path: r.path.clone(),
            kind: "file",
            name,
            dots: Vec::new(),
            when: r.when,
        }
    }
}

impl VoxelBase {
    /// Load the recent list and describe each entry on a worker thread.
    pub(crate) fn load_recents(&mut self, cx: &mut Context<Self>) {
        let list = vb_app::recent::load(&vb_app::recent::default_path());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(list.iter().map(info).collect::<Vec<_>>());
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                match rx.try_recv() {
                    Ok(v) => {
                        let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                            this.recents = v;
                            cx.notify();
                        });
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    Err(_) => break,
                }
            }
        })
        .detach();
    }

    pub(crate) fn remember(&self, path: &Path) {
        let _ = vb_app::recent::touch(&vb_app::recent::default_path(), path, vb_app::now_secs());
    }

    /// Open a folder (navigator + first image to do) or a NIfTI file.
    pub(crate) fn open_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.open_path_with(path, None, cx)
    }

    /// [`Self::open_path`] with an explicit segmentation for a file.
    pub(crate) fn open_path_with(
        &mut self,
        path: &Path,
        seg: Option<SegChoice>,
        cx: &mut Context<Self>,
    ) {
        let root = vb_app::files::workspace_root(path);
        let ws = Workspace::scan(&root);
        let target = if path.is_dir() {
            ws.images
                .iter()
                .find(|e| e.edited().is_none())
                .or(ws.images.first())
                .map(|e| e.path.clone())
        } else {
            Some(path.to_path_buf())
        };
        self.nav.open = path.is_dir() || ws.images.len() > 1;
        self.nav.expanded.clear();
        self.nav.ws = Some(ws);
        self.remember(path);
        self.dirty = true;
        match target {
            Some(t) => self.request_open(t, seg.unwrap_or(SegChoice::Default), cx),
            None => self.show_toast("这个文件夹里没有 NIfTI 图像".into(), false, cx),
        }
        cx.notify();
    }

    pub(crate) fn open_file_prompt(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("打开图像".into()),
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            if let Some(p) = paths.into_iter().next() {
                let _ = this.update(cx, |this: &mut VoxelBase, cx| this.open_path(&p, cx));
            }
        })
        .detach();
    }

    /// Files or folders dropped on the window.
    pub(crate) fn open_dropped(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let Some(p) = paths.iter().find(|p| {
            p.is_dir()
                || vb_app::files::Name::parse(&p.file_name().unwrap_or_default().to_string_lossy())
                    .is_some()
        }) else {
            self.show_toast("只能打开 NIfTI 文件或文件夹".into(), false, cx);
            return;
        };
        self.open_path(&p.clone(), cx);
    }

    /// The full start screen (nothing open, no folder).
    pub(crate) fn start_screen(&self, cx: &mut Context<Self>) -> Div {
        let gpu = match &self.backend {
            Backend::Gpu(r, ..) => format!(
                "gpu · {}",
                r.adapter_info()
                    .name
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
            ),
            Backend::Cpu => "cpu renderer".into(),
        };
        let header = ui::glass(8.0)
            .h(px(52.0))
            .flex_none()
            .px(px(16.0))
            .flex()
            .items_center()
            .gap(px(16.0))
            .child(ui::mono("no file open", 11.0).text_color(c(TEXT_3)))
            .child(div().flex_1())
            .child(ui::mono(gpu, 11.0).text_color(c(TEXT_3)));
        let action = |id: &'static str,
                      title: &'static str,
                      key: &'static str,
                      text: &'static str,
                      primary: bool| {
            div()
                .id(id)
                .flex_1()
                .min_w(px(220.0))
                .min_h(px(96.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .when(primary, |d| {
                    d.bg(c(TEXT))
                        .text_color(c(INK))
                        .hover(|s| s.bg(c(0xFFFFFF)))
                })
                .when(!primary, |d| {
                    d.border_1()
                        .border_color(line(0.16))
                        .text_color(c(TEXT))
                        .hover(|s| s.bg(line(0.06)).border_color(line(0.28)))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(ui::mono(title, 12.0))
                        .child(div().flex_1())
                        .child(ui::mono(key, 10.0).opacity(0.6)),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .opacity(0.75)
                        .child(text),
                )
        };
        let actions = div()
            .flex()
            .flex_wrap()
            .gap(px(8.0))
            .max_w(px(620.0))
            .child(
                action(
                    "st-folder",
                    "OPEN FOLDER",
                    "⌘⇧O",
                    "BIDS 数据集或任意文件夹，逐个分割其中的图像。",
                    true,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_folder(cx))),
            )
            .child(
                action(
                    "st-file",
                    "OPEN FILE",
                    "⌘O",
                    "单个 NIfTI；同名分割和我们的编辑会自动载入。",
                    false,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_file_prompt(cx))),
            )
            .child(
                action(
                    "st-phantom",
                    "TRY THE PHANTOM",
                    "",
                    "合成 MP2RAGE 体模，熟悉工具不需要数据。",
                    false,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.start = false;
                    this.dirty = true;
                    cx.notify();
                })),
            );
        let left = div()
            .flex_1()
            .min_w_0()
            .p(px(48.0))
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(24.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(0.16))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(24.0))
                    .child(self.wordmark_sized("wordmark-big", 9.0, 7.0, cx))
                    .child(
                        div()
                            .text_size(px(22.0))
                            .line_height(px(31.0))
                            .child("7T 皮层分层分割，一起做。"),
                    )
                    .child(
                        ui::mono("hover the mark · it rearranges itself", 11.0)
                            .text_color(c(TEXT_4)),
                    ),
            )
            .child(actions)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_color(c(TEXT_3))
                    .child(
                        div()
                            .flex()
                            .gap(px(3.0))
                            .children((0..3).map(|_| ui::dot(c(TEXT_3), 4.0))),
                    )
                    .child(ui::mono("drop a nifti or a folder anywhere", 11.0)),
            );
        let now = vb_app::now_secs();
        let mut recent = ui::glass(8.0)
            .w(px(460.0))
            .flex_none()
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .text_color(c(TEXT_3))
                    .child(ui::mono("recent", 11.0))
                    .child(div().flex_1())
                    .child(ui::mono("⌘1–9", 11.0)),
            );
        if self.recents.is_empty() {
            recent = recent.child(
                div()
                    .text_size(px(12.0))
                    .text_color(c(TEXT_3))
                    .child("打开过的文件夹和文件会出现在这里。"),
            );
        }
        for (k, r) in self.recents.iter().enumerate() {
            let p = r.path.clone();
            recent = recent.child(
                div()
                    .id(SharedId(format!("recent-{k}")))
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(line(0.10))
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.05)).border_color(line(0.24)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(ui::dots(format!("{}", k + 1), 14.0).text_color(c(TEXT_4)))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .overflow_hidden()
                                    .child(r.name.clone()),
                            )
                            .child(div().flex_1())
                            .child(
                                ui::mono(r.kind, 9.0)
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(3.0))
                                    .border_1()
                                    .border_color(line(0.2)),
                            ),
                    )
                    .child(
                        div()
                            .font_family(ui::MONO)
                            .text_size(px(10.0))
                            .text_color(c(TEXT_4))
                            .overflow_hidden()
                            .child(nav::short_path(&r.path)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(3.0))
                                    .max_w(px(240.0))
                                    .children(r.dots.iter().take(44).map(|&s| {
                                        ui::dot(
                                            match s {
                                                2 => c(TEXT),
                                                1 => ca(TEXT, 0.45),
                                                _ => line(0.16),
                                            },
                                            5.0,
                                        )
                                    })),
                            )
                            .child(div().flex_1())
                            .child(ui::mono(ago_short(r.when, now), 10.0).text_color(c(TEXT_3))),
                    )
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.open_path(&p, cx)),
                    ),
            );
        }
        let footer = div()
            .h(px(30.0))
            .flex_none()
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(18.0))
            .border_1()
            .border_color(line(0.08))
            .rounded(px(6.0))
            .text_color(c(TEXT_3))
            .child(ui::mono(
                format!("voxelbase {}", env!("CARGO_PKG_VERSION")),
                11.0,
            ))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(ui::mono("⌘o", 11.0).text_color(c(TEXT)))
                    .child(ui::mono("open", 11.0)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(ui::mono("⌘⇧o", 11.0).text_color(c(TEXT)))
                    .child(ui::mono("folder", 11.0)),
            );
        div()
            .absolute()
            .inset_0()
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(8.0))
                    .child(left)
                    .child(recent),
            )
            .child(footer)
    }

    /// Where the views go, while the first image of a folder opens.
    pub(crate) fn loading_panel(&self, layout: &Layout) -> Div {
        let s = self.scale as f32;
        let (f0, f3) = (layout.frames[0], layout.frames[3]);
        let x1 = layout.inspector.x + layout.inspector.w;
        let (p, name) = match &self.nav.opening {
            Some(o) => (
                o.progress.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0,
                o.path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default(),
            ),
            None => (0.0, String::new()),
        };
        let n = 32;
        div()
            .absolute()
            .left(px(f0.x as f32 / s))
            .top(px(f0.y as f32 / s))
            // Saturating: the first frame has a 0×0 window.
            .w(px(x1.saturating_sub(f0.x) as f32 / s))
            .h(px((f3.y + f3.h).saturating_sub(f0.y) as f32 / s))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(0.10))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.0))
            .child(
                ui::mono(
                    if self.nav.opening.is_some() {
                        "opening"
                    } else {
                        "choose an image"
                    },
                    11.0,
                )
                .text_color(c(TEXT_3)),
            )
            .child(div().text_size(px(16.0)).child(name))
            .when(self.nav.opening.is_some(), |d| {
                d.child(div().flex().gap(px(4.0)).children((0..n).map(|k| {
                    ui::dot(
                        if (k as f32 + 0.5) / n as f32 <= p {
                            c(TEXT)
                        } else {
                            line(0.16)
                        },
                        6.0,
                    )
                })))
                .child(ui::dots(format!("{:.0}%", p * 100.0), 18.0).text_color(c(TEXT)))
                .child(
                    ui::mono(
                        "first open builds the brick cache · next time is instant",
                        10.0,
                    )
                    .text_color(c(TEXT_4)),
                )
            })
    }
}
