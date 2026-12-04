//! The same file from every subject, side by side (board Volume3D 03 A + C).
//!
//! A file's ⋯ menu finds the same file in every subject by its BIDS name
//! (the `sub-` entity left out) and lays them out as a grid in the view
//! area. The crosshair is shared in world coordinates (in a template space
//! that is the same anatomy), zoom, window and colour map change together,
//! and in 3D every cell turns with the one camera. ⌘-clicking files in the
//! navigator adds or removes cells. Cells load on workers; closing drops
//! them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use vb_core::IntensitySource;
use vb_mesh::{Camera, SurfaceMesher};
use vb_render::{Image, Plane, View};

use crate::files::{Class, Entry};
use crate::meshes::MeshLayer;
use crate::layout::Rect;
use crate::viewer::Viewer;
use crate::volume3d::{Clip, Draw, Grid};

/// Grid budget of a cell in 3D (voxels): smaller than the main view's.
const CELL_GRID: usize = 1 << 20;

/// Caption band over each cell, logical px.
pub const CAPTION: f64 = 20.0;
/// Space between cells, logical px.
const GAP: f64 = 6.0;

type Loaded = Result<Arc<dyn IntensitySource>, String>;
type LoadedMesh = Result<MeshLayer, String>;

/// A surface or mesh cell's grey (as the 3D cells' iso-surfaces).
const MESH_GREY: [u8; 3] = [200, 200, 196];

/// A new block's number: blocks are told apart by it, not by their
/// file, so one file can be in two blocks (board BrowseKeep 03 A).
pub fn next_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// One cell: a file and what is loaded of it.
pub struct Cell {
    /// The block's own number (BrowseKeep 03 A).
    pub id: u64,
    /// `sub-02`, or the subject and the file for a hand-picked one.
    pub name: String,
    pub path: PathBuf,
    pub source: Option<Arc<dyn IntensitySource>>,
    pub error: Option<String>,
    /// Put in the workspace on purpose (picked, dragged, ⌘-clicked, side
    /// by side). An item only opened is a preview: opening another file
    /// takes its place (board Workspace R2).
    pub kept: bool,
    job: Option<Receiver<Loaded>>,
    /// A surface or a mesh (Interactions Q1, Q6): always drawn in 3D,
    /// with the one camera, whatever the view dots show.
    pub mesh: Option<Arc<MeshLayer>>,
    mesh_job: Option<Receiver<LoadedMesh>>,
    /// 99th percentile of the non-zero values: windows scale by it.
    pub p99: f32,
    grid: Option<Arc<Grid>>,
    grid_job: Option<Receiver<Grid>>,
    iso: Option<(u32, Arc<SurfaceMesher>)>,
    iso_job: Option<(u32, Receiver<SurfaceMesher>)>,
    /// The block's items while another block has the focus (board
    /// FilesOnly R2): its layers, meshes and the layer chosen. The focus
    /// block's are the viewer's own.
    pub layers: Vec<crate::overlays::Layer>,
    pub meshes: Vec<MeshLayer>,
    pub current_layer: usize,
    /// Items the folder remembers for this block, read when it first
    /// takes the focus (R5).
    pub pending: Vec<crate::laid::Item>,
    /// One of the blocks a colleague shares (board ShareJoin 01): not a
    /// file here; its image comes from their device while it is on
    /// screen.
    pub theirs: Option<Theirs>,
    /// A shared block on screen and connected, not the focus: what its
    /// session keeps current (segmentation, the people in its room), for
    /// side by side to draw (ShareJoin J3).
    pub live: Option<Box<Viewer>>,
}

/// A shared block: its name on the sharer's device and its room (empty
/// until the sharer opened it).
#[derive(Debug, Clone, PartialEq)]
pub struct Theirs {
    pub name: String,
    pub room: String,
}

