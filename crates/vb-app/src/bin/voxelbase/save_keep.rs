//! Edits that stay with their file (board SaveKeep 02 A): opening another
//! file keeps the open one's unsaved segmentation, with its history, in
//! memory instead of asking; it comes back when that file opens again.
//! SAVE writes the open file's; the others are saved or dropped from the
//! list beside it (04 A) or all at once when leaving (05 A).

use super::*;
use std::path::Path;

/// How many files' edits are kept at once; one more asks first (02 A).
pub(crate) const KEEP_LIMIT: usize = 8;

/// A file's segmentation with its history, while another file is open.
pub(crate) struct Parked {
    pub seg: vb_seg::Replica,
    pub labels_path: Option<PathBuf>,
    pub save_path: PathBuf,
    pub save_override: Option<PathBuf>,
    pub saved_at: (usize, usize),
    pub saved_tip: Option<vb_app::OpId>,
    pub saved_table: vb_app::LabelTable,
}

impl Parked {
    /// Whether anything differs from what was saved (a shared file is
    /// kept here even when nothing does).
    fn changed(&self) -> bool {
        self.seg.undo_depth() != self.saved_at.0
            || self.seg.undo_tip() != self.saved_tip
            || self.seg.table != self.saved_table
    }

    fn steps(&self) -> usize {
        if self.saved_at == RESTORED {
            return 0;
        }
        self.seg.undo_depth().abs_diff(self.saved_at.0)
    }
}

/// `saved_at` of a segmentation restored from a draft (R5): it has no
/// history, and is unsaved until it is saved.
pub(crate) const RESTORED: (usize, usize) = (usize::MAX, usize::MAX);

/// A file with unsaved edits, as the SAVE list and the sheet show it.
#[derive(Clone, Debug)]
pub(crate) struct Edited {
    pub image: PathBuf,
    /// Brush steps since the last save (0: only the label table changed).
    pub steps: usize,
    /// The open file.
    pub open: bool,
    /// The segmentation's name (its file's stem, or “new”).
    pub seg: String,
    /// Restored from a draft (R5).
    pub draft: bool,
}

impl VoxelBase {
    /// Brush steps of the open file since its last save (0 when only the
    /// label table changed).
    pub(crate) fn open_steps(&self) -> usize {
        if self.saved_at == RESTORED {
            return 0;
        }
        self.viewer.seg.undo_depth().abs_diff(self.saved_at.0)
    }

    /// Before `next` replaces the open file: its unsaved edits go aside.
    /// `force`: even with nothing unsaved (the shared file, whose session
    /// goes on applying colleagues' edits to it).
    pub(crate) fn park_open_edits(&mut self, next: Option<&Path>, force: bool) {
        let Some(old) = self.image_path.clone() else {
            return;
        };
        if next == Some(old.as_path()) || self.viewer.mesh_only || (!force && !self.unsaved()) {
            return;
        }
        let kept = self.take_edits();
        self.parked.insert(old, kept);
    }

    /// The open file's segmentation and where it saves, taken out (an
    /// empty one is left).
    pub(crate) fn take_edits(&mut self) -> Parked {
        let empty = vb_seg::LabelVolume::new(self.viewer.image.dims(), self.viewer.image.affine());
        let seg = std::mem::replace(&mut self.viewer.seg, vb_seg::Replica::new(1, empty));
        Parked {
            seg,
            labels_path: self.labels_path.clone(),
            save_path: self.save_path.clone(),
            save_override: self.save_override.clone(),
            saved_at: self.saved_at,
            saved_tip: self.saved_tip,
            saved_table: self.saved_table.clone(),
        }
    }

    /// The file that just opened gets its kept edits back.
    pub(crate) fn unpark_edits(&mut self) {
        let Some(p) = self
            .image_path
            .as_ref()
            .and_then(|path| self.parked.remove(path))
        else {
            return;
        };
        self.put_edits(p);
    }

    /// Put a taken-out segmentation on the open image (it must be on the
    /// same grid).
    pub(crate) fn put_edits(&mut self, p: Parked) {
        match self.viewer.put_seg(p.seg) {
            Ok(_) => {
                self.labels_path = p.labels_path;
                self.save_path = p.save_path;
                self.save_override = p.save_override;
                self.saved_at = p.saved_at;
                self.saved_tip = p.saved_tip;
                self.saved_table = p.saved_table;
                // The saved labels are not offered over the kept ones.
                self.labels_offered = true;
            }
            Err(_) => {
                self.viewer.notice = Some(
                    self.tr(
                        "这个文件的网格变了，内存里没存的修改用不上了",
                        "This file's grid changed: its unsaved edits in memory no longer fit",
                    )
                    .into(),
                );
            }
        }
    }

    /// Every file with unsaved edits: the open one first, then the kept
    /// ones in path order.
    pub(crate) fn edited_files(&self) -> Vec<Edited> {
        let mut out = Vec::new();
        if let Some(p) = &self.image_path
            && !self.viewer.mesh_only
            && self.unsaved()
        {
            out.push(Edited {
                image: p.clone(),
                steps: self.open_steps(),
                open: true,
                seg: self.seg_name(self.labels_path.as_deref()),
                draft: self.saved_at == RESTORED,
            });
        }
        out.extend(self.parked.iter().filter(|(_, p)| p.changed()).map(|(image, p)| Edited {
            image: image.clone(),
            steps: p.steps(),
            open: false,
            seg: self.seg_name(p.labels_path.as_deref()),
            draft: p.saved_at == RESTORED,
        }));
        out
    }

    /// A segmentation as the lists name it.
    fn seg_name(&self, labels: Option<&Path>) -> String {
        labels.map_or_else(|| self.tr("新分割", "new").to_string(), stem)
    }

    /// Whether `image` has unsaved edits (open or kept).
    pub(crate) fn file_edited(&self, image: &Path) -> bool {
        self.parked.contains_key(image)
            || (self.image_path.as_deref() == Some(image) && self.unsaved())
    }

    /// The files kept aside (not the open one).
    pub(crate) fn kept_count(&self) -> usize {
        self.parked.values().filter(|p| p.changed()).count()
    }

