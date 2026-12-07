//! What is laid on the image (design board "Implicit"): no modes, only
//! interactions where each thing lives, combining freely, and remembered
//! per folder.

use super::*;
use vb_app::commands::ShellCmd;
use vb_app::files::Class;
use vb_app::laid::{Laid, SegShow, is_statistic};

impl VoxelBase {
    /// Images of the open image's subject (the whole folder outside BIDS).
    fn subject_images(&self) -> Vec<usize> {
        let Some(ws) = &self.nav.ws else {
            return Vec::new();
        };
        let subject = self
            .current_entry()
            .map(|i| ws.images[i].subject.clone())
            .unwrap_or_default();
        (0..ws.images.len())
            .filter(|&i| subject.is_empty() || ws.images[i].subject == subject)
            .collect()
    }

    fn statistic_image(&self) -> Option<usize> {
        let ws = self.nav.ws.as_ref()?;
        self.subject_images().into_iter().find(|&i| {
            let e = &ws.images[i];
            e.class == Class::Volume && is_statistic(&e.path.to_string_lossy())
        })
    }

    /// The 4D runs of the open image's session (another session put the
    /// head somewhere else in the scanner).
    pub(crate) fn session_runs(&self) -> Vec<usize> {
        let Some(ws) = self.nav.ws.as_ref() else {
            return Vec::new();
        };
        let session = self
            .current_entry()
            .map(|i| ws.images[i].session.clone())
            .unwrap_or_default();
        self.subject_images()
            .into_iter()
            .filter(|&i| ws.images[i].class == Class::Series4d)
            .filter(|&i| session.is_empty() || ws.images[i].session == session)
            .collect()
    }

    /// The session's acquisitions, each once (issue #6): a run's raw
    /// file and its derivatives are one acquisition, the raw one kept
    /// when there is one.
    pub(crate) fn acquisitions(&self) -> Vec<usize> {
        let Some(ws) = self.nav.ws.as_ref() else {
            return Vec::new();
        };
        vb_app::tables::one_per_acquisition(
            &self
                .session_runs()
                .into_iter()
                .map(|i| (i, ws.images[i].path.as_path()))
                .collect::<Vec<_>>(),
        )
    }

    pub(crate) fn run_count(&self) -> usize {
        self.acquisitions().len()
    }

    /// A segmentation is under the image (loaded, or drawn and unsaved).
    pub(crate) fn has_labels(&self) -> bool {
        // The phantom comes with its segmentation, in memory, no file.
        self.labels_path.is_some() || self.unsaved() || self.phantom
    }

    /// How the segmentation is drawn now (what it was before the brush,
    /// while one is in hand).
    pub(crate) fn seg_show(&self) -> SegShow {
        if !self.has_labels() {
            return SegShow::Off;
        }
        // Held ` hides it only for a moment.
        let shown = self.viewer.show_labels || self.align_flash == Some(true);
        self.seg_before_brush
            .unwrap_or_else(|| SegShow::of(shown, self.viewer.label_outline))
    }

    /// Fill, outline or hide the segmentation; showing one when none is
    /// loaded brings the image's own.
    pub(crate) fn set_seg_show(&mut self, show: SegShow, cx: &mut Context<Self>) {
        if show != SegShow::Off && !self.has_labels() {
            self.load_default_labels();
            if !self.has_labels() {
                let t = self.tr("这张影像没有分割", "This image has no segmentation");
                self.show_toast(t.into(), false, cx);
                return;
            }
        }
        // Asked for, it shows now, a brush in hand or not (picking one up
        // only fills what was shown before); it is also what comes back
        // when the brush is put down.
        if self.seg_before_brush.is_some() {
            self.seg_before_brush = Some(show);
        }
        (self.viewer.show_labels, self.viewer.label_outline) = show.switches();
        self.dirty = true;
        cx.notify();
    }

    /// L: fill → outline → off.
    pub(crate) fn cycle_seg_show(&mut self, cx: &mut Context<Self>) {
        let next = if self.has_labels() {
            self.seg_show().next()
        } else {
            SegShow::Fill
        };
        self.set_seg_show(next, cx);
    }

    /// The runs can be laid on: the open image is anatomy and the subject
    /// has runs.
    pub(crate) fn coverage_offered(&self) -> bool {
        self.fourd.is_none() && self.run_count() > 0
    }

    pub(crate) fn coverage_laid(&self) -> bool {
        self.viewer
            .overlays
            .iter()
            .any(|l| l.name.starts_with("coverage · "))
    }