impl Cell {
    /// Start loading `entry` (its first frame; a surface or mesh whole).
    pub fn load(name: String, entry: &Entry) -> Cell {
        if matches!(entry.class, Class::Surface | Class::Mesh) {
            return Cell::load_mesh(name, &entry.path);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let path = entry.path.clone();
        let dicom = entry.dicom.clone();
        std::thread::spawn(move || {
            let v = match &dicom {
                Some(series) => crate::dicom::read(series, |_| {}),
                None => crate::volumes::read_frame(&path, 0),
            };
            let _ = tx.send(v.map(|v| Arc::new(v) as Arc<dyn IntensitySource>));
        });
        Cell {
            id: next_id(),
            name,
            path: entry.path.clone(),
            source: None,
            error: None,
            kept: true,
            job: Some(rx),
            mesh: None,
            mesh_job: None,
            p99: 0.0,
            grid: None,
            grid_job: None,
            iso: None,
            iso_job: None,
            layers: Vec::new(),
            meshes: Vec::new(),
            current_layer: 0,
            pending: Vec::new(),
            theirs: None,
            live: None,
        }
    }

    /// The open image itself (already loaded).
    pub fn open(name: String, path: PathBuf, source: Arc<dyn IntensitySource>) -> Cell {
        Cell {
            id: next_id(),
            name,
            path,
            p99: p99(&*source),
            source: Some(source),
            error: None,
            kept: false,
            job: None,
            mesh: None,
            mesh_job: None,
            grid: None,
            grid_job: None,
            iso: None,
            iso_job: None,
            layers: Vec::new(),
            meshes: Vec::new(),
            current_layer: 0,
            pending: Vec::new(),
            theirs: None,
            live: None,
        }
    }

    /// A block a colleague shares (ShareJoin 01): only its name until it
    /// is looked at. Its path is not a file (`share/<name>`).
    pub fn theirs(name: String, room: String) -> Cell {
        let mut c = Cell::open_empty(PathBuf::from("share").join(&name));
        c.name = name.clone();
        c.kept = true;
        c.theirs = Some(Theirs { name, room });
        c
    }

    fn open_empty(path: PathBuf) -> Cell {
        Cell {
            id: next_id(),
            name: String::new(),
            path,
            p99: 0.0,
            source: None,
            error: None,
            kept: false,
            job: None,
            mesh: None,
            mesh_job: None,
            grid: None,
            grid_job: None,
            iso: None,
            iso_job: None,
            layers: Vec::new(),
            meshes: Vec::new(),
            current_layer: 0,
            pending: Vec::new(),
            theirs: None,
            live: None,
        }
    }

    /// The image came (a shared block, when first looked at).
    pub fn set_source(&mut self, source: Arc<dyn IntensitySource>) {
        self.p99 = p99(&*source);
        self.source = Some(source);
    }

    /// Start loading a surface or mesh. One without coordinates is taken
    /// as millimetres (Interactions Q6).
    pub fn load_mesh(name: String, path: &Path) -> Cell {
        let (tx, rx) = std::sync::mpsc::channel();
        let p = path.to_path_buf();
        std::thread::spawn(move || {
            let m = MeshLayer::open(&p).map(|mut m| {
                if !m.placed() {
                    m.set_align(crate::meshes::Align::File, &vb_core::Affine::IDENTITY);
                }
                m
            });
            let _ = tx.send(m);
        });
        Cell {
            id: next_id(),
            name,
            path: path.to_path_buf(),
            source: None,
            error: None,
            kept: true,
            job: None,
            mesh: None,
            mesh_job: Some(rx),
            p99: 1.0,
            grid: None,
            grid_job: None,
            iso: None,
            iso_job: None,
            layers: Vec::new(),
            meshes: Vec::new(),
            current_layer: 0,
            pending: Vec::new(),
            theirs: None,
            live: None,
        }
    }

    pub fn loading(&self) -> bool {
        self.job.is_some() || self.mesh_job.is_some()
    }

    /// A surface or mesh (loaded or on its way).
    /// Items in the block besides its base (FilesOnly 01 A's "+ n"): the
    /// ones kept while it is not the focus, or still to be read.
    pub fn items(&self) -> usize {
        if self.layers.is_empty() && self.meshes.is_empty() {
            self.pending.len()
        } else {
            self.layers.len() + self.meshes.len()
        }
    }

    pub fn is_mesh(&self) -> bool {
        self.mesh.is_some() || self.mesh_job.is_some()
    }

    fn busy(&self) -> bool {
        self.loading() || self.grid_job.is_some() || self.iso_job.is_some()
    }
}

/// 99th percentile of the non-zero values, from a sparse sample.
fn p99(s: &dyn IntensitySource) -> f32 {
    let d = s.dims().0;
    let n: u64 = d.iter().map(|&x| x as u64).product();
    let stride = (n / 200_000).max(1);
    let mut v: Vec<f32> = (0..n)
        .step_by(stride as usize)
        .map(|i| {
            let x = (i % d[0] as u64) as u32;
            let y = ((i / d[0] as u64) % d[1] as u64) as u32;
            let z = (i / (d[0] as u64 * d[1] as u64)) as u32;
            s.value([x, y, z])
        })
        .filter(|x| x.is_finite() && *x != 0.0)
        .map(f32::abs)
        .collect();
    if v.is_empty() {
        return 1.0;
    }
    let k = (v.len() * 99 / 100).min(v.len() - 1);
    v.select_nth_unstable_by(k, f32::total_cmp).1.max(1e-6)
}

/// The workspace (board Workspace 01 A): every item kept at hand, and
/// the few of them side by side on screen.
pub struct Subjects {
    /// Everything in the workspace, in the order it came.
    pub cells: Vec<Cell>,
    /// The blocks side by side (their ids), in the order of their cells on
    /// screen. Fewer than two: the open image alone.
    pub side: Vec<u64>,
    /// The last group that was side by side: ⌘-clicking one of it while
    /// one item is shown alone brings the whole group back.
    pub last: Vec<u64>,
    /// The block the open document is (its id); None while the browse
    /// slot is (board BrowseKeep 01 A).
    pub at: Option<u64>,
    /// The browse slot while a block has the focus: what it was looking
    /// at and what was laid on it.
    pub browse: Stash,
    /// Shown in the view area (else only kept for the layout bar's
    /// SUBJECTS glyph).
    pub shown: bool,
    /// The cell drawn large (a click on its name).
    pub focus: Option<usize>,
    /// The open file (its name is drawn brighter).
    pub open: PathBuf,
    /// The open image's 99th percentile: the others' windows scale to it.
    base_p99: f32,
    /// A statistic map: every cell takes the same window (no scaling).
    pub statistic: bool,
    /// Device px per logical px, from the last layout.
    scale: std::cell::Cell<f64>,
}

impl Subjects {
    /// `base` is the image whose window the cells follow.
    pub fn new(cells: Vec<Cell>, open: PathBuf, base: &dyn IntensitySource) -> Subjects {
        let name = open
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        let side = cells.iter().map(|c| c.id).collect();
        let at = cells.iter().find(|c| c.path == open).map(|c| c.id);
        Subjects {
            cells,
            side,
            last: Vec::new(),
            at,
            browse: Stash::default(),
            shown: true,
            focus: None,
            statistic: crate::laid::is_statistic(&name),
            open,
            base_p99: p99(base),
            scale: std::cell::Cell::new(1.0),
        }
    }

