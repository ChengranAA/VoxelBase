//! Regions drawn on a FreeSurfer surface (boards I3DFlatmap 02,
//! I3DRoiMotion, I3DParc, I3DConflicts 4, 6, 7, 10, 13–16, 21).
//!
//! A region belongs to its hemisphere: it is kept on the hemisphere's
//! white surface (else pial) and shows on every shape of it, since all
//! share their vertices. The brush paints the vertices within its radius,
//! measured along the white surface; the lasso takes the vertices seen
//! inside it; erasing is the brush card's ERASE, as on the slices. While
//! drawing, the chosen region's outline marches and the rest of the map
//! breathes darker every four beats, so the statistics under it are never
//! painted over (MOTION: OFF / PEN / ON).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use crate::meshes::{MeshLayer, ROI_COLORS, Roi};
use crate::source3d::{FsSurface, Hemi, fs_kind};
use crate::{Rect, Viewer};

/// Each vertex's neighbours, shared.
type Neighbours = Arc<Vec<Vec<u32>>>;

/// Which vertices lie on a parcellation's borders, shared.
type Borders = Arc<Vec<bool>>;

/// When the chosen region moves (board I3DRoiMotion; I3DConflicts 16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoiMotion {
    Off,
    /// Only while a brush or the lasso is held.
    #[default]
    Pen,
    On,
}

impl RoiMotion {
    pub const ALL: [RoiMotion; 3] = [RoiMotion::Off, RoiMotion::Pen, RoiMotion::On];

    pub fn word(self) -> &'static str {
        match self {
            RoiMotion::Off => "OFF",
            RoiMotion::Pen => "PEN",
            RoiMotion::On => "ON",
        }
    }
}

/// One step back: a region as it was.
#[derive(Debug, Clone)]
struct Step {
    mesh: usize,
    roi: usize,
    inside: Vec<bool>,
    /// The step made the region: undoing it takes the region away.
    made: bool,
    at: Instant,
}

/// The regions' drawing state.
pub struct SurfaceRois {
    /// The region being drawn into: (mesh, region).
    pub current: Option<(usize, usize)>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    pub motion: RoiMotion,
    /// Motion is reduced or off on this machine: nothing moves.
    pub reduced: bool,
    /// The clock the march and the breath run on.
    pub since: Instant,
    /// A stroke under way: the region before it.
    stroke: Option<Step>,
    /// Neighbours per vertex, by surface file.
    adjacency: RefCell<Vec<(PathBuf, usize, Neighbours)>>,
    /// The parcellations (.annot) whose borders are drawn: the ATLAS
    /// group's eyes on a surface (board I3DConflicts 5).
    pub annot_shown: Vec<PathBuf>,
    /// Border vertices of each shown parcellation, by file and size.
    annot_edges: RefCell<Vec<(PathBuf, usize, Borders)>>,
    /// When the segmentation was last painted (undo picks the later).
    pub seg_painted: Option<Instant>,
    /// The lasso being drawn over the 3D pane (pane pixels).
    pub lasso: Vec<(f64, f64)>,
    /// The open surfaces whose saved regions were looked for (issue #46).
    restored: u64,
}

impl Default for SurfaceRois {
    fn default() -> Self {
        Self {
            current: None,
            undo: Vec::new(),
            redo: Vec::new(),
            motion: RoiMotion::default(),
            reduced: false,
            since: Instant::now(),
            stroke: None,
            adjacency: RefCell::new(Vec::new()),
            annot_shown: Vec::new(),
            annot_edges: RefCell::new(Vec::new()),
            seg_painted: None,
            restored: 0,
            lasso: Vec::new(),
        }
    }
}

/// How regions are drawn in a frame: the chosen one's march and the
/// breath around it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RoiLook {
    /// The chosen region (mesh, region).
    pub chosen: Option<(usize, usize)>,
    /// Where the march is, 0..1 of a dot's pitch (None: still).
    pub march: Option<f32>,
    /// How dark outside the chosen region, 0..0.62.
    pub dim: f32,
}

/// The pitch of an outline's dots, mm.
pub const DOT_PITCH: f32 = 3.0;

/// A colour `k` darker.
fn darker(c: [u8; 3], k: f32) -> [u8; 3] {
    c.map(|v| (f32::from(v) * (1.0 - k)).round() as u8)
}

/// Whether an outline vertex at `p` is on a dot of a line marching by
/// `phase` (0..1 of a pitch): dots along the line, gaps between, so the
/// colour under the gaps shows.
pub fn on_dot(p: [f32; 3], phase: f32) -> bool {
    let s = (p[0] + p[1] + p[2]) / 3f32.sqrt() / DOT_PITCH - phase;
    s - s.floor() < 0.5
}

/// A region's file name for drawn region `n`.
fn roi_name(n: usize) -> String {
    format!("roi{n}.label")
}

/// Where VoxelBase keeps a subject's regions: `<subject>/voxelbase/`,
/// beside `surf/` and never in FreeSurfer's own `label/` (board
/// I3DConflicts 21).
pub fn own_dir(surface: &Path) -> PathBuf {
    match surface.parent() {
        Some(surf) if surf.file_name().is_some_and(|n| n == "surf") => surf
            .parent()
            .map_or_else(|| surf.join("voxelbase"), |s| s.join("voxelbase")),
        Some(d) => d.join("voxelbase"),
        None => PathBuf::from("voxelbase"),
    }
}

/// A FreeSurfer `.label`'s vertices and their positions (tkReg mm).
pub fn read_label(path: &Path) -> Option<Vec<(usize, [f32; 3])>> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines().filter(|l| !l.starts_with('#'));
    let count: usize = lines.next()?.trim().parse().ok()?;
    let mut out = Vec::with_capacity(count);
    for l in lines.take(count) {
        let w: Vec<&str> = l.split_whitespace().collect();
        let v = w.first()?.parse().ok()?;
        let p = [1, 2, 3].map(|k| w.get(k).and_then(|x| x.parse().ok()).unwrap_or(f32::NAN));
        out.push((v, p));
    }
    (out.len() == count).then_some(out)
}