    /// Save `image`'s edits: the open file through SAVE, a kept one
    /// written from memory. Returns whether it was written.
    pub(crate) fn save_file(&mut self, image: &Path, cx: &mut Context<Self>) -> bool {
        if self.image_path.as_deref() == Some(image) {
            self.save(cx);
            return !self.unsaved();
        }
        let Some(mut p) = self.parked.remove(image) else {
            return true;
        };
        if p.labels_path.is_none() && p.save_override.is_none() {
            p.save_path = vb_app::files::fresh_beside(&p.save_path);
        }
        let result = (|| -> Result<(), String> {
            if let Some(dir) = p.save_path.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            vb_app::files::ensure_derivative_description(&p.save_path)
                .map_err(|e| e.to_string())?;
            let forms = vb_app::forms_for(p.labels_path.as_deref(), Some(image));
            vb_core::nifti::write_volume_in(&p.save_path, &p.seg.labels.to_dense(), forms)
                .map_err(|e| e.to_string())?;
            std::fs::write(
                vb_app::label_table_path(&p.save_path),
                p.seg.table.to_itksnap(),
            )
            .map_err(|e| e.to_string())
        })();
        match result {
            Ok(()) => {
                let saved = p.save_path.clone();
                // The shared file's segmentation stays: its session goes on.
                if self.share_bg.iter().any(|b| b.path == image) {
                    p.saved_at = (p.seg.undo_depth(), p.seg.redo_depth());
                    p.saved_tip = p.seg.undo_tip();
                    p.saved_table = p.seg.table.clone();
                    self.parked.insert(image.to_path_buf(), p);
                }
                self.saved_bloom(image);
                let dicom = self.nav.ws.as_mut().is_some_and(|ws| {
                    ws.find(image)
                        .is_some_and(|i| ws.record_dicom_save(i, &saved))
                });
                if !dicom {
                    self.rescan();
                }
                true
            }
            Err(e) => {
                let name = file_name(&p.save_path);
                self.parked.insert(image.to_path_buf(), p);
                let prefix = self.tr("保存失败", "Save failed");
                self.show_toast(format!("{prefix} · {name}: {e}"), false, cx);
                self.motion
                    .play(vb_app::rhythm::Motif::Notice, vb_app::dots::seed_of(&name));
                false
            }
        }
    }

    /// Drop `image`'s unsaved edits: the open file goes back to what was
    /// saved (or to none), a kept one is forgotten.
    pub(crate) fn drop_edits(&mut self, image: &Path) {
        vb_app::drafts::remove(&self.cache_root(), image);
        self.save_ui.drafted.remove(image);
        if self.image_path.as_deref() != Some(image) {
            // The shared file's edits are in the share too: they stay.
            if !self.share_bg.iter().any(|b| b.path == image) {
                self.parked.remove(image);
            }
            return;
        }
        let choice = match self.labels_path.clone() {
            Some(p) if p.exists() => nav::SegChoice::File(p),
            _ => nav::SegChoice::Empty,
        };
        let save_path = self.save_path.clone();
        self.use_labels(choice);
        self.save_path = save_path;
        self.saved_at = (self.viewer.seg.undo_depth(), self.viewer.seg.redo_depth());
        self.saved_tip = self.viewer.seg.undo_tip();
        self.saved_table = self.viewer.seg.table.clone();
        self.dirty = true;
    }