    /// Something is still loading or being built.
    pub fn busy(&self) -> bool {
        self.cells.iter().any(Cell::busy)
    }

    /// Add `entry` as a cell, or take it away when it is there (⌘-click).
    /// Returns whether it is now in.
    pub fn toggle(&mut self, name: String, entry: &Entry) -> bool {
        if let Some(i) = self.index(&entry.path) {
            self.remove(i);
            return false;
        }
        self.cells.push(Cell::load(name, entry));
        true
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.cells.len() {
            let gone = self.cells.remove(i).id;
            self.side.retain(|p| *p != gone);
            self.last.retain(|p| *p != gone);
            if self.at == Some(gone) {
                self.at = None;
            }
            if self.side.len() < 2 {
                self.side.clear();
            }
        }
        self.focus = match self.focus {
            Some(f) if f == i => None,
            Some(f) if f > i => Some(f - 1),
            f => f,
        };
    }

    pub(crate) fn set_scale(&self, scale: f64) {
        self.scale.set(scale);
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.cells.iter().any(|c| c.path == path)
    }

    /// The first block whose base is `path`.
    pub fn index(&self, path: &Path) -> Option<usize> {
        self.cells.iter().position(|c| c.path == path)
    }

    /// The block numbered `id`.
    pub fn by_id(&self, id: u64) -> Option<usize> {
        self.cells.iter().position(|c| c.id == id)
    }

    /// The block that has the focus (the open document), if a block has.
    pub fn current(&self) -> Option<usize> {
        self.at.and_then(|id| self.by_id(id))
    }

    /// The cells side by side, in screen order; empty when one item is
    /// shown alone.
    pub fn on_screen(&self) -> Vec<usize> {
        let v: Vec<usize> = self.side.iter().filter_map(|&id| self.by_id(id)).collect();
        if v.len() < 2 { Vec::new() } else { v }
    }