/// A FreeSurfer `.label`: vertex, x, y, z (tkReg mm), value.
pub fn label_text(roi: &Roi, positions: &[[f32; 3]]) -> String {
    let mut s = String::from("#!ascii label  , from VoxelBase  vox2ras=TkReg\n");
    s.push_str(&format!("{}\n", roi.count()));
    for (i, _) in roi.inside.iter().enumerate().filter(|x| *x.1) {
        let p = positions.get(i).copied().unwrap_or_default();
        s.push_str(&format!("{i} {:.3} {:.3} {:.3} 0.0000000000\n", p[0], p[1], p[2]));
    }
    s
}

/// Neighbours of each vertex.
pub fn adjacency(n: usize, indices: &[u32]) -> Vec<Vec<u32>> {
    let mut adj: Vec<Vec<u32>> = vec![Vec::new(); n];
    for t in indices.as_chunks::<3>().0 {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if (a as usize) < n && (b as usize) < n {
                adj[a as usize].push(b);
                adj[b as usize].push(a);
            }
        }
    }
    for l in &mut adj {
        l.sort_unstable();
        l.dedup();
    }
    adj
}

/// Vertices reached from `start` along the mesh while within `radius` mm
/// of it (straight-line, so a brush does not jump across a sulcus to the
/// other bank unless the bank is reached along the surface).
pub fn within(adj: &[Vec<u32>], pos: &[[f32; 3]], start: usize, radius: f32) -> Vec<usize> {
    let p0 = pos[start];
    let r2 = radius * radius;
    let d2 = |q: [f32; 3]| (q[0] - p0[0]).powi(2) + (q[1] - p0[1]).powi(2) + (q[2] - p0[2]).powi(2);
    let mut seen = vec![false; pos.len()];
    let mut out = vec![start];
    seen[start] = true;
    let mut k = 0;
    while k < out.len() {
        let v = out[k];
        k += 1;
        for &u in &adj[v] {
            let u = u as usize;
            if !seen[u] && d2(pos[u]) <= r2 {
                seen[u] = true;
                out.push(u);
            }
        }
    }
    out
}

/// The connected vertices from `start` where `keep` holds.
pub fn flood(adj: &[Vec<u32>], start: usize, keep: impl Fn(usize) -> bool) -> Vec<bool> {
    let mut inside = vec![false; adj.len()];
    if start >= adj.len() || !keep(start) {
        return inside;
    }
    let mut stack = vec![start];
    inside[start] = true;
    while let Some(v) = stack.pop() {
        for &u in &adj[v] {
            let u = u as usize;
            if !inside[u] && keep(u) {
                inside[u] = true;
                stack.push(u);
            }
        }
    }
    inside
}

/// Whether (`x`, `y`) is inside the polygon.
pub fn in_polygon(poly: &[(f64, f64)], x: f64, y: f64) -> bool {
    let mut c = false;
    let n = poly.len();
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            c = !c;
        }
        j = i;
    }
    c
}

/// Of the suprathreshold vertices, the share inside (CAPT), and of the
/// region's, the share above threshold (ABOVE): board I3DConflicts 15.
pub fn capt_above(inside: &[bool], above: &[bool]) -> (f32, f32) {
    let mut a = 0usize;
    let mut r = 0usize;
    let mut both = 0usize;
    for (i, x) in inside.iter().enumerate() {
        let up = above.get(i).copied().unwrap_or(false);
        a += usize::from(up);
        r += usize::from(*x);
        both += usize::from(up && *x);
    }
    let f = |n: usize, d: usize| if d == 0 { 0.0 } else { n as f32 / d as f32 };
    (f(both, a), f(both, r))
}

impl Viewer {
    /// The mesh a hemisphere's regions live on: its white surface, else
    /// pial, else `m` itself (same vertices).
    pub fn roi_home(&self, m: usize) -> usize {
        let Some((h, _)) = fs_kind(&self.meshes[m].file_name()) else {
            return m;
        };
        let n = self.meshes[m].vertices();
        for k in [FsSurface::White, FsSurface::Pial] {
            if let Some(i) = self
                .meshes
                .iter()
                .position(|x| fs_kind(&x.file_name()) == Some((h, k)) && x.vertices() == n)
            {
                return i;
            }
        }
        m
    }

    /// The meshes of `m`'s hemisphere (same vertices): their regions show
    /// on each other.
    pub fn roi_siblings(&self, m: usize) -> Vec<usize> {
        let Some((h, _)) = fs_kind(&self.meshes[m].file_name()) else {
            return vec![m];
        };
        let n = self.meshes[m].vertices();
        (0..self.meshes.len())
            .filter(|&i| {
                fs_kind(&self.meshes[i].file_name()).is_some_and(|(x, _)| x == h)
                    && self.meshes[i].vertices() == n
            })
            .collect()
    }

    /// White and pial of `m`'s hemisphere, when both are loaded: a region
    /// fills the ribbon between them on slices (board I3DConflicts 18).
    pub fn roi_ribbon(&self, m: usize) -> Option<(usize, usize)> {
        let (h, _) = fs_kind(&self.meshes[m].file_name())?;
        let n = self.meshes[m].vertices();
        let find = |k| {
            self.meshes
                .iter()
                .position(|x| fs_kind(&x.file_name()) == Some((h, k)) && x.vertices() == n)
        };
        Some((find(FsSurface::White)?, find(FsSurface::Pial)?))
    }

    fn adjacency_of(&self, m: usize) -> Arc<Vec<Vec<u32>>> {
        let mesh = &self.meshes[m];
        let mut cache = self.surface_rois.adjacency.borrow_mut();
        if let Some((_, _, a)) = cache
            .iter()
            .find(|(p, n, _)| *p == mesh.path && *n == mesh.vertices())
        {
            return a.clone();
        }
        let a = Arc::new(adjacency(mesh.vertices(), &mesh.chunk.indices));
        cache.push((mesh.path.clone(), mesh.vertices(), a.clone()));
        a
    }

