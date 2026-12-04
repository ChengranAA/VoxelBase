//! The SURFACE strip (boards I3DFlatmap 03 A, I3DConflicts 1): a
//! FreeSurfer hemisphere's five shapes in a row, PIAL · WHITE · INFL ·
//! SPHERE · FLAT. Their vertices are the same, so any place between two
//! of them is the positions blended; a click on a word glides there
//! (`surface.morph`, two beats), a drag stops anywhere.
//!
//! FLAT comes from a FreeSurfer patch beside the surface (`lh.cortex.patch.flat`,
//! `lh.full.flat.patch.3d`); without one it is the sphere laid flat by an
//! equal-area projection about the lateral pole (board I3DFlatmap 01 C).

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::meshes::MeshLayer;
use crate::source3d::{FsSurface, Hemi, fs_kind};

/// One of the five shapes, in the strip's order (by shape: folded to flat).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stop {
    Pial,
    White,
    Inflated,
    Sphere,
    Flat,
}

impl Stop {
    pub const ALL: [Stop; 5] = [Stop::Pial, Stop::White, Stop::Inflated, Stop::Sphere, Stop::Flat];

    pub fn word(self) -> &'static str {
        match self {
            Stop::Pial => "PIAL",
            Stop::White => "WHITE",
            Stop::Inflated => "INFL",
            Stop::Sphere => "SPHERE",
            Stop::Flat => "FLAT",
        }
    }

    /// Its place on the strip, 0..=4.
    pub fn at(self) -> f32 {
        self as usize as f32
    }

    pub fn surface(self) -> Option<FsSurface> {
        match self {
            Stop::Pial => Some(FsSurface::Pial),
            Stop::White => Some(FsSurface::White),
            Stop::Inflated => Some(FsSurface::Inflated),
            Stop::Sphere => Some(FsSurface::Sphere),
            Stop::Flat => None,
        }
    }

    pub fn of(k: FsSurface) -> Stop {
        match k {
            FsSurface::Pial => Stop::Pial,
            FsSurface::White => Stop::White,
            FsSurface::Inflated => Stop::Inflated,
            FsSurface::Sphere => Stop::Sphere,
        }
    }

    pub fn from_word(w: &str) -> Option<Stop> {
        Stop::ALL.into_iter().find(|s| s.word().eq_ignore_ascii_case(w))
    }
}

/// A glide along the strip.
#[derive(Debug, Clone, Copy)]
pub struct SurfaceGlide {
    pub from: f32,
    pub to: f32,
    pub at: Instant,
}

/// A FreeSurfer patch: the vertices it keeps and their flat positions (mm).
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    /// (vertex, x, y).
    pub points: Vec<(usize, f32, f32)>,
}

/// Read a FreeSurfer patch (big-endian; the new format starts with -1,
/// then the count, then per point vertex number (+1, negative on the
/// border), x, y, z as floats; the old one has the count first and
/// coordinates as hundredths in shorts).
pub fn read_patch(path: &Path) -> Result<Patch, String> {
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_patch(&b).ok_or_else(|| format!("{}: not a FreeSurfer patch", path.display()))
}

fn parse_patch(b: &[u8]) -> Option<Patch> {
    let i32_at = |o: usize| b.get(o..o + 4).map(|s| i32::from_be_bytes([s[0], s[1], s[2], s[3]]));
    let f32_at = |o: usize| b.get(o..o + 4).map(|s| f32::from_be_bytes([s[0], s[1], s[2], s[3]]));
    let first = i32_at(0)?;
    let vertex = |v: i32| -> Option<usize> {
        if v > 0 {
            Some(v as usize - 1)
        } else if v < 0 {
            Some((-v) as usize - 1)
        } else {
            None
        }
    };
    let mut points = Vec::new();
    if first == -1 {
        let n = usize::try_from(i32_at(4)?).ok()?;
        if b.len() < 8 + n * 16 {
            return None;
        }
        for k in 0..n {
            let o = 8 + k * 16;
            let v = vertex(i32_at(o)?)?;
            points.push((v, f32_at(o + 4)?, f32_at(o + 8)?));
        }
    } else {
        let n = usize::try_from(first).ok()?;
        if n == 0 || b.len() < 4 + n * 10 {
            return None;
        }
        let i16_at = |o: usize| b.get(o..o + 2).map(|s| i16::from_be_bytes([s[0], s[1]]));
        for k in 0..n {
            let o = 4 + k * 10;
            let v = vertex(i32_at(o)?)?;
            points.push((
                v,
                f32::from(i16_at(o + 4)?) / 100.0,
                f32::from(i16_at(o + 6)?) / 100.0,
            ));
        }
    }
    Some(Patch { points })
}