    /// Show the blocks `ids` side by side (fewer than two: none). The
    /// group shown before is remembered.
    pub fn set_side(&mut self, ids: Vec<u64>) {
        if self.side.len() >= 2 {
            self.last = std::mem::take(&mut self.side);
        }
        let mut v: Vec<u64> = Vec::new();
        for p in ids {
            if self.by_id(p).is_some() && !v.contains(&p) {
                v.push(p);
            }
        }
        self.side = if v.len() < 2 { Vec::new() } else { v };
        self.focus = None;
    }
}

/// The browse slot's file and what was laid on it, kept while a block
/// has the focus (board BrowseKeep 01 A). No file: the slot is IDLE.
#[derive(Default)]
pub struct Stash {
    pub path: Option<PathBuf>,
    pub layers: Vec<crate::overlays::Layer>,
    pub meshes: Vec<MeshLayer>,
    pub current_layer: usize,
}

/// The key that makes two subjects' files the same file: the path below
/// the folder with every `sub-<label>` written as `sub-*`.
fn same_key(e: &Entry) -> Option<String> {
    if e.subject.is_empty() {
        return None;
    }
    let rel = e.rel.to_string_lossy();
    Some(rel.replace(&format!("sub-{}", e.subject), "sub-*"))
}

/// Entries that are `images[i]` in each subject (itself included), in
/// the workspace's order.
pub fn same_file(images: &[Entry], i: usize) -> Vec<usize> {
    let Some(k) = images.get(i).and_then(same_key) else {
        return vec![i];
    };
    images
        .iter()
        .enumerate()
        .filter(|(_, e)| same_key(e).as_deref() == Some(k.as_str()))
        .map(|(j, _)| j)
        .collect()
}

/// Cells laid out in `r` (device px): per cell its image rect and its
/// caption band. With a focus, that cell takes the left three fifths and
/// the others share the rest.
pub fn tiles(n: usize, focus: Option<usize>, r: Rect, scale: f64) -> Vec<(Rect, Rect)> {
    let cap = (CAPTION * scale).round();
    let gap = (GAP * scale).round();
    let mut out = vec![(Rect::default(), Rect::default()); n];
    if n == 0 || r.w == 0 || r.h == 0 {
        return out;
    }
    let cell = |x: f64, y: f64, w: f64, h: f64| -> (Rect, Rect) {
        let (w, h) = (w.max(0.0), h.max(0.0));
        let band = rect_f(x, y, x + w, y + cap.min(h));
        let img = rect_f(x, y + cap.min(h), x + w, y + h);
        (img, band)
    };
    // The most even grid for `k` cells in a box: the largest image side.
    let grid = |k: usize, x0: f64, y0: f64, w: f64, h: f64| -> Vec<(Rect, Rect)> {
        let mut best = (1usize, f64::MIN);
        for cols in 1..=k {
            let rows = k.div_ceil(cols);
            let cw = (w - gap * (cols - 1) as f64) / cols as f64;
            let ch = (h - gap * (rows - 1) as f64) / rows as f64 - cap;
            let side = cw.min(ch);
            if side > best.1 {
                best = (cols, side);
            }
        }
        let cols = best.0;
        let rows = k.div_ceil(cols);
        let cw = ((w - gap * (cols - 1) as f64) / cols as f64).floor();
        let ch = ((h - gap * (rows - 1) as f64) / rows as f64).floor();
        (0..k)
            .map(|i| {
                let (c, row) = ((i % cols) as f64, (i / cols) as f64);
                cell(x0 + c * (cw + gap), y0 + row * (ch + gap), cw, ch)
            })
            .collect()
    };
    let (x, y, w, h) = (r.x as f64, r.y as f64, r.w as f64, r.h as f64);
    match focus.filter(|&f| f < n && n > 1) {
        Some(f) => {
            let big = ((w - gap) * 0.6).floor();
            out[f] = cell(x, y, big, h);
            let rest = grid(n - 1, x + big + gap, y, w - big - gap, h);
            for (k, i) in (0..n).filter(|&i| i != f).enumerate() {
                out[i] = rest[k];
            }
        }
        None => out = grid(n, x, y, w, h),
    }
    out
}

impl Viewer {
    /// The subjects shown side by side, if they are.
    pub fn subjects_shown(&self) -> Option<&Subjects> {
        self.subjects
            .as_ref()
            .filter(|s| s.shown && s.at.is_some() && !s.on_screen().is_empty())
    }

    /// Per cell: its index, image rect and caption band in pane `r`.
    pub fn subject_tiles(&self, r: Rect, scale: f64) -> Vec<(usize, Rect, Rect)> {
        let Some(s) = self.subjects_shown() else {
            return Vec::new();
        };
        s.scale.set(scale);
        let on = s.on_screen();
        tiles(on.len(), s.focus, r, scale)
            .into_iter()
            .zip(on)
            .map(|((img, band), i)| (i, img, band))
            .collect()
    }

    /// The window for a cell: the same for statistic maps, else scaled by
    /// the cell's brightness against the open file's.
    fn cell_window(&self, s: &Subjects, c: &Cell) -> (f32, f32) {
        if s.statistic {
            return self.window;
        }
        let k = c.p99 / s.base_p99.max(1e-6);
        (self.window.0 * k, self.window.1 * k)
    }

