//! The 3D QC view: the segmentation's surface, kept up to date brick by
//! brick as people edit (including a stroke in progress), rendered on the
//! CPU. Drag to rotate, wheel to zoom, click to put the crosshair on the
//! surface point under the pointer.

use std::cell::RefCell;
use std::collections::BTreeSet;

use vb_core::{BrickCoord, Dims};
use vb_mesh::{Camera, Frame, LabelSet, LabelSnapshot, SurfaceMesher};
use vb_render::Image;

use crate::edit::Overlay;
use crate::layout::{Layout, Rect};
use crate::viewer::Viewer;

/// Volumes larger than this (voxels) mesh at half resolution by default
/// and build their first surface in the background.
pub const LARGE_VOLUME: u64 = 8 << 20;

/// Background of the 3D pane.
pub const SURFACE_BACKGROUND: [u8; 3] = [2, 2, 2];
const CROSSHAIR: [u8; 3] = [200, 16, 46];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Key {
    generation: u64,
    /// Colouring mode and the thickness field's version.
    coloring: (crate::qc::Coloring, u64),
    camera: [f64; 6],
    size: (u32, u32),
    cursor: [f64; 3],
    /// Draw mode, cut, level, layer (board Volume3D).
    vol: [u64; 6],
    /// Turning: the picture and its depth only (`Look::picture_only`);
    /// the frame after the turn has everything again.
    picture_only: bool,
    /// What the meshes' colours come from (`MeshLayer::colour_sig`): a
    /// curvature or statistic loaded after the mesh draws it at once.
    meshes_sig: u64,
}

/// Everything the picture depends on but the camera and size.
pub(crate) type FsColorState = (u64, (crate::qc::Coloring, u64), [f64; 3], [u64; 6], u64);
/// Per drawn mesh, its FreeSurfer colours (None: not FreeSurfer).
pub(crate) type FsColors = Vec<Option<Vec<[u8; 3]>>>;

/// What per-vertex colours depend on.
/// (mesh generation, colouring, thickness field version, palette version).
pub(crate) type ColorKey = (u64, crate::qc::Coloring, u64, u64);
/// Per chunk (in `chunks()` order), per vertex.
pub(crate) type VertexColorCache = Vec<Vec<[u8; 3]>>;

/// (start, last position, moved beyond the click threshold).
type Drag = ((f64, f64), (f64, f64), bool);

pub struct Surface {
    pub shown: bool,
    pub camera: Camera,
    home: Camera,
    mesher: SurfaceMesher,
    built: bool,
    /// Full builds run on a worker thread for large volumes.
    pub(crate) background: bool,
    building: Option<std::sync::mpsc::Receiver<SurfaceMesher>>,
    /// The level the next build meshes at (DETAIL changed).
    next_level: Option<u32>,
    /// The level the build running now meshes at, when it changes it.
    building_level: Option<u32>,
    /// Label bricks changed since the mesh was last updated.
    pending: BTreeSet<BrickCoord>,
    /// Pointer press in the pane.
    pub(crate) drag: Option<Drag>,
    /// The pane's rect at that press.
    drag_rect: Rect,
    /// Pointer movement (px) of the last orbit step (tests check that the
    /// view turns in proportion).
    pub(crate) last_delta: (f64, f64),
    /// Last render, for picking and to skip identical redraws.
    pub(crate) last: RefCell<Option<(Key, Frame)>>,
    /// What the surface colour shows.
    pub(crate) coloring: crate::qc::Coloring,
    /// Cortical thickness, kept up to date while thickness colouring is on.
    pub(crate) field: Option<vb_layers::LayerField>,
    pub(crate) field_pending: BTreeSet<BrickCoord>,
    pub(crate) field_gen: u64,
    /// First thickness computation running on a worker (large volumes).
    pub(crate) field_building: Option<std::sync::mpsc::Receiver<vb_layers::LayerField>>,
    /// Per-vertex colours for (mesh generation, colouring, field version),
    /// reused while only the camera moves.
    pub(crate) colors: RefCell<Option<(ColorKey, VertexColorCache)>>,
    /// The FreeSurfer surfaces' colours and their version, kept while only
    /// the camera moves (the frame's key without camera and size).
    pub(crate) fs_colors: RefCell<Option<(FsColorState, u64, std::sync::Arc<FsColors>)>>,
    /// Last topology check and the mesh generation it saw.
    pub(crate) topology: Option<(u64, vb_mesh::Topology)>,
    pub(crate) issue_focus: Option<usize>,
    /// The last full-resolution frame was too slow for a smooth turn:
    /// render at half resolution while dragging (sharp again on release).
    slow: std::cell::Cell<bool>,
    /// Labels hidden in the label table, left out of the surface.
    hidden: Vec<u16>,
    /// Labels hidden in the 3D view only (this window's own choice; not
    /// shared, the slices still show them).
    hidden_3d: Vec<u16>,
    /// The press in the pane held ⌥: a click peels the surface under it.
    drag_alt: bool,
    /// What else 3D draws, and the cut (board Volume3D).
    pub(crate) vol: crate::view3d::Vol3d,
    /// Light, knife, opacity, the camera's glide (board Solo3D).
    pub(crate) solo: crate::solo3d::Solo,
    /// The SURFACE strip's shapes (board I3DFlatmap).
    pub(crate) morph: RefCell<crate::morph::Cache>,
}

/// Zoom steps of the 3D view (× its home size).
pub const SURFACE_ZOOM_STEPS: [f64; 9] = [0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0];

/// A full frame slower than this (ms) turns on half resolution while
/// dragging.
const SMOOTH_MS: f64 = 14.0;

impl Surface {
    pub(crate) fn new(dims: Dims, affine: vb_core::Affine, center: [f64; 3], extent: f64) -> Self {
        let home = Camera {
            target: center,
            yaw: 2.3,
            pitch: 0.45,
            radius: extent * 0.5,
        };
        let large = dims.0.iter().map(|&d| d as u64).product::<u64>() > LARGE_VOLUME;
        let mut mesher = SurfaceMesher::new(dims, affine, LabelSet::NonZero);
        if large {
            mesher.set_level(1);
        }
        Self {
            shown: true,
            camera: home,
            home,
            mesher,
            built: false,
            background: large,
            building: None,
            next_level: None,
            building_level: None,
            pending: BTreeSet::new(),
            drag: None,
            drag_rect: Rect::default(),
            last_delta: (0.0, 0.0),
            last: RefCell::new(None),
            coloring: crate::qc::Coloring::Labels,
            field: None,
            field_pending: BTreeSet::new(),
            field_gen: 0,
            field_building: None,
            colors: RefCell::new(None),
            fs_colors: RefCell::new(None),
            topology: None,
            issue_focus: None,
            slow: std::cell::Cell::new(false),
            hidden: Vec::new(),
            hidden_3d: Vec::new(),
            drag_alt: false,
            vol: Default::default(),
            solo: Default::default(),
            morph: RefCell::new(Default::default()),
        }
    }

    pub fn triangle_count(&self) -> usize {
        self.mesher.triangle_count()
    }

    /// A full build is running in the background.
    pub fn building(&self) -> bool {
        self.building.is_some() || self.vol.building()
    }

    /// Whether the surface is meshed (or being meshed) at full resolution.
    pub fn full_detail(&self) -> bool {
        self.next_level.or(self.building_level).unwrap_or(self.mesher.level()) == 0
    }

    /// Switch between full and half resolution. Built on a worker; the
    /// surface there now stays until the new one is done (board Detail3D
    /// 03 A).
    pub fn set_full_detail(&mut self, full: bool) {
        if self.full_detail() != full {
            let level = if full { 0 } else { 1 };
            // Back to the level drawn: the build of the other is dropped
            // (and the drawn one brought up to date).
            self.next_level = (self.mesher.level() != level).then_some(level);
            self.built = false;
            self.building = None;
            self.building_level = None;
        }
    }

    /// Drop the build running (a level it was changing to is kept for
    /// the next).
    fn drop_build(&mut self) {
        self.building = None;
        self.next_level = self.next_level.or(self.building_level.take());
    }

    /// The segmentation's surface is being built on a worker.
    pub fn seg_building(&self) -> bool {
        self.building.is_some()
    }

    /// Build full surfaces on a worker thread (default for large volumes).
    pub fn set_background(&mut self, on: bool) {
        self.background = on;
    }

    pub fn reset_camera(&mut self) {
        self.camera = self.home;
    }

    /// The label data changed wholesale: mesh it again from scratch.
    pub fn rebuild(&mut self) {
        self.built = false;
        self.drop_build();
    }

    /// Which labels the surface encloses.
    pub fn set_labels(&mut self, set: LabelSet) {
        if self.mesher.set != set {
            self.mesher.set = set;
            self.built = false;
            self.drop_build();
        }
    }

    pub fn label_set(&self) -> &LabelSet {
        &self.mesher.set
    }

    /// Every label not hidden (in the label table or in 3D).
    fn all_shown(&self) -> LabelSet {
        let mut out: Vec<u16> = self.hidden.iter().chain(&self.hidden_3d).copied().collect();
        out.sort_unstable();
        out.dedup();
        if out.is_empty() {
            LabelSet::NonZero
        } else {
            LabelSet::Except(out)
        }
    }

    fn is_hidden(&self, l: u16) -> bool {
        self.hidden.contains(&l) || self.hidden_3d.contains(&l)
    }

    /// Show or hide label `l` in the 3D view only.
    pub fn toggle_3d(&mut self, l: u16) {
        match self.hidden_3d.iter().position(|&h| h == l) {
            Some(i) => {
                self.hidden_3d.remove(i);
            }
            None => self.hidden_3d.push(l),
        }
        self.hidden_3d.sort_unstable();
        self.refresh_set();
    }

    /// Whether label `l` is hidden in the 3D view only.
    pub fn hidden_in_3d(&self, l: u16) -> bool {
        self.hidden_3d.contains(&l)
    }

    /// Labels hidden in the 3D view only.
    pub fn hidden_3d(&self) -> &[u16] {
        &self.hidden_3d
    }

    /// Bring back every label hidden in the 3D view only.
    pub fn show_all_3d(&mut self) {
        if !self.hidden_3d.is_empty() {
            self.hidden_3d.clear();
            self.refresh_set();
        }
    }

    /// Every shown label again, out of one-label-alone too (`3d labels all`).
    pub fn all_labels_3d(&mut self) {
        self.hidden_3d.clear();
        let all = self.all_shown();
        self.set_labels(all);
    }

    /// The set after a change of what is hidden: all shown labels, or the
    /// one label being looked at alone (back to all when it is hidden).
    fn refresh_set(&mut self) {
        let next = match &self.mesher.set {
            LabelSet::Only(v) if !v.iter().all(|&l| self.is_hidden(l)) => LabelSet::Only(v.clone()),
            _ => self.all_shown(),
        };
        self.set_labels(next);
    }

    /// The view's starting camera (FIT returns to it).
    pub fn home(&self) -> Camera {
        self.home
    }

    /// Zoom of the view relative to its home size.
    pub fn zoom(&self) -> f64 {
        self.home.radius / self.camera.radius.max(1e-9)
    }

    /// Next zoom step in (`dir` > 0) or out, about the view's centre.
    pub fn zoom_step(&mut self, dir: i32) {
        let z = self.zoom();
        let next = if dir > 0 {
            SURFACE_ZOOM_STEPS.iter().copied().find(|&s| s > z * 1.001)
        } else {
            SURFACE_ZOOM_STEPS
                .iter()
                .rev()
                .copied()
                .find(|&s| s < z / 1.001)
        };
        if let Some(n) = next {
            self.camera.radius = self.home.radius / n;
        }
    }

