//! MESH layers (formats.md §4B, F8/F10/F11): FreeSurfer surfaces, OBJ and
//! STL meshes over the image. A mesh is drawn where it cuts each slice (a
//! one-pixel contour) and in the 3D view. Everything is in scanner RAS:
//! FreeSurfer surfaces go from tkReg to scanner with their embedded
//! geometry (or the subject's `mri/orig.mgz`); a mesh without geometry is
//! asked once where it belongs (`ALIGN TO`: the current image's voxel
//! grid, or its file coordinates as millimetres).
//!
//! Per-vertex maps (`thickness`, `curv`, `sulc`) and annotations
//! (`.annot`) colour a surface in 3D (F11).

use std::path::{Path, PathBuf};

use vb_core::Affine;
use vb_render::{Image, View};

/// Where a mesh without geometry belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// Its coordinates are voxel indices of the current image.
    Image,
    /// Its coordinates are already millimetres in scanner space.
    File,
}

/// A per-vertex map on a surface.
#[derive(Debug, Clone, Default)]
pub struct VertexMap {
    pub name: String,
    pub values: Vec<f32>,
    /// Robust range (2nd..98th percentile).
    pub range: (f32, f32),
    /// A time series (multi-frame .mgh, multi-array func.gii): every
    /// frame; `values` is the one shown (board SurfaceData 03 A).
    pub frames: Vec<Vec<f32>>,
    /// The frame shown.
    pub frame: usize,
    /// A statistic is drawn where |value| reaches this (board SurfaceData
    /// 01 A: the same threshold as a volume layer).
    pub threshold: f32,
    /// The largest |value|: the top of the ramp.
    pub peak: f32,
    pub visible: bool,
    /// Each frame's name (a func.gii's `Name`; empty without).
    pub names: Vec<String>,
    /// Each frame's statistic (t, F, z with its degrees of freedom).
    pub stat_of: Vec<Option<crate::surfstats::StatOf>>,
    /// The frames are a time series that follows the 4D timeline; else
    /// sub-bricks, chosen by hand (board SurfStats 01 A).
    pub series: bool,
    /// Sub-bricks: the frame that decides where it shows (切), when not
    /// the one coloured (`frame`).
    pub cut: Option<usize>,
    /// Made on a template and carried to this subject (02 A): its name.
    pub via: Option<String>,
    /// SurfClustSim tables from the file (05 A).
    pub clustsim: Vec<crate::surfstats::ClustSim>,
    pub path: Option<PathBuf>,
    /// One sign only (true: positive), as its layer on the slices says.
    pub only: Option<bool>,
    /// MIN on: the vertices in clusters big enough (05 A).
    pub kept: Option<std::sync::Arc<Vec<bool>>>,
}

impl VertexMap {
    /// The values tested against the threshold: the cut frame's, else
    /// those coloured.
    pub fn test_values(&self) -> &[f32] {
        match self.cut.and_then(|c| self.frames.get(c)) {
            Some(f) if self.cut != Some(self.frame) => f,
            _ => &self.values,
        }
    }

    /// The largest |value| tested.
    pub fn test_peak(&self) -> f32 {
        if self.test_values().as_ptr() == self.values.as_ptr() {
            return self.peak;
        }
        self.test_values().iter().filter(|v| v.is_finite()).fold(0.0f32, |m, v| m.max(v.abs()))
    }

    /// The frame tested (the cut, else the one coloured).
    pub fn test_frame(&self) -> usize {
        self.cut.filter(|&c| c < self.frames.len()).unwrap_or(self.frame)
    }

    /// The statistic of the frame tested.
    pub fn test_stat(&self) -> Option<crate::surfstats::StatOf> {
        self.stat_of.get(self.test_frame()).copied().flatten()
    }

    /// A frame's name as shown: its own, else `#k`.
    pub fn frame_name(&self, k: usize) -> String {
        match self.names.get(k) {
            Some(n) if !n.is_empty() => n.clone(),
            _ => format!("#{k}"),
        }
    }

    /// Colour sub-brick `k` (returns whether it changed); the peak follows.
    pub fn set_colour(&mut self, k: usize) -> bool {
        if k >= self.frames.len() || k == self.frame {
            return false;
        }
        self.values = self.frames[k].clone();
        self.frame = k;
        self.peak = self.values.iter().filter(|v| v.is_finite()).fold(0.0f32, |m, v| m.max(v.abs()));
        true
    }

    /// Cut by sub-brick `k` (the colour frame itself: no separate cut).
    pub fn set_cut(&mut self, k: usize) -> bool {
        let want = (k < self.frames.len() && k != self.frame).then_some(k);
        if want == self.cut {
            return false;
        }
        self.cut = want;
        true
    }

    /// Show frame `t` (clamped); returns whether it changed.
    pub fn set_frame(&mut self, t: usize) -> bool {
        let t = t.min(self.frames.len().saturating_sub(1));
        if self.frames.is_empty() || t == self.frame {
            return false;
        }
        self.values = self.frames[t].clone();
        self.frame = t;
        true
    }
}

/// A region of a surface (FreeSurfer `.label`): drawn as its outline,
/// a dotted line in its own colour (board I3DConflicts 13–14).
#[derive(Debug, Clone)]
pub struct Roi {
    pub name: String,
    pub inside: Vec<bool>,
    pub edge: Vec<bool>,
    pub visible: bool,
    pub color: [u8; 3],
    /// Where it was read from or last written (None: drawn, never saved).
    pub path: Option<PathBuf>,
    /// Changed since it was read or written.
    pub dirty: bool,
    /// Slices draw it as the cortical ribbon between white and pial
    /// (FILL) or on the surface's line (LINE), board I3DConflicts 18.
    pub fill: bool,
}

/// ROI colours, away from the statistics' red–yellow and blue (board
/// I3DConflicts 14): greens and purples first.
pub const ROI_COLORS: [[u8; 3]; 6] = [
    [0x5B, 0xC8, 0x73],
    [0xB0, 0x7C, 0xE8],
    [0x3F, 0xC1, 0xB0],
    [0xE0, 0x7C, 0xC8],
    [0x9A, 0xD0, 0x4A],
    [0x8A, 0x8C, 0xF0],
];

impl Roi {
    /// A region over `inside`, its outline from the triangles.
    pub fn new(name: String, inside: Vec<bool>, indices: &[u32], color: [u8; 3]) -> Roi {
        let mut r = Roi {
            name,
            edge: Vec::new(),
            inside,
            visible: true,
            color,
            path: None,
            dirty: false,
            fill: true,
        };
        r.outline(indices);
        r
    }

    /// Work out the outline again: inside vertices with a neighbour
    /// outside.
    pub fn outline(&mut self, indices: &[u32]) {
        let n = self.inside.len();
        let mut edge = vec![false; n];
        for t in indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| i as usize);
            if a >= n || b >= n || c >= n {
                continue;
            }
            for (p, q) in [(a, b), (b, c), (c, a)] {
                if self.inside[p] != self.inside[q] {
                    edge[if self.inside[p] { p } else { q }] = true;
                }
            }
        }
        self.edge = edge;
    }

    /// Vertices inside.
    pub fn count(&self) -> usize {
        self.inside.iter().filter(|x| **x).count()
    }
}

/// A per-vertex annotation: a colour per vertex.
#[derive(Debug, Clone)]
pub struct Annotation {
    pub name: String,
    pub colors: Vec<[u8; 3]>,
}

