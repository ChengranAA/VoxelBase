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

/// A folder's rows under its head (board FilesTree 01 A): one step in,
/// hung on a thin line under the head's chevron, so a subfolder or a
/// subject reads as inside the folder, not beside it.
pub(crate) fn hang(rows: Div, at: f32) -> Div {
    div()
        .flex_none()
        .relative()
        .pl(px(HANG))
        .child(rows)
        .child(guide(at + CHEV_MID))
}

/// Rows hung on a line at `x` (their own indent stays).
fn hang_at(rows: Div, x: f32) -> Div {
    div().flex_none().relative().child(rows).child(guide(x))
}

fn guide(x: f32) -> Div {
    div()
        .absolute()
        .left(px(x))
        .top(px(2.0))
        .bottom(px(6.0))
        .w(px(1.0))
        .bg(line(0.14))
}

/// One step of hanging, and the middle of a row's chevron from its left
/// edge (6 px padding, a 14 px chevron).
const HANG: f32 = 14.0;
const CHEV_MID: f32 = 13.0;
/// A folder row's chevron middle (6 px padding, a 10 px chevron).
const ROW_CHEV_MID: f32 = 11.0;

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
        // Its files' unsaved edits are asked about first (SaveKeep 05 A).
        if self
            .edited_files()
            .iter()
            .any(|e| e.image.starts_with(&root))
        {
            self.ask(nav::Guard::Unload(root));
            cx.notify();
            return;
        }
        if self.nav.inside.as_ref().is_some_and(|(r, _)| *r == root) {
            self.nav.inside = None;
        }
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

    /// A folder's head (boards FilesPanel 02 A, FilesPicks P2 A, P6 A):
    /// every open folder has one, a single folder too. Folded, one line:
    /// the folder, its name, its kind, how many, ×. Open, a plain folder
    /// adds a row of progress dots and its filters; a BIDS dataset becomes
    /// a card under its study's name.
    pub(crate) fn folder_head(
        &self,
        ws: &Workspace,
        slot: usize,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let root = ws.root.clone();
        // Walked into (02″ A): ‹ instead of the chevron, never folded.
        let here = self
            .nav
            .inside
            .as_ref()
            .is_some_and(|(r, k)| *r == root && k.is_none());
        let alone = self.folders().len() < 2;
        let folded = self.nav.folded.contains(&root) && !here;
        let bids = ws.is_bids();
        let work: Vec<&vb_app::files::Entry> = ws
            .images
            .iter()
            .filter(|e| e.source.is_work() && e.class.opens())
            .collect();
        let states: Vec<(u8, bool)> = work
            .iter()
            .map(|e| {
                (
                    self.work_state(e),
                    active && self.image_path.as_deref() == Some(e.path.as_path()),
                )
            })
            .collect();
        let count = |k: u8| states.iter().filter(|s| s.0 == k).count();
        let (todo, edited, done) = (count(0), count(1), count(2));

        let full = short_path_of(&root);
        let (r1, r2, r3) = (root.clone(), root.clone(), root);
        let chev = if here {
            ui::hit("nav-back")
                .child(ui::mono("‹", 13.0).text_color(c(TEXT)))
                .tooltip(|_, cx| cx.new(|_| ui::Tip("back".into(), "ESC".into())).into())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.nav.inside = None;
                    cx.notify();
                }))
        } else {
            ui::hit(SharedId(format!("folder-fold-{slot}"))).child(ui::icon_rotated(
                "chev",
                10.0,
                c(TEXT_3),
                if folded {
                    0.0
                } else {
                    std::f32::consts::FRAC_PI_2
                },
            ))
        };
        let fold_root = r2.clone();
        let chev = chev
            .size(px(14.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(!here, |d| {
                d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if !this.nav.folded.remove(&fold_root) {
                        this.nav.folded.insert(fold_root.clone());
                    }
                    cx.notify();
                }))
            });
        let unload = unload_button(format!("folder-unload-{slot}")).on_click(cx.listener(
            move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.unload_folder(r1.clone(), cx);
            },
        ));
        let kind = |on: bool| match ws.kind {
            vb_app::files::Kind::Bids { .. } => ui::mono("bids", 9.0)
                .flex_none()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(3.0))
                .when(on, |d| d.bg(c(TEXT)).text_color(c(INK)))
                .when(!on, |d| d.border_1().border_color(line(0.24)).text_color(c(TEXT_3))),
            vb_app::files::Kind::Dicom => ui::mono("dicom", 9.0).flex_none().text_color(c(TEXT_4)),
            vb_app::files::Kind::FreeSurfer => ui::mono("fs", 9.0).flex_none().text_color(c(TEXT_4)),
            vb_app::files::Kind::Folder => div(),
        };
        // A study's card only where it is the whole list: walked into, or
        // the only folder open (P6 B, user 2026-12-02).
        let card = bids && !folded && (here || alone);
        let title = ws.title();
        // The whole name, always (user 2026-12-02). A short one sits in
        // the head's line; a long one, and a study's in its card, gets a
        // line of its own under it, as wide as the head, aligned with the
        // folder glyph, wrapping between words.
        // Folded, the head stays one line (user 2026-12-02): a long name's
        // end fades into the panel and the whole name is in the tip.
        let chars = title.chars().count();
        let long = chars > LINE_CHARS;
        let below = card || (long && !folded);
        let fade = long && folded;
        let tip_name = title.clone();
        let name = div()
            .id(SharedString::from(format!("folder-title-{slot}")))
            .min_w_0()
            .when(!below, |d| {
                d.relative()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(13.0))
                    .line_height(px(17.0))
                    .text_color(c(if active { TEXT } else { TEXT_2 }))
            })
            .when(below && card, |d| {
                let (size, lead) = if chars > CARD_CHARS {
                    (14.0, 19.0)
                } else {
                    (15.0, 20.0)
                };
                d.text_size(px(size))
                    .line_height(px(lead))
                    .text_color(c(TEXT))
            })
            .when(below && !card, |d| {
                d.text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(c(if active { TEXT } else { TEXT_2 }))
            })
            .child(title)
            .when(fade, |d| {
                d.child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .w(px(48.0))
                        .bg(gpui::linear_gradient(
                            90.0,
                            gpui::linear_color_stop(ca(ui::FROSTED, 0.0), 0.0),
                            gpui::linear_color_stop(ca(ui::FROSTED, 1.0), 1.0),
                        )),
                )
            })
            // A click folds it like ›; a double click walks into it (02″
            // A), where there is more than it.
            .when(!alone && !here, |d| {
                d.cursor_pointer()
                    .hover(|s| s.text_color(c(TEXT)))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if ev.click_count() >= 2 {
                            this.nav.inside = Some((r3.clone(), None));
                            this.nav.folded.remove(&r3);
                        } else if !this.nav.folded.remove(&r3) {
                            this.nav.folded.insert(r3.clone());
                        }
                        cx.notify();
                    }))
            })
            .tooltip(move |_, cx| {
                if fade {
                    cx.new(|_| ui::NameTip(tip_name.clone().into(), full.clone().into()))
                        .into()
                } else {
                    cx.new(|_| ui::Tip(full.clone().into(), "".into())).into()
                }
            });
        let top = div()
            .min_h(px(32.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(chev)
            .child(div().flex_none().child(ui::icon("folder", 13.0, c(TEXT_3))));
        let (inline, under) = if below {
            (None, Some(name))
        } else {
            (Some(name), None)
        };
        let top = top
            .children(inline)
            .child(kind(card))
            .when(below, |d| d.child(div().flex_1()))
            .when(!card, |d| {
                d.child(
                    ui::mono(ws.images.len().to_string(), 10.0)
                        .flex_none()
                        .text_color(c(TEXT_3)),
                )
            })
            .child(unload);
        let line_head = ui::hit(SharedId(format!("folder-{slot}")))
            .px(px(6.0))
            .flex()
            .flex_col()
            .flex_none()
            .rounded(px(4.0))
            .cursor_pointer()
            .child(top)
            .children(under.map(|name| {
                div()
                    .pl(px(NAME_INSET))
                    .pb(px(if card { 6.0 } else { 8.0 }))
                    .child(name)
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if here {
                    return;
                }
                if !this.nav.folded.remove(&r2) {
                    this.nav.folded.insert(r2.clone());
                }
                cx.notify();
            }));
        let out = div().flex_none().mt(px(4.0)).flex().flex_col();
        if folded || work.len() < 2 {
            return out.child(line_head);
        }
        // A plain folder shows progress only once we have saved (or are
        // editing) a segmentation in it (user 2026-12-02).
        if !card && done + edited == 0 {
            return out.child(line_head);
        }
        // Saved just now: the open file's dot blooms, then settles white.
        let bloom = self
            .nav
            .saved_pulse
            .filter(|_| active && self.motion.transitions())
            .map(|t| {
                let d = 2.0 * vb_app::rhythm::TEMPO.beat();
                vb_app::ease::SETTLE.at((t.elapsed().as_secs_f64() / d).clamp(0.0, 1.0)) as f32
            })
            .filter(|p| *p < 1.0);
        let dots = progress_dots(&states, bloom);
        // Many files: smaller dots that wrap (FilesTree 02 C).
        let many = states.len() > FEW_DOTS;
        let pick = |k: u8| {
            cx.listener(move |this: &mut VoxelBase, _: &ClickEvent, _, cx| {
                this.nav.filter = if this.nav.filter == k { 0 } else { k };
                cx.notify();
            })
        };
        if !card {
            // A plain folder: the dots, then the filters as quiet words.
            let seg = |k: u8, word: &'static str, n: usize| {
                let on = self.nav.filter == k;
                ui::hit(SharedId(format!("nf-{word}-{slot}")))
                    .flex_none()
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .when(on, |d| d.bg(c(TEXT)).text_color(c(INK)))
                    .when(!on, |d| {
                        d.text_color(c(if n == 0 { TEXT_4 } else { TEXT_3 }))
                            .hover(|s| s.bg(line(0.08)))
                    })
                    .child(ui::mono(format!("{word} {n}"), 9.0))
                    .on_click(pick(k))
            };
            // One line (FilesTree 02 A): the dots, then the filters; the
            // dots are the count, so no `done/total`.
            let dots = if many {
                progress_dots_sized(&states, bloom, 3.0, 3.0, MANY_COLS)
            } else {
                dots
            };
            return out.child(line_head).child(
                div()
                    .pl(px(6.0 + NAME_INSET))
                    .pr(px(6.0))
                    .pb(px(8.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(4.0))
                    .gap_y(px(6.0))
                    .child(div().flex_none().mr(px(6.0)).child(dots))
                    .child(seg(1, "todo", todo))
                    .child(seg(2, "edited", edited))
                    .child(seg(3, "done", done)),
            );
        }
        // A BIDS dataset: a card under the study's name (P6 A).
        let folder = ws
            .root
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        let subjects = ws.subjects().len();
        let mut sessions: Vec<&str> = ws
            .images
            .iter()
            .map(|e| e.session.as_str())
            .filter(|s| !s.is_empty())
            .collect();
        sessions.sort_unstable();
        sessions.dedup();
        let mut facts = Vec::new();
        if !folder.is_empty() && folder != ws.title() {
            facts.push(folder);
        }
        facts.push(format!("{subjects} subjects"));
        if sessions.len() > 1 {
            facts.push(format!("{} sessions", sessions.len()));
        }
        let figure = |k: u8, word: &'static str, n: usize| {
            let on = self.nav.filter == k;
            let dim = self.nav.filter != 0 && !on;
            let ink = if n == 0 || dim { TEXT_4 } else { TEXT };
            ui::hit(SharedId(format!("nf-{word}-{slot}")))
                .flex_none()
                .flex()
                .items_end()
                .gap(px(5.0))
                .px(px(4.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .when(on, |d| d.bg(line(0.10)))
                .hover(|s| s.bg(line(0.06)))
                .child(ui::dots(format!("{n:02}"), 22.0).text_color(c(ink)))
                .child(
                    div()
                        .pb(px(3.0))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        // Red only as a dot, never as words.
                        .when(k == 2 && n > 0, |d| {
                            d.child(
                                ui::field(vb_app::dots::DotField::row([vb_app::dots::Ink::Live]))
                                    .dot(4.0)
                                    .size(4.0, 4.0),
                            )
                        })
                        .child(ui::mono(word, 9.0).text_color(c(TEXT_3))),
                )
                .on_click(pick(k))
        };
        out.child(
            div()
                .flex()
                .flex_col()
                .rounded(px(6.0))
                .border_1()
                .border_color(line(0.12))
                .pb(px(10.0))
                .child(line_head)
                .child(
                    div()
                        .pl(px(6.0 + NAME_INSET))
                        .pr(px(10.0))
                        .flex()
                        .flex_col()
                        .gap(px(9.0))
                        // One piece per fact, so a narrow column breaks
                        // between them, never inside one or past the edge.
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_x(px(6.0))
                                .text_color(c(TEXT_4))
                                .children(facts.iter().enumerate().map(|(i, f)| {
                                    let f = if i == 0 { f.clone() } else { format!("· {f}") };
                                    ui::mono(f, 9.0).flex_none()
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .ml(px(-4.0))
                                .child(figure(1, "todo", todo))
                                .child(figure(2, "edited", edited))
                                .child(figure(3, "done", done)),
                        )
                        .child(dots),
                ),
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

    /// The rows of the tree folder `key` alone (02″ A), as if it were
    /// the opened folder; None when it is gone.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn subtree_rows(
        &self,
        ws: &Workspace,
        slot: usize,
        active: bool,
        key: &str,
        visible: &BTreeSet<usize>,
        current: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        fn find<'a>(n: &'a FolderNode, key: &str) -> Option<&'a FolderNode> {
            if n.key == key {
                return Some(n);
            }
            n.children.iter().find_map(|c| find(c, key))
        }
        let tree = ws.folder_tree();
        let node = find(&tree, key)?;
        let at = Rows {
            ws,
            slot,
            active,
            visible,
            filtered: false,
            open_all: node.images.is_empty() && node.children.len() == 1,
            current,
        };
        let out = div().flex_none().flex().flex_col().gap(px(2.0));
        Some(self.node_rows(out, &at, node, 0, 0, cx))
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
        let prefix = super::nav::rows_prefix(ws, &shown);
        if !prefix.is_empty() {
            out = out.child(self.prefix_line(&prefix, pad + 24.0));
        }
        for i in shown {
            let e = &ws.images[i];
            if studies.len() > 1
                && let Some(s) = &e.dicom
            {
                let label = s.study.label();
                if last_study.as_ref() != Some(&label) {
                    out = out.child(
                        div()
                            .flex()
                            .pl(px(pad + 24.0))
                            .pt(px(6.0))
                            .pb(px(2.0))
                            .child(ui::faded(
                                format!("study-{i}"),
                                ui::mono(label.clone(), 10.0).text_color(c(TEXT_4)),
                                ui::need_mono(label.clone(), 10.0),
                                label.clone(),
                                c(ui::FROSTED),
                            )),
                    );
                    last_study = Some(label);
                }
            }
            let parked = (!at.active).then_some(at.slot);
            let current = at.current == Some(i);
            out = out.child(
                div()
                    .pl(px(pad + 18.0))
                    .child(self.file_row(i, e, current, parked, &prefix, cx)),
            );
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
                // Its rows hang on a line under its chevron (FilesTree 01 A).
                let inner = div().flex_none().flex().flex_col().gap(px(2.0));
                let inner = self.node_rows(inner, at, child, kids_level, kids_level + 1, cx);
                out = out.child(hang_at(inner, indent(kids_level) + ROW_CHEV_MID));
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
        let tag = if at.active {
            String::new()
        } else {
            format!("f{}-", at.slot)
        };
        let into = (ws.root.clone(), node.key.clone());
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
            .child(
                ui::hit(SharedId(format!("grp-fold-{tag}{}", node.key))).child(ui::icon_rotated(
                    "chev",
                    10.0,
                    c(TEXT_3),
                    if expanded {
                        std::f32::consts::FRAC_PI_2
                    } else {
                        0.0
                    },
                )),
            )
            .child(
                ui::hit(SharedId(format!("grp-title-{tag}{}", node.key)))
                    // Room round the name: it is a button (it walks in).
                    .px(px(4.0))
                    .ml(px(-4.0))
                    .rounded(px(3.0))
                    .hover(|s| s.bg(line(0.06)))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    // Cut at the panel's edge, fading (names.md F2); the
                    // whole name is in the tip.
                    .child(ui::cut(
                        ui::mono(node.label.clone(), 11.0).text_color(c(TEXT)),
                        ui::need_mono(node.label.clone(), 11.0),
                        c(ui::FROSTED),
                    ))
                    .when_some(date, |d, date| {
                        d.child(ui::cut(
                            ui::mono(date.clone(), 9.0).text_color(c(TEXT_3)),
                            ui::need_mono(date, 9.0),
                            c(ui::FROSTED),
                        ))
                    })
                    .tooltip(move |_, cx| {
                        cx.new(|_| ui::Tip(full.clone().into(), "".into())).into()
                    })
                    // A click folds it like its row; a double click walks
                    // into it (02″ A), the first click's fold undone.
                    .on_click({
                        let k = key.clone();
                        cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            if ev.click_count() < 2 {
                                return;
                            }
                            cx.stop_propagation();
                            if !this.nav.expanded.remove(&k) {
                                this.nav.expanded.insert(k.clone());
                            }
                            this.nav.inside = Some((into.0.clone(), Some(into.1.clone())));
                            cx.notify();
                        })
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

/// One dot a file (board FilesPicks P2 A), sorted done, edited, to do:
/// done white and edited red, both glowing, to do faint; the open file
/// ringed. Past [`PROGRESS_COLS`] files a dot stands for several, as
/// bright as their share done.
pub(crate) fn progress_dots(states: &[(u8, bool)], bloom: Option<f32>) -> ui::Dots {
    progress_dots_sized(states, bloom, 5.0, 4.0, PROGRESS_COLS)
}

/// [`progress_dots`] at another dot size, gap and number of dots.
pub(crate) fn progress_dots_sized(
    states: &[(u8, bool)],
    bloom: Option<f32>,
    dot: f32,
    gap: f32,
    max_cols: usize,
) -> ui::Dots {
    use vb_app::dots::{DotField, Ink, OFF};
    let mut sorted: Vec<(u8, bool)> = states.to_vec();
    sorted.sort_by_key(|s| match s.0 {
        2 => 0,
        1 => 1,
        _ => 2,
    });
    let n = sorted.len();
    let cols = n.clamp(1, max_cols);
    let mut ring = None;
    let ink: Vec<Ink> = (0..cols)
        .map(|k| {
            let part = &sorted[k * n / cols..((k + 1) * n / cols).max(k * n / cols + 1).min(n)];
            if part.iter().any(|s| s.1) {
                ring = Some(k);
            }
            if part.iter().any(|s| s.0 == 1) {
                Ink::Live
            } else {
                let done = part.iter().filter(|s| s.0 == 2).count() as f32 / part.len() as f32;
                if done <= 0.0 {
                    OFF
                } else {
                    Ink::Paper(0.45 + 0.55 * done)
                }
            }
        })
        .collect();
    let dots = ui::field(DotField::row(ink).with_ring(ring).shaped(|k, _, i, f| {
        // `bloom` (0 → 1): the open file's dot, just saved, swells with a
        // wide glow and settles.
        let b = match bloom {
            Some(p) if Some(k) == ring => 1.0 - p,
            _ => 0.0,
        };
        vb_app::dots::Form {
            spread: if i.lit() { 1.6 + 3.4 * b } else { 0.0 },
            size: 1.0 + 0.5 * b,
            ..f
        }
    }))
    .dot(dot)
    .gap(gap);
    if bloom.is_some() { dots.animate() } else { dots }
}

/// Characters of a folder's name that fit beside its kind, count and ×
/// in the head's line; and of a study's name that keep 15 px in its card
/// (longer, 14 px, three lines at most in the drawer).
const LINE_CHARS: usize = 22;
const CARD_CHARS: usize = 68;

/// The folder glyph's left edge in a head: a name on a line of its own,
/// and everything in a study's card, start there.
const NAME_INSET: f32 = 18.0;

/// Dots across the progress row: 5 px at a 9 px pitch, in the drawer's
/// width.
const PROGRESS_COLS: usize = 27;
/// Past this many files a plain folder's dots are 3 px (FilesTree 02 C),
/// at most this many in the row.
const FEW_DOTS: usize = 14;
const MANY_COLS: usize = 40;