    /// All shown labels → each of `labels` alone (hidden ones skipped) →
    /// all shown labels.
    pub fn cycle_labels(&mut self, labels: &[u16]) {
        let shown: Vec<u16> = labels
            .iter()
            .copied()
            .filter(|&l| !self.is_hidden(l))
            .collect();
        let next = match &self.mesher.set {
            LabelSet::NonZero | LabelSet::Except(_) => {
                shown.first().map(|&l| LabelSet::Only(vec![l]))
            }
            LabelSet::Only(v) => {
                let i = shown.iter().position(|l| v.as_slice() == [*l]);
                i.and_then(|i| shown.get(i + 1))
                    .map(|&l| LabelSet::Only(vec![l]))
            }
        };
        let next = next.unwrap_or_else(|| self.all_shown());
        self.set_labels(next);
    }

    /// Labels hidden in the label table (eye off) leave the surface too.
    pub(crate) fn set_hidden(&mut self, mut hidden: Vec<u16>) {
        hidden.sort_unstable();
        if hidden == self.hidden {
            return;
        }
        self.hidden = hidden;
        self.refresh_set();
    }

    /// The segmentation's surface as one mesh.
    pub fn welded(&self) -> vb_mesh::Chunk {
        self.mesher.welded()
    }

    /// Labels hidden in the label table.
    pub fn hidden(&self) -> &[u16] {
        &self.hidden
    }

    pub(crate) fn mark(&mut self, bricks: impl IntoIterator<Item = BrickCoord>) {
        for b in bricks {
            self.pending.insert(b);
            if self.field.is_some() || self.field_building.is_some() {
                self.field_pending.insert(b);
            }
        }
    }

    /// The mesh generation (changes whenever the surface does).
    /// Pointer movement of the last orbit step, px.
    pub fn last_drag_delta(&self) -> Option<(f64, f64)> {
        Some(self.last_delta)
    }

    pub fn generation(&self) -> u64 {
        self.mesher.generation()
    }

    pub(crate) fn mesher(&self) -> &SurfaceMesher {
        &self.mesher
    }
}