/// Write a patch in the new format (for tests and for keeping a
/// projection).
pub fn write_patch(p: &Patch) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + p.points.len() * 16);
    out.extend_from_slice(&(-1i32).to_be_bytes());
    out.extend_from_slice(&(p.points.len() as i32).to_be_bytes());
    for &(v, x, y) in &p.points {
        out.extend_from_slice(&(v as i32 + 1).to_be_bytes());
        for f in [x, y, 0.0f32] {
            out.extend_from_slice(&f.to_be_bytes());
        }
    }
    out
}

/// The patch file beside a hemisphere's surface, if there is one.
pub fn patch_beside(surface: &Path, h: Hemi) -> Option<PathBuf> {
    let dir = surface.parent()?;
    let hw = if h == Hemi::Rh { "rh" } else { "lh" };
    let named = [
        format!("{hw}.cortex.patch.flat"),
        format!("{hw}.full.flat.patch.3d"),
        format!("{hw}.cortex.flat.patch.3d"),
        format!("{hw}.flat.patch.3d"),
    ];
    if let Some(p) = named.iter().map(|n| dir.join(n)).find(|p| p.is_file()) {
        return Some(p);
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = crate::source3d::file_name(p).to_ascii_lowercase();
            n.starts_with(&format!("{hw}.")) && n.contains("flat") && n.contains("patch")
        })
        .collect();
    found.sort();
    found.into_iter().next()
}

/// The sphere laid flat: Lambert's equal-area projection about the
/// lateral pole (−x for the left hemisphere, +x for the right), the far
/// third (around the medial pole) cut away. Flat x is anterior, y up; mm
/// on a sphere of the given positions' own radius.
pub fn project_sphere(sphere: &[[f32; 3]], h: Hemi) -> Patch {
    let n = sphere.len().max(1) as f32;
    let c = sphere.iter().fold([0f32; 3], |a, p| [a[0] + p[0], a[1] + p[1], a[2] + p[2]]);
    let c = c.map(|v| v / n);
    let r = sphere
        .iter()
        .map(|p| ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) + (p[2] - c[2]).powi(2)).sqrt())
        .sum::<f32>()
        / n;
    let side = if h == Hemi::Rh { 1.0 } else { -1.0 };
    let mut points = Vec::new();
    for (i, p) in sphere.iter().enumerate() {
        let q = [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
        let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt().max(1e-6);
        // Pole on +z: z along the lateral direction, x anterior, y up.
        let (x, y, z) = (q[1] / l, q[2] / l, side * q[0] / l);
        if z < -0.5 {
            continue;
        }
        let k = (2.0 / (1.0 + z)).sqrt() * r;
        points.push((i, x * k, y * k));
    }
    Patch { points }
}