/// One MESH layer.
pub struct MeshLayer {
    pub name: String,
    pub path: PathBuf,
    /// Positions as read from the file.
    raw: Vec<[f32; 3]>,
    /// Ready for drawing: positions in scanner mm, normals, triangles.
    pub chunk: vb_mesh::Chunk,
    /// Cuts the slices (white, pial); inflated and spherical surfaces are
    /// not in image space: 3D only.
    pub in_slices: bool,
    pub visible: bool,
    /// Missing for the current subject (a recipe layer): not drawn.
    pub missing: bool,
    /// Its space is not the base image's (board SpaceCheck 02 A): kept in
    /// the list, not drawn over the image, until asked or the base agrees.
    pub held: bool,
    pub color: [u8; 3],
    /// No geometry of its own: waits for `ALIGN TO`.
    pub needs_align: bool,
    pub align: Option<Align>,
    pub map: Option<VertexMap>,
    /// Statistics laid on (not curv, thickness…), the last on top; each
    /// drawn over the surface's colouring where it passes its threshold
    /// (board SurfaceData 01 A).
    pub stats: Vec<VertexMap>,
    /// The statistics drawn (FS COLOR is STAT, or not a FreeSurfer
    /// surface).
    pub stats_shown: bool,
    /// Regions (`.label`), drawn as white outlines.
    pub rois: Vec<Roi>,
    pub annotation: Option<Annotation>,
    /// ON SURFACE: an image layer sampled at each vertex, as colours
    /// (None: below threshold, the surface shows through).
    pub projection: Option<Vec<Option<[u8; 3]>>>,
    /// A FreeSurfer surface's reconstruction volume (its trailer, else
    /// the subject's `mri/orig.mgz`): what the anatomy is checked against
    /// (SurfStats 07 P0).
    pub reference: Option<vb_core::mgh::Geometry>,
    /// Flat maps laid on this surface (board SurfLayers 01 A): a patch
    /// keeps only flat positions per vertex, the surface gives the rest.
    pub flats: Vec<FlatMap>,
}

/// A flat map hung on a surface (board SurfLayers 01 A, 03 A, 04 A).
#[derive(Debug, Clone)]
pub struct FlatMap {
    /// What its row says: the file name without the hemisphere and the
    /// patch endings (`autoflatten.flat`), or "sphere 投影".
    pub name: String,
    /// The patch file; None for the sphere's projection made here.
    pub path: Option<PathBuf>,
    pub patch: crate::morph::Patch,
    /// The one FLAT draws for its hemisphere.
    pub chosen: bool,
}

/// A flat map's short name: `lh.autoflatten.flat.patch.3d` →
/// `autoflatten.flat`, `lh.cortex.patch.flat` → `cortex.flat`.
pub fn flat_name(file: &str) -> String {
    let mut n = file.to_string();
    for pre in ["lh.", "rh."] {
        if let Some(r) = n.strip_prefix(pre) {
            n = r.to_string();
        }
    }
    for end in [".patch.3d", ".patch.flat", ".3d"] {
        if let Some(r) = n.strip_suffix(end) {
            n = r.to_string();
            if end == ".patch.flat" {
                n.push_str(".flat");
            }
            break;
        }
    }
    n
}

/// Whether a file is a FreeSurfer patch (`*.patch.3d`, `*.patch.flat`).
pub fn is_patch(file: &str) -> bool {
    let n = file.to_ascii_lowercase();
    n.ends_with(".patch.3d") || n.ends_with(".patch.flat") || n.ends_with(".patch")
}

/// Contour colours: paper white for the first mesh, then quieter greys,
/// so contours read as lines, not data.
const COLORS: [[u8; 3]; 4] = [
    [0xF4, 0xF4, 0xF4],
    [0xB1, 0xB3, 0xB3],
    [0xE5, 0xD3, 0x3A],
    [0x7F, 0xB2, 0xFF],
];

/// The contour colour of the `n`th mesh.
pub fn color_for(n: usize) -> [u8; 3] {
    COLORS[n % COLORS.len()]
}

fn compute_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut n = vec![[0f32; 3]; positions.len()];
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0] as usize, t[1] as usize, t[2] as usize];
        let (pa, pb, pc) = (positions[a], positions[b], positions[c]);
        let u = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
        let v = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
        let f = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        for i in [a, b, c] {
            for k in 0..3 {
                n[i][k] += f[k];
            }
        }
    }
    for v in &mut n {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 0.0 {
            *v = v.map(|x| x / l);
        }
    }
    n
}

fn transform(raw: &[[f32; 3]], a: &Affine) -> Vec<[f32; 3]> {
    raw.iter()
        .map(|p| a.apply(p.map(f64::from)).map(|v| v as f32))
        .collect()
}

/// tkReg → scanner from the reconstruction volume next to the surface
/// (`../mri/orig.mgz`, `T1.mgz`, `brain.mgz`).
fn subject_geometry(surface: &Path) -> Option<vb_core::mgh::Geometry> {
    let subject = surface.parent()?.parent()?;
    ["orig", "T1", "brain", "brainmask", "norm"]
        .iter()
        .flat_map(|v| ["mgz", "mgh"].map(|e| subject.join(format!("mri/{v}.{e}"))))
        .find(|p| p.is_file())
        .and_then(|p| vb_core::mgh::read_header(p).ok())
        .map(|h| h.geometry)
}

impl MeshLayer {
    /// The key of its 3D visibility and opacity: the whole path, so two
    /// files with one name stay apart (issue #40).
    pub fn key(&self) -> String {
        if self.path.as_os_str().is_empty() {
            self.name.clone()
        } else {
            self.path.to_string_lossy().to_string()
        }
    }