impl Viewer {
    /// Bring the surface up to date with the labels (and the stroke in
    /// progress). Returns the number of bricks re-meshed.
    pub fn update_surface(&mut self) -> usize {
        // Regions saved for these surfaces come back (issue #46).
        self.restore_surface_rois();
        if crate::meshes::keep_hemispheres_apart(&mut self.meshes) {
            self.meshes_generation += 1;
        }
        self.collect_dirty();
        self.update_volume3d();
        let three_d = self.surface.shown;
        if self.update_subjects(three_d) {
            self.subjects_arrived = true;
        }
        self.surface.vol.waiting = self.subjects.as_ref().is_some_and(|s| s.busy());
        let s = &mut self.surface;
        if !s.shown {
            return 0;
        }
        let overlay = Overlay {
            base: &self.seg.labels,
            pending: self.stroke.as_ref().map(|st| &st.pending),
            ink: &self.ink,
        };
        if let Some(rx) = &s.building {
            match rx.try_recv() {
                // Edits made meanwhile are still in `pending`: applied below.
                Ok(m) => {
                    s.mesher = m;
                    s.building = None;
                    s.building_level = None;
                    s.built = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return 0,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => s.drop_build(),
            }
        }
        if !s.built {
            s.pending.clear();
            if s.background || s.next_level.is_some() {
                // Mesh a snapshot on a worker; the UI keeps going.
                let snapshot = LabelSnapshot::of(&overlay);
                let mut m = s.mesher.empty_like();
                s.building_level = s.next_level.take();
                if let Some(l) = s.building_level {
                    m.set_level(l);
                }
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    m.rebuild(&snapshot);
                    let _ = tx.send(m);
                });
                s.building = Some(rx);
                return 0;
            }
            s.mesher.rebuild(&overlay);
            s.built = true;
            self.update_thickness();
            return usize::MAX;
        }
        // On large volumes a re-mesh takes ~100 ms: during a stroke that
        // would stall painting, so the 3D view catches up on release.
        if s.background && self.stroke.is_some() {
            return 0;
        }
        let dirty = std::mem::take(&mut s.pending);
        let n = s.mesher.update(&overlay, dirty);
        self.update_thickness();
        n
    }

    /// Block until a background build (if any) has finished and been
    /// brought up to date.
    pub fn wait_surface(&mut self) {
        if let Some(rx) = self.surface.building.take()
            && let Ok(m) = rx.recv()
        {
            self.surface.mesher = m;
            self.surface.built = true;
            self.surface.building_level = None;
        }
        self.update_surface();
    }

    /// The 3D pane image for `rect` (None when the view is off). Call
    /// [`Viewer::update_surface`] first to include recent edits.
    pub fn surface_image(&self, rect: Rect) -> Option<Image> {
        let s = &self.surface;
        if !s.shown || rect.w == 0 || rect.h == 0 {
            return None;
        }
        if let Some(sub) = self.subjects_shown() {
            return Some(self.subjects_3d(sub, rect, SURFACE_BACKGROUND));
        }
        if self.shapes_side_3d() {
            return Some(self.shapes_image(rect));
        }
        let coarse = s.slow.get() && s.drag.is_some_and(|d| d.2);
        let pane = rect;
        let rect = if coarse {
            Rect {
                w: rect.w.div_ceil(2),
                h: rect.h.div_ceil(2),
                ..rect
            }
        } else {
            rect
        };
        let started = std::time::Instant::now();
        let c = s.camera;
        // Turning or moving the view, the shaded look, nothing lit by
        // the pointer: nobody asks the frame for labels or points.
        // A press that has not moved yet keeps everything: its release
        // may be a click that picks the point under it.
        let picture_only = s.drag.is_some_and(|d| d.2)
            && matches!(s.solo.grip, crate::solo3d::Grip::Turn | crate::solo3d::Grip::Pan)
            && s.solo.look == crate::look3d::Look::Shaded
            && self.region_edge.is_none();
        let meshes_sig = self
            .meshes
            .iter()
            .fold(0u64, |a, m| a.rotate_left(7) ^ m.colour_sig());
        let key = Key {
            picture_only,
            meshes_sig,
            generation: s.mesher.generation() ^ (self.meshes_generation << 40),
            coloring: (s.coloring, s.field_gen ^ (self.palette_generation << 32)),
            camera: [
                c.target[0],
                c.target[1],
                c.target[2],
                c.yaw,
                c.pitch,
                c.radius,
            ],
            size: (rect.w, rect.h),
            cursor: self.cursor,
            vol: {
                let mut k = self.key_3d();
                k[5] ^= self.key_solo();
                // Regions marching: a new frame for each step of it.
                let l = self.roi_look();
                k[4] ^= (u64::from(l.march.map_or(0, |m| (m * 16.0) as u32)) << 8)
                    ^ u64::from((l.dim * 64.0) as u32)
                    ^ l.chosen.map_or(0, |(a, b)| ((a as u64) << 32) ^ ((b as u64) << 20));
                k
            },
        };
        let mut last = s.last.borrow_mut();
        if last.as_ref().is_none_or(|(k, _)| *k != key) {
            let t_frame = vb_mesh::stage::start();
            let frame = self.render_3d(&c, rect.w, rect.h, SURFACE_BACKGROUND, |clip| {
                let ckey = (
                    s.mesher.generation(),
                    s.coloring,
                    s.field_gen,
                    self.palette_generation,
                );
                let mut cache = s.colors.borrow_mut();
                if cache.as_ref().is_none_or(|(k, _)| *k != ckey) {
                    use rayon::prelude::*;
                    let vc = self.vertex_colors();
                    let chunks: Vec<&vb_mesh::Chunk> = s.mesher.chunks().collect();
                    let cols = chunks
                        .par_iter()
                        .map(|ch| (0..ch.positions.len()).map(|i| vc.color(ch, i)).collect())
                        .collect();
                    *cache = Some((ckey, cols));
                }
                let cols = &cache.as_ref().unwrap().1;
                // MESH layers after the label surface.
                let mesh_ix: Vec<usize> = (0..self.meshes.len())
                    .filter(|&i| {
                        let m = &self.meshes[i];
                        m.visible
                            && m.placed()
                            && !s.solo.mesh_hidden.contains(&m.key())
                            && self.mesh_in_source(m)
                    })
                    .collect();
                let meshes: Vec<&crate::meshes::MeshLayer> =
                    mesh_ix.iter().map(|&i| &self.meshes[i]).collect();
                // Regions show on every shape of their hemisphere, the
                // chosen one marching (board I3DRoiMotion).
                let look = self.roi_look();
                let fs = |i: usize| crate::source3d::fs_kind(&self.meshes[i].file_name()).is_some();
                let solo = &s.solo;
                // The segmentation's surface left out (its swatch, board
                // Look3D 02 A): only the meshes.
                let seg: Vec<&vb_mesh::Chunk> = if solo.seg_hidden || !self.seg_in_source() {
                    Vec::new()
                } else {
                    s.mesher.chunks().collect()
                };
                let n = seg.len();
                // The SURFACE strip between two shapes, or on FLAT.
                let drawn_rc = if self.morphing() {
                    self.morph_drawn()
                } else {
                    std::sync::Arc::new(Vec::new())
                };
                let drawn: &[crate::morph::Drawn] = &drawn_rc;
                // FreeSurfer surfaces coloured here (the viewer cannot go
                // to the drawing threads): data, then the hemisphere's
                // regions.
                let t_cols = vb_mesh::stage::start();
                let sources: Vec<(usize, &Vec<[f32; 3]>)> = mesh_ix
                    .iter()
                    .map(|&i| (i, &self.meshes[i].chunk.positions))
                    .chain(drawn.iter().map(|d| (d.mesh, &d.chunk.positions)))
                    .collect();
                // Only the camera moved: last frame's colours, the same
                // version.
                let state: FsColorState = (key.generation, key.coloring, key.cursor, key.vol, key.meshes_sig);
                let mut kept = s.fs_colors.borrow_mut();
                let fits = |c: &FsColors| {
                    c.len() == sources.len()
                        && c.iter().zip(&sources).all(|(c, (i, p))| match c {
                            Some(c) => fs(*i) && c.len() == p.len(),
                            None => !fs(*i),
                        })
                };
                let (version, mesh_cols) = match kept.as_ref() {
                    Some((st, v, c)) if *st == state && fits(c) => (*v, c.clone()),
                    _ => {
                        let cols: FsColors = sources
                            .iter()
                            .map(|&(i, pos)| {
                                fs(i).then(|| {
                                    let rois = self.rois_on(i);
                                    let borders = self.annot_borders(i);
                                    let borders = borders.as_deref().map(Vec::as_slice);
                                    (0..pos.len())
                                        .map(|v| self.fs_vertex_color(i, v, pos[v], &look, &rois, borders))
                                        .collect()
                                })
                            })
                            .collect();
                        let v = kept.as_ref().map_or(1, |k| k.1 + 1);
                        let cols = std::sync::Arc::new(cols);
                        *kept = Some((state, v, cols.clone()));
                        (v, cols)
                    }
                };
                drop(kept);
                vb_mesh::stage::mark("3d.surface_colours", t_cols);
                let names: Vec<String> = meshes
                    .iter()
                    .map(|m| m.key())
                    .chain(drawn.iter().map(|d| self.meshes[d.mesh].key()))
                    .collect();
                let opacity = |k: usize, l: u16| {
                    if k < n {
                        solo.opacity_of(l)
                    } else {
                        solo.mesh_opacity_of(&names[k - n])
                    }
                };
                let mut look = self.mesh_look(&c, &opacity);
                look.picture_only = picture_only;
                // The version covers the segmentation's colours too (their
                // key is part of the state).
                look.colours = Some(version);
                // ON SURFACE read across the ribbon (board SurfStats 03 A).
                let ribbon = self.surface_ribbon.as_ref().map(|r| {
                    r.for_chunks(n, mesh_ix.iter().copied().chain(drawn.iter().map(|d| d.mesh)))
                });
                look.ribbon = ribbon.as_ref();
                vb_mesh::draw(
                    seg.into_iter()
                        .chain(meshes.iter().map(|m| &m.chunk))
                        .chain(drawn.iter().map(|d| &d.chunk)),
                    &c,
                    rect.w,
                    rect.h,
                    SURFACE_BACKGROUND,
                    |k: usize, _: &vb_mesh::Chunk, i: usize| {
                        if k < n {
                            cols[k][i]
                        } else if let Some(c) = &mesh_cols[k - n] {
                            c[i]
                        } else {
                            meshes[k - n].vertex_color(i)
                        }
                    },
                    clip,
                    look,
                )
            });
            vb_mesh::stage::mark("3d.frame", t_frame);
            *last = Some((key, frame));
            if !coarse {
                s.slow
                    .set(started.elapsed().as_secs_f64() * 1000.0 > SMOOTH_MS);
            }
        }
        let t_over = vb_mesh::stage::start();
        let frame = &last.as_ref().unwrap().1;
        let mut img = Image {
            width: frame.width,
            height: frame.height,
            rgba: frame.rgba.clone(),
        };
        // LINE or DOTS instead of the lit picture (board I3DCutLook 06).
        let (fw, fh) = (frame.width as usize, frame.height as usize);
        match s.solo.look {
            crate::look3d::Look::Shaded => {}
            crate::look3d::Look::Line => {
                crate::look3d::line(&mut img.rgba, &frame.depth, &frame.label, fw, fh, SURFACE_BACKGROUND)
            }
            crate::look3d::Look::Dots => {
                // A dot pitch of 5–11 px (§2.4), with the pane.
                let pitch = (fw.min(fh) / 90).clamp(5, 11);
                crate::look3d::dots(&mut img.rgba, &frame.depth, fw, fh, pitch, SURFACE_BACKGROUND)
            }
        }
        // The region the pointer or ⌘K names, lit where the surface shows
        // it (board Pointer 04 C).
        if let Some(e) = &self.region_edge {
            crate::atlas::glow_3d(e, &frame.world, &frame.depth, &mut img);
        }
        // Crosshair: a cross, dimmed where the surface hides it.
        let (x, y, z) = c.project(self.cursor, rect.w, rect.h);
        let (x, y) = (x.floor() as i64, y.floor() as i64);
        for d in -7i64..=7 {
            for (px, py) in [(x + d, y), (x, y + d)] {
                if d.abs() < 2 || px < 0 || py < 0 || px >= rect.w as i64 || py >= rect.h as i64 {
                    continue;
                }
                let i = (py as u32 * rect.w + px as u32) as usize;
                let hidden = frame.depth[i] < z as f32 - 0.5;
                let col = if hidden {
                    CROSSHAIR.map(|v| v / 3)
                } else {
                    CROSSHAIR
                };
                img.rgba[4 * i..4 * i + 3].copy_from_slice(&col);
            }
        }
        self.draw_brush_ring_3d(&c, pane, frame, &mut img);
        // The vertex nearest the crosshair (SurfStats W4): a small ring
        // on each shown shape of its hemisphere (INFL too).
        if let Some((k, v)) = self.surface_mark() {
            for q in self.surface_mark_points(k, v) {
                let (x, y, z) = c.project(q, rect.w, rect.h);
                for i in 0..20 {
                    let a = i as f64 / 20.0 * std::f64::consts::TAU;
                    let (px, py) = ((x + 5.0 * a.cos()).floor() as i64, (y + 5.0 * a.sin()).floor() as i64);
                    if px < 0 || py < 0 || px >= rect.w as i64 || py >= rect.h as i64 {
                        continue;
                    }
                    let i = (py as u32 * rect.w + px as u32) as usize;
                    let hidden = frame.depth[i] < z as f32 - 1.5;
                    let col = if hidden { CROSSHAIR.map(|v| v / 3) } else { CROSSHAIR };
                    img.rgba[4 * i..4 * i + 3].copy_from_slice(&col);
                }
            }
        }
        // The lasso being drawn over the pane (pane pixels, the frame may
        // be half size).
        let ring = &self.surface_rois.lasso;
        if ring.len() >= 3 && s.drag.is_some() && s.solo.grip == crate::solo3d::Grip::SegLasso {
            // What the lasso will change dims first (board I3DDraw3D 09 B):
            // the segmentation's surface seen inside the ring.
            let k = frame.width as f64 / pane.w.max(1) as f64;
            let poly: Vec<(f64, f64)> = ring.iter().map(|p| (p.0 * k, p.1 * k)).collect();
            let (x0, x1) = poly.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
            let (y0, y1) = poly.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
            let label = self.edit.paint_label_value();
            for y in (y0.max(0.0) as u32)..(y1.max(0.0) as u32).min(frame.height) {
                for x in (x0.max(0.0) as u32)..(x1.max(0.0) as u32).min(frame.width) {
                    let on = frame.label_at(x, y).is_some_and(|l| l != 0 && l != label);
                    if on && crate::surface_roi::in_polygon(&poly, x as f64 + 0.5, y as f64 + 0.5) {
                        let i = 4 * (y * frame.width + x) as usize;
                        for c in &mut img.rgba[i..i + 3] {
                            *c = (*c as u16 * 2 / 5) as u8;
                        }
                    }
                }
            }
        }
        if ring.len() >= 2 && s.drag.is_some() {
            let k = frame.width as f64 / pane.w.max(1) as f64;
            let n = ring.len();
            for i in 0..n {
                let (a, b) = (ring[i], ring[(i + 1) % n]);
                let steps = ((b.0 - a.0).hypot(b.1 - a.1) * k).ceil().max(1.0) as usize;
                for t in 0..=steps {
                    let f = t as f64 / steps as f64;
                    let (x, y) = ((a.0 + (b.0 - a.0) * f) * k, (a.1 + (b.1 - a.1) * f) * k);
                    if x >= 0.0 && y >= 0.0 && (x as u32) < img.width && (y as u32) < img.height {
                        let i = 4 * (y as u32 * img.width + x as u32) as usize;
                        img.rgba[i..i + 3].copy_from_slice(&crate::tools::LASSO);
                    }
                }
            }
        }
        // The knife's handles, while the pointer is near or one is held;
        // the one under the pointer (or held) lit (board Look3D 06 A).
        let held = self.knife_held();
        if self.knife_handles_on() && (s.solo.knife_near || held.is_some()) {
            let hd = self.knife_handles(rect.w, rect.h);
            let lit = held.or(s.solo.knife_over);
            let at = (
                s.solo.knife_pointer.0 * rect.w as f64,
                s.solo.knife_pointer.1 * rect.h as f64,
            );
            draw_handles(&mut img, &hd, rect.w.min(rect.h) as f64, lit, at);
        }
        self.draw_issue_markers(&c, frame, &mut img);
        self.draw_notes_3d(&c, frame, &mut img);
        vb_mesh::stage::mark("3d.overlays", t_over);
        Some(img)
    }

    /// The last frame was drawn while turning, without labels and points.
    pub fn surface_picture_only(&self) -> bool {
        self.surface.last.borrow().as_ref().is_some_and(|(k, _)| k.picture_only)
    }

    /// The shapes side by side: on, and more than one to show.
    pub fn shapes_side_3d(&self) -> bool {
        self.surface.solo.shapes_side
            && self.subjects_shown().is_none()
            && self.sources_3d().has(crate::source3d::Source::Fs)
            && self.surface_stops().len() > 1
    }

    /// The shapes side by side, or the one surface again.
    pub fn set_shapes_side_3d(&mut self, on: bool) {
        self.surface.solo.shapes_side = on;
        self.meshes_generation += 1;
    }

    /// Each shape's tile in pane `r` (window pixels): one row when the
    /// pane is wide enough, else two.
    pub fn shape_tiles(&self, r: Rect) -> Vec<(crate::morph::Stop, Rect)> {
        if !self.shapes_side_3d() {
            return Vec::new();
        }
        let stops = self.surface_stops();
        let n = stops.len() as u32;
        let rows = if r.w as f64 / r.h.max(1) as f64 >= 0.9 * n as f64 { 1 } else { 2 };
        let cols = n.div_ceil(rows);
        let (tw, th) = (r.w / cols, r.h / rows);
        stops
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let (c, row) = (i as u32 % cols, i as u32 / cols);
                (s, Rect { x: r.x + c * tw, y: r.y + row * th, w: tw, h: th })
            })
            .collect()
    }

    /// Every shape of the hemispheres in its own tile, the same camera
    /// turning them all (FLAT from above), each centred in its tile.
    fn shapes_image(&self, r: Rect) -> Image {
        let mut out = Image {
            width: r.w,
            height: r.h,
            rgba: SURFACE_BACKGROUND.iter().copied().chain([255]).cycle().take(4 * (r.w * r.h) as usize).collect(),
        };
        let look = self.roi_look();
        let fs = |i: usize| crate::source3d::fs_kind(&self.meshes[i].file_name()).is_some();
        for (stop, t) in self.shape_tiles(r) {
            let tile = Rect { x: t.x - r.x, y: t.y - r.y, ..t };
            if tile.w < 2 || tile.h < 2 {
                continue;
            }
            let drawn = self.drawn_at(stop.at());
            if drawn.is_empty() {
                continue;
            }
            let all: Vec<[f32; 3]> = drawn.iter().flat_map(|d| d.chunk.positions.iter().copied()).collect();
            let mid = crate::morph::centroid(&all);
            let mut cam = self.surface.camera;
            cam.target = mid.map(f64::from);
            if stop == crate::morph::Stop::Flat {
                let (yaw, pitch) = crate::solo3d::Side::S.angles();
                cam.yaw = yaw;
                cam.pitch = pitch;
            }
            let cols: Vec<Vec<[u8; 3]>> = drawn
                .iter()
                .map(|d| {
                    let pos = &d.chunk.positions;
                    if !fs(d.mesh) {
                        return vec![[200, 200, 196]; pos.len()];
                    }
                    let rois = self.rois_on(d.mesh);
                    let borders = self.annot_borders(d.mesh);
                    let borders = borders.as_deref().map(Vec::as_slice);
                    (0..pos.len())
                        .map(|v| self.fs_vertex_color(d.mesh, v, pos[v], &look, &rois, borders))
                        .collect()
                })
                .collect();
            let ribbon = self
                .surface_ribbon
                .as_ref()
                .map(|r| r.for_chunks(0, drawn.iter().map(|d| d.mesh)));
            let f = vb_mesh::draw(
                drawn.iter().map(|d| &d.chunk),
                &cam,
                tile.w,
                tile.h,
                SURFACE_BACKGROUND,
                |k: usize, _: &vb_mesh::Chunk, i: usize| cols[k][i],
                None,
                vb_mesh::Look {
                    ribbon: ribbon.as_ref(),
                    ..vb_mesh::Look::PLAIN
                },
            );
            for y in 0..f.height.min(r.h.saturating_sub(tile.y)) {
                let src = (4 * y * f.width) as usize;
                let dst = (4 * ((tile.y + y) * r.w + tile.x)) as usize;
                let n = 4 * f.width.min(r.w.saturating_sub(tile.x)) as usize;
                out.rgba[dst..dst + n].copy_from_slice(&f.rgba[src..src + n]);
            }
        }
        out
    }

    /// The brush in 3D (board I3DDraw3D 09 A): a ring of dots about the
    /// surface point under the pointer, `radius_mm` round, kept to the
    /// surface near it (a dot over far-off surface or background is left
    /// out); dim where the stroke would not reach.
    fn draw_brush_ring_3d(&self, c: &Camera, pane: Rect, frame: &Frame, img: &mut Image) {
        if !self.edit.tool.uses_brush() || self.surface.drag.is_some() {
            return;
        }
        let Some((hx, hy)) = self.hover_3d else { return };
        let (fw, fh) = (frame.width, frame.height);
        let k = fw as f64 / pane.w.max(1) as f64;
        let (px, py) = ((hx - pane.x as f64) * k, (hy - pane.y as f64) * k);
        if px < 0.0 || py < 0.0 {
            return;
        }
        let Some(p) = frame.pick(px as u32, py as u32) else { return };
        let r = self.edit.radius_mm.max(0.5);
        let (right, up, _) = c.basis();
        let n = 32;
        for i in 0..n {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            let q: [f64; 3] = std::array::from_fn(|j| p[j] + r * (a.cos() * right[j] + a.sin() * up[j]));
            let (x, y, _) = c.project(q, fw, fh);
            let (x, y) = (x.floor(), y.floor());
            if x < 1.0 || y < 1.0 || x >= fw as f64 - 1.0 || y >= fh as f64 - 1.0 {
                continue;
            }
            let Some(on) = frame.pick(x as u32, y as u32) else { continue };
            let d = (0..3).map(|j| (on[j] - p[j]).powi(2)).sum::<f64>().sqrt();
            if d > 2.0 * r {
                continue;
            }
            // A 2 px dot (the slices' ring is one; 3D sits behind lighting).
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let idx = 4 * ((y as u32 + dy) * fw + x as u32 + dx) as usize;
                img.rgba[idx..idx + 3].copy_from_slice(&crate::viewer::BRUSH_RING);
            }
        }
    }

    /// Pointer pressed over the 3D pane. Returns false if not over it.
    /// The primary button turns the view about the crosshair (a click puts
    /// the crosshair on the surface, ⌥ click peels it); the secondary one
    /// moves the view, or with ⇧ tilts the PLANE knife (board Solo3D).
    pub(crate) fn surface_down(
        &mut self,
        layout: &Layout,
        x: f64,
        y: f64,
        button: crate::Button,
        mods: crate::Mods,
    ) -> bool {
        if !self.surface.shown || !layout.surface.contains(x, y) {
            return false;
        }
        self.finish_camera_glide();
        use crate::solo3d::Grip;
        let grip = match (button, mods.shift) {
            // The knife's handles (board Look3D 06 A).
            // Drawing on a surface: a press on it paints, from the
            // background it turns (board I3DConflicts 9).
            (crate::Button::Primary, _) if self.roi_press(layout, x, y) => {
                if self.edit.tool == crate::Tool::Lasso {
                    Grip::Lasso
                } else {
                    Grip::Paint
                }
            }
            (crate::Button::Primary, _) if self.on_flat() => Grip::Point,
            (crate::Button::Primary, _) if self.seg_brush_press(layout, x, y) => Grip::SegPaint,
            (crate::Button::Primary, _) if self.seg_lasso_press(layout, x, y) => Grip::SegLasso,
            (crate::Button::Primary, _) => match self.knife_hit(layout, x, y) {
                Some(crate::knife::KnifeHit::Ring) => Grip::Tilt,
                Some(crate::knife::KnifeHit::Needle) => Grip::Push,
                None => Grip::Turn,
            },
            (_, true) if self.surface.vol.cut == crate::volume3d::Cut::Plane => Grip::Tilt,
            _ => Grip::Pan,
        };
        self.surface.solo.grip = grip;
        let r = layout.surface;
        match grip {
            Grip::Paint => {
                self.begin_roi_stroke();
                if let Some(p) = self.last_frame_pick(r, x, y) {
                    self.paint_surface_roi(p, self.edit.erase);
                }
            }
            Grip::Lasso | Grip::SegLasso => {
                self.surface_rois.lasso = vec![(x - r.x as f64, y - r.y as f64)];
            }
            Grip::SegPaint => {
                if let Some(p) = self.last_frame_pick(r, x, y) {
                    let toward = self.toward_eye();
                    self.stroke_begin_3d(p, toward);
                }
            }
            _ => {}
        }
        self.surface.drag = Some(((x, y), (x, y), false));
        self.drag_scale = layout.scale.max(1e-6);
        self.surface.drag_alt = mods.alt && grip == Grip::Turn;
        self.surface.drag_rect = layout.surface;
        true
    }

    /// A brush pressed on the segmentation's or the image's surface in 3D
    /// paints the segmentation (board I3DDraw3D 09 A); from the background
    /// it turns (I3DConflicts 9).
    fn seg_brush_press(&self, layout: &Layout, x: f64, y: f64) -> bool {
        use crate::source3d::Source;
        if !matches!(self.edit.tool, crate::Tool::Paint(_)) || self.mesh_only {
            return false;
        }
        let s = self.sources_3d();
        if !(s.has(Source::Seg) || s.has(Source::Image)) || self.subjects_shown().is_some() {
            return false;
        }
        self.last_frame_pick(layout.surface, x, y).is_some()
    }

    /// Whether a press of the lasso at (`x`, `y`) lands on the
    /// segmentation's surface (from the background it turns).
    fn seg_lasso_press(&self, layout: &Layout, x: f64, y: f64) -> bool {
        use crate::source3d::Source;
        if self.edit.tool != crate::Tool::Lasso || self.mesh_only || self.subjects_shown().is_some() {
            return false;
        }
        self.sources_3d().has(Source::Seg) && self.last_frame_pick(layout.surface, x, y).is_some()
    }

    /// The lasso closed over the 3D pane `rect` (board I3DDraw3D 09 B):
    /// labelled voxels inside it, along the view, take the lasso's label
    /// (0 when erasing). THROUGH FIRST: only the structure seen, down to
    /// where it ends; ALL: everything to the back. What the knife cuts
    /// away is left alone.
    pub(crate) fn lasso_seg_3d(&mut self, poly: &[(f64, f64)], rect: Rect) -> Option<vb_seg::StrokeOp> {
        if poly.len() < 3 {
            return None;
        }
        let cam = self.surface.camera;
        let (w, h) = (rect.w, rect.h);
        let label = self.edit.paint_label_value();
        let all = self.edit.through_all;
        let clip = self.clip_3d(&cam);
        let affine = self.image.affine();
        // Pixels a voxel spans, for grouping voxels along one line of sight.
        let vox = affine.spacing().iter().cloned().fold(f64::INFINITY, f64::min).max(1e-3);
        let (right, _, _) = cam.basis();
        let (ax, ay, _) = cam.project(cam.target, w, h);
        let (bx, by, _) = cam.project(std::array::from_fn(|j| cam.target[j] + right[j] * vox), w, h);
        let cell = (bx - ax).hypot(by - ay).max(1.0);
        // The last frame: what is seen at each pixel, and how far.
        let seen: Option<(u32, Vec<f32>, Vec<u16>)> = self.surface.last.borrow().as_ref().map(|(_, f)| {
            let label = (0..f.width * f.height)
                .map(|i| f.label_at(i % f.width, i / f.width).unwrap_or(0))
                .collect();
            (f.width, f.depth.clone(), label)
        });
        let look = |x: f64, y: f64| -> Option<(f32, u16)> {
            let (fw, d, l) = seen.as_ref()?;
            let k = *fw as f64 / w.max(1) as f64;
            let (px, py) = ((x * k) as i64, (y * k) as i64);
            let fw = *fw as i64;
            if px < 0 || py < 0 || px >= fw {
                return None;
            }
            let i = (py * fw + px) as usize;
            Some((*d.get(i)?, *l.get(i)?))
        };
        // Inside the ring: (cell, depth, depth seen there, voxel).
        let mut hits: Vec<((i64, i64), f64, f64, vb_core::Voxel)> = Vec::new();
        self.seg.labels.for_each_labelled(|v, l| {
            if l == label {
                return;
            }
            let p = affine.apply(v.map(f64::from));
            if clip.as_ref().is_some_and(|c| c.removed(p)) {
                return;
            }
            let (x, y, z) = cam.project(p, w, h);
            if !crate::surface_roi::in_polygon(poly, x, y) {
                return;
            }
            // FIRST: only the label seen there.
            let d = match look(x, y) {
                Some((d, s)) if d.is_finite() && s == l => f64::from(d),
                _ if all => f64::INFINITY,
                _ => return,
            };
            hits.push((((x / cell).floor() as i64, (y / cell).floor() as i64), z, d, v));
        });
        if !all {
            // Per line of sight, the first unbroken run, starting where the
            // surface is seen.
            let gap = 2.0 * vox + 0.5;
            hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            let mut keep = Vec::with_capacity(hits.len());
            for run in hits.chunk_by(|a, b| a.0 == b.0) {
                if run[0].1 > run[0].2 + gap {
                    continue;
                }
                let mut last = run[0].1;
                for h in run {
                    if h.1 - last > gap {
                        break;
                    }
                    keep.push(h.3);
                    last = h.1;
                }
            }
            return self.commit_label(keep, label);
        }
        self.commit_label(hits.into_iter().map(|h| h.3), label)
    }

    /// Unit direction from the 3D view's centre towards the eye.
    fn toward_eye(&self) -> [f64; 3] {
        let (_, _, f) = self.surface.camera.basis();
        f.map(|x| -x)
    }

    /// The image-space point of the surface under window pixel (`x`,
    /// `y`) over the 3D pane: where the ⌥ pointer reads its atlases there
    /// (board I3DConflicts 7).
    pub fn world_under_3d(&self, layout: &Layout, x: f64, y: f64) -> Option<[f64; 3]> {
        if !self.surface.shown || !layout.surface.contains(x, y) || self.subjects_shown().is_some() {
            return None;
        }
        self.last_frame_pick(layout.surface, x, y).map(|p| self.to_image_space(p))
    }

    /// The surface point under (`x`, `y`) in the last frame drawn into `r`.
    pub(crate) fn last_frame_pick(&self, r: Rect, x: f64, y: f64) -> Option<[f64; 3]> {
        self.surface.last.borrow().as_ref().and_then(|(_, f)| {
            let k = f.width as f64 / r.w.max(1) as f64;
            let (px, py) = ((x - r.x as f64) * k, (y - r.y as f64) * k);
            if px < 0.0 || py < 0.0 {
                return None;
            }
            f.pick(px as u32, py as u32)
        })
    }

    /// Pointer moved with a button held. Returns whether the view changed.
    pub(crate) fn surface_drag(&mut self, x: f64, y: f64) -> Option<bool> {
        let (start, last, moved) = self.surface.drag?;
        let moved = moved || (x - start.0).hypot(y - start.1) > 3.0 * self.drag_scale;
        self.surface.drag = Some((start, (x, y), moved));
        if moved {
            let (dx, dy) = (x - last.0, y - last.1);
            self.surface.last_delta = (dx, dy);
            use crate::solo3d::Grip;
            match self.surface.solo.grip {
                // About the crosshair: it stays where it is on screen.
                Grip::Turn => {
                    let pivot = self.cursor;
                    let k = self.drag_scale;
                    self.surface.camera.orbit_about(pivot, dx / k, dy / k);
                }
                Grip::Pan => {
                    let r = self.surface.drag_rect;
                    self.surface.camera.pan(dx, dy, r.w, r.h);
                }
                Grip::Tilt => self.tilt_knife(dx / self.drag_scale, dy / self.drag_scale),
                Grip::Push => {
                    let r = self.surface.drag_rect;
                    self.push_knife(r, dx, dy);
                }
                Grip::Point => {
                    let r = self.surface.drag_rect;
                    if let Some(p) = self.last_frame_pick(r, x, y) {
                        self.cursor = self.to_image_space(p);
                    }
                }
                Grip::Paint => {
                    let r = self.surface.drag_rect;
                    if let Some(p) = self.last_frame_pick(r, x, y) {
                        self.paint_surface_roi(p, self.edit.erase);
                    }
                }
                Grip::Lasso | Grip::SegLasso => {
                    let r = self.surface.drag_rect;
                    self.surface_rois.lasso.push((x - r.x as f64, y - r.y as f64));
                }
                Grip::SegPaint => {
                    let r = self.surface.drag_rect;
                    if let Some(p) = self.last_frame_pick(r, x, y) {
                        let toward = self.toward_eye();
                        self.stroke_extend_3d(p, toward);
                    }
                }
            }
        }
        Some(moved)
    }

    /// Pointer released. A click without dragging puts the crosshair on the
    /// surface point under it. Returns None if no 3D drag was going on.
    pub(crate) fn surface_up(&mut self) -> Option<bool> {
        let (start, _, moved) = self.surface.drag.take()?;
        match self.surface.solo.grip {
            crate::solo3d::Grip::Paint => {
                self.end_roi_stroke();
                return Some(true);
            }
            crate::solo3d::Grip::SegPaint => {
                return Some(self.stroke_end().is_some());
            }
            crate::solo3d::Grip::Lasso => {
                let poly = std::mem::take(&mut self.surface_rois.lasso);
                let r = self.surface.drag_rect;
                return Some(self.lasso_surface_roi(&poly, r, self.edit.erase) > 0);
            }
            crate::solo3d::Grip::SegLasso => {
                let poly = std::mem::take(&mut self.surface_rois.lasso);
                let r = self.surface.drag_rect;
                return Some(self.lasso_seg_3d(&poly, r).is_some());
            }
            _ => {}
        }
        if moved {
            return Some(true);
        }
        if !matches!(
            self.surface.solo.grip,
            crate::solo3d::Grip::Turn | crate::solo3d::Grip::Point
        ) {
            return Some(false);
        }
        if self.subjects_shown().is_some() {
            // The cells are not picked.
            return Some(false);
        }
        let r = self.surface.drag_rect;
        // The last frame may be a half-resolution one.
        let at = |f: &vb_mesh::Frame| {
            let k = f.width as f64 / r.w.max(1) as f64;
            (
                ((start.0 - r.x as f64) * k) as u32,
                ((start.1 - r.y as f64) * k) as u32,
            )
        };
        if std::mem::take(&mut self.surface.drag_alt) {
            // ⌥ click: peel the surface under the pointer off the 3D view.
            let label = self.surface.last.borrow().as_ref().and_then(|(_, f)| {
                let (x, y) = at(f);
                f.label_at(x, y)
            });
            return Some(match label {
                Some(l) if l != 0 => {
                    self.surface.toggle_3d(l);
                    true
                }
                _ => false,
            });
        }
        let hit = self.surface.last.borrow().as_ref().and_then(|(_, f)| {
            let (x, y) = at(f);
            f.pick(x, y)
        });
        Some(match hit {
            Some(p) => {
                // The vertex at the current depth (SurfStats W4).
                self.cursor = self.surface_click_point(p);
                true
            }
            None => false,
        })
    }

    /// A point picked on a surface not in image space (inflated, sphere)
    /// goes to its vertex on the white surface of the same hemisphere
    /// (board Source3D R4); elsewhere it stays.
    pub(crate) fn to_image_space(&self, p: [f64; 3]) -> [f64; 3] {
        use crate::source3d::{FsSurface, fs_kind};
        // The strip's own shapes: the same vertex on the white surface
        // (else the pial one) of that hemisphere.
        if self.morphing()
            && let Some((m, v, d)) = self.morph_vertex(p)
            && d < 3.0
        {
            let h = fs_kind(&self.meshes[m].file_name()).map(|x| x.0);
            let n = self.meshes[m].vertices();
            for k in [FsSurface::White, FsSurface::Pial] {
                if let Some(w) = self
                    .meshes
                    .iter()
                    .find(|w| fs_kind(&w.file_name()).map(|x| (Some(x.0), x.1)) == Some((h, k)) && w.vertices() == n)
                {
                    let q = w.chunk.positions[v];
                    return [q[0] as f64, q[1] as f64, q[2] as f64];
                }
            }
        }
        for m in &self.meshes {
            let Some((h, k)) = fs_kind(&m.file_name()) else {
                continue;
            };
            if m.in_slices || !self.mesh_in_source(m) {
                continue;
            }
            let Some((v, d)) = m.nearest_vertex(p) else {
                continue;
            };
            if d > 3.0 || !matches!(k, FsSurface::Inflated | FsSurface::Sphere) {
                continue;
            }
            let white = self.meshes.iter().find(|w| {
                fs_kind(&w.file_name()) == Some((h, FsSurface::White))
                    && w.vertices() == m.vertices()
            });
            if let Some(w) = white {
                let q = w.chunk.positions[v];
                return [q[0] as f64, q[1] as f64, q[2] as f64];
            }
        }
        p
    }

    /// Wheel over the 3D pane zooms it about the pointer. Returns false if
    /// not over it.
    pub(crate) fn surface_scroll(&mut self, layout: &Layout, x: f64, y: f64, steps: i32) -> bool {
        if !self.surface.shown || !layout.surface.contains(x, y) {
            return false;
        }
        self.surface_zoom_at(layout, x, y, 0.9f64.powi(-steps.clamp(-200, 200)));
        true
    }

    /// Zoom the 3D view by `factor` (> 1 closer) about the pointer, as
    /// in the slice views. Bounded: from a close-up of a few voxels to the
    /// whole volume small.
    pub(crate) fn surface_zoom_at(&mut self, layout: &Layout, x: f64, y: f64, factor: f64) {
        self.finish_camera_glide();
        let home = self.surface.home.radius;
        let c = &mut self.surface.camera;
        let r = (c.radius / factor.max(1e-3)).clamp(home * 0.06, home * 40.0);
        let rect = layout.surface;
        c.zoom_at(
            x - rect.x as f64,
            y - rect.y as f64,
            rect.w,
            rect.h,
            r / c.radius,
        );
    }

    /// A trackpad pinch over a view (`factor` > 1 spreads, closer): the
    /// 3D view's camera, else the slices about the pointer, as ⌘ + the
    /// wheel does. Not over a pane (or over MOSAIC): nothing.
    pub fn pinch(&mut self, layout: &Layout, x: f64, y: f64, factor: f64) -> Pinched {
        if !factor.is_finite() || factor <= 0.0 {
            return Pinched::No;
        }
        if self.surface.shown && layout.surface.contains(x, y) {
            self.surface_zoom_at(layout, x, y, factor);
            return Pinched::Surface;
        }
        match layout.pane_at(x, y) {
            Some((plane, _)) if layout.montage != Some(plane) => {
                self.zoom_at(layout, x, y, factor);
                Pinched::Slices
            }
            _ => Pinched::No,
        }
    }

    /// The 3D view is being turned (a drag in its pane is under way).
    pub fn surface_dragging(&self) -> bool {
        self.surface.drag.is_some()
    }
}