    /// Save every file with unsaved edits (⌥⌘S, the sheet's ↵). Returns
    /// whether all were written.
    pub(crate) fn save_all(&mut self, cx: &mut Context<Self>) -> bool {
        let mut ok = true;
        let files = self.edited_files();
        for e in &files {
            ok &= self.save_file(&e.image, cx);
        }
        if ok && files.iter().any(|e| !e.open) {
            let prefix = self.tr("已保存", "Saved");
            let n = files.len();
            let what = self.tr("个文件", " files");
            self.show_toast(format!("{prefix} · {n}{what}"), true, cx);
        }
        ok
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// --- SAVE in the header (03 A, 03′, 04 A) ------------------------------------

/// SAVE's springs and what it shows meanwhile.
pub(crate) struct SaveUi {
    /// Quiet (0) or lit (1): save.state.
    lit: rows::Fold,
    /// The button as a name field: save.name.
    name: rows::Fold,
    /// The +N list: save.more.
    more: rows::Fold,
    pub more_open: bool,
    /// The name being typed in place of SAVE (03′), and whether the last
    /// ↵ was refused.
    pub naming: Option<String>,
    pub name_bad: bool,
    /// The name last typed, shown while the field folds back.
    name_last: String,
    /// After a save SAVE stays lit until a quarter beat has gone (07′ A).
    held: Option<clock::Instant>,
    /// The count last shown, kept while SAVE goes quiet.
    count: std::cell::Cell<usize>,
    /// A row of the list going (save.row): its line, whether it was saved,
    /// since when.
    leaving: Option<(Edited, bool, clock::Instant, usize)>,
    /// When the sheet (05 A) came up.
    sheet_since: Option<clock::Instant>,
    /// The sheet going after ↵ or “discard”: its rows, whether they were
    /// saved, since when, and what waits on it (leave.saveall).
    sheet_out: Option<(Vec<Edited>, bool, clock::Instant, nav::Guard)>,
    /// The browse slot's × asking “save · discard” (browse.ask).
    pub browse_ask: bool,
    browse_fold: rows::Fold,
    /// The window may close: the sheet has been answered.
    pub may_close: bool,
    /// Since when each file's red dot is on (edit.dot).
    dots: std::collections::BTreeMap<PathBuf, clock::Instant>,
    /// The file saved last and when (saved.bloom).
    bloom: Option<(PathBuf, clock::Instant)>,
    /// R5: the draft timer runs; what each file's last draft was of.
    drafts_started: bool,
    drafted: std::collections::BTreeMap<PathBuf, DraftMark>,
    /// The folder whose drafts were last looked for, and the drafts
    /// offered for it (asked once).
    drafts_root: Option<PathBuf>,
    pub drafts_offer: Vec<vb_app::drafts::Draft>,
}

/// What a draft was written of: history depths, its tip, the table.
type DraftMark = (usize, usize, Option<vb_app::OpId>, String);

impl Default for SaveUi {
    fn default() -> Self {
        Self {
            lit: rows::Fold::new(&vb_app::motion::SAVE_STATE),
            name: rows::Fold::new(&vb_app::motion::SAVE_NAME),
            more: rows::Fold::new(&vb_app::motion::SAVE_MORE).closing_faster(0.6),
            more_open: false,
            naming: None,
            name_bad: false,
            name_last: String::new(),
            held: None,
            count: std::cell::Cell::new(1),
            leaving: None,
            sheet_since: None,
            sheet_out: None,
            browse_ask: false,
            browse_fold: rows::Fold::new(&vb_app::motion::BROWSE_ASK),
            may_close: false,
            dots: Default::default(),
            bloom: None,
            drafts_started: false,
            drafted: Default::default(),
            drafts_root: None,
            drafts_offer: Vec::new(),
        }
    }
}

/// The name a file shows in the SAVE list: its stem.
fn stem(p: &Path) -> String {
    let n = file_name(p);
    n.strip_suffix(".nii.gz")
        .or_else(|| n.strip_suffix(".nii"))
        .unwrap_or(&n)
        .to_string()
}

/// Where `dir` is, as the Idle page's “saves to” writes it: inside the
/// folder relative to it, beside it with `../`, else the whole path.
pub(crate) fn rel_dir(ws: Option<&vb_app::files::Workspace>, dir: Option<&Path>) -> String {
    let Some(ws) = ws else {
        return dir.map_or_else(String::new, |d| format!("{}/", d.display()));
    };
    let root_name = || {
        ws.root
            .file_name()
            .map_or_else(|| ".".into(), |n| n.to_string_lossy().to_string())
    };
    let Some(p) = dir else {
        return format!("{}/", root_name());
    };
    let rel = if let Ok(r) = p.strip_prefix(&ws.root) {
        r.display().to_string()
    } else if let Some(r) = ws.root.parent().and_then(|up| p.strip_prefix(up).ok()) {
        format!("../{}", r.display())
    } else {
        p.display().to_string()
    };
    if rel.is_empty() {
        format!("{}/", root_name())
    } else {
        format!("{rel}/")
    }
}

/// A plain line in Geist Mono, in its own case (file names, paths).
fn plain(text: impl Into<SharedString>, size: f32) -> Div {
    div()
        .font_family(ui::MONO)
        .text_size(px(size))
        .whitespace_nowrap()
        .child(text.into())
}

/// SAVE's tooltip (03′): what is saved, where, under what name.
pub(crate) struct SaveTip {
    what: String,
    to_key: &'static str,
    to: String,
    name_key: &'static str,
    /// Where SAVE writes, and whether a first save takes a fresh name
    /// beside it (looked up only while the tip shows).
    target: PathBuf,
    fresh: bool,
    keys: String,
}

impl gpui::Render for SaveTip {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let row = |k: &'static str, v: String| {
            div()
                .flex()
                .gap(px(8.0))
                .child(ui::mono(k, 9.0).w(px(40.0)).flex_none().opacity(0.6))
                .child(
                    ui::breakable(&v)
                        .font_family(ui::MONO)
                        .text_size(px(10.0))
                        .min_w_0(),
                )
        };
        ui::probe(div(), ui::Probe::Tip, "tip")
            .w(px(300.0))
            .px(px(10.0))
            .py(px(8.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .rounded(px(4.0))
            .bg(c(TEXT))
            .text_color(c(INK))
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .child(ui::prose(&self.what)),
            )
            .child(row(self.to_key, self.to.clone()))
            .child(row(self.name_key, {
                let to = if self.fresh {
                    vb_app::files::fresh_beside(&self.target)
                } else {
                    self.target.clone()
                };
                format!("{} + .labels.txt", file_name(&to))
            }))
            .child(ui::prose(&self.keys).text_size(px(10.0)).opacity(0.6))
    }
}

impl VoxelBase {
    /// Moves SAVE's springs on; true while any of them runs.
    pub(crate) fn save_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let quarter = vb_app::motion::SAVE_STATE.secs() / 2.0;
        let held = self
            .save_ui
            .held
            .is_some_and(|t| t.elapsed().as_secs_f64() < quarter && !self.motion.reduced);
        if !held {
            self.save_ui.held = None;
        }
        let lit = (!self.viewer.mesh_only && self.unsaved()) || held;
        self.save_ui.lit.set(lit);
        self.save_ui.name.set(self.save_ui.naming.is_some());
        if let Some((_, _, at, _)) = &self.save_ui.leaving
            && (at.elapsed().as_secs_f64() >= vb_app::motion::SAVE_ROW.secs()
                || self.motion.reduced)
        {
            self.save_ui.leaving = None;
        }
        if self.save_ui.more_open
            && self.save_ui.leaving.is_none()
            && self.edited_files().is_empty()
        {
            self.save_ui.more_open = false;
        }
        self.save_ui.more.set(self.save_ui.more_open);
        self.save_ui.browse_fold.set(self.save_ui.browse_ask);
        self.drafts_tick(cx);
        // Red dots: on with a file's first edit, off when it is saved.
        let now = clock::Instant::now();
        let edited: Vec<PathBuf> = self.edited_files().into_iter().map(|e| e.image).collect();
        self.save_ui.dots.retain(|p, _| edited.contains(p));
        for p in edited {
            self.save_ui.dots.entry(p).or_insert(now);
        }
        let beat = vb_app::rhythm::TEMPO.beat();
        let dots_moving = !self.motion.reduced
            && (self
                .save_ui
                .dots
                .values()
                .any(|t| t.elapsed().as_secs_f64() < vb_app::motion::EDIT_DOT.secs())
                || self
                    .save_ui
                    .bloom
                    .as_ref()
                    .is_some_and(|(_, t)| t.elapsed().as_secs_f64() < 2.0 * beat));
        // The sheet gone: what waited on it goes on.
        let out = self.save_ui.sheet_out.as_ref().map(|(rows, saved, at, _)| {
            at.elapsed().as_secs_f64() >= sheet_out_secs(rows.len(), *saved) || self.motion.reduced
        });
        if out == Some(true)
            && let Some((_, _, _, g)) = self.save_ui.sheet_out.take()
        {
            self.continue_guard(g, cx);
        }
        // Traces (MR5): SAVE's state, the bloom, the +N list.
        if ui::probing() {
            let reduced = self.motion.reduced;
            if held || self.save_ui.lit.moving() {
                ui::probe_anim("save-state", &[("p", self.save_ui.lit.eased(reduced))]);
            }
            if let Some((_, t)) = &self.save_ui.bloom {
                let q = t.elapsed().as_secs_f64() / (2.0 * beat);
                if q < 1.0 {
                    ui::probe_anim("saved-bloom", &[("p", q as f32)]);
                }
            }
            if self.save_ui.more.moving() {
                ui::probe_anim("save-more", &[("p", self.save_ui.more.eased(reduced))]);
            }
        }
        held || out.is_some()
            || dots_moving
            || self.save_ui.browse_fold.moving()
            || self
                .save_ui
                .sheet_since
                .is_some_and(|t| t.elapsed().as_secs_f64() < vb_app::motion::LEAVE_SHEET.secs())
            || self.save_ui.leaving.is_some()
            || self.save_ui.lit.moving()
            || self.save_ui.name.moving()
            || self.save_ui.more.moving()
    }

    /// After a save SAVE stays lit a quarter beat, then goes quiet.
    pub(crate) fn save_hold(&mut self) {
        self.save_ui.held = Some(clock::Instant::now());
    }

    /// SAVE pressed or ⌘S: the open file's edits; with none, says so.
    pub(crate) fn save_pressed(&mut self, cx: &mut Context<Self>) {
        if self.save_ui.naming.is_some() {
            self.save_name_take(cx);
            return;
        }
        if self.viewer.mesh_only {
            return;
        }
        if !self.unsaved() {
            let none = self.tr("没有要存的", "Nothing to save");
            self.show_toast(none.into(), true, cx);
            return;
        }
        self.save(cx);
    }

    /// ⌥-click on SAVE or ⇧⌘S: SAVE becomes a field with the name (03′).
    pub(crate) fn save_name_begin(&mut self, cx: &mut Context<Self>) {
        if self.viewer.mesh_only || self.image_path.is_none() {
            return;
        }
        let name = file_name(&self.save_target());
        self.save_ui.name_last = name.clone();
        self.save_ui.naming = Some(name);
        self.save_ui.name_bad = false;
        self.save_ui.more_open = false;
        self.caret = (0, NAME_TYPING);
        self.preedit.clear();
        cx.notify();
    }

