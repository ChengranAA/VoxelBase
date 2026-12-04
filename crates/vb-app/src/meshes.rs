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
#[derive(Debug, Clone)]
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
}

impl VertexMap {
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

/// A region of a surface (FreeSurfer `.label`): drawn as its outline.
#[derive(Debug, Clone)]
pub struct Roi {
    pub name: String,
    pub inside: Vec<bool>,
    pub edge: Vec<bool>,
    pub visible: bool,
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
fn subject_tkr_to_scanner(surface: &Path) -> Option<Affine> {
    let subject = surface.parent()?.parent()?;
    ["orig", "T1", "brain", "brainmask", "norm"]
        .iter()
        .flat_map(|v| ["mgz", "mgh"].map(|e| subject.join(format!("mri/{v}.{e}"))))
        .find(|p| p.is_file())
        .and_then(|p| vb_core::mgh::read_header(p).ok())
        .and_then(|h| h.geometry.tkr_to_scanner())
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
                let world = s
                    .reference
                    .and_then(|g| g.tkr_to_scanner())
                    .or_else(|| subject_tkr_to_scanner(path));
                let indices = s.mesh.triangles.iter().flatten().copied().collect();
                let mut layer = Self::build(name, path, s.mesh.positions, indices, world);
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
        let n = self.chunk.positions.len();
        let lower = path.to_string_lossy().to_ascii_lowercase();
        let mut frames: Vec<Vec<f32>> = Vec::new();
        let values = if lower.ends_with(".mgh") || lower.ends_with(".mgz") {
            // Per vertex: N×1×1, frames a time series.
            frames = vb_core::mgh::read_vertex_values(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .map(|(_, f)| f)
                .ok_or_else(|| {
                    crate::i18n::tr("这是体积，不是表面上的图。", "This is a volume, not a surface map.")
                        .to_owned()
                })?;
            frames.first().cloned().unwrap_or_default()
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("smp"))
        {
            vb_core::bv::read_smp(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .into_iter()
                .next()
                .map(|(_, v)| v)
                .unwrap_or_default()
        } else if crate::cifti::kind(path).is_some() {
            // The CIFTI surface structure with as many vertices as this.
            crate::cifti::read(path)?
                .surfaces
                .into_iter()
                .find(|s| s.values.len() == n)
                .map(|s| s.values)
                .unwrap_or_default()
        } else if path
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".gii")
        {
            // Several arrays: one frame each (func.gii time series).
            frames = vb_mesh::gifti::read_gifti(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .arrays
                .into_iter()
                .filter(|a| a.len() == n)
                .collect();
            frames.first().cloned().unwrap_or_default()
        } else {
            read_curv(path)?
        };
        if frames.len() < 2 {
            frames.clear();
        }
        if values.len() != self.chunk.positions.len() {
            return Err(crate::i18n::tr(
                "这个表面图的顶点数和表面不一致。",
                "This map's vertex count does not match the surface.",
            )
            .to_owned());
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
        let threshold = if name.to_ascii_lowercase().contains("sig") {
            // −log10(p): p < 0.01.
            2.0f32.min(peak * 0.5)
        } else {
            let range = (sorted.first().copied().unwrap_or(0.0), sorted.last().copied().unwrap_or(0.0));
            crate::overlays::automatic_threshold(&name, range)
        };
        let map = VertexMap {
            name,
            range: (at(0.02), at(0.98)),
            values,
            frames,
            frame: 0,
            threshold,
            peak,
            visible: true,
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
        // The outline: inside vertices with a neighbour outside.
        let mut edge = vec![false; n];
        for t in self.chunk.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| i as usize);
            for (p, q) in [(a, b), (b, c), (c, a)] {
                if inside[p] != inside[q] {
                    edge[if inside[p] { p } else { q }] = true;
                }
            }
        }
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        self.rois.retain(|r| r.name != name);
        self.rois.push(Roi {
            name,
            inside,
            edge,
            visible: true,
        });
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

    /// Number of vertices (maps must match it).
    pub fn vertices(&self) -> usize {
        self.chunk.positions.len()
    }

    /// Vertex colour for the 3D view: a region's outline white; else the
    /// top statistic that passes its threshold; else the colouring below.
    pub fn vertex_color(&self, i: usize) -> [u8; 3] {
        if self.rois.iter().any(|r| r.visible && r.edge[i]) {
            return [0xF4, 0xF4, 0xF4];
        }
        for s in self.stats.iter().rev().filter(|s| s.visible && self.stats_shown) {
            let v = s.values.get(i).copied().unwrap_or(f32::NAN);
            if v.is_finite() && v.abs() >= s.threshold && s.threshold > 0.0 {
                let t = (v.abs() - s.threshold) / (s.peak - s.threshold).max(1e-6);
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
            for (j, (name, visible)) in names.into_iter().enumerate() {
                let key = without_hemi(&name);
                match out.iter_mut().find(|g| g.roi == roi && g.key == key) {
                    Some(g) => {
                        g.members.push((k, j));
                        g.visible |= visible;
                        let host = without_hemi(&m.name);
                        g.title = format!("{key} → {host}");
                    }
                    None => out.push(MapGroup {
                        key,
                        title: format!("{name} → {}", m.name),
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
}