    pub(crate) fn toggle_coverage(&mut self, cx: &mut Context<Self>) {
        if self.coverage_laid() {
            self.take_off(|n| n.starts_with("coverage · "));
        } else if self.coverage_offered() {
            self.show_coverage(cx);
        }
        self.dirty = true;
        cx.notify();
    }

    pub(crate) fn statistic_laid(&self) -> bool {
        self.viewer.overlays.iter().any(|l| is_statistic(&l.name))
    }

    pub(crate) fn toggle_statistic(&mut self, cx: &mut Context<Self>) {
        if self.statistic_laid() {
            self.take_off(is_statistic);
        } else if let Some(i) = self.statistic_image() {
            self.add_layer(i, cx);
        }
        self.dirty = true;
        cx.notify();
    }

    fn take_off(&mut self, which: impl Fn(&str) -> bool) {
        self.viewer.overlays.retain(|l| !which(&l.name));
        self.viewer.current_overlay = self
            .viewer
            .current_overlay
            .min(self.viewer.overlays.len().saturating_sub(1));
    }

    /// What a command needs that the files do not have.
    pub(crate) fn cmd_needs(&self, cmd: ShellCmd) -> Option<&'static str> {
        let seg = self.has_labels()
            || self
                .current_entry()
                .zip(self.nav.ws.as_ref())
                .is_some_and(|(i, ws)| !ws.images[i].segmentations.is_empty());
        match cmd {
            ShellCmd::SegShow(s) if s != SegShow::Off && !seg => {
                Some(vb_app::i18n::tr("需要分割", "Needs a segmentation"))
            }
            ShellCmd::Coverage if !self.coverage_offered() && !self.coverage_laid() => {
                Some(vb_app::i18n::tr(
                    "需要功能像和一张解剖像",
                    "Needs a functional run and an anatomical image",
                ))
            }
            ShellCmd::Statistic if self.statistic_image().is_none() && !self.statistic_laid() => {
                Some(vb_app::i18n::tr("需要统计图", "Needs a statistic map"))
            }
            ShellCmd::InstaCorr if self.corr.is_none() && self.corr_runs().is_empty() => {
                Some(vb_app::i18n::tr("需要功能像", "Needs a functional run"))
            }
            ShellCmd::InstaCorrRun if self.corr.is_none() || self.corr_runs().len() < 2 => {
                Some(vb_app::i18n::tr("需要另一个功能像", "Needs another run"))
            }
            ShellCmd::Subjects
                if self.viewer.subjects.as_ref().is_none_or(|s| s.side.is_empty())
                    && !self
                        .current_entry()
                        .is_some_and(|i| self.subjects_offered(i)) =>
            {
                Some(vb_app::i18n::tr(
                    "需要其他被试的同一个文件",
                    "Needs the same file in other subjects",
                ))
            }
            ShellCmd::SubjectsClose if self.viewer.subjects.is_none() => {
                Some(vb_app::i18n::tr("没有并排的被试", "Nothing side by side"))
            }
            ShellCmd::Draw3d(vb_app::volume3d::Draw::Seg)
                if self.viewer.seg.labels.allocated_bricks() == 0
                    && self.viewer.meshes.is_empty() =>
            {
                Some(vb_app::i18n::tr("需要分割", "Needs a segmentation"))
            }
            _ => None,
        }
    }

    /// Every run of the subject laid on the anatomy: a layer counting the
    /// runs that reach each voxel (its faint edge is each field of view),
    /// and a line saying how much of the head none of them reaches.
    pub(crate) fn show_coverage(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = &self.nav.ws else {
            return;
        };
        let runs: Vec<vb_app::coverage::Fov> = self
            .acquisitions()
            .into_iter()
            .filter_map(|i| vb_core::nifti::read_header(&ws.images[i].path).ok())
            .map(|h| vb_app::coverage::Fov {
                dims: h.dims,
                affine: h.affine,
            })
            .collect();
        if runs.is_empty() {
            let t = self.tr(
                "没有读得到视野的功能像",
                "No functional run with a readable field of view",
            );
            self.show_toast(t.into(), false, cx);
            return;
        }
        let image = self.viewer.image.clone();
        let count = vb_app::coverage::count(image.dims(), image.affine(), &runs);
        // The head: brighter than a tenth of the display window's top.
        let floor = self.viewer.window.1 * 0.1;
        let [nx, ny, _] = image.dims().0;
        // The crosshair goes to the middle of what the runs reach, so the
        // slices show it at once.
        let centre = {
            let (mut n, mut acc) = (0.0f64, [0.0f64; 3]);
            for (i, &v) in count.data.iter().enumerate() {
                if v > 0.0 {
                    let (x, y, z) = (i as u32 % nx, (i as u32 / nx) % ny, i as u32 / (nx * ny));
                    let p = count.affine.apply([x as f64, y as f64, z as f64]);
                    (0..3).for_each(|k| acc[k] += p[k]);
                    n += 1.0;
                }
            }
            (n > 0.0).then(|| acc.map(|a| a / n))
        };
        let missed = vb_app::coverage::missed(&count, |i| {
            let (x, y, z) = (i as u32 % nx, (i as u32 / nx) % ny, i as u32 / (nx * ny));
            image.value([x, y, z]) > floor
        });
        let n = runs.len();
        let name = format!("coverage · {n} run{}", if n == 1 { "" } else { "s" }); // i18n: data
        let mut layer = vb_app::overlays::Layer::new(name, None, count);
        layer.stat = vb_app::overlays::Stat::Count;
        layer.style.threshold = 0.5;
        layer.style.max = n as f32;
        layer.style.map = vb_render::OverlayMap::Viridis;
        layer.style.edge = vb_render::Edge::Fade;
        if let Some(at) = centre {
            self.viewer.cursor = at;
            self.viewer.pan = at;
        }
        self.viewer
            .overlays
            .retain(|l| !l.name.starts_with("coverage · "));
        self.viewer.overlays.push(layer);
        self.viewer.current_overlay = self.viewer.overlays.len() - 1;
        let pct = (missed * 100.0).round();
        let text = if vb_app::i18n::english() {
            format!("{n} runs · {pct}% of the head not covered")
        } else {
            format!("{n} 个功能像 · 头部 {pct}% 没有覆盖")
        };
        self.show_toast(text, true, cx);
    }

    /// Our edits, else the first segmentation, under the image in place.
    fn load_default_labels(&mut self) {
        if self.labels_path.is_some() || self.session.is_some() {
            return;
        }
        let path = self
            .current_entry()
            .zip(self.nav.ws.as_ref())
            .and_then(|(i, ws)| ws.images[i].default_segmentation())
            .map(|s| s.path.clone());
        if let Some(p) = path {
            self.use_labels(nav::SegChoice::File(p));
        }
    }

    /// What is laid on now.
    fn laid(&self) -> Laid {
        let root = self.nav.ws.as_ref().map(|ws| ws.root.clone()).unwrap_or_default();
        let root = root.as_path();
        Laid {
            seg: self.seg_show(),
            stats: self.statistic_laid(),
            coverage: self.coverage_laid(),
            drawer: self.fourd.as_ref().is_some_and(|f| f.drawer.page.is_some()),
            corr: self.corr.as_ref().map(|c| c.memory()),
            view3d: self.viewer.memory_3d(),
            cortex: self.cortex_memory(),
            // Where the folder was left (board Idle R1): the browse slot's
            // file of this folder (BrowseKeep: Idle's last), and the blocks.
            last: self.browse_path().filter(|p| {
                !self.viewer.mesh_only && self.nav.ws.as_ref().is_some_and(|w| w.find(p).is_some())
            }),
            desk: Vec::new(),
            items: std::collections::BTreeMap::new(),
            blocks: self.laid_blocks(),
            folded: self.nav.desk_folded,
            focus: self
                .viewer
                .subjects
                .as_ref()
                .and_then(|s| {
                    s.at.and_then(|id| {
                        s.cells
                            .iter()
                            .filter(|c| c.theirs.is_none())
                            .position(|c| c.id == id)
                    })
                }),
            looks: self
                .viewer
                .overlays
                .iter()
                .chain(self.viewer.subjects.iter().flat_map(|s| s.cells.iter().flat_map(|c| c.layers.iter())))
                .flat_map(|l| std::iter::once(l).chain(l.on.as_deref()))
                .filter(|l| !l.look_is_default())
                .filter_map(|l| Some((look_key(root, l)?, l.look())))
                .collect(),
            more: self.thresh_open,
            windows: self.laid_windows(),
            pairs: self.laid_pairs(),
        }
    }

    /// The folder's hand-set windows with this image's as it is now
    /// (WindowLevel 04 A): set, it is written; automatic, it goes.
    fn laid_windows(&self) -> std::collections::BTreeMap<String, (f32, f32)> {
        let mut all = self
            .nav
            .ws
            .as_ref()
            .map(|ws| self.laid_memory.get(&ws.root).windows)
            .unwrap_or_default();
        if let (Some(root), Some(image)) = (self.nav.ws.as_ref().map(|ws| &ws.root), self.image_path.as_ref()) {
            let name = laid_key(root, image);
            let kept = match &self.fourd {
                Some(f) => f.windows[0],
                None => {
                    let (w, set) = self.viewer.window_of(false);
                    set.then_some(w)
                }
            };
            match kept {
                Some(w) => all.insert(name, w),
                None => all.remove(&name),
            };
        }
        all
    }

    /// The folder's side-by-side files with this image's as it is now:
    /// kept while PAIR shows the file beside it, dropped when the image
    /// is left in another layout (issue #19).
    fn laid_pairs(&self) -> std::collections::BTreeMap<std::path::PathBuf, std::path::PathBuf> {
        let mut all = self
            .nav
            .ws
            .as_ref()
            .map(|ws| self.laid_memory.get(&ws.root).pairs)
            .unwrap_or_default();
        if let Some(image) = &self.image_path {
            match &self.pair_file {
                Some((on, file, _))
                    if on == image
                        && self.arrangement == vb_app::Arrangement::Pair
                        && self.viewer.pair.is_some() =>
                {
                    all.insert(image.clone(), file.clone());
                }
                _ => {
                    all.remove(image);
                }
            }
        }
        all
    }

    /// The file this image was compared with, from its folder (issue
    /// #19): PAIR again, with that file beside it (`restore_pair` reads
    /// it once the folder is laid).
    fn restore_pair_memory(&mut self, root: &std::path::Path) {
        let Some(image) = self.image_path.clone() else { return };
        if self.pair_file.as_ref().is_some_and(|(on, _, _)| *on == image) {
            return;
        }
        let Some(file) = self.laid_memory.get(root).pairs.get(&image).cloned() else { return };
        if !file.is_file() {
            return;
        }
        let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let stem = name
            .strip_suffix(".nii.gz")
            .or_else(|| name.rsplit_once('.').map(|(s, _)| s))
            .unwrap_or(&name)
            .to_string();
        self.pair_file = Some((image, file, stem));
        self.arrangement = vb_app::Arrangement::Pair;
    }

    /// This image's hand-set window from its folder (WindowLevel 04 A).
    fn restore_window(&mut self, root: &std::path::Path) {
        let Some(image) = self.image_path.as_ref() else {
            return;
        };
        let Some(w) = self.laid_memory.get(root).windows.get(&laid_key(root, image)).copied() else {
            return;
        };
        match &mut self.fourd {
            Some(f) => {
                f.windows[0] = Some(w);
                if f.show == super::fourd::Show::Frame {
                    self.viewer.set_window_of(false, w);
                }
            }
            None => self.viewer.set_window_of(false, w),
        }
    }

    /// A layer just added takes the look its file had in this folder.
    pub(crate) fn restore_look(&mut self) {
        let Some(root) = self.nav.ws.as_ref().map(|ws| ws.root.clone()) else {
            return;
        };
        if self.laid_root.as_ref() != Some(&root) {
            return;
        }
        let looks = self.laid_memory.get(&root).looks;
        if let Some(l) = self.viewer.overlays.last_mut()
            && let Some(look) = find_look(&looks, &root, l)
        {
            l.set_look(look);
        }
    }

    /// `l` takes the look its file had in this folder, if any.
    pub(crate) fn restore_folder_look(&self, l: &mut vb_app::overlays::Layer) {
        let Some(root) = self.nav.ws.as_ref().map(|ws| &ws.root) else {
            return;
        };
        if self.laid_root.as_ref() != Some(root) {
            return;
        }
        if let Some(look) = find_look(&self.laid_memory.get(root).looks, root, l).cloned() {
            l.set_look(&look);
        }
    }

    /// The workspace's blocks in order (BrowseKeep 03 A), each its base
    /// and what is laid on it: the focus block's from the viewer, the
    /// others' as they keep them.
    pub(crate) fn laid_blocks(&self) -> Vec<vb_app::laid::Block> {
        let item = |l: &vb_app::overlays::Layer| {
            l.path.clone().map(|path| vb_app::laid::Item {
                look: (!l.look_is_default()).then(|| l.look()),
                ..vb_app::laid::Item::new(path, !l.visible)
            })
        };
        let Some(s) = &self.viewer.subjects else {
            return Vec::new();
        };
        // A colleague's blocks are not this folder's (ShareJoin 01).
        s.cells
            .iter()
            .filter(|c| c.theirs.is_none())
            .map(|c| vb_app::laid::Block {
                base: c.path.clone(),
                items: if s.at == Some(c.id) {
                    self.viewer.overlays.iter().filter_map(item).collect()
                } else if c.layers.is_empty() {
                    c.pending.clone()
                } else {
                    c.layers.iter().filter_map(item).collect()
                },
            })
            .collect()
    }

    /// Every frame: write down what the folder has laid on, once it is
    /// the folder that was restored (never another folder's state).
    pub(crate) fn remember_laid(&mut self) {
        let Some(root) = self.nav.ws.as_ref().map(|ws| ws.root.clone()) else {
            return;
        };
        if self.nav.opening.is_some() {
            return;
        }
        // Idle: only the workspace is written (BrowseKeep 01′); the rest
        // waits for an image, so nothing else is overwritten.
        if self.idle() || self.laid_root.as_ref() != Some(&root) {
            if self.idle() {
                let mut laid = self.laid_memory.get(&root);
                laid.desk.clear();
                laid.items.clear();
                laid.blocks = self.laid_blocks();
                laid.folded = self.nav.desk_folded;
                laid.focus = None;
                laid.last = None;
                let file = vb_app::laid::Memory::default_path();
                if let Err(e) = self.laid_memory.set(&file, &root, &laid) {
                    log::warn!("laid: {e}");
                }
            }
            return;
        }
        let laid = self.laid();
        let file = vb_app::laid::Memory::default_path();
        if let Err(e) = self.laid_memory.set(&file, &root, &laid) {
            log::warn!("laid: {e}");
        }
    }

    /// After an image is in: lay on again what its folder had, never by
    /// opening another file.
    pub(crate) fn restore_laid(&mut self, cx: &mut Context<Self>) {
        self.seg_before_brush = None;
        // InstaCorr belongs to the image it was laid on.
        self.stop_corr();
        let Some(root) = self.nav.ws.as_ref().map(|ws| ws.root.clone()) else {
            self.laid_root = None;
            return;
        };
        let want = self.laid_memory.get(&root);
        self.restore_window(&root);
        self.restore_pair_memory(&root);
        if want.seg != SegShow::Off {
            self.load_default_labels();
            if self.has_labels() {
                (self.viewer.show_labels, self.viewer.label_outline) = want.seg.switches();
            }
        }
        if want.stats
            && !self.statistic_laid()
            && let Some(i) = self.statistic_image()
        {
            self.add_layer(i, cx);
        }
        if want.coverage && !self.coverage_laid() && self.coverage_offered() {
            self.show_coverage(cx);
        }
        if want.drawer && self.fourd.as_ref().is_some_and(|f| f.drawer.page.is_none()) {
            self.set_drawer(Some(super::drawer::Page::Trace), cx);
        }
        if let Some(m) = &want.corr {
            self.restore_corr(m, cx);
        }
        self.viewer.restore_3d(want.view3d.as_ref());
        self.thresh_open = want.more;
        self.thresh_fold.snap(want.more);
        for l in &mut self.viewer.overlays {
            if let Some(look) = find_look(&want.looks, &root, l) {
                l.set_look(look);
            }
        }
        self.laid_root = Some(root);
    }

    /// A brush in hand fills the segmentation (and brings the image's own
    /// when none is loaded); putting it down gives the display back.
    pub(crate) fn follow_tool(&mut self) {
        let painting = self.viewer.edit.tool != vb_app::Tool::Navigate;
        match (painting, self.seg_before_brush) {
            (true, None) => {
                // Nothing loaded yet: what gets painted stays filled.
                self.seg_before_brush = Some(if self.has_labels() {
                    SegShow::of(self.viewer.show_labels, self.viewer.label_outline)
                } else {
                    SegShow::Fill
                });
                self.viewer.show_labels = true;
                self.viewer.label_outline = false;
            }
            (false, Some(before)) => {
                self.seg_before_brush = None;
                (self.viewer.show_labels, self.viewer.label_outline) = before.switches();
                self.dirty = true;
            }
            _ => {}
        }
    }
}

/// The name a layer's look is kept under: its file's name.
use vb_app::laid::key as laid_key;

fn look_key(root: &std::path::Path, l: &vb_app::overlays::Layer) -> Option<String> {
    l.path.as_ref().map(|p| laid_key(root, p))
}

/// A layer's look in its folder's memory: by its path, or as written
/// before #25, by its file name.
fn find_look<'a>(
    looks: &'a std::collections::BTreeMap<String, vb_app::overlays::Look>,
    root: &std::path::Path,
    l: &vb_app::overlays::Layer,
) -> Option<&'a vb_app::overlays::Look> {
    look_key(root, l).and_then(|k| looks.get(&k)).or_else(|| {
        let name = l.path.as_ref()?.file_name()?.to_string_lossy().to_string();
        looks.get(&name)
    })
}