    /// Where SAVE writes now: the name a first save will take.
    pub(crate) fn save_target(&self) -> PathBuf {
        if self.labels_path.is_none() && self.save_override.is_none() {
            vb_app::files::fresh_beside(&self.save_path)
        } else {
            self.save_path.clone()
        }
    }

    /// ↵ in the name field: saves under that name, beside the old one.
    pub(crate) fn save_name_take(&mut self, cx: &mut Context<Self>) {
        let Some(typed) = self.save_ui.naming.clone() else {
            return;
        };
        let mut name = typed.trim().to_string();
        if !name.ends_with(".nii.gz") && !name.ends_with(".nii") {
            name.push_str(".nii.gz");
        }
        let to = self.save_path.with_file_name(&name);
        let taken = to.exists() && self.labels_path.as_deref() != Some(to.as_path());
        if typed.trim().is_empty() || name.contains('/') || taken {
            self.save_ui.name_bad = true;
            if taken {
                let msg = self.tr("已有同名的文件", "A file with that name exists");
                self.show_toast(format!("{msg} · {name}"), false, cx);
            }
            cx.notify();
            return;
        }
        self.save_ui.name_last = name;
        self.save_ui.naming = None;
        self.save_override = Some(to.clone());
        self.save_path = to;
        self.save(cx);
    }

    /// Keys while the name is typed: ↵ saves, Esc lets it go.
    pub(crate) fn save_name_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.save_ui.naming.is_none() {
            if e.keystroke.key == "escape" && self.save_ui.more_open {
                self.save_ui.more_open = false;
                cx.notify();
                return true;
            }
            return false;
        }
        match e.keystroke.key.as_str() {
            "enter" => self.save_name_take(cx),
            "escape" => self.save_ui.naming = None,
            "backspace" => {
                if self.preedit.is_empty()
                    && let Some(t) = self.save_ui.naming.as_mut()
                {
                    t.pop();
                    self.save_ui.name_bad = false;
                }
            }
            _ if e.keystroke.modifiers.control || e.keystroke.modifiers.platform => return false,
            _ => {}
        }
        cx.notify();
        true
    }

    /// The text of the name field, for typing.
    pub(crate) fn save_name_text(&mut self) -> Option<&mut String> {
        self.save_ui.name_bad = false;
        self.save_ui.naming.as_mut()
    }

    /// SAVE, and +N when other files have unsaved edits (03 A, 04 A).
    pub(crate) fn save_button(&self, cx: &mut Context<Self>) -> Div {
        let reduced = self.motion.reduced;
        let f = self.save_ui.lit.eased(reduced);
        let g = self.save_ui.name.eased(reduced);
        let steps = if self.unsaved() {
            self.open_steps().max(1)
        } else {
            0
        };
        if steps > 0 {
            self.save_ui.count.set(steps);
        }
        let digits = self.save_ui.count.get().to_string();
        let badge_w = (ui::mono_width(cx, &digits, 10.0) + 8.0).max(16.0);
        // The count's place opens first, then its figures appear.
        let wf = (f / 0.6).min(1.0);
        let fo = ((f - 0.5) / 0.5).clamp(0.0, 1.0);
        let label_w = ui::mono_width(cx, "SAVE", 11.0);
        let base_w = 28.0 + label_w + (badge_w + 4.0) * wf;
        let w = base_w + (NAME_W - base_w) * g;
        let typing = self.save_ui.naming.as_deref();
        let shown_name =
            typing.map_or_else(|| self.save_ui.name_last.clone(), |t| self.with_caret(t));
        let lit = f > 0.5 && g == 0.0;
        let tip = self.save_tip(steps);
        let button = ui::probe_button(div(), "save")
            .id("save")
            .relative()
            .flex_none()
            .h(px(30.0))
            .w(px(w))
            .rounded(px(4.0))
            .border_1()
            .border_color(if self.save_ui.name_bad && typing.is_some() {
                c(LIVE)
            } else {
                line(0.12 * (1.0 - f) * (1.0 - g) + 0.45 * g)
            })
            .bg(ca(ui::SIGNAL, f * (1.0 - g)))
            .overflow_hidden()
            .cursor(if g > 0.5 {
                gpui::CursorStyle::IBeam
            } else {
                gpui::CursorStyle::PointingHand
            })
            .when(lit, |d| d.hover(|s| s.bg(c(0xFFD233))))
            .when(!lit && g == 0.0, |d| d.hover(|s| s.bg(line(0.06))))
            // SAVE, with its count.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(12.0))
                    .flex()
                    .items_center()
                    .opacity(1.0 - g)
                    .child(
                        ui::mono("SAVE", 11.0)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(ui::mix(TEXT_4, INK, f)),
                    )
                    .child(
                        div()
                            .w(px((badge_w + 8.0) * wf))
                            .flex_none()
                            .overflow_hidden()
                            .flex()
                            .justify_end()
                            .child(
                                div()
                                    .flex_none()
                                    .min_w(px(16.0))
                                    .h(px(16.0))
                                    .px(px(4.0))
                                    .rounded(px(8.0))
                                    .bg(c(INK))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        ui::dots(digits, 10.0)
                                            .text_color(c(ui::SIGNAL))
                                            .opacity(fo),
                                    ),
                            ),
                    ),
            )
            // save.fail: a red dot grows once on SAVE and falls back.
            .children(
                motion::Motion::playing(&self.motion.notice)
                    .filter(|_| f > 0.5)
                    .map(|(ph, p)| {
                        let d = 6.0 * ph.live_scale(p);
                        div()
                            .absolute()
                            .top(px(4.0))
                            .right(px(4.0))
                            .child(ui::dot(c(LIVE), d))
                    }),
            )
            // The name field it turns into (03′).
            .when(g > 0.0, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .opacity(g)
                        .child(ui::mono("AS", 9.0).flex_none().text_color(c(TEXT_4)))
                        .child(
                            plain(shown_name, 11.0)
                                .text_color(c(TEXT))
                                .min_w_0()
                                .overflow_hidden(),
                        ),
                )
            })
            .when(typing.is_none(), |d| {
                d.tooltip(move |_, cx| cx.new(|_| tip.clone_tip()).into())
            })
            .on_click(cx.listener(|this: &mut Self, e: &ClickEvent, _, cx| {
                if e.modifiers().alt && this.save_ui.naming.is_none() {
                    this.save_name_begin(cx);
                } else {
                    this.save_pressed(cx);
                }
            }));
        let others = self.kept_count();
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .flex_none()
            .child(button)
            .when(others > 0 && typing.is_none(), |d| {
                d.child(
                    ui::probe_button(div(), "save-more")
                        .id("save-more")
                        .h(px(30.0))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .when(self.save_ui.more_open, |d| d.bg(line(0.08)))
                        .hover(|s| s.bg(line(0.10)))
                        .child(ui::dots(format!("+{others}"), 11.0).text_color(c(ui::SIGNAL)))
                        .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
                            this.save_ui.more_open = !this.save_ui.more_open;
                            cx.notify();
                        })),
                )
            })
    }

    /// What SAVE's tooltip says now.
    fn save_tip(&self, steps: usize) -> SaveTip {
        let title = stem(self.image_path.as_deref().unwrap_or(Path::new(&self.title)));
        let what = if steps == 0 && !self.unsaved() {
            self.tr(
                "{} 的分割没有要存的修改",
                "{}'s segmentation has nothing to save",
            )
            .replace("{}", &title)
        } else if steps == 0 || self.open_steps() == 0 {
            self.tr(
                "存 {} 的分割 · 标签表",
                "Save {}'s segmentation · label table",
            )
            .replace("{}", &title)
        } else {
            let unit = if steps == 1 {
                self.tr("步", "step")
            } else {
                self.tr("步", "steps")
            };
            format!(
                "{} · {steps} {unit}",
                self.tr("存 {} 的分割", "Save {}'s segmentation")
                    .replace("{}", &title)
            )
        };
        SaveTip {
            what,
            to_key: self.tr("到", "to"),
            to: rel_dir(self.nav.ws.as_ref(), self.save_path.parent()),
            name_key: self.tr("名字", "name"),
            target: self.save_path.clone(),
            fresh: self.labels_path.is_none() && self.save_override.is_none(),
            keys: self
                .tr(
                    "⌘S 存这一个　⌥ 点 = 换个名字",
                    "⌘S saves this one · ⌥-click: another name",
                )
                .into(),
        }
    }
}