    /// The FreeSurfer vertex drawn nearest to `p` (mm) in 3D, within 3 mm:
    /// (mesh, vertex).
    pub fn surface_vertex_at(&self, p: [f64; 3]) -> Option<(usize, usize)> {
        if self.morphing() {
            return self.morph_vertex(p).filter(|x| x.2 < 3.0).map(|x| (x.0, x.1));
        }
        self.meshes
            .iter()
            .enumerate()
            .filter(|(_, m)| fs_kind(&m.file_name()).is_some() && m.visible && self.mesh_in_source(m))
            .filter_map(|(i, m)| m.nearest_vertex(p).map(|(v, d)| (i, v, d)))
            .filter(|x| x.2 < 3.0)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|x| (x.0, x.1))
    }

    /// The vertex nearest the crosshair on a surface in image space
    /// (white, pial): (mesh, vertex).
    pub fn crosshair_vertex(&self) -> Option<(usize, usize)> {
        self.meshes
            .iter()
            .enumerate()
            .filter(|(_, m)| fs_kind(&m.file_name()).is_some() && m.in_slices && m.placed())
            .filter_map(|(i, m)| m.nearest_vertex(self.cursor).map(|(v, d)| (i, v, d)))
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .filter(|x| x.2 < 5.0)
            .map(|x| (x.0, x.1))
    }

    /// Every region on the open surfaces.
    fn roi_count(&self) -> usize {
        self.meshes.iter().map(|m| m.rois.len()).sum()
    }

    /// A new region on `home`, chosen; returns its index.
    pub fn new_surface_roi(&mut self, home: usize, name: Option<String>, inside: Vec<bool>) -> usize {
        let k = self.roi_count();
        let mut n = k + 1;
        let taken = |s: &str, v: &Viewer| v.meshes.iter().any(|m| m.rois.iter().any(|r| r.name == s));
        let name = name.unwrap_or_else(|| {
            while taken(&roi_name(n), self) {
                n += 1;
            }
            roi_name(n)
        });
        let mesh = &mut self.meshes[home];
        let mut roi = Roi::new(name, inside, &mesh.chunk.indices, ROI_COLORS[k % ROI_COLORS.len()]);
        roi.dirty = true;
        mesh.rois.push(roi);
        let r = mesh.rois.len() - 1;
        self.surface_rois.current = Some((home, r));
        self.surface_rois.undo.push(Step {
            mesh: home,
            roi: r,
            inside: vec![false; self.meshes[home].vertices()],
            made: true,
            at: Instant::now(),
        });
        self.surface_rois.redo.clear();
        self.meshes_generation += 1;
        r
    }

    /// The region to draw into on `home`: the chosen one if it is there,
    /// else a new one.
    fn roi_into(&mut self, home: usize) -> usize {
        match self.surface_rois.current {
            Some((m, r)) if m == home && r < self.meshes[m].rois.len() => r,
            _ => {
                let n = self.meshes[home].vertices();
                self.new_surface_roi(home, None, vec![false; n])
            }
        }
    }

    /// Choose a region to draw into.
    pub fn choose_surface_roi(&mut self, mesh: usize, roi: usize) {
        if mesh < self.meshes.len() && roi < self.meshes[mesh].rois.len() {
            self.surface_rois.current = Some((mesh, roi));
            self.meshes_generation += 1;
        }
    }

    /// A press of the brush or lasso on the surface starts a stroke.
    pub fn begin_roi_stroke(&mut self) {
        self.surface_rois.stroke = None;
    }

    fn snapshot(&mut self, mesh: usize, roi: usize) {
        if self.surface_rois.stroke.is_none() {
            self.surface_rois.stroke = Some(Step {
                mesh,
                roi,
                inside: self.meshes[mesh].rois[roi].inside.clone(),
                made: false,
                at: Instant::now(),
            });
        }
    }

    /// The stroke ends: one step back for all of it.
    pub fn end_roi_stroke(&mut self) {
        if let Some(mut s) = self.surface_rois.stroke.take() {
            let now = &self.meshes[s.mesh].rois[s.roi].inside;
            if *now != s.inside {
                s.at = Instant::now();
                self.surface_rois.undo.push(s);
                self.surface_rois.redo.clear();
            }
        }
    }

    /// Paint (or erase) the region at the surface point `p` with the
    /// brush's radius. Returns whether anything changed.
    pub fn paint_surface_roi(&mut self, p: [f64; 3], erase: bool) -> bool {
        let Some((m, v)) = self.surface_vertex_at(p) else {
            return false;
        };
        let home = self.roi_home(m);
        if erase && self.surface_rois.current.is_none_or(|(x, _)| x != home) {
            return false;
        }
        let r = self.roi_into(home);
        self.snapshot(home, r);
        let adj = self.adjacency_of(home);
        let radius = self.edit.radius_mm.max(0.5) as f32;
        let hit = within(&adj, &self.meshes[home].chunk.positions, v, radius);
        let mesh = &mut self.meshes[home];
        let roi = &mut mesh.rois[r];
        let mut changed = false;
        for i in hit {
            if roi.inside[i] == erase {
                roi.inside[i] = !erase;
                changed = true;
            }
        }
        if changed {
            roi.outline(&mesh.chunk.indices);
            roi.dirty = true;
            self.meshes_generation += 1;
        }
        changed
    }

    /// Put the vertices `ids` of mesh `m` into the chosen region (or a new
    /// one), or take them out: one step back. Returns how many changed.
    pub fn mark_surface_roi(&mut self, m: usize, ids: &[usize], erase: bool) -> usize {
        if m >= self.meshes.len() {
            return 0;
        }
        let home = self.roi_home(m);
        if erase && self.surface_rois.current.is_none_or(|(x, _)| x != home) {
            return 0;
        }
        let r = self.roi_into(home);
        self.begin_roi_stroke();
        self.snapshot(home, r);
        let mesh = &mut self.meshes[home];
        let roi = &mut mesh.rois[r];
        let mut changed = 0;
        for &i in ids {
            if i < roi.inside.len() && roi.inside[i] == erase {
                roi.inside[i] = !erase;
                changed += 1;
            }
        }
        if changed > 0 {
            roi.outline(&mesh.chunk.indices);
            roi.dirty = true;
            self.meshes_generation += 1;
        }
        self.end_roi_stroke();
        changed
    }

    /// The lasso closed over the 3D pane `rect`: the vertices seen inside
    /// it (the first layer only) join the region, or leave it.
    pub fn lasso_surface_roi(&mut self, poly: &[(f64, f64)], rect: Rect, erase: bool) -> usize {
        if poly.len() < 3 {
            return 0;
        }
        let cam = self.surface.camera;
        // What is drawn: the strip's shapes, or the meshes themselves.
        let drawn: Vec<(usize, Vec<[f32; 3]>)> = if self.morphing() {
            self.morph_drawn().iter().map(|d| (d.mesh, d.chunk.positions.clone())).collect()
        } else {
            self.meshes
                .iter()
                .enumerate()
                .filter(|(_, m)| fs_kind(&m.file_name()).is_some() && m.visible && self.mesh_in_source(m))
                .map(|(i, m)| (i, m.chunk.positions.clone()))
                .collect()
        };
        let depth = self.surface.last.borrow().as_ref().map(|(_, f)| (f.width, f.depth.clone()));
        let mut total = 0;
        for (m, pos) in drawn {
            let home = self.roi_home(m);
            let mut hit = Vec::new();
            for (i, p) in pos.iter().enumerate() {
                let (x, y, z) = cam.project(p.map(f64::from), rect.w, rect.h);
                if !in_polygon(poly, x, y) {
                    continue;
                }
                // Seen: not behind what the last frame drew there.
                let seen = depth.as_ref().is_none_or(|(fw, d)| {
                    let k = *fw as f64 / rect.w.max(1) as f64;
                    let (px, py) = ((x * k) as i64, (y * k) as i64);
                    let w = *fw as i64;
                    px < 0
                        || py < 0
                        || px >= w
                        || d.get((py * w + px) as usize).is_none_or(|&dz| f64::from(dz) >= z - 1.5)
                });
                if seen {
                    hit.push(i);
                }
            }
            if hit.is_empty() {
                continue;
            }
            if erase && self.surface_rois.current.is_none_or(|(x, _)| x != home) {
                continue;
            }
            let r = self.roi_into(home);
            self.begin_roi_stroke();
            self.snapshot(home, r);
            let mesh = &mut self.meshes[home];
            let roi = &mut mesh.rois[r];
            for i in hit {
                if i < roi.inside.len() && roi.inside[i] == erase {
                    roi.inside[i] = !erase;
                    total += 1;
                }
            }
            roi.outline(&mesh.chunk.indices);
            roi.dirty = true;
            self.end_roi_stroke();
        }
        if total > 0 {
            self.meshes_generation += 1;
        }
        total
    }

    /// Whether the last edit was a region's (so ⌘Z takes it back first).
    pub fn roi_undo_first(&self) -> bool {
        self.surface_rois
            .undo
            .last()
            .is_some_and(|s| self.surface_rois.seg_painted.is_none_or(|t| s.at >= t))
    }

    /// Whether the last undo was a region's.
    pub fn roi_redo_first(&self) -> bool {
        self.surface_rois
            .redo
            .last()
            .is_some_and(|s| self.surface_rois.seg_painted.is_none_or(|t| s.at >= t))
    }

    fn swap_step(&mut self, s: Step) -> Step {
        let mesh = &mut self.meshes[s.mesh];
        let back = Step {
            inside: mesh.rois.get(s.roi).map(|r| r.inside.clone()).unwrap_or_default(),
            at: Instant::now(),
            ..s.clone()
        };
        if let Some(r) = mesh.rois.get_mut(s.roi) {
            r.inside = s.inside;
            r.outline(&mesh.chunk.indices);
            r.dirty = true;
        }
        self.meshes_generation += 1;
        back
    }

    /// Take back the last region edit.
    pub fn undo_surface_roi(&mut self) -> bool {
        let Some(s) = self.surface_rois.undo.pop() else {
            return false;
        };
        if s.made && s.roi < self.meshes[s.mesh].rois.len() {
            // The region goes; it comes back on redo.
            let r = self.meshes[s.mesh].rois.remove(s.roi);
            self.surface_rois.redo.push(Step {
                inside: r.inside,
                at: s.at,
                ..s
            });
            if self.surface_rois.current == Some((s.mesh, s.roi)) {
                self.surface_rois.current = None;
            }
            self.meshes_generation += 1;
            return true;
        }
        let back = self.swap_step(s);
        self.surface_rois.redo.push(back);
        true
    }

    pub fn redo_surface_roi(&mut self) -> bool {
        let Some(s) = self.surface_rois.redo.pop() else {
            return false;
        };
        if s.made {
            let k = self.roi_count();
            let mesh = &mut self.meshes[s.mesh];
            let mut roi = Roi::new(roi_name(k + 1), s.inside.clone(), &mesh.chunk.indices, ROI_COLORS[k % ROI_COLORS.len()]);
            roi.dirty = true;
            let at = s.roi.min(mesh.rois.len());
            mesh.rois.insert(at, roi);
            self.surface_rois.current = Some((s.mesh, at));
            self.surface_rois.undo.push(Step {
                inside: vec![false; s.inside.len()],
                ..s
            });
            self.meshes_generation += 1;
            return true;
        }
        let back = self.swap_step(s);
        self.surface_rois.undo.push(back);
        true
    }

    /// The regions VoxelBase saved for the open subject (`<subject>/
    /// voxelbase/lh.roi1.label` …) come back with its surfaces (issue
    /// #46), each on the surface it was drawn on: only when every vertex
    /// is on it and its positions are that surface's own (another subject
    /// or another mesh is left alone). Looked for once per set of open
    /// surfaces; a region already there is not read again.
    pub fn restore_surface_rois(&mut self) {
        use std::hash::{Hash, Hasher};
        let mut key = std::collections::hash_map::DefaultHasher::new();
        for m in &self.meshes {
            if fs_kind(&m.file_name()).is_some() {
                m.path.hash(&mut key);
                m.vertices().hash(&mut key);
                m.placed().hash(&mut key);
            }
        }
        let key = key.finish() | 1;
        if self.surface_rois.restored == key {
            return;
        }
        self.surface_rois.restored = key;
        let mut added = false;
        for m in 0..self.meshes.len() {
            let Some((h, _)) = fs_kind(&self.meshes[m].file_name()) else {
                continue;
            };
            if self.roi_home(m) != m || !self.meshes[m].placed() {
                continue;
            }
            let hw = if h == Hemi::Rh { "rh." } else { "lh." };
            let dir = own_dir(&self.meshes[m].path);
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut files: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let n = crate::source3d::file_name(p);
                    n.starts_with(hw) && n.ends_with(".label")
                })
                .collect();
            files.sort();
            let n = self.meshes[m].vertices();
            for path in files {
                let name = crate::source3d::file_name(&path)[hw.len()..].to_string();
                let siblings = self.roi_siblings(m);
                let there = siblings.iter().any(|&i| {
                    self.meshes[i].rois.iter().any(|r| r.name == name || r.path.as_deref() == Some(&path))
                });
                if there {
                    continue;
                }
                let Some(points) = read_label(&path) else {
                    continue;
                };
                if points.is_empty() || points.iter().any(|&(v, _)| v >= n) {
                    continue;
                }
                // Written with the positions of the surface it was drawn
                // on: one of this hemisphere's open shapes.
                let fits = |i: usize| {
                    let raw = self.meshes[i].raw_positions();
                    points.iter().all(|&(v, p)| (0..3).all(|k| (raw[v][k] - p[k]).abs() < 0.01))
                };
                if !siblings.iter().any(|&i| fits(i)) {
                    continue;
                }
                let mut inside = vec![false; n];
                for &(v, _) in &points {
                    inside[v] = true;
                }
                let mesh = &mut self.meshes[m];
                let color = ROI_COLORS[mesh.rois.len() % ROI_COLORS.len()];
                let mut roi = Roi::new(name, inside, &mesh.chunk.indices, color);
                roi.path = Some(path);
                mesh.rois.push(roi);
                added = true;
            }
        }
        if added {
            self.meshes_generation += 1;
        }
    }

    /// Regions changed and not written.
    pub fn surface_rois_dirty(&self) -> usize {
        self.meshes.iter().map(|m| m.rois.iter().filter(|r| r.dirty).count()).sum()
    }

    /// Where region `r` of mesh `m` is written: VoxelBase's own folder of
    /// the subject, `lh.roi1.label`.
    pub fn roi_save_path(&self, m: usize, r: usize) -> PathBuf {
        let mesh = &self.meshes[m];
        let roi = &mesh.rois[r];
        let hw = match fs_kind(&mesh.file_name()) {
            Some((Hemi::Rh, _)) => "rh",
            _ => "lh",
        };
        let base = roi.name.trim_start_matches("lh.").trim_start_matches("rh.");
        let base = if base.ends_with(".label") { base.to_owned() } else { format!("{base}.label") };
        own_dir(&mesh.path).join(format!("{hw}.{base}"))
    }

    /// Write every changed region. Returns how many were written.
    pub fn save_surface_rois(&mut self) -> Result<usize, String> {
        let mut n = 0;
        for m in 0..self.meshes.len() {
            for r in 0..self.meshes[m].rois.len() {
                if !self.meshes[m].rois[r].dirty {
                    continue;
                }
                let path = self.roi_save_path(m, r);
                if let Some(d) = path.parent() {
                    std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
                }
                let mesh = &self.meshes[m];
                let text = label_text(&mesh.rois[r], mesh.raw_positions());
                std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
                let roi = &mut self.meshes[m].rois[r];
                roi.dirty = false;
                roi.path = Some(path);
                n += 1;
            }
        }
        Ok(n)
    }

    /// The top statistic shown on mesh `m`'s hemisphere: which vertices
    /// pass its threshold.
    pub fn hemi_above(&self, m: usize) -> Option<Vec<bool>> {
        for i in self.roi_siblings(m) {
            if let Some(s) = self.meshes[i].stats.iter().rev().find(|s| s.visible) {
                return Some(
                    s.values
                        .iter()
                        .map(|v| v.is_finite() && s.threshold > 0.0 && v.abs() >= s.threshold)
                        .collect(),
                );
            }
        }
        None
    }

    /// CAPT and ABOVE of region `r` on mesh `m` (None: no statistic).
    pub fn roi_capt_above(&self, m: usize, r: usize) -> Option<(f32, f32)> {
        let above = self.hemi_above(m)?;
        Some(capt_above(&self.meshes[m].rois.get(r)?.inside, &above))
    }

    /// ⌘K “make this region an ROI”: the parcel of the annotation under
    /// the crosshair (or the pointer), connected, becomes a new region.
    pub fn roi_from_region(&mut self) -> Result<String, String> {
        let (m, v) = self.crosshair_vertex().ok_or_else(no_surface)?;
        let home = self.roi_home(m);
        let ann = self
            .roi_siblings(m)
            .into_iter()
            .find_map(|i| self.meshes[i].annotation.clone())
            .or_else(|| {
                let path = crate::source3d::annot_beside(&self.meshes[home])?;
                let colors = crate::meshes::read_annot(&path, self.meshes[home].vertices()).ok()?;
                Some(crate::meshes::Annotation {
                    name: crate::source3d::file_name(&path),
                    colors,
                })
            })
            .ok_or_else(|| {
                crate::i18n::tr("这个表面没有分区（.annot）。", "This surface has no parcellation (.annot).").to_owned()
            })?;
        let key = ann.colors[v];
        let adj = self.adjacency_of(home);
        let inside = flood(&adj, v, |u| ann.colors[u] == key);
        let name = crate::meshes::annot_name_at(&self.meshes[home], v)
            .map(|n| format!("{n}.label"));
        let r = self.new_surface_roi(home, name, inside);
        Ok(self.meshes[home].rois[r].name.clone())
    }

    /// ⌘K “make this cluster an ROI”: the suprathreshold vertices
    /// connected to the one under the crosshair.
    pub fn roi_from_cluster(&mut self) -> Result<String, String> {
        let (m, v) = self.crosshair_vertex().ok_or_else(no_surface)?;
        let home = self.roi_home(m);
        let above = self.hemi_above(m).ok_or_else(|| {
            crate::i18n::tr("表面上没有统计图。", "No statistic on the surface.").to_owned()
        })?;
        if !above.get(v).copied().unwrap_or(false) {
            return Err(crate::i18n::tr("十字线不在过阈的团块上。", "The crosshair is not on a cluster above threshold.").to_owned());
        }
        let adj = self.adjacency_of(home);
        let inside = flood(&adj, v, |u| above[u]);
        let r = self.new_surface_roi(home, None, inside);
        Ok(self.meshes[home].rois[r].name.clone())
    }

    /// How regions look in the frame drawn now (`motion`: whether this
    /// machine moves things).
    pub fn roi_look(&self) -> RoiLook {
        let chosen = self.surface_rois.current;
        let moving = !self.surface_rois.reduced
            && chosen.is_some()
            && match self.surface_rois.motion {
                RoiMotion::Off => false,
                RoiMotion::On => true,
                RoiMotion::Pen => matches!(self.edit.tool, crate::Tool::Paint(_) | crate::Tool::Lasso),
            };
        if !moving {
            return RoiLook {
                chosen,
                march: None,
                dim: 0.0,
            };
        }
        let beats = self.surface_rois.since.elapsed().as_secs_f64() / crate::rhythm::TEMPO.beat();
        // One dot's pitch a beat; four beats to breathe out and in.
        let march = beats.fract() as f32;
        let b = (beats / 4.0).fract();
        let dim = 0.62 * (0.5 - 0.5 * (std::f64::consts::TAU * b).cos()) as f32;
        RoiLook {
            chosen,
            march: Some(march),
            dim,
        }
    }

    /// A brush or the lasso pressed at (`x`, `y`) over the 3D pane lands
    /// on a FreeSurfer surface: it draws a region there.
    pub(crate) fn roi_press(&self, layout: &crate::Layout, x: f64, y: f64) -> bool {
        if !matches!(self.edit.tool, crate::Tool::Paint(_) | crate::Tool::Lasso)
            || !self.sources_3d().has(crate::source3d::Source::Fs)
        {
            return false;
        }
        self.last_frame_pick(layout.surface, x, y)
            .is_some_and(|p| self.surface_vertex_at(p).is_some())
    }

    /// Whether regions are moving (the window keeps drawing frames).
    pub fn rois_moving(&self) -> bool {
        self.surface.shown && self.roi_look().march.is_some()
    }

    /// The colour of vertex `i` of mesh `m` at `p`: its data, then the
    /// regions of its hemisphere, the chosen one marching and the map
    /// around it breathing.
    pub fn fs_vertex_color(
        &self,
        m: usize,
        i: usize,
        p: [f32; 3],
        look: &RoiLook,
        rois: &[(usize, usize)],
        borders: Option<&[bool]>,
    ) -> [u8; 3] {
        let mesh = &self.meshes[m];
        let mut c = mesh.data_color(i);
        // A shown parcellation: thin light borders, never filled (§7.48).
        if borders.is_some_and(|b| b.get(i) == Some(&true)) {
            c = c.map(|x| (u16::from(x) + 3 * 230).div_ceil(4) as u8);
        }
        let mut inside_chosen = false;
        let mut chosen_there = false;
        for &(k, r) in rois {
            let Some(roi) = self.meshes[k].rois.get(r) else {
                continue;
            };
            let chosen = look.chosen == Some((k, r));
            if chosen {
                chosen_there = true;
                inside_chosen = roi.inside.get(i).copied().unwrap_or(false);
            }
            if !roi.visible || roi.edge.get(i) != Some(&true) {
                continue;
            }
            let phase = if chosen { look.march.unwrap_or(0.0) } else { 0.0 };
            if on_dot(p, phase) {
                c = roi.color;
            }
        }
        if chosen_there && !inside_chosen && look.dim > 0.0 {
            c = darker(c, look.dim);
        }
        c
    }

    /// The parcellations beside the drawn FreeSurfer surfaces, one per
    /// hemisphere: the ATLAS group's rows on a surface.
    pub fn surface_annots(&self) -> Vec<(Hemi, PathBuf)> {
        let mut out: Vec<(Hemi, PathBuf)> = Vec::new();
        for m in &self.meshes {
            let Some((h, _)) = fs_kind(&m.file_name()) else {
                continue;
            };
            if let Some(p) = crate::source3d::annot_beside(m)
                && p.is_file()
                && !out.iter().any(|(_, q)| *q == p)
            {
                out.push((h, p));
            }
        }
        out
    }

    /// Show or hide a parcellation's borders.
    pub fn toggle_annot(&mut self, p: &Path) {
        if let Some(i) = self.surface_rois.annot_shown.iter().position(|q| q == p) {
            self.surface_rois.annot_shown.remove(i);
        } else {
            self.surface_rois.annot_shown.push(p.to_path_buf());
        }
        self.meshes_generation += 1;
    }

    /// The border vertices of the parcellation shown on mesh `m`.
    pub fn annot_borders(&self, m: usize) -> Option<Arc<Vec<bool>>> {
        let mesh = &self.meshes[m];
        let p = crate::source3d::annot_beside(mesh)?;
        if !self.surface_rois.annot_shown.contains(&p) {
            return None;
        }
        let n = mesh.vertices();
        if let Some((_, _, e)) = self.surface_rois.annot_edges.borrow().iter().find(|(q, k, _)| *q == p && *k == n) {
            return Some(e.clone());
        }
        let colors = crate::meshes::read_annot(&p, n).ok()?;
        let adj = self.adjacency_of(m);
        let e: Vec<bool> = (0..n)
            .map(|v| adj[v].iter().any(|&w| colors[w as usize] != colors[v]))
            .collect();
        let e = Arc::new(e);
        self.surface_rois.annot_edges.borrow_mut().push((p, n, e.clone()));
        Some(e)
    }

    /// The regions shown on mesh `m` (those of its hemisphere).
    pub fn rois_on(&self, m: usize) -> Vec<(usize, usize)> {
        self.roi_siblings(m)
            .into_iter()
            .flat_map(|k| (0..self.meshes[k].rois.len()).map(move |r| (k, r)))
            .collect()
    }
}