    /// The slice pane drawn as the grid of subjects.
    pub(crate) fn compose_subjects(&self, s: &Subjects, plane: Plane, r: Rect) -> Image {
        let mut out = Image {
            width: r.w,
            height: r.h,
            rgba: crate::BACKGROUND.repeat((r.w * r.h) as usize),
        };
        let empty = vb_render::Palette::default();
        let on = s.on_screen();
        for ((img_r, _), i) in tiles(on.len(), s.focus, r, s.scale.get())
            .into_iter()
            .zip(on)
        {
            let c = &s.cells[i];
            if img_r.w == 0 || img_r.h == 0 {
                continue;
            }
            // A surface stays 3D whatever the views show (Q1).
            if let Some(m) = &c.mesh {
                let bg = [crate::BACKGROUND[0], crate::BACKGROUND[1], crate::BACKGROUND[2]];
                blit(&mut out, r, img_r, &mesh_image(m, &self.surface.camera, img_r, bg));
                continue;
            }
            let Some(src) = &c.source else {
                continue;
            };
            let mut view: View = self.view(plane, img_r);
            view.window = self.cell_window(s, c);
            // A colleague's block shows their segmentation and crosshair
            // (ShareJoin J3): its own session's, or the open one's.
            let live: Option<&Viewer> = match &c.live {
                Some(v) => Some(v),
                None if c.theirs.is_some() && s.at == Some(c.id) => Some(self),
                None => None,
            };
            let img = match live.filter(|v| v.seg.labels.dims() == src.dims()) {
                Some(v) => {
                    let mut img = vb_render::render_cpu_palette(
                        &**src,
                        Some(&v.seg.labels),
                        &view,
                        &v.palette,
                    );
                    v.draw_peer_cursors(plane, &view, &mut img);
                    img
                }
                None => {
                    view.label_opacity = 0.0;
                    vb_render::render_cpu_palette(&**src, None, &view, &empty)
                }
            };
            blit(&mut out, r, img_r, &img);
        }
        out
    }

    /// World point under device pixel (`x`, `y`) in the grid.
    pub(crate) fn subjects_world_at(
        &self,
        plane: Plane,
        r: Rect,
        x: f64,
        y: f64,
    ) -> Option<[f64; 3]> {
        let s = self.subjects_shown()?;
        let on = s.on_screen();
        let ((img_r, _), i) = tiles(on.len(), s.focus, r, s.scale.get())
            .into_iter()
            .zip(on)
            .find(|((t, _), _)| t.contains(x, y))?;
        // A surface's cell has no slice under the pointer.
        if s.cells[i].is_mesh() {
            return None;
        }
        let view = self.view(plane, img_r);
        Some(view.pixel_to_world((x - img_r.x as f64).floor(), (y - img_r.y as f64).floor()))
    }

    /// Collect loads and start what the 3D cells need. Returns whether
    /// something arrived.
    pub(crate) fn update_subjects(&mut self, three_d: bool) -> bool {
        let draw = match self.draw_3d() {
            Draw::Seg => Draw::Surface,
            d => d,
        };
        let ratio = match (self.level_3d(), self.grid_3d()) {
            (Some(l), Some(g)) if g.auto_level.abs() > 1e-9 => l / g.auto_level,
            _ => 1.0,
        };
        let Some(s) = &mut self.subjects else {
            return false;
        };
        let mut changed = false;
        let on = s.on_screen();
        for (k, c) in s.cells.iter_mut().enumerate() {
            if let Some(rx) = &c.mesh_job {
                match rx.try_recv() {
                    Ok(Ok(m)) => {
                        c.mesh = Some(Arc::new(m));
                        c.mesh_job = None;
                        changed = true;
                    }
                    Ok(Err(e)) => {
                        c.error = Some(e);
                        c.mesh_job = None;
                        changed = true;
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => c.mesh_job = None,
                }
                continue;
            }
            if let Some(rx) = &c.job {
                match rx.try_recv() {
                    Ok(Ok(src)) => {
                        c.p99 = p99(&*src);
                        c.source = Some(src);
                        c.job = None;
                        changed = true;
                    }
                    Ok(Err(e)) => {
                        c.error = Some(e);
                        c.job = None;
                        changed = true;
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => c.job = None,
                }
            }
            if !s.shown || !three_d || !on.contains(&k) {
                continue;
            }
            let Some(src) = c.source.clone() else {
                continue;
            };
            if let Some(rx) = &c.grid_job {
                match rx.try_recv() {
                    Ok(g) => {
                        c.grid = Some(Arc::new(g));
                        c.grid_job = None;
                        changed = true;
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => c.grid_job = None,
                }
            }
            if c.grid.is_none() && c.grid_job.is_none() {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(Grid::sample(&*src, CELL_GRID));
                });
                c.grid_job = Some(rx);
            }
            if draw != Draw::Surface {
                continue;
            }
            let Some(g) = c.grid.clone() else {
                continue;
            };
            if let Some((l, rx)) = &c.iso_job {
                match rx.try_recv() {
                    Ok(m) => {
                        c.iso = Some((*l, Arc::new(m)));
                        c.iso_job = None;
                        changed = true;
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => c.iso_job = None,
                }
            }
            let level = g.auto_level * ratio;
            let bits = level.to_bits();
            if c.iso.as_ref().is_none_or(|(l, _)| *l != bits) && c.iso_job.is_none() {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(crate::volume3d::iso_surface(&g, level));
                });
                c.iso_job = Some((bits, rx));
            }
        }
        changed
    }

