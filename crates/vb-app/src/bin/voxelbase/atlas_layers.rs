//! The atlases of the open folder (board Pointer, second batch).
//!
//! - LAYERS' ATLAS group (05 A, 05′): read only, a dashed square, never
//!   filled; the eye draws the atlas's thin white lines, the region at the
//!   crosshair brighter; rows drag into the sources' order; × takes one
//!   out of this folder. A label image of this subject that someone else
//!   made (an aseg) sits here, with "open as my segmentation (a copy)".
//! - Following the open image: its folder's atlases (the paired label
//!   images that are atlases, FreeSurfer's parcellations, files dropped
//!   in) and its way to MNI (03 A "MNI ≈").
//! - The readout: a small space mark over x y z (? picks one by hand),
//!   a grey MNI line when the image reaches MNI through a transform, and
//!   ⌘C copying one line of text (R7); a new note starts with that line.
//! - ⌘K "copy this region to my segmentation" (05′).

use std::path::Path;
use std::sync::Arc;

use super::pointer_ui::same_grid;
use super::*;
use vb_app::atlas::{self, Answer, Atlas, Check, Kind, Space, Verdict};

/// An ATLAS row being dragged (05 A: the order is the sources' order).
#[derive(Clone)]
pub(crate) struct DragAtlas {
    pub path: PathBuf,
    pub name: SharedString,
}

impl VoxelBase {
    // --- Following the open image ---------------------------------------------

    /// The open image's way to MNI, once found.
    pub(crate) fn to_mni_cached(&self) -> Option<Arc<atlas::ToMni>> {
        match (&self.regions.to_mni, &self.image_path) {
            (Some((p, x)), Some(q)) if p == q => x.clone(),
            _ => None,
        }
    }

    /// When the open image changes: look for its folder's atlases and its
    /// transform to MNI, off the main thread.
    pub(crate) fn regions_follow(&mut self, cx: &mut Context<Self>) {
        let Some(image) = self.image_path.clone() else {
            return;
        };
        if self.viewer.mesh_only {
            return;
        }
        let found = self.nav.ws.as_ref().and_then(|ws| {
            ws.find(&image)
                .map(|i| (ws.root.clone(), ws.images[i].segmentations.clone()))
        });
        let root = found
            .as_ref()
            .map(|f| f.0.clone())
            .or_else(|| image.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let key = (root, image.clone());
        if self.regions.folder.as_ref() == Some(&key) {
            return;
        }
        self.regions.folder = Some(key.clone());
        let open = !self.folder_set().folded;
        self.atlas_fold.snap(open);
        self.regions.folder_checks.clear();
        self.regions.to_mni = None;
        let mut paths: Vec<PathBuf> = found
            .map(|f| {
                f.1.into_iter()
                    .filter(|s| !s.ours)
                    .map(|s| s.path)
                    .collect()
            })
            .unwrap_or_default();
        // FreeSurfer: the parcellations beside a subject's mri volume.
        if image
            .parent()
            .is_some_and(|d| d.file_name().is_some_and(|n| n == "mri"))
        {
            for n in ["aparc+aseg.mgz", "aparc.DKTatlas+aseg.mgz", "aseg.mgz"] {
                let p = image.with_file_name(n);
                if p != image && p.exists() && !paths.contains(&p) {
                    paths.push(p);
                }
            }
        }
        for p in self.folder_set().added {
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
        let settings = self.regions.settings.clone();
        let (dims, affine) = (self.viewer.image.dims(), self.viewer.image.affine());
        let from_image = image.clone();
        let task = cx.background_executor().spawn(async move {
            let checks: Vec<Check> = paths
                .iter()
                .map(|p| {
                    let mut c = atlas::settled(atlas::check(p), &settings.file(p));
                    // On the image's own grid, with names: this subject's.
                    if c.names.is_some()
                        && c.verdict == Verdict::SpaceUnknown
                        && same_grid(&c, dims, &affine)
                    {
                        c.space = Space::Native;
                        c.space_from = "本被试 / this subject".into(); // i18n: pair
                        c.verdict = Verdict::Atlas;
                    }
                    c
                })
                .filter(|c| c.verdict == Verdict::Atlas)
                .collect();
            let x = atlas::find_to_mni(&from_image).map(Arc::new);
            (checks, x)
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let (checks, x) = task.await;
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                if this.regions.folder.as_ref() != Some(&key) {
                    return;
                }
                this.regions.folder_checks = checks;
                this.regions.to_mni = Some((key.1.clone(), x));
                this.regions_fill(cx);
            });
        })
        .detach();
    }

