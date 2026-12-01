//! File navigator: the workspace drawer, opening images in the background,
//! the unsaved-edits guard, and choosing the segmentation to open with.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use vb_app::files::{Entry, Kind, Workspace};
use vb_app::open::Opened;

/// Which segmentation to open an image with.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SegChoice {
    /// The image only (Flows A); a painting tool brings our edits, else
    /// the first segmentation found, in place.
    Default,
    File(PathBuf),
    /// No segmentation: start a new one.
    Empty,
}

pub(super) enum Guard {
    Open(PathBuf, SegChoice),
    Start,
}

/// An image being opened on a worker thread.
pub(crate) struct Opening {
    pub path: PathBuf,
    /// Conversion progress, ‰.
    pub progress: Arc<AtomicU32>,
    rx: std::sync::mpsc::Receiver<Result<OpenedWorkspace, String>>,
}

struct OpenedWorkspace {
    document: Result<(Opened, Backend), String>,
    workspace: Option<Workspace>,
}

#[derive(Default)]
pub(crate) struct Nav {
    /// The folder of the open image (board Folders: several folders sit
    /// in the sidebar; the one holding the open image is this one).
    pub ws: Option<Workspace>,
    /// The other open folders.
    pub more: Vec<Workspace>,
    /// Every open folder's root, in sidebar order.
    pub order: Vec<PathBuf>,
    /// Folders whose section is folded.
    pub folded: BTreeSet<PathBuf>,
    /// The folder being unloaded, once the image that replaces its own
    /// is open.
    pub unloading: Option<PathBuf>,
    /// Folders from the command line, joining once the first is open.
    pub joining: Vec<PathBuf>,
    /// The image last open in each folder.
    pub last: std::collections::BTreeMap<PathBuf, PathBuf>,
    pub open: bool,
    pub drawer_run: Option<DrawerRun>,
    /// Expanded groups (subjects / folders).
    pub expanded: BTreeSet<String>,
    /// 0 all, 1 to do (no edits), 2 edited.
    pub filter: u8,
    pub query: String,
    /// The filter field has the keyboard.
    pub filtering: bool,
    pub opening: Option<Opening>,
    /// Open waiting for a decision about unsaved edits.
    pub(super) guard: Option<Guard>,
    /// The secondary menu of a row (formats.md §4E).
    pub file_menu: Option<super::file_menu::FileMenu>,
    /// The folder watch of the open workspace: its root and a stop flag.
    pub watch: Option<(PathBuf, Arc<std::sync::atomic::AtomicBool>)>,
    /// Rows found by the last rescan, arriving a quarter beat apart.
    pub arrived: Option<(super::clock::Instant, Vec<PathBuf>)>,
    /// Layers of a subject switch, waiting for the underlay to open.
    pub pending_layers: Option<super::layers_ui::PendingLayers>,
    /// More meshes dropped with the one being opened (board MeshAlone 03 A).
    pub pending_meshes: Vec<PathBuf>,
    pub exporting: Option<super::file_menu::Exporting>,
    /// The segmentation dropdown under the open image is down (Picks 01).
    pub seg_menu: bool,
    /// Segmentations loaded from elsewhere, per image: kept as candidates.
    pub seg_extra: std::collections::BTreeMap<PathBuf, Vec<PathBuf>>,
    /// Candidates taken off the list (× in the dropdown; files untouched).
    pub seg_hidden: BTreeSet<PathBuf>,
}

/// The drawer keeps its final width throughout a run. Reversing starts
/// from its current opacity, which also determines its vertical offset.
pub(crate) struct DrawerRun {
    pub from: f32,
    pub opening: bool,
    pub since: Option<super::clock::Instant>,
    pub finish: bool,
}

impl DrawerRun {
    fn curve(&self) -> vb_app::ease::Curve {
        if self.opening {
            vb_app::ease::SETTLE
        } else {
            vb_app::ease::LEAVE
        }
    }

    pub fn elapsed(&self) -> f64 {
        transition::frozen().unwrap_or_else(|| {
            self.since
                .map_or(0.0, |since| since.elapsed().as_secs_f64())
        })
    }

    pub fn opacity_at(&self, secs: f64) -> f32 {
        let target = if self.opening { 1.0 } else { 0.0 };
        self.from + (target - self.from) * self.curve().after(secs, 0.0) as f32
    }

    pub fn done(&self, secs: f64) -> bool {
        self.finish
            || secs
                >= if self.opening {
                    // Leave time for the seeded status dots after the panel settles.
                    vb_app::motion::FILES_OPEN.secs()
                } else {
                    vb_app::motion::FILES_CLOSE.secs()
                }
    }
}

fn mb(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
    } else {
        format!(
            "{} MB",
            (bytes as f64 / (1u64 << 20) as f64).round().max(1.0)
        )
    }
}

