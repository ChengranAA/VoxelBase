//! Several folders in the sidebar (board Folders): 01 A each folder a
//! section (no section head while only one is open); 02 A subfolders as a
//! tree, a chain of single subfolders as one row; 03 A a DICOM study
//! follows its folder; 04 each folder keeps its own saves and looks; 05
//! any folder can be unloaded (taken off the sidebar, nothing deleted).
//!
//! The folder holding the open image is `nav.ws`, so everything that
//! works on "the workspace" (saving, pairing, laid layers) works on the
//! image's own folder; the others wait in `nav.more`.

use super::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use vb_app::files::{FolderNode, Workspace};

/// The `nav.expanded` key of a group (subject or folder) in a folder.
pub(crate) fn fold_key(root: &Path, key: &str) -> String {
    format!("{}\u{1f}{key}", root.display())
}

/// Characters of a folder row's name at the first level.
const TREE_CHARS: usize = 28;

/// Indent of a folder level: at most three levels, deeper only the path
/// grows (02 A).
fn indent(level: usize) -> f32 {
    14.0 * level.min(2) as f32
}

fn visible_total(node: &FolderNode, visible: &BTreeSet<usize>) -> usize {
    node.images.iter().filter(|i| visible.contains(i)).count()
        + node
            .children
            .iter()
            .map(|c| visible_total(c, visible))
            .sum::<usize>()
}

/// The first image of a folder worth opening (as opening the folder would).
fn first_image(ws: &Workspace) -> Option<PathBuf> {
    ws.images
        .iter()
        .find(|e| e.issue().is_none() && e.class.opens())
        .map(|e| e.path.clone())
}

impl VoxelBase {
    /// The open folders in sidebar order: (slot, folder, holds the open
    /// image).
    pub(crate) fn folders(&self) -> Vec<(usize, &Workspace, bool)> {
        let mut out = Vec::new();
        for (slot, root) in self.nav.order.iter().enumerate() {
            if let Some(ws) = self.nav.ws.as_ref().filter(|w| &w.root == root) {
                out.push((slot, ws, true));
            } else if let Some(ws) = self.nav.more.iter().find(|w| &w.root == root) {
                out.push((slot, ws, false));
            }
        }
        if let Some(ws) = &self.nav.ws
            && !out.iter().any(|(_, _, active)| *active)
        {
            out.insert(0, (usize::MAX, ws, true));
        }
        out
    }

    /// Keep the sidebar order in step with the open folders.
    pub(crate) fn sync_folders(&mut self) {
        let roots: Vec<PathBuf> = self
            .nav
            .ws
            .iter()
            .chain(&self.nav.more)
            .map(|w| w.root.clone())
            .collect();
        self.nav.order.retain(|r| roots.contains(r));
        for r in roots {
            if !self.nav.order.contains(&r) {
                self.nav.order.push(r);
            }
        }
    }

    /// A folder scanned by opening something outside the open folders:
    /// it replaces them all, as ever (adding is `add_folder`).
    pub(crate) fn take_workspace(&mut self, ws: Workspace) {
        let same = self
            .nav
            .ws
            .as_ref()
            .is_some_and(|c| c.root == ws.root && c.kind == ws.kind);
        if !same {
            self.nav.more.clear();
            self.nav.folded.clear();
            self.nav.last.clear();
            self.nav.query.clear();
            self.nav.filter = 0;
            self.nav.expanded.clear();
        }
        self.nav.ws = Some(ws);
        self.sync_folders();
    }

    /// The image just opened lies in another open folder: that folder
    /// becomes the image's own; a folder being unloaded goes.
    pub(crate) fn follow_image(&mut self, path: &Path) {
        let here = self.nav.ws.as_ref().is_some_and(|w| w.find(path).is_some());
        if !here && let Some(k) = self.nav.more.iter().position(|w| w.find(path).is_some()) {
            let w = self.nav.more.remove(k);
            if let Some(old) = self.nav.ws.replace(w) {
                self.nav.more.push(old);
            }
        }
        if let Some(root) = self.nav.unloading.take() {
            self.nav.more.retain(|w| w.root != root);
            self.nav.folded.remove(&root);
        }
        self.sync_folders();
    }

    /// The groups down to the open image unfold; the rest stay as they are.
    pub(crate) fn expand_to_current(&mut self) {
        let (Some(ws), Some(i)) = (&self.nav.ws, self.current_entry()) else {
            return;
        };
        let e = &ws.images[i];
        let keys = if ws.is_bids() {
            vec![e.subject.clone()]
        } else if ws.is_tree() {
            ws.folder_tree().path_to(&e.group)
        } else {
            vec![e.group.clone()]
        };
        let root = ws.root.clone();
        if let Some(p) = &self.image_path {
            self.nav.last.insert(root.clone(), p.clone());
        }
        for k in keys {
            self.nav.expanded.insert(fold_key(&root, &k));
        }
        self.nav.folded.remove(&root);
    }