impl SaveTip {
    fn clone_tip(&self) -> SaveTip {
        SaveTip {
            what: self.what.clone(),
            to_key: self.to_key,
            to: self.to.clone(),
            name_key: self.name_key,
            target: self.target.clone(),
            fresh: self.fresh,
            keys: self.keys.clone(),
        }
    }
}

impl VoxelBase {
    /// How much a file's edits are, as a list row says it.
    pub(crate) fn edits_said(&self, e: &Edited) -> String {
        match e.steps {
            0 if e.draft => self.tr("草稿", "draft").into(),
            0 => self.tr("标签表", "label table").into(),
            1 => format!("1 {}", self.tr("步", "step")),
            n => format!("{n} {}", self.tr("步", "steps")),
        }
    }

    /// A row of the +N list or the leaving sheet: the dot, the file and
    /// its segmentation, how much; pointed at, “save · discard”.
    pub(crate) fn edited_row(
        &self,
        k: usize,
        e: &Edited,
        white: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let group = SharedString::from(format!("edited-{k}"));
        let image = e.image.clone();
        let image2 = e.image.clone();
        let small = |id: String, label: &'static str| {
            ui::probe_button(div(), id.clone())
                .id(SharedString::from(id))
                .h(px(20.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .rounded(px(3.0))
                .cursor_pointer()
                .hover(|s| s.bg(ca(INK, 0.08)))
                .child(ui::mono(label, 9.0))
        };
        div()
            .id(SharedString::from(format!("edited-row-{k}")))
            .group(group.clone())
            .relative()
            .h(px(ROW_H))
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(ui::dot(if white { c(TEXT_4) } else { c(LIVE) }, 6.0).flex_none())
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .gap(px(6.0))
                    .child(plain(stem(&e.image), 11.0))
                    .child(plain(format!("· {}", e.seg), 11.0).opacity(0.55)),
            )
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(96.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(
                        ui::mono(self.edits_said(e), 9.0)
                            .opacity(0.6)
                            .group_hover(group.clone(), |s| s.opacity(0.0)),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(2.0))
                            .opacity(0.0)
                            .group_hover(group, |s| s.opacity(1.0))
                            .child(
                                small(format!("edited-save-{k}"), self.tr("存", "save")).on_click(
                                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.save_row(&image, cx);
                                    }),
                                ),
                            )
                            .child(
                                small(format!("edited-drop-{k}"), self.tr("不要", "discard"))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.drop_row(&image2, cx);
                                    })),
                            ),
                    ),
            )
    }

    /// 存 on a row: that file's edits are written; the row goes.
    fn save_row(&mut self, image: &Path, cx: &mut Context<Self>) {
        let files = self.edited_files();
        let Some(k) = files.iter().position(|e| e.image == image) else {
            return;
        };
        if self.save_file(image, cx) {
            self.save_ui.leaving = Some((files[k].clone(), true, clock::Instant::now(), k));
        }
        self.changed(cx);
    }

    /// 不要 on a row: that file's edits are dropped; the row goes.
    fn drop_row(&mut self, image: &Path, cx: &mut Context<Self>) {
        let files = self.edited_files();
        let Some(k) = files.iter().position(|e| e.image == image) else {
            return;
        };
        self.drop_edits(image);
        self.save_ui.leaving = Some((files[k].clone(), false, clock::Instant::now(), k));
        self.changed(cx);
    }

    /// The +N list under SAVE (04 A): every file with unsaved edits, and
    /// “save all” at its foot.
    pub(crate) fn save_more_card(
        &self,
        layout: &Layout,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let e = self.save_ui.more.eased(self.motion.reduced);
        if e <= 0.0 {
            return None;
        }
        let files = self.edited_files();
        let s = self.scale as f32;
        let h = layout.header;
        let right = (self.frame_size.0 as f32 - (h.x + h.w) as f32) / s + 8.0;
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut list: Vec<(Edited, Option<(bool, f32)>)> =
            files.iter().cloned().map(|f| (f, None)).collect();
        if let Some((f, saved, at, k)) = &self.save_ui.leaving {
            let t = (at.elapsed().as_secs_f64() / vb_app::motion::SAVE_ROW.secs()).clamp(0.0, 1.0);
            let gone = vb_app::ease::LEAVE.at(t) as f32;
            list.insert((*k).min(list.len()), (f.clone(), Some((*saved, gone))));
        }
        for (i, (f, going)) in list.iter().enumerate() {
            // One after another, from the top (save.more).
            let o = ((e - i as f32 * 0.06) / 0.5).clamp(0.0, 1.0);
            let (white, gone) = going.unwrap_or((false, 0.0));
            rows.push(
                div()
                    .h(px(ROW_H * (1.0 - gone)))
                    .overflow_hidden()
                    .opacity(o * (1.0 - gone))
                    .mt(px(-4.0 * (1.0 - o)))
                    .child(self.edited_row(i, f, white, cx))
                    .into_any_element(),
            );
        }
        let n = files.len();
        let head = format!("{} · {n}", self.tr("没存的", "Unsaved"));
        let full = 34.0 + list.len() as f32 * ROW_H + 40.0;
        Some(
            div()
                .absolute()
                .top(px((h.y + h.h) as f32 / s + 2.0))
                .right(px(right))
                .w(px(340.0))
                .h(px(full * e))
                .overflow_hidden()
                .child(
                    ui::probe(div(), ui::Probe::Float, "save-list")
                        .id("save-list")
                        .occlude()
                        .flex()
                        .flex_col()
                        .rounded(px(8.0))
                        .bg(c(TEXT))
                        .text_color(c(INK))
                        .child(
                            div()
                                .h(px(34.0))
                                .px(px(12.0))
                                .flex()
                                .items_center()
                                .child(ui::mono(head, 9.0).opacity(0.6)),
                        )
                        .children(rows)
                        .child(
                            div()
                                .h(px(40.0))
                                .px(px(8.0))
                                .flex()
                                .items_center()
                                .justify_end()
                                .child(
                                    ui::primary("save-all")
                                        .h(px(26.0))
                                        .px(px(10.0))
                                        .text_size(px(10.0))
                                        .child(self.tr("全存", "SAVE ALL"))
                                        .child(ui::mono("⌥⌘S", 9.0).opacity(0.6))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.save_all(cx);
                                            this.save_ui.more_open = false;
                                            this.changed(cx);
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

/// How long the sheet takes to go: with the rows saved one after another
/// and their dots turning white, then LEAVE in a quarter beat.
fn sheet_out_secs(rows: usize, saved: bool) -> f64 {
    let beat = vb_app::rhythm::TEMPO.beat();
    let rows = if saved {
        rows as f64 * beat / 16.0 + beat / 4.0
    } else {
        0.0
    };
    rows + beat / 4.0
}

impl VoxelBase {
    /// Ask before something that waits on unsaved edits.
    pub(crate) fn ask(&mut self, g: nav::Guard) {
        if g.sheet() {
            self.save_ui.sheet_since = Some(clock::Instant::now());
            self.save_ui.more_open = false;
        }
        self.nav.guard = Some(g);
    }

    /// The files the sheet asks about: a closing folder's, else all.
    pub(crate) fn sheet_files(&self) -> Vec<Edited> {
        let mut files = self.edited_files();
        if let Some(nav::Guard::Unload(root)) = &self.nav.guard {
            files.retain(|e| e.image.starts_with(root));
        }
        files
    }

    /// The sheet answered: it goes, then `g` goes on.
    pub(crate) fn sheet_away(&mut self, rows: Vec<Edited>, saved: bool, g: nav::Guard) {
        self.save_ui.sheet_since = None;
        self.save_ui.sheet_out = Some((rows, saved, clock::Instant::now(), g));
    }

    /// The window's close button or ⌘Q: with unsaved edits, the sheet.
    pub(crate) fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.save_ui.may_close || self.edited_files().is_empty() {
            return true;
        }
        if self.nav.guard.is_none() {
            self.ask(nav::Guard::Quit);
            cx.notify();
        }
        false
    }

    /// The sheet asking before leaving (05 A): every file with unsaved
    /// edits, “discard”, “cancel”, “save all and close ↵”.
    pub(crate) fn leave_sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let beat = vb_app::rhythm::TEMPO.beat();
        let reduced = self.motion.reduced;
        let (rows, white, o, guard_on) = match (&self.nav.guard, &self.save_ui.sheet_out) {
            (Some(g), _) if g.sheet() => {
                let t = self.save_ui.sheet_since.map_or(1.0, |t| {
                    t.elapsed().as_secs_f64() / vb_app::motion::LEAVE_SHEET.secs()
                });
                let o = if reduced {
                    1.0
                } else {
                    vb_app::ease::SETTLE.at(t.clamp(0.0, 1.0)) as f32
                };
                (self.sheet_files(), 0.0, o, true)
            }
            (_, Some((rows, saved, at, _))) => {
                let t = at.elapsed().as_secs_f64();
                let total = sheet_out_secs(rows.len(), *saved);
                let away = ((t - (total - beat / 4.0)) / (beat / 4.0)).clamp(0.0, 1.0);
                let o = 1.0 - vb_app::ease::LEAVE.at(away) as f32;
                // Rows turn white one after another (leave.saveall).
                let white = if *saved {
                    (t / (beat / 16.0)) as f32
                } else {
                    0.0
                };
                (rows.clone(), white, o, false)
            }
            _ => return None,
        };
        if o <= 0.0 {
            return None;
        }
        let n = rows.len();
        let head = match (n, self.preferences.language) {
            (1, super::workspace_menu::Language::Chinese) => "1 个文件有没存的修改".to_string(), // i18n: pair
            (_, super::workspace_menu::Language::Chinese) => format!("{n} 个文件有没存的修改"), // i18n: pair
            (1, super::workspace_menu::Language::English) => "1 file has unsaved edits".to_string(),
            (_, super::workspace_menu::Language::English) => {
                format!("{n} files have unsaved edits")
            }
        };
        let btn = |id: &'static str, label: &'static str| {
            ui::probe_button(div(), id)
                .id(id)
                .h(px(30.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(ca(INK, 0.3))
                .cursor_pointer()
                .hover(|s| s.bg(ca(INK, 0.06)))
                .child(ui::mono(label, 10.0))
        };
        let list = rows.iter().enumerate().map(|(k, e)| {
            self.edited_row(k, e, white > k as f32, cx)
                .into_any_element()
        });
        let card = ui::probe(div(), ui::Probe::Float, "guard")
            .id("guard")
            .occlude()
            .w(px(380.0))
            .mt(px(6.0 * (1.0 - o)))
            .py(px(8.0))
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .bg(c(TEXT))
            .text_color(c(INK))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0.0, 0.0, 0.0, 0.5),
                offset: gpui::point(px(0.0), px(16.0)),
                blur_radius: px(40.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .child(
                div()
                    .px(px(14.0))
                    .pt(px(6.0))
                    .pb(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::dot(c(LIVE), 7.0))
                    .child(div().text_size(px(13.0)).child(ui::prose(&head))),
            )
            .children(list)
            .child(
                div()
                    .px(px(12.0))
                    .pt(px(10.0))
                    .pb(px(4.0))
                    .flex()
                    .gap(px(6.0))
                    .child(btn("guard-discard", self.tr("不要", "discard")).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.proceed_guard(false, cx)),
                    ))
                    .child(
                        btn("guard-stay", self.tr("取消", "cancel")).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.nav.guard = None;
                                this.save_ui.sheet_since = None;
                                cx.notify();
                            },
                        )),
                    )
                    .child(div().flex_1())
                    .child(
                        ui::primary("guard-save")
                            .h(px(30.0))
                            .px(px(12.0))
                            .text_size(px(10.0))
                            .child(self.tr("全存再关", "SAVE ALL & CLOSE"))
                            .child(ui::mono("↵", 10.0).opacity(0.6))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.proceed_guard(true, cx);
                            })),
                    ),
            )
            .when(self.session.is_some(), |d| {
                d.child(
                    div().px(px(14.0)).pt(px(6.0)).child(
                        ui::mono("shared room: edits are synced; save writes the file", 9.0)
                            .text_color(ca(INK, 0.6)),
                    ),
                )
            });
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .opacity(o)
                // The interface behind dims (leave.sheet).
                .bg(ca(INK, 0.6))
                .when(guard_on, |d| d.occlude())
                .child(card)
                .into_any_element(),
        )
    }

    /// The browse slot's file has unsaved edits: its × asks first.
    pub(crate) fn browse_edited(&self) -> bool {
        self.browse_path().is_some_and(|p| self.file_edited(&p))
    }

    /// The browse slot's ×, the ask in its place (browse.ask): “save ·
    /// discard”, sliding in as the × fades.
    pub(crate) fn browse_ask_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.save_ui.browse_fold.eased(self.motion.reduced);
        if a <= 0.0 {
            return None;
        }
        let word = |id: &'static str, label: &'static str, save: bool| {
            ui::probe_button(div(), id)
                .id(id)
                .px(px(4.0))
                .h(px(16.0))
                .flex()
                .items_center()
                .rounded(px(3.0))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.10)))
                .child(ui::mono(label, 9.0).text_color(c(if save { ui::SIGNAL } else { TEXT_3 })))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.browse_answer(save, cx);
                }))
        };
        Some(
            div()
                .id("desk-browse-ask")
                .absolute()
                .top(px(-8.0))
                .right(px(-6.0 - 4.0 * (1.0 - a)))
                .h(px(20.0))
                .px(px(2.0))
                .flex()
                .items_center()
                .rounded(px(4.0))
                .bg(c(ui::SURFACE))
                .border_1()
                .border_color(line(0.16))
                .opacity(a)
                .on_hover(cx.listener(|this, over: &bool, _, cx| {
                    if !*over {
                        this.save_ui.browse_ask = false;
                        cx.notify();
                    }
                }))
                .child(word("desk-browse-save", self.tr("存", "save"), true))
                .child(ui::mono("·", 9.0).text_color(c(TEXT_4)))
                .child(word("desk-browse-drop", self.tr("不要", "discard"), false))
                .into_any_element(),
        )
    }

    /// “save” or “discard” on the browse slot: then its file goes.
    fn browse_answer(&mut self, save: bool, cx: &mut Context<Self>) {
        self.save_ui.browse_ask = false;
        let Some(p) = self.browse_path() else {
            return;
        };
        if save {
            if !self.save_file(&p, cx) {
                return;
            }
        } else {
            self.drop_edits(&p);
        }
        self.browse_off(cx);
    }
}

