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

/// The name of the flat map projected from the sphere (board SurfLayers
/// 04 A; shown as "sphere 投影").
pub const PROJECTED: &str = "sphere.projected";

/// Every flat map beside a hemisphere's surface, by name (board
/// SurfLayers 05: listed, laid on by hand).
pub fn patches_beside(surface: &Path, h: Hemi) -> Vec<PathBuf> {
    let Some(dir) = surface.parent() else {
        return Vec::new();
    };
    let hw = if h == Hemi::Rh { "rh." } else { "lh." };
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = crate::source3d::file_name(p).to_ascii_lowercase();
            n.starts_with(hw) && crate::meshes::is_patch(&n) && n.replace("autoflatten", "").contains("flat")
        })
        .collect();
    found.sort();
    found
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
        // autoflatten (Gallant lab); its `lh.autoflatten.patch.3d` is the
        // cut surface before flattening, not a flat map.
        format!("{hw}.autoflatten.flat.patch.3d"),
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
            // "autoflatten" alone does not make a patch flat.
            let rest = n.replace("autoflatten", "");
            n.starts_with(&format!("{hw}.")) && rest.contains("flat") && n.contains("patch")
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

/// Positions of the vertices on the flat map, laid out as flat maps
/// usually are (pycortex): seen from above, dorsal up the screen, each
/// hemisphere on its own side as seen from its lateral side, so the two
/// are mirror images: the occipital poles meet in the middle, frontal
/// cortex at the outer edges. A patch's own axes mean nothing (mris_flatten
/// and autoflatten leave the map at any angle), so the directions come from
/// the folded surface: where anterior and superior lie across the map, by
/// least squares. Vertices off the patch are None.
pub fn flat_positions(
    patch: &Patch,
    vertices: usize,
    h: Hemi,
    centre: [f32; 3],
    folded: &[[f32; 3]],
) -> Vec<Option<[f32; 3]>> {
    let mut out = vec![None; vertices];
    let pts: Vec<(usize, f64, f64)> = patch
        .points
        .iter()
        .filter(|&&(v, _, _)| v < vertices && v < folded.len())
        .map(|&(v, x, y)| (v, f64::from(x), f64::from(y)))
        .collect();
    if pts.is_empty() {
        return out;
    }
    let n = pts.len() as f64;
    let mean = |f: &dyn Fn(&(usize, f64, f64)) -> f64| pts.iter().map(f).sum::<f64>() / n;
    let (mu, mv) = (mean(&|p| p.1), mean(&|p| p.2));
    let (ma, ms) = (mean(&|p| f64::from(folded[p.0][1])), mean(&|p| f64::from(folded[p.0][2])));
    // Least squares: anterior ≈ gA · (u, v), superior ≈ gS · (u, v).
    let (mut suu, mut suv, mut svv, mut ua, mut va, mut us, mut vs) = (0f64, 0f64, 0f64, 0f64, 0f64, 0f64, 0f64);
    for &(i, x, y) in &pts {
        let (u, v) = (x - mu, y - mv);
        let (an, su) = (f64::from(folded[i][1]) - ma, f64::from(folded[i][2]) - ms);
        suu += u * u;
        suv += u * v;
        svv += v * v;
        ua += u * an;
        va += v * an;
        us += u * su;
        vs += v * su;
    }
    let det = suu * svv - suv * suv;
    let solve = |bu: f64, bv: f64| {
        if det.abs() < 1e-12 {
            (0.0, 0.0)
        } else {
            ((svv * bu - suv * bv) / det, (suu * bv - suv * bu) / det)
        }
    };
    let (ga, gs) = (solve(ua, va), solve(us, vs));
    let len = (ga.0 * ga.0 + ga.1 * ga.1).sqrt();
    let ea = if len > 1e-12 { (ga.0 / len, ga.1 / len) } else { (1.0, 0.0) };
    // Superior across the map at right angles to anterior, whichever way
    // round the patch was written (a mirror image is turned back).
    let perp = (-ea.1, ea.0);
    let es = if perp.0 * gs.0 + perp.1 * gs.1 < 0.0 { (-perp.0, -perp.1) } else { perp };
    // Anterior outwards: to the left for the left hemisphere.
    let out_sign = if h == Hemi::Rh { 1.0 } else { -1.0 };
    let placed: Vec<(usize, f64, f64)> = pts
        .iter()
        .map(|&(i, x, y)| {
            let (u, v) = (x - mu, y - mv);
            (i, out_sign * (u * ea.0 + v * ea.1), u * es.0 + v * es.1)
        })
        .collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for &(_, x, y) in &placed {
        lo = [lo[0].min(x), lo[1].min(y)];
        hi = [hi[0].max(x), hi[1].max(y)];
    }
    // The inner (posterior) edges 8 mm apart about the midline.
    let dx = if h == Hemi::Rh { 4.0 - lo[0] } else { -4.0 - hi[0] };
    let my = (lo[1] + hi[1]) / 2.0;
    for (i, x, y) in placed {
        out[i] = Some([(x + dx) as f32, centre[1] + (y - my) as f32, centre[2]]);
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

/// Moves a hemisphere's grown shape (INFL, SPHERE) out to its side, so
/// its inner edge is where the folded one's is: centred where the folded
/// one is, the two hemispheres' grown shapes would run into each other
/// at the midline. Unknown sides stay put.
fn to_its_side(mut p: Vec<[f32; 3]>, folded: &[[f32; 3]], h: Hemi) -> Vec<[f32; 3]> {
    let x = |s: &[[f32; 3]]| s.iter().map(|q| q[0]).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let ((flo, fhi), (lo, hi)) = (x(folded), x(&p));
    let dx = match h {
        // RAS: the left hemisphere's inner edge is its right (largest x).
        Hemi::Lh => (fhi - hi).min(0.0),
        Hemi::Rh => (flo - lo).max(0.0),
        Hemi::Both => 0.0,
    };
    if dx.is_finite() && dx != 0.0 {
        p.iter_mut().for_each(|q| q[0] += dx);
    }
    p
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
    /// Where FLAT came from, when there is a FLAT.
    pub flat_from: Option<FlatFrom>,
    /// FLAT's triangles, as wound, face down: near FLAT they are drawn
    /// turned over so the map faces the camera above it (issue #45: a
    /// patch wound the other way was blank from above). Vertices and
    /// their positions stay as they are.
    pub flat_turned: bool,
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
        let near_flat = self.stops[Stop::Flat as usize].is_some() && at > Stop::Flat.at() - 0.5;
        if !near_flat {
            return self.indices.clone();
        }
        let cut = self.on_flat.iter().any(|x| !x);
        self.indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|t| !cut || t.iter().all(|&i| self.on_flat[i as usize]))
            .flat_map(|&[a, b, c]| if self.flat_turned { [a, c, b] } else { [a, b, c] })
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

/// One shape's geometry, for `shapes_from`.
pub struct ShapeIn<'a> {
    pub kind: FsSurface,
    pub positions: &'a [[f32; 3]],
    pub indices: &'a [u32],
}

/// Gather a hemisphere's shapes from the open meshes (`patch`: a flat
/// map laid on them, if any).
pub fn shapes(meshes: &[MeshLayer], h: Hemi, patch: Option<&Patch>) -> Option<Shapes> {
    let ins: Vec<ShapeIn> = FsSurface::ALL
        .into_iter()
        .filter_map(|k| {
            meshes
                .iter()
                .find(|m| m.placed() && fs_kind(&m.file_name()) == Some((h, k)))
                .map(|m| ShapeIn { kind: k, positions: &m.chunk.positions, indices: &m.chunk.indices })
        })
        .collect();
    shapes_from(&ins, h, patch, false)
}

/// A hemisphere's shapes from what there is of it (one per kind; the
/// folded one, pial else white, is the anchor). FLAT is the patch, if
/// its vertices are all on this surface, or with `project` the sphere's
/// projection.
pub fn shapes_from(ins: &[ShapeIn], h: Hemi, patch: Option<&Patch>, project: bool) -> Option<Shapes> {
    let of = |k: FsSurface| ins.iter().find(|s| s.kind == k);
    // The folded surface everything is centred on.
    let anchor = of(FsSurface::Pial).or_else(|| of(FsSurface::White))?;
    let n = anchor.positions.len();
    let centre = centroid(anchor.positions);
    let folded_r = mean_radius(anchor.positions);
    let mut stops: [Option<Vec<[f32; 3]>>; 5] = Default::default();
    for k in FsSurface::ALL {
        let Some(m) = of(k).filter(|m| m.positions.len() == n) else {
            continue;
        };
        let p = m.positions;
        stops[Stop::of(k) as usize] = Some(match k {
            FsSurface::Pial | FsSurface::White => p.to_vec(),
            FsSurface::Inflated => to_its_side(recentre(p, centre, 1.0), anchor.positions, h),
            // The sphere a little bigger than the folded brain.
            FsSurface::Sphere => {
                to_its_side(recentre(p, centre, 1.15 * folded_r / mean_radius(p).max(1e-6)), anchor.positions, h)
            }
        });
    }
    // FLAT only from a flat map laid on (board SurfLayers R1): a patch
    // on this surface, or the sphere's projection made by hand (04 A).
    let projected;
    let (patch, flat) = if project {
        match &stops[Stop::Sphere as usize] {
            Some(s) => {
                projected = project_sphere(s, h);
                (Some(&projected), FlatFrom::Projected)
            }
            None => (None, FlatFrom::Projected),
        }
    } else {
        (patch.filter(|p| patch_fits(p, n)), FlatFrom::Patch)
    };
    let mut on_flat = vec![false; n];
    let mut flat_from = None;
    if let Some(patch) = patch {
        let fp = flat_positions(patch, n, h, centre, anchor.positions);
        if fp.iter().any(Option::is_some) {
            // Off the map: where the sphere (else the folded one) has it,
            // dropped with its triangles near FLAT.
            let base = stops[Stop::Sphere as usize].as_deref().unwrap_or(anchor.positions);
            let pos = fp
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    on_flat[i] = f.is_some();
                    f.unwrap_or(base[i])
                })
                .collect();
            stops[Stop::Flat as usize] = Some(pos);
            flat_from = Some(flat);
        }
    }
    // Which way the map's triangles face: up (+z, seen from above) when
    // their area in x, y is positive.
    let flat_turned = stops[Stop::Flat as usize].as_ref().is_some_and(|p| {
        let area: f64 = anchor
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|t| t.iter().all(|&i| on_flat[i as usize]))
            .map(|t| {
                let [a, b, c] = t.map(|i| p[i as usize]);
                f64::from((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]))
            })
            .sum();
        area < 0.0
    });
    Some(Shapes {
        hemi: h,
        stops,
        on_flat,
        flat_from,
        flat_turned,
        indices: anchor.indices.to_vec(),
    })
}