/// `~/…` for paths under the home directory.
pub(crate) fn short_path(p: &Path) -> String {
    let s = p.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

/// Status of an image: 2 edited by us, 1 has a segmentation, 0 none.
fn status(e: &Entry) -> u8 {
    if e.edited().is_some() {
        2
    } else if !e.segmentations.is_empty() {
        1
    } else {
        0
    }
}

fn status_ink(s: u8) -> vb_app::dots::Ink {
    use vb_app::dots::{DIM, OFF, ON};
    match s {
        2 => ON,
        1 => DIM,
        _ => OFF,
    }
}

/// Per-subject (or per-image) progress dots per row in the navigator head:
/// as many 7 px dots, 5 px apart, as fit the drawer's content width.
const HEAD_CELLS: usize = 22;
/// Characters of a group title, and of a study's description under it,
/// that fit beside the status dots in the 300 px drawer.
pub(crate) const GROUP_CHARS: usize = 22;
pub(crate) const STUDY_CHARS: usize = 28;

impl VoxelBase {
    /// The open image's index in the workspace.
    pub(crate) fn current_entry(&self) -> Option<usize> {
        let ws = self.nav.ws.as_ref()?;
        ws.find(self.image_path.as_deref()?)
    }

    /// Indices of images that pass the filter, in tree order.
    fn visible(&self) -> Vec<usize> {
        match &self.nav.ws {
            Some(ws) => self.visible_in(ws),
            None => Vec::new(),
        }
    }

    /// Indices of a folder's images that pass the filter.
    pub(crate) fn visible_in(&self, ws: &Workspace) -> Vec<usize> {
        let terms: Vec<String> = self
            .nav
            .query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        (0..ws.images.len())
            .filter(|&i| {
                let e = &ws.images[i];
                let ok = match self.nav.filter {
                    1 => status(e) < 2,
                    2 => status(e) == 2,
                    _ => true,
                };
                let rel = e.rel.to_string_lossy().to_lowercase();
                ok && terms.iter().all(|t| rel.contains(t.as_str()))
            })
            .collect()
    }

    /// Open `path`, asking first if there are unsaved edits.
    pub(crate) fn request_open(&mut self, path: PathBuf, seg: SegChoice, cx: &mut Context<Self>) {
        if self.nav.opening.as_ref().is_some_and(|o| o.path == path) {
            return;
        }
        if self.unsaved() {
            self.nav.guard = Some(Guard::Open(path, seg));
            cx.notify();
            return;
        }
        self.nav.guard = None;
        self.start_open(path, seg, cx);
    }

    pub(super) fn request_start(&mut self, cx: &mut Context<Self>) {
        self.workspace_menu_open = false;
        self.workspace_menu_hover = None;
        self.leave_file_filter();
        if self.unsaved() {
            self.nav.guard = Some(Guard::Start);
            cx.notify();
        } else {
            self.leave_to_start(cx);
        }
    }

    /// Back to the start screen: the workspace's chrome leaves first
    /// (design board "Transitions"), then the start screen arrives.
    fn leave_to_start(&mut self, cx: &mut Context<Self>) {
        if self.start || !self.motion.transitions() {
            self.return_to_start(cx);
            return;
        }
        if self.leaving {
            return;
        }
        self.leaving = true;
        self.scene = Some(super::transition::SceneRun {
            scene: super::transition::Scene::Leave,
            since: super::clock::Instant::now(),
        });
        // The hand-over to the start screen happens in `render`, on the
        // shell clock, once the chrome has left.
        cx.notify();
    }

    pub(super) fn return_to_start(&mut self, cx: &mut Context<Self>) {
        let opened = match vb_app::open::open(None, None, None, |_| {}) {
            Ok(opened) => opened,
            Err(error) => {
                self.show_toast(error, false, cx);
                return;
            }
        };
        self.nav = Nav::default();
        self.install_document(opened, None, true, cx);
        self.toast = None;
        self.open_section = 0;
        self.tool_more = false;
        self.palette = None;
        self.logo = None;
        self.motion.input();
        self.fill_touches.clear();
        self.note_return = None;
        self.brush_scale_hover.set(None);
        self.brush_scale_drag = None;
        self.minimap_drag = false;
        self.load_recents(cx);
    }

    fn proceed_guard(&mut self, save: bool, cx: &mut Context<Self>) {
        if save {
            self.save(cx);
            if self.unsaved() {
                return;
            }
        }
        match self.nav.guard.take() {
            Some(Guard::Open(path, seg)) => self.start_open(path, seg, cx),
            Some(Guard::Start) => self.leave_to_start(cx),
            None => {}
        }
    }

    fn start_open(&mut self, path: PathBuf, seg: SegChoice, cx: &mut Context<Self>) {
        // In any open folder (board Folders).
        let entry = self
            .nav
            .ws
            .iter()
            .chain(&self.nav.more)
            .find_map(|ws| ws.find(&path).map(|i| ws.images[i].clone()));
        let progress = Arc::new(AtomicU32::new(0));
        let (tx, rx) = std::sync::mpsc::channel();
        let (p, cache, prog) = (path.clone(), self.cache.clone(), progress.clone());
        let force_cpu = self.force_cpu;
        // A mesh opens on its own (board MeshAlone), with any others
        // dropped beside it.
        let meshes = vb_app::watch::is_mesh_file(&path).then(|| {
            let mut all = vec![path.clone()];
            all.append(&mut self.nav.pending_meshes);
            all
        });
        self.nav.pending_meshes.clear();
        std::thread::spawn(move || {
            let result = (|| {
                if let Some(paths) = meshes {
                    let workspace = Workspace::for_input(&p).ok().map(|(ws, _)| ws);
                    let document = vb_app::open::open_meshes(&paths).map(|document| {
                        let backend = Backend::new(document.source.clone(), &document.viewer, true);
                        (document, backend)
                    });
                    return Ok(OpenedWorkspace {
                        document,
                        workspace,
                    });
                }
                let (workspace, target) = if let Some(e) = &entry {
                    (None, e.path.clone())
                } else {
                    let (ws, target) = Workspace::for_input(&p)?;
                    (Some(ws), target)
                };
                let selected = entry.as_ref().or_else(|| {
                    let ws = workspace.as_ref()?;
                    ws.find(&target).map(|i| &ws.images[i])
                });
                let document = vb_app::open::open_entry(
                    &target,
                    selected,
                    match &seg {
                        SegChoice::File(p) => Some(p.as_path()),
                        _ => None,
                    },
                    false, // Flows A: the image only; a brush brings labels in
                    cache.as_deref(),
                    |f| prog.store((f * 1000.0) as u32, Ordering::Relaxed),
                )
                .map(|document| {
                    // GPU initialization can compile pipelines or allocate buffers.
                    // Do it on the same worker as the image read.
                    let backend = Backend::new(
                        document.source.clone(),
                        &document.viewer,
                        force_cpu || document.series.is_some(),
                    );
                    (document, backend)
                });
                Ok(OpenedWorkspace {
                    document,
                    workspace,
                })
            })();
            let _ = tx.send(result);
        });
        self.nav.opening = Some(Opening { path, progress, rx });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                let more = this.update(cx, |this: &mut VoxelBase, cx| this.poll_open(cx));
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Returns whether to keep polling.
    fn poll_open(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(o) = &self.nav.opening else {
            return false;
        };
        match o.rx.try_recv() {
            Ok(result) => {
                let requested = o.path.clone();
                self.nav.opening = None;
                let (document, workspace) = match result {
                    Ok(opened) => (opened.document, opened.workspace),
                    Err(error) => (Err(error), None),
                };
                let new_workspace = workspace.is_some();
                if let Some(ws) = workspace
                    && (document.is_ok() || self.start)
                {
                    self.take_workspace(ws);
                }
                if document.is_ok() {
                    self.follow_image(&requested);
                    let joining = std::mem::take(&mut self.nav.joining);
                    if !joining.is_empty() {
                        self.join_folders(joining, cx);
                    }
                } else {
                    self.nav.unloading = None;
                }
                match document {
                    Ok((viewer, backend)) => {
                        self.install_document(viewer, Some(backend), false, cx);
                        if new_workspace && !requested.is_dir() {
                            self.remember(&requested);
                        }
                    }
                    Err(error) => {
                        let failed = self.tr("打开失败：", "Could not open: ");
                        self.show_toast(format!("{failed}{error}"), false, cx);
                    }
                }
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                cx.notify();
                true
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.nav.opening = None;
                false
            }
        }
    }

    /// Swap in a freshly opened image: new viewer, renderer and session.
    pub(crate) fn install_document(
        &mut self,
        o: Opened,
        backend: Option<Backend>,
        start: bool,
        cx: &mut Context<Self>,
    ) {
        self.warming_start_backend = false;
        self.warm_start_slices = None;
        let mut viewer = o.viewer;
        viewer.compute_in_background = true;
        // 3D is off until asked for (S, or the 3D card's switch), opening
        // a segmentation included; once turned on it stays on for the next
        // image. Meshes alone are the 3D page.
        let had_image = self.image_path.is_some() && !self.viewer.mesh_only;
        viewer.surface.shown =
            viewer.mesh_only || (!start && had_image && self.viewer.surface.shown);
        // From meshes alone to an image under them (board MeshAlone 02 A):
        // the 3D camera stays, and the layout comes back to 1+3.
        let from_meshes = self.viewer.mesh_only && !viewer.mesh_only && !start;
        if from_meshes {
            viewer.surface.camera = self.viewer.surface.camera;
        }
        // Layers stay over whatever image opens next (not on the start
        // screen); meshes alone bring their own.
        if viewer.mesh_only && !viewer.meshes.is_empty() {
            self.nav.pending_layers = None;
        } else if !start && let Some(p) = self.nav.pending_layers.take() {
            viewer.overlays = p.overlays;
            viewer.meshes = p.meshes;
            viewer.meshes_generation = self.viewer.meshes_generation + 1;
            viewer.cursor = p.cursor;
            viewer.pan = p.pan;
        } else if !start {
            viewer.overlays = std::mem::take(&mut self.viewer.overlays);
            viewer.meshes = std::mem::take(&mut self.viewer.meshes);
            viewer.meshes_generation = self.viewer.meshes_generation + 1;
            viewer.current_overlay = self
                .viewer
                .current_overlay
                .min(viewer.overlays.len().saturating_sub(1));
        }
        let mut warnings = o.warnings;
        let session = self
            .session_opts
            .as_ref()
            .filter(|_| !start)
            .and_then(|opts| match Session::start(opts, &*o.source, &mut viewer) {
                Ok(s) => Some(s),
                Err(e) => {
                    warnings.push(format!(
                        "{}{e}",
                        vb_app::i18n::tr("协作：", "Collaboration: ")
                    ));
                    None
                }
            });
        // Series swap frames constantly: the CPU renderer takes any image.
        self.backend = backend.unwrap_or_else(|| {
            Backend::new(o.source, &viewer, self.force_cpu || o.series.is_some())
        });
        if session.is_some()
            && let Backend::Gpu(_, generation, _) = &mut self.backend
        {
            // Joining can apply pending journal edits before the first frame.
            *generation = u64::MAX;
        }
        let frames = 1;
        self.fourd = o.series.map(fourd::FourD::new);
        if let (Some(f), Some(p)) = (&mut self.fourd, &o.image) {
            f.tables = vb_app::tables::for_run(p, f.series.frames, f.series.tr);
        }
        self.saved_at = (viewer.seg.undo_depth(), viewer.seg.redo_depth());
        self.saved_tip = viewer.seg.undo_tip();
        self.saved_table = viewer.seg.table.clone();
        self.viewer = viewer;
        self.session = session;
        // The old file name leaves the header as the new one comes (LEAVE).
        if !start && self.image_path.is_some() && self.image_path != o.image {
            let name = self.breadcrumb_parts().pop().unwrap_or_default();
            let seed = o
                .image
                .as_ref()
                .map_or(0, |p| vb_app::dots::seed_of(&p.to_string_lossy()));
            self.motion.leave(name, seed);
        }
        self.image_path = o.image;
        self.labels_path = o.labels;
        if self.viewer.mesh_only {
            // Meshes alone: the 3D page, slices when asked (board MeshAlone 01 A).
            self.viewer.surface.shown = true;
            self.arrangement = vb_app::Arrangement::Single;
            self.main_view = vb_app::MainView::Surface;
            self.viewer.edit.tool = vb_app::Tool::Navigate;
        } else if from_meshes {
            self.arrangement = vb_app::Arrangement::Main;
            self.main_view = vb_app::MainView::Slice(self.viewer.active_plane);
        }
        self.fit_slab_pending = !start;
        self.labels_offered = false;
        // Around the new image (never on it), the interface plays ARRIVE.
        if let Some(p) = &self.image_path {
            self.motion
                .queue_arrive(vb_app::dots::seed_of(&p.to_string_lossy()));
        }
        self.save_override = self.initial_save.take();
        self.save_path = self.compute_save_path();
        self.start = start;
        self.workspace_menu_open = false;
        self.workspace_menu_hover = None;
        // Meshes alone are remembered by the mesh, not its folder (whose
        // first image would open instead).
        let remembered = if self.viewer.mesh_only {
            self.image_path.clone()
        } else {
            self.nav.ws.as_ref().map(|ws| ws.root.clone())
        };
        if let Some(p) = remembered.or(self.image_path.clone()) {
            self.remember(&p)
        }
        let (title, geometry) = describe(&self.viewer, self.image_path.as_deref());
        self.title = self
            .nav
            .ws
            .as_ref()
            .and_then(|ws| {
                self.current_entry()
                    .and_then(|i| ws.images[i].dicom.as_ref())
            })
            .map_or(title, |s| s.title.clone());
        self.geometry = geometry;
        let _ = frames;
        self.refresh_file_info();
        // GPU images of the old file are dropped at the next frame.
        let now = std::time::Instant::now(); // clock: real
        self.stale
            .extend(self.panes.drain(..).map(|(_, _, i)| (now, i)));
        self.stale
            .extend(self.surface.take().map(|(_, i)| (now, i)));
        self.stale
            .extend(self.ring_backdrop.take().map(|(_, i)| (now, i)));
        self.stale
            .extend(self.minimaps.drain(..).map(|(_, i)| (now, i)));
        self.raw.clear();
        self.renaming = None;
        self.composing = None;
        self.menu = None;
        self.ask = None;
        self.expand_to_current();
        self.dirty = true;
        self.restore_laid(cx);
        if !start {
            if warnings.is_empty() {
                let prefix = self.tr("已打开", "Opened");
                self.show_toast(format!("{prefix} {}", self.title), true, cx);
            } else {
                self.show_toast(warnings.join(" · "), false, cx);
            }
        }
        if start {
            if let Some((_, stop)) = self.nav.watch.take() {
                stop.store(true, Ordering::Relaxed);
            }
        } else {
            self.ensure_watch(cx);
        }
        cx.notify();
    }

    /// The 08 FILE page for the open image.
    pub(crate) fn refresh_file_info(&mut self) {
        let frames = self.fourd.as_ref().map_or(1, |f| f.series.frames);
        let mesh_only = self.viewer.mesh_only;
        self.file_info = self.image_path.as_ref().filter(|_| !mesh_only).map(|p| {
            let ws = self.nav.ws.as_ref();
            let entry = ws.and_then(|ws| self.current_entry().map(|i| &ws.images[i]));
            vb_app::fileinfo::describe(
                ws,
                entry,
                p,
                Some((self.viewer.image.dims(), self.viewer.image.affine(), frames)),
            )
        });
    }

    /// Where Save writes: our derivative (BIDS) or next to the image; a
    /// `--save` path given at start wins for the first file.
    /// Flows A: opening shows the image only. Picking up a painting tool
    /// with no segmentation loaded brings the image's own in place (our
    /// edits first), so the view stays and saving never writes an empty
    /// volume over earlier edits. Once per image; never in a shared room.
    pub(crate) fn bring_labels(&mut self) {
        if self.labels_offered
            || self.labels_path.is_some()
            || self.session.is_some()
            || self.viewer.edit.tool == vb_app::Tool::Navigate
        {
            return;
        }
        self.labels_offered = true;
        let Some(path) = self
            .nav
            .ws
            .as_ref()
            .zip(self.image_path.as_ref())
            .and_then(|(ws, img)| ws.find(img).map(|i| &ws.images[i]))
            .and_then(|e| e.default_segmentation())
            .map(|s| s.path.clone())
        else {
            return;
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.viewer.notice = Some(
            match vb_app::open::load_labels_into(&mut self.viewer, &path) {
                Ok(warnings) => {
                    self.labels_path = Some(path);
                    self.save_path = self.compute_save_path();
                    warnings.into_iter().next().unwrap_or_else(|| {
                        format!(
                            "{}{name}",
                            vb_app::i18n::tr("已载入分割 · ", "Segmentation loaded · ")
                        )
                    })
                }
                Err(e) => e,
            },
        );
    }

    /// Load a segmentation under the open image in place, or none (then a
    /// brush starts a new one rather than bringing the saved one in).
    pub(crate) fn use_labels(&mut self, choice: SegChoice) {
        self.labels_offered = true;
        match choice {
            SegChoice::File(path) => {
                match vb_app::open::load_labels_into(&mut self.viewer, &path) {
                    Ok(warnings) => {
                        self.labels_path = Some(path);
                        self.viewer.notice = warnings.into_iter().next();
                    }
                    Err(e) => self.viewer.notice = Some(e),
                }
            }
            SegChoice::Default | SegChoice::Empty => {
                if self.viewer.replace_labels(None).is_ok() {
                    self.labels_path = None;
                }
            }
        }
        self.save_path = self.compute_save_path();
    }

    pub(crate) fn compute_save_path(&self) -> PathBuf {
        if let Some(p) = &self.save_override {
            return p.clone();
        }
        if let (Some(ws), Some(i)) = (&self.nav.ws, self.current_entry()) {
            return ws.save_target(i);
        }
        match (&self.labels_path, &self.image_path) {
            // Our own output (saved before): keep writing it.
            (Some(l), _)
                if l.file_name().is_some_and(|n| {
                    vb_core::nifti::file_stem(&n.to_string_lossy())
                        .is_some_and(|stem| stem.ends_with("_edited"))
                }) || l.to_string_lossy().contains(vb_app::files::PIPELINE) =>
            {
                l.clone()
            }
            (Some(l), _) => {
                let name = l
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let stem = vb_core::nifti::file_stem(&name).unwrap_or(&name);
                l.with_file_name(format!("{stem}_edited.nii.gz"))
            }
            (None, Some(img)) => {
                let name = img
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let stem = vb_core::nifti::file_stem(&name).unwrap_or(&name);
                img.with_file_name(format!("{stem}_{}_dseg.nii.gz", vb_app::files::PIPELINE))
            }
            (None, None) => PathBuf::from("labels_edited.nii.gz"),
        }
    }

    /// How far a newly found row has arrived (0..1), if it is new.
    pub(crate) fn row_arrival(&self, path: &Path) -> Option<f32> {
        let (since, rows) = self.nav.arrived.as_ref()?;
        let k = rows.iter().position(|p| p == path)?;
        // Input finishes it (rule M6).
        if !self.motion.transitions() {
            return None;
        }
        let beat = vb_app::rhythm::TEMPO.beat();
        let t = since.elapsed().as_secs_f64() - k as f64 * beat / 4.0;
        let d = vb_app::motion::ROW_ARRIVE.beats * beat;
        Some(vb_app::ease::SETTLE.at((t / d).clamp(0.0, 1.0)) as f32)
    }

    /// Watch the open workspace's folder; a change rescans it once the
    /// folder has been quiet for two beats.
    pub(crate) fn ensure_watch(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.nav.ws.as_ref().map(|ws| ws.root.clone()) else {
            return;
        };
        if self.nav.watch.as_ref().is_some_and(|(r, _)| *r == root) {
            return;
        }
        if let Some((_, stop)) = self.nav.watch.take() {
            stop.store(true, Ordering::Relaxed);
        }
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.nav.watch = Some((root.clone(), stop.clone()));
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let watching = stop.clone();
        std::thread::spawn(move || {
            let mut w = vb_app::watch::Watch::default();
            let start = std::time::Instant::now(); // clock: real
            while !watching.load(Ordering::Relaxed) {
                if w.observe(
                    vb_app::watch::snapshot(&root),
                    start.elapsed().as_secs_f64(),
                ) && tx.send(()).is_err()
                {
                    break;
                }
                std::thread::sleep(Duration::from_secs_f64(vb_app::watch::POLL));
            }
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs_f64(vb_app::watch::POLL))
                    .await;
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let due = rx.try_recv().is_ok();
                let alive = this.update(cx, |this: &mut VoxelBase, cx| {
                    if due {
                        this.rescan_arriving(cx);
                    }
                    // Keep drawing while rows arrive.
                    if this.nav.arrived.as_ref().is_some_and(|(t, rows)| {
                        let beat = vb_app::rhythm::TEMPO.beat();
                        t.elapsed().as_secs_f64()
                            < (rows.len() as f64 / 4.0 + vb_app::motion::ROW_ARRIVE.beats) * beat
                    }) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Rescan; rows that are new arrive in data order.
    pub(crate) fn rescan_arriving(&mut self, cx: &mut Context<Self>) {
        let before: BTreeSet<PathBuf> = self
            .nav
            .ws
            .as_ref()
            .map(|ws| ws.images.iter().map(|e| e.path.clone()).collect())
            .unwrap_or_default();
        self.rescan();
        let new: Vec<PathBuf> = self
            .nav
            .ws
            .as_ref()
            .map(|ws| {
                ws.images
                    .iter()
                    .map(|e| e.path.clone())
                    .filter(|p| !before.contains(p))
                    .collect()
            })
            .unwrap_or_default();
        if !new.is_empty() {
            self.nav.arrived = Some((super::clock::Instant::now(), new));
        }
        self.dirty = true;
        cx.notify();
    }

    /// Re-read the workspace (after a save, or on request).
    pub(crate) fn rescan(&mut self) {
        if let Some(ws) = &self.nav.ws {
            self.nav.ws = Some(ws.rescan());
        }
        self.save_path = self.compute_save_path();
    }

    /// Open the previous / next visible image.
    pub(crate) fn step_image(&mut self, delta: i32, cx: &mut Context<Self>) {
        let vis = self.visible();
        if vis.is_empty() {
            return;
        }
        let at = self
            .current_entry()
            .and_then(|c| vis.iter().position(|&i| i == c));
        let next = match at {
            Some(k) => (k as i64 + delta as i64).clamp(0, vis.len() as i64 - 1) as usize,
            None => 0,
        };
        if Some(next) == at {
            return;
        }
        let path = self.nav.ws.as_ref().unwrap().images[vis[next]].path.clone();
        self.request_open(path, SegChoice::Default, cx);
    }

    /// Choose a folder to browse.
    pub(crate) fn open_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.tr("打开文件夹", "Open a folder").into()),
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| this.open_path(&dir, cx));
        })
        .detach();
    }

    // --- Drawing --------------------------------------------------------------

    pub(crate) fn navigator(&self, elapsed: Option<f64>, cx: &mut Context<Self>) -> Div {
        let panel = ui::glass(8.0)
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden();
        let Some(ws) = &self.nav.ws else {
            return panel.child(self.nav_empty(cx));
        };
        // Folders dropped on the sidebar join it (board Folders 04); files
        // open as anywhere else.
        let panel = panel.on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
            let dirs: Vec<PathBuf> = paths
                .paths()
                .iter()
                .filter(|p| p.is_dir())
                .cloned()
                .collect();
            if !dirs.is_empty() && dirs.len() == paths.paths().len() {
                cx.stop_propagation();
                this.join_folders(dirs, cx);
            }
        }));
        let current = self.current_entry();
        // Several folders (board Folders 01 A): the head counts them all.
        let open: Vec<&Workspace> = self.folders().into_iter().map(|(_, w, _)| w).collect();
        let several = open.len() > 1;
        let bids = ws.is_bids() && !several;
        let (n, labelled, edited) = open
            .iter()
            .map(|w| w.progress())
            .fold((0, 0, 0), |a, p| (a.0 + p.0, a.1 + p.1, a.2 + p.2));
        let groups = ws.groups();

        // Head: kind, name, path, counts, progress dots, filter.
        let num = |v: usize, what: &'static str| {
            div()
                .flex()
                .items_end()
                .gap(px(5.0))
                .child(ui::dots(format!("{v:02}"), 24.0).text_color(c(TEXT)))
                .child(ui::mono(what, 9.0).pb(px(3.0)).text_color(c(TEXT_3)))
        };
        let dots: Vec<vb_app::dots::Ink> = if bids {
            groups
                .iter()
                .map(|(_, idx)| {
                    let s = idx
                        .iter()
                        .map(|&i| status(&ws.images[i]))
                        .max()
                        .unwrap_or(0);
                    status_ink(s)
                })
                .collect()
        } else {
            open.iter()
                .flat_map(|w| &w.images)
                .map(|e| status_ink(status(e)))
                .collect()
        };
        let filter_field = ui::probe_button(div(), "nav-filter")
            .id("nav-filter")
            .flex_1()
            .min_w_0()
            .h(px(30.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .border_1()
            .border_color(if self.nav.filtering {
                ca(TEXT, 0.55)
            } else {
                line(0.14)
            })
            .bg(c(SURFACE))
            .font_family(ui::MONO)
            .text_size(px(11.0))
            .cursor_text()
            .child(if self.nav.query.is_empty() && !self.nav.filtering {
                div().text_color(c(TEXT_4)).child("FILTER  sub-0…  T1w")
            } else {
                div()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_color(c(TEXT))
                    .child(format!(
                        "{}{}{}",
                        self.nav.query,
                        if self.nav.filtering {
                            &self.preedit
                        } else {
                            ""
                        },
                        if self.nav.filtering { "▏" } else { "" }
                    ))
            })
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.nav.filtering = true;
                this.composing = None;
                this.renaming = None;
                this.preedit.clear();
                this.focus.focus(window);
                cx.notify();
            }))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if this.nav.filtering {
                    this.leave_file_filter();
                    cx.notify();
                }
            }));
        let clear_filter = (!self.nav.query.is_empty()).then(|| {
            ui::probe_button(div(), "nav-filter-clear")
                .id("nav-filter-clear")
                .size(px(30.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.08)))
                .child(ui::mono("×", 15.0).text_color(c(TEXT_3)))
                .tooltip(|_, cx| {
                    cx.new(|_| ui::Tip("clear filter".into(), "ESC".into()))
                        .into()
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.nav.query.clear();
                    this.leave_file_filter();
                    cx.notify();
                }))
        });
        let todo = open
            .iter()
            .flat_map(|w| &w.images)
            .filter(|e| status(e) < 2)
            .count();
        let tab = |id: &'static str, label: String, k: u8| {
            ui::segment(id, &label, self.nav.filter == k).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.nav.filter = k;
                    cx.notify();
                },
            ))
        };
        let head = div()
            .flex_none()
            .px(px(14.0))
            .pt(px(12.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(9.0))
            .border_b_1()
            .border_color(line(0.08))
            .child(
                div()
                    .flex()
                    .items_center()
                    .text_color(c(TEXT_3))
                    .child(ui::mono("files", 11.0))
                    .child(div().flex_1())
                    .child(match &ws.kind {
                        _ if several => ui::mono("folders", 9.0)
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(line(0.24))
                            .text_color(c(TEXT)),
                        Kind::Bids { .. } => ui::mono("bids", 9.0)
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(3.0))
                            .bg(c(TEXT))
                            .text_color(c(INK)),
                        Kind::Folder | Kind::Dicom | Kind::FreeSurfer => ui::mono(
                            match ws.kind {
                                Kind::Dicom => "dicom",
                                Kind::FreeSurfer => "fs",
                                _ => "folder",
                            },
                            9.0,
                        )
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(3.0))
                        .border_1()
                        .border_color(line(0.24))
                        .text_color(c(TEXT)),
                    }),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(19.0))
                    .text_color(c(TEXT))
                    .max_h(px(38.0))
                    .overflow_hidden()
                    .child(if several {
                        format!("{} {}", open.len(), self.tr("个文件夹", "folders"))
                    } else {
                        ws.title()
                    }),
            )
            .child(
                div()
                    .font_family(ui::MONO)
                    .text_size(px(10.0))
                    .text_color(c(TEXT_4))
                    .overflow_hidden()
                    .child(if several {
                        open.iter()
                            .map(|w| w.title())
                            .collect::<Vec<_>>()
                            .join(" · ")
                    } else {
                        short_path(&ws.root)
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap(px(14.0))
                    .child(num(
                        if bids { groups.len() } else { n },
                        if bids { "subj" } else { "images" },
                    ))
                    .child(num(edited, "edited"))
                    .child(num(labelled, "labelled")),
            )
            .child(
                ui::field(vb_app::dots::DotField::cells(
                    dots.into_iter().take(3 * HEAD_CELLS),
                    HEAD_CELLS,
                ))
                .dot(7.0)
                .gap(5.0),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(filter_field)
                    .children(clear_filter),
            )
            .child(
                ui::segmented()
                    .h(px(30.0))
                    .child(tab("nf-all", "ALL".into(), 0))
                    .child(tab("nf-todo", format!("TODO · {todo}"), 1))
                    .child(tab("nf-ed", format!("EDITED · {edited}"), 2)),
            );

        // Tree.
        let visible: BTreeSet<usize> = self.visible().into_iter().collect();
        let filtered = self.nav.filter != 0 || !self.nav.query.is_empty();
        let mut tree = ui::probe(div(), ui::Probe::Scroll, "nav-tree")
            .id("nav-tree")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.nav_scroll)
            .px(px(8.0))
            .py(px(6.0))
            .flex()
            .flex_col()
            .gap(px(2.0));
        let folders = self.folders();
        let several = folders.len() > 1;
        for (slot, fws, active) in folders {
            let vis: BTreeSet<usize> = if active {
                visible.clone()
            } else {
                self.visible_in(fws).into_iter().collect()
            };
            if several {
                if vis.is_empty() && filtered {
                    continue;
                }
                tree = tree.child(self.folder_head(fws, slot, active, cx));
                if self.nav.folded.contains(&fws.root) && !filtered {
                    continue;
                }
            }
            let cur = if active { current } else { None };
            tree = tree.child(if fws.is_tree() {
                self.tree_rows(fws, slot, active, &vis, filtered, cur, cx)
            } else {
                self.flat_rows(fws, slot, active, &vis, filtered, cur, elapsed, cx)
            });
        }
        tree = tree.child(self.add_folder_row(cx));

        // Foot.
        // Inside the workspace: relative; beside it (DICOM → P0142-voxelbase):
        // `../P0142-voxelbase`; elsewhere (the config folder) the short path.
        let save_rel = self
            .save_path
            .parent()
            .map(|p| {
                if let Ok(r) = p.strip_prefix(&ws.root) {
                    r.display().to_string()
                } else if let Some(r) = ws.root.parent().and_then(|up| p.strip_prefix(up).ok()) {
                    format!("../{}", r.display())
                } else {
                    short_path(p)
                }
            })
            .unwrap_or_default();
        // The opened folder itself by its name, not `./`.
        let save_rel = if save_rel.is_empty() {
            ws.root
                .file_name()
                .map_or_else(|| ".".into(), |n| n.to_string_lossy().to_string())
        } else {
            save_rel
        };
        let foot_btn = |id: &'static str, label: &'static str| {
            ui::raised(id, 4.0)
                .h(px(28.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .text_color(c(TEXT))
                .child(ui::mono(label, 10.0))
        };
        let foot =
            div()
                .flex_none()
                .px(px(14.0))
                .py(px(10.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .border_t_1()
                .border_color(line(0.08))
                .child(
                    div()
                        .id("nav-saves")
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(ui::mono("saves to", 10.0).flex_none().text_color(c(TEXT_4)))
                        // A long path ends in an ellipsis, on purpose.
                        .child(
                            ui::probe(div(), ui::Probe::Clip, "nav-saves-path")
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .font_family(ui::MONO)
                                .text_size(px(10.0))
                                .text_color(c(TEXT_2))
                                .child(format!("{save_rel}/")),
                        )
                        .when(ws.skipped > 0, |d| {
                            d.child(
                                ui::mono(format!("{} skipped", ws.skipped), 10.0)
                                    .flex_none()
                                    .text_color(c(TEXT_4)),
                            )
                        })
                        // One folder, no section head: its × lives here
                        // (board Folders 05).
                        .when(!several, |d| {
                            let root = ws.root.clone();
                            d.child(super::folders::unload_button("nav-unload".into()).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.unload_folder(root.clone(), cx);
                                }),
                            ))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(foot_btn("nav-open", "open folder").on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.open_folder(cx)),
                        ))
                        .child(foot_btn("nav-rescan", "rescan").on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.rescan();
                                cx.notify();
                            },
                        )))
                        .child(div().flex_1())
                        .child(
                            div()
                                .flex()
                                .gap(px(4.0))
                                .child(ui::mono("⌘↑↓", 10.0).text_color(c(TEXT)))
                                .child(ui::mono("prev/next", 10.0).text_color(c(TEXT_4))),
                        ),
                );
        // A single file (board Empty, 02 A): say why, and fill the rest
        // Both edges fade wherever there is more beyond.
        let tree = div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(tree)
            .children(ui::scroll_edges(
                &self.nav_scroll,
                "nav-tree",
                ui::Under::Flat(ui::FROSTED),
            ));
        // with the reserve's dots instead of leaving a blank column.
        if ws.images.len() == 1 && !filtered && !several {
            let note = div()
                .flex_none()
                .px(px(16.0))
                .pb(px(10.0))
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(17.0))
                        .text_color(c(TEXT_3))
                        .child(ui::prose(self.tr(
                            "同一文件夹里没有其他影像。",
                            "No other images in this folder.",
                        ))),
                )
                .child(ui::mono("⇧⌘O  open folder", 10.0).text_color(c(TEXT_4)));
            return panel
                .child(head)
                .child(tree.flex_none())
                .child(note)
                .child(self.reserve_field("nav-reserve", cx))
                .child(foot);
        }
        panel.child(head).child(tree).child(foot)
    }

    /// A folder's rows as groups: BIDS subjects, FreeSurfer parts.
    #[allow(clippy::too_many_arguments)]
    fn flat_rows(
        &self,
        ws: &Workspace,
        slot: usize,
        active: bool,
        visible: &BTreeSet<usize>,
        filtered: bool,
        current: Option<usize>,
        elapsed: Option<f64>,
        cx: &mut Context<Self>,
    ) -> Div {
        let bids = ws.is_bids();
        let groups = ws.groups();
        let parked = (!active).then_some(slot);
        let tag = if active {
            String::new()
        } else {
            format!("f{slot}-")
        };
        let mut tree = div().flex_none().flex().flex_col().gap(px(2.0));
        let animation = elapsed.map(|t| {
            let fade = vb_app::ease::LEAVE;
            let beat = vb_app::rhythm::TEMPO.beat();
            let strength = 1.0 - fade.after(t, beat - fade.secs()) as f32;
            (
                t,
                vb_app::dots::seed_of(&ws.root.to_string_lossy()),
                strength,
            )
        });
        let mut group_row = 0;
        for (key, idx) in &groups {
            let shown: Vec<usize> = idx
                .iter()
                .copied()
                .filter(|i| visible.contains(i))
                .collect();
            if shown.is_empty() {
                continue;
            }
            // Files in the opened folder itself: at the top, no title
            // (board FolderRows 01 A).
            let fkey = super::folders::fold_key(&ws.root, key);
            let at_root = !bids && idx.iter().all(|&i| vb_app::files::at_root(&ws.images[i]));
            let expanded =
                at_root || filtered || self.nav.expanded.contains(&fkey) || groups.len() == 1;
            let k2 = fkey.clone();
            // A study: `STUDY · date` on the line, its description under it
            // in grey (board FolderRows 02 B). Both cut to fit, never
            // past the drawer's edge.
            let study = idx
                .iter()
                .all(|&i| ws.images[i].dicom.is_some())
                .then(|| ws.images[idx[0]].dicom.as_ref().map(|s| s.study.clone()))
                .flatten();
            let (title, subtitle) = if bids && key.is_empty() {
                ("unassigned".to_string(), None)
            } else if bids {
                (format!("sub-{key}"), None)
            } else if let Some(study) = &study {
                let date = vb_app::dicom::Study {
                    description: String::new(),
                    ..study.clone()
                }
                .label();
                (
                    date,
                    Some(study.description.clone()).filter(|d| !d.is_empty()),
                )
            } else {
                (format!("{key}/"), None)
            };
            let title = ui::elide_middle(&title, GROUP_CHARS);
            let full = match &subtitle {
                Some(d) => format!("{title} · {d}"),
                None => title.clone(),
            };
            let sessions: BTreeSet<&str> =
                idx.iter().map(|&i| ws.images[i].session.as_str()).collect();
            // A subject: one dot per source, in a fixed order (RAW,
            // FREESURFER, pipelines, DICOM, VOXELBASE); lit = present.
            // Elsewhere: the status of the first images.
            let mut marks = if bids && !key.is_empty() {
                vb_app::dots::DotField::row(ws.sources(key).into_iter().map(|on| {
                    if on {
                        vb_app::dots::ON
                    } else {
                        vb_app::dots::OFF
                    }
                }))
            } else {
                vb_app::dots::DotField::row(
                    idx.iter()
                        .take(8)
                        .map(|&i| status_ink(status(&ws.images[i]))),
                )
            };
            if let Some((t, seed, strength)) = animation {
                let mut forms = vec![vb_app::dots::Form::default(); marks.ink.len()];
                for (i, (ink, form)) in marks.ink.iter_mut().zip(&mut forms).enumerate() {
                    let delay = 0.072 * group_row as f64
                        + 0.034 * i as f64
                        + 0.024 * vb_app::dots::rand(seed, group_row * 8 + i, 0);
                    let p = ((t - delay) / vb_app::ease::SETTLE.secs()).clamp(0.0, 1.0) as f32;
                    let pulse = (7.0 * p).min(1.0) * (1.0 - p).powi(2) * strength;
                    let brighten = |a| a + (1.0 - a) * 0.62 * pulse;
                    *ink = match *ink {
                        vb_app::dots::Ink::Faint(a) => vb_app::dots::Ink::Faint(brighten(a)),
                        vb_app::dots::Ink::Paper(a) => vb_app::dots::Ink::Paper(brighten(a)),
                        ink => ink,
                    };
                    form.spread = 3.0 * pulse;
                }
                marks.form = Some(forms);
            }
            group_row += 1;
            if at_root {
                // Rows only.
            } else {
                tree = tree.child(
                    ui::hit(SharedId(format!("grp-{tag}{key}")))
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
                                .id(SharedString::from(format!("grp-title-{tag}{key}")))
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(ui::mono(title, 11.0).text_color(c(TEXT)))
                                .when_some(subtitle, |d, sub| {
                                    d.child(
                                        ui::mono(ui::elide_middle(&sub, STUDY_CHARS), 9.0)
                                            .text_color(c(TEXT_3)),
                                    )
                                })
                                .tooltip(move |_, cx| {
                                    cx.new(|_| ui::Tip(full.clone().into(), "".into())).into()
                                }),
                        )
                        .when(bids && sessions.len() > 1, |d| {
                            d.child(
                                ui::mono(format!("{} ses", sessions.len()), 10.0)
                                    .text_color(c(TEXT_4)),
                            )
                        })
                        // The title is the only thing that grows (a spacer
                        // here took half its room).
                        .child(ui::field(marks).gap(3.0))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if !this.nav.expanded.remove(&k2) {
                                this.nav.expanded.insert(k2.clone());
                            }
                            cx.notify();
                        })),
                );
            }
            if !expanded {
                continue;
            }
            let mut last_sub = None;
            let mut last_source = None;
            let several = idx
                .iter()
                .map(|&i| &ws.images[i].source)
                .collect::<BTreeSet<_>>()
                .len()
                > 1;
            for i in shown {
                let e = &ws.images[i];
                // Each source of a subject under its own small title, its
                // place in grey (RAW · BIDS, FREESURFER · DERIVATIVES …).
                if several && last_source.as_ref() != Some(&e.source) {
                    tree = tree.child(
                        div()
                            .pl(px(24.0))
                            .pt(px(8.0))
                            .pb(px(2.0))
                            .flex()
                            .gap(px(8.0))
                            .child(ui::mono(e.source.label(), 10.0).text_color(c(TEXT_2)))
                            .child(ui::mono(e.source.place(), 10.0).text_color(c(TEXT_4))),
                    );
                    last_source = Some(e.source.clone());
                    last_sub = None;
                }
                let sub = (e.session.clone(), e.group.clone());
                let label_sub = matches!(
                    e.source,
                    vb_app::files::Source::Raw | vb_app::files::Source::Pipeline(_)
                ) || (e.source == vb_app::files::Source::FreeSurfer);
                if bids && label_sub && last_sub.as_ref() != Some(&sub) {
                    let label = match (e.session.is_empty(), e.group.is_empty()) {
                        (false, false) => format!("ses-{} · {}", e.session, e.group),
                        (false, true) => format!("ses-{}", e.session),
                        (true, _) => e.group.clone(),
                    };
                    tree = tree.child(
                        ui::mono(label, 10.0)
                            .text_color(c(TEXT_4))
                            .pl(px(24.0))
                            .pt(px(6.0))
                            .pb(px(2.0)),
                    );
                    last_sub = Some(sub);
                }
                tree = tree.child(self.file_row(i, e, current == Some(i), parked, cx));
                if current == Some(i) {
                    tree = tree.child(self.seg_choices(e, cx));
                }
            }
        }

        tree
    }

    /// A BIDS row's entities, those shared by every sibling (same subject,
    /// session, group and suffix) left out: two runs read `run-1`, `run-2`
    /// rather than the same cut-off `task-rest acq-…`. Alone, all of them.
    fn telling_detail(&self, e: &Entry) -> Vec<String> {
        let all = e.name.detail();
        let Some(ws) = &self.nav.ws else {
            return all;
        };
        let siblings: Vec<Vec<String>> = ws
            .images
            .iter()
            .filter(|o| {
                o.subject == e.subject
                    && o.session == e.session
                    && o.group == e.group
                    && o.name.suffix == e.name.suffix
            })
            .map(|o| o.name.detail())
            .collect();
        if siblings.len() < 2 {
            return all;
        }
        let telling: Vec<String> = all
            .iter()
            .filter(|d| !siblings.iter().all(|s| s.contains(d)))
            .cloned()
            .collect();
        if telling.is_empty() { all } else { telling }
    }

    /// A file's row; `parked`: the slot of the folder it is in, when that
    /// is not the open image's folder (it only opens; no menu).
    pub(crate) fn file_row(
        &self,
        i: usize,
        e: &Entry,
        current: bool,
        parked: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tag = match parked {
            Some(slot) => format!("f{slot}-{i}"),
            None => i.to_string(),
        };
        let opening = self
            .nav
            .opening
            .as_ref()
            .filter(|o| o.path == e.path)
            .map(|o| o.progress.load(Ordering::Relaxed) as f32 / 1000.0);
        let (title, detail) = match (&e.name.suffix, e.subject.is_empty()) {
            (Some(s), false) => (s.clone(), self.telling_detail(e).join(" ")),
            // DICOM: the geometry is the context (176 SL · 1.0).
            _ => (
                e.name.stem.clone(),
                // A series that cannot open says why instead.
                e.dicom
                    .as_ref()
                    .filter(|_| e.issue().is_none())
                    .map_or_else(String::new, |s| s.geometry()),
            ),
        };
        let dicom_row = e.dicom.is_some();
        // A series that cannot be opened: reference grey, one word at the
        // end; the sentence is in the tooltip (and on the 08 FILE page).
        let issue = e.issue().cloned();
        let path = e.path.clone();
        let mut row = ui::hit(SharedId(format!("file-{tag}")))
            .group(SharedString::from(format!("file-{tag}")))
            .ml(px(18.0))
            .min_h(px(32.0))
            .px(px(10.0))
            .flex()
            .flex_none()
            .flex_col()
            .justify_center()
            .gap(px(6.0))
            .rounded(px(4.0))
            .cursor_pointer();
        let line1 = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(ui::dot(
                if current {
                    c(LIVE)
                } else {
                    ui::ink(status_ink(status(e)))
                },
                6.0,
            ))
            // BIDS: a short suffix, then entities that shrink and clip.
            // DICOM: the series name clips and its geometry stays whole.
            // Neither pushes the right edge out.
            .when(dicom_row, |d| {
                d.child(
                    ui::probe(div(), ui::Probe::Clip, "series-name")
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .line_clamp(1)
                        .text_ellipsis()
                        .text_size(px(13.0))
                        .child(title.clone()),
                )
                // A copy of a series that lies in several folders: which
                // folder, in grey (board FolderRows 03).
                .when_some(e.dicom.as_ref().and_then(|s| s.folder.clone()), |d, f| {
                    d.child(
                        ui::mono(ui::elide_middle(&f, 14), 9.0)
                            .flex_none()
                            .text_color(if current { ca(INK, 0.45) } else { c(TEXT_4) }),
                    )
                })
                .child(
                    ui::mono(detail.clone(), 10.0)
                        .flex_none()
                        .text_color(if current { ca(INK, 0.6) } else { c(TEXT_3) }),
                )
                // One volume of several in a file (MAG, PHASE), or an image
                // with no place in space (board FolderRows 03, 04 A).
                .when_some(
                    e.dicom
                        .as_ref()
                        .and_then(|s| s.part.or(s.unplaced.then_some("NO SPACE"))),
                    |d, word| {
                        d.child(ui::mono(word, 9.0).flex_none().text_color(if current {
                            ca(INK, 0.6)
                        } else {
                            c(TEXT_3)
                        }))
                    },
                )
            })
            .when(!dicom_row, |d| {
                d.child(div().flex_none().text_size(px(13.0)).child(title))
                    .child(
                        ui::probe(ui::mono(detail, 10.0), ui::Probe::Clip, "entities")
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(if current { ca(INK, 0.6) } else { c(TEXT_3) }),
                    )
            })
            .child(match opening {
                Some(p) => ui::dots(format!("{:.0}%", p * 100.0), 13.0).into_any_element(),
                None if issue.is_some() => ui::mono(issue.as_ref().unwrap().word, 9.0)
                    .flex_none()
                    .text_color(c(TEXT_3))
                    .into_any_element(),
                // OPEN while only looking; EDITED once there are unsaved
                // changes (board Walk 03).
                None if current => ui::mono(if self.unsaved() { "edited" } else { "open" }, 9.0)
                    .text_color(ca(INK, 0.6))
                    .into_any_element(),
                // Size and OPEN > only on hover.
                // DICOM rows show their geometry there instead.
                None if dicom_row => div().into_any_element(),
                None => ui::mono(
                    if e.class == vb_app::files::Class::Table {
                        "time drawer >".to_string()
                    } else if !e.class.opens() {
                        format!("{} · + layer", e.class.tag())
                    } else {
                        format!("{} · open >", mb(e.bytes))
                    },
                    10.0,
                )
                .flex_none()
                .text_color(c(TEXT))
                .opacity(0.0)
                .group_hover(SharedString::from(format!("file-{tag}")), |s| {
                    s.opacity(1.0)
                })
                .into_any_element(),
            })
            // The secondary menu: ⋯ on hover (and on the open row).
            .when(parked.is_none(), |d| {
                d.child(
                    ui::hit(SharedId(format!("file-more-{i}")))
                        .flex_none()
                        .w(px(20.0))
                        .h(px(20.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.0))
                        .cursor_pointer()
                        .opacity(if current { 0.7 } else { 0.0 })
                        .group_hover(SharedString::from(format!("file-{tag}")), |s| {
                            s.opacity(1.0)
                        })
                        .hover(|s| s.bg(line(0.12)))
                        .child(ui::mono("⋯", 12.0))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            let p = ev.position();
                            this.open_file_menu(
                                i,
                                (f32::from(p.x) + 6.0, f32::from(p.y) - 8.0),
                                cx,
                            );
                        })),
                )
            });
        row = row.child(line1);
        if let Some(p) = opening {
            // Dot progress bar while converting into the brick cache.
            let n = 24;
            row = row.pb(px(6.0)).child(ui::dot_bar(p, n, 5.0).gap(3.0));
        }
        if let Some(issue) = issue.filter(|_| !current) {
            let sentence = issue.sentence();
            return row
                .text_color(c(TEXT_3))
                .hover(|s| s.bg(line(0.04)))
                .tooltip(move |_, cx| {
                    cx.new(|_| ui::Tip(sentence.into(), issue.word.into()))
                        .into()
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    // The whole sentence on the 08 FILE page.
                    if parked.is_none()
                        && let Some(ws) = &this.nav.ws
                    {
                        let e = &ws.images[i];
                        this.file_info =
                            Some(vb_app::fileinfo::describe(Some(ws), Some(e), &e.path, None));
                        this.open_section = 8;
                    }
                    cx.notify();
                }));
        }
        if current {
            row = row.bg(c(TEXT)).text_color(c(INK));
        } else {
            row = row
                .text_color(c(TEXT))
                .hover(|s| s.bg(line(0.06)))
                .when(opening.is_some(), |d| {
                    d.border_1().border_color(ca(TEXT, 0.55))
                });
        }
        // The whole file name on hover: the row shows a short suffix and
        // entities that may be cut.
        let full_name = e
            .path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        let row = row
            .tooltip(move |_, cx| {
                cx.new(|_| ui::Tip(full_name.clone().into(), "".into()))
                    .into()
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if parked.is_some() {
                        return;
                    }
                    this.open_file_menu(
                        i,
                        (
                            f32::from(ev.position.x) + 2.0,
                            f32::from(ev.position.y) + 2.0,
                        ),
                        cx,
                    );
                }),
            );
        // A row a rescan found: arrives (row.arrive), a quarter beat after
        // the one before it.
        let row = match self.row_arrival(&e.path) {
            Some(p) if p < 1.0 => row.opacity(p).mt(px(6.0 * (1.0 - p))),
            _ => row,
        };
        let opens = e.class.opens();
        let table = e.class == vb_app::files::Class::Table;
        row.on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
            // In another open folder: it opens, and that folder becomes
            // the image's own (board Folders).
            if parked.is_some() {
                if opens {
                    this.request_open(path.clone(), SegChoice::Default, cx);
                }
                return;
            }
            // ⌘-click: the file joins the side-by-side grid or leaves it
            // (board Volume3D 03 C).
            if ev.modifiers().platform && opens && this.subjects_pick(i, cx) {
                return;
            }
            if table {
                let t = this.tr(
                    "这个表格属于时间抽屉（P2），时间抽屉的设计确认后接入。",
                    "This table belongs in the time drawer (P2), which comes once its design is approved.",
                );
                this.show_toast(t.into(), false, cx);
                return;
            }
            if !opens {
                this.add_layer(i, cx);
                return;
            }
            if this.image_path.as_deref() != Some(path.as_path()) {
                this.request_open(path.clone(), SegChoice::Default, cx);
            }
            // Floating over the views (board Narrow A), the drawer goes
            // once a file is chosen: the views come back.
            if this.nav.open && this.layout().drawer_floats {
                this.toggle_navigator();
                cx.notify();
            }
        }))
    }

    /// Under the open image: which segmentation is loaded, and the others.
    /// The open image's segmentation (board Picks 01 A): one row with the
    /// current one's name ("not loaded" when none), and under it, when
    /// opened, the candidates (✓ current, × takes one off), then "load
    /// another…" and "new blank".
    pub(crate) fn seg_choices(&self, e: &Entry, cx: &mut Context<Self>) -> Div {
        // (name, source tag, path)
        let mut options: Vec<(String, String, PathBuf)> = e
            .segmentations
            .iter()
            .map(|s| {
                let name = if s.ours {
                    self.tr("voxelbase · 已编辑", "voxelbase · edited")
                        .to_string()
                } else {
                    s.label.clone()
                };
                (
                    name,
                    if s.ours { "ours".into() } else { "dseg".into() },
                    s.path.clone(),
                )
            })
            .collect();
        let file_name = |l: &PathBuf| {
            l.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
        };
        // Loaded from elsewhere (given with -l, or "load another…").
        let extra = self.nav.seg_extra.get(&e.path).cloned().unwrap_or_default();
        for l in extra.iter().chain(self.labels_path.iter()) {
            if !options.iter().any(|o| &o.2 == l) {
                options.push((file_name(l), "file".into(), l.clone()));
            }
        }
        options.retain(|o| {
            !self.nav.seg_hidden.contains(&o.2) || self.labels_path.as_ref() == Some(&o.2)
        });
        let current = self
            .labels_path
            .as_ref()
            .and_then(|l| options.iter().find(|o| &o.2 == l));
        let unsaved = self.unsaved();
        let (shown, full, meta, lit) = match current {
            Some((name, meta, _)) => (name.clone(), name.clone(), meta.clone(), true),
            None if unsaved => {
                let t = self.tr("新分割 · 未保存", "New · unsaved").to_string();
                (t.clone(), t, "new".into(), true)
            }
            None => {
                let t = self.tr("未载入", "Not loaded").to_string();
                (t.clone(), t, String::new(), false)
            }
        };
        let open = self.nav.seg_menu;
        let head = ui::hit("seg-pick")
            .h(px(30.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(line(if open { 0.24 } else { 0.12 }))
            .cursor_pointer()
            .hover(|s| s.bg(line(0.04)))
            .child(
                ui::mono("seg", 9.0)
                    .w(px(30.0))
                    .flex_none()
                    .text_color(c(TEXT_4)),
            )
            .child(
                div().flex_1().min_w_0().flex().child(
                    ui::long_name("seg-current", &shown, full, 28)
                        .text_size(px(12.0))
                        .text_color(c(if lit { TEXT } else { TEXT_4 })),
                ),
            )
            .child(ui::mono(meta, 9.0).flex_none().text_color(c(TEXT_4)))
            .child(
                ui::mono(if open { "▴" } else { "▾" }, 10.0)
                    .flex_none()
                    .text_color(c(TEXT_3)),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.nav.seg_menu = !this.nav.seg_menu;
                cx.notify();
            }));
        let mut card = div()
            .ml(px(18.0))
            .mt(px(4.0))
            .mb(px(6.0))
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(4.0))
            .child(head);
        let laid = self.laid_rows(!options.is_empty(), cx);
        if !open {
            return card.children(laid);
        }
        let path = e.path.clone();
        let row = |id: String| {
            ui::hit(SharedId(id))
                .min_h(px(28.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)))
        };
        let mut list = div()
            .p(px(4.0))
            .flex()
            .flex_col()
            .rounded(px(6.0))
            .border_1()
            .border_color(line(0.16))
            .bg(c(SURFACE));
        for (k, (name, meta, seg)) in options.into_iter().enumerate() {
            let on = self.labels_path.as_ref() == Some(&seg);
            let (pick_path, pick_seg) = (path.clone(), seg.clone());
            let (drop_path, drop_seg) = (path.clone(), seg.clone());
            list = list.child(
                row(format!("seg-{k}"))
                    .when(on, |d| d.bg(line(0.06)))
                    .child(
                        ui::mono(if on { "✓" } else { "" }, 10.0)
                            .w(px(10.0))
                            .flex_none()
                            .text_color(c(TEXT)),
                    )
                    .child(
                        div().flex_1().min_w_0().flex().child(
                            ui::long_name(format!("seg-name-{k}"), &name, name.clone(), 26)
                                .text_size(px(12.0))
                                .text_color(c(if on { TEXT } else { TEXT_2 })),
                        ),
                    )
                    .child(ui::mono(meta, 9.0).flex_none().text_color(c(TEXT_4)))
                    .child(
                        ui::hit(SharedId(format!("seg-x-{k}")))
                            .size(px(18.0))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.0))
                            .text_size(px(12.0))
                            .text_color(c(if on { TEXT_3 } else { TEXT_4 }))
                            .hover(|s| s.bg(line(0.10)).text_color(c(TEXT)))
                            .tooltip({
                                let t: SharedString = if on {
                                    self.tr("卸下（文件不动）", "Unload (the file stays)")
                                } else {
                                    self.tr(
                                        "从列表去掉（文件不动）",
                                        "Take off the list (the file stays)",
                                    )
                                }
                                .into();
                                move |_, cx| cx.new(|_| ui::Tip(t.clone(), "".into())).into()
                            })
                            .child("×")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if on {
                                    this.pick_segmentation(drop_path.clone(), SegChoice::Empty, cx);
                                } else {
                                    this.nav.seg_hidden.insert(drop_seg.clone());
                                    if let Some(v) = this.nav.seg_extra.get_mut(&drop_path) {
                                        v.retain(|p| p != &drop_seg);
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !on {
                            this.pick_segmentation(
                                pick_path.clone(),
                                SegChoice::File(pick_seg.clone()),
                                cx,
                            );
                        }
                        this.nav.seg_menu = false;
                        cx.notify();
                    })),
            );
        }
        let load_path = path.clone();
        let new_path = path.clone();
        list = list
            .child(div().h(px(1.0)).mx(px(6.0)).my(px(4.0)).bg(line(0.08)))
            .child(
                row("seg-load".into())
                    .child(
                        ui::mono("+", 10.0)
                            .w(px(10.0))
                            .flex_none()
                            .text_color(c(TEXT_3)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.0))
                            .text_color(c(TEXT_2))
                            .child(self.tr("载入其他分割…", "Load another segmentation…")),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.nav.seg_menu = false;
                        this.prompt_segmentation(load_path.clone(), cx);
                    })),
            )
            .child(
                row("seg-new".into())
                    .child(
                        ui::mono("+", 10.0)
                            .w(px(10.0))
                            .flex_none()
                            .text_color(c(TEXT_3)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.0))
                            .text_color(c(TEXT_2))
                            .child(self.tr("新建空白分割", "New blank segmentation")),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.nav.seg_menu = false;
                        this.pick_segmentation(new_path.clone(), SegChoice::Empty, cx);
                        this.viewer.edit.tool = vb_app::Tool::Paint(vb_app::BrushKind::Sphere);
                        cx.notify();
                    })),
            );
        card = card.child(list);
        card.children(laid)
    }

    /// Under the SEG row (board "Implicit"): how it is drawn, three
    /// switches (L cycles them); and the runs' coverage, a layer laid on
    /// with a click. Each stands alone and they combine.
    fn laid_rows(&self, candidates: bool, cx: &mut Context<Self>) -> Vec<Div> {
        use vb_app::laid::SegShow;
        let mut rows = Vec::new();
        if self.has_labels() || candidates {
            let now = self.seg_show();
            let mut row = div().flex().items_center().gap(px(2.0)).pl(px(38.0));
            for show in SegShow::ALL {
                let (id, name) = match show {
                    SegShow::Fill => ("seg-fill", self.tr("填色", "fill")),
                    SegShow::Outline => ("seg-line", self.tr("轮廓", "line")),
                    SegShow::Off => ("seg-off", self.tr("隐藏", "off")),
                };
                let on = self.has_labels() && now == show;
                row = row.child(
                    ui::hit(id)
                        .h(px(22.0))
                        .px(px(6.0))
                        .flex()
                        .items_center()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .when(on, |d| d.bg(line(0.08)))
                        .hover(|s| s.bg(line(0.06)))
                        .child(ui::mono(name, 9.0).text_color(c(if on { TEXT } else { TEXT_4 })))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_seg_show(show, cx);
                        })),
                );
            }
            rows.push(
                row.child(div().flex_1())
                    .child(ui::mono("L", 9.0).text_color(c(TEXT_4)).pr(px(8.0))),
            );
        }
        if self.coverage_offered() || self.coverage_laid() {
            let on = self.coverage_laid();
            let n = self.run_count();
            let name = format!("coverage · {n} run{}", if n == 1 { "" } else { "s" }); // i18n: data
            rows.push(
                div().child(
                    ui::hit("laid-coverage")
                        .h(px(30.0))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(line(if on { 0.24 } else { 0.08 }))
                        .cursor_pointer()
                        .hover(|s| s.bg(line(0.04)))
                        .child(
                            ui::mono("cov", 9.0)
                                .w(px(30.0))
                                .flex_none()
                                .text_color(c(TEXT_4)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .text_color(c(if on { TEXT } else { TEXT_4 }))
                                .child(name),
                        )
                        .child(
                            ui::mono(if on { "×" } else { "+" }, 10.0)
                                .flex_none()
                                .text_color(c(TEXT_3)),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.toggle_coverage(cx);
                        })),
                ),
            );
        }
        rows.extend(self.corr_nav_row(cx));
        rows
    }

    /// Use `seg` with the image at `path`: in place when it is the open
    /// image with nothing unsaved, else through opening (which asks about
    /// unsaved edits).
    fn pick_segmentation(&mut self, path: PathBuf, seg: SegChoice, cx: &mut Context<Self>) {
        let here = self.image_path.as_deref() == Some(path.as_path());
        if here && !self.unsaved() && self.session.is_none() {
            self.use_labels(seg);
            cx.notify();
        } else {
            self.request_open(path, seg, cx);
        }
    }

    /// Ask for a segmentation file and use it with the image at `path`; it
    /// stays a candidate for that image.
    fn prompt_segmentation(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.tr("载入分割", "Load segmentation").into()),
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(seg) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                this.nav.seg_hidden.remove(&seg);
                let list = this.nav.seg_extra.entry(path.clone()).or_default();
                if !list.contains(&seg) {
                    list.push(seg.clone());
                }
                this.pick_segmentation(path, SegChoice::File(seg), cx);
            });
        })
        .detach();
    }

    fn nav_empty(&self, cx: &mut Context<Self>) -> Div {
        div()
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(ui::mono("files", 11.0).text_color(c(TEXT_3)))
            .child(div().text_size(px(15.0)).line_height(px(21.0)).child(ui::prose(self.tr("打开一个文件夹，逐个分割其中的图像。", "Open a folder to segment its images."))))
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(c(TEXT_2))
                    .child(ui::prose(self.tr("含 dataset_description.json 的文件夹按 BIDS 显示：受试者 → 会话 → 数据类型，分割存到 derivatives/voxelbase。", "Folders with dataset_description.json follow the BIDS hierarchy. Segmentations are saved in derivatives/voxelbase."))),
            )
            .child(
                ui::hit("nav-open-empty")
                    .h(px(40.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .bg(c(TEXT))
                    .text_color(c(INK))
                    .cursor_pointer()
                    .child(ui::mono("open folder >", 11.0))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_folder(cx))),
            )
    }

    /// Paper card: unsaved edits before opening another image.
    pub(crate) fn guard_card(&self, layout: &Layout, cx: &mut Context<Self>) -> Option<AnyElement> {
        let guard = self.nav.guard.as_ref()?;
        let returning = matches!(guard, Guard::Start);
        let s = self.scale as f32;
        let r = if !returning && layout.drawer.w > 0 {
            layout.drawer
        } else {
            layout.rail
        };
        let n = self
            .viewer
            .seg
            .undo_depth()
            .abs_diff(self.saved_at.0)
            .max(1);
        let message = match guard {
            Guard::Start => self
                .tr(
                    "当前影像还有未保存的修改。返回起始页前要保存吗？",
                    "This image has unsaved edits. Save before returning to Start?",
                )
                .into(),
            Guard::Open(path, _) => {
                let target = self
                    .nav
                    .ws
                    .as_ref()
                    .and_then(|ws| ws.find(path).map(|i| ws.images[i].title()))
                    .unwrap_or_else(|| {
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    });
                match self.preferences.language {
                    super::workspace_menu::Language::Chinese => {
                        format!("{} 还有未保存的修改。打开 {target} 之前：", self.title) // i18n: pair
                    }
                    super::workspace_menu::Language::English => format!(
                        "{} has unsaved edits. Save before opening {target}?",
                        self.title
                    ),
                }
            }
        };
        let btn = |id: &'static str, label: &'static str| {
            ui::probe_button(div(), id)
                .id(id)
                .flex_1()
                .h(px(32.0))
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
        Some(
            div()
                .absolute()
                .left(px((r.x + r.w) as f32 / s + 8.0))
                .when(returning, |d| {
                    d.bottom(px((self.frame_size.1 - layout.rail.y - layout.rail.h)
                        as f32
                        / s))
                })
                .when(!returning, |d| d.top(px(r.y as f32 / s + 8.0)))
                .w(px(300.0))
                .child(
                    ui::probe(div(), ui::Probe::Float, "guard")
                        .id("guard")
                        .occlude()
                        .p(px(14.0))
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .rounded(px(8.0))
                        .bg(c(TEXT))
                        .text_color(c(INK))
                        .shadow(vec![gpui::BoxShadow {
                            color: gpui::hsla(0.0, 0.0, 0.0, 0.5),
                            offset: gpui::point(px(0.0), px(16.0)),
                            blur_radius: px(40.0),
                            spread_radius: px(0.0),
                        }])
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(ui::dot(c(LIVE), 7.0))
                                .child(ui::mono(format!("{n} unsaved edits"), 11.0)),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(19.0))
                                .child(ui::prose(&message)),
                        )
                        .child(
                            ui::probe_button(div(), "guard-save")
                                .id("guard-save")
                                .h(px(36.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.0))
                                .bg(c(ui::SIGNAL))
                                .cursor_pointer()
                                .hover(|s| s.bg(c(0xFFD233)))
                                .child(ui::mono(
                                    if returning {
                                        "save & return"
                                    } else {
                                        "save & open >"
                                    },
                                    11.0,
                                ))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.proceed_guard(true, cx);
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .child(
                                    btn(
                                        "guard-discard",
                                        if returning {
                                            "discard & return"
                                        } else {
                                            "discard"
                                        },
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.proceed_guard(false, cx);
                                        },
                                    )),
                                )
                                .child(
                                    btn("guard-stay", if returning { "cancel" } else { "stay" })
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.nav.guard = None;
                                            this.nav.pending_layers = None;
                                            this.nav.unloading = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when(self.session.is_some(), |d| {
                            d.child(
                                ui::mono(
                                    "shared room: edits are synced; save writes the file",
                                    9.0,
                                )
                                .text_color(ca(INK, 0.6)),
                            )
                        }),
                )
                .into_any_element(),
        )
    }
}