impl VoxelBase {
    /// A file was written: its dots bloom white (saved.bloom).
    pub(crate) fn saved_bloom(&mut self, image: &Path) {
        vb_app::drafts::remove(&self.cache_root(), image);
        self.save_ui.drafted.remove(image);
        self.save_ui.dots.remove(image);
        self.save_ui.bloom = Some((image.to_path_buf(), clock::Instant::now()));
    }

    /// The red dot of a file with unsaved edits, `d` across, as every
    /// block of it and its row in the tree show it (02 A): it comes on
    /// with the first edit (edit.dot) and after a save opens once, turns
    /// white and fades (saved.bloom). All of a file's dots move together.
    pub(crate) fn edit_dot(&self, image: &Path, d: f32) -> Option<Div> {
        let reduced = self.motion.reduced;
        let beat = vb_app::rhythm::TEMPO.beat();
        let (scale, o, white) = if let Some(t) = self.save_ui.dots.get(image) {
            let p = if reduced {
                1.0
            } else {
                vb_app::ease::SETTLE
                    .at((t.elapsed().as_secs_f64() / vb_app::motion::EDIT_DOT.secs()).min(1.0))
                    as f32
            };
            (0.6 + 0.4 * p, p, 0.0)
        } else if let Some((p, t)) = &self.save_ui.bloom
            && p == image
            && !reduced
        {
            let q = (t.elapsed().as_secs_f64() / (2.0 * beat)) as f32;
            if q >= 1.0 {
                return None;
            }
            let first = (q * 2.0).min(1.0);
            let grow = vb_app::ease::SETTLE.at(f64::from(first)) as f32;
            let scale = 1.0 + 0.6 * (grow * std::f32::consts::PI).sin();
            let o = if q < 0.5 { 1.0 } else { 1.0 - (q - 0.5) * 2.0 };
            (scale, o, grow)
        } else {
            return None;
        };
        let size = d * scale;
        Some(
            div()
                .size(px(d))
                .flex()
                .items_center()
                .justify_center()
                .child(ui::dot(ui::mix(LIVE, TEXT, white), size).opacity(o)),
        )
    }
}