    /// Choose a folder to add beside the open ones (04: the view stays).
    pub(crate) fn add_folder(&mut self, cx: &mut Context<Self>) {
        if self.nav.ws.is_none() {
            return self.open_folder(cx);
        }
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(self.tr("加到侧栏", "Add to the sidebar").into()),
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| this.join_folders(paths, cx));
        })
        .detach();
    }

    /// Folders dropped on the sidebar or chosen to add: scanned off the
    /// main thread, then each joins the sidebar.
    pub(crate) fn join_folders(&mut self, dirs: Vec<PathBuf>, cx: &mut Context<Self>) {
        let dirs: Vec<PathBuf> = dirs.into_iter().filter(|d| d.is_dir()).collect();
        if dirs.is_empty() {
            return;
        }
        let task = cx.background_executor().spawn(async move {
            dirs.iter()
                .map(|d| Workspace::scan_folder(&vb_app::files::workspace_root(d)))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let found = task.await;
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                for ws in found {
                    this.join_folder(ws, cx);
                }
            });
        })
        .detach();
    }

    fn join_folder(&mut self, ws: Workspace, cx: &mut Context<Self>) {
        let open = self
            .nav
            .ws
            .iter()
            .chain(&self.nav.more)
            .any(|w| w.root == ws.root);
        if open {
            let t = self.tr(
                "这个文件夹已经在侧栏里。",
                "This folder is already in the sidebar.",
            );
            self.show_toast(t.into(), false, cx);
            return;
        }
        if ws.images.is_empty() {
            let t = self.tr(
                "这个文件夹里没有 NIfTI 图像或 DICOM 序列。",
                "This folder contains no NIfTI images or DICOM series.",
            );
            self.show_toast(t.into(), false, cx);
            return;
        }
        self.nav.more.push(ws);
        self.sync_folders();
        if !self.nav.open {
            self.toggle_navigator();
        }
        cx.notify();
    }

    /// Take a folder off the sidebar (05). Files on disk stay; what it
    /// remembers (looks, laid layers) is there when it comes back.
    pub(crate) fn unload_folder(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let active = self.nav.ws.as_ref().is_some_and(|w| w.root == root);
        if !active {
            self.nav.more.retain(|w| w.root != root);
            self.nav.folded.remove(&root);
            self.sync_folders();
            cx.notify();
            return;
        }
        // The open image goes with it: the next folder's last image (the
        // one after it, else the one before), else its first.
        let at = self.nav.order.iter().position(|r| *r == root).unwrap_or(0);
        let after = self.nav.order.iter().skip(at + 1);
        let before = self.nav.order.iter().take(at).rev();
        let target = after.chain(before).find_map(|r| {
            let ws = self.nav.more.iter().find(|w| &w.root == r)?;
            self.nav
                .last
                .get(r)
                .filter(|p| ws.find(p).is_some())
                .cloned()
                .or_else(|| first_image(ws))
        });
        match target {
            Some(path) => {
                self.nav.unloading = Some(root);
                self.request_open(path, SegChoice::Default, cx);
            }
            // The last folder: back to the start page (it stays in Recent).
            None => self.request_start(cx),
        }
    }

    // --- Drawing --------------------------------------------------------------

    /// A folder's section head while several are open: name, kind,
    /// images, and a quiet × that unloads it.
    pub(crate) fn folder_head(
        &self,
        ws: &Workspace,
        slot: usize,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let root = ws.root.clone();
        let folded = self.nav.folded.contains(&root);
        let kind = match ws.kind {
            vb_app::files::Kind::Bids { .. } => "bids",
            vb_app::files::Kind::Dicom => "dicom",
            vb_app::files::Kind::FreeSurfer => "fs",
            vb_app::files::Kind::Folder => "folder",
        };
        let title = ws.title();
        let full = short_path_of(&root);
        let id = format!("folder-{slot}");
        let (r1, r2) = (root.clone(), root);
        ui::hit(SharedId(id))
            .min_h(px(32.0))
            .mt(px(4.0))
            .px(px(6.0))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .hover(|s| s.bg(line(0.05)))
            .child(ui::icon_rotated(
                "chev",
                10.0,
                c(TEXT_3),
                if folded {
                    0.0
                } else {
                    std::f32::consts::FRAC_PI_2
                },
            ))
            .child(
                div()
                    .id(SharedString::from(format!("folder-title-{slot}")))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(c(if active { TEXT } else { TEXT_2 }))
                            .child(ui::elide_middle(&title, 20)),
                    )
                    .tooltip(move |_, cx| {
                        cx.new(|_| ui::Tip(full.clone().into(), "".into())).into()
                    }),
            )
            // The × alone says it (user 2026-12-01: no UNLOAD word).
            .child(ui::mono(kind, 9.0).flex_none().text_color(c(TEXT_4)))
            .child(
                ui::mono(ws.images.len().to_string(), 10.0)
                    .flex_none()
                    .text_color(c(TEXT_3)),
            )
            .child(
                unload_button(format!("folder-unload-{slot}")).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.unload_folder(r1.clone(), cx);
                    },
                )),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.nav.folded.remove(&r2) {
                    this.nav.folded.insert(r2.clone());
                }
                cx.notify();
            }))
    }

    /// The last row of the tree: another folder, or a file and its folder,
    /// beside these.
    pub(crate) fn add_rows(&self, cx: &mut Context<Self>) -> Div {
        let add = |id: &'static str, word: &'static str| {
            ui::hit(id)
                .min_h(px(30.0))
                .px(px(6.0))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .text_color(c(TEXT_4))
                .hover(|s| s.bg(line(0.05)).text_color(c(TEXT_2)))
                .child(ui::mono("+", 12.0))
                .child(ui::mono(word, 10.0))
        };
        div()
            .flex_none()
            .mt(px(4.0))
            .flex()
            .gap(px(4.0))
            .child(
                add("nav-add-folder", "add folder")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.add_folder(cx))),
            )
            .child(
                add("nav-add-file", "add file")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.add_file(cx))),
            )
    }

    /// Pick files: the folders holding them join the sidebar and the first
    /// one opens.
    pub(crate) fn add_file(&mut self, cx: &mut Context<Self>) {
        if self.nav.ws.is_none() {
            return self.open_file_prompt(cx);
        }
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(self.tr("加到侧栏", "Add to the sidebar").into()),
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| this.join_files(paths, cx));
        })
        .detach();
    }

    /// Files to add: their folders not yet open are scanned off the main
    /// thread and join; then the first file opens.
    pub(crate) fn join_files(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(first) = files.first().cloned() else {
            return;
        };
        let held = |this: &Self, p: &Path| {
            this.nav
                .ws
                .iter()
                .chain(&this.nav.more)
                .any(|w| w.find(p).is_some())
        };
        let mut dirs: Vec<PathBuf> = Vec::new();
        for f in &files {
            if held(self, f) {
                continue;
            }
            let root = vb_app::files::workspace_root(f);
            if !dirs.contains(&root)
                && !self
                    .nav
                    .ws
                    .iter()
                    .chain(&self.nav.more)
                    .any(|w| w.root == root)
            {
                dirs.push(root);
            }
        }
        let task = cx.background_executor().spawn(async move {
            dirs.iter()
                .map(|d| Workspace::scan_folder(d))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let found = task.await;
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                for ws in found {
                    if !ws.images.is_empty() {
                        this.nav.more.push(ws);
                    }
                }
                this.sync_folders();
                this.open_path(&first, cx);
            });
        })
        .detach();
    }

    /// A plain or DICOM folder's rows as a tree of its folders (02 A, 03 A).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn tree_rows(
        &self,
        ws: &Workspace,
        slot: usize,
        active: bool,
        visible: &BTreeSet<usize>,
        filtered: bool,
        current: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Div {
        let tree = ws.folder_tree();
        // A folder with one subfolder and nothing else opens by itself.
        let open_all = tree.images.is_empty() && tree.children.len() == 1;
        let at = Rows {
            ws,
            slot,
            active,
            visible,
            filtered,
            open_all,
            current,
        };
        let out = div().flex_none().flex().flex_col().gap(px(2.0));
        self.node_rows(out, &at, &tree, 0, 0, cx)
    }

    fn node_rows(
        &self,
        mut out: Div,
        at: &Rows,
        node: &FolderNode,
        rows_level: usize,
        kids_level: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let ws = at.ws;
        let shown: Vec<usize> = node
            .images
            .iter()
            .copied()
            .filter(|i| at.visible.contains(i))
            .collect();
        // Several studies among a folder's own series: each under a small
        // title; one study is said on the folder's row instead (03 A).
        let studies: BTreeSet<String> = shown
            .iter()
            .filter_map(|&i| ws.images[i].dicom.as_ref().map(|s| s.study.label()))
            .collect();
        let mut last_study = None;
        let pad = indent(rows_level);
        for i in shown {
            let e = &ws.images[i];
            if studies.len() > 1
                && let Some(s) = &e.dicom
            {
                let label = s.study.label();
                if last_study.as_ref() != Some(&label) {
                    out = out.child(
                        ui::mono(ui::elide_middle(&label, super::nav::STUDY_CHARS), 10.0)
                            .text_color(c(TEXT_4))
                            .pl(px(pad + 24.0))
                            .pt(px(6.0))
                            .pb(px(2.0)),
                    );
                    last_study = Some(label);
                }
            }
            let parked = (!at.active).then_some(at.slot);
            let current = at.current == Some(i);
            out = out.child(
                div()
                    .pl(px(pad))
                    .child(self.file_row(i, e, current, parked, cx)),
            );
            if current {
                out = out.child(div().flex_none().pl(px(pad)).child(self.seg_choices(e, cx)));
            }
        }
        for child in &node.children {
            let count = visible_total(child, at.visible);
            if count == 0 {
                continue;
            }
            let key = fold_key(&ws.root, &child.key);
            let expanded = at.open_all || at.filtered || self.nav.expanded.contains(&key);
            out = out.child(self.folder_row(at, child, kids_level, expanded, count, key, cx));
            if expanded {
                out = self.node_rows(out, at, child, kids_level, kids_level + 1, cx);
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn folder_row(
        &self,
        at: &Rows,
        node: &FolderNode,
        level: usize,
        expanded: bool,
        count: usize,
        key: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let ws = at.ws;
        // One study among the folder's own series: `STUDY · date` under
        // the name, its description in the tooltip.
        let studies: BTreeSet<&str> = node
            .images
            .iter()
            .filter_map(|&i| ws.images[i].dicom.as_ref().map(|s| s.study.uid.as_str()))
            .collect();
        let study = (studies.len() == 1)
            .then(|| {
                node.images
                    .iter()
                    .find_map(|&i| ws.images[i].dicom.as_ref().map(|s| s.study.clone()))
            })
            .flatten();
        let date = study.as_ref().map(|s| {
            vb_app::dicom::Study {
                description: String::new(),
                ..s.clone()
            }
            .label()
        });
        let full = match &study {
            Some(s) if !s.description.is_empty() => format!("{}/ · {}", node.key, s.description),
            _ => format!("{}/", node.key),
        };
        // Only a count beside it (no status dots): a longer name fits.
        let chars = TREE_CHARS.saturating_sub(2 * level.min(2));
        let tag = if at.active {
            String::new()
        } else {
            format!("f{}-", at.slot)
        };
        ui::hit(SharedId(format!("grp-{tag}{}", node.key)))
            .ml(px(indent(level)))
            .min_h(px(30.0))
            .py(px(4.0))
            .px(px(6.0))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .hover(|s| s.bg(line(0.05)))
            .child(ui::icon_rotated(
                "chev",
                10.0,
                c(TEXT_3),
                if expanded {
                    std::f32::consts::FRAC_PI_2
                } else {
                    0.0
                },
            ))
            .child(
                div()
                    .id(SharedString::from(format!("grp-title-{tag}{}", node.key)))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(ui::mono(ui::elide_middle(&node.label, chars), 11.0).text_color(c(TEXT)))
                    .when_some(date, |d, date| {
                        d.child(
                            ui::mono(ui::elide_middle(&date, super::nav::STUDY_CHARS), 9.0)
                                .text_color(c(TEXT_3)),
                        )
                    })
                    .tooltip(move |_, cx| {
                        cx.new(|_| ui::Tip(full.clone().into(), "".into())).into()
                    }),
            )
            .child(
                ui::mono(count.to_string(), 10.0)
                    .flex_none()
                    .text_color(c(TEXT_4)),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.nav.expanded.remove(&key) {
                    this.nav.expanded.insert(key.clone());
                }
                cx.notify();
            }))
    }
}

/// What the tree rows of one folder share.
struct Rows<'a> {
    ws: &'a Workspace,
    slot: usize,
    active: bool,
    visible: &'a BTreeSet<usize>,
    filtered: bool,
    open_all: bool,
    current: Option<usize>,
}

/// A quiet × that unloads a folder (no word beside it: the × says it).
pub(crate) fn unload_button(id: String) -> Stateful<Div> {
    ui::hit(SharedId(id))
        .flex_none()
        .size(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.0))
        .cursor_pointer()
        .text_color(c(TEXT_4))
        .hover(|s| s.bg(line(0.10)).text_color(c(TEXT)))
        .child(ui::mono("×", 12.0))
}

fn short_path_of(p: &Path) -> String {
    super::nav::short_path(p)
}