    /// The atlases whose eye is open, as lines on the slices; called each
    /// frame, redraws only when something changed.
    pub(crate) fn atlas_lines_tick(&mut self) {
        let shown = self.folder_set().shown;
        let w = self.viewer.cursor;
        let lines: Vec<atlas::Lines> = if shown.is_empty() || !self.regions_present() {
            Vec::new()
        } else {
            self.group()
                .into_iter()
                .filter(|a| shown.contains(&a.check.path))
                .filter_map(|a| {
                    let reach = self.reach_for(&a.check).ok()?;
                    let th = self.regions.settings.threshold(&a.check.path);
                    let current = reach.there(w).and_then(|q| a.key_at(q, th));
                    Some(atlas::Lines {
                        atlas: a,
                        reach,
                        th,
                        current,
                    })
                })
                .collect()
        };
        let same = lines.len() == self.viewer.atlas_lines.len()
            && lines
                .iter()
                .zip(&self.viewer.atlas_lines)
                .all(|(a, b)| a.same(b));
        if !same {
            self.viewer.atlas_lines = lines;
            self.dirty = true;
        }
    }

    /// A folder-set change: save, work the group out again, redraw.
    fn folder_changed(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.regions.settings.save() {
            let prefix = self.tr("无法保存图谱设置", "Could not save the atlas settings");
            self.show_toast(format!("{prefix}: {e}"), false, cx);
        }
        self.regions_fill(cx);
    }

    /// A file dropped on the window that is an atlas (05‴ "拖进来的"):
    /// it joins this folder's ATLAS group, never the segmentation.
    /// Returns false when the file is not an atlas (it opens as before).
    pub(crate) fn drop_atlas(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        if self.image_path.is_none() || !atlas::is_candidate(path) {
            return false;
        }
        let settings = self.regions.settings.file(path);
        let c = atlas::settled(atlas::check(path), &settings);
        if c.verdict != Verdict::Atlas {
            return false;
        }
        let Some(set) = self.folder_set_mut() else {
            return false;
        };
        if !set.added.iter().any(|p| p == path) {
            set.added.push(path.to_path_buf());
        }
        set.removed.retain(|p| p != path);
        self.regions.folder_checks.retain(|x| x.path != path);
        self.regions.folder_checks.push(c);
        self.folder_changed(cx);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.show_toast(
            format!(
                "{}{name}",
                self.tr(
                    "图谱进了这个文件夹的 ATLAS 组 · ",
                    "Atlas added to this folder's ATLAS group · "
                )
            ),
            true,
            cx,
        );
        true
    }

    /// Put a file the atlas page does not know into its paths too.
    fn atlas_to_settings(&mut self, path: &Path, cx: &mut Context<Self>) {
        let s = &mut self.regions.settings;
        if !s.paths.iter().any(|p| p == path) {
            s.paths.push(path.to_path_buf());
        }
        self.regions_settings_changed(true, cx);
    }

    // --- LAYERS: the ATLAS group ------------------------------------------------