/// Header title and geometry for a viewer.
pub(crate) fn describe(viewer: &Viewer, image: Option<&Path>) -> (String, String) {
    let title = image.and_then(|p| p.file_name()).map_or_else(
        || vb_app::i18n::tr("合成 MP2RAGE 体模", "Synthetic MP2RAGE phantom").to_string(),
        |n| n.to_string_lossy().to_string(),
    );
    if viewer.mesh_only {
        let n: usize = viewer.meshes.iter().map(|m| m.vertices()).sum();
        let what = if vb_app::i18n::english() {
            "vertices"
        } else {
            "个顶点"
        };
        let geometry = match viewer.meshes.len() {
            1 => format!("{} {what}", super::mesh_alone::grouped(n)),
            k => format!("{k} · {} {what}", super::mesh_alone::grouped(n)),
        };
        return (title, geometry);
    }
    let sp = viewer.image.spacing();
    let d = viewer.image.dims().0;
    let geometry = format!(
        "{:.2} mm · {}×{}×{}",
        sp.iter().cloned().fold(f64::INFINITY, f64::min),
        d[0],
        d[1],
        d[2]
    );
    (title, geometry)
}

#[cfg(test)]
mod drawer_tests {
    use super::DrawerRun;
    use vb_app::ease::{LEAVE, SETTLE};
    use vb_app::rhythm::TEMPO;