    /// Block until every cell is loaded and built (tests, gallery).
    pub fn wait_subjects(&mut self, three_d: bool) {
        for _ in 0..2000 {
            self.update_subjects(three_d);
            if !self.subjects.as_ref().is_some_and(Subjects::busy) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The 3D pane drawn as the grid of subjects: one camera.
    pub(crate) fn subjects_3d(&self, s: &Subjects, r: Rect, background: [u8; 3]) -> Image {
        let mut out = Image {
            width: r.w,
            height: r.h,
            rgba: background
                .iter()
                .copied()
                .chain([255])
                .cycle()
                .take(4 * (r.w * r.h) as usize)
                .collect(),
        };
        let draw = match self.draw_3d() {
            Draw::Seg => Draw::Surface,
            d => d,
        };
        let camera: Camera = self.surface.camera;
        let on = s.on_screen();
        for ((img_r, _), i) in tiles(on.len(), s.focus, r, s.scale.get())
            .into_iter()
            .zip(on)
        {
            let c = &s.cells[i];
            if img_r.w == 0 || img_r.h == 0 {
                continue;
            }
            if let Some(m) = &c.mesh {
                blit(&mut out, r, img_r, &mesh_image(m, &camera, img_r, background));
                continue;
            }
            let Some(g) = &c.grid else {
                continue;
            };
            let cut = self.cut_3d();
            let clip = Clip::new(cut, self.cursor, &camera, 2).with_normal(self.knife());
            let cutaway = clip.cutaway();
            let frame = match draw {
                Draw::Surface => match &c.iso {
                    Some((_, m)) => vb_mesh::draw(
                        m.chunks(),
                        &camera,
                        img_r.w,
                        img_r.h,
                        background,
                        |_, _, _| [200, 200, 196],
                        cutaway.as_ref(),
                        vb_mesh::Look::PLAIN,
                    ),
                    None => continue,
                },
                _ => crate::volume3d::raymarch(
                    g,
                    None,
                    &camera,
                    img_r.w,
                    img_r.h,
                    draw,
                    self.cell_window(s, c),
                    crate::volume3d::glass_ramp(g.auto_level),
                    &clip,
                    background,
                ),
            };
            let img = Image {
                width: frame.width,
                height: frame.height,
                rgba: frame.rgba,
            };
            blit(&mut out, r, img_r, &img);
        }
        out
    }
}

/// A surface or mesh drawn with `camera` for a cell of `r`.
fn mesh_image(m: &MeshLayer, camera: &Camera, r: Rect, background: [u8; 3]) -> Image {
    let f = vb_mesh::draw(
        std::iter::once(&m.chunk),
        camera,
        r.w,
        r.h,
        background,
        |_, _, _| MESH_GREY,
        None,
        vb_mesh::Look::PLAIN,
    );
    Image {
        width: f.width,
        height: f.height,
        rgba: f.rgba,
    }
}

/// Device rect from corners, rounded.
fn rect_f(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
    let (x0, y0) = (x0.round().max(0.0), y0.round().max(0.0));
    Rect {
        x: x0 as u32,
        y: y0 as u32,
        w: (x1.round() - x0).max(0.0) as u32,
        h: (y1.round() - y0).max(0.0) as u32,
    }
}

/// Copy `img` (drawn for `tile`) into `out` (drawn for `r`).
fn blit(out: &mut Image, r: Rect, tile: Rect, img: &Image) {
    let (ox, oy) = (tile.x.saturating_sub(r.x), tile.y.saturating_sub(r.y));
    if ox >= r.w || oy >= r.h {
        return;
    }
    for y in 0..img.height.min(r.h - oy) {
        let src = (4 * y * img.width) as usize;
        let dst = (4 * ((oy + y) * r.w + ox)) as usize;
        let n = 4 * img.width.min(r.w - ox) as usize;
        out.rgba[dst..dst + n].copy_from_slice(&img.rgba[src..src + n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_fill_the_pane_without_overlap() {
        let r = Rect {
            x: 10,
            y: 20,
            w: 900,
            h: 600,
        };
        for n in 1..=9 {
            for focus in [None, Some(0), Some(n - 1)] {
                let t = tiles(n, focus, r, 2.0);
                assert_eq!(t.len(), n);
                for (i, (a, band)) in t.iter().enumerate() {
                    assert!(a.w > 40 && a.h > 40, "{n} {focus:?} {a:?}");
                    assert!(a.x >= r.x && a.x + a.w <= r.x + r.w && a.y + a.h <= r.y + r.h);
                    assert_eq!(
                        (band.y + band.h, band.x),
                        (a.y, a.x),
                        "caption over its image"
                    );
                    for (b, _) in &t[i + 1..] {
                        let apart = a.x + a.w <= b.x
                            || b.x + b.w <= a.x
                            || a.y + a.h <= b.y
                            || b.y + b.h <= a.y;
                        assert!(apart, "{n} {focus:?}: {a:?} {b:?}");
                    }
                }
                if let (Some(f), true) = (focus, n > 1) {
                    let big = t[f].0;
                    assert!(t.iter().all(|(a, _)| a.w <= big.w), "the focus is largest");
                }
            }
        }
        // Six cells in a wide pane: three by two.
        let t = tiles(
            6,
            None,
            Rect {
                x: 0,
                y: 0,
                w: 1200,
                h: 600,
            },
            1.0,
        );
        assert_eq!(t[3].0.x, t[0].0.x);
        assert!(t[1].0.x > t[0].0.x && t[3].0.y > t[0].0.y);
    }

    fn entry(rel: &str, subject: &str) -> Entry {
        let rel = PathBuf::from(rel);
        let name = crate::files::Name::parse(&rel.file_name().unwrap().to_string_lossy()).unwrap();
        Entry {
            path: Path::new("/data").join(&rel),
            rel,
            name,
            subject: subject.into(),
            session: String::new(),
            group: "anat".into(),
            bytes: 0,
            dicom: None,
            segmentations: Vec::new(),
            source: crate::files::Source::Raw,
            class: crate::files::Class::Volume,
            unreadable: None,
        }
    }

    #[test]
    fn the_workspace_keeps_items_at_hand_and_a_few_side_by_side() {
        let v = crate::viewer::tests::viewer();
        let img = v.image.clone();
        let p = |k: usize| PathBuf::from(format!("/d/{k}"));
        let cells = (0..4)
            .map(|k| Cell::open(format!("{k}"), p(k), img.clone()))
            .collect();
        let mut s = Subjects::new(cells, p(0), &*img);
        assert_eq!(s.on_screen(), [0, 1, 2, 3]);
        // Two side by side, in the order asked; the four before are kept.
        let id = |k: usize| s.cells[k].id;
        let (i0, i1, i2, i3) = (id(0), id(1), id(2), id(3));
        s.set_side(vec![i2, i0, i2]);
        assert_eq!(s.on_screen(), [2, 0]);
        assert_eq!(s.last.len(), 4);
        // One is no side by side; the pair is remembered.
        s.set_side(vec![i1]);
        assert!(s.on_screen().is_empty());
        assert_eq!(s.last, [i2, i0]);
        // Taking one out of the workspace closes up the screen.
        s.set_side(vec![i1, i2, i3]);
        s.remove(2);
        assert_eq!(s.on_screen(), [1, 2]);
        s.remove(1);
        assert!(s.on_screen().is_empty() && s.side.is_empty());
    }

    #[test]
    fn one_file_can_be_the_base_of_two_blocks() {
        let v = crate::viewer::tests::viewer();
        let img = v.image.clone();
        let p = PathBuf::from("/d/t1");
        let a = Cell::open("t1".into(), p.clone(), img.clone());
        let b = Cell::open("t1".into(), p.clone(), img.clone());
        let (ia, ib) = (a.id, b.id);
        assert_ne!(ia, ib);
        let mut s = Subjects::new(vec![a, b], p.clone(), &*img);
        // Side by side, both are there although they share the file.
        assert_eq!(s.on_screen(), [0, 1]);
        s.at = Some(ib);
        assert_eq!(s.current(), Some(1));
        s.remove(1);
        assert_eq!(s.at, None);
        assert_eq!(s.index(&p), Some(0));
    }

    #[test]
    fn a_cell_that_arrives_after_the_slices_asks_for_them_again() {
        // Issue #39: cells loaded after the first draw stayed blank until
        // the plane changed.
        let mut v = crate::viewer::tests::viewer();
        let img = v.image.clone();
        let p = PathBuf::from("/d/open");
        let open = Cell::open("open".into(), p.clone(), img.clone());
        let late = Cell::load("late".into(), &entry("sub-09/anat/missing_T1w.nii.gz", "09"));
        v.subjects = Some(Subjects::new(vec![open, late], p, &*img));
        let mut arrived = false;
        for _ in 0..2000 {
            v.update_surface();
            if std::mem::take(&mut v.subjects_arrived) {
                arrived = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(arrived);
        let s = v.subjects.as_ref().unwrap();
        assert!(!s.cells[1].loading());
        assert!(s.cells[1].error.is_some());
    }

    #[test]
    fn the_same_file_is_found_in_every_subject() {
        let images = vec![
            entry("sub-01/anat/sub-01_T1w.nii.gz", "01"),
            entry("sub-01/anat/sub-01_T2w.nii.gz", "01"),
            entry("sub-02/anat/sub-02_T1w.nii.gz", "02"),
            entry("sub-03/anat/sub-03_acq-lo_T1w.nii.gz", "03"),
            entry("sub-04/anat/sub-04_T1w.nii.gz", "04"),
            entry("derivatives/x/sub-02/anat/sub-02_T1w.nii.gz", "02"),
            entry("loose.nii.gz", ""),
        ];
        assert_eq!(same_file(&images, 2), vec![0, 2, 4]);
        assert_eq!(same_file(&images, 1), vec![1]);
        assert_eq!(same_file(&images, 5), vec![5]);
        assert_eq!(same_file(&images, 6), vec![6]);
    }

    #[test]
    fn cells_share_the_crosshair_the_window_and_the_camera() {
        let mut v = crate::viewer::tests::viewer();
        let img = v.image.clone();
        let cells = (0..4)
            .map(|k| {
                Cell::open(
                    format!("sub-0{k}"),
                    PathBuf::from(format!("/d/{k}")),
                    img.clone(),
                )
            })
            .collect();
        v.subjects = Some(Subjects::new(cells, PathBuf::from("/d/0"), &*img));
        let l = crate::layout::Layout::new(1200, 900)
            .arranged(crate::Arrangement::Single, Plane::Axial);
        let panes = v.compose_panes(&l, |_| unreachable!("cells render on the CPU"));
        let (_, r, pane) = panes.iter().find(|(p, _, _)| *p == Plane::Axial).unwrap();
        let t = v.subject_tiles(*r, l.scale);
        assert_eq!(t.len(), 4);
        // Every cell is drawn.
        for (_, img_r, _) in &t {
            let (cx, cy) = (img_r.x + img_r.w / 2 - r.x, img_r.y + img_r.h / 2 - r.y);
            let k = (4 * (cy * pane.width + cx)) as usize;
            assert_ne!(pane.rgba[k..k + 3], crate::BACKGROUND[..3], "{img_r:?}");
        }
        // The same spot in two cells is the same world point.
        let (a, b) = (t[0].1, t[3].1);
        let wa = v
            .world_at(&l, a.x as f64 + 30.0, a.y as f64 + 40.0)
            .unwrap()
            .1;
        let wb = v
            .world_at(&l, b.x as f64 + 30.0, b.y as f64 + 40.0)
            .unwrap()
            .1;
        assert!((0..3).all(|k| (wa[k] - wb[k]).abs() < 1e-6));
        // Captions hold no image.
        let band = t[1].2;
        assert!(
            v.world_at(&l, band.x as f64 + 5.0, band.y as f64 + 2.0)
                .is_none()
        );
        // 3D: every cell, one camera.
        v.wait_subjects(true);
        let three = crate::layout::Layout::new(1200, 900)
            .arranged(crate::Arrangement::Single, crate::MainView::Surface);
        let img = v.surface_image(three.surface).unwrap();
        let t = v.subject_tiles(three.surface, three.scale);
        for (_, img_r, _) in &t {
            let lit = (img_r.y..img_r.y + img_r.h)
                .flat_map(|y| (img_r.x..img_r.x + img_r.w).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    let k =
                        (4 * ((y - three.surface.y) * img.width + x - three.surface.x)) as usize;
                    img.rgba[k..k + 3] != crate::surface::SURFACE_BACKGROUND
                })
                .count();
            assert!(lit > (img_r.w * img_r.h / 10) as usize, "{img_r:?}: {lit}");
        }
        // Hidden: the views are themselves again.
        v.subjects.as_mut().unwrap().shown = false;
        assert!(v.subject_tiles(*r, 1.0).is_empty());
    }
}