    /// The group's rows, under a quiet "ATLAS · 只读" head (05 A, 05′).
    pub(crate) fn atlas_layer_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.viewer.mesh_only || self.image_path.is_none() {
            return Vec::new();
        }
        let checks = self.group_checks();
        let set = self.folder_set();
        let mut out = Vec::new();
        let dragging = self.regions.drag.clone();
        let names = group_names(&checks);
        let files: Vec<String> = checks.iter().map(|c| file_name(&c.path)).collect();
        for (k, ch) in checks.iter().enumerate() {
            let path = ch.path.clone();
            let shown = set.shown.contains(&path);
            let read = self.regions.atlases.iter().any(|a| a.check.path == path);
            let reach = self.reach_for(ch);
            let subject = ch.space == Space::Native;
            let mut tag = if subject {
                self.tr("本被试", "SUBJECT").to_string()
            } else {
                ch.space.mark().to_string()
            };
            if ch.names_from.starts_with("FreeSurfer") {
                tag.push_str(" · FS");
            }
            if ch.kind == Kind::Prob {
                tag.push_str(self.tr(" · 概率", " · PROB"));
            }
            if !read {
                tag = self.tr("读…", "reading").to_string();
            }
            let why = reach
                .as_ref()
                .err()
                .map(|(zh, en)| self.tr(zh, en).to_string());
            let name = names[k].clone();
            let full = files[k].clone();
            let ghost: SharedString = name.clone().into();
            let eye_path = path.clone();
            let eye = ui::hit(SharedId(format!("atlas-eye-{k}")))
                .size(px(20.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(
                    div()
                        .size(px(7.0))
                        .rounded(px(3.5))
                        .border_1()
                        .border_color(c(TEXT))
                        .when(shown, |d| d.bg(c(TEXT))),
                )
                .tooltip({
                    let tip = self.tr("画区的细边", "Draw its lines");
                    move |_, cx| cx.new(|_| ui::Tip(tip.into(), "".into())).into()
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let p = eye_path.clone();
                    if let Some(set) = this.folder_set_mut() {
                        if set.shown.contains(&p) {
                            set.shown.retain(|x| *x != p);
                        } else {
                            set.shown.push(p);
                        }
                    }
                    this.folder_changed(cx);
                }));
            let out_path = path.clone();
            let remove = ui::hit(SharedId(format!("atlas-remove-{k}")))
                .size(px(20.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .cursor_pointer()
                .text_color(c(TEXT_4))
                .hover(|s| s.bg(line(0.10)))
                .child(ui::mono("×", 12.0))
                .tooltip({
                    let tip = self.tr("从这个文件夹拿走", "Take out of this folder");
                    move |_, cx| cx.new(|_| ui::Tip(tip.into(), "".into())).into()
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.atlas_take_out(&out_path, cx);
                }));
            // This subject's label image: open it as my segmentation (a copy).
            let as_seg = (subject && ch.kind == Kind::Hard && reach.is_ok()).then(|| {
                let p = path.clone();
                let tip = self.tr(
                    "作为我的分割打开（复制）",
                    "Open as my segmentation (a copy)",
                );
                ui::hit(SharedId(format!("atlas-as-seg-{k}")))
                    .h(px(20.0))
                    .px(px(5.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .text_color(c(TEXT_4))
                    .hover(|s| s.bg(line(0.10)).text_color(c(TEXT)))
                    .child(ui::mono("SEG", 9.0))
                    .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.into(), "".into())).into())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_atlas_as_seg(p.clone(), cx);
                    }))
            });
            // Dropped in, not on the atlas page yet: offer it there too
            // (05‴ "也加到图谱设置里？").
            let offer = (set.added.contains(&path)
                && !self.regions.checks.iter().any(|c| c.path == path))
            .then(|| {
                let p = path.clone();
                let tip = self.tr(
                    "也加到图谱设置里（每个文件夹都用）",
                    "Also add to the atlas settings (every folder)",
                );
                ui::hit(SharedId(format!("atlas-offer-{k}")))
                    .size(px(20.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .text_color(c(TEXT_4))
                    .hover(|s| s.bg(line(0.10)).text_color(c(TEXT)))
                    .child(ui::mono("+", 11.0))
                    .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.into(), "".into())).into())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.atlas_to_settings(&p, cx);
                    }))
            });
            let target = dragging.as_ref().is_some_and(|(_, at)| *at == k);
            let drop_path = path.clone();
            let over_path = path.clone();
            let row = ui::hit(SharedId(format!("atlas-row-{k}")))
                .h(px(28.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(5.0))
                .text_color(c(if reach.is_ok() { TEXT } else { TEXT_3 }))
                .hover(|s| s.bg(line(0.06)))
                .border_t_1()
                .border_color(ca(TEXT, if target { 0.6 } else { 0.0 }))
                .child(
                    div().w(px(22.0)).flex().flex_none().justify_center().child(
                        div()
                            .size(px(9.0))
                            .border_1()
                            .border_dashed()
                            .border_color(line(if reach.is_ok() { 0.6 } else { 0.3 })),
                    ),
                )
                .child(ui::long_name(
                    "atlas-row-name",
                    name,
                    full,
                    12.0,
                    c(if reach.is_ok() { ui::FROSTED } else { TEXT_3 }),
                ))
                .child(ui::mono(tag, 9.0).flex_none().opacity(0.7))
                .children(why.map(|w| {
                    div()
                        .id(SharedId(format!("atlas-why-{k}")))
                        .flex_none()
                        .child(ui::mono("—", 9.0).text_color(c(TEXT_4)))
                        .tooltip(move |_, cx| {
                            cx.new(|_| ui::Tip(w.clone().into(), "".into())).into()
                        })
                }))
                .children(as_seg)
                .children(offer)
                .when(reach.is_ok(), |d| d.child(eye))
                .child(remove)
                .cursor_grab()
                .on_drag(
                    DragAtlas {
                        path: path.clone(),
                        name: ghost.clone(),
                    },
                    |d, _, _, cx| {
                        let n = d.name.clone();
                        cx.new(|_| thresh_ui::LayerGhost(n))
                    },
                )
                .on_drag_move(cx.listener(
                    move |this, e: &gpui::DragMoveEvent<DragAtlas>, _, cx| {
                        if !e.bounds.contains(&e.event.position) {
                            return;
                        }
                        let from = e.drag(cx).path.clone();
                        let want = Some((from, k));
                        if this.regions.drag != want && e.drag(cx).path != over_path {
                            this.regions.drag = want;
                            cx.notify();
                        }
                    },
                ))
                .on_drop(cx.listener(move |this, d: &DragAtlas, _, cx| {
                    this.regions.drag = None;
                    this.move_atlas(&d.path, &drop_path, cx);
                }));
            out.push(row.into_any_element());
        }
        // Below a line, what can join the group: atlases taken out of
        // this folder (ADD), then the standard ones not fetched yet (GET)
        // (05 A, AtlasBack 01 A).
        let mut extra = self.add_rows(cx);
        extra.extend(self.offer_rows("layers", cx));
        // The heading only when something is under it (AtlasBack 03 A).
        if out.is_empty() && extra.is_empty() {
            return out;
        }
        let count = out.len();
        if !extra.is_empty() {
            if count > 0 {
                out.push(
                    div()
                        .mx(px(6.0))
                        .my(px(4.0))
                        .h(px(1.0))
                        .bg(line(0.08))
                        .into_any_element(),
                );
            }
            out.extend(extra);
        }
        // Folded, a head and one line of names; open, the rows
        // (LayersTidy 01 A). Both ways on one spring.
        let p = self.atlas_fold.eased(self.motion.reduced);
        let moving = self.atlas_fold.moving();
        let open = self.atlas_fold.target();
        let head = ui::hit("atlas-fold")
            .px(px(6.0))
            .pt(px(8.0))
            .pb(px(2.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .text_color(c(TEXT_4))
            .hover(|s| s.text_color(c(TEXT_3)))
            .child(ui::mono(format!("ATLAS · {count}"), 9.0))
            .child(ui::mono(if open { "▾" } else { "▸" }, 9.0))
            .child(div().flex_1())
            .child(
                ui::mono(self.tr("只读", "READ ONLY"), 9.0)
                    .text_color(c(TEXT_4))
                    .opacity(p),
            )
            .tooltip({
                let tip = if open {
                    self.tr("折起来", "Fold")
                } else {
                    self.tr("展开", "Unfold")
                };
                move |_, cx| cx.new(|_| ui::Tip(tip.into(), "".into())).into()
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                let folded = this.atlas_fold.target();
                this.atlas_fold.set(!folded);
                if let Some(set) = this.folder_set_mut() {
                    set.folded = folded;
                }
                if let Err(e) = this.regions.settings.save() {
                    let prefix =
                        this.tr("无法保存图谱设置", "Could not save the atlas settings");
                    this.show_toast(format!("{prefix}: {e}"), false, cx);
                }
                cx.notify();
            }));
        let mut all = vec![head.into_any_element()];
        // The names on one quiet line, those drawn a little brighter.
        if p < 0.999 && count > 0 {
            let set = self.folder_set();
            let mut line_el = div()
                .px(px(6.0))
                .h(px(18.0 * (1.0 - p)))
                .overflow_hidden()
                .opacity(1.0 - p)
                .flex()
                .items_center()
                .whitespace_nowrap();
            for (k, ch) in checks.iter().enumerate() {
                if k > 0 {
                    line_el = line_el.child(ui::mono(" · ", 9.0).text_color(c(TEXT_4)));
                }
                let lit = set.shown.contains(&ch.path);
                line_el = line_el.child(
                    ui::mono(names[k].clone(), 9.0)
                        .flex_none()
                        .text_color(c(if lit { TEXT_3 } else { TEXT_4 })),
                );
            }
            all.push(line_el.into_any_element());
        }
        if p > 0.001 || moving {
            let full = self.atlas_heights.get().max(28.0 * count as f32);
            let still = p >= 0.999 && !moving;
            let heights = self.atlas_heights.clone();
            all.push(
                div()
                    .when(!still, |d| d.h(px(full * p)).overflow_hidden().opacity(p))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .children(out)
                            .on_children_prepainted(move |b, _, _| {
                                let sum: f32 =
                                    b.iter().map(|r| f32::from(r.size.height)).sum();
                                if sum > 0.0 {
                                    heights.set(sum);
                                }
                            }),
                    )
                    .into_any_element(),
            );
        }
        all
    }

    /// Whether `path` is in this folder's ATLAS group now.
    pub(crate) fn in_folder_group(&self, path: &Path) -> bool {
        self.group_checks().iter().any(|c| c.path == path)
    }

    /// Atlases known here (found beside the image, dropped in, or on the
    /// atlas page) that were taken out of this folder's group.
    fn taken_out(&self) -> Vec<Check> {
        let r = &self.regions;
        let set = self.folder_set();
        let mut out: Vec<Check> = Vec::new();
        for c in r.folder_checks.iter().chain(r.checks.iter()) {
            if c.verdict == Verdict::Atlas
                && set.removed.contains(&c.path)
                && !out.iter().any(|o| o.path == c.path)
            {
                out.push(c.clone());
            }
        }
        out
    }

    /// Take an atlas out of this folder's group (the row's ×). It stays
    /// known, so it can come back from ADD or the atlas page.
    pub(crate) fn atlas_take_out(&mut self, p: &Path, cx: &mut Context<Self>) {
        if let Some(set) = self.folder_set_mut() {
            set.shown.retain(|x| x != p);
            if !set.removed.iter().any(|x| x == p) {
                set.removed.push(p.to_path_buf());
            }
        }
        self.folder_changed(cx);
    }

    /// Put an atlas back in this folder's group (ADD, the atlas page's
    /// "Use in this folder"); one switched off everywhere is switched on.
    pub(crate) fn atlas_put_back(&mut self, p: &Path, cx: &mut Context<Self>) {
        let off = self.regions.settings.file(p).use_ == Some(false);
        if off {
            self.regions.settings.file_mut(p).use_ = Some(true);
        }
        if let Some(set) = self.folder_set_mut() {
            set.removed.retain(|x| x != p);
        }
        if off {
            self.regions_settings_changed(true, cx);
        } else {
            self.folder_changed(cx);
        }
    }

    /// The ADD rows: one per atlas taken out of this folder, laid out like
    /// the GET rows under them (AtlasBack 01 A).
    fn add_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        for (k, ch) in self.taken_out().into_iter().enumerate() {
            let name = if ch.short.is_empty() {
                vb_app::names::short(
                    &ch.path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                )
            } else {
                ch.short.clone()
            };
            let note = format!(
                "{} · {}",
                ch.space.mark(),
                self.tr("不在这个文件夹", "not in this folder")
            );
            let path = ch.path.clone();
            let button = ui::hit(SharedId(format!("atlas-add-{k}")))
                .px(px(10.0))
                .h(px(20.0))
                .flex()
                .flex_none()
                .items_center()
                .rounded(px(3.0))
                .border_1()
                .border_color(line(0.25))
                .cursor_pointer()
                .text_color(c(TEXT))
                .hover(|s| s.bg(line(0.10)))
                .child(ui::mono("ADD", 9.0))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.atlas_put_back(&path, cx);
                }));
            out.push(
                div()
                    .min_h(px(28.0))
                    .py(px(4.0))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(c(TEXT_3))
                    .child(
                        div().w(px(22.0)).flex().flex_none().justify_center().child(
                            div()
                                .size(px(9.0))
                                .border_1()
                                .border_dashed()
                                .border_color(line(0.25)),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(ui::prose(name).text_size(px(12.0)).line_height(px(16.0)))
                            .child(ui::prose(note.to_uppercase()).font_family(ui::MONO).text_size(px(9.0)).text_color(c(TEXT_4))),
                    )
                    .child(button)
                    .into_any_element(),
            );
        }
        out
    }

    /// Put the dragged atlas before `before` in this folder's order.
    pub(crate) fn move_atlas(&mut self, moved: &Path, before: &Path, cx: &mut Context<Self>) {
        if moved == before {
            cx.notify();
            return;
        }
        let mut order: Vec<PathBuf> = self.group_checks().into_iter().map(|c| c.path).collect();
        order.retain(|p| p != moved);
        let at = order
            .iter()
            .position(|p| p == before)
            .unwrap_or(order.len());
        order.insert(at, moved.to_path_buf());
        if let Some(set) = self.folder_set_mut() {
            set.order = order;
        }
        self.folder_changed(cx);
    }

    /// "作为我的分割打开（复制）": load the label image as the segmentation;
    /// saving writes our own file, the atlas stays as it is.
    pub(crate) fn open_atlas_as_seg(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.use_labels(SegChoice::File(path.clone()));
        if self.labels_path.as_ref() == Some(&path) {
            // Never write over the atlas: saving goes to our own file.
            if self.save_path == path {
                let stem = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let stem = vb_core::nifti::file_stem(&stem)
                    .unwrap_or(&stem)
                    .to_string();
                self.save_path = path.with_file_name(format!("{stem}_voxelbase_dseg.nii.gz"));
            }
            self.viewer.show_labels = true;
            // The atlas's own names (and the person's name table for it),
            // unless the file has a table of its own beside it.
            if !vb_app::label_table_path(&path).exists()
                && let Some(c) = self.regions.checks.iter().find(|c| c.path == path)
            {
                let names = c.names.clone().unwrap_or_default();
                self.viewer.name_labels_as_atlas(&names);
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.show_toast(
                format!(
                    "{}{name}",
                    self.tr(
                        "作为你的分割打开（存为副本）· ",
                        "Opened as your segmentation (saved as a copy) · "
                    )
                ),
                true,
                cx,
            );
        }
        self.changed(cx);
    }

    // --- ⌘K: copy a region into my segmentation (05′) ------------------------

    /// The region at the crosshair, from the first source that names it.
    pub(crate) fn region_here(&self) -> Option<(Arc<Atlas>, u32, String)> {
        self.sources_at(self.viewer.cursor)
            .into_iter()
            .find_map(|s| match s.answer {
                Ok(Answer::Here(h)) => Some((s.atlas.clone(), h[0].key, h[0].name.clone())),
                _ => None,
            })
    }

    /// Copy the region at the crosshair into the user's segmentation as a
    /// new label named after it and its source; the atlas is not touched.
    pub(crate) fn copy_region(&mut self, cx: &mut Context<Self>) {
        let Some((a, key, name)) = self.region_here() else {
            let t = self.tr(
                "十字线不在哪个图谱的区里",
                "The crosshair is in no atlas region",
            );
            self.show_toast(t.to_string(), false, cx);
            return;
        };
        let Ok(reach) = self.reach_for(&a.check) else {
            return;
        };
        if self.session.is_some() {
            let t = self.tr(
                "共享房间里不复制图谱区",
                "Regions are not copied in a shared room",
            );
            self.show_toast(t.to_string(), false, cx);
            return;
        }
        self.bring_labels_now();
        let th = self.regions.settings.threshold(&a.check.path);
        let dims = self.viewer.image.dims();
        let affine = self.viewer.image.affine();
        let Some(inv) = affine.inverse() else { return };
        // The image voxels to look at: the region's box carried back, or
        // the whole image through a warp.
        let whole = (
            [0i64; 3],
            [
                dims.0[0] as i64 - 1,
                dims.0[1] as i64 - 1,
                dims.0[2] as i64 - 1,
            ],
        );
        let (lo, hi) = a
            .bounds(key)
            .and_then(|(lo, hi)| {
                let mut b = ([i64::MAX; 3], [i64::MIN; 3]);
                for k in 0..8 {
                    let p = [
                        if k & 1 == 0 { lo[0] } else { hi[0] },
                        if k & 2 == 0 { lo[1] } else { hi[1] },
                        if k & 4 == 0 { lo[2] } else { hi[2] },
                    ];
                    let v = inv.apply(reach.back(p)?);
                    for (i, x) in v.iter().enumerate() {
                        b.0[i] = b.0[i].min(x.floor() as i64 - 1);
                        b.1[i] = b.1[i].max(x.ceil() as i64 + 1);
                    }
                }
                Some(b)
            })
            .unwrap_or(whole);
        let (lo, hi) = (
            [0, 1, 2].map(|i| lo[i].max(0)),
            [0, 1, 2].map(|i| hi[i].min(whole.1[i])),
        );
        let source = a.check.short.clone();
        let task = cx.background_executor().spawn(async move {
            let mut voxels = Vec::new();
            for z in lo[2]..=hi[2] {
                for y in lo[1]..=hi[1] {
                    for x in lo[0]..=hi[0] {
                        let w = affine.apply([x as f64, y as f64, z as f64]);
                        if reach.there(w).and_then(|q| a.key_at(q, th)) == Some(key) {
                            voxels.push([x as u32, y as u32, z as u32]);
                        }
                    }
                }
            }
            voxels
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let voxels = task.await;
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                if voxels.is_empty() {
                    let t = this.tr(
                        "这个区在这张影像上没有体素",
                        "The region has no voxels on this image",
                    );
                    this.show_toast(t.to_string(), false, cx);
                    return;
                }
                let label_name = if source.is_empty() {
                    name.clone()
                } else {
                    format!("{name} ({source})")
                };
                let Some(id) = this.viewer.add_label(Some(&label_name)) else {
                    let t = this.tr("标签编号用完了", "No label numbers left");
                    this.show_toast(t.to_string(), false, cx);
                    return;
                };
                let (_, left) = this.viewer.write_region(voxels, id);
                this.viewer.show_labels = true;
                let mut t = format!(
                    "{}{label_name}",
                    this.tr("已复制到你的分割 · ", "Copied to your segmentation · ")
                );
                if left > 0 {
                    t.push_str(&match vb_app::i18n::english() {
                        true => format!(" · {left} voxels kept their label"),
                        false => format!(" · {left} 个体素已有标签，没改"),
                    });
                }
                this.show_toast(t, true, cx);
                this.changed(cx);
            });
        })
        .detach();
    }

    // --- The readout: space, MNI ≈, ⌘C (03 A, R7) ------------------------------

    /// The image's space as the readout writes it: MNI, MNI ≈, TAL,
    /// NATIVE, or ? (pick by hand).
    pub(crate) fn space_word(&self) -> Option<(String, bool)> {
        if !self.regions_present() {
            return None;
        }
        let x = self.to_mni_cached();
        let space = self.image_space_cached();
        Some(match (space, &x) {
            (Space::Mni, _) => ("MNI".into(), false),
            (Space::Talairach, _) => ("TAL".into(), false),
            (Space::Native | Space::Unknown, Some(_)) => ("MNI ≈".into(), false),
            (Space::Native, None) => ("NATIVE".into(), false),
            (Space::Unknown, None) => ("?".into(), true),
        })
    }

    /// The little mark over x y z, top right of the readout; ? opens the
    /// spaces to pick from (03 C as A's fallback).
    pub(crate) fn space_mark(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (word, pick) = self.space_word()?;
        let tip = match self.to_mni_cached() {
            Some(x) if self.image_space_cached() != Space::Mni => {
                let f = x
                    .file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let how = if x.affine_only {
                    self.tr("仿射，约 ±5 mm", "affine, about ±5 mm")
                } else {
                    self.tr("非线性", "nonlinear")
                };
                format!("{}{f} · {how}", self.tr("经 ", "via "))
            }
            _ => match self.regions.image.as_ref() {
                Some((_, _, why)) if !why.is_empty() => why.clone(),
                _ => self
                    .tr("空间认不出：点它选", "Space unknown: click to pick")
                    .to_string(),
            },
        };
        let open = self.regions.space_pick;
        let mut mark = ui::hit("readout-space")
            .absolute()
            .top(px(6.0))
            .right(px(12.0))
            .px(px(4.0))
            .rounded(px(3.0))
            .child(ui::mono(word, 9.0).text_color(c(if pick { TEXT_2 } else { TEXT_4 })))
            .tooltip(move |_, cx| cx.new(|_| ui::Tip(tip.clone().into(), "".into())).into());
        if pick {
            mark = mark
                .cursor_pointer()
                .border_1()
                .border_color(line(0.3))
                .hover(|s| s.bg(line(0.1)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.regions.space_pick = !this.regions.space_pick;
                    cx.notify();
                }));
        }
        // Pinned to the card's top right: a plain child would sit where it
        // falls in the column (over the REGION row), since an absolute box
        // is placed against its own parent.
        let mut out = div().absolute().top_0().right_0().child(mark);
        if open {
            let mut menu = div()
                .absolute()
                .top(px(24.0))
                .right(px(12.0))
                .p(px(4.0))
                .flex()
                .flex_col()
                .rounded(px(6.0))
                .bg(c(ui::PANEL))
                .border_1()
                .border_color(line(0.15));
            for (k, (sp, zh, en)) in [
                (Space::Mni, "MNI", "MNI"),
                (Space::Talairach, "Talairach", "Talairach"),
                (Space::Native, "原生（本被试）", "Native (this subject)"), // i18n: pair
            ]
            .into_iter()
            .enumerate()
            {
                menu = menu.child(
                    ui::hit(SharedId(format!("space-pick-{k}")))
                        .px(px(8.0))
                        .h(px(22.0))
                        .flex()
                        .items_center()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .text_size(px(12.0))
                        .text_color(c(TEXT_2))
                        .hover(|s| s.bg(line(0.08)).text_color(c(TEXT)))
                        .child(self.tr(zh, en).to_string())
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.pick_image_space(sp, cx);
                        })),
                );
            }
            // Drawn last, over the rows that follow in the card.
            out = out.child(gpui::deferred(menu.occlude()).with_priority(1));
        }
        Some(out.into_any_element())
    }

    /// The image's space picked by hand: kept like an atlas's (atlases.json).
    pub(crate) fn pick_image_space(&mut self, sp: Space, cx: &mut Context<Self>) {
        self.regions.space_pick = false;
        let Some(path) = self.image_path.clone() else {
            return;
        };
        self.regions.settings.file_mut(&path).space = Some(sp);
        self.regions.image = None;
        self.regions_settings_changed(false, cx);
        self.regions_fill(cx);
    }

    /// The grey MNI line under x y z when the image reaches MNI through a
    /// transform (03 A).
    pub(crate) fn mni_line(&self) -> Option<Div> {
        if !matches!(self.image_space_cached(), Space::Native | Space::Unknown) {
            return None;
        }
        let x = self.to_mni_cached()?;
        let m = x.apply(self.viewer.cursor)?;
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(44.0))
                        .flex_none()
                        .child(ui::mono("MNI ≈", 9.0).text_color(c(TEXT_4))),
                )
                .child(
                    ui::mono(format!("{:.1}  {:.1}  {:.1}", m[0], m[1], m[2]), 11.0)
                        .text_color(c(TEXT_3)),
                ),
        )
    }

    /// One line for ⌘C and a new note (03, R7): "−34.2 −28.1 52.3 MNI ·
    /// precentral (aparc+aseg) · Area 4a (EZ)". Names whole (07′).
    pub(crate) fn readout_line(&self) -> Option<String> {
        if !self.regions_present() {
            return None;
        }
        let w = self.viewer.cursor;
        let (p, word) = match (self.image_space_cached(), self.to_mni_cached()) {
            (Space::Mni, _) => (w, "MNI"),
            (Space::Talairach, _) => (w, "TAL"),
            (_, Some(x)) => (x.apply(w).unwrap_or(w), "MNI ≈"),
            _ => (w, ""),
        };
        let mut parts = vec![
            format!("{:.1} {:.1} {:.1} {word}", p[0], p[1], p[2])
                .trim()
                .to_string(),
        ];
        for s in self.sources_at(w) {
            let src = if s.atlas.check.short.is_empty() {
                s.atlas
                    .check
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                s.atlas.check.short.clone()
            };
            if let Ok(Answer::Here(h)) = &s.answer {
                let h = &h[0];
                let pct =
                    h.p.map(|p| format!(", {:.0}%", p * 100.0))
                        .unwrap_or_default();
                parts.push(format!("{} ({src}{pct})", h.name));
            }
        }
        (parts.len() > 1).then(|| parts.join(" · "))
    }

    /// ⌘C with the readout to say something: the line on the clipboard.
    pub(crate) fn copy_readout(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(line) = self.readout_line() else {
            return false;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(line.clone()));
        self.show_toast(
            format!("{}{line}", self.tr("已复制 · ", "Copied · ")),
            true,
            cx,
        );
        true
    }
}