/// Whether every vertex of the patch is on a surface of `n` vertices.
pub fn patch_fits(p: &Patch, n: usize) -> bool {
    !p.points.is_empty() && p.points.iter().all(|&(v, _, _)| v < n)
}

/// Where FLAT comes from (board FsShapes 03).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlatFrom {
    /// A FreeSurfer patch beside the surface.
    Patch,
    /// The sphere's equal-area projection about the lateral pole.
    Projected,
}

/// A surface's vertex and face counts from its header (FreeSurfer or
/// GIfTI), without reading the rest.
pub fn surface_counts(path: &Path) -> Option<(usize, usize)> {
    if crate::source3d::file_name(path).to_ascii_lowercase().ends_with(".gii") {
        vb_mesh::gifti::surface_counts(path).ok()
    } else {
        vb_mesh::import::freesurfer_counts(path).ok()
    }
}

/// A shape of an open surface found in its folder (board FsShapes 01 A).
#[derive(Debug, Clone, PartialEq)]
pub struct Beside {
    pub kind: FsSurface,
    pub path: PathBuf,
    /// Vertices and faces from its header (None: unreadable).
    pub counts: Option<(usize, usize)>,
    /// The same vertices as the open one: a stop on the strip.
    pub fits: bool,
}

/// The file names the other shapes of `anchor` would have beside it,
/// per kind: FreeSurfer's `lh.white` … (pial also `lh.pial.T1`), or
/// fMRIPrep's GIfTI with the same prefix (`…_hemi-L_inflated.surf.gii`).
/// sphere.reg, orig and smoothwm are not shapes of the strip (R2).
pub fn names_beside(anchor: &str, h: Hemi) -> Vec<(FsSurface, Vec<String>)> {
    let words = [
        (FsSurface::Pial, "pial"),
        (FsSurface::White, "white"),
        (FsSurface::Inflated, "inflated"),
        (FsSurface::Sphere, "sphere"),
    ];
    let lower = anchor.to_ascii_lowercase();
    let hw = if h == Hemi::Rh { "rh" } else { "lh" };
    if lower.starts_with("lh.") || lower.starts_with("rh.") {
        return words
            .iter()
            .map(|&(k, w)| {
                let mut names = vec![format!("{hw}.{w}")];
                if k == FsSurface::Pial {
                    names.push(format!("{hw}.pial.T1"));
                }
                (k, names)
            })
            .collect();
    }
    if !lower.ends_with(".gii") || lower.contains("desc-reg") {
        return Vec::new();
    }
    // `<prefix>_<word><suffix>`: the last word that names a shape.
    let Some((at, w)) = words
        .iter()
        .filter_map(|&(_, w)| lower.rfind(&format!("_{w}")).map(|i| (i + 1, w)))
        .max_by_key(|x| x.0)
    else {
        return Vec::new();
    };
    let (prefix, suffix) = (&anchor[..at], &anchor[at + w.len()..]);
    if !suffix.to_ascii_lowercase().starts_with('.') {
        return Vec::new();
    }
    words.iter().map(|&(k, w)| (k, vec![format!("{prefix}{w}{suffix}")])).collect()
}