impl Viewer {
    /// Surface regions on a slice (board I3DConflicts 18): LINE draws where
    /// the region's white and pial cut the plane in its colour; FILL fills
    /// the cortical ribbon between them under the region.
    pub fn draw_surface_rois(&self, view: &vb_render::View, img: &mut vb_render::Image) {
        for (m, mesh) in self.meshes.iter().enumerate() {
            for roi in mesh.rois.iter().filter(|r| r.visible) {
                let ribbon = self.roi_ribbon(m);
                let geo = Plane::of(view);
                if let (true, Some((w, p))) = (roi.fill, ribbon) {
                    let (wp, pp) = (&self.meshes[w].chunk.positions, &self.meshes[p].chunk.positions);
                    for t in mesh.chunk.indices.as_chunks::<3>().0 {
                        let t = t.map(|i| i as usize);
                        if !t.iter().all(|&i| roi.inside.get(i) == Some(&true)) {
                            continue;
                        }
                        let six = [wp[t[0]], wp[t[1]], wp[t[2]], pp[t[0]], pp[t[1]], pp[t[2]]];
                        let edges = [(0, 1), (1, 2), (2, 0), (3, 4), (4, 5), (5, 3), (0, 3), (1, 4), (2, 5)];
                        let pts: Vec<(f64, f64)> = edges
                            .iter()
                            .filter_map(|&(i, j)| geo.cut(six[i], six[j]))
                            .collect();
                        fill_hull(img, &pts, roi.color, 0.45);
                    }
                } else {
                    let homes: Vec<usize> = match ribbon {
                        Some((w, p)) => vec![w, p],
                        None => vec![m],
                    };
                    for k in homes {
                        let pos = &self.meshes[k].chunk.positions;
                        for t in self.meshes[k].chunk.indices.as_chunks::<3>().0 {
                            let t = t.map(|i| i as usize);
                            if !t.iter().any(|&i| roi.inside.get(i) == Some(&true)) {
                                continue;
                            }
                            let cut: Vec<(f64, f64)> = [(0, 1), (1, 2), (2, 0)]
                                .iter()
                                .filter_map(|&(i, j)| geo.cut(pos[t[i]], pos[t[j]]))
                                .collect();
                            if let [a, b] = cut[..] {
                                draw_segment(img, a, b, roi.color, 0.9);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A slice's plane, for cutting mesh edges into pixels.
struct Plane {
    c: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
    n: [f64; 3],
    s: f64,
    hw: f64,
    hh: f64,
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Plane {
    fn of(view: &vb_render::View) -> Plane {
        let (u, v) = (view.u, view.v);
        Plane {
            c: view.center,
            u,
            v,
            n: [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]],
            s: view.mm_per_pixel,
            hw: view.width as f64 / 2.0,
            hh: view.height as f64 / 2.0,
        }
    }

    /// Where the edge a–b crosses the plane, in pixels.
    fn cut(&self, a: [f32; 3], b: [f32; 3]) -> Option<(f64, f64)> {
        let rel = |p: [f32; 3]| [0, 1, 2].map(|k| f64::from(p[k]) - self.c[k]);
        let (ra, rb) = (rel(a), rel(b));
        let (da, db) = (dot3(ra, self.n), dot3(rb, self.n));
        if (da < 0.0) == (db < 0.0) {
            return None;
        }
        let f = da / (da - db);
        let w = [0, 1, 2].map(|k| ra[k] + f * (rb[k] - ra[k]));
        Some((self.hw + dot3(w, self.u) / self.s, self.hh + dot3(w, self.v) / self.s))
    }
}

fn blend(img: &mut vb_render::Image, x: i64, y: i64, c: [u8; 3], a: f32) {
    let (w, h) = (i64::from(img.width), i64::from(img.height));
    if x < 0 || y < 0 || x >= w || y >= h {
        return;
    }
    let i = 4 * (y * w + x) as usize;
    for (k, v) in c.into_iter().enumerate() {
        let old = f32::from(img.rgba[i + k]);
        img.rgba[i + k] = (old + (f32::from(v) - old) * a).round() as u8;
    }
}

fn draw_segment(img: &mut vb_render::Image, p: (f64, f64), q: (f64, f64), c: [u8; 3], a: f32) {
    let steps = ((q.0 - p.0).abs().max((q.1 - p.1).abs()).ceil() as i64).max(1);
    for k in 0..=steps {
        let f = k as f64 / steps as f64;
        blend(img, (p.0 + f * (q.0 - p.0)).floor() as i64, (p.1 + f * (q.1 - p.1)).floor() as i64, c, a);
    }
}

/// Fill the convex hull of a few points (a prism's cut), pixel centres in.
fn fill_hull(img: &mut vb_render::Image, pts: &[(f64, f64)], c: [u8; 3], a: f32) {
    if pts.len() < 3 {
        if let [p, q] = pts {
            draw_segment(img, *p, *q, c, a);
        }
        return;
    }
    let mut p: Vec<(f64, f64)> = pts.to_vec();
    p.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut hull: Vec<(f64, f64)> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let it: Box<dyn Iterator<Item = &(f64, f64)>> = if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for &q in it {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0 {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    if hull.len() < 3 {
        return;
    }
    let y0 = hull.iter().map(|q| q.1).fold(f64::INFINITY, f64::min).floor() as i64;
    let y1 = hull.iter().map(|q| q.1).fold(f64::NEG_INFINITY, f64::max).ceil() as i64;
    for y in y0..=y1 {
        let yc = y as f64 + 0.5;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for i in 0..hull.len() {
            let (a2, b2) = (hull[i], hull[(i + 1) % hull.len()]);
            if (a2.1 <= yc) != (b2.1 <= yc) {
                let x = a2.0 + (yc - a2.1) / (b2.1 - a2.1) * (b2.0 - a2.0);
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
        if lo <= hi {
            for x in (lo - 0.5).ceil() as i64..=(hi - 0.5).floor() as i64 {
                blend(img, x, y, c, a);
            }
        }
    }
}

fn no_surface() -> String {
    crate::i18n::tr("十字线附近没有表面。", "No surface near the crosshair.").to_owned()
}

/// Every vertex of `mesh`'s annotation named, if it has a colour table.
pub fn annot_names(mesh: &MeshLayer) -> Option<Vec<String>> {
    crate::source3d::annot_beside(mesh).and_then(|p| crate::meshes::read_annot_names(&p, mesh.vertices()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A FreeSurfer surface file of an octahedron of radius `r`.
    fn octahedron(path: &Path, r: f32) {
        let v: [[f32; 3]; 6] = [[1., 0., 0.], [-1., 0., 0.], [0., 1., 0.], [0., -1., 0.], [0., 0., 1.], [0., 0., -1.]];
        let f: [[u32; 3]; 8] = [[0, 2, 4], [2, 1, 4], [1, 3, 4], [3, 0, 4], [2, 0, 5], [1, 2, 5], [3, 1, 5], [0, 3, 5]];
        let mut b = vec![0xFF, 0xFF, 0xFE];
        b.extend_from_slice(b"created by test\n\n");
        b.extend_from_slice(&6i32.to_be_bytes());
        b.extend_from_slice(&8i32.to_be_bytes());
        for p in v {
            for x in p {
                b.extend_from_slice(&(r * x).to_be_bytes());
            }
        }
        for t in f {
            for k in t {
                b.extend_from_slice(&k.to_be_bytes());
            }
        }
        std::fs::write(path, b).unwrap();
    }

    /// Issue #46: a region saved for a subject comes back when its
    /// surfaces are opened again, under its own name, saved to the same
    /// file; one written for another surface does not.
    #[test]
    fn a_saved_region_comes_back_with_its_surfaces() {
        let dir = std::env::temp_dir().join(format!("vb-roi-back-{}", std::process::id()));
        let surf = dir.join("sub-01").join("surf");
        std::fs::create_dir_all(&surf).unwrap();
        octahedron(&surf.join("lh.white"), 20.0);
        octahedron(&surf.join("lh.pial"), 25.0);
        let paths = [surf.join("lh.pial"), surf.join("lh.white")];
        let open = || crate::open::open_meshes(&paths).unwrap().viewer;
        let mut v = open();
        let home = v.roi_home(0);
        v.new_surface_roi(home, None, vec![true, true, false, false, true, false]);
        assert_eq!(v.save_surface_rois().unwrap(), 1);
        let saved = dir.join("sub-01").join("voxelbase").join("lh.roi1.label");
        assert!(saved.is_file());
        // Another subject's region beside it (other positions), and one
        // beyond these surfaces' vertices: neither attaches.
        std::fs::write(
            dir.join("sub-01/voxelbase/lh.other.label"),
            "#!ascii label\n2\n0 99.000 0.000 0.000 0.0\n1 -99.000 0.000 0.000 0.0\n",
        )
        .unwrap();
        std::fs::write(dir.join("sub-01/voxelbase/lh.far.label"), "#!ascii label\n1\n40 0.0 0.0 0.0 0.0\n").unwrap();
        let mut v = open();
        v.restore_surface_rois();
        let rois: Vec<&crate::meshes::Roi> = v.meshes.iter().flat_map(|m| &m.rois).collect();
        assert_eq!(rois.len(), 1, "{:?}", rois.iter().map(|r| &r.name).collect::<Vec<_>>());
        assert_eq!(rois[0].name, "roi1.label");
        assert_eq!(rois[0].inside, [true, true, false, false, true, false]);
        assert!(!rois[0].dirty);
        // Not read twice; a new region does not take its name.
        v.restore_surface_rois();
        assert_eq!(v.meshes.iter().map(|m| m.rois.len()).sum::<usize>(), 1);
        let home = v.roi_home(0);
        let r = v.new_surface_roi(home, None, vec![false; 6]);
        assert_eq!(v.meshes[home].rois[r].name, "roi2.label");
        // Saved again, it goes back to its own file.
        let k = v.meshes[home].rois.iter().position(|r| r.name == "roi1.label").unwrap();
        assert_eq!(v.roi_save_path(home, k), saved);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_ribbon_cut_fills_its_hull() {
        let mut img = vb_render::Image { width: 10, height: 10, rgba: vec![0; 400] };
        fill_hull(&mut img, &[(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0), (5.0, 5.0)], [200, 0, 0], 1.0);
        let at = |x: usize, y: usize| img.rgba[4 * (y * 10 + x)];
        assert_eq!(at(5, 5), 200);
        assert_eq!(at(2, 5), 200);
        assert_eq!(at(0, 0), 0);
        assert_eq!(at(9, 5), 0);
    }

    /// A strip of 2×n vertices 1 mm apart, as triangles.
    fn strip(n: usize) -> (Vec<[f32; 3]>, Vec<u32>) {
        let mut pos = Vec::new();
        for i in 0..n {
            pos.push([i as f32, 0.0, 0.0]);
            pos.push([i as f32, 1.0, 0.0]);
        }
        let mut idx = Vec::new();
        for i in 0..n as u32 - 1 {
            let (a, b, c, d) = (2 * i, 2 * i + 1, 2 * i + 2, 2 * i + 3);
            idx.extend([a, c, b, b, c, d]);
        }
        (pos, idx)
    }

    #[test]
    fn the_brush_reaches_along_the_surface_within_its_radius() {
        let (pos, idx) = strip(10);
        let adj = adjacency(pos.len(), &idx);
        let mut hit = within(&adj, &pos, 8, 2.0);
        hit.sort();
        // x 2..=6 on both rows from (4, 0): those within 2 mm.
        assert!(hit.contains(&8) && hit.contains(&12) && hit.contains(&4));
        assert!(!hit.contains(&14) && !hit.contains(&2));
    }

    #[test]
    fn a_cluster_floods_only_where_it_is_above() {
        let (pos, idx) = strip(6);
        let adj = adjacency(pos.len(), &idx);
        let above: Vec<bool> = pos.iter().map(|p| p[0] < 2.5).collect();
        let inside = flood(&adj, 0, |u| above[u]);
        assert_eq!(inside, above);
        let (capt, up) = capt_above(&inside, &above);
        assert_eq!((capt, up), (1.0, 1.0));
        let half: Vec<bool> = pos.iter().map(|p| p[0] < 1.5).collect();
        let (capt, up) = capt_above(&half, &above);
        assert!((capt - 4.0 / 6.0).abs() < 1e-6 && up == 1.0);
    }

    #[test]
    fn regions_are_kept_beside_the_subject_not_in_its_label_folder() {
        assert_eq!(own_dir(Path::new("/s/bert/surf/lh.white")), Path::new("/s/bert/voxelbase"));
        let r = Roi::new("roi1.label".into(), vec![true, false, true], &[0, 1, 2], ROI_COLORS[0]);
        let t = label_text(&r, &[[1.0, 2.0, 3.0], [0.0; 3], [4.0, 5.0, 6.0]]);
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines[1], "2");
        assert!(lines[2].starts_with("0 1.000 2.000 3.000"));
        assert!(lines[3].starts_with("2 4.000"));
    }

    #[test]
    fn the_outline_marches_by_its_phase() {
        let p = [0.0, 0.0, 0.0];
        assert!(on_dot(p, 0.0) != on_dot(p, 0.5));
        assert!(in_polygon(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)], 5.0, 5.0));
        assert!(!in_polygon(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], 1.0, 9.0));
    }
}
