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
    /// DICOM and FreeSurfer have nothing "to do": a count instead of dots
    /// (`12 SERIES`, `4 SURFACES`).
    pub count: Option<String>,
    pub when: u64,
}

fn info(r: &vb_app::recent::Recent) -> RecentInfo {
    let name = r.path.file_name().map_or_else(
        || r.path.display().to_string(),
        |n| n.to_string_lossy().to_string(),
    );
    if r.path.is_dir() && vb_app::files::is_freesurfer_subject(&r.path) {
        let n =
            vb_mesh::freesurfer::FreeSurferSubject::open(&r.path).map_or(0, |s| s.surfaces().len());
        return RecentInfo {
            path: r.path.clone(),
            kind: "fs",
            name,
            dots: Vec::new(),
            count: Some(format!(
                "{n} {}",
                if n == 1 { "surface" } else { "surfaces" }
            )),
            when: r.when,
        };
    }
    if r.path.is_dir() {
        let ws = Workspace::scan_folder(&r.path);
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
            kind: match ws.kind {
                vb_app::files::Kind::Bids { .. } => "bids",
                vb_app::files::Kind::Dicom => "dicom",
                vb_app::files::Kind::Folder => "folder",
                vb_app::files::Kind::FreeSurfer => "fs",
            },
            name: ws.title(),
            count: (ws.kind == vb_app::files::Kind::Dicom).then(|| {
                let n = ws.images.len();
                format!("{n} series")
            }),
            dots,
            when: r.when,
        }
    } else {
        RecentInfo {
            path: r.path.clone(),
            kind: if vb_app::watch::is_mesh_file(&r.path) {
                "mesh"
            } else {
                "file"
            },
            name,
            dots: Vec::new(),
            count: None,
            when: r.when,
        }
    }
}

/// The same landing layout at every window size. The reveal follows the
/// viewport directly, so reversing a resize reverses the fade immediately.
pub(super) struct StartLayout {
    pub reveal: f32,
    pub recent_reveal: f32,
    pub recent_width: f32,
    pub recent_space: f32,
    pub pad: f32,
    pub pitch: f32,
    pub left: f32,
    pub actions_max: f32,
}

impl StartLayout {
    pub fn new(width: f32, height: f32) -> Self {
        let glide = |t: f32| vb_app::ease::GLIDE.at(f64::from(t)) as f32;
        let progress = ((width - 700.0) / 180.0).min((height - 500.0) / 120.0);
        let reveal = glide(progress);
        // Keep the entire Recent panel visible until it has faded away.
        let recent_reveal = glide((progress - 0.45) / 0.55);
        let recent_width = start_motion::recent_width(width);
        let recent_space = (recent_width + 8.0) * glide(progress / 0.45);
        let room = glide((height - 620.0) / 140.0);
        let pad = 28.0 + 20.0 * room;
        let left = width - 16.0 - recent_space;
        let pitch = (6.0 + 3.0 * room)
            .min((left - 2.0 * pad) / vb_app::wordmark::COLS as f32)
            .max(1.0);
        let actions_max = (width - recent_width - 80.0).clamp(440.0, 620.0);
        Self {
            reveal,
            recent_reveal,
            recent_width,
            recent_space,
            pad,
            pitch,
            left,
            actions_max,
        }
    }
}

impl VoxelBase {
    pub(super) fn recent_entries() -> Vec<RecentInfo> {
        vb_app::recent::load(&vb_app::recent::default_path())
            .iter()
            .map(info)
            .collect()
    }

    /// Load the recent list and describe each entry on a worker thread.
    pub(crate) fn load_recents(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(Self::recent_entries());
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

    /// Open a folder, NIfTI file, or DICOM series via one of its files.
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
        self.leave_file_filter();
        self.nav.open = false;
        self.nav.drawer_run = None;
        self.request_open(path.to_path_buf(), seg.unwrap_or(SegChoice::Default), cx);
    }