/// The other shapes of the open surface `anchor` in its folder, with
/// their headers checked against `counts`; kinds in `open` are skipped.
pub fn beside(anchor: &Path, h: Hemi, counts: (usize, usize), open: &[FsSurface]) -> Vec<Beside> {
    let Some(dir) = anchor.parent() else {
        return Vec::new();
    };
    let name = crate::source3d::file_name(anchor);
    let mut out = Vec::new();
    for (kind, names) in names_beside(&name, h) {
        if open.contains(&kind) {
            continue;
        }
        let Some(path) = names.iter().map(|n| dir.join(n)).find(|p| p.is_file() && *p != anchor) else {
            continue;
        };
        let c = surface_counts(&path);
        out.push(Beside { kind, fits: c == Some(counts), counts: c, path });
    }
    out
}

/// A line of the SURFACE row's hover (board FsShapes 01 A, 02, 03).
#[derive(Debug, Clone, PartialEq)]
pub enum ShapeNote {
    /// A stop from a surface the user opened.
    Open(Stop, PathBuf),
    /// A shape found beside it, not laid on (board SurfLayers 02 A:
    /// one click lays it).
    Beside(Stop, PathBuf),
    /// FLAT from this flat map (its name).
    Patch(PathBuf),
    /// A flat map beside it, not laid on.
    PatchBeside(PathBuf),
    /// FLAT projected from this sphere.
    Projected(PathBuf),
    /// Beside it but other vertices (or unreadable): not a stop.
    Differs {
        path: PathBuf,
        counts: Option<(usize, usize)>,
        want: (usize, usize),
    },
}

impl ShapeNote {
    /// The file it is about.
    pub fn path(&self) -> &Path {
        match self {
            ShapeNote::Open(_, p)
            | ShapeNote::Beside(_, p)
            | ShapeNote::Patch(p)
            | ShapeNote::PatchBeside(p)
            | ShapeNote::Projected(p)
            | ShapeNote::Differs { path: p, .. } => p,
        }
    }
}