    #[test]
    fn drawer_opens_fast_and_closes_slow_then_accelerates() {
        let open = DrawerRun {
            from: 0.0,
            opening: true,
            since: None,
            finish: false,
        };
        let close = DrawerRun {
            from: 1.0,
            opening: false,
            ..open
        };
        assert_eq!(open.opacity_at(0.0), 0.0);
        assert!(open.opacity_at(SETTLE.secs() / 4.0) > 0.75);
        assert_eq!(open.opacity_at(SETTLE.secs()), 1.0);
        assert!(!open.done(SETTLE.secs())); // The status dots are still settling.
        assert!(open.done(TEMPO.beat()));
        assert!(close.opacity_at(LEAVE.secs() / 2.0) > 0.8);
        assert_eq!(close.opacity_at(LEAVE.secs()), 0.0);
        assert!(close.done(LEAVE.secs()));
    }

    #[test]
    fn drawer_reverses_from_current_opacity_and_can_be_settled_by_input() {
        let open = DrawerRun {
            from: 0.0,
            opening: true,
            since: None,
            finish: false,
        };
        let partway = open.opacity_at(0.05);
        let mut close = DrawerRun {
            from: partway,
            opening: false,
            ..open
        };
        assert_eq!(close.opacity_at(0.0), partway);
        assert!(!close.done(0.0));
        close.finish = true;
        assert!(close.done(0.0));
    }
}