/// What a pinch zoomed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pinched {
    No,
    Surface,
    Slices,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrushKind, Button, Tool};

    const W: u32 = 1200;
    const H: u32 = 900;

    fn setup() -> (Viewer, Layout) {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        (v, Layout::new(W, H))
    }

    fn centre(r: Rect) -> (f64, f64) {
        ((r.x + r.w / 2) as f64, (r.y + r.h / 2) as f64)
    }

    #[test]
    fn the_phantom_has_a_surface_and_renders_into_the_pane() {
        let (v, l) = setup();
        assert!(v.surface.triangle_count() > 1000);
        let img = v.surface_image(l.surface).unwrap();
        assert_eq!((img.width, img.height), (l.surface.w, l.surface.h));
        let px = |x: u32, y: u32| img.rgba[(4 * (y * img.width + x)) as usize..][..3].to_vec();
        assert_eq!(px(1, 1), SURFACE_BACKGROUND.to_vec());
        let covered = img
            .rgba
            .chunks(4)
            .filter(|p| p[..3] != SURFACE_BACKGROUND)
            .count();
        assert!(covered > (img.width * img.height / 8) as usize, "{covered}");
        // The crosshair is drawn (possibly dimmed behind the surface).
        assert!(
            img.rgba
                .chunks(4)
                .any(|p| p[..3] == CROSSHAIR || p[..3] == CROSSHAIR.map(|v| v / 3))
        );
    }

    fn count(v: &Viewer, label: u16) -> usize {
        let d = v.seg.labels.to_dense();
        d.data.iter().filter(|&&x| x == label).count()
    }

    #[test]
    fn a_brush_on_the_3d_surface_paints_a_skin_under_it() {
        let (mut v, l) = setup();
        let _ = v.surface_image(l.surface).unwrap();
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v.edit.label = 9;
        v.edit.radius_mm = 4.0;
        let (x, y) = centre(l.surface);
        assert!(v.surface_down(&l, x, y, Button::Primary, crate::Mods::default()));
        assert_eq!(v.surface.solo.grip, crate::solo3d::Grip::SegPaint);
        v.surface_drag(x + 6.0, y + 2.0);
        assert_eq!(v.surface_up(), Some(true), "one stroke committed");
        let painted = count(&v, 9);
        assert!(painted > 0);
        // The whole ball reaches deeper than the skin.
        v.undo();
        assert_eq!(count(&v, 9), 0, "one undo takes it back");
        v.edit.skin_3d = false;
        let _ = v.surface_image(l.surface).unwrap();
        v.surface_down(&l, x, y, Button::Primary, crate::Mods::default());
        v.surface_drag(x + 6.0, y + 2.0);
        v.surface_up();
        assert!(count(&v, 9) > painted);
    }

    #[test]
    fn the_lasso_in_3d_reaches_the_first_structure_or_all() {
        let count_all = |v: &Viewer| {
            let mut n = 0;
            v.seg.labels.for_each_labelled(|_, _| n += 1);
            n
        };
        let (mut v, l) = setup();
        let _ = v.surface_image(l.surface).unwrap();
        v.edit.tool = Tool::Lasso;
        v.edit.erase = true;
        let before = count_all(&v);
        let (x, y) = centre(l.surface);
        assert!(v.surface_down(&l, x - 10.0, y - 10.0, Button::Primary, crate::Mods::default()));
        assert_eq!(v.surface.solo.grip, crate::solo3d::Grip::SegLasso);
        for (dx, dy) in [(10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)] {
            v.surface_drag(x + dx, y + dy);
        }
        // The ring shows while it is drawn, what it will change dimmed
        // (at full size: a slow machine draws drags at half).
        v.surface.slow.set(false);
        let drawn = v.surface_image(l.surface).unwrap();
        assert!(drawn.rgba.chunks(4).any(|p| p[..3] == crate::tools::LASSO));
        let (cx, cy) = ((x - l.surface.x as f64) as u32, (y - l.surface.y as f64) as u32);
        let i = 4 * (cy * drawn.width + cx) as usize;
        let lum = |p: &[u8]| p[..3].iter().map(|&c| c as u32).sum::<u32>();
        v.surface.drag = None;
        let plain = v.surface_image(l.surface).unwrap();
        v.surface.drag = Some(((x, y), (x, y), true));
        assert!(lum(&drawn.rgba[i..]) < lum(&plain.rgba[i..]), "dimmed inside");
        assert_eq!(v.surface_up(), Some(true), "voxels erased");
        let first = before - count_all(&v);
        assert!(first > 0);
        v.undo();
        assert_eq!(count_all(&v), before, "one undo takes it back");
        // ALL goes through to the back: more.
        v.edit.through_all = true;
        let _ = v.surface_image(l.surface).unwrap();
        v.surface_down(&l, x - 10.0, y - 10.0, Button::Primary, crate::Mods::default());
        for (dx, dy) in [(10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)] {
            v.surface_drag(x + dx, y + dy);
        }
        v.surface_up();
        assert!(before - count_all(&v) > first, "ALL reaches further ({first})");
    }

    #[test]
    fn the_pointer_reads_the_surface_point_in_3d() {
        let (v, l) = setup();
        let _ = v.surface_image(l.surface).unwrap();
        let (x, y) = centre(l.surface);
        let w = v.world_under_3d(&l, x, y).expect("the surface under the middle");
        assert!(v.voxel_at(w).is_some(), "inside the image");
        assert!(v.world_under_3d(&l, l.surface.x as f64 + 1.0, l.surface.y as f64 + 1.0).is_none(), "background");
    }

    /// A FreeSurfer surface file: an octahedron of radius `r` about `c`.
    fn octahedron(path: &std::path::Path, c: [f32; 3], r: f32) {
        let v: [[f32; 3]; 6] = [[1., 0., 0.], [-1., 0., 0.], [0., 1., 0.], [0., -1., 0.], [0., 0., 1.], [0., 0., -1.]];
        let f: [[u32; 3]; 8] = [[0, 2, 4], [2, 1, 4], [1, 3, 4], [3, 0, 4], [2, 0, 5], [1, 2, 5], [3, 1, 5], [0, 3, 5]];
        let mut b = vec![0xFF, 0xFF, 0xFE];
        b.extend_from_slice(b"created by test\n\n");
        b.extend_from_slice(&6i32.to_be_bytes());
        b.extend_from_slice(&8i32.to_be_bytes());
        for p in v {
            for k in 0..3 {
                b.extend_from_slice(&(c[k] + r * p[k]).to_be_bytes());
            }
        }
        for t in f {
            for k in t {
                b.extend_from_slice(&k.to_be_bytes());
            }
        }
        std::fs::write(path, b).unwrap();
    }

    /// Both hemispheres' INFL opened as files move apart at the midline,
    /// once (a second update leaves them).
    #[test]
    fn inflated_hemispheres_opened_as_files_keep_apart() {
        let dir = std::env::temp_dir().join(format!("vb-apart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<_> = [("lh.inflated", -30.0f32), ("rh.inflated", 30.0)]
            .into_iter()
            .map(|(n, x)| {
                let p = dir.join(n);
                octahedron(&p, [x, 0.0, 0.0], 45.0);
                p
            })
            .collect();
        let mut v = crate::open::open_meshes(&paths).unwrap().viewer;
        let edge = |v: &Viewer, i: usize, max: bool| {
            v.meshes[i].chunk.positions.iter().map(|q| q[0]).fold(if max { f32::MIN } else { f32::MAX }, |a, x| {
                if max { a.max(x) } else { a.min(x) }
            })
        };
        assert!(edge(&v, 0, true) > edge(&v, 1, false), "they overlap as opened");
        v.update_surface();
        assert!((edge(&v, 0, true) + 1.0).abs() < 1e-3 && (edge(&v, 1, false) - 1.0).abs() < 1e-3);
        assert!(!crate::meshes::keep_hemispheres_apart(&mut v.meshes), "already apart");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A statistic that arrives after the surface is drawn colours it in
    /// the next frame, the camera unmoved (the kept colours follow what
    /// they come from).
    #[test]
    fn data_arriving_later_colours_the_next_frame() {
        let dir = std::env::temp_dir().join(format!("vb-late-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("lh.pial");
        octahedron(&p, [0.0; 3], 20.0);
        let mut v = crate::open::open_meshes(&[p]).unwrap().viewer;
        v.surface.shown = true;
        let r = crate::layout::Rect { x: 0, y: 0, w: 120, h: 120 };
        let before = v.surface_image(r).unwrap();
        let n = v.meshes[0].vertices();
        v.meshes[0].stats.push(crate::meshes::VertexMap {
            name: "sig".into(),
            values: vec![10.0; n],
            range: (0.0, 10.0),
            frames: Vec::new(),
            frame: 0,
            threshold: 2.0,
            peak: 10.0,
            visible: true,
            ..Default::default()
        });
        let after = v.surface_image(r).unwrap();
        assert_ne!(before.rgba, after.rgba, "the statistic shows without a turn");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A pinch zooms the 3D view's camera over it, the slices elsewhere.
    #[test]
    fn a_pinch_zooms_what_it_is_over() {
        let mut v = crate::viewer::tests::viewer();
        v.surface.shown = true;
        let l = Layout::new(1200, 800);
        let s = l.surface;
        let r = v.surface.camera.radius;
        let at = (s.x as f64 + s.w as f64 / 2.0, s.y as f64 + s.h as f64 / 2.0);
        assert_eq!(v.pinch(&l, at.0, at.1, 1.25), Pinched::Surface);
        assert!(v.surface.camera.radius < r, "spread: closer");
        let (_, p) = l.panes[0];
        let z = v.zoom;
        assert_eq!(v.pinch(&l, p.x as f64 + 20.0, p.y as f64 + 20.0, 1.25), Pinched::Slices);
        assert!(v.zoom > z);
        assert_eq!(v.pinch(&l, -5.0, -5.0, 1.25), Pinched::No);
    }

    /// Turning draws the picture alone; the turn over, the frame is whole
    /// again (labels, points for picking).
    #[test]
    fn a_turn_draws_the_picture_alone_until_it_ends() {
        let mut v = crate::viewer::tests::viewer();
        v.surface.shown = true;
        v.update_surface();
        v.wait_surface();
        let r = crate::layout::Rect { x: 0, y: 0, w: 160, h: 120 };
        v.surface.solo.grip = crate::solo3d::Grip::Turn;
        v.surface.drag = Some(((0.0, 0.0), (0.0, 0.0), false));
        let _ = v.surface_image(r);
        assert!(!v.surface_picture_only(), "a press that has not moved may be a click");
        v.surface.drag = Some(((0.0, 0.0), (5.0, 0.0), true));
        v.surface.camera.yaw += 0.1;
        let _ = v.surface_image(r);
        assert!(v.surface_picture_only());
        v.surface.drag = None;
        let _ = v.surface_image(r);
        assert!(!v.surface_picture_only());
        let last = v.surface.last.borrow();
        let f = &last.as_ref().unwrap().1;
        assert_eq!(f.label.len(), (f.width * f.height) as usize);
    }

    #[test]
    fn the_shapes_side_by_side_each_take_a_tile() {
        let dir = std::env::temp_dir().join(format!("vb-shapes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<_> = [("lh.white", 20.0), ("lh.pial", 25.0), ("lh.sphere", 60.0)]
            .into_iter()
            .map(|(n, r)| {
                let p = dir.join(n);
                octahedron(&p, [0.0; 3], r);
                p
            })
            .collect();
        let mut v = crate::open::open_meshes(&paths).unwrap().viewer;
        v.surface.shown = true;
        let l = Layout::new(1200, 500);
        assert!(v.surface_stops().len() >= 3);
        assert!(!v.shapes_side_3d());
        let one = v.surface_image(l.surface).unwrap();
        v.set_shapes_side_3d(true);
        assert!(v.shapes_side_3d());
        let tiles = v.shape_tiles(l.surface);
        assert_eq!(tiles.len(), v.surface_stops().len());
        for (i, (_, a)) in tiles.iter().enumerate() {
            assert!(a.x + a.w <= l.surface.x + l.surface.w && a.y + a.h <= l.surface.y + l.surface.h);
            assert!(tiles[..i].iter().all(|(_, b)| (b.x, b.y) != (a.x, a.y)), "tiles apart");
        }
        let side = v.surface_image(l.surface).unwrap();
        assert_ne!(one.rgba, side.rgba);
        // Something drawn in every tile.
        let bg = SURFACE_BACKGROUND;
        for (stop, t) in &tiles {
            let lit = (t.y - l.surface.y..t.y - l.surface.y + t.h)
                .flat_map(|y| (t.x - l.surface.x..t.x - l.surface.x + t.w).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    let i = 4 * (y * side.width + x) as usize;
                    side.rgba[i..i + 3] != bg
                })
                .count();
            assert!(lit > 50, "{stop:?} drawn ({lit})");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_brush_over_the_3d_surface_shows_its_ring() {
        let (mut v, l) = setup();
        let bare = v.surface_image(l.surface).unwrap();
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v.edit.radius_mm = 6.0;
        let (x, y) = centre(l.surface);
        assert!(v.pointer_move(&l, x, y, None), "the ring follows the pointer");
        let ring = v.surface_image(l.surface).unwrap();
        let lit = ring.rgba.chunks(4).filter(|p| p[..3] == crate::viewer::BRUSH_RING).count();
        assert!(lit > 8, "dots about the pointer ({lit})");
        assert_ne!(bare.rgba, ring.rgba);
    }

    #[test]
    fn edits_update_the_surface_incrementally_and_live() {
        let (mut v, l) = setup();
        let before = v.surface.mesher.welded().indices.len();
        // A 3D blob, as a stroke in progress.
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v.edit.three_d = true;
        v.edit.radius_mm = 4.0;
        v.edit.label = 7;
        let (_, ax) = l.panes[0];
        // The phantom's centre is unlabelled white matter inside the ribbon.
        assert!(v.pointer_down(&l, centre(ax).0, centre(ax).1, Button::Primary));
        let n = v.update_surface();
        assert!(n > 0 && n < 100, "only nearby bricks re-meshed ({n})");
        let during = v.surface.mesher.welded().indices.len();
        assert_ne!(during, before, "the stroke in progress shows in 3D");
        v.pointer_up();
        v.update_surface();
        // Same as meshing the committed labels from scratch.
        let mut fresh =
            SurfaceMesher::new(v.seg.labels.dims(), v.seg.labels.affine, LabelSet::NonZero);
        fresh.rebuild(&v.seg.labels);
        assert_eq!(v.surface.triangle_count(), fresh.triangle_count());
        // Undo restores the original surface.
        assert!(v.undo());
        v.update_surface();
        assert_eq!(v.surface.mesher.welded().indices.len(), before);
    }

    #[test]
    fn clicking_the_surface_moves_the_crosshair_onto_it() {
        let (mut v, l) = setup();
        // (A brush pressed on the surface paints it: board I3DDraw3D 09 A,
        // a_brush_on_the_3d_surface_paints_a_skin_under_it.)
        v.edit.tool = Tool::Navigate;
        let _ = v.surface_image(l.surface);
        let old = v.cursor;
        let (x, y) = centre(l.surface);
        assert!(!v.pointer_down(&l, x, y, Button::Primary));
        assert!(v.pointer_up().is_none(), "no stroke from the 3D pane");
        assert_ne!(v.cursor, old);
        // The crosshair is now next to a labelled voxel.
        let c = v.cursor_voxel().unwrap();
        let near = (-1i64..=1).any(|dz| {
            (-1i64..=1).any(|dy| {
                (-1i64..=1).any(|dx| {
                    let n = [c[0] as i64 + dx, c[1] as i64 + dy, c[2] as i64 + dz];
                    v.seg.labels.dims().contains(n) && v.seg.labels.get(n.map(|t| t as u32)) != 0
                })
            })
        });
        assert!(near, "picked point lies on the label surface");
        assert_eq!(v.seg.undo_depth(), 0);
        // Clicking empty space leaves the crosshair alone.
        let cur = v.cursor;
        let _ = v.surface_image(l.surface);
        v.pointer_down(
            &l,
            (l.surface.x + 2) as f64,
            (l.surface.y + 2) as f64,
            Button::Primary,
        );
        v.pointer_up();
        assert_eq!(v.cursor, cur);
    }

    #[test]
    fn dragging_rotates_and_the_wheel_zooms() {
        let (mut v, l) = setup();
        let (x, y) = centre(l.surface);
        let (cam, cursor) = (v.surface.camera, v.cursor);
        v.pointer_down(&l, x, y, Button::Primary);
        assert!(
            !v.pointer_move(&l, x + 1.0, y, Some(Button::Primary)),
            "jitter is not a drag"
        );
        assert!(v.pointer_move(&l, x + 40.0, y + 10.0, Some(Button::Primary)));
        v.pointer_up();
        assert_ne!(v.surface.camera.yaw, cam.yaw);
        assert_ne!(v.surface.camera.pitch, cam.pitch);
        assert_eq!(v.cursor, cursor, "a drag does not pick");
        assert!(v.scroll(&l, x, y, 2));
        assert!(v.surface.camera.radius < cam.radius);
        v.surface.reset_camera();
        assert_eq!(v.surface.camera, cam);
        // The wheel over a slice pane still changes slices, not the 3D zoom.
        let (_, ax) = l.panes[0];
        let r = v.surface.camera.radius;
        v.scroll(&l, centre(ax).0, centre(ax).1, 1);
        assert_eq!(v.surface.camera.radius, r);
    }

    #[test]
    fn hidden_surface_costs_nothing() {
        let (mut v, l) = setup();
        v.surface.shown = false;
        assert!(v.surface_image(l.surface).is_none());
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        let (_, ax) = l.panes[0];
        v.pointer_down(&l, centre(ax).0, centre(ax).1, Button::Primary);
        v.pointer_up();
        assert_eq!(v.update_surface(), 0);
        // The pane is inert while hidden.
        let (x, y) = centre(l.surface);
        assert!(!v.surface_down(&l, x, y, crate::Button::Primary, crate::Mods::default()));
    }

    #[test]
    fn choosing_labels_rebuilds_the_surface() {
        let (mut v, _) = setup();
        let all = v.surface.triangle_count();
        v.surface.set_labels(LabelSet::Only(vec![2]));
        assert_eq!(v.update_surface(), usize::MAX, "full rebuild");
        let wm = v.surface.triangle_count();
        assert!(wm > 0 && wm != all);
        assert_eq!(v.surface.label_set(), &LabelSet::Only(vec![2]));
    }

    #[test]
    fn background_builds_match_and_keep_edits_made_meanwhile() {
        let (mut v, l) = setup();
        let sync = v.surface.mesher.welded().indices.len();
        // Rebuild in the background; edit while it runs.
        v.surface.set_background(true);
        v.surface.set_labels(LabelSet::Only(vec![1, 2, 3]));
        assert_eq!(v.update_surface(), 0);
        assert!(v.surface.building());
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v.edit.three_d = true;
        v.edit.label = 3;
        let (_, ax) = l.panes[0];
        v.pointer_down(&l, centre(ax).0, centre(ax).1, Button::Primary);
        v.pointer_up();
        v.wait_surface();
        assert!(!v.surface.building());
        let mut fresh = SurfaceMesher::new(
            v.seg.labels.dims(),
            v.seg.labels.affine,
            LabelSet::Only(vec![1, 2, 3]),
        );
        fresh.rebuild(&v.seg.labels);
        assert_eq!(
            v.surface.triangle_count(),
            fresh.triangle_count(),
            "edit during the build is included"
        );
        assert_ne!(v.surface.mesher.welded().indices.len(), sync);
    }

    #[test]
    fn large_volumes_update_3d_when_the_stroke_ends() {
        let (mut v, l) = setup();
        v.surface.set_background(true);
        let before = v.surface.generation();
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v.edit.three_d = true;
        let (_, ax) = l.panes[0];
        v.pointer_down(&l, centre(ax).0, centre(ax).1, Button::Primary);
        assert_eq!(v.update_surface(), 0, "deferred while painting");
        assert_eq!(v.surface.generation(), before);
        v.pointer_up();
        assert!(v.update_surface() > 0);
        assert!(v.surface.generation() > before);
    }

    #[test]
    fn half_detail_has_fewer_triangles() {
        let (mut v, _) = setup();
        assert!(
            v.surface.full_detail(),
            "the small phantom meshes at full resolution"
        );
        let full = v.surface.triangle_count();
        v.surface.set_full_detail(false);
        v.update_surface();
        // Built on a worker: the full surface stays until it is done.
        assert_eq!(v.surface.triangle_count(), full);
        assert!(!v.surface.full_detail());
        v.wait_surface();
        let half = v.surface.triangle_count();
        assert!(half * 2 < full && half > 0, "{half} vs {full}");
        v.surface.set_full_detail(true);
        v.update_surface();
        v.wait_surface();
        assert_eq!(v.surface.triangle_count(), full);
    }

    #[test]
    fn cycling_label_sets_wraps_around() {
        let (mut v, _) = setup();
        let mut seen = vec![v.surface.label_set().clone()];
        for _ in 0..4 {
            v.surface.cycle_labels(&[1, 2, 3]);
            seen.push(v.surface.label_set().clone());
        }
        use LabelSet::*;
        assert_eq!(
            seen,
            vec![
                NonZero,
                Only(vec![1]),
                Only(vec![2]),
                Only(vec![3]),
                NonZero
            ]
        );
    }

    #[test]
    fn identical_frames_are_not_rendered_twice() {
        let (v, l) = setup();
        let a = v.surface_image(l.surface).unwrap();
        let ptr = v.surface.last.borrow().as_ref().unwrap().1.rgba.as_ptr();
        let b = v.surface_image(l.surface).unwrap();
        assert_eq!(a.rgba, b.rgba);
        assert_eq!(
            v.surface.last.borrow().as_ref().unwrap().1.rgba.as_ptr(),
            ptr,
            "cached"
        );
    }
}

#[cfg(test)]
mod hidden {
    use vb_mesh::LabelSet;

    #[test]
    fn labels_hidden_in_the_table_leave_the_surface() {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        let all = v.surface.triangle_count();
        v.edit_label(1, |i| i.visible = false);
        assert_eq!(v.surface.label_set(), &LabelSet::Except(vec![1]));
        v.update_surface();
        let fewer = v.surface.triangle_count();
        assert!(fewer < all, "{fewer} < {all}");
        // Cycling skips the hidden label, and comes back to "all shown".
        v.surface.cycle_labels(&[1, 2, 3]);
        assert_eq!(v.surface.label_set(), &LabelSet::Only(vec![2]));
        v.surface.cycle_labels(&[1, 2, 3]);
        v.surface.cycle_labels(&[1, 2, 3]);
        assert_eq!(v.surface.label_set(), &LabelSet::Except(vec![1]));
        // Shown again: the whole surface is back.
        v.edit_label(1, |i| i.visible = true);
        assert_eq!(v.surface.label_set(), &LabelSet::NonZero);
        v.update_surface();
        assert_eq!(v.surface.triangle_count(), all);
    }
}

#[cfg(test)]
mod peel {
    use crate::layout::Layout;
    use vb_mesh::LabelSet;

    #[test]
    fn labels_hide_in_3d_only_and_come_back() {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        let palette = v.palette.clone();
        v.surface.toggle_3d(1);
        assert!(v.surface.hidden_in_3d(1));
        assert_eq!(v.surface.label_set(), &LabelSet::Except(vec![1]));
        // The slices are untouched.
        assert_eq!(v.palette, palette);
        v.edit_label(2, |i| i.visible = false);
        assert_eq!(v.surface.label_set(), &LabelSet::Except(vec![1, 2]));
        v.surface.show_all_3d();
        assert_eq!(v.surface.label_set(), &LabelSet::Except(vec![2]));
    }

    /// Hiding a label rebuilds the surface. On large volumes the rebuild
    /// runs in the background on a fresh mesher; it must not come back
    /// with the generation the 3D view cached its colours under, or the
    /// stale colours index past the new mesh and the app panics.
    #[test]
    fn hiding_a_label_with_a_background_build_renders_the_new_mesh() {
        let mut v = crate::viewer::tests::viewer();
        // The large-volume path: half resolution, built on a worker.
        v.surface.set_background(true);
        v.surface.set_full_detail(false);
        v.wait_surface();
        let r = Layout::new(1200, 900).surface;
        v.surface_image(r).unwrap();
        let before = v.surface.generation();
        v.surface.toggle_3d(1);
        v.update_surface();
        v.wait_surface();
        assert_ne!(v.surface.generation(), before);
        v.surface.camera.orbit(40.0, 10.0);
        v.surface_image(r).unwrap();
        // Back again, the same way.
        v.surface.show_all_3d();
        v.update_surface();
        v.wait_surface();
        v.surface.camera.orbit(-40.0, -10.0);
        v.surface_image(r).unwrap();
    }

    #[test]
    fn alt_click_peels_the_surface_under_the_pointer() {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        let l = Layout::new(1200, 900);
        let r = l.surface;
        let frame = v.surface_image(r).unwrap();
        assert!(frame.width > 0);
        // A pixel showing the surface, and its label.
        let (x, y, label) = {
            let last = v.surface.last.borrow();
            let f = &last.as_ref().unwrap().1;
            let (cx, cy) = (r.w / 2, r.h / 2);
            (cx, cy, f.label_at(cx, cy).unwrap())
        };
        assert_ne!(label, 0);
        let (px, py) = ((r.x + x) as f64, (r.y + y) as f64);
        let cursor = v.cursor;
        assert!(v.surface_down(&l, px, py, crate::Button::Primary, crate::Mods { alt: true, shift: false }));
        assert_eq!(v.surface_up(), Some(true));
        assert!(v.surface.hidden_in_3d(label));
        assert_eq!(v.cursor, cursor, "a peel does not move the crosshair");
    }

    #[test]
    fn zoom_steps_through_fixed_sizes() {
        let mut v = crate::viewer::tests::viewer();
        assert!((v.surface.zoom() - 1.0).abs() < 1e-9);
        v.surface.zoom_step(1);
        assert!((v.surface.zoom() - 1.5).abs() < 1e-9);
        v.surface.zoom_step(-1);
        v.surface.zoom_step(-1);
        assert!((v.surface.zoom() - 0.75).abs() < 1e-9);
        v.surface.reset_camera();
        assert!((v.surface.zoom() - 1.0).abs() < 1e-9);
    }
}

#[cfg(test)]
mod smooth {
    use crate::layout::Layout;

    #[test]
    fn a_slow_view_turns_at_half_resolution_and_settles_sharp() {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        let l = Layout::new(1200, 900);
        let r = l.surface;
        let full = v.surface_image(r).unwrap();
        assert_eq!((full.width, full.height), (r.w, r.h));
        v.surface.slow.set(true);
        let (x, y) = ((r.x + r.w / 2) as f64, (r.y + r.h / 2) as f64);
        assert!(v.surface_down(&l, x, y, crate::Button::Primary, crate::Mods::default()));
        v.surface_drag(x + 30.0, y);
        let turning = v.surface_image(r).unwrap();
        assert_eq!(
            (turning.width, turning.height),
            (r.w.div_ceil(2), r.h.div_ceil(2))
        );
        v.surface_up();
        let settled = v.surface_image(r).unwrap();
        assert_eq!((settled.width, settled.height), (r.w, r.h));
    }

    #[test]
    fn wheel_zoom_keeps_the_crosshair_under_the_pointer() {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        let l = Layout::new(1200, 900);
        let r = l.surface;
        let (px, py, _) = v.surface.camera.project(v.cursor, r.w, r.h);
        let (x, y) = (r.x as f64 + px, r.y as f64 + py);
        let radius = v.surface.camera.radius;
        assert!(v.surface_scroll(&l, x, y, 3));
        assert!(v.surface.camera.radius < radius);
        let (qx, qy, _) = v.surface.camera.project(v.cursor, r.w, r.h);
        assert!((qx - px).abs() < 1e-6 && (qy - py).abs() < 1e-6);
    }
}

#[cfg(test)]
mod bench {
    /// FreeSurfer-sized hemispheres (ico7: 163 842 vertices, 327 680
    /// triangles each, as `lh.pial` / `rh.pial` are), turned on the card
    /// at a pane's size and at Retina's twice that: where each frame's
    /// time goes (`vb_mesh::stage`, the parts `VOXELBASE_FRAMES` logs).
    #[test]
    #[ignore]
    fn freesurfer_sized_parts() {
        vb_mesh::use_gpu(true);
        if !vb_mesh::on_gpu() {
            eprintln!("no graphics card");
            return;
        }
        let dir = std::env::temp_dir().join(format!("vb-fs-bench-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (v, f) = ico(7);
        let paths: Vec<_> = [("lh.pial", -38.0f32), ("rh.pial", 38.0)]
            .into_iter()
            .map(|(n, dx)| {
                // A wrinkled half-brain: stretched front to back, bumpy.
                let pos: Vec<[f32; 3]> = v
                    .iter()
                    .map(|q| {
                        let r = 1.0 + 0.06 * (q[0] * 23.0).sin() * (q[1] * 19.0).sin() * (q[2] * 17.0).sin();
                        [dx + 34.0 * q[0] * r, 80.0 * q[1] * r, 60.0 * q[2] * r]
                    })
                    .collect();
                let p = dir.join(n);
                write(&p, &pos, &f);
                p
            })
            .collect();
        let mut viewer = crate::open::open_meshes(&paths).unwrap().viewer;
        viewer.surface.shown = true;
        vb_mesh::stage::collect(true);
        for (w, h) in [(530, 740), (1060, 1480)] {
            let r = crate::layout::Rect { x: 0, y: 0, w, h };
            for see_through in [false, true] {
                viewer.set_opacity_3d(see_through.then_some(0.4));
                let _ = viewer.surface_image(r);
                let _ = vb_mesh::stage::take();
                // Turning, as a drag does.
                viewer.surface.drag = Some(((0.0, 0.0), (1.0, 0.0), true));
                viewer.surface.solo.grip = crate::solo3d::Grip::Turn;
                let n = 20;
                let t = std::time::Instant::now();
                for _ in 0..n {
                    viewer.surface.camera.yaw += 0.03;
                    let _ = viewer.surface_image(r);
                }
                let total = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
                viewer.surface.drag = None;
                let mut parts: Vec<(&str, f64)> = Vec::new();
                for (k, ms) in vb_mesh::stage::take() {
                    match parts.iter_mut().find(|p| p.0 == k) {
                        Some(p) => p.1 += ms,
                        None => parts.push((k, ms)),
                    }
                }
                let parts: Vec<String> = parts.iter().map(|(k, ms)| format!("{k} {:.1}", ms / n as f64)).collect();
                eprintln!(
                    "{w}×{h} · {} · {total:.1} ms per frame · {}",
                    if see_through { "opacity 0.4" } else { "solid" },
                    parts.join(" · ")
                );
            }
        }
        vb_mesh::stage::collect(false);
        vb_mesh::use_gpu(false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A unit icosphere, `n` times subdivided.
    fn ico(n: u32) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
        let t = (1.0 + 5f32.sqrt()) / 2.0;
        let mut v: Vec<[f32; 3]> = [
            [-1.0, t, 0.0], [1.0, t, 0.0], [-1.0, -t, 0.0], [1.0, -t, 0.0],
            [0.0, -1.0, t], [0.0, 1.0, t], [0.0, -1.0, -t], [0.0, 1.0, -t],
            [t, 0.0, -1.0], [t, 0.0, 1.0], [-t, 0.0, -1.0], [-t, 0.0, 1.0],
        ]
        .to_vec();
        let mut f: Vec<[u32; 3]> = vec![
            [0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4],
            [11, 10, 2], [10, 7, 6], [7, 1, 8], [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8],
            [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1],
        ];
        for _ in 0..n {
            let mut mid = std::collections::HashMap::new();
            let mut at = |a: u32, b: u32, v: &mut Vec<[f32; 3]>| {
                *mid.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    let (p, q) = (v[a as usize], v[b as usize]);
                    v.push([(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, (p[2] + q[2]) / 2.0]);
                    v.len() as u32 - 1
                })
            };
            f = f
                .iter()
                .flat_map(|&[a, b, c]| {
                    let (ab, bc, ca) = (at(a, b, &mut v), at(b, c, &mut v), at(c, a, &mut v));
                    [[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]
                })
                .collect();
        }
        for p in &mut v {
            let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            *p = p.map(|x| x / l);
        }
        (v, f)
    }

    /// A FreeSurfer triangle surface file.
    fn write(path: &std::path::Path, v: &[[f32; 3]], f: &[[u32; 3]]) {
        let mut b = vec![0xFF, 0xFF, 0xFE];
        b.extend_from_slice(b"created by bench\n\n");
        b.extend_from_slice(&(v.len() as i32).to_be_bytes());
        b.extend_from_slice(&(f.len() as i32).to_be_bytes());
        for p in v {
            for x in p {
                b.extend_from_slice(&x.to_be_bytes());
            }
        }
        for t in f {
            for k in t {
                b.extend_from_slice(&(*k as i32).to_be_bytes());
            }
        }
        std::fs::write(path, b).unwrap();
    }

    /// A real segmentation (the rim of target/real-data) through the
    /// viewer, as the app draws it: the CPU against the graphics card,
    /// solid and see-through (board GPU3D).
    #[test]
    #[ignore]
    fn real_surface_on_the_card() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/real-data/rim_auto.nii.gz");
        if !file.exists() {
            eprintln!("no {}: skipped", file.display());
            return;
        }
        let image = vb_core::nifti::read_volume(&file).unwrap();
        let labels = vb_core::nifti::read_labels(&file).unwrap();
        let mut v = crate::viewer::Viewer::new(image, Some(labels));
        v.update_surface();
        v.wait_surface();
        let r = crate::layout::Rect {
            x: 0,
            y: 0,
            w: 1060,
            h: 740,
        };
        for see_through in [false, true] {
            v.set_opacity_3d(see_through.then_some(0.4));
            let mut shots = Vec::new();
            for gpu in [false, true] {
                vb_mesh::use_gpu(gpu);
                if gpu && !vb_mesh::on_gpu() {
                    eprintln!("no graphics card");
                    return;
                }
                let yaw = v.surface.camera.yaw;
                let _ = v.surface_image(r);
                let t = std::time::Instant::now();
                for i in 0..20 {
                    v.surface.camera.yaw = yaw + 0.03 * (i + 1) as f64;
                    let _ = v.surface_image(r);
                }
                let ms = t.elapsed().as_secs_f64() * 1000.0 / 20.0;
                v.surface.camera.yaw = yaw;
                shots.push(v.surface_image(r).unwrap());
                eprintln!(
                    "{} · {} · tris {} · {ms:.1} ms per frame",
                    if gpu { "gpu" } else { "cpu" },
                    if see_through { "opacity 0.4" } else { "solid" },
                    v.surface.triangle_count()
                );
            }
            // For the eye: target/gpu3d/{cpu,gpu}-{solid,opacity}.png.
            let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/gpu3d");
            let look = if see_through { "opacity" } else { "solid" };
            for (who, shot) in ["cpu", "gpu"].iter().zip(&shots) {
                shot.save_png(out.join(format!("{who}-{look}.png"))).unwrap();
            }
            let (a, b) = (&shots[0], &shots[1]);
            let n = (a.width * a.height) as usize;
            let off = (0..n)
                .filter(|&i| (0..3).any(|k| (a.rgba[4 * i + k] as i32 - b.rgba[4 * i + k] as i32).abs() > 2))
                .count();
            eprintln!("pixels off by more than 2 levels: {off} of {n}");
            assert!(off <= n / 100);
        }
        vb_mesh::use_gpu(false);
    }

    #[test]
    #[ignore]
    fn surface_render_time() {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        let r = crate::layout::Rect {
            x: 0,
            y: 0,
            w: 1060,
            h: 740,
        };
        // The CPU, then the graphics card (board GPU3D G0).
        for gpu in [false, true] {
            vb_mesh::use_gpu(gpu);
            if gpu && !vb_mesh::on_gpu() {
                eprintln!("no graphics card");
                break;
            }
            let _ = v.surface_image(r);
            let t = std::time::Instant::now();
            for i in 0..30 {
                v.surface.camera.yaw += 0.02 * i as f64;
                let _ = v.surface_image(r);
            }
            eprintln!(
                "{} · tris {} · {:.1} ms per frame",
                if gpu { "gpu" } else { "cpu" },
                v.surface.triangle_count(),
                t.elapsed().as_secs_f64() * 1000.0 / 30.0
            );
        }
        vb_mesh::use_gpu(false);
    }
}

/// The knife's ring (dots), needle (a line) and the needle's head (a disc)
/// over the 3D frame, in white. `lit`: the handle under the pointer or
/// held, drawn larger and brighter with a halo (at the ring's dot nearest
/// `at`, or round the head), the other one dimmed, as a dot strip lights
/// the dot under the pointer.
fn draw_handles(
    img: &mut Image,
    hd: &crate::knife::Handles,
    side: f64,
    lit: Option<crate::knife::KnifeHit>,
    at: (f64, f64),
) {
    use crate::knife::KnifeHit;
    let (w, h) = (img.width as i64, img.height as i64);
    let mut put = |x: f64, y: f64, a: f32| {
        let (x, y) = (x.round() as i64, y.round() as i64);
        if x < 0 || y < 0 || x >= w || y >= h || a <= 0.0 {
            return;
        }
        let i = 4 * (y * w + x) as usize;
        for k in 0..3 {
            let v = img.rgba[i + k] as f32;
            img.rgba[i + k] = (v + (244.0 - v) * a.min(1.0)) as u8;
        }
    };
    // A disc of radius `r`, or with `ring` a circle line `ring` px wide.
    let shape = |put: &mut dyn FnMut(f64, f64, f32), cx: f64, cy: f64, r: f64, ring: Option<f64>, a: f32| {
        let n = r.ceil() as i64 + 2;
        for dy in -n..=n {
            for dx in -n..=n {
                let d = ((dx * dx + dy * dy) as f64).sqrt();
                let cover = match ring {
                    None => (r + 0.5 - d).clamp(0.0, 1.0),
                    Some(t) => (t / 2.0 + 0.5 - (d - r).abs()).clamp(0.0, 1.0),
                };
                if cover > 0.0 {
                    put(cx + dx as f64, cy + dy as f64, cover as f32 * a);
                }
            }
        }
    };
    let dot = (side / 260.0).clamp(1.0, 2.5);
    let (ring_a, needle_a) = match lit {
        Some(KnifeHit::Ring) => (1.0, 0.35),
        Some(KnifeHit::Needle) => (0.35, 1.0),
        None => (0.75, 0.8),
    };
    let ring_dot = if lit == Some(KnifeHit::Ring) { dot * 1.5 } else { dot };
    for &(x, y) in &hd.ring {
        shape(&mut put, x, y, ring_dot, None, ring_a);
    }
    let (c, t) = (hd.centre, hd.head);
    let len = (t.0 - c.0).hypot(t.1 - c.1);
    let steps = len.ceil() as usize;
    for k in 0..steps {
        let f = k as f64 / steps.max(1) as f64;
        put(c.0 + (t.0 - c.0) * f, c.1 + (t.1 - c.1) * f, needle_a);
    }
    let head = if lit == Some(KnifeHit::Needle) { dot * 2.6 } else { dot * 2.0 };
    shape(&mut put, t.0, t.1, head, None, needle_a);
    // The halo: round the ring's dot nearest the pointer, or the head.
    let halo = match lit {
        Some(KnifeHit::Ring) => hd
            .ring
            .iter()
            .copied()
            .min_by(|p, q| {
                let d = |p: (f64, f64)| (p.0 - at.0).hypot(p.1 - at.1);
                d(*p).total_cmp(&d(*q))
            })
            .map(|p| (p, ring_dot * 3.0)),
        Some(KnifeHit::Needle) => Some((t, head * 2.0)),
        None => None,
    };
    if let Some((p, r)) = halo {
        shape(&mut put, p.0, p.1, r, Some(dot.max(1.5)), 0.35);
    }
}