    /// The file's name.
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map_or_else(|| self.name.clone(), |n| n.to_string_lossy().to_string())
    }

    fn build(
        name: String,
        path: &Path,
        raw: Vec<[f32; 3]>,
        indices: Vec<u32>,
        world: Option<Affine>,
    ) -> MeshLayer {
        let positions = match &world {
            Some(a) => transform(&raw, a),
            None => raw.clone(),
        };
        let lower = name.to_ascii_lowercase();
        let in_slices = !(lower.contains("inflated") || lower.contains("sphere"));
        let n = positions.len();
        MeshLayer {
            chunk: vb_mesh::Chunk {
                normals: compute_normals(&positions, &indices),
                labels: vec![0; n],
                curvature: vec![0.0; n],
                cells: vec![[0; 3]; n],
                positions,
                indices,
            },
            raw,
            name,
            path: path.to_path_buf(),
            in_slices,
            visible: true,
            missing: false,
            held: false,
            color: COLORS[0],
            needs_align: world.is_none(),
            align: None,
            map: None,
            stats: Vec::new(),
            stats_shown: true,
            rois: Vec::new(),
            annotation: None,
            projection: None,
            reference: None,
            flats: Vec::new(),
        }
    }

    /// Read a FreeSurfer surface, OBJ or STL (by extension; FreeSurfer
    /// surfaces have none and are recognised by their magic bytes).
    pub fn open(path: &Path) -> Result<MeshLayer, String> {
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if name.to_ascii_lowercase().ends_with(".gii") {
            let g = vb_mesh::gifti::read_gifti(path).map_err(err)?;
            let mesh = g.mesh.ok_or_else(|| {
                crate::i18n::tr(
                    "这个 GIfTI 文件里没有表面。",
                    "This GIfTI file holds no surface.",
                )
                .to_owned()
            })?;
            let indices = mesh.triangles.iter().flatten().copied().collect();
            // GIfTI surfaces are written in scanner millimetres.
            return Ok(Self::build(
                name,
                path,
                mesh.positions,
                indices,
                Some(Affine::IDENTITY),
            ));
        }
        if ext == "srf" {
            let (positions, tris) = vb_core::bv::read_srf(path).map_err(err)?;
            let indices = tris.iter().flatten().copied().collect();
            // Already in scanner RAS (from the BV system).
            return Ok(Self::build(
                name,
                path,
                positions,
                indices,
                Some(Affine::IDENTITY),
            ));
        }
        match ext.as_str() {
            "obj" | "stl" => {
                let mesh = if ext == "obj" {
                    vb_mesh::import::read_obj(path)
                } else {
                    vb_mesh::import::read_stl(path)
                }
                .map_err(err)?;
                let indices = mesh.triangles.iter().flatten().copied().collect();
                Ok(Self::build(name, path, mesh.positions, indices, None))
            }
            _ => {
                let s = vb_mesh::import::read_freesurfer(path).map_err(err)?;
                let reference = s.reference.or_else(|| subject_geometry(path));
                let world = reference.as_ref().and_then(|g| g.tkr_to_scanner());
                let indices = s.mesh.triangles.iter().flatten().copied().collect();
                let mut layer = Self::build(name, path, s.mesh.positions, indices, world);
                layer.reference = reference;
                // A FreeSurfer surface without any geometry is in tkReg
                // space: its own millimetres are the best guess.
                if layer.needs_align {
                    layer.needs_align = false;
                    layer.align = Some(Align::File);
                }
                Ok(layer)
            }
        }
    }

    /// Answer `ALIGN TO`.
    pub fn set_align(&mut self, align: Align, image_affine: &Affine) {
        self.align = Some(align);
        let positions = match align {
            Align::Image => transform(&self.raw, image_affine),
            Align::File => self.raw.clone(),
        };
        self.chunk.normals = compute_normals(&positions, &self.chunk.indices);
        self.chunk.positions = positions;
    }

    /// Whether it can be drawn yet (an unanswered `ALIGN TO` waits).
    pub fn placed(&self) -> bool {
        (!self.needs_align || self.align.is_some()) && !self.missing
    }

    /// Bounding box, mm.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for p in &self.chunk.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        (lo, hi)
    }

    /// The vertex nearest to `p` (mm) and its distance.
    pub fn nearest_vertex(&self, p: [f64; 3]) -> Option<(usize, f64)> {
        let mut best: Option<(usize, f64)> = None;
        for (i, q) in self.chunk.positions.iter().enumerate() {
            let d = (0..3)
                .map(|k| (f64::from(q[k]) - p[k]).powi(2))
                .sum::<f64>();
            if best.is_none_or(|(_, b)| d < b) {
                best = Some((i, d));
            }
        }
        best.map(|(i, d)| (i, d.sqrt()))
    }

    /// The mesh does not meet the image's box (`OUTSIDE IMAGE`).
    pub fn outside(&self, dims: vb_core::Dims, affine: &Affine) -> bool {
        let d = dims.0.map(|x| x as f64 - 1.0);
        let mut ilo = [f64::INFINITY; 3];
        let mut ihi = [f64::NEG_INFINITY; 3];
        for c in 0..8 {
            let v = [0, 1, 2].map(|k| if c >> k & 1 == 1 { d[k] } else { 0.0 });
            let w = affine.apply(v);
            for k in 0..3 {
                ilo[k] = ilo[k].min(w[k]);
                ihi[k] = ihi[k].max(w[k]);
            }
        }
        let (lo, hi) = self.bounds();
        (0..3).any(|k| (hi[k] as f64) < ilo[k] || (lo[k] as f64) > ihi[k])
    }

    /// Segments where the mesh cuts the plane of `view`, in pixel
    /// coordinates.
    pub fn contour(&self, view: &View) -> Vec<[(f64, f64); 2]> {
        let (u, v) = (view.u, view.v);
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let c = view.center;
        let s = view.mm_per_pixel;
        let (hw, hh) = (view.width as f64 / 2.0, view.height as f64 / 2.0);
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let pos = &self.chunk.positions;
        let dist: Vec<f64> = pos
            .iter()
            .map(|p| {
                dot(
                    [p[0] as f64 - c[0], p[1] as f64 - c[1], p[2] as f64 - c[2]],
                    n,
                )
            })
            .collect();
        let pixel = |w: [f64; 3]| {
            let d = [w[0] - c[0], w[1] - c[1], w[2] - c[2]];
            (hw + dot(d, u) / s, hh + dot(d, v) / s)
        };
        let mut out = Vec::new();
        for t in self.chunk.indices.as_chunks::<3>().0 {
            let [a, b, k] = [t[0] as usize, t[1] as usize, t[2] as usize];
            let mut cut = Vec::with_capacity(2);
            for (i, j) in [(a, b), (b, k), (k, a)] {
                let (di, dj) = (dist[i], dist[j]);
                if (di < 0.0) != (dj < 0.0) {
                    let f = di / (di - dj);
                    let (pi, pj) = (pos[i], pos[j]);
                    let w = [0, 1, 2].map(|q| pi[q] as f64 + f * (pj[q] as f64 - pi[q] as f64));
                    cut.push(pixel(w));
                }
            }
            if cut.len() == 2 {
                out.push([cut[0], cut[1]]);
            }
        }
        out
    }

    /// Draw the contour into a slice image.
    pub fn draw(&self, view: &View, img: &mut Image) {
        let [r, g, b] = self.color;
        let (w, h) = (img.width as i64, img.height as i64);
        for [p, q] in self.contour(view) {
            let steps = ((q.0 - p.0).abs().max((q.1 - p.1).abs()).ceil() as i64).max(1);
            for k in 0..=steps {
                let f = k as f64 / steps as f64;
                let x = (p.0 + f * (q.0 - p.0)).floor() as i64;
                let y = (p.1 + f * (q.1 - p.1)).floor() as i64;
                if x < 0 || y < 0 || x >= w || y >= h {
                    continue;
                }
                let i = 4 * (y * w + x) as usize;
                // 85 % over the image: a line, never a fill.
                for (c, v) in [r, g, b].into_iter().enumerate() {
                    let old = img.rgba[i + c] as f32;
                    img.rgba[i + c] = (old + (v as f32 - old) * 0.85).round() as u8;
                }
            }
        }
    }

    /// Attach a per-vertex map (`lh.thickness`…) read from `path`: its
    /// geometry colours the surface, a statistic goes on top.
    pub fn load_map(&mut self, path: &Path) -> Result<(), String> {
        self.load_map_via(path, None)
    }

    /// As `load_map`; `via`: made on a template, carried here through the
    /// two `sphere.reg` (board SurfStats 02 A), with the template's name.
    pub fn load_map_via(
        &mut self,
        path: &Path,
        via: Option<(&crate::surfstats::SphereMap, &str)>,
    ) -> Result<(), String> {
        use crate::surfstats::{StatOf, clustsim_tables, is_series};
        let n = self.chunk.positions.len();
        let lower = path.to_string_lossy().to_ascii_lowercase();
        let mut frames: Vec<Vec<f32>> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        let mut intents: Vec<String> = Vec::new();
        let mut stat_of: Vec<Option<StatOf>> = Vec::new();
        let mut clustsim = Vec::new();
        let mut from_ffs = false;
        if lower.ends_with(".mgh") || lower.ends_with(".mgz") {
            // Per vertex: N×1×1, frames a time series.
            frames = vb_core::mgh::read_vertex_values(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .map(|(_, f)| f)
                .ok_or_else(|| {
                    crate::i18n::tr("这是体积，不是表面上的图。", "This is a volume, not a surface map.")
                        .to_owned()
                })?;
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("smp"))
        {
            frames = vb_core::bv::read_smp(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .into_iter()
                .next()
                .map(|(_, v)| vec![v])
                .unwrap_or_default();
        } else if crate::cifti::kind(path).is_some() {
            // The CIFTI surface structure with as many vertices as this.
            frames = crate::cifti::read(path)?
                .surfaces
                .into_iter()
                .find(|s| s.values.len() == n)
                .map(|s| vec![s.values])
                .unwrap_or_default();
        } else if lower.ends_with(".gii") {
            // Several arrays: a time series or sub-bricks (SurfStats 01 A).
            let g = vb_mesh::gifti::read_gifti(path).map_err(|e| format!("{}: {e}", path.display()))?;
            from_ffs = g.meta("mesh_fingerprint").is_some();
            clustsim = clustsim_tables(&g.meta);
            for (a, c) in g.arrays.into_iter().zip(g.columns) {
                names.push(c.get("Name").unwrap_or("").to_string());
                stat_of.push(StatOf::from_meta(c.get("StatCode"), c.get("StatParams"), &c.intent));
                intents.push(c.intent);
                frames.push(a);
            }
        } else {
            frames = vec![read_curv(path)?];
        }
        if let Some((m, _)) = via {
            // Whole numbers (labels, masks): the nearest corner.
            let whole = intents.iter().any(|i| i == "LABEL")
                || frames
                    .first()
                    .is_some_and(|f| f.iter().all(|v| !v.is_finite() || v.fract() == 0.0));
            frames = frames.iter().map(|f| m.apply(f, whole)).collect();
        }
        // R4: beside an ffs result, its coverage: vertices whose footprint
        // is less than half inside the EPI have no value.
        if let Some(cov) = coverage_beside(path) {
            let cov = match via {
                Some((m, _)) => m.apply(&cov, false),
                None => cov,
            };
            for f in frames.iter_mut().filter(|f| f.len() == cov.len()) {
                for (v, c) in f.iter_mut().zip(&cov) {
                    if c.is_nan() || *c < 0.5 {
                        *v = f32::NAN;
                    }
                }
            }
        }
        // Only the frames of this surface's vertices.
        let keep: Vec<bool> = frames.iter().map(|f| f.len() == n).collect();
        fn pick<T>(v: Vec<T>, keep: &[bool]) -> Vec<T> {
            v.into_iter()
                .zip(keep)
                .filter(|(_, k)| **k)
                .map(|(x, _)| x)
                .collect()
        }
        if names.len() == keep.len() {
            names = pick(names, &keep);
            intents = pick(intents, &keep);
            stat_of = pick(stat_of, &keep);
        }
        frames = pick(frames, &keep);
        if frames.is_empty() {
            return Err(crate::i18n::tr(
                "这个表面图的顶点数和表面不一致。",
                "This map's vertex count does not match the surface.",
            )
            .to_owned());
        }
        let series = is_series(&intents, &names, frames.len(), from_ffs);
        // Sub-bricks open on the first statistic.
        let frame = if series {
            0
        } else {
            stat_of.iter().position(Option::is_some).unwrap_or(0)
        };
        let values = frames[frame].clone();
        if frames.len() < 2 {
            frames.clear();
        }
        let mut sorted: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
        sorted.sort_by(f32::total_cmp);
        let at = |q: f64| {
            sorted
                .get(((sorted.len() as f64 - 1.0) * q) as usize)
                .copied()
                .unwrap_or(0.0)
        };
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        let geometry = crate::source3d::is_geometry_map(&name);
        let peak = sorted
            .first()
            .map_or(0.0, |v| v.abs())
            .max(sorted.last().map_or(0.0, |v| v.abs()));
        // The threshold by what the column says it is, else by the name.
        let named = match names.get(frame) {
            Some(f) if !f.is_empty() => format!("{name} {f}"),
            _ => name.clone(),
        };
        let threshold = if name.to_ascii_lowercase().contains("sig") {
            // −log10(p): p < 0.01.
            2.0f32.min(peak * 0.5)
        } else {
            let range = (sorted.first().copied().unwrap_or(0.0), sorted.last().copied().unwrap_or(0.0));
            let kind = match stat_of.get(frame).copied().flatten().map(|s| s.code) {
                Some(3) => format!("{named} tstat"),
                Some(4) => format!("{named} fstat"),
                Some(5) => format!("{named} zstat"),
                _ => named,
            };
            crate::overlays::automatic_threshold(&kind, range)
        };
        let map = VertexMap {
            name,
            range: (at(0.02), at(0.98)),
            values,
            frames,
            frame,
            threshold,
            peak,
            visible: true,
            names,
            stat_of,
            series,
            cut: None,
            via: via.map(|(_, t)| t.to_string()),
            clustsim,
            path: Some(path.to_path_buf()),
            only: None,
            kept: None,
        };
        if geometry {
            self.map = Some(map);
        } else {
            self.stats.retain(|s| s.name != map.name);
            self.stats.push(map);
        }
        Ok(())
    }

    /// Attach a FreeSurfer `.label` (vertex number, x, y, z, value per
    /// line) as a region, drawn as its outline.
    pub fn load_roi(&mut self, path: &Path) -> Result<(), String> {
        let n = self.vertices();
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let bad = || format!("{}: not a FreeSurfer label", path.display());
        let mut lines = text.lines().filter(|l| !l.starts_with('#'));
        let count: usize = lines.next().and_then(|l| l.trim().parse().ok()).ok_or_else(bad)?;
        let mut inside = vec![false; n];
        for l in lines.take(count) {
            let v: usize = l
                .split_whitespace()
                .next()
                .and_then(|w| w.parse().ok())
                .ok_or_else(bad)?;
            if v >= n {
                return Err(crate::i18n::tr(
                    "这个标签的顶点超出了表面。",
                    "This label's vertices are not on the surface.",
                )
                .to_owned());
            }
            inside[v] = true;
        }
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        self.rois.retain(|r| r.name != name);
        let color = ROI_COLORS[self.rois.len() % ROI_COLORS.len()];
        let mut roi = Roi::new(name, inside, &self.chunk.indices, color);
        roi.path = Some(path.to_path_buf());
        self.rois.push(roi);
        Ok(())
    }

    /// Attach a FreeSurfer annotation (`lh.aparc.annot`).
    pub fn load_annotation(&mut self, path: &Path) -> Result<(), String> {
        let n = self.chunk.positions.len();
        let colors = if crate::cifti::kind(path).is_some() {
            let c = crate::cifti::read(path)?;
            let keys = c
                .surfaces
                .into_iter()
                .find(|s| s.values.len() == n)
                .map(|s| s.values)
                .unwrap_or_default();
            if keys.len() != n {
                return Err(crate::i18n::tr(
                    "这个标注的顶点数和表面不一致。",
                    "This annotation's vertex count does not match the surface.",
                )
                .to_owned());
            }
            keys.iter()
                .map(|&k| {
                    c.labels
                        .iter()
                        .find(|(key, _)| k.is_finite() && k != 0.0 && *key == k as i32)
                        .map_or([0x80, 0x80, 0x80], |(_, rgb)| *rgb)
                })
                .collect()
        } else if path
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".gii")
        {
            let colors = vb_mesh::gifti::read_gifti(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .label_colors()
                .unwrap_or_default();
            if colors.len() != n {
                return Err(crate::i18n::tr(
                    "这个标注的顶点数和表面不一致。",
                    "This annotation's vertex count does not match the surface.",
                )
                .to_owned());
            }
            colors
        } else {
            read_annot(path, n)?
        };
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        self.annotation = Some(Annotation { name, colors });
        Ok(())
    }

    /// Positions as read from the file (tkReg mm for FreeSurfer).
    pub fn raw_positions(&self) -> &[[f32; 3]] {
        &self.raw
    }

    /// Number of vertices (maps must match it).
    pub fn vertices(&self) -> usize {
        self.chunk.positions.len()
    }

    /// Vertex colour for the 3D view: a region's outline in its colour;
    /// else the top statistic that passes its threshold; else the
    /// colouring below.
    pub fn vertex_color(&self, i: usize) -> [u8; 3] {
        if let Some(r) = self.rois.iter().rev().find(|r| r.visible && r.edge.get(i) == Some(&true)) {
            return r.color;
        }
        self.data_color(i)
    }

    /// The statistic over the colouring, without the regions.
    /// A cheap fingerprint of everything its colours come from (maps,
    /// statistics, regions, parcellation, projection, its colour): the
    /// 3D frame and its kept colours change with it, whatever loaded or
    /// changed them.
    pub fn colour_sig(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        // A vector by where it is, its length and a sample of it.
        fn vec_sig<T: Copy>(h: &mut impl Hasher, v: &[T], bits: impl Fn(T) -> u64) {
            h.write_usize(v.as_ptr() as usize);
            h.write_usize(v.len());
            let step = (v.len() / 61).max(1);
            for x in v.iter().step_by(step) {
                h.write_u64(bits(*x));
            }
        }
        let map = |h: &mut std::collections::hash_map::DefaultHasher, m: &VertexMap| {
            m.name.hash(h);
            vec_sig(h, &m.values, |x: f32| u64::from(x.to_bits()));
            (m.frame, m.cut, m.visible, m.threshold.to_bits(), m.peak.to_bits(), m.only).hash(h);
            m.kept.as_ref().map(|k| std::sync::Arc::as_ptr(k) as usize).hash(h);
        };
        self.color.hash(&mut h);
        self.stats_shown.hash(&mut h);
        if let Some(m) = &self.map {
            map(&mut h, m);
        }
        self.stats.len().hash(&mut h);
        for m in &self.stats {
            map(&mut h, m);
        }
        self.rois.len().hash(&mut h);
        for r in &self.rois {
            (r.visible, r.color, r.fill).hash(&mut h);
            // Painted in place: the whole edge (bits, cheap).
            r.edge.hash(&mut h);
            r.inside.hash(&mut h);
        }
        if let Some(a) = &self.annotation {
            a.name.hash(&mut h);
            vec_sig(&mut h, &a.colors, |c: [u8; 3]| u64::from(u32::from_le_bytes([c[0], c[1], c[2], 0])));
        }
        if let Some(p) = &self.projection {
            vec_sig(&mut h, p, |c: Option<[u8; 3]>| c.map_or(1 << 40, |c| u64::from(u32::from_le_bytes([c[0], c[1], c[2], 0]))));
        }
        h.finish()
    }

    pub fn data_color(&self, i: usize) -> [u8; 3] {
        for s in self.stats.iter().rev().filter(|s| s.visible && self.stats_shown) {
            let v = s.values.get(i).copied().unwrap_or(f32::NAN);
            // Sub-bricks: the cut frame decides, the colour frame colours.
            let cut = s.test_values();
            let x = cut.get(i).copied().unwrap_or(f32::NAN);
            let sign_ok = s.only.is_none_or(|pos| (x > 0.0) == pos);
            let kept = s.kept.as_ref().is_none_or(|k| k.get(i) == Some(&true));
            if v.is_finite() && x.is_finite() && x.abs() >= s.threshold && s.threshold > 0.0 && sign_ok && kept {
                let t = if std::ptr::eq(cut, &s.values[..]) {
                    (v.abs() - s.threshold) / (s.peak - s.threshold).max(1e-6)
                } else {
                    v.abs() / s.peak.max(1e-6)
                };
                return vb_render::OverlayMap::Hot.color(v > 0.0, t);
            }
        }
        self.base_color(i)
    }

    /// The colouring under the statistics: ON SURFACE, the annotation,
    /// else curvature in two greys and other geometry in a grey ramp
    /// (board SurfaceData 04: grey, so it never competes with a
    /// statistic), else plain.
    fn base_color(&self, i: usize) -> [u8; 3] {
        if let Some(p) = &self.projection {
            if let Some(c) = p.get(i).copied().flatten() {
                return c;
            }
            // Below threshold: curvature grey when a curv map is on, so
            // sulci and gyri still read.
            if let Some(m) = self.map.as_ref().filter(|m| m.name.contains("curv")) {
                return if m.values[i] > 0.0 {
                    [0x6E, 0x6E, 0x6E]
                } else {
                    [0xA8, 0xA8, 0xA8]
                };
            }
            return [0x9A, 0x9A, 0x9A];
        }
        if let Some(a) = &self.annotation {
            return a.colors[i];
        }
        if let Some(m) = &self.map {
            // No value (a CIFTI's medial wall): the plain surface.
            if !m.values[i].is_finite() {
                return [0xC8, 0xC8, 0xC8];
            }
            let n = m.name.to_ascii_lowercase();
            if n.contains("curv") || n.contains("sulc") {
                return if (m.values[i] > 0.0) == n.contains("curv") {
                    [0x6E, 0x6E, 0x6E]
                } else {
                    [0xA8, 0xA8, 0xA8]
                };
            }
            let (lo, hi) = m.range;
            let t = ((m.values[i] - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0);
            let g = (0x50 as f32 + t * (0xD8 - 0x50) as f32).round() as u8;
            return [g, g, g];
        }
        [0xC8, 0xC8, 0xC8]
    }
}

/// What a row of surface maps in LAYERS holds (board SurfaceData 01 A):
/// one statistic or region, the two hemispheres' namesakes together.
#[derive(Debug, Clone, PartialEq)]
pub struct MapGroup {
    /// `sig.mgh` for lh.sig.mgh + rh.sig.mgh; the file name when alone.
    pub key: String,
    /// `lh.sig.mgh → lh.pial`, or `sig.mgh → pial` for both hemispheres.
    pub title: String,
    pub roi: bool,
    /// (mesh, statistic or region) of each member.
    pub members: Vec<(usize, usize)>,
    pub visible: bool,
}

/// A map's name without its hemisphere (`lh.sig.mgh` → `sig.mgh`).
pub fn without_hemi(name: &str) -> String {
    let n = name
        .strip_prefix("lh.")
        .or_else(|| name.strip_prefix("rh."))
        .unwrap_or(name);
    n.replace("hemi-L_", "").replace("hemi-R_", "")
}

/// The surface maps of `meshes`, grouped across hemispheres, statistics
/// first, in the order they came.
pub fn map_groups(meshes: &[MeshLayer]) -> Vec<MapGroup> {
    let mut out: Vec<MapGroup> = Vec::new();
    for roi in [false, true] {
        for (k, m) in meshes.iter().enumerate() {
            let names: Vec<(String, bool)> = if roi {
                m.rois.iter().map(|r| (r.name.clone(), r.visible)).collect()
            } else {
                m.stats.iter().map(|s| (s.name.clone(), s.visible)).collect()
            };
            // A region belongs to its hemisphere, not to one of its
            // shapes (board I3DConflicts 6): → lh.
            let hemi = crate::source3d::fs_kind(&m.file_name()).map(|(h, _)| {
                if h == crate::source3d::Hemi::Rh { "rh" } else { "lh" }
            });
            for (j, (name, visible)) in names.into_iter().enumerate() {
                let key = without_hemi(&name);
                match out.iter_mut().find(|g| g.roi == roi && g.key == key) {
                    Some(g) => {
                        g.members.push((k, j));
                        g.visible |= visible;
                        g.title = match (roi, hemi) {
                            (true, Some(_)) => format!("{key} → lh · rh"),
                            _ => format!("{key} → {}", without_hemi(&m.name)),
                        };
                    }
                    None => out.push(MapGroup {
                        key,
                        title: match (roi, hemi) {
                            (true, Some(h)) => format!("{name} → {h}"),
                            _ => format!("{name} → {}", m.name),
                        },
                        roi,
                        members: vec![(k, j)],
                        visible,
                    }),
                }
            }
        }
    }
    out
}

/// Hemisphere and kind of a FreeSurfer surface name (`lh.white` →
/// ("lh", "white")).
/// A mesh's hemisphere, kind and the rest of its name, from FreeSurfer's
/// `lh.pial` or a BIDS/fMRIPrep `sub-01_hemi-L_smoothwm.surf.gii`
/// (smoothwm is the white surface; issue #10).
fn hemi_kind(m: &MeshLayer) -> Option<(String, String, String)> {
    let file = m.file_name();
    if let Some((hemi, kind)) = file.split_once('.')
        && matches!(hemi, "lh" | "rh")
    {
        return Some((hemi.into(), kind.into(), String::new()));
    }
    let stem = file.split('.').next()?;
    let parts: Vec<&str> = stem.split('_').collect();
    let (suffix, rest) = parts.split_last()?;
    let hemi = match rest.iter().find_map(|p| p.strip_prefix("hemi-"))? {
        "L" | "l" => "lh",
        "R" | "r" => "rh",
        _ => return None,
    };
    let kind = match *suffix {
        "smoothwm" => "white",
        k => k,
    };
    let rest: Vec<&str> = rest.iter().copied().filter(|p| !p.starts_with("hemi-")).collect();
    Some((hemi.into(), kind.into(), rest.join("_")))
}

/// For mesh `k`, its white and pial pair (same hemisphere and name
/// otherwise, same vertices and triangles), as indices into `meshes`.
pub fn white_pial(meshes: &[MeshLayer], k: usize) -> Option<(usize, usize)> {
    let (hemi, _, rest) = hemi_kind(&meshes[k])?;
    let me = &meshes[k].chunk;
    let find = |want: &str| {
        meshes.iter().position(|m| {
            hemi_kind(m).is_some_and(|(h, kind, r)| h == hemi && r == rest && kind.starts_with(want))
                && m.vertices() == me.positions.len()
                && m.chunk.indices == me.indices
                && m.placed()
        })
    };
    Some((find("white")?, find("pial")?))
}

/// Where mesh `k` samples a volume at cortical depth `depth` (0 white,
/// 1 pial): between its white and pial pair when both are loaded, else
/// on itself. Scanner millimetres, one point per vertex; the flag says
/// whether the depth was used.
pub fn sample_points(meshes: &[MeshLayer], k: usize, depth: f32) -> (Vec<[f64; 3]>, bool) {
    match white_pial(meshes, k) {
        Some((w, p)) => {
            let (w, p) = (&meshes[w].chunk.positions, &meshes[p].chunk.positions);
            let pts = w
                .iter()
                .zip(p)
                .map(|(a, b)| std::array::from_fn(|i| (a[i] + depth * (b[i] - a[i])) as f64))
                .collect();
            (pts, true)
        }
        None => (
            meshes[k]
                .chunk
                .positions
                .iter()
                .map(|p| p.map(f64::from))
                .collect(),
            false,
        ),
    }
}

pub use vb_mesh::ribbon::{Combine, DEPTHS as RIBBON, equivolume_depth};

/// A third of each incident triangle's area, per vertex (mm²).
pub fn vertex_areas(positions: &[[f32; 3]], indices: &[u32]) -> Vec<f64> {
    vb_mesh::ribbon::vertex_areas(positions, indices)
        .into_iter()
        .map(f64::from)
        .collect()
}

/// Where mesh `k` reads a volume across its ribbon: for each vertex, a
/// point at each of `RIBBON[layers]` (equivolume), between its white and
/// pial pair. Without the pair: one point, on the mesh itself. Scanner
/// millimetres; the flag says whether the ribbon was used.
pub fn ribbon_points(
    meshes: &[MeshLayer],
    k: usize,
    layers: std::ops::RangeInclusive<usize>,
) -> (Vec<Vec<[f64; 3]>>, bool) {
    let Some((w, p)) = white_pial(meshes, k) else {
        let (pts, _) = sample_points(meshes, k, 0.5);
        return (pts.into_iter().map(|p| vec![p]).collect(), false);
    };
    let (wc, pc) = (&meshes[w].chunk, &meshes[p].chunk);
    let (aw, ap) = (
        vertex_areas(&wc.positions, &wc.indices),
        vertex_areas(&pc.positions, &pc.indices),
    );
    let alphas: Vec<f64> = RIBBON
        .get(layers)
        .unwrap_or(&RIBBON[..])
        .iter()
        .map(|a| f64::from(*a))
        .collect();
    let pts = (0..wc.positions.len())
        .map(|v| {
            let (a, b) = (wc.positions[v].map(f64::from), pc.positions[v].map(f64::from));
            alphas
                .iter()
                .map(|al| {
                    let d = equivolume_depth(*al, aw[v], ap[v]);
                    std::array::from_fn(|i| a[i] + d * (b[i] - a[i]))
                })
                .collect()
        })
        .collect();
    (pts, true)
}

/// ON SURFACE as drawn (board SurfStats 03 A): the layer's ribbon (its
/// grids, test and colours; no meshes) and, by mesh index, each mesh's
/// white / pial points: its pair's, or its own when it has none.
#[derive(Clone)]
pub struct SurfaceRibbon {
    pub ribbon: vb_mesh::ribbon::Ribbon,
    pub per_mesh: Vec<Option<std::sync::Arc<vb_mesh::ribbon::RibbonMesh>>>,
}

impl SurfaceRibbon {
    /// The ribbon for chunks that are meshes `ix` in order, after `skip`
    /// chunks of something else.
    pub fn for_chunks(&self, skip: usize, ix: impl IntoIterator<Item = usize>) -> vb_mesh::ribbon::Ribbon {
        let mut r = self.ribbon.clone();
        r.meshes = std::iter::repeat_n(None, skip)
            .chain(ix.into_iter().map(|i| self.per_mesh.get(i).cloned().flatten()))
            .collect();
        r
    }
}

/// Every mesh's white / pial points for the ribbon: between its pair, or
/// on itself (both points the same) without one.
pub fn ribbon_meshes(meshes: &[MeshLayer]) -> Vec<Option<std::sync::Arc<vb_mesh::ribbon::RibbonMesh>>> {
    let mut made: std::collections::HashMap<(usize, usize), std::sync::Arc<vb_mesh::ribbon::RibbonMesh>> =
        std::collections::HashMap::new();
    (0..meshes.len())
        .map(|k| {
            if !meshes[k].placed() {
                return None;
            }
            Some(match white_pial(meshes, k) {
                Some((w, p)) => made
                    .entry((w, p))
                    .or_insert_with(|| {
                        std::sync::Arc::new(vb_mesh::ribbon::RibbonMesh::new(
                            &meshes[w].chunk.positions,
                            &meshes[p].chunk.positions,
                            &meshes[w].chunk.indices,
                        ))
                    })
                    .clone(),
                None => {
                    let c = &meshes[k].chunk;
                    std::sync::Arc::new(vb_mesh::ribbon::RibbonMesh::new(&c.positions, &c.positions, &c.indices))
                }
            })
        })
        .collect()
}

/// The coverage ffs writes beside a surface result
/// (`X.func.gii` → `X.coverage.shape.gii`): per vertex, the smallest share
/// of its footprint inside the EPI.
fn coverage_beside(path: &Path) -> Option<Vec<f32>> {
    let name = path.file_name()?.to_str()?;
    let stem = name.strip_suffix(".func.gii")?;
    let p = path.with_file_name(format!("{stem}.coverage.shape.gii"));
    if !p.is_file() {
        return None;
    }
    vb_mesh::gifti::read_gifti(&p).ok()?.arrays.into_iter().next()
}

/// `ribbon_meshes` with every white and pial point carried into another
/// space by `to` (SurfStats 07: the volume stays, the read points move);
/// a point with nowhere to go reads nothing. The areas stay the surface's.
pub fn ribbon_meshes_via(
    meshes: &[MeshLayer],
    to: &(dyn Fn([f64; 3]) -> Option<[f64; 3]> + Sync),
) -> Vec<Option<std::sync::Arc<vb_mesh::ribbon::RibbonMesh>>> {
    use rayon::prelude::*;
    let far = [1.0e9f32; 3];
    let carry = |pts: &[[f32; 3]]| -> Vec<[f32; 3]> {
        pts.par_iter()
            .map(|p| to(p.map(f64::from)).map_or(far, |q| q.map(|x| x as f32)))
            .collect()
    };
    let mut done: std::collections::HashMap<usize, std::sync::Arc<vb_mesh::ribbon::RibbonMesh>> =
        std::collections::HashMap::new();
    ribbon_meshes(meshes)
        .into_iter()
        .map(|r| {
            r.map(|r| {
                done.entry(std::sync::Arc::as_ptr(&r) as usize)
                    .or_insert_with(|| {
                        std::sync::Arc::new(vb_mesh::ribbon::RibbonMesh {
                            white: carry(&r.white),
                            pial: carry(&r.pial),
                            white_area: r.white_area.clone(),
                            pial_area: r.pial_area.clone(),
                        })
                    })
                    .clone()
            })
        })
        .collect()
}

fn be_i32(b: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be_f32(b: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// FreeSurfer "new" curvature format: magic 0xFFFFFF, vertex count, face
/// count, values per vertex, then big-endian floats.
pub fn read_curv(path: &Path) -> Result<Vec<f32>, String> {
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let bad = || format!("{}: not a FreeSurfer curvature file", path.display());
    if b.len() < 15 || b[..3] != [0xFF, 0xFF, 0xFF] {
        return Err(bad());
    }
    let n = be_i32(&b, 3).ok_or_else(bad)? as usize;
    let per = be_i32(&b, 11).ok_or_else(bad)?;
    if per != 1 || b.len() < 15 + 4 * n {
        return Err(bad());
    }
    Ok((0..n)
        .map(|i| be_f32(&b, 15 + 4 * i).unwrap_or(0.0))
        .collect())
}

/// FreeSurfer `.annot`: per-vertex labels and the colour table; returns a
/// colour per vertex (unlabelled vertices grey).
pub fn read_annot(path: &Path, vertices: usize) -> Result<Vec<[u8; 3]>, String> {
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let bad = || format!("{}: not a FreeSurfer annotation", path.display());
    let n = be_i32(&b, 0).ok_or_else(bad)? as usize;
    if n != vertices {
        return Err(crate::i18n::tr(
            "这个标注的顶点数和表面不一致。",
            "This annotation's vertex count does not match the surface.",
        )
        .to_owned());
    }
    let mut colors = vec![[0x80, 0x80, 0x80]; n];
    for k in 0..n {
        let vno = be_i32(&b, 4 + 8 * k).ok_or_else(bad)? as usize;
        let label = be_i32(&b, 8 + 8 * k).ok_or_else(bad)?;
        if vno < n && label != 0 {
            // The label value packs R + G·256 + B·65536.
            colors[vno] = [
                (label & 0xFF) as u8,
                ((label >> 8) & 0xFF) as u8,
                ((label >> 16) & 0xFF) as u8,
            ];
        }
    }
    Ok(colors)
}

/// The region names of a FreeSurfer annotation, per vertex ("" where
/// unnamed): its colour table names each packed colour.
pub fn read_annot_names(path: &Path, vertices: usize) -> Result<Vec<String>, String> {
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_annot_names(&b, vertices).ok_or_else(|| format!("{}: no colour table", path.display()))
}

fn parse_annot_names(b: &[u8], vertices: usize) -> Option<Vec<String>> {
    let n = usize::try_from(be_i32(b, 0)?).ok()?;
    if n != vertices {
        return None;
    }
    let mut packed = vec![0i32; n];
    for k in 0..n {
        let vno = usize::try_from(be_i32(b, 4 + 8 * k)?).ok()?;
        if vno < n {
            packed[vno] = be_i32(b, 8 + 8 * k)?;
        }
    }
    let mut o = 4 + 8 * n;
    if be_i32(b, o)? != 1 {
        return None;
    }
    o += 4;
    let text = |o: &mut usize| -> Option<String> {
        let len = usize::try_from(be_i32(b, *o)?).ok()?;
        let s = b.get(*o + 4..*o + 4 + len)?;
        *o += 4 + len;
        Some(String::from_utf8_lossy(s).trim_end_matches('\0').to_owned())
    };
    let entries = be_i32(b, o)?;
    o += 4;
    let mut names: Vec<(i32, String)> = Vec::new();
    if entries > 0 {
        text(&mut o)?;
        for _ in 0..entries {
            let name = text(&mut o)?;
            let rgb: Vec<i32> = (0..4).map(|k| be_i32(b, o + 4 * k)).collect::<Option<_>>()?;
            o += 16;
            names.push((rgb[0] + rgb[1] * 256 + rgb[2] * 65536, name));
        }
    } else {
        // Version 2: the largest index, the file name, then the entries.
        o += 4;
        text(&mut o)?;
        let count = be_i32(b, o)?;
        o += 4;
        for _ in 0..count {
            o += 4;
            let name = text(&mut o)?;
            let rgb: Vec<i32> = (0..4).map(|k| be_i32(b, o + 4 * k)).collect::<Option<_>>()?;
            o += 16;
            names.push((rgb[0] + rgb[1] * 256 + rgb[2] * 65536, name));
        }
    }
    Some(
        packed
            .iter()
            .map(|v| names.iter().find(|(k, _)| k == v).map_or_else(String::new, |(_, n)| n.clone()))
            .collect(),
    )
}

/// The annotation's region name at vertex `v` of `mesh` (read beside it).
pub fn annot_name_at(mesh: &MeshLayer, v: usize) -> Option<String> {
    let p = crate::source3d::annot_beside(mesh)?;
    read_annot_names(&p, mesh.vertices())
        .ok()?
        .get(v)
        .filter(|n| !n.is_empty())
        .cloned()
}

/// Both hemispheres' INFL (or SPHERE) opened as files sit where
/// FreeSurfer leaves them, each about its folded centre, and so run into
/// each other at the midline. Each moves out to its side until a 2 mm gap
/// is left between them (the midline halfway between their centres).
/// Idempotent; true when something moved.
pub fn keep_hemispheres_apart(meshes: &mut [MeshLayer]) -> bool {
    use crate::source3d::{fs_kind, FsSurface, Hemi};
    const GAP: f32 = 2.0;
    let mut moved = false;
    for kind in [FsSurface::Inflated, FsSurface::Sphere] {
        let find = |h: Hemi| {
            meshes
                .iter()
                .position(|m| m.placed() && !m.chunk.positions.is_empty() && fs_kind(&m.file_name()) == Some((h, kind)))
        };
        let (Some(l), Some(r)) = (find(Hemi::Lh), find(Hemi::Rh)) else {
            continue;
        };
        let xs = |m: &MeshLayer| {
            let p = &m.chunk.positions;
            let (lo, hi, sum) = p.iter().fold((f32::MAX, f32::MIN, 0.0f64), |(lo, hi, s), q| {
                (lo.min(q[0]), hi.max(q[0]), s + f64::from(q[0]))
            });
            (lo, hi, (sum / p.len() as f64) as f32)
        };
        let ((_, l_in, l_c), (r_in, _, r_c)) = (xs(&meshes[l]), xs(&meshes[r]));
        let mid = (l_c + r_c) / 2.0;
        // RAS: the left hemisphere's inner edge is its largest x.
        for (i, dx) in [(l, (mid - GAP / 2.0 - l_in).min(0.0)), (r, (mid + GAP / 2.0 - r_in).max(0.0))] {
            if dx.abs() > 1e-3 {
                meshes[i].chunk.positions.iter_mut().for_each(|q| q[0] += dx);
                moved = true;
            }
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_files_with_one_name_have_their_own_key() {
        // Issue #40: hiding left/cortex.surf.gii hid right/cortex.surf.gii.
        let tri = || (vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], vec![0, 1, 2]);
        let (r, i) = tri();
        let l = MeshLayer::build("cortex".into(), Path::new("/s/left/cortex.surf.gii"), r, i, None);
        let (r, i) = tri();
        let rt = MeshLayer::build("cortex".into(), Path::new("/s/right/cortex.surf.gii"), r, i, None);
        assert_eq!(l.file_name(), rt.file_name());
        assert_ne!(l.key(), rt.key());
    }

    /// A unit octahedron, scaled.
    fn octahedron(dir: &Path, scale: f32) -> PathBuf {
        let p = dir.join("shape.obj");
        let v = [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ];
        let f = [
            [1, 3, 5],
            [3, 2, 5],
            [2, 4, 5],
            [4, 1, 5],
            [3, 1, 6],
            [2, 3, 6],
            [4, 2, 6],
            [1, 4, 6],
        ];
        let mut text = String::new();
        for p in v {
            text.push_str(&format!(
                "v {} {} {}\n",
                p[0] * scale,
                p[1] * scale,
                p[2] * scale
            ));
        }
        for t in f {
            text.push_str(&format!("f {} {} {}\n", t[0], t[1], t[2]));
        }
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn an_obj_waits_for_align_then_cuts_the_slices() {
        let dir = std::env::temp_dir().join(format!("vb-mesh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut m = MeshLayer::open(&octahedron(&dir, 10.0)).unwrap();
        assert!(m.needs_align && !m.placed());
        let image = Affine([
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 2.0, 0.0, 0.0],
            [0.0, 0.0, 2.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]);
        m.set_align(Align::Image, &image);
        assert!(m.placed());
        assert_eq!(m.bounds(), ([-20.0; 3], [20.0; 3]));
        let view = View::orthogonal(vb_render::Plane::Axial, [0.0, 0.0, 0.0], 1.0, 100, 100);
        let segs = m.contour(&view);
        // The equator: a diamond of four edges, 20 mm from the centre.
        assert_eq!(segs.len(), 4);
        for [p, q] in segs {
            for (x, y) in [p, q] {
                let r = (x - 50.0).abs() + (y - 50.0).abs();
                assert!((r - 20.0).abs() < 1e-6, "{x} {y}");
            }
        }
        m.set_align(Align::File, &image);
        assert!(m.outside(
            vb_core::Dims([4, 4, 4]),
            &Affine([
                [1.0, 0.0, 0.0, 100.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ])
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn curvature_and_annotation_files_read() {
        let dir = std::env::temp_dir().join(format!("vb-mesh-curv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut b = vec![0xFF, 0xFF, 0xFF];
        b.extend(3i32.to_be_bytes());
        b.extend(2i32.to_be_bytes());
        b.extend(1i32.to_be_bytes());
        for v in [1.5f32, -0.5, 2.0] {
            b.extend(v.to_be_bytes());
        }
        let curv = dir.join("lh.thickness");
        std::fs::write(&curv, &b).unwrap();
        assert_eq!(read_curv(&curv).unwrap(), [1.5, -0.5, 2.0]);
        let mut a = Vec::new();
        a.extend(3i32.to_be_bytes());
        for (v, l) in [(0i32, 0x0000FFi32), (1, 0x00FF00), (2, 0)] {
            a.extend(v.to_be_bytes());
            a.extend(l.to_be_bytes());
        }
        let annot = dir.join("lh.aparc.annot");
        std::fs::write(&annot, &a).unwrap();
        assert_eq!(
            read_annot(&annot, 3).unwrap(),
            [[0xFF, 0, 0], [0, 0xFF, 0], [0x80, 0x80, 0x80]]
        );
        assert!(read_annot(&annot, 4).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_dense_cifti_colours_its_hemisphere() {
        let dir = std::env::temp_dir().join(format!("vb-mesh-cifti-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A tetrahedron: 4 vertices, like the test CIFTI's left cortex.
        let obj = dir.join("lh.obj");
        std::fs::write(
            &obj,
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 2 3\nf 1 2 4\nf 1 3 4\nf 2 3 4\n",
        )
        .unwrap();
        let mut m = MeshLayer::open(&obj).unwrap();
        m.set_align(Align::File, &Affine::IDENTITY);
        let ds = dir.join("a.dscalar.nii");
        crate::cifti::write_test(&ds, [1.0, 2.0, 3.0]);
        m.load_map(&ds).unwrap();
        // A dscalar is a statistic: laid over the grey (SurfaceData 01 A).
        let map = m.stats.first().unwrap();
        assert_eq!(map.values[2], 2.0);
        assert!(map.values[1].is_nan());
        let dl = dir.join("a.dlabel.nii");
        crate::cifti::write_test(&dl, [0.0, 2.0, 0.0]);
        m.load_annotation(&dl).unwrap();
        // A statistic over its threshold covers the regions; hidden, the
        // regions show.
        assert_ne!(m.vertex_color(2), [255, 0, 0]);
        m.stats[0].visible = false;
        assert_eq!(m.vertex_color(2), [255, 0, 0]);
        assert_eq!(m.vertex_color(0), [0x80, 0x80, 0x80]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn white_and_pial_pair_and_sample_between() {
        let tetra = |name: &str, z: f32| {
            let mut m = MeshLayer::build(
                name.into(),
                Path::new(name),
                vec![
                    [0.0, 0.0, z],
                    [1.0, 0.0, z],
                    [0.0, 1.0, z],
                    [0.0, 0.0, z + 1.0],
                ],
                vec![0, 1, 2, 0, 1, 3, 0, 2, 3, 1, 2, 3],
                Some(Affine::IDENTITY),
            );
            m.align = Some(Align::File);
            m
        };
        let meshes = vec![
            tetra("lh.white", 0.0),
            tetra("lh.pial", 2.0),
            tetra("rh.white", 9.0),
        ];
        assert_eq!(white_pial(&meshes, 1), Some((0, 1)));
        assert_eq!(white_pial(&meshes, 2), None, "no right pial");
        let (pts, between) = sample_points(&meshes, 0, 0.5);
        assert!(between);
        assert_eq!(pts[0], [0.0, 0.0, 1.0]);
        // fMRIPrep's GIFTI names: smoothwm is the white (issue #10); the
        // other hemisphere or another subject is no pair.
        let gifti = vec![
            tetra("sub-01_hemi-L_pial.surf.gii", 2.0),
            tetra("sub-01_hemi-L_smoothwm.surf.gii", 0.0),
            tetra("sub-02_hemi-L_smoothwm.surf.gii", 0.0),
            tetra("sub-01_hemi-R_smoothwm.surf.gii", 0.0),
        ];
        assert_eq!(white_pial(&gifti, 0), Some((1, 0)));
        assert_eq!(white_pial(&gifti, 2), None);
        assert_eq!(white_pial(&gifti, 3), None);
        let (pts, between) = sample_points(&meshes, 2, 0.5);
        assert!(!between);
        assert_eq!(pts[0], [0.0, 0.0, 9.0]);
        // A projection wins over everything, and below threshold shows grey.
        let mut m = tetra("lh.pial", 0.0);
        m.projection = Some(vec![Some([1, 2, 3]), None, None, None]);
        assert_eq!(m.vertex_color(0), [1, 2, 3]);
        assert_eq!(m.vertex_color(1), [0x9A, 0x9A, 0x9A]);
    }

    /// Board SurfStats 03′ A: five equivolume depths, combined.
    #[test]
    fn the_ribbon_is_read_at_equivolume_depths() {
        // Equal areas: the depth is the volume fraction; a larger pial
        // (a crown) pushes the middle towards pial.
        assert!((equivolume_depth(0.3, 2.0, 2.0) - 0.3).abs() < 1e-12);
        let crown = equivolume_depth(0.5, 1.0, 3.0);
        assert!(crown > 0.5 && crown < 1.0, "{crown}");
        let fundus = equivolume_depth(0.5, 3.0, 1.0);
        assert!(fundus < 0.5 && fundus > 0.0, "{fundus}");
        // The volume between white and the depth is the fraction asked.
        let (aw, ap, d) = (1.0, 3.0, crown);
        let vol = aw * d + 0.5 * (ap - aw) * d * d;
        assert!((vol / (0.5 * (aw + ap)) - 0.5).abs() < 1e-9);
        // A tetrahedron's faces: a third of each face to its corners.
        let areas = vertex_areas(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            &[0, 1, 2],
        );
        // f32 areas: single precision.
        assert!(areas.iter().all(|a| (a - 0.5 / 3.0).abs() < 1e-6));
        // Combining: the mean, the value farthest from 0 with its sign,
        // the median; nothing read is nothing.
        assert_eq!(Combine::Mean.of(vec![1.0, 2.0, 6.0]), Some(3.0));
        assert_eq!(Combine::Max.of(vec![1.0, -4.0, 3.0]), Some(-4.0));
        assert_eq!(Combine::Median.of(vec![5.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(Combine::Median.of(vec![4.0, 1.0, 2.0, 3.0]), Some(2.5));
        assert_eq!(Combine::Mean.of(Vec::new()), None);
        assert_eq!(Combine::Median.next().next().next(), Combine::Median);
    }

    #[test]
    fn ribbon_points_lie_between_white_and_pial() {
        let tetra = |name: &str, z: f32| {
            let mut m = MeshLayer::build(
                name.into(),
                Path::new(name),
                vec![
                    [0.0, 0.0, z],
                    [1.0, 0.0, z],
                    [0.0, 1.0, z],
                    [0.0, 0.0, z + 1.0],
                ],
                vec![0, 1, 2, 0, 1, 3, 0, 2, 3, 1, 2, 3],
                Some(Affine::IDENTITY),
            );
            m.align = Some(Align::File);
            m
        };
        let meshes = vec![tetra("lh.white", 0.0), tetra("lh.pial", 2.0), tetra("rh.white", 9.0)];
        // Same shape, shifted: equal areas, so the depths are the fractions.
        let (pts, between) = ribbon_points(&meshes, 1, 0..=RIBBON.len() - 1);
        assert!(between);
        assert_eq!(pts.len(), 4);
        let z: Vec<f64> = pts[0].iter().map(|p| p[2]).collect();
        for (got, want) in z.iter().zip(RIBBON) {
            assert!((got - 2.0 * f64::from(want)).abs() < 1e-6, "{z:?}");
        }
        // One depth alone; no pair reads on the mesh itself.
        let (pts, _) = ribbon_points(&meshes, 0, 2..=2);
        assert_eq!(pts[0].len(), 1);
        assert!((pts[0][0][2] - 1.0).abs() < 1e-6);
        let (pts, between) = ribbon_points(&meshes, 2, 0..=4);
        assert!(!between);
        assert_eq!(pts[0], vec![[0.0, 0.0, 9.0]]);
    }
}