#[cfg(test)]
mod motion_tests {
    use super::DrawerRun;
    use vb_app::motion::{FILES_CLOSE, FILES_OPEN, jumps, last_change};

    fn run(from: f32, opening: bool) -> DrawerRun {
        DrawerRun {
            from,
            opening,
            since: None,
            finish: false,
        }
    }

    #[test]
    fn the_files_panel_turns_round_without_a_jump() {
        // Opening, reversed at any moment: the closing run starts where
        // the opening one was (rule M6), and neither jumps (M5).
        for k in 1..10 {
            let at = FILES_OPEN.secs() * k as f64 / 20.0;
            let open = run(0.0, true);
            let close = run(open.opacity_at(at), false);
            let both = |t: f64| {
                vec![if t < at {
                    open.opacity_at(t)
                } else {
                    close.opacity_at(t - at)
                }]
            };
            assert!(
                jumps(both, 0.0, at + FILES_CLOSE.secs(), 0.02).is_empty(),
                "reversed at {at}"
            );
        }
    }

    #[test]
    fn the_files_panel_runs_as_long_as_its_cards() {
        let close = run(1.0, false);
        let end = last_change(|t| vec![close.opacity_at(t)], 0.0, 1.0, 1e-6);
        assert!((end - FILES_CLOSE.secs()).abs() <= 1.0 / 60.0, "{end}");
        assert!(run(1.0, false).done(FILES_CLOSE.secs()));
        assert!(!run(0.0, true).done(FILES_OPEN.secs() - 0.01));
        assert_eq!(run(0.0, true).opacity_at(FILES_OPEN.secs()), 1.0);
    }
}