/// What the strip found for a hemisphere: the shapes beside the open
/// surface and the patch (board FsShapes 01, 02).
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// The open surface the others were checked against: its file and
    /// counts.
    pub anchor: Option<(PathBuf, (usize, usize))>,
    pub beside: Vec<Beside>,
    /// The flat maps beside it (not read: one is read when laid on).
    pub patches: Vec<PathBuf>,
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
    /// (key, hemisphere) → what was found beside its open surface.
    found: Vec<(u64, Hemi, std::sync::Arc<Found>)>,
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

    /// The hemisphere the strip draws: the one there is, when only one
    /// is open, else the choice (FLAT's title names it).
    pub fn strip_hemi(&self) -> Hemi {
        match self.strip_hemis()[..] {
            [h] => h,
            _ => self.hemi(),
        }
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
                for f in &m.flats {
                    f.name.hash(&mut h);
                    f.chosen.hash(&mut h);
                    f.patch.points.len().hash(&mut h);
                }
            }
        }
        h.finish()
    }

    /// The open surface of a hemisphere the others are checked against:
    /// pial, else white, else any.
    fn hemi_anchor(&self, h: Hemi) -> Option<&MeshLayer> {
        let of = |k: FsSurface| {
            self.meshes
                .iter()
                .find(|m| m.placed() && fs_kind(&m.file_name()) == Some((h, k)))
        };
        of(FsSurface::Pial)
            .or_else(|| of(FsSurface::White))
            .or_else(|| of(FsSurface::Inflated))
            .or_else(|| of(FsSurface::Sphere))
    }

    /// The open shapes of a hemisphere with the anchor's vertices.
    fn open_kinds(&self, h: Hemi) -> Vec<FsSurface> {
        let Some(n) = self.hemi_anchor(h).map(MeshLayer::vertices) else {
            return Vec::new();
        };
        FsSurface::ALL
            .into_iter()
            .filter(|&k| {
                self.meshes
                    .iter()
                    .any(|m| m.placed() && fs_kind(&m.file_name()) == Some((h, k)) && m.vertices() == n)
            })
            .collect()
    }

    /// What is beside a hemisphere's open surface: its other shapes,
    /// checked by their headers only, and the patch (board FsShapes 01 A,
    /// 02). Looked for once per set of open meshes.
    pub fn found(&self, h: Hemi) -> std::sync::Arc<Found> {
        let key = self.shapes_key();
        if let Some((_, _, f)) = self.surface.morph.borrow().found.iter().find(|(k, x, _)| *k == key && *x == h) {
            return f.clone();
        }
        let f = match self.hemi_anchor(h) {
            Some(a) => {
                let counts = (a.vertices(), a.chunk.indices.len() / 3);
                let laid: Vec<&Path> =
                    self.meshes.iter().flat_map(|m| m.flats.iter().filter_map(|f| f.path.as_deref())).collect();
                Found {
                    anchor: Some((a.path.clone(), counts)),
                    beside: beside(&a.path, h, counts, &self.open_kinds(h)),
                    patches: patches_beside(&a.path, h).into_iter().filter(|p| !laid.contains(&p.as_path())).collect(),
                }
            }
            None => Found::default(),
        };
        let f = std::sync::Arc::new(f);
        let mut cache = self.surface.morph.borrow_mut();
        cache.found.retain(|(k, _, _)| *k == key);
        cache.found.push((key, h, f.clone()));
        f
    }

    fn hemi_shapes(&self, h: Hemi) -> Option<std::sync::Arc<Shapes>> {
        let key = self.shapes_key();
        if let Some((_, _, s)) = self.surface.morph.borrow().shapes.iter().find(|(k, x, _)| *k == key && *x == h) {
            return s.clone();
        }
        // Only what is laid on (board SurfLayers R1).
        let n = self.hemi_anchor(h).map(MeshLayer::vertices);
        let mut ins: Vec<ShapeIn> = Vec::new();
        for k in FsSurface::ALL {
            let open = self
                .meshes
                .iter()
                .find(|m| m.placed() && fs_kind(&m.file_name()) == Some((h, k)) && Some(m.vertices()) == n);
            if let Some(m) = open {
                ins.push(ShapeIn { kind: k, positions: &m.chunk.positions, indices: &m.chunk.indices });
            }
        }
        let flat = self.hemi_flat(h).map(|(k, j)| &self.meshes[k].flats[j]);
        let s = shapes_from(&ins, h, flat.map(|f| &f.patch), flat.is_some_and(|f| f.path.is_none()))
            .map(std::sync::Arc::new);
        let mut cache = self.surface.morph.borrow_mut();
        cache.shapes.retain(|(k, _, _)| *k == key);
        cache.shapes.push((key, h, s.clone()));
        s
    }

    /// Lay a flat map on its surface (board SurfLayers 01 A): it hangs
    /// under the laid surface of its hemisphere with its vertices (white,
    /// else pial, else any) and is the one FLAT draws.
    pub fn add_flat(&mut self, path: &Path) -> Result<String, String> {
        use crate::i18n::tr;
        let file = crate::source3d::file_name(path);
        let lower = file.to_ascii_lowercase();
        let h = if lower.starts_with("rh.") {
            Hemi::Rh
        } else if lower.starts_with("lh.") {
            Hemi::Lh
        } else {
            return Err(tr("看不出是哪个半球（文件名要以 lh. 或 rh. 开头）", "Cannot tell the hemisphere (the name should start with lh. or rh.)").into());
        };
        let hw = if h == Hemi::Rh { "rh" } else { "lh" };
        let patch = read_patch(path)?;
        let on: Vec<usize> = self
            .meshes
            .iter()
            .enumerate()
            .filter(|(_, m)| m.placed() && fs_kind(&m.file_name()).is_some_and(|(x, _)| x == h))
            .map(|(k, _)| k)
            .collect();
        if on.is_empty() {
            return Err(tr("展平图要挂在曲面下：先叠上 {h}.white 或 {h}.pial", "A flat map hangs under its surface: lay {h}.white or {h}.pial first")
                .replace("{h}", hw));
        }
        let rank = |k: usize| match fs_kind(&self.meshes[k].file_name()).map(|x| x.1) {
            Some(FsSurface::White) => 0,
            Some(FsSurface::Pial) => 1,
            _ => 2,
        };
        let Some(host) = on.iter().copied().filter(|&k| patch_fits(&patch, self.meshes[k].vertices())).min_by_key(|&k| rank(k))
        else {
            let most = patch.points.iter().map(|p| p.0 + 1).max().unwrap_or(0);
            return Err(tr("{f} 不在这个曲面上（它要 {a} 个以上的顶点，{s} 只有 {b} 个）", "{f} is not on this surface (it needs over {a} vertices, {s} has {b})")
                .replace("{f}", &file)
                .replace("{a}", &(most - 1).to_string())
                .replace("{s}", &self.meshes[on[0]].file_name())
                .replace("{b}", &self.meshes[on[0]].vertices().to_string()));
        };
        let name = crate::meshes::flat_name(&file);
        self.drop_flat(h, &name);
        self.unchoose_flats(h);
        self.meshes[host].flats.push(crate::meshes::FlatMap { name: name.clone(), path: Some(path.to_path_buf()), patch, chosen: true });
        self.meshes_generation += 1;
        Ok(format!("{hw}.{name}"))
    }

    /// FLAT from the sphere's projection, made by hand (board SurfLayers
    /// 04 A): a flat map named `PROJECTED` under the hemisphere's
    /// folded surface, for each drawn hemisphere with a laid sphere.
    pub fn project_flat(&mut self) -> Result<String, String> {
        use crate::i18n::tr;
        let mut done = Vec::new();
        for h in self.strip_hemis() {
            if !self.open_kinds(h).contains(&FsSurface::Sphere) {
                continue;
            }
            let Some(host) = self.meshes.iter().position(|m| {
                m.placed()
                    && matches!(fs_kind(&m.file_name()), Some((x, FsSurface::White | FsSurface::Pial)) if x == h)
            }) else {
                continue;
            };
            self.drop_flat(h, PROJECTED);
            self.unchoose_flats(h);
            self.meshes[host].flats.push(crate::meshes::FlatMap {
                name: PROJECTED.into(),
                path: None,
                patch: Patch { points: Vec::new() },
                chosen: true,
            });
            done.push(if h == Hemi::Rh { "rh" } else { "lh" });
        }
        if done.is_empty() {
            return Err(tr("要先叠上 sphere（和 white 或 pial）才能投影", "Lay the sphere (and white or pial) on first to project it").into());
        }
        self.meshes_generation += 1;
        Ok(format!("{} · {}", done.join(" "), tr("sphere 投影", "sphere projected")))
    }

    /// Choose the flat map FLAT draws, by name, in every hemisphere that
    /// has it (board SurfLayers 03 A).
    pub fn choose_flat(&mut self, name: &str) -> bool {
        let hemis: Vec<Hemi> = self
            .meshes
            .iter()
            .filter(|m| m.flats.iter().any(|f| f.name == name))
            .filter_map(|m| fs_kind(&m.file_name()).map(|x| x.0))
            .collect();
        for &h in &hemis {
            self.unchoose_flats(h);
            for m in self.meshes.iter_mut().filter(|m| fs_kind(&m.file_name()).is_some_and(|x| x.0 == h)) {
                for f in m.flats.iter_mut().filter(|f| f.name == name) {
                    f.chosen = true;
                }
            }
        }
        self.meshes_generation += 1;
        !hemis.is_empty()
    }

    /// Take a flat map off, by name, in every hemisphere; the newest left
    /// is then chosen.
    pub fn remove_flat(&mut self, name: &str) -> bool {
        let mut any = false;
        for h in [Hemi::Lh, Hemi::Rh] {
            any |= self.drop_flat(h, name);
            if self.hemi_flat(h).is_some() && !self.hemi_flats(h).iter().any(|f| f.chosen) {
                let last = self
                    .meshes
                    .iter_mut()
                    .filter(|m| fs_kind(&m.file_name()).is_some_and(|x| x.0 == h))
                    .flat_map(|m| m.flats.iter_mut())
                    .last();
                if let Some(f) = last {
                    f.chosen = true;
                }
            }
        }
        self.meshes_generation += 1;
        any
    }

    /// The files beside the drawn hemispheres' surfaces a stop could be
    /// laid on from (board SurfLayers 02 A): the shape of that kind with
    /// the anchor's counts, or for FLAT the flat maps; per hemisphere.
    pub fn beside_stop(&self, k: Stop) -> Vec<(Hemi, Vec<PathBuf>)> {
        self.strip_hemis()
            .into_iter()
            .map(|h| {
                let f = self.found(h);
                let paths = match k.surface() {
                    Some(kind) => f.beside.iter().filter(|b| b.kind == kind && b.fits).map(|b| b.path.clone()).collect(),
                    None => f.patches.clone(),
                };
                (h, paths)
            })
            .collect()
    }

    /// Everything beside the laid surfaces that could be laid on: shapes
    /// and flat maps, LH and RH of a kind side by side (board SurfLayers
    /// 05).
    pub fn surface_candidates(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for k in Stop::ALL {
            let per: Vec<Vec<PathBuf>> = [Hemi::Lh, Hemi::Rh]
                .into_iter()
                .map(|h| {
                    let f = self.found(h);
                    match k.surface() {
                        Some(kind) => f.beside.iter().filter(|b| b.kind == kind && b.fits).map(|b| b.path.clone()).collect(),
                        None => f.patches.clone(),
                    }
                })
                .collect();
            // Paired by name: lh.x then rh.x.
            let mut names: Vec<String> = per
                .iter()
                .flatten()
                .map(|p| crate::source3d::file_name(p)[3..].to_string())
                .collect();
            names.sort();
            names.dedup();
            for n in names {
                for p in per.iter().flatten() {
                    if crate::source3d::file_name(p)[3..] == n && !out.contains(p) {
                        out.push(p.clone());
                    }
                }
            }
        }
        out
    }

    /// A hemisphere's flat maps, on all its surfaces.
    pub fn hemi_flats(&self, h: Hemi) -> Vec<&crate::meshes::FlatMap> {
        self.meshes
            .iter()
            .filter(|m| fs_kind(&m.file_name()).is_some_and(|x| x.0 == h))
            .flat_map(|m| m.flats.iter())
            .collect()
    }

    /// The flat maps laid on, by name, with each hemisphere's and whether
    /// it is the chosen one there: (name, [(hemi, chosen)]).
    pub fn flat_groups(&self) -> Vec<(String, Vec<(Hemi, bool)>)> {
        let mut out: Vec<(String, Vec<(Hemi, bool)>)> = Vec::new();
        for m in &self.meshes {
            let Some((h, _)) = fs_kind(&m.file_name()) else {
                continue;
            };
            for f in &m.flats {
                match out.iter_mut().find(|g| g.0 == f.name) {
                    Some(g) => g.1.push((h, f.chosen)),
                    None => out.push((f.name.clone(), vec![(h, f.chosen)])),
                }
            }
        }
        out
    }

    /// The name of the flat map FLAT draws (the drawn hemispheres'; both
    /// names when they differ).
    pub fn flat_title(&self) -> Option<String> {
        let mut names: Vec<String> = Vec::new();
        for h in self.strip_hemis() {
            if let Some((k, j)) = self.hemi_flat(h) {
                let n = self.meshes[k].flats[j].name.clone();
                if !names.contains(&n) {
                    names.push(n);
                }
            }
        }
        (!names.is_empty()).then(|| names.join(" / "))
    }

    fn drop_flat(&mut self, h: Hemi, name: &str) -> bool {
        let mut any = false;
        for m in self.meshes.iter_mut().filter(|m| fs_kind(&m.file_name()).is_some_and(|x| x.0 == h)) {
            let n = m.flats.len();
            m.flats.retain(|f| f.name != name);
            any |= m.flats.len() != n;
        }
        any
    }

    fn unchoose_flats(&mut self, h: Hemi) {
        for m in self.meshes.iter_mut().filter(|m| fs_kind(&m.file_name()).is_some_and(|x| x.0 == h)) {
            for f in &mut m.flats {
                f.chosen = false;
            }
        }
    }

    /// The flat map FLAT draws for a hemisphere: (mesh, flat) of the
    /// chosen one on a laid surface with the anchor's vertices, else the
    /// first (board SurfLayers 03 A).
    pub fn hemi_flat(&self, h: Hemi) -> Option<(usize, usize)> {
        let n = self.hemi_anchor(h)?.vertices();
        // A projection needs its sphere laid on.
        let sphere = self.open_kinds(h).contains(&FsSurface::Sphere);
        let all: Vec<(usize, usize, bool)> = self
            .meshes
            .iter()
            .enumerate()
            .filter(|(_, m)| m.placed() && fs_kind(&m.file_name()).is_some_and(|(x, _)| x == h) && m.vertices() == n)
            .flat_map(|(k, m)| m.flats.iter().enumerate().map(move |(j, f)| (k, j, f)))
            .filter(|(_, _, f)| f.path.is_some() || sphere)
            .map(|(k, j, f)| (k, j, f.chosen))
            .collect();
        all.iter().find(|x| x.2).or(all.first()).map(|&(k, j, _)| (k, j))
    }

    /// A hemisphere's stops without reading the shapes beside it: from
    /// the open ones and the headers of the others.
    fn hemi_stops(&self, h: Hemi) -> [bool; 5] {
        let key = self.shapes_key();
        if let Some((_, _, s)) = self.surface.morph.borrow().shapes.iter().find(|(k, x, _)| *k == key && *x == h) {
            let mut have = [false; 5];
            for k in s.as_ref().map(|s| s.present()).unwrap_or_default() {
                have[k as usize] = true;
            }
            return have;
        }
        let kinds = self.open_kinds(h);
        let mut have = [false; 5];
        // The strip needs a folded surface to stand on.
        if !kinds.iter().any(|k| matches!(k, FsSurface::Pial | FsSurface::White)) {
            return have;
        }
        for &k in &kinds {
            have[Stop::of(k) as usize] = true;
        }
        have[Stop::Flat as usize] = self.hemi_flat(h).is_some();
        have
    }

    /// The stops on the strip: the shapes any drawn hemisphere has, open
    /// or beside it.
    pub fn surface_stops(&self) -> Vec<Stop> {
        let mut have = [false; 5];
        for h in self.strip_hemis() {
            for (i, x) in self.hemi_stops(h).into_iter().enumerate() {
                have[i] |= x;
            }
        }
        Stop::ALL.into_iter().filter(|s| have[*s as usize]).collect()
    }

    /// Where FLAT comes from for the drawn hemispheres (None: mixed, one
    /// from a patch and one projected; board FsShapes R5).
    pub fn flat_from(&self) -> Option<FlatFrom> {
        let froms: Vec<FlatFrom> = self
            .strip_hemis()
            .into_iter()
            .filter_map(|h| self.hemi_shapes(h).and_then(|s| s.flat_from))
            .collect();
        let first = *froms.first()?;
        froms.iter().all(|&f| f == first).then_some(first)
    }

    /// Where each stop of the strip comes from, and what beside the open
    /// surface was not used and why (the SURFACE row's hover, board
    /// FsShapes 01 A, 02), per drawn hemisphere in the strip's order.
    pub fn surface_notes(&self) -> Vec<(Hemi, ShapeNote)> {
        let mut out = Vec::new();
        for h in self.strip_hemis() {
            let have = self.hemi_stops(h);
            let found = self.found(h);
            let want = found.anchor.as_ref().map_or((0, 0), |a| a.1);
            let n = want.0;
            let mut sphere = None;
            for stop in Stop::ALL {
                let Some(k) = stop.surface() else {
                    continue;
                };
                let open = self
                    .meshes
                    .iter()
                    .find(|m| m.placed() && fs_kind(&m.file_name()) == Some((h, k)) && m.vertices() == n);
                let note = match open {
                    Some(m) => Some(ShapeNote::Open(stop, m.path.clone())),
                    None => found
                        .beside
                        .iter()
                        .find(|b| b.kind == k && b.fits)
                        .map(|b| ShapeNote::Beside(stop, b.path.clone())),
                };
                if let Some(note) = note {
                    if k == FsSurface::Sphere && have[stop as usize] {
                        sphere = Some(note.path().to_path_buf());
                    }
                    out.push((h, note));
                }
            }
            if let Some((k, j)) = self.hemi_flat(h) {
                let f = &self.meshes[k].flats[j];
                out.push((
                    h,
                    match &f.path {
                        Some(p) => ShapeNote::Patch(p.clone()),
                        None => ShapeNote::Projected(sphere.unwrap_or_default()),
                    },
                ));
            }
            for p in &found.patches {
                out.push((h, ShapeNote::PatchBeside(p.clone())));
            }
            for b in found.beside.iter().filter(|b| !b.fits) {
                out.push((h, ShapeNote::Differs { path: b.path.clone(), counts: b.counts, want }));
            }
        }
        out
    }

    /// Whether the open surfaces have a kind (any drawn hemisphere).
    fn kind_open(&self, k: FsSurface) -> bool {
        self.strip_hemis().into_iter().any(|h| self.open_kinds(h).contains(&k))
    }

    /// Where on the strip the surface is (0..=4).
    pub fn surface_at(&self) -> f32 {
        if let Some(a) = self.surface.solo.surface_at {
            // Within the laid shapes: a stop taken off is not stood on.
            let stops = self.surface_stops();
            return match (stops.first(), stops.last()) {
                (Some(f), Some(l)) => a.clamp(f.at(), l.at()),
                _ => a,
            };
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
            // On a stop whose shape is open, that mesh is drawn; on one
            // only found beside it (board FsShapes 01 A), the strip draws.
            && self.surface_stop().and_then(Stop::surface).is_none_or(|k| !self.kind_open(k))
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
            .filter_map(|s| s.surface().filter(|&k| self.kind_open(k)).map(|k| (k, (s.at() - at).abs())))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|x| x.0);
        if near.is_some() {
            self.surface.solo.fs_surface = near;
        }
        self.meshes_generation += 1;
        self.apply_fs_color();
    }

    /// Where the flat map lies, as the camera frames it from above: the
    /// centre of the drawn hemispheres' map and half its larger side,
    /// with a margin. None without a map.
    fn flat_frame(&self) -> Option<([f64; 3], f64)> {
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for d in self.drawn_at(Stop::Flat.at()).iter() {
            let on = self.hemi_shapes(d.hemi).map(|s| s.on_flat.clone()).unwrap_or_default();
            for (i, p) in d.chunk.positions.iter().enumerate() {
                if !on.get(i).copied().unwrap_or(true) {
                    continue;
                }
                for a in 0..3 {
                    lo[a] = lo[a].min(f64::from(p[a]));
                    hi[a] = hi[a].max(f64::from(p[a]));
                }
            }
        }
        if lo[0] > hi[0] {
            return None;
        }
        let centre = [0, 1, 2].map(|a| (lo[a] + hi[a]) / 2.0);
        let half = (hi[0] - lo[0]).max(hi[1] - lo[1]) / 2.0;
        Some((centre, (half * 1.08).max(1.0)))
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
            // From above, the whole map in the pane (§7.58 18): the
            // camera framed on the brain left half the disc outside.
            self.finish_camera_glide();
            let (yaw, pitch) = crate::solo3d::Side::S.angles();
            let mut to = self.surface.camera;
            (to.yaw, to.pitch) = (yaw, pitch);
            if let Some((target, radius)) = self.flat_frame() {
                (to.target, to.radius) = (target, radius);
            }
            self.glide_camera(to, reduced);
        } else if was_flat {
            let side = if self.hemi() == Hemi::Rh { crate::solo3d::Side::R } else { crate::solo3d::Side::L };
            // Back to the brain's framing, seen from its side.
            self.finish_camera_glide();
            let (yaw, pitch) = side.angles();
            let mut to = self.surface.home();
            (to.yaw, to.pitch) = (yaw, pitch);
            self.glide_camera(to, reduced);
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

    /// A glide along the strip is under way.
    pub fn surface_gliding(&self) -> bool {
        self.surface.solo.surface_glide.is_some()
    }

    /// The 3D camera turning to a side or onto FLAT.
    pub fn camera_gliding(&self) -> bool {
        self.surface.solo.glide.is_some()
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
            // Nearer FLAT, the surface the flat map hangs under (board
            // SurfLayers 01 A): its maps, not the sphere's.
            let host = (at > (Stop::Sphere.at() + Stop::Flat.at()) / 2.0)
                .then(|| self.hemi_flat(h).map(|x| x.0))
                .flatten();
            if let Some(mesh) = host.or(mesh) {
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

    /// A FreeSurfer surface file of these vertices and triangles.
    fn write_surface(path: &Path, v: &[[f32; 3]], f: &[[u32; 3]]) {
        let mut b = vec![0xFF, 0xFF, 0xFE];
        b.extend_from_slice(b"created by test\n\n");
        b.extend_from_slice(&(v.len() as i32).to_be_bytes());
        b.extend_from_slice(&(f.len() as i32).to_be_bytes());
        for p in v {
            for x in p {
                b.extend_from_slice(&x.to_be_bytes());
            }
        }
        for t in f {
            for k in t {
                b.extend_from_slice(&k.to_be_bytes());
            }
        }
        std::fs::write(path, b).unwrap();
    }

    fn octahedron(r: f32) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
        let v = [[1., 0., 0.], [-1., 0., 0.], [0., 1., 0.], [0., -1., 0.], [0., 0., 1.], [0., 0., -1.]]
            .map(|p: [f32; 3]| p.map(|x| x * r))
            .to_vec();
        let f = vec![[0, 2, 4], [2, 1, 4], [1, 3, 4], [3, 0, 4], [2, 0, 5], [1, 2, 5], [3, 1, 5], [0, 3, 5]];
        (v, f)
    }

    /// autoflatten writes the cut surface (`lh.autoflatten.patch.3d`)
    /// beside the flat map: FLAT takes the flat one.
    #[test]
    fn autoflattens_flat_map_not_its_cut_surface() {
        let dir = std::env::temp_dir().join(format!("vb-autoflat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let white = dir.join("lh.white");
        std::fs::write(dir.join("lh.autoflatten.patch.3d"), b"").unwrap();
        assert_eq!(patch_beside(&white, Hemi::Lh), None);
        std::fs::write(dir.join("lh.autoflatten.flat.patch.3d"), b"").unwrap();
        assert_eq!(patch_beside(&white, Hemi::Lh), Some(dir.join("lh.autoflatten.flat.patch.3d")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Issue #45: a patch wound either way faces up on FLAT; a mirrored
    /// patch is laid out the same (its directions come from the folded
    /// surface).
    #[test]
    fn a_flat_map_faces_up_whichever_way_it_is_wound() {
        // A square of two triangles, folded and as a patch.
        let pial = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 1.0], [0.0, 10.0, 0.0]];
        let indices = vec![0, 1, 2, 0, 2, 3];
        let up = |s: &Shapes| {
            let c = chunk_at(s, Stop::Flat.at()).unwrap();
            c.normals.iter().all(|n| n[2] > 0.9)
        };
        let ins = [ShapeIn { kind: FsSurface::Pial, positions: &pial, indices: &indices }];
        let mut laid = Vec::new();
        for flip in [1.0f32, -1.0] {
            let patch = Patch { points: (0..4).map(|i| (i, pial[i][0], flip * pial[i][1])).collect() };
            let s = shapes_from(&ins, Hemi::Lh, Some(&patch), false).unwrap();
            assert_eq!(s.flat_from, Some(FlatFrom::Patch));
            assert!(up(&s), "the map faces the camera above (flip {flip})");
            assert_eq!(s.indices, indices, "the surface's own triangles are kept");
            let want: Vec<[f32; 3]> = flat_positions(&patch, 4, Hemi::Lh, centroid(&pial), &pial)
                .into_iter()
                .map(Option::unwrap)
                .collect();
            assert_eq!(s.stops[Stop::Flat as usize].as_deref(), Some(&want[..]));
            laid.push(want);
        }
        assert_eq!(laid[0], laid[1], "a mirrored patch is laid out the same");
    }

    /// Flat maps as pycortex lays them out, whatever angle the patch was
    /// written at: dorsal up, anterior outwards (left for the left
    /// hemisphere), the hemispheres either side of the midline.
    #[test]
    fn flat_maps_lie_dorsal_up_and_anterior_outwards() {
        // A folded grid in the y (anterior), z (superior) plane.
        let folded: Vec<[f32; 3]> =
            (0..25).map(|i| [-30.0, (i % 5) as f32 * 10.0, (i / 5) as f32 * 5.0]).collect();
        for angle in [0.3f32, 2.0, -2.5] {
            for mirror in [1.0f32, -1.0] {
                let (c, s) = (angle.cos(), angle.sin());
                let patch = Patch {
                    points: folded
                        .iter()
                        .enumerate()
                        .map(|(i, p)| (i, c * p[1] - s * p[2], mirror * (s * p[1] + c * p[2])))
                        .collect(),
                };
                for h in [Hemi::Lh, Hemi::Rh] {
                    let f = flat_positions(&patch, 25, h, [0.0; 3], &folded);
                    let at = |i: usize| f[i].unwrap();
                    // Vertex 4 is 40 mm anterior of 0; 20 is 20 mm superior.
                    let ant = at(4)[0] - at(0)[0];
                    assert!((at(20)[1] - at(0)[1] - 20.0).abs() < 1e-3, "dorsal up");
                    match h {
                        Hemi::Lh => assert!((ant + 40.0).abs() < 1e-3 && f.iter().all(|p| p.unwrap()[0] < 0.0)),
                        _ => assert!((ant - 40.0).abs() < 1e-3 && f.iter().all(|p| p.unwrap()[0] > 0.0)),
                    }
                }
            }
        }
    }

    /// The two hemispheres' INFL and SPHERE keep apart at the midline,
    /// as their folded shapes do.
    #[test]
    fn grown_hemispheres_do_not_run_into_each_other() {
        let (v, f) = octahedron(10.0);
        let indices: Vec<u32> = f.iter().flatten().copied().collect();
        let side = |h: Hemi, dx: f32| {
            let pial: Vec<[f32; 3]> = v.iter().map(|q| [q[0] + dx, q[1], q[2]]).collect();
            let grown: Vec<[f32; 3]> = v.iter().map(|q| q.map(|c| c * 3.0)).collect();
            let ins = [
                ShapeIn { kind: FsSurface::Pial, positions: &pial, indices: &indices },
                ShapeIn { kind: FsSurface::Inflated, positions: &grown, indices: &indices },
                ShapeIn { kind: FsSurface::Sphere, positions: &grown, indices: &indices },
            ];
            shapes_from(&ins, h, None, false).unwrap()
        };
        let (lh, rh) = (side(Hemi::Lh, -12.0), side(Hemi::Rh, 12.0));
        for stop in [Stop::Inflated, Stop::Sphere] {
            let l = lh.stops[stop as usize].as_ref().unwrap();
            let r = rh.stops[stop as usize].as_ref().unwrap();
            let l_in = l.iter().map(|q| q[0]).fold(f32::MIN, f32::max);
            let r_in = r.iter().map(|q| q[0]).fold(f32::MAX, f32::min);
            assert!((l_in + 2.0).abs() < 1e-3 && (r_in - 2.0).abs() < 1e-3, "{stop:?}: {l_in} {r_in}");
        }
    }

    #[test]
    fn the_names_of_the_other_shapes() {
        let fs = names_beside("lh.pial", Hemi::Lh);
        assert_eq!(fs.len(), 4);
        assert!(fs.iter().any(|(k, n)| *k == FsSurface::Pial && n.contains(&"lh.pial.T1".to_string())));
        assert!(fs.iter().any(|(k, n)| *k == FsSurface::Inflated && n == &["lh.inflated"]));
        let g = names_beside("sub-01_hemi-R_white.surf.gii", Hemi::Rh);
        assert!(g.iter().any(|(k, n)| *k == FsSurface::Sphere && n == &["sub-01_hemi-R_sphere.surf.gii"]));
        assert!(names_beside("sub-01_hemi-L_desc-reg_sphere.surf.gii", Hemi::Lh).is_empty());
        assert!(names_beside("cortex.obj", Hemi::Lh).is_empty());
    }

    /// Board SurfLayers (issue #44 grown): only what is laid on is a
    /// stop; the shapes beside are listed by their headers (one with
    /// other vertices is not); FLAT only from a flat map laid on, chosen
    /// among several.
    #[test]
    fn only_laid_shapes_are_stops() {
        let dir = std::env::temp_dir().join(format!("vb-beside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (n, r) in [("lh.pial", 25.0), ("lh.white", 20.0), ("lh.sphere", 60.0)] {
            let (v, f) = octahedron(r);
            write_surface(&dir.join(n), &v, &f);
        }
        // Resampled: other vertices.
        let (mut v, mut f) = octahedron(30.0);
        v.push([0.0, 0.0, 31.0]);
        f.push([0, 2, 6]);
        write_surface(&dir.join("lh.inflated"), &v, &f);
        let patch = Patch { points: (0..5).map(|i| (i, i as f32, 0.0)).collect() };
        std::fs::write(dir.join("lh.cortex.patch.flat"), write_patch(&patch)).unwrap();
        let off = Patch { points: vec![(0, 0.0, 0.0), (99, 1.0, 0.0)] };
        std::fs::write(dir.join("lh.off.patch.flat"), write_patch(&off)).unwrap();

        let mut viewer = crate::open::open_meshes(&[dir.join("lh.pial")]).unwrap().viewer;
        viewer.surface.shown = true;
        assert_eq!(viewer.surface_stops(), [Stop::Pial], "nothing beside is read in");
        let notes = viewer.surface_notes();
        assert!(notes.iter().any(|(_, n)| matches!(n, ShapeNote::Open(Stop::Pial, _))));
        assert!(notes.iter().any(|(_, n)| matches!(n, ShapeNote::Beside(Stop::White, _))));
        assert!(notes.iter().any(|(_, n)| matches!(n, ShapeNote::PatchBeside(p) if p.ends_with("lh.cortex.patch.flat"))));
        assert!(notes.iter().any(
            |(_, n)| matches!(n, ShapeNote::Differs { path, counts: Some((7, 9)), want: (6, 8) } if path.ends_with("lh.inflated"))
        ));
        let names: Vec<String> = viewer.surface_candidates().iter().map(|p| crate::source3d::file_name(p)).collect();
        assert_eq!(names, ["lh.white", "lh.sphere", "lh.cortex.patch.flat", "lh.off.patch.flat"]);
        assert!(viewer.project_flat().is_err(), "no sphere laid on: nothing to project");

        let mut viewer =
            crate::open::open_meshes(&[dir.join("lh.pial"), dir.join("lh.white"), dir.join("lh.sphere")]).unwrap().viewer;
        viewer.surface.shown = true;
        assert_eq!(viewer.surface_stops(), [Stop::Pial, Stop::White, Stop::Sphere]);
        viewer.set_surface_at(Stop::Flat.at());
        assert!(!viewer.on_flat(), "FLAT is not stood on before a flat map is laid");
        // A patch on another surface is refused, saying why.
        assert!(viewer.add_flat(&dir.join("lh.off.patch.flat")).is_err());
        assert_eq!(viewer.add_flat(&dir.join("lh.cortex.patch.flat")).unwrap(), "lh.cortex.flat");
        assert_eq!(viewer.surface_stops().last(), Some(&Stop::Flat));
        viewer.set_surface_at(Stop::Flat.at());
        assert!(viewer.on_flat());
        assert_eq!(viewer.flat_from(), Some(FlatFrom::Patch));
        assert_eq!(viewer.flat_title().as_deref(), Some("cortex.flat"));
        // Projected by hand: the newest is chosen; a click chooses back.
        viewer.project_flat().unwrap();
        assert_eq!(viewer.flat_from(), Some(FlatFrom::Projected));
        assert!(viewer.choose_flat("cortex.flat"));
        assert_eq!(viewer.flat_from(), Some(FlatFrom::Patch));
        assert!(viewer.remove_flat("cortex.flat"));
        assert_eq!(viewer.flat_title().as_deref(), Some(PROJECTED), "the one left is chosen");
        assert!(viewer.remove_flat(PROJECTED));
        assert!(!viewer.surface_stops().contains(&Stop::Flat));
        std::fs::remove_dir_all(&dir).ok();
    }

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
            flat_from: None,
            flat_turned: false,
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