/// Positions of the vertices on the flat map, placed seen from above:
/// anterior up the screen, the superior edge towards the midline, each
/// hemisphere on its own side of it. Vertices off the patch are None.
pub fn flat_positions(patch: &Patch, vertices: usize, h: Hemi, centre: [f32; 3]) -> Vec<Option<[f32; 3]>> {
    let mut out = vec![None; vertices];
    if patch.points.is_empty() {
        return out;
    }
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for &(_, x, y) in &patch.points {
        lo = [lo[0].min(x), lo[1].min(y)];
        hi = [hi[0].max(x), hi[1].max(y)];
    }
    let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let half_w = (hi[1] - lo[1]) / 2.0;
    // Up the flat map (superior) is towards the midline; the two
    // hemispheres 8 mm apart.
    let (sign, cx) = match h {
        Hemi::Rh => (-1.0, half_w + 4.0),
        _ => (1.0, -(half_w + 4.0)),
    };
    for &(v, x, y) in &patch.points {
        if v < vertices {
            out[v] = Some([cx + sign * (y - mid[1]), centre[1] + (x - mid[0]), centre[2]]);
        }
    }
    out
}

/// The centroid of positions.
pub fn centroid(p: &[[f32; 3]]) -> [f32; 3] {
    let n = p.len().max(1) as f32;
    p.iter()
        .fold([0f32; 3], |a, q| [a[0] + q[0], a[1] + q[1], a[2] + q[2]])
        .map(|v| v / n)
}

/// `p` moved so its centroid is `to`, and scaled about it by `k`.
pub fn recentre(p: &[[f32; 3]], to: [f32; 3], k: f32) -> Vec<[f32; 3]> {
    let c = centroid(p);
    p.iter()
        .map(|q| [to[0] + (q[0] - c[0]) * k, to[1] + (q[1] - c[1]) * k, to[2] + (q[2] - c[2]) * k])
        .collect()
}

/// The mean distance from the centroid.
pub fn mean_radius(p: &[[f32; 3]]) -> f32 {
    let c = centroid(p);
    p.iter()
        .map(|q| ((q[0] - c[0]).powi(2) + (q[1] - c[1]).powi(2) + (q[2] - c[2]).powi(2)).sqrt())
        .sum::<f32>()
        / p.len().max(1) as f32
}

/// One hemisphere's shapes ready to blend: positions per stop (None:
/// not there), all centred on the folded surface; FLAT's vertices off
/// the patch are kept where the sphere has them and their triangles are
/// dropped near FLAT.
#[derive(Debug, Clone)]
pub struct Shapes {
    pub hemi: Hemi,
    pub stops: [Option<Vec<[f32; 3]>>; 5],
    /// Vertices on the flat map.
    pub on_flat: Vec<bool>,
    pub indices: Vec<u32>,
}

impl Shapes {
    /// The stops there are, in order.
    pub fn present(&self) -> Vec<Stop> {
        Stop::ALL.into_iter().filter(|s| self.stops[*s as usize].is_some()).collect()
    }

    /// Positions at `at` (0..=4): between the two present stops around it.
    pub fn at(&self, at: f32) -> Option<Vec<[f32; 3]>> {
        let have = self.present();
        let first = *have.first()?;
        let last = *have.last()?;
        let at = at.clamp(first.at(), last.at());
        let lo = *have.iter().rev().find(|s| s.at() <= at + 1e-6)?;
        let hi = *have.iter().find(|s| s.at() >= at - 1e-6)?;
        let a = self.stops[lo as usize].as_ref()?;
        let b = self.stops[hi as usize].as_ref()?;
        if lo == hi || (hi.at() - lo.at()).abs() < 1e-6 {
            return Some(a.clone());
        }
        let t = (at - lo.at()) / (hi.at() - lo.at());
        Some(lerp(a, b, t))
    }

    /// The triangles drawn at `at`: near FLAT (past halfway from the stop
    /// before it), only those on the flat map.
    pub fn indices_at(&self, at: f32) -> Vec<u32> {
        let near_flat = self.stops[Stop::Flat as usize].is_some()
            && at > Stop::Flat.at() - 0.5
            && self.on_flat.iter().any(|x| !x);
        if !near_flat {
            return self.indices.clone();
        }
        self.indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|t| t.iter().all(|&i| self.on_flat[i as usize]))
            .flatten()
            .copied()
            .collect()
    }
}