// --- Drafts (R5) ---------------------------------------------------------------

impl VoxelBase {
    /// The cache folder (`--cache`, else the default).
    pub(crate) fn cache_root(&self) -> PathBuf {
        self.cache.clone().unwrap_or_else(vb_store::default_cache_dir)
    }

    /// Starts the minute timer once; looks for drafts when a folder is
    /// opened (MR1: none of it moves or speaks).
    fn drafts_tick(&mut self, cx: &mut Context<Self>) {
        if !self.save_ui.drafts_started {
            self.save_ui.drafts_started = true;
            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                if this.update(cx, |this: &mut VoxelBase, cx| this.write_drafts(cx)).is_err() {
                    break;
                }
            })
            .detach();
        }
        let root = self.nav.ws.as_ref().map(|w| w.root.clone());
        if root != self.save_ui.drafts_root {
            self.save_ui.drafts_root = root.clone();
            self.save_ui.drafts_offer = root
                .map(|r| vb_app::drafts::pending(&self.cache_root(), &r))
                .unwrap_or_default()
                .into_iter()
                // Edits already in memory win over a draft of them.
                .filter(|d| !self.file_edited(&d.meta.image))
                .collect();
        }
    }

    /// Every file with unsaved edits that changed since its last draft
    /// gets a new one, written off the main thread.
    pub(crate) fn write_drafts(&mut self, cx: &mut Context<Self>) {
        if self.session.is_some() {
            return;
        }
        let cache = self.cache_root();
        let mut jobs = Vec::new();
        let mut take = |image: &Path,
                        seg: &vb_seg::Replica,
                        save_path: &Path,
                        labels_path: Option<&Path>,
                        drafted: &mut std::collections::BTreeMap<PathBuf, DraftMark>| {
            let table = seg.table.to_itksnap();
            let mark = (seg.undo_depth(), seg.redo_depth(), seg.undo_tip(), table.clone());
            if drafted.get(image) == Some(&mark) {
                return;
            }
            drafted.insert(image.to_path_buf(), mark);
            let meta = vb_app::drafts::Meta {
                image: image.to_path_buf(),
                save_path: save_path.to_path_buf(),
                labels_path: labels_path.map(Path::to_path_buf),
            };
            jobs.push((meta, seg.labels.snapshot(), table));
        };
        if let Some(image) = self.image_path.clone()
            && !self.viewer.mesh_only
            && self.unsaved()
        {
            take(
                &image,
                &self.viewer.seg,
                &self.save_path,
                self.labels_path.as_deref(),
                &mut self.save_ui.drafted,
            );
        }
        for (image, p) in &self.parked {
            take(image, &p.seg, &p.save_path, p.labels_path.as_deref(), &mut self.save_ui.drafted);
        }
        if jobs.is_empty() {
            return;
        }
        cx.background_executor()
            .spawn(async move {
                for (meta, vol, table) in jobs {
                    if let Err(e) = vb_app::drafts::write(&cache, &meta, &vol, &table) {
                        log::warn!("draft of {}: {e}", meta.image.display());
                    }
                }
            })
            .detach();
    }

    /// “Restore” on the drafts card: each draft goes back to its file as
    /// unsaved edits (the open file at once, the others when they open).
    fn restore_drafts(&mut self, cx: &mut Context<Self>) {
        let offer = std::mem::take(&mut self.save_ui.drafts_offer);
        let mut failed = 0;
        let mut switched: Option<String> = None;
        for d in offer {
            let read = vb_core::nifti::read_labels(&d.labels).map_err(|e| e.to_string());
            let Ok(vol) = read else {
                failed += 1;
                continue;
            };
            let mut seg = vb_seg::Replica::new(1, vb_seg::LabelVolume::from_dense(&vol));
            if let Ok(text) = std::fs::read_to_string(&d.table)
                && let Ok(rows) = vb_seg::LabelTable::parse_itksnap(&text)
            {
                for (id, info) in rows {
                    seg.table.set_initial(id, info);
                }
            }
            let m = d.meta;
            if self.image_path.as_deref() == Some(m.image.as_path()) {
                // The open image has another segmentation than the draft's
                // (BUG-30): say that it is the draft's now.
                let other = self.labels_path != m.labels_path;
                match self.viewer.put_seg(seg) {
                    Ok(_) => {
                        if other {
                            switched = Some(self.draft_seg_name(m.labels_path.as_deref()));
                        }
                        self.labels_path = m.labels_path;
                        self.save_path = m.save_path;
                        self.saved_at = RESTORED;
                        self.saved_tip = None;
                        self.labels_offered = true;
                    }
                    Err(_) => failed += 1,
                }
            } else {
                self.parked.insert(
                    m.image,
                    Parked {
                        seg,
                        labels_path: m.labels_path,
                        save_path: m.save_path,
                        save_override: None,
                        saved_at: RESTORED,
                        saved_tip: None,
                        saved_table: vb_app::LabelTable::default(),
                    },
                );
            }
        }
        if failed > 0 {
            let msg = self.tr("有草稿读不回来", "Some drafts could not be read");
            self.show_toast(format!("{msg} · {failed}"), false, cx);
        } else if let Some(name) = switched {
            let msg = self
                .tr("草稿是在 {name} 上改的，分割换成了它", "The draft was drawn on {name}; that is the segmentation now")
                .replace("{name}", &name);
            self.show_toast(msg, true, cx);
        }
        self.changed(cx);
    }

    /// “Discard” on the drafts card: they are forgotten.
    fn discard_drafts(&mut self, cx: &mut Context<Self>) {
        let cache = self.cache_root();
        for d in std::mem::take(&mut self.save_ui.drafts_offer) {
            vb_app::drafts::remove(&cache, &d.meta.image);
        }
        cx.notify();
    }

    /// The card that offers drafts once when their folder opens (R5).
    pub(crate) fn drafts_card(&self, layout: &Layout, cx: &mut Context<Self>) -> Option<AnyElement> {
        let n = self.save_ui.drafts_offer.len();
        if n == 0 || self.start {
            return None;
        }
        let s = self.scale as f32;
        let h = layout.header;
        let right = (self.frame_size.0 as f32 - (h.x + h.w) as f32) / s + 8.0;
        let say = match self.preferences.language {
            super::workspace_menu::Language::Chinese => {
                format!("上次有 {n} 个文件没存的修改留在了草稿里。恢复吗？") // i18n: pair
            }
            super::workspace_menu::Language::English if n == 1 => {
                "Unsaved edits to 1 file were kept as a draft last time. Restore them?".into()
            }
            super::workspace_menu::Language::English => {
                format!("Unsaved edits to {n} files were kept as drafts last time. Restore them?")
            }
        };
        // Each image with the segmentation its draft is on (BUG-30).
        let names: Vec<(String, String)> = self
            .save_ui
            .drafts_offer
            .iter()
            .take(4)
            .map(|d| (stem(&d.meta.image), self.draft_seg_name(d.meta.labels_path.as_deref())))
            .collect();
        Some(
            div()
                .absolute()
                .top(px((h.y + h.h) as f32 / s + 2.0))
                .right(px(right))
                .w(px(320.0))
                .child(
                    ui::probe(div(), ui::Probe::Float, "drafts")
                        .id("drafts")
                        .occlude()
                        .p(px(14.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .rounded(px(8.0))
                        .bg(c(TEXT))
                        .text_color(c(INK))
                        .child(div().text_size(px(13.0)).line_height(px(19.0)).child(ui::prose(&say)))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .children(names.into_iter().map(|(image, seg)| {
                                    let on = self.tr("分割 {seg}", "on {seg}").replace("{seg}", &seg);
                                    div()
                                        .flex()
                                        .flex_col()
                                        .opacity(0.6)
                                        .child(plain(image, 10.0))
                                        .child(ui::breakable(&on).font_family(ui::MONO).text_size(px(9.0)))
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .child(
                                    ui::probe_button(div(), "drafts-discard")
                                        .id("drafts-discard")
                                        .flex_1()
                                        .h(px(30.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(4.0))
                                        .border_1()
                                        .border_color(ca(INK, 0.3))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(ca(INK, 0.06)))
                                        .child(ui::mono(self.tr("不要", "discard"), 10.0))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.discard_drafts(cx))),
                                )
                                .child(
                                    ui::primary("drafts-restore")
                                        .flex_1()
                                        .h(px(30.0))
                                        .justify_center()
                                        .text_size(px(10.0))
                                        .child(self.tr("恢复", "RESTORE"))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.restore_drafts(cx))),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

/// A row's height in the +N list and the sheet.
const ROW_H: f32 = 30.0;

/// The caret's id while the name is typed.
pub(crate) const NAME_TYPING: u32 = 8;
/// The name field's width (03′).
const NAME_W: f32 = 280.0;


impl VoxelBase {
    /// The segmentation a draft was drawn on, by name; a new one when it
    /// was not loaded from a file.
    fn draft_seg_name(&self, labels: Option<&Path>) -> String {
        labels.map_or_else(|| self.tr("新分割", "a new segmentation").into(), stem)
    }
}