    pub(crate) fn open_file_prompt(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                self.tr("打开影像或表面", "Open an image or a surface")
                    .into(),
            ),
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
        // Sorted first (ffs_viewer's sort_dropped): a folder becomes the
        // workspace; with an image open, files and meshes are added to it
        // as layers.
        let d = vb_app::watch::sort_dropped(paths);
        let open_doc = !self.start && self.image_path.is_some();
        let meshes: Vec<PathBuf> = d
            .layers
            .iter()
            .map(|(p, _)| p.clone())
            .filter(|p| vb_app::watch::is_mesh_file(p))
            .collect();
        // Meshes alone: an image goes under them, it does not join as a
        // layer (board MeshAlone 02 A); the meshes come along.
        if open_doc
            && self.viewer.mesh_only
            && d.subjects.is_empty()
            && d.dirs.is_empty()
            && let Some(image) = d.images.first()
        {
            self.nav.pending_meshes.clear();
            self.open_path(image, cx);
            return;
        }
        // Nothing open: dropped meshes open on their own (01 A, 03 A).
        if !open_doc
            && !meshes.is_empty()
            && d.subjects.is_empty()
            && d.dirs.is_empty()
            && d.images.is_empty()
        {
            self.open_meshes(&meshes, cx);
            return;
        }
        // With an image open, dropped files go into WORKSPACE as blocks
        // and the screen stays as it is (board SegLayer 04 A); a block
        // dragged onto the views is a layer. What lives on something else
        // attaches to it: a surface's map or labels to the surface, a
        // segmentation on the image's grid to the image.
        if open_doc && d.subjects.is_empty() && d.dirs.is_empty() {
            use vb_app::files::Class;
            let mut blocks = Vec::new();
            let mut attached = 0;
            for p in &d.images {
                let seg = p
                    .file_name()
                    .and_then(|n| vb_app::files::Name::parse(&n.to_string_lossy()))
                    .is_some_and(|n| vb_app::files::is_segmentation(&n));
                // Never over unsaved edits; off the image's grid it is a
                // block like any image.
                if seg && !self.unsaved() {
                    self.use_labels(super::nav::SegChoice::File(p.clone()));
                    if self.labels_path.as_ref() == Some(p) {
                        self.viewer.notice = None;
                        self.set_seg_show(vb_app::laid::SegShow::Fill, cx);
                        attached += 1;
                        continue;
                    }
                    self.viewer.notice = None;
                }
                blocks.push(p.clone());
            }
            for (p, class) in &d.layers {
                match class {
                    Class::Surface | Class::Mesh if self.nav.ws.is_some() => blocks.push(p.clone()),
                    _ => attached += self.add_layer_file(p, *class, cx) as usize,
                }
            }
            if !blocks.is_empty() && self.nav.ws.is_some() {
                blocks.sort_by(|a, b| {
                    vb_app::files::natural_cmp(&a.to_string_lossy(), &b.to_string_lossy())
                });
                self.desk_put(blocks, super::desk::Put::Add, cx);
                self.changed(cx);
                return;
            }
            for p in &blocks {
                attached += self.add_layer_file(p, Class::Volume, cx) as usize;
            }
            if attached > 0 {
                self.changed(cx);
                return;
            }
        }
        let Some(p) = d
            .subjects
            .first()
            .or(d.dirs.first())
            .or(d.images.first())
            .cloned()
        else {
            self.show_toast(
                self.tr(
                    "请选择影像、表面或文件夹",
                    "Choose an image, a surface or a folder.",
                )
                .into(),
                false,
                cx,
            );
            return;
        };
        self.open_path(&p, cx);
    }

    /// The start screen (nothing open, no folder).
    pub(crate) fn start_screen(
        &self,
        background: super::start_motion::Background,
        cx: &mut Context<Self>,
    ) -> Div {
        let scale = self.scale.max(0.1) as f32;
        let layout = StartLayout::new(
            self.frame_size.0 as f32 / scale,
            self.frame_size.1 as f32 / scale,
        );
        let reveal = layout.reveal;
        let dots = background.dots;
        let root = div()
            .absolute()
            .inset_0()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        use vb_app::dots::Form;
                        for p in dots.iter() {
                            ui::paint_dot(
                                window,
                                bounds.origin,
                                (p.x, p.y),
                                p.radius * 2.0,
                                Form::default(),
                                ca(TEXT, p.alpha),
                            );
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .p(px(8.0))
            .pt(px(8.0 + self.top_inset as f32))
            .flex()
            .flex_col();
        let action = |id: &'static str,
                      title: &'static str,
                      key: &'static str,
                      text: &'static str,
                      primary: bool| {
            ui::hit(id)
                .flex_1()
                .min_w(px(220.0))
                .min_h(px(52.0 + 44.0 * reveal))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(8.0 * reveal))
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
                        .when(reveal > 0.0, |d| {
                            d.child(div().flex_1())
                                .child(ui::mono(key, 10.0).opacity(0.6 * reveal))
                        }),
                )
                .when(reveal > 0.0, |d| {
                    d.child(
                        div()
                            .h(px(36.0 * reveal))
                            .overflow_hidden()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .opacity(0.75 * reveal)
                            .child(ui::prose(text)),
                    )
                })
        };
        let actions = div()
            .flex()
            .flex_wrap()
            .gap(px(8.0))
            .max_w(px(layout.actions_max))
            .child(
                action(
                    "st-folder",
                    "OPEN FOLDER",
                    "⌘⇧O",
                    self.tr(
                        "BIDS 数据集或任意文件夹，逐个分割其中的图像。",
                        "Open a BIDS dataset or any folder to segment its images.",
                    ),
                    true,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_folder(cx))),
            )
            .child(
                action(
                    "st-file",
                    "OPEN FILE",
                    "⌘O",
                    self.tr(
                        "打开影像，自动载入已有分割。支持 NIfTI、DICOM、MGH、AFNI、MINC 等。",
                        "Open NIfTI, DICOM, MGH, AFNI, MINC and more. Matching segmentations load automatically.",
                    ),
                    false,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_file_prompt(cx))),
            );
        let left = ui::probe(div(), ui::Probe::Region, "start-left")
            .flex_1()
            .min_w_0()
            .p(px(layout.pad))
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(24.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.0 * reveal))
                    .child(self.wordmark_sized(
                        "wordmark-big",
                        layout.pitch,
                        layout.pitch * 0.76,
                        cx,
                    ))
                    .when(reveal > 0.0, |d| {
                        d.child(
                            div()
                                .opacity(reveal)
                                .text_size(px(22.0))
                                .line_height(px(31.0))
                                .child(self.tr(
                                    "高性能神经影像平台",
                                    "High-performance neuroimaging platform",
                                )),
                        )
                        .child(
                            ui::mono("VIEW / DRAW / COLLABORATE", 10.0)
                                .text_color(c(TEXT_4))
                                .opacity(reveal),
                        )
                    }),
            )
            .child(actions);
        let content = div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(self.stage.start_left.on(left));
        if reveal == 0.0 {
            return root.pb(px(46.0)).child(content);
        }
        let content = content.child(
            div()
                .flex_none()
                .flex()
                .w(px(layout.recent_space))
                .opacity(layout.recent_reveal)
                .when(layout.recent_reveal > 0.0, |d| {
                    d.pl(px(8.0))
                        .child(self.stage.start_recent.on(self.start_recent(
                            layout.recent_width,
                            background.glass,
                            cx,
                        )))
                }),
        );
        let footer = ui::probe(div(), ui::Probe::Region, "start-footer")
            .h(px(30.0))
            .flex_none()
            .pl(px(4.0))
            .pr(px(14.0))
            .flex()
            .items_center()
            .gap(px(18.0))
            .text_color(c(TEXT_3))
            // Language and motion (the rail's menu; the start page has no rail).
            .child(div().mr(px(-10.0)).child(self.start_menu_button(cx)))
            .child(ui::mono(
                format!("voxelbase {}", env!("CARGO_PKG_VERSION")),
                11.0,
            ))
            .child(div().flex_1())
            // Drop works anywhere: said once, down here.
            .child(ui::mono("drop a file or folder", 11.0))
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
        root.gap(px(8.0)).child(content).child(
            div()
                .flex_none()
                .opacity(reveal)
                .child(self.stage.start_footer.on(footer)),
        )
    }

    fn start_recent(
        &self,
        recent_width: f32,
        glass: Arc<RenderImage>,
        cx: &mut Context<Self>,
    ) -> Div {
        let now = vb_app::now_secs();
        // Where the glass is painted, for the list's edge fades.
        let panel = std::rc::Rc::new(std::cell::Cell::new(None));
        let (glass_under, panel_at) = (glass.clone(), panel.clone());
        let mut recent = ui::probe(div(), ui::Probe::Panel, "start-recent")
            .relative()
            .rounded(px(8.0))
            .w(px(recent_width))
            .flex_none()
            .min_h_0()
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        panel_at.set(Some(bounds));
                        let _ = window.paint_image(bounds, bounds, px(8.0).into(), glass, 0, false);
                    },
                )
                .absolute()
                .inset_0(),
            )
            .children(self.start_nearby(cx))
            .child(
                div()
                    .flex()
                    .text_color(c(TEXT_3))
                    .child(ui::mono("recent", 11.0))
                    .child(div().flex_1())
                    .child(ui::mono("⌘1–9", 11.0)),
            );
        if self.recents.is_empty() {
            recent = recent.child(div().text_size(px(12.0)).text_color(c(TEXT_3)).child(
                ui::prose(self.tr(
                    "打开过的文件夹和文件会出现在这里。",
                    "Recently opened files and folders will appear here.",
                )),
            ));
        }
        // More entries than fit: the list scrolls under its title.
        let mut list = ui::probe(div(), ui::Probe::Scroll, "start-recent-list")
            .id("start-recent-list")
            .relative()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.start_scroll)
            .flex()
            .flex_col()
            .gap(px(8.0));
        for (k, r) in self.recents.iter().enumerate() {
            let p = r.path.clone();
            // Older cards are dimmer (board Idle 05 A): past the short
            // clock, then in the long clock's last month; under the
            // pointer, the time says how long it is still kept.
            let fade = vb_app::recent::fade(r.when, now);
            let when = if fade > 0 && self.nav.recent_hover == Some(k) {
                let n = vb_app::recent::days_left(r.when, now);
                if vb_app::i18n::english() {
                    format!("kept {n} more days")
                } else {
                    format!("还会记住 {n} 天")
                }
            } else {
                ago_short(r.when, now)
            };
            list = list.child(
                ui::hit(SharedId(format!("recent-{k}")))
                    .opacity(match fade {
                        0 => 1.0,
                        1 => 0.72,
                        _ => 0.45,
                    })
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            this.nav.recent_hover = Some(k);
                        } else if this.nav.recent_hover == Some(k) {
                            this.nav.recent_hover = None;
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            this.nav.recent_menu = Some((
                                k,
                                (f32::from(ev.position.x) + 2.0, f32::from(ev.position.y) + 2.0),
                            ));
                            cx.notify();
                        }),
                    )
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(line(0.10))
                    .bg(ca(INK, 0.17))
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
                            .child(match &r.count {
                                Some(n) => ui::mono(n.clone(), 10.0)
                                    .text_color(c(TEXT_3))
                                    .into_any_element(),
                                // 30 dots of 5 px, 3 px apart, fill 237 of
                                // the 240 px column.
                                None => ui::field(vb_app::dots::DotField::cells(
                                    r.dots.iter().take(44).map(|&s| match s {
                                        2 => vb_app::dots::ON,
                                        1 => vb_app::dots::DIM,
                                        _ => vb_app::dots::OFF,
                                    }),
                                    30,
                                ))
                                .gap(3.0)
                                .into_any_element(),
                            })
                            .child(div().flex_1())
                            .child(ui::mono(when, 10.0).text_color(c(TEXT_3))),
                    )
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.open_path(&p, cx)),
                    ),
            );
        }
        if !self.recents.is_empty() {
            // Both edges fade wherever there is more beyond.
            let list = div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(list)
                .children(ui::scroll_edges(
                    &self.start_scroll,
                    "start-recent-list",
                    ui::Under::Image {
                        image: glass_under,
                        panel,
                        radius: 8.0,
                    },
                ));
            recent = recent.child(list);
        }
        recent
    }

    /// NEARBY above RECENT (board Share 03): one row a share heard on the
    /// network, only while there is one. Pointing shows “knock”; knocking,
    /// the row waits in place.
    fn start_nearby(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.collab_on() {
            return None;
        }
        let knocking = self
            .fetching
            .as_ref()
            .and_then(|_| self.joined_share.clone());
        let mut shares = self.nearby.as_ref().map(|n| n.shares()).unwrap_or_default();
        if let Some(k) = &knocking
            && !shares.iter().any(|s| s.key == k.key && s.room == k.room)
        {
            shares.insert(0, k.clone());
        }
        if shares.is_empty() {
            return None;
        }
        let mut d = div().flex().flex_col().gap(px(2.0)).pb(px(6.0)).child(
            div()
                .flex()
                .text_color(c(TEXT_3))
                .child(ui::mono("nearby", 11.0)),
        );
        for (i, s) in shares.into_iter().enumerate() {
            let waiting = knocking
                .as_ref()
                .is_some_and(|k| k.key == s.key && k.room == s.room);
            let group = SharedString::from(format!("start-nearby-{i}"));
            let p = vb_app::peer_color(s.author);
            let dot = ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32;
            let state: AnyElement = if waiting {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::waiting_dots(3, 3.0, 3.0, true))
                    .child(
                        ui::mono(
                            if vb_app::i18n::english() {
                                format!("waiting for {}", s.name)
                            } else {
                                format!("等 {} 同意", s.name)
                            },
                            10.0,
                        )
                        .text_color(c(TEXT_3)),
                    )
                    .into_any_element()
            } else {
                div()
                    .opacity(0.0)
                    .group_hover(group.clone(), |st| st.opacity(1.0))
                    .child(ui::mono(self.tr("敲门 ›", "Knock ›"), 10.0).text_color(c(TEXT)))
                    .into_any_element()
            };
            let share = s.clone();
            d = d.child(
                ui::hit(group.clone())
                    .group(group.clone())
                    .h(px(30.0))
                    .px(px(8.0))
                    .mx(px(-8.0))
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .when(!waiting, |r| r.cursor_pointer().hover(|st| st.bg(line(0.06))))
                    .child(ui::dot(c(dot), 7.0))
                    .child(ui::mono(s.name.clone(), 11.0).flex_none().text_color(c(TEXT)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(ui::mono(s.subject.clone(), 11.0).text_color(c(TEXT_3))),
                    )
                    .child(state)
                    .when(!waiting, |r| {
                        r.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.join_share(share.clone(), cx)
                        }))
                    }),
            );
        }
        Some(d)
    }

    /// Where the views go, while the first image of a folder opens.
    pub(crate) fn loading_panel(&self, layout: &Layout) -> Div {
        let s = self.scale as f32;
        // The box around every pane that has room (a pane can be empty:
        // the 3D one when there is nothing to draw), out to the inspector.
        let panes = layout.frames.iter().filter(|f| f.w > 0 && f.h > 0);
        let x0 = panes.clone().map(|f| f.x).min().unwrap_or(0);
        let y0 = panes.clone().map(|f| f.y).min().unwrap_or(0);
        let y1 = panes.clone().map(|f| f.y + f.h).max().unwrap_or(0);
        // Beside the idle column (board ColumnIdle) it keeps to the views.
        let x1 = if self.idle_column() {
            panes.map(|f| f.x + f.w).max().unwrap_or(0)
        } else {
            layout.inspector.x + layout.inspector.w
        };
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
            .left(px(x0 as f32 / s))
            .top(px(y0 as f32 / s))
            // Saturating: the first frame has a 0×0 window.
            .w(px(x1.saturating_sub(x0) as f32 / s))
            .h(px(y1.saturating_sub(y0) as f32 / s))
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
                d.child(
                    ui::field(vb_app::dots::DotField::bar(n, p))
                        .dot(6.0)
                        .gap(4.0),
                )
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