/// `a` to `b` by `t`.
pub fn lerp(a: &[[f32; 3]], b: &[[f32; 3]], t: f32) -> Vec<[f32; 3]> {
    a.iter()
        .zip(b)
        .map(|(p, q)| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t, p[2] + (q[2] - p[2]) * t])
        .collect()
}

/// Gather a hemisphere's shapes from the open meshes (`patch`: a flat
/// map read beside them, if any).
pub fn shapes(meshes: &[MeshLayer], h: Hemi, patch: Option<&Patch>) -> Option<Shapes> {
    let of = |k: FsSurface| {
        meshes.iter().find(|m| {
            m.placed() && fs_kind(&m.file_name()) == Some((h, k))
        })
    };
    // The folded surface everything is centred on.
    let anchor = of(FsSurface::Pial).or_else(|| of(FsSurface::White))?;
    let n = anchor.vertices();
    let centre = centroid(&anchor.chunk.positions);
    let folded_r = mean_radius(&anchor.chunk.positions);
    let mut stops: [Option<Vec<[f32; 3]>>; 5] = Default::default();
    for k in FsSurface::ALL {
        let Some(m) = of(k).filter(|m| m.vertices() == n) else {
            continue;
        };
        let p = &m.chunk.positions;
        stops[Stop::of(k) as usize] = Some(match k {
            FsSurface::Pial | FsSurface::White => p.clone(),
            FsSurface::Inflated => recentre(p, centre, 1.0),
            // The sphere a little bigger than the folded brain.
            FsSurface::Sphere => recentre(p, centre, 1.15 * folded_r / mean_radius(p).max(1e-6)),
        });
    }
    let projected;
    let patch = match patch {
        Some(p) => Some(p),
        None => match &stops[Stop::Sphere as usize] {
            Some(s) => {
                projected = project_sphere(s, h);
                Some(&projected)
            }
            None => None,
        },
    };
    let mut on_flat = vec![false; n];
    if let Some(patch) = patch {
        let flat = flat_positions(patch, n, h, centre);
        if flat.iter().any(Option::is_some) {
            // Off the map: where the sphere (else the folded one) has it,
            // dropped with its triangles near FLAT.
            let base = stops[Stop::Sphere as usize].as_ref().unwrap_or(&anchor.chunk.positions);
            let pos = flat
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    on_flat[i] = f.is_some();
                    f.unwrap_or(base[i])
                })
                .collect();
            stops[Stop::Flat as usize] = Some(pos);
        }
    }
    Some(Shapes {
        hemi: h,
        stops,
        on_flat,
        indices: anchor.chunk.indices.clone(),
    })
}

/// Unit normals of a triangle mesh.
pub fn normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut n = vec![[0f32; 3]; positions.len()];
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0] as usize, t[1] as usize, t[2] as usize];
        let (pa, pb, pc) = (positions[a], positions[b], positions[c]);
        let u = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
        let v = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
        let f = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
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

/// A drawable chunk of `s` at `at`.
pub fn chunk_at(s: &Shapes, at: f32) -> Option<vb_mesh::Chunk> {
    let positions = s.at(at)?;
    let indices = s.indices_at(at);
    let n = positions.len();
    Some(vb_mesh::Chunk {
        normals: normals(&positions, &indices),
        labels: vec![0; n],
        curvature: vec![0.0; n],
        cells: vec![[0; 3]; n],
        positions,
        indices,
    })
}

/// Shapes and chunks kept while only the place on the strip changes.
#[derive(Default)]
pub struct Cache {
    /// (key of the meshes, hemisphere) → its shapes.
    shapes: Vec<(u64, Hemi, Option<std::sync::Arc<Shapes>>)>,
    /// (key, place) → per hemisphere (hemisphere, chunk, nearest mesh);
    /// the last few places (the shapes side by side ask for five).
    chunks: Vec<(u64, u32, std::sync::Arc<Vec<Drawn>>)>,
}