impl VoxelBase {
    // --- GET: standard atlases fetched on request (05 A, R5) ---------------------

    /// The offers not fetched yet: name, size · licence, GET. GET opens
    /// where from, how big and the licence, with 下载 / 取消; nothing goes
    /// on the network before 下载.
    pub(crate) fn offer_rows(
        &self,
        place: &'static str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        for o in atlas::OFFERS.iter().filter(|o| !o.fetched()) {
            let key = o.key;
            let getting = self.regions.getting.contains(&key);
            let asking = self.regions.get_ask == Some(key);
            let (lz, le) = o.licence;
            let note = format!("{} · {}", o.size(), self.tr(lz, le));
            let button = if getting {
                div()
                    .flex_none()
                    .child(ui::mono(self.tr("下载中…", "fetching…"), 9.0).text_color(c(TEXT_3)))
                    .into_any_element()
            } else {
                ui::hit(SharedId(format!("get-{place}-{key}")))
                    .px(px(10.0))
                    .h(px(20.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(3.0))
                    .border_1()
                    .border_color(line(if asking { 0.5 } else { 0.25 }))
                    .cursor_pointer()
                    .text_color(c(TEXT_2))
                    .hover(|s| s.bg(line(0.10)).text_color(c(TEXT)))
                    .child(ui::mono("GET", 9.0))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.regions.get_ask = if this.regions.get_ask == Some(key) {
                            None
                        } else {
                            Some(key)
                        };
                        cx.notify();
                    }))
                    .into_any_element()
            };
            // The name first; its size and licence on a small line under
            // it (names.md: control > name > note), so a long licence
            // never squeezes the name or pushes GET out of the card.
            out.push(
                div()
                    .min_h(px(28.0))
                    .py(px(4.0))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(c(TEXT_3))
                    .child(
                        div().w(px(22.0)).flex().flex_none().justify_center().child(
                            div()
                                .size(px(9.0))
                                .border_1()
                                .border_dashed()
                                .border_color(line(0.25)),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(ui::prose(o.name).text_size(px(12.0)).line_height(px(16.0)))
                            .child(ui::prose(note.to_uppercase()).font_family(ui::MONO).text_size(px(9.0)).text_color(c(TEXT_4))),
                    )
                    .child(button)
                    .into_any_element(),
            );
            if asking && !getting {
                // The atlas is named on the row above; its file name and
                // the full address are long unbroken strings that would run
                // out of the panel, so the sentence names neither.
                let kept = nav::short_path(&atlas::downloads_dir());
                let words = match vb_app::i18n::english() {
                    false => format!(
                        "从 TemplateFlow 下载这个图谱和它的名字表，共 {}，{}。放在 {}，加入图谱。",
                        o.size(),
                        lz,
                        kept
                    ),
                    true => format!(
                        "Fetch this atlas and its names from TemplateFlow, {} in all, {}. Kept in {}, added to the atlases.",
                        o.size(),
                        le,
                        kept
                    ),
                };
                let choice = |id: String, label: &'static str, strong: bool| {
                    ui::hit(SharedId(id))
                        .px(px(8.0))
                        .h(px(20.0))
                        .flex()
                        .items_center()
                        .rounded(px(3.0))
                        .cursor_pointer()
                        .text_size(px(11.0))
                        .when(strong, |d| d.bg(c(TEXT)).text_color(c(INK)))
                        .when(!strong, |d| {
                            d.text_color(c(TEXT_3)).hover(|s| s.bg(line(0.1)))
                        })
                        .child(label)
                };
                out.push(
                    div()
                        .pl(px(36.0))
                        .pr(px(6.0))
                        .pb(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(ui::prose(words).text_size(px(11.0)).text_color(c(TEXT_3)))
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .child(
                                    choice(
                                        format!("get-yes-{place}-{key}"),
                                        self.tr("下载", "Fetch"),
                                        true,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.fetch_offer(key, cx);
                                        },
                                    )),
                                )
                                .child(
                                    choice(
                                        format!("get-no-{place}-{key}"),
                                        self.tr("取消", "Cancel"),
                                        false,
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.regions.get_ask = None;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                        .into_any_element(),
                );
            }
        }
        out
    }

    /// 下载 pressed: fetch off the main thread; once here, its folder joins
    /// the atlas paths and it is looked at like any other.
    fn fetch_offer(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let Some(o) = atlas::OFFERS.iter().find(|o| o.key == key) else {
            return;
        };
        self.regions.get_ask = None;
        if self.regions.getting.contains(&key) {
            return;
        }
        self.regions.getting.push(key);
        let task = cx
            .background_executor()
            .spawn(async move { atlas::fetch(o) });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let got = task.await;
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                this.regions.getting.retain(|k| *k != key);
                match got {
                    Ok(_) => {
                        let dir = atlas::downloads_dir();
                        if !this.regions.settings.paths.contains(&dir) {
                            this.regions.settings.paths.push(dir);
                        }
                        this.regions_settings_changed(true, cx);
                        let t = format!("{}{}", this.tr("已下载 · ", "Fetched · "), o.name);
                        this.show_toast(t, true, cx);
                    }
                    Err(e) => {
                        let t = format!("{}{e}", this.tr("下载失败：", "Could not fetch: "));
                        this.show_toast(t, false, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The rows' names: the short name, and what tells apart two of one name
/// (LayersTidy 01: SCHAEFER 100, SCHAEFER 400).
fn group_names(checks: &[Check]) -> Vec<String> {
    let base: Vec<String> = checks
        .iter()
        .map(|ch| {
            if ch.short.is_empty() {
                vb_app::names::short(&file_name(&ch.path))
            } else {
                ch.short.clone()
            }
        })
        .collect();
    let files: Vec<String> = checks.iter().map(|c| file_name(&c.path)).collect();
    let apart = atlas::tell_apart(&base, &files);
    base.into_iter()
        .zip(apart)
        .map(|(b, a)| if a.is_empty() { b } else { format!("{b} {a}") })
        .collect()
}