/// A hemisphere drawn by the strip.
#[derive(Debug, Clone)]
pub struct Drawn {
    pub hemi: Hemi,
    pub chunk: vb_mesh::Chunk,
    /// The open mesh of this hemisphere nearest on the strip: its
    /// colouring, opacity and file name stand for the drawn one.
    pub mesh: usize,
}

impl crate::Viewer {
    /// The hemispheres the strip draws.
    fn strip_hemis(&self) -> Vec<Hemi> {
        [Hemi::Lh, Hemi::Rh]
            .into_iter()
            .filter(|&h| self.hemi() == Hemi::Both || self.hemi() == h)
            .filter(|&h| self.meshes.iter().any(|m| fs_kind(&m.file_name()).is_some_and(|(x, _)| x == h)))
            .collect()
    }

    /// A key that changes when the FreeSurfer meshes do.
    fn shapes_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for m in &self.meshes {
            if fs_kind(&m.file_name()).is_some() {
                m.path.hash(&mut h);
                m.vertices().hash(&mut h);
                m.placed().hash(&mut h);
                m.chunk.positions.first().map(|p| p.map(f32::to_bits)).hash(&mut h);
            }
        }
        h.finish()
    }

    fn hemi_shapes(&self, h: Hemi) -> Option<std::sync::Arc<Shapes>> {
        let key = self.shapes_key();
        let mut cache = self.surface.morph.borrow_mut();
        if let Some((_, _, s)) = cache.shapes.iter().find(|(k, x, _)| *k == key && *x == h) {
            return s.clone();
        }
        let patch = self
            .meshes
            .iter()
            .find(|m| fs_kind(&m.file_name()).is_some_and(|(x, _)| x == h))
            .and_then(|m| patch_beside(&m.path, h))
            .and_then(|p| read_patch(&p).ok());
        let s = shapes(&self.meshes, h, patch.as_ref()).map(std::sync::Arc::new);
        cache.shapes.retain(|(k, _, _)| *k == key);
        cache.shapes.push((key, h, s.clone()));
        s
    }

    /// The stops on the strip: the shapes any drawn hemisphere has.
    pub fn surface_stops(&self) -> Vec<Stop> {
        let mut have = [false; 5];
        for h in self.strip_hemis() {
            if let Some(s) = self.hemi_shapes(h) {
                for k in s.present() {
                    have[k as usize] = true;
                }
            }
        }
        Stop::ALL.into_iter().filter(|s| have[*s as usize]).collect()
    }

    /// Where on the strip the surface is (0..=4).
    pub fn surface_at(&self) -> f32 {
        if let Some(a) = self.surface.solo.surface_at {
            return a;
        }
        self.fs_surface().map_or(0.0, |k| Stop::of(k).at())
    }

    /// The stop the surface is on, if it is on one.
    pub fn surface_stop(&self) -> Option<Stop> {
        let a = self.surface_at();
        Stop::ALL.into_iter().find(|s| (s.at() - a).abs() < 1e-4)
    }

    /// FLAT: the surface lies flat and is handled like a slice.
    pub fn on_flat(&self) -> bool {
        self.surface_stop() == Some(Stop::Flat) && self.sources_3d().has(crate::source3d::Source::Fs)
    }

    /// The strip draws its own shapes: between two stops, or on FLAT.
    pub fn morphing(&self) -> bool {
        self.sources_3d().has(crate::source3d::Source::Fs)
            && self.surface.solo.surface_at.is_some()
            && self.surface_stop().and_then(Stop::surface).is_none()
            && !self.surface_stops().is_empty()
    }

    /// Put the surface at `at` (a drag on the strip; no glide).
    pub fn set_surface_at(&mut self, at: f32) {
        let stops = self.surface_stops();
        let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
            return;
        };
        let at = at.clamp(first.at(), last.at());
        self.surface.solo.surface_at = Some(at);
        // The nearest real surface stands for it everywhere else (the
        // crosshair's surface, laid.json).
        let near = stops
            .iter()
            .filter_map(|s| s.surface().map(|k| (k, (s.at() - at).abs())))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|x| x.0);
        if near.is_some() {
            self.surface.solo.fs_surface = near;
        }
        self.meshes_generation += 1;
        self.apply_fs_color();
    }

    /// A click on a word of the strip: glide there over two beats (at
    /// once with reduced motion). FLAT also turns the camera to look
    /// down on the map; leaving it turns back to the side.
    pub fn glide_surface(&mut self, s: Stop, reduced: bool) {
        self.finish_surface_glide();
        let from = self.surface_at();
        let to = s.at();
        let was_flat = self.on_flat();
        if s == Stop::Flat {
            self.look_from(crate::solo3d::Side::S, reduced);
        } else if was_flat {
            let side = if self.hemi() == Hemi::Rh { crate::solo3d::Side::R } else { crate::solo3d::Side::L };
            self.look_from(side, reduced);
        }
        if reduced || (from - to).abs() < 1e-6 {
            self.set_surface_at(to);
            return;
        }
        self.surface.solo.surface_glide = Some(SurfaceGlide {
            from,
            to,
            at: Instant::now(),
        });
        self.set_surface_at(from);
    }

    /// Move a glide along the strip on to now. Returns whether it is
    /// still under way.
    pub fn step_surface_glide(&mut self) -> bool {
        let Some(g) = self.surface.solo.surface_glide else {
            return false;
        };
        let t = (g.at.elapsed().as_secs_f64() / crate::motion::SURFACE_MORPH.secs()).min(1.0);
        let k = crate::ease::GLIDE.at(t) as f32;
        if t >= 1.0 {
            self.surface.solo.surface_glide = None;
            self.set_surface_at(g.to);
            return false;
        }
        self.set_surface_at(g.from + (g.to - g.from) * k);
        true
    }

    /// Input during a glide: it jumps to its end.
    pub fn finish_surface_glide(&mut self) {
        if let Some(g) = self.surface.solo.surface_glide.take() {
            self.set_surface_at(g.to);
        }
    }

    /// The hemispheres as the strip draws them now.
    pub fn morph_drawn(&self) -> std::sync::Arc<Vec<Drawn>> {
        self.drawn_at(self.surface_at())
    }

    /// The hemispheres at `at` on the strip (the last place asked for is
    /// kept).
    pub fn drawn_at(&self, at: f32) -> std::sync::Arc<Vec<Drawn>> {
        let key = self.shapes_key() ^ (self.hemi() as u64) << 60;
        if let Some((_, _, d)) =
            self.surface.morph.borrow().chunks.iter().find(|(k, a, _)| *k == key && *a == at.to_bits())
        {
            return d.clone();
        }
        let mut out = Vec::new();
        for h in self.strip_hemis() {
            let Some(s) = self.hemi_shapes(h) else {
                continue;
            };
            let Some(chunk) = chunk_at(&s, at) else {
                continue;
            };
            let n = chunk.positions.len();
            // The open mesh nearest on the strip.
            let mesh = self
                .meshes
                .iter()
                .enumerate()
                .filter_map(|(i, m)| {
                    let (x, k) = fs_kind(&m.file_name())?;
                    (x == h && m.vertices() == n).then(|| (i, (Stop::of(k).at() - at).abs()))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|x| x.0);
            if let Some(mesh) = mesh {
                out.push(Drawn { hemi: h, chunk, mesh });
            }
        }
        let d = std::sync::Arc::new(out);
        let mut cache = self.surface.morph.borrow_mut();
        cache.chunks.retain(|(k, _, _)| *k == key);
        if cache.chunks.len() >= 6 {
            cache.chunks.remove(0);
        }
        cache.chunks.push((key, at.to_bits(), d.clone()));
        d
    }

    /// The vertex of a drawn hemisphere nearest to `p` (mm), as
    /// (hemisphere's mesh, vertex, distance).
    pub fn morph_vertex(&self, p: [f64; 3]) -> Option<(usize, usize, f64)> {
        let mut best: Option<(usize, usize, f64)> = None;
        for d in self.morph_drawn().iter() {
            for (i, q) in d.chunk.positions.iter().enumerate() {
                let e = (0..3).map(|k| (f64::from(q[k]) - p[k]).powi(2)).sum::<f64>();
                if best.is_none_or(|b| e < b.2) {
                    best = Some((d.mesh, i, e));
                }
            }
        }
        best.map(|(m, i, e)| (m, i, e.sqrt()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_reads_back_what_was_written() {
        let p = Patch {
            points: vec![(0, 1.5, -2.0), (7, 3.25, 4.0)],
        };
        assert_eq!(parse_patch(&write_patch(&p)), Some(p));
        // A border vertex is written negative and is the same vertex.
        let mut b = write_patch(&Patch { points: vec![(4, 0.0, 0.0)] });
        b[8..12].copy_from_slice(&(-5i32).to_be_bytes());
        assert_eq!(parse_patch(&b).unwrap().points[0].0, 4);
        assert_eq!(parse_patch(&[0, 0]), None);
    }

    #[test]
    fn the_sphere_lays_flat_about_its_lateral_pole() {
        // Lateral pole of the left hemisphere is −x: it lands in the
        // middle, the medial pole is cut away.
        let sphere = vec![
            [-100.0, 0.0, 0.0],
            [0.0, 100.0, 0.0],
            [100.0, 0.0, 0.0],
            [0.0, 0.0, 100.0],
            [0.0, -100.0, 0.0],
            [0.0, 0.0, -100.0],
        ];
        let p = project_sphere(&sphere, Hemi::Lh);
        let at = |v: usize| p.points.iter().find(|q| q.0 == v).map(|q| (q.1, q.2));
        let (x, y) = at(0).unwrap();
        assert!(x.abs() < 1e-3 && y.abs() < 1e-3);
        assert!(at(2).is_none(), "the medial pole is off the map");
        // Up stays up; equal area: the equator at r·√2.
        let (_, y) = at(3).unwrap();
        assert!(y > 0.0);
        let (x, _) = at(1).unwrap();
        assert!((x.abs() - 100.0 * 2f32.sqrt()).abs() < 1.0);
    }

    fn shapes_of(stops: &[(Stop, f32)]) -> Shapes {
        let mut s: [Option<Vec<[f32; 3]>>; 5] = Default::default();
        for &(k, x) in stops {
            s[k as usize] = Some(vec![[x, 0.0, 0.0]; 3]);
        }
        Shapes {
            hemi: Hemi::Lh,
            stops: s,
            on_flat: vec![true, true, false],
            indices: vec![0, 1, 2],
        }
    }

    #[test]
    fn between_two_stops_the_positions_blend() {
        let s = shapes_of(&[(Stop::Pial, 0.0), (Stop::White, 10.0), (Stop::Sphere, 30.0)]);
        assert_eq!(s.at(0.5).unwrap()[0][0], 5.0);
        // INFL is missing: WHITE runs straight to SPHERE.
        assert_eq!(s.at(2.0).unwrap()[0][0], 20.0);
        assert_eq!(s.at(3.0).unwrap()[0][0], 30.0);
        // Past the last stop: the last one.
        assert_eq!(s.at(4.0).unwrap()[0][0], 30.0);
    }

    #[test]
    fn near_flat_the_triangles_off_the_map_go() {
        let s = shapes_of(&[(Stop::Sphere, 0.0), (Stop::Flat, 1.0)]);
        assert_eq!(s.indices_at(3.2).len(), 3);
        assert!(s.indices_at(3.8).is_empty());
    }
}
