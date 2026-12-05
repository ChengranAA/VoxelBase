//! Statistics on surfaces (board SurfStats): what a surface map's columns
//! are (01 A), which loaded mesh it belongs to, and a template's result
//! carried to the subject through the two `sphere.reg` (02 A); SurfClustSim
//! tables and clusters on the mesh (05 A).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::i18n::tr;
use crate::meshes::MeshLayer;

/// Whether a map's frames are a time series that follows the 4D timeline
/// (01 A), rather than sub-bricks chosen by hand: TIME_SERIES says so;
/// names, a statistical intent or a file of ffs's (`from_ffs`, intent
/// NONE) say sub-bricks; a file from other software that says nothing is
/// time when it has more than 20 frames.
pub fn is_series(intents: &[String], names: &[String], frames: usize, from_ffs: bool) -> bool {
    if frames < 2 {
        return false;
    }
    if intents.iter().any(|i| i == "TIME_SERIES") {
        return true;
    }
    if names.iter().any(|n| !n.is_empty()) {
        return false;
    }
    if intents.iter().any(|i| !i.is_empty() && i != "NONE") {
        return false;
    }
    !from_ffs && frames > 20
}

/// What a column's values are: a t (3, its degrees of freedom), an F (4,
/// two) or a z (5), as NIfTI codes them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatOf {
    pub code: i32,
    pub params: [f64; 3],
}

impl StatOf {
    /// From a GIfTI array's `StatCode` / `StatParams`, else its intent.
    pub fn from_meta(code: Option<&str>, params: Option<&str>, intent: &str) -> Option<StatOf> {
        let code = code
            .and_then(|c| c.trim().parse::<i32>().ok())
            .or(match intent {
                "TTEST" => Some(3),
                "FTEST" => Some(4),
                "ZSCORE" => Some(5),
                _ => None,
            })?;
        let mut p = [0.0; 3];
        for (k, w) in params
            .unwrap_or("")
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|w| !w.is_empty())
            .take(3)
            .enumerate()
        {
            p[k] = w.parse().unwrap_or(0.0);
        }
        matches!(code, 3..=5).then_some(StatOf { code, params: p })
    }

    /// The p of |value| ≥ `t`: two-sided for a t or z when `two`; an F is
    /// one-sided.
    pub fn p_at(&self, t: f64, two: bool) -> Option<f64> {
        use crate::overlays::{beta_inc, erfc};
        let t = t.max(0.0);
        let df = |d: f64| (d.is_finite() && d > 0.0).then_some(d);
        let both = match self.code {
            4 => {
                let (a, b) = (df(self.params[0])?, df(self.params[1])?);
                return Some(beta_inc(b / 2.0, a / 2.0, b / (b + a * t)));
            }
            3 => match df(self.params[0]) {
                Some(d) => beta_inc(d / 2.0, 0.5, d / (d + t * t)),
                None => erfc(t / std::f64::consts::SQRT_2),
            },
            5 => erfc(t / std::f64::consts::SQRT_2),
            _ => return None,
        };
        Some(if two { both } else { 0.5 * both })
    }

    pub fn letter(&self) -> &'static str {
        match self.code {
            3 => "T",
            4 => "F",
            _ => "Z",
        }
    }
}

/// A SurfClustSim table (ffs writes it into the file's metadata as
/// `ClustSim_{sided}`): the cortical area (mm²) a cluster needs, by
/// per-vertex p (rows) and corrected α (columns).
#[derive(Debug, Clone, PartialEq)]
pub struct ClustSim {
    pub sided: String,
    pub pthr: Vec<f64>,
    pub athr: Vec<f64>,
    pub area: Vec<Vec<f64>>,
}

/// The tables in a file's metadata.
pub fn clustsim_tables(meta: &[(String, String)]) -> Vec<ClustSim> {
    meta.iter()
        .filter_map(|(k, v)| {
            let sided = k.strip_prefix("ClustSim_")?;
            let j: serde_json::Value = serde_json::from_str(v).ok()?;
            let nums = |x: &serde_json::Value| {
                x.as_array()
                    .map(|a| a.iter().filter_map(serde_json::Value::as_f64).collect::<Vec<f64>>())
            };
            let pthr = nums(&j["pthr"])?;
            let athr = nums(&j["athr"])?;
            let area: Vec<Vec<f64>> = j["area_mm2"].as_array()?.iter().filter_map(nums).collect();
            (!pthr.is_empty()
                && !athr.is_empty()
                && area.len() == pthr.len()
                && area.iter().all(|r| r.len() == athr.len()))
            .then(|| ClustSim {
                sided: sided.to_string(),
                pthr,
                athr,
                area,
            })
        })
        .collect()
}

/// numpy's `interp`: `xs` ascending, clamped at the ends.
fn interp(x: f64, xs: &[f64], ys: &[f64]) -> f64 {
    let n = xs.len();
    if n == 0 {
        return f64::NAN;
    }
    if x <= xs[0] {
        return ys[0];
    }
    if x >= xs[n - 1] {
        return ys[n - 1];
    }
    let i = xs.partition_point(|&v| v <= x).clamp(1, n - 1);
    let (x0, x1) = (xs[i - 1], xs[i]);
    if x1 == x0 {
        return ys[i];
    }
    ys[i - 1] + (ys[i] - ys[i - 1]) * (x - x0) / (x1 - x0)
}

impl ClustSim {
    /// The corrected α of a cluster of `area` mm² at per-vertex p `pthr`
    /// (ffs `_cluster_alpha`: log area against log p across the rows,
    /// then log α against log area); None outside the table's p.
    pub fn alpha(&self, pthr: f64, area: f64) -> Option<f64> {
        let lo = self.pthr.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = self.pthr.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if !(pthr > 0.0 && lo <= pthr && pthr <= hi) {
            return None;
        }
        let mut order: Vec<usize> = (0..self.pthr.len()).collect();
        order.sort_by(|&a, &b| self.pthr[a].total_cmp(&self.pthr[b]));
        let lp: Vec<f64> = order.iter().map(|&i| self.pthr[i].ln()).collect();
        let need: Vec<f64> = (0..self.athr.len())
            .map(|j| {
                let col: Vec<f64> = order.iter().map(|&i| self.area[i][j].ln()).collect();
                interp(pthr.ln(), &lp, &col).exp()
            })
            .collect();
        let mut ao: Vec<usize> = (0..need.len()).collect();
        ao.sort_by(|&a, &b| need[a].total_cmp(&need[b]));
        let ln_need: Vec<f64> = ao.iter().map(|&j| need[j].ln()).collect();
        let ln_a: Vec<f64> = ao.iter().map(|&j| self.athr[j].ln()).collect();
        let a = interp(area.max(1e-9).ln(), &ln_need, &ln_a).exp();
        a.is_finite().then_some(a)
    }

    /// The area a cluster needs at `alpha` when thresholded at p `pval`
    /// (AFNI's `find_cluster_thresh`, as ffs `clustsim_min_size`): the
    /// tabulated α at or below `alpha`, a power law between the p rows;
    /// None where the table has nothing to say.
    pub fn min_area(&self, pval: f64, alpha: f64) -> Option<f64> {
        let pmax = self.pthr.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if !(pval > 0.0 && alpha > 0.0) || pval > pmax * (1.0 + 1e-6) {
            return None;
        }
        let col = (0..self.athr.len())
            .filter(|&j| self.athr[j] <= alpha * (1.0 + 1e-6))
            .max_by(|&a, &b| self.athr[a].total_cmp(&self.athr[b]))?;
        // Loosest row first, as AFNI stores them.
        let mut rows: Vec<(f64, f64)> = (0..self.pthr.len())
            .map(|i| (self.pthr[i], self.area[i][col]))
            .collect();
        rows.sort_by(|a, b| b.0.total_cmp(&a.0));
        let last = rows[rows.len() - 1];
        if pval <= last.0 {
            return Some(last.1);
        }
        let hi = rows.iter().position(|r| r.0 <= pval).unwrap_or(rows.len() - 1);
        let lo = hi.saturating_sub(1);
        if hi == lo || rows[hi].0 == pval {
            return Some(rows[hi].1);
        }
        let t = (pval / rows[lo].0).ln() / (rows[hi].0 / rows[lo].0).ln();
        Some(rows[lo].1 * (rows[hi].1 / rows[lo].1).powf(t))
    }
}

/// A suprathreshold cluster on a mesh: its vertices, cortical area (mm²,
/// on the mid-thickness) and sign.
#[derive(Debug, Clone, PartialEq)]
pub struct MeshCluster {
    pub vertices: Vec<u32>,
    pub area: f64,
    pub positive: bool,
}

/// Clusters of the vertices past `threshold` (strictly, as ffs), joined
/// along mesh edges, positive and negative apart; largest first.
pub fn mesh_clusters(
    test: &[f32],
    threshold: f32,
    signs: (bool, bool),
    indices: &[u32],
    area: &[f64],
) -> Vec<MeshCluster> {
    let n = test.len();
    let sign = |v: f32| -> i8 {
        if !v.is_finite() {
            0
        } else if signs.0 && v > threshold {
            1
        } else if signs.1 && v < -threshold {
            -1
        } else {
            0
        }
    };
    let s: Vec<i8> = test.iter().map(|&v| sign(v)).collect();
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn root(p: &mut [u32], mut i: u32) -> u32 {
        while p[i as usize] != i {
            p[i as usize] = p[p[i as usize] as usize];
            i = p[i as usize];
        }
        i
    }
    for t in indices.as_chunks::<3>().0 {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (ua, ub) = (a as usize, b as usize);
            if ua < n && ub < n && s[ua] != 0 && s[ua] == s[ub] {
                let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
                if ra != rb {
                    parent[ra.max(rb) as usize] = ra.min(rb);
                }
            }
        }
    }
    let mut by_root: HashMap<u32, MeshCluster> = HashMap::new();
    for (i, &si) in s.iter().enumerate() {
        if si == 0 {
            continue;
        }
        let r = root(&mut parent, i as u32);
        let c = by_root.entry(r).or_insert(MeshCluster {
            vertices: Vec::new(),
            area: 0.0,
            positive: si > 0,
        });
        c.vertices.push(i as u32);
        c.area += area.get(i).copied().unwrap_or(0.0);
    }
    let mut out: Vec<MeshCluster> = by_root.into_values().collect();
    out.sort_by(|a, b| b.area.total_cmp(&a.area).then(a.vertices[0].cmp(&b.vertices[0])));
    out
}

/// The hemisphere a file name says (`lh.`, `hemi-L_`, `.L.`).
pub fn hemi_of_name(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    if n.starts_with("lh.") || n.contains("hemi-l_") || n.contains(".l.") {
        Some("lh")
    } else if n.starts_with("rh.") || n.contains("hemi-r_") || n.contains(".r.") {
        Some("rh")
    } else {
        None
    }
}

/// What a surface map file says about where it belongs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapHead {
    pub vertices: Option<usize>,
    pub frames: usize,
    /// `mesh_fingerprint` (ffs).
    pub fingerprint: Option<String>,
    pub hemi: Option<&'static str>,
    /// Made on a template for this subject (ffs `subject`, `mesh`).
    pub subject: Option<PathBuf>,
    pub template: Option<String>,
}

impl MapHead {
    /// From a GIfTI already read.
    pub fn of_gifti(name: &str, g: &vb_mesh::gifti::Gifti) -> MapHead {
        let hemi = hemi_of_name(name).or(match g.meta("AnatomicalStructurePrimary") {
            Some("CortexLeft") => Some("lh"),
            Some("CortexRight") => Some("rh"),
            _ => None,
        });
        MapHead {
            vertices: g.arrays.first().map(Vec::len),
            frames: g.arrays.len(),
            fingerprint: g.meta("mesh_fingerprint").map(str::to_string),
            hemi,
            subject: g.meta("subject").map(PathBuf::from),
            template: g.meta("mesh").map(str::to_string),
        }
    }
}

/// A mesh's fingerprint, as ffs writes it.
pub fn fingerprint_of(m: &MeshLayer) -> String {
    vb_mesh::gifti::mesh_fingerprint(m.vertices(), m.chunk.indices.as_chunks::<3>().0)
}

/// Where a map goes.
#[derive(Clone)]
pub enum Pick {
    /// Onto this loaded mesh as it is.
    Mesh(usize),
    /// Made on `template`, carried to this subject's mesh.
    Template {
        mesh: usize,
        map: Arc<SphereMap>,
        template: String,
    },
}

impl Pick {
    pub fn mesh(&self) -> usize {
        match self {
            Pick::Mesh(k) | Pick::Template { mesh: k, .. } => *k,
        }
    }
}

/// The loaded mesh a map belongs to (02 A): its fingerprint, else its
/// vertex count, the hemisphere by name only between meshes that both
/// match; a template's result goes to this subject's mesh through the two
/// `sphere.reg`. Err: why none fits (the row waits, dimmed).
pub fn pick_mesh(meshes: &[MeshLayer], h: &MapHead) -> Result<Pick, String> {
    let named = |k: usize| hemi_of_name(&meshes[k].file_name());
    let by_count: Vec<usize> = h
        .vertices
        .map(|n| (0..meshes.len()).filter(|&k| meshes[k].vertices() == n).collect())
        .unwrap_or_default();
    let mut cands = by_count.clone();
    let mut sure = false;
    if let Some(fp) = &h.fingerprint {
        let same: Vec<usize> = by_count
            .iter()
            .copied()
            .filter(|&k| fingerprint_of(&meshes[k]) == *fp)
            .collect();
        if !same.is_empty() {
            cands = same;
            sure = true;
        }
    }
    if let Some(hemi) = h.hemi {
        let agree: Vec<usize> = cands.iter().copied().filter(|&k| named(k).is_none_or(|x| x == hemi)).collect();
        if cands.len() > 1 && !agree.is_empty() {
            cands = agree;
        } else if !sure && cands.len() == 1 && agree.is_empty() {
            // One mesh of the same count, of the other hemisphere: not it.
            cands.clear();
        }
    }
    if let Some(&k) = cands.first() {
        return Ok(Pick::Mesh(k));
    }
    if let (Some(subject), Some(template)) = (&h.subject, &h.template) {
        return template_pick(meshes, h, subject, template);
    }
    Err(match h.vertices {
        Some(n) => format!(
            "{} {n} {}",
            tr("没有哪个表面是", "No surface has"),
            tr("个顶点；先把它的表面加到图层里。", "vertices; add its surface to the layers first.")
        ),
        None => tr("读不出它的顶点数。", "Its vertex count could not be read.").to_string(),
    })
}

fn template_pick(meshes: &[MeshLayer], h: &MapHead, subject: &Path, template: &str) -> Result<Pick, String> {
    let made_on = format!("{} {template}", tr("做在模板上：", "Made on the template"));
    let hemi = h
        .hemi
        .ok_or_else(|| format!("{made_on}; {}", tr("没说是哪个半球。", "it does not say which hemisphere.")))?;
    let reg = format!("{hemi}.sphere.reg");
    let mine = subject.join("surf").join(&reg);
    let theirs = subject
        .parent()
        .map(|p| p.join(template).join("surf").join(&reg))
        .unwrap_or_default();
    for p in [&mine, &theirs] {
        if !p.is_file() {
            return Err(format!("{made_on}; {} {}", tr("找不到", "missing"), p.display()));
        }
    }
    let n = vb_mesh::import::freesurfer_counts(&mine)
        .map_err(|e| format!("{}: {e}", mine.display()))?
        .0;
    let of_hemi = |m: &MeshLayer| m.vertices() == n && hemi_of_name(&m.file_name()) == Some(hemi);
    let mesh = meshes
        .iter()
        .position(|m| of_hemi(m) && m.path.starts_with(subject))
        .or_else(|| meshes.iter().position(of_hemi))
        .ok_or_else(|| {
            format!(
                "{made_on}; {} {hemi} {}",
                tr("这个被试的", "this subject's"),
                tr("表面还没加上。", "surface is not in the layers yet.")
            )
        })?;
    let map = sphere_map(&mine, &theirs)?;
    if h.vertices.is_some_and(|v| v != map.template_vertices) {
        return Err(format!(
            "{made_on}; {}",
            tr("顶点数和模板的 sphere.reg 对不上。", "its vertex count is not the template sphere.reg's.")
        ));
    }
    Ok(Pick::Template {
        mesh,
        map,
        template: template.to_string(),
    })
}

/// The other hemisphere's file of the same name next to `path`.
pub fn sibling(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let other = if let Some(r) = name.strip_prefix("lh.") {
        format!("rh.{r}")
    } else if let Some(r) = name.strip_prefix("rh.") {
        format!("lh.{r}")
    } else if name.contains("hemi-L") {
        name.replacen("hemi-L", "hemi-R", 1)
    } else if name.contains("hemi-R") {
        name.replacen("hemi-R", "hemi-L", 1)
    } else if name.contains(".L.") {
        name.replacen(".L.", ".R.", 1)
    } else if name.contains(".R.") {
        name.replacen(".R.", ".L.", 1)
    } else {
        return None;
    };
    let p = path.with_file_name(other);
    p.is_file().then_some(p)
}

/// Every subject vertex's place on the template: the template triangle
/// its point on the subject's `sphere.reg` falls in, read on the
/// template's (02 A).
#[derive(Debug, Clone, PartialEq)]
pub struct SphereMap {
    pub template_vertices: usize,
    pub corners: Vec<[u32; 3]>,
    pub weights: Vec<[f32; 3]>,
}

impl SphereMap {
    /// From the subject's sphere points and the template's sphere mesh.
    pub fn build(subject: &[[f32; 3]], template: &[[f32; 3]], tris: &[[u32; 3]]) -> SphereMap {
        use rayon::prelude::*;
        let unit = |p: [f32; 3]| {
            let p = p.map(f64::from);
            let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-12);
            p.map(|x| x / l)
        };
        let t: Vec<[f64; 3]> = template.iter().map(|&p| unit(p)).collect();
        let dist = |a: [f64; 3], b: [f64; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        let sample = tris.len().clamp(1, 20_000);
        let edge = tris
            .iter()
            .take(sample)
            .map(|f| dist(t[f[0] as usize], t[f[1] as usize]))
            .sum::<f64>()
            / sample as f64;
        let cell = (3.0 * edge).max(1e-3);
        let key = |p: [f64; 3]| p.map(|x| (x / cell).floor() as i32);
        let mut grid: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
        for (fi, f) in tris.iter().enumerate() {
            let v = f.map(|i| t[i as usize]);
            let long = dist(v[0], v[1]).max(dist(v[1], v[2])).max(dist(v[2], v[0]));
            let lo = key(std::array::from_fn(|a| v[0][a].min(v[1][a]).min(v[2][a]) - long));
            let hi = key(std::array::from_fn(|a| v[0][a].max(v[1][a]).max(v[2][a]) + long));
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        grid.entry([x, y, z]).or_default().push(fi as u32);
                    }
                }
            }
        }
        // Where the ray from the centre through `p` meets triangle `f`:
        // (smallest barycentric weight, weights).
        let hit = |p: [f64; 3], f: [u32; 3]| -> Option<(f64, [f64; 3])> {
            let [a, b, c] = f.map(|i| t[i as usize]);
            let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let cross = |u: [f64; 3], v: [f64; 3]| [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
            let h = cross(p, e2);
            let det = dot(e1, h);
            if det.abs() < 1e-18 {
                return None;
            }
            let s = [-a[0], -a[1], -a[2]];
            let u = dot(s, h) / det;
            let q = cross(s, e1);
            let v = dot(p, q) / det;
            let along = dot(e2, q) / det;
            if along <= 0.0 {
                return None;
            }
            let w = [1.0 - u - v, u, v];
            Some((w[0].min(w[1]).min(w[2]), w))
        };
        let found: Vec<([u32; 3], [f32; 3])> = subject
            .par_iter()
            .map(|&q| {
                let p = unit(q);
                let k = key(p);
                let mut best: Option<(f64, [u32; 3], [f64; 3])> = None;
                for r in 0..3i32 {
                    for dx in -r..=r {
                        for dy in -r..=r {
                            for dz in -r..=r {
                                if dx.abs().max(dy.abs()).max(dz.abs()) != r {
                                    continue;
                                }
                                for &fi in grid.get(&[k[0] + dx, k[1] + dy, k[2] + dz]).into_iter().flatten() {
                                    let f = tris[fi as usize];
                                    if let Some((m, w)) = hit(p, f)
                                        && best.is_none_or(|b| m > b.0)
                                    {
                                        best = Some((m, f, w));
                                    }
                                }
                            }
                        }
                    }
                    if best.is_some_and(|b| b.0 >= -1e-6) {
                        break;
                    }
                }
                match best {
                    Some((_, f, w)) => {
                        let w = w.map(|x| x.max(0.0));
                        let s = (w[0] + w[1] + w[2]).max(1e-12);
                        (f, w.map(|x| (x / s) as f32))
                    }
                    None => {
                        // Nowhere near a triangle: the nearest vertex.
                        let i = (0..t.len())
                            .min_by(|&a, &b| dist(t[a], p).total_cmp(&dist(t[b], p)))
                            .unwrap_or(0) as u32;
                        ([i, i, i], [1.0, 0.0, 0.0])
                    }
                }
            })
            .collect();
        SphereMap {
            template_vertices: template.len(),
            corners: found.iter().map(|f| f.0).collect(),
            weights: found.iter().map(|f| f.1).collect(),
        }
    }

    /// Template values read at each subject vertex: barycentric, or the
    /// corner of the largest weight for whole numbers (labels, masks).
    pub fn apply(&self, values: &[f32], nearest: bool) -> Vec<f32> {
        self.corners
            .iter()
            .zip(&self.weights)
            .map(|(c, w)| {
                let v = |k: usize| values.get(c[k] as usize).copied().unwrap_or(f32::NAN);
                if nearest {
                    let k = (0..3).max_by(|&a, &b| w[a].total_cmp(&w[b])).unwrap_or(0);
                    return v(k);
                }
                let (mut s, mut ws) = (0.0f32, 0.0f32);
                for (k, &wk) in w.iter().enumerate() {
                    if wk > 0.0 && v(k).is_finite() {
                        s += wk * v(k);
                        ws += wk;
                    }
                }
                if ws > 0.0 { s / ws } else { f32::NAN }
            })
            .collect()
    }
}

/// The map from `subject` to `template` (both `sphere.reg`), made once.
pub fn sphere_map(subject: &Path, template: &Path) -> Result<Arc<SphereMap>, String> {
    type Maps = HashMap<(PathBuf, PathBuf), Arc<SphereMap>>;
    static CACHE: OnceLock<Mutex<Maps>> = OnceLock::new();
    let key = (subject.to_path_buf(), template.to_path_buf());
    let cache = CACHE.get_or_init(Default::default);
    if let Some(m) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Ok(m.clone());
    }
    let read = |p: &Path| vb_mesh::import::read_freesurfer(p).map_err(|e| format!("{}: {e}", p.display()));
    let (s, t) = (read(subject)?, read(template)?);
    let m = Arc::new(SphereMap::build(&s.mesh.positions, &t.mesh.positions, &t.mesh.triangles));
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(key, m.clone());
    Ok(m)
}

/// The cortical ribbon of one hemisphere on a grid (04 A), as ffs builds
/// its ribbon map: the voxels whose centres are inside pial and not inside
/// white (by ray parity along the grid's first axis), each owned by one
/// vertex, the heaviest corner of its nearest point on the mid-thickness.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RibbonVoxels {
    /// Indices into the grid (x fastest).
    pub flat: Vec<u32>,
    pub owner: Vec<u32>,
}

/// Which voxel centres of the box `lo .. lo + size` (voxel indices) are
/// inside the closed mesh `vox` (in voxel coordinates).
fn inside_mesh(vox: &[[f64; 3]], indices: &[u32], lo: [i64; 3], size: [usize; 3]) -> Vec<bool> {
    let [sx, sy, sz] = size;
    let mut lines: Vec<Vec<f64>> = vec![Vec::new(); sy * sz];
    // Off the grid's lattice, so no ray grazes a vertex or an edge.
    let (ey, ez) = (1.234_567e-5, 2.345_678e-5);
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| vox[i as usize]);
        let y0 = (a[1].min(b[1]).min(c[1]) - ey).ceil() as i64;
        let y1 = (a[1].max(b[1]).max(c[1]) - ey).floor() as i64;
        let z0 = (a[2].min(b[2]).min(c[2]) - ez).ceil() as i64;
        let z1 = (a[2].max(b[2]).max(c[2]) - ez).floor() as i64;
        let (v0, v1) = ([b[1] - a[1], b[2] - a[2]], [c[1] - a[1], c[2] - a[2]]);
        let d = v0[0] * v1[1] - v0[1] * v1[0];
        if d.abs() < 1e-14 {
            continue;
        }
        for j in y0.max(lo[1])..=y1.min(lo[1] + sy as i64 - 1) {
            for k in z0.max(lo[2])..=z1.min(lo[2] + sz as i64 - 1) {
                let p = [j as f64 + ey - a[1], k as f64 + ez - a[2]];
                let u = (p[0] * v1[1] - p[1] * v1[0]) / d;
                let v = (v0[0] * p[1] - v0[1] * p[0]) / d;
                if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
                    let x = a[0] + u * (b[0] - a[0]) + v * (c[0] - a[0]);
                    lines[(j - lo[1]) as usize * sz + (k - lo[2]) as usize].push(x);
                }
            }
        }
    }
    let mut out = vec![false; sx * sy * sz];
    for (l, xs) in lines.iter_mut().enumerate() {
        if xs.len() < 2 {
            continue;
        }
        xs.sort_by(f64::total_cmp);
        let (j, k) = (l / sz, l % sz);
        let mut n = 0;
        for i in 0..sx {
            let x = (lo[0] + i as i64) as f64;
            while n < xs.len() && xs[n] < x {
                n += 1;
            }
            if n % 2 == 1 {
                out[i + sx * (j + sy * k)] = true;
            }
        }
    }
    out
}

/// The point of triangle `a b c` nearest `p`: its barycentric weights
/// (Ericson, Real-Time Collision Detection 5.1.5) and squared distance.
fn nearest_on_triangle(p: [f64; 3], a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> ([f64; 3], f64) {
    let sub = |u: [f64; 3], v: [f64; 3]| [u[0] - v[0], u[1] - v[1], u[2] - v[2]];
    let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    let w = if d1 <= 0.0 && d2 <= 0.0 {
        [1.0, 0.0, 0.0]
    } else {
        let bp = sub(p, b);
        let (d3, d4) = (dot(ab, bp), dot(ac, bp));
        let cp = sub(p, c);
        let (d5, d6) = (dot(ab, cp), dot(ac, cp));
        let vc = d1 * d4 - d3 * d2;
        let vb = d5 * d2 - d1 * d6;
        let va = d3 * d6 - d5 * d4;
        if d3 >= 0.0 && d4 <= d3 {
            [0.0, 1.0, 0.0]
        } else if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
            let v = d1 / (d1 - d3);
            [1.0 - v, v, 0.0]
        } else if d6 >= 0.0 && d5 <= d6 {
            [0.0, 0.0, 1.0]
        } else if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
            let w = d2 / (d2 - d6);
            [1.0 - w, 0.0, w]
        } else if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
            let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
            [0.0, 1.0 - w, w]
        } else {
            let denom = 1.0 / (va + vb + vc);
            let (v, w) = (vb * denom, vc * denom);
            [1.0 - v - w, v, w]
        }
    };
    let q: [f64; 3] = std::array::from_fn(|k| w[0] * a[k] + w[1] * b[k] + w[2] * c[k]);
    let d = sub(p, q);
    (w, dot(d, d))
}

/// The ribbon of a white / pial pair (scanner mm, one triangulation) on
/// the grid `dims`, `affine` (voxel → mm).
pub fn ribbon_voxels(
    white: &[[f32; 3]],
    pial: &[[f32; 3]],
    indices: &[u32],
    dims: [u32; 3],
    affine: &vb_core::Affine,
) -> RibbonVoxels {
    use rayon::prelude::*;
    let Some(inv) = affine.inverse() else {
        return RibbonVoxels::default();
    };
    let to_vox = |m: &[[f32; 3]]| -> Vec<[f64; 3]> { m.iter().map(|p| inv.apply(p.map(f64::from))).collect() };
    let (wv, pv) = (to_vox(white), to_vox(pial));
    let mut lo = [i64::MAX; 3];
    let mut hi = [i64::MIN; 3];
    for p in wv.iter().chain(&pv) {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a].floor() as i64 - 1);
            hi[a] = hi[a].max(p[a].ceil() as i64 + 1);
        }
    }
    for a in 0..3 {
        lo[a] = lo[a].max(0);
        hi[a] = hi[a].min(dims[a] as i64 - 1);
        if hi[a] < lo[a] {
            return RibbonVoxels::default();
        }
    }
    let size = [0, 1, 2].map(|a| (hi[a] - lo[a] + 1) as usize);
    let in_pial = inside_mesh(&pv, indices, lo, size);
    let in_white = inside_mesh(&wv, indices, lo, size);
    let [sx, sy, _] = size;
    let cells: Vec<usize> = (0..in_pial.len()).filter(|&i| in_pial[i] && !in_white[i]).collect();
    // The mid-thickness, its triangles bucketed by 4 mm cells.
    let mid: Vec<[f64; 3]> = white
        .iter()
        .zip(pial)
        .map(|(w, p)| std::array::from_fn(|k| 0.5 * (f64::from(w[k]) + f64::from(p[k]))))
        .collect();
    let tris = indices.as_chunks::<3>().0;
    let cell = 4.0;
    let key = |p: [f64; 3]| p.map(|x| (x / cell).floor() as i32);
    let mut grid: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
    for (fi, t) in tris.iter().enumerate() {
        let v = t.map(|i| mid[i as usize]);
        let a = key(std::array::from_fn(|k| v[0][k].min(v[1][k]).min(v[2][k])));
        let b = key(std::array::from_fn(|k| v[0][k].max(v[1][k]).max(v[2][k])));
        for x in a[0]..=b[0] {
            for y in a[1]..=b[1] {
                for z in a[2]..=b[2] {
                    grid.entry([x, y, z]).or_default().push(fi as u32);
                }
            }
        }
    }
    let owner: Vec<u32> = cells
        .par_iter()
        .map(|&i| {
            let v = [i % sx, (i / sx) % sy, i / (sx * sy)];
            let p = affine.apply(std::array::from_fn(|a| (lo[a] + v[a] as i64) as f64));
            let k = key(p);
            let mut best: Option<(f64, u32)> = None;
            for r in 0..6i32 {
                for dx in -r..=r {
                    for dy in -r..=r {
                        for dz in -r..=r {
                            if dx.abs().max(dy.abs()).max(dz.abs()) != r {
                                continue;
                            }
                            for &fi in grid.get(&[k[0] + dx, k[1] + dy, k[2] + dz]).into_iter().flatten() {
                                let t = tris[fi as usize];
                                let (w, d) = nearest_on_triangle(p, mid[t[0] as usize], mid[t[1] as usize], mid[t[2] as usize]);
                                if best.is_none_or(|b| d < b.0) {
                                    let c = (0..3).max_by(|&a, &b| w[a].total_cmp(&w[b])).unwrap_or(0);
                                    best = Some((d, t[c]));
                                }
                            }
                        }
                    }
                }
                // Nothing nearer can be past the ring searched.
                if best.is_some_and(|b| b.0.sqrt() <= r as f64 * cell) {
                    break;
                }
            }
            best.map_or(0, |b| b.1)
        })
        .collect();
    let flat = cells
        .iter()
        .map(|&i| {
            let v = [i % sx, (i / sx) % sy, i / (sx * sy)];
            let g: [usize; 3] = std::array::from_fn(|a| (lo[a] + v[a] as i64) as usize);
            (g[0] + dims[0] as usize * (g[1] + dims[1] as usize * g[2])) as u32
        })
        .collect();
    RibbonVoxels { flat, owner }
}

/// `ribbon_voxels`, made once per pair and grid.
pub fn ribbon_voxels_cached(
    white: &MeshLayer,
    pial: &MeshLayer,
    dims: [u32; 3],
    affine: &vb_core::Affine,
) -> Arc<RibbonVoxels> {
    type Key = (usize, usize, usize, [u32; 3], [u64; 12]);
    type Made = Vec<(Key, Arc<RibbonVoxels>)>;
    static CACHE: OnceLock<Mutex<Made>> = OnceLock::new();
    let m = affine.0;
    let key: Key = (
        white.chunk.positions.as_ptr() as usize,
        pial.chunk.positions.as_ptr() as usize,
        white.vertices(),
        dims,
        std::array::from_fn(|i| m[i / 4][i % 4].to_bits()),
    );
    let cache = CACHE.get_or_init(Default::default);
    if let Some((_, r)) = cache.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == key) {
        return r.clone();
    }
    let r = Arc::new(ribbon_voxels(
        &white.chunk.positions,
        &pial.chunk.positions,
        &white.chunk.indices,
        dims,
        affine,
    ));
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    c.push((key, r.clone()));
    if c.len() > 8 {
        c.remove(0);
    }
    r
}

/// One hemisphere of a surface statistic laid on the slices (04 A, 05 A).
#[derive(Debug, Clone)]
pub struct MeshPart {
    pub hemi: String,
    /// The mesh the statistic hangs on (where 3D turns to).
    pub mesh: usize,
    /// The values tested (the cut frame) and coloured.
    pub test: Vec<f32>,
    pub colour: Vec<f32>,
    pub indices: Vec<u32>,
    /// Per vertex: area on the mid-thickness (mm²) and the mid point.
    pub area: Vec<f64>,
    pub mid: Vec<[f32; 3]>,
    pub ribbon: Arc<RibbonVoxels>,
    pub tables: Vec<ClustSim>,
    pub stat: Option<StatOf>,
}

/// A surface statistic as a volume layer's source: its hemispheres.
#[derive(Debug, Clone)]
pub struct OnMesh {
    /// The surface map group (`map_groups` key).
    pub key: String,
    /// The frames it was made from (colour, cut).
    pub frames: (usize, Option<usize>),
    pub parts: Vec<MeshPart>,
}

/// What the table for a sign choice is called.
pub fn sided(both: bool) -> &'static str {
    if both { "bi-sided" } else { "1-sided" }
}

impl OnMesh {
    /// Paint per-vertex values (each part's `pick`) into a grid of `len`
    /// voxels, 0 off the ribbon.
    pub fn paint(&self, len: usize, pick: impl Fn(&MeshPart) -> &[f32]) -> Vec<f32> {
        let mut out = vec![0.0f32; len];
        for p in &self.parts {
            let v = pick(p);
            for (&f, &o) in p.ribbon.flat.iter().zip(&p.ribbon.owner) {
                if let (Some(x), Some(&val)) = (out.get_mut(f as usize), v.get(o as usize)) {
                    *x = if val.is_finite() { val } else { 0.0 };
                }
            }
        }
        out
    }

    /// The per-vertex p of `threshold` (the cut frame's statistic).
    pub fn pthr(&self, threshold: f32, both: bool) -> Option<f64> {
        self.parts.iter().find_map(|p| p.stat)?.p_at(f64::from(threshold), both)
    }

    /// The area each hemisphere needs at `alpha` (05 A: each by its own
    /// table), when it has a table and the threshold a p.
    pub fn need(&self, threshold: f32, both: bool, alpha: f64) -> Vec<(String, Option<f64>)> {
        let p = self.pthr(threshold, both);
        self.parts
            .iter()
            .map(|part| {
                let t = part.tables.iter().find(|t| t.sided == sided(both));
                (part.hemi.clone(), p.zip(t).and_then(|(p, t)| t.min_area(p, alpha)))
            })
            .collect()
    }

    /// Clusters on the meshes (05 A) at `threshold`, `signs`: each voxel's
    /// cluster (1-based, 0 none) and the clusters, with area, corrected α,
    /// the area MIN asks of their hemisphere at `alpha`, and the peak.
    pub fn clusters(
        &self,
        len: usize,
        threshold: f32,
        signs: (bool, bool),
        alpha: Option<f64>,
    ) -> (Vec<u32>, Vec<crate::overlays::Cluster>) {
        let both = signs.0 && signs.1;
        let p = self.pthr(threshold, both);
        let mut labels = vec![0u32; len];
        let mut out = Vec::new();
        for part in &self.parts {
            let table = part.tables.iter().find(|t| t.sided == sided(both));
            let need = alpha.zip(p).zip(table).and_then(|((a, p), t)| t.min_area(p, a));
            let mut owned: Vec<u32> = vec![0; part.test.len()];
            for &o in &part.ribbon.owner {
                if let Some(x) = owned.get_mut(o as usize) {
                    *x += 1;
                }
            }
            let mut of_vertex: Vec<u32> = vec![0; part.test.len()];
            for c in mesh_clusters(&part.test, threshold, signs, &part.indices, &part.area) {
                let peak_v = *c
                    .vertices
                    .iter()
                    .max_by(|&&a, &&b| part.colour[a as usize].abs().total_cmp(&part.colour[b as usize].abs()))
                    .unwrap_or(&c.vertices[0]);
                let id = out.len() as u32 + 1;
                for &v in &c.vertices {
                    of_vertex[v as usize] = id;
                }
                out.push(crate::overlays::Cluster {
                    voxels: c.vertices.iter().map(|&v| owned[v as usize] as usize).sum(),
                    peak: part.colour[peak_v as usize],
                    at: part.mid[peak_v as usize].map(f64::from),
                    area: Some(c.area),
                    alpha: p.zip(table).and_then(|(p, t)| t.alpha(p, c.area)),
                    hemi: Some(part.hemi.clone()),
                    vertex: Some((part.mesh, peak_v)),
                    need,
                });
            }
            for (&f, &o) in part.ribbon.flat.iter().zip(&part.ribbon.owner) {
                if let (Some(l), Some(&id)) = (labels.get_mut(f as usize), of_vertex.get(o as usize)) {
                    *l = id;
                }
            }
        }
        (labels, out)
    }
}

impl OnMesh {
    /// Per part, the vertices in clusters MIN keeps (05 A).
    pub fn kept_vertices(&self, threshold: f32, signs: (bool, bool), alpha: Option<f64>, min_voxels: usize) -> Vec<Vec<bool>> {
        let both = signs.0 && signs.1;
        let p = self.pthr(threshold, both);
        self.parts
            .iter()
            .map(|part| {
                let table = part.tables.iter().find(|t| t.sided == sided(both));
                let need = alpha.zip(p).zip(table).and_then(|((a, p), t)| t.min_area(p, a));
                let mut owned: Vec<usize> = vec![0; part.test.len()];
                for &o in &part.ribbon.owner {
                    if let Some(x) = owned.get_mut(o as usize) {
                        *x += 1;
                    }
                }
                let mut keep = vec![false; part.test.len()];
                for c in mesh_clusters(&part.test, threshold, signs, &part.indices, &part.area) {
                    let big = match need {
                        Some(n) => c.area >= n,
                        None => c.vertices.iter().map(|&v| owned[v as usize]).sum::<usize>() >= min_voxels,
                    };
                    if big {
                        for &v in &c.vertices {
                            keep[v as usize] = true;
                        }
                    }
                }
                keep
            })
            .collect()
    }
}

/// A surface statistic on the slices: what it was made from and last
/// synced at (threshold, sign, MIN); `removed` once its layer was taken
/// out by hand (not made again).
#[derive(Debug, Clone, PartialEq)]
pub struct SliceSync {
    pub key: String,
    pub threshold: f32,
    pub sign: vb_render::Sign,
    pub min: (usize, Option<u64>),
    pub removed: bool,
}

impl crate::Viewer {
    /// Surface statistics as layers on the slices (04 A), kept in step
    /// with their maps: one threshold, one sign, one pair of frames (R5);
    /// MIN on the slices keeps the same clusters in 3D. Made again when
    /// the frames or the meshes change. Returns whether anything changed.
    pub fn sync_surface_slices(&mut self) -> bool {
        use crate::meshes::{map_groups, white_pial};
        use crate::overlays::Layer;
        if self.mesh_only {
            return false;
        }
        let dims = self.image.dims();
        let affine = self.image.affine();
        let len = dims.len();
        let mut changed = false;
        let groups: Vec<_> = map_groups(&self.meshes).into_iter().filter(|g| !g.roi).collect();
        // Layers whose map is gone.
        let before = self.overlays.len();
        self.overlays.retain(|l| {
            l.on_mesh
                .as_ref()
                .is_none_or(|m| groups.iter().any(|g| g.key == m.key))
        });
        if self.overlays.len() != before {
            self.current_overlay = self.current_overlay.min(self.overlays.len().saturating_sub(1));
            changed = true;
        }
        for g in &groups {
            // The hemispheres with a white / pial pair.
            let pairs: Vec<(usize, usize, usize, usize)> = g
                .members
                .iter()
                .filter_map(|&(k, j)| white_pial(&self.meshes, k).map(|(w, p)| (k, j, w, p)))
                .collect();
            let at = self
                .overlays
                .iter()
                .position(|l| l.on_mesh.as_ref().is_some_and(|m| m.key == g.key));
            let sync_i = self.surface_sync.iter().position(|s| s.key == g.key);
            if at.is_none() && sync_i.is_some_and(|i| !self.surface_sync[i].removed) {
                // Taken out by hand: not made again.
                if let Some(i) = sync_i {
                    self.surface_sync[i].removed = true;
                }
                continue;
            }
            if sync_i.is_some_and(|i| self.surface_sync[i].removed) || pairs.is_empty() {
                continue;
            }
            let (k0, j0) = (pairs[0].0, pairs[0].1);
            let frames = {
                let s = &self.meshes[k0].stats[j0];
                (s.frame, s.cut.filter(|&c| c != s.frame))
            };
            let stale = at.is_none_or(|i| {
                let m = self.overlays[i].on_mesh.as_ref().map(|m| (m.frames, m.parts.len()));
                m != Some((frames, pairs.len()))
            });
            if stale {
                let parts: Vec<MeshPart> = pairs
                    .iter()
                    .map(|&(k, j, w, p)| {
                        let s = &self.meshes[k].stats[j];
                        let (wm, pm) = (&self.meshes[w], &self.meshes[p]);
                        let mid: Vec<[f32; 3]> = wm
                            .chunk
                            .positions
                            .iter()
                            .zip(&pm.chunk.positions)
                            .map(|(a, b)| std::array::from_fn(|i| 0.5 * (a[i] + b[i])))
                            .collect();
                        MeshPart {
                            hemi: hemi_of_name(&self.meshes[k].file_name()).unwrap_or("?").to_string(),
                            mesh: k,
                            test: s.test_values().to_vec(),
                            colour: s.values.clone(),
                            indices: wm.chunk.indices.clone(),
                            area: crate::meshes::vertex_areas(&mid, &wm.chunk.indices),
                            mid,
                            ribbon: ribbon_voxels_cached(wm, pm, dims.0, &affine),
                            tables: s.clustsim.clone(),
                            stat: s.test_stat(),
                        }
                    })
                    .collect();
                let on = Arc::new(OnMesh {
                    key: g.key.clone(),
                    frames,
                    parts,
                });
                let s = &self.meshes[k0].stats[j0];
                let volume = |data: Vec<f32>| vb_core::Volume {
                    dims,
                    affine,
                    data,
                };
                let intent = |st: Option<StatOf>| {
                    st.map(|st| vb_core::nifti::StatIntent {
                        code: st.code,
                        params: st.params,
                    })
                };
                let name = format!("{} · {}", g.key, tr("皮层带", "ribbon"));
                let mut main = Layer::new(name.clone(), None, volume(on.paint(len, |p| &p.colour)));
                if let Some(it) = intent(s.stat_of.get(s.frame).copied().flatten()) {
                    main.apply_intent(it);
                }
                main.on_mesh = Some(on.clone());
                let decider = if frames.1.is_some() {
                    let mut cut = Layer::new(
                        format!("{name} · {}", s.frame_name(s.test_frame())),
                        None,
                        volume(on.paint(len, |p| &p.test)),
                    );
                    if let Some(it) = intent(s.test_stat()) {
                        cut.apply_intent(it);
                    }
                    cut.on_mesh = Some(on.clone());
                    cut.limit = false;
                    main.on = Some(Box::new(cut));
                    main.on.as_deref_mut()
                } else {
                    Some(&mut main)
                };
                if let Some(d) = decider {
                    d.style.threshold = s.threshold;
                }
                match at {
                    Some(i) => {
                        // Made again: what was set on it stays.
                        let old = &self.overlays[i];
                        main.visible = old.visible;
                        main.style.map = old.style.map;
                        main.style.opacity = old.style.opacity;
                        main.style.sign = old.style.sign;
                        let (od, nd) = (old.cutter(), main.cutter_mut());
                        nd.style.sign = od.style.sign;
                        nd.min_cluster = od.min_cluster;
                        nd.min_alpha = od.min_alpha;
                        self.overlays[i] = main;
                    }
                    None => {
                        self.overlays.push(main);
                        if self.overlays.len() == 1 {
                            self.current_overlay = 0;
                        }
                    }
                }
                changed = true;
            }
            let Some(i) = self
                .overlays
                .iter()
                .position(|l| l.on_mesh.as_ref().is_some_and(|m| m.key == g.key))
            else {
                continue;
            };
            // One threshold, sign and MIN (R5): the layer moved last wins.
            let d = self.overlays[i].cutter();
            let (thr, sign) = (d.style.threshold, d.style.sign);
            let min = (d.min_cluster, d.min_alpha.map(f64::to_bits));
            let map_thr = self.meshes[k0].stats[j0].threshold;
            let last = sync_i.map(|i| self.surface_sync[i].clone());
            let mut new_thr = thr;
            if last.as_ref().is_some_and(|l| l.threshold == thr) && map_thr != thr {
                new_thr = map_thr;
                self.overlays[i].cutter_mut().style.threshold = map_thr;
                changed = true;
            }
            let moved = last
                .as_ref()
                .is_none_or(|l| l.threshold != new_thr || l.sign != sign || l.min != min)
                || stale;
            if moved {
                let d = self.overlays[i].cutter();
                let kept = d.min_on().then(|| {
                    d.on_mesh
                        .as_ref()
                        .map(|m| {
                            m.kept_vertices(new_thr, (sign.allows(1.0), sign.allows(-1.0)), d.min_alpha, d.min_cluster)
                        })
                        .unwrap_or_default()
                });
                let only = match sign {
                    vb_render::Sign::Both => None,
                    vb_render::Sign::Positive => Some(true),
                    vb_render::Sign::Negative => Some(false),
                };
                for (n, &(k, j, _, _)) in pairs.iter().enumerate() {
                    let s = &mut self.meshes[k].stats[j];
                    s.threshold = new_thr;
                    s.only = only;
                    s.kept = kept.as_ref().and_then(|v| v.get(n).cloned()).map(Arc::new);
                }
                // Members without a ribbon follow the threshold too.
                for &(k, j) in &g.members {
                    self.meshes[k].stats[j].threshold = new_thr;
                }
                self.meshes_generation += 1;
                changed = true;
            }
            let rec = SliceSync {
                key: g.key.clone(),
                threshold: new_thr,
                sign,
                min,
                removed: false,
            };
            match sync_i {
                Some(i) => self.surface_sync[i] = rec,
                None => self.surface_sync.push(rec),
            }
        }
        changed
    }
}

impl crate::Viewer {
    /// Vertex `v` of mesh `k` (any shape: INFL by its number) at the
    /// cortical depth `surface_depth` between its white and pial, equivolume
    /// (W4); None without the pair.
    pub fn vertex_at_depth(&self, k: usize, v: usize) -> Option<[f64; 3]> {
        let (w, p) = crate::meshes::white_pial(&self.meshes, k)?;
        let (wm, pm) = (&self.meshes[w], &self.meshes[p]);
        let (a, b) = (*wm.chunk.positions.get(v)?, *pm.chunk.positions.get(v)?);
        // The vertex's areas: a third of each triangle round it.
        let area = |pos: &[[f32; 3]]| {
            let mut s = 0.0f64;
            for t in wm.chunk.indices.as_chunks::<3>().0 {
                if t.contains(&(v as u32)) {
                    let q = t.map(|i| pos[i as usize].map(f64::from));
                    let u: [f64; 3] = std::array::from_fn(|i| q[1][i] - q[0][i]);
                    let x: [f64; 3] = std::array::from_fn(|i| q[2][i] - q[0][i]);
                    let n = [u[1] * x[2] - u[2] * x[1], u[2] * x[0] - u[0] * x[2], u[0] * x[1] - u[1] * x[0]];
                    s += 0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() / 3.0;
                }
            }
            s
        };
        let d = crate::meshes::equivolume_depth(
            self.surface_depth.clamp(0.0, 1.0),
            area(&wm.chunk.positions),
            area(&pm.chunk.positions),
        );
        Some(std::array::from_fn(|i| {
            f64::from(a[i]) + d * (f64::from(b[i]) - f64::from(a[i]))
        }))
    }

    /// Where a click on the 3D surface at `p` puts the crosshair (W4): its
    /// vertex at the current depth when the surface has a white / pial
    /// pair, else as before.
    pub fn surface_click_point(&self, p: [f64; 3]) -> [f64; 3] {
        if let Some((k, v)) = self.surface_vertex_at(p)
            && let Some(q) = self.vertex_at_depth(k, v)
        {
            return q;
        }
        self.to_image_space(p)
    }

    /// The vertex of a white or pial surface nearest the crosshair, within
    /// 5 mm (W4: its ring in 3D); found once per crosshair.
    pub fn surface_mark(&self) -> Option<(usize, u32)> {
        let c = self.cursor;
        if let Some((at, m)) = *self.surface_mark.borrow()
            && at == c
        {
            return m;
        }
        let m = self
            .meshes
            .iter()
            .enumerate()
            .filter(|(_, m)| m.in_slices && m.placed() && crate::source3d::fs_kind(&m.file_name()).is_some())
            .filter_map(|(k, m)| m.nearest_vertex(c).map(|(v, d)| (k, v, d)))
            .filter(|x| x.2 < 5.0)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|x| (x.0, x.1 as u32));
        *self.surface_mark.borrow_mut() = Some((c, m));
        m
    }

    /// Where the ring of vertex `v` (of a mesh like `k`) shows in 3D: on
    /// every shown mesh of that hemisphere with its vertices.
    pub fn surface_mark_points(&self, k: usize, v: u32) -> Vec<[f64; 3]> {
        let n = self.meshes[k].vertices();
        let hemi = hemi_of_name(&self.meshes[k].file_name());
        self.meshes
            .iter()
            .filter(|m| m.visible && m.vertices() == n && hemi_of_name(&m.file_name()) == hemi && self.mesh_in_source(m))
            .filter_map(|m| m.chunk.positions.get(v as usize).map(|q| q.map(f64::from)))
            .collect()
    }

    /// Turn the 3D view to look at vertex `v` of mesh `k` from outside
    /// (along its normal on the shown shape of that hemisphere).
    pub fn face_vertex(&mut self, k: usize, v: u32) {
        let n = self.meshes[k].vertices();
        let hemi = hemi_of_name(&self.meshes[k].file_name());
        let shown = self
            .meshes
            .iter()
            .position(|m| m.visible && m.vertices() == n && hemi_of_name(&m.file_name()) == hemi && self.mesh_in_source(m))
            .unwrap_or(k);
        let Some(nr) = self.meshes[shown].chunk.normals.get(v as usize).copied() else {
            return;
        };
        let nr = nr.map(f64::from);
        let l = (nr[0] * nr[0] + nr[1] * nr[1] + nr[2] * nr[2]).sqrt();
        if l < 1e-9 {
            return;
        }
        let c = &mut self.surface.camera;
        c.yaw = nr[1].atan2(nr[0]);
        c.pitch = (nr[2] / l).clamp(-1.0, 1.0).asin();
        self.meshes_generation += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_or_sub_bricks() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(is_series(&s(&["TIME_SERIES"; 3]), &[], 3, false));
        assert!(!is_series(&s(&["NONE"; 3]), &s(&["a", "b", "c"]), 3, false));
        assert!(!is_series(&s(&["TTEST", "NONE"]), &[], 2, false));
        assert!(!is_series(&s(&["NONE"; 30]), &[], 30, true));
        assert!(is_series(&s(&["NONE"; 30]), &[], 30, false));
        assert!(!is_series(&[], &[], 12, false));
    }

    #[test]
    fn clustsim_reads_and_interpolates_as_ffs() {
        let meta = vec![(
            "ClustSim_bi-sided".to_string(),
            r#"{"pthr":[0.01,0.001],"athr":[0.1,0.05,0.01],"area_mm2":[[300,400,600],[100,150,250]],"acf":[0.5,3,10],"niter":1000}"#.to_string(),
        )];
        let t = &clustsim_tables(&meta)[0];
        assert_eq!(t.sided, "bi-sided");
        // On the grid: the tabulated α.
        assert!((t.alpha(0.001, 150.0).unwrap() - 0.05).abs() < 1e-9);
        // Bigger than every column: the strictest α (clamped).
        assert!((t.alpha(0.001, 1000.0).unwrap() - 0.01).abs() < 1e-9);
        assert_eq!(t.alpha(0.05, 100.0), None);
        assert_eq!(t.min_area(0.001, 0.05), Some(150.0));
        assert_eq!(t.min_area(0.0001, 0.05), Some(150.0));
        // Between rows, a power law: geometric mean at the log middle.
        let mid = t.min_area(10f64.powf(-2.5), 0.05).unwrap();
        assert!((mid - (400.0f64 * 150.0).sqrt()).abs() < 1e-6, "{mid}");
        // α looser than asked is never used: 0.07 takes the 0.05 column.
        assert_eq!(t.min_area(0.001, 0.07), Some(150.0));
        assert_eq!(t.min_area(0.001, 0.001), None);
    }

    #[test]
    fn clusters_join_along_edges_and_keep_signs_apart() {
        // A strip of four triangles: 0-1-2-3-4-5.
        let idx = [0, 1, 2, 1, 3, 2, 2, 3, 4, 3, 5, 4];
        let v = [3.0, 3.0, 3.0, -3.0, -3.0, 0.0];
        let area = [1.0; 6];
        let c = mesh_clusters(&v, 2.0, (true, true), &idx, &area);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].vertices.clone(), c[0].positive), (vec![0, 1, 2], true));
        assert_eq!((c[1].vertices.clone(), c[1].positive), (vec![3, 4], false));
        assert_eq!(mesh_clusters(&v, 2.0, (true, false), &idx, &area).len(), 1);
    }

    #[test]
    fn a_sphere_maps_onto_itself() {
        // An octahedron: every vertex lands on itself.
        let p = [[1.0, 0., 0.], [-1., 0., 0.], [0., 1., 0.], [0., -1., 0.], [0., 0., 1.], [0., 0., -1.]];
        let f = [[0, 2, 4], [2, 1, 4], [1, 3, 4], [3, 0, 4], [2, 0, 5], [1, 2, 5], [3, 1, 5], [0, 3, 5]];
        let q: Vec<[f32; 3]> = p.iter().map(|v: &[f32; 3]| v.map(|x| x * 100.0)).collect();
        let m = SphereMap::build(&q, &p, &f);
        let vals = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let got = m.apply(&vals, false);
        for (a, b) in got.iter().zip(vals) {
            assert!((a - b).abs() < 1e-4, "{got:?}");
        }
        assert_eq!(m.apply(&vals, true), vals);
        // Between: the face centre is the mean of its corners.
        let c = SphereMap::build(&[[1.0, 1.0, 1.0]], &p, &f);
        assert!((c.apply(&vals, false)[0] - 3.0).abs() < 1e-4);
    }

    #[test]
    fn p_of_a_z_and_a_t() {
        let z = StatOf::from_meta(None, None, "ZSCORE").unwrap();
        assert!((z.p_at(1.959964, true).unwrap() - 0.05).abs() < 1e-5);
        let t = StatOf::from_meta(Some("3"), Some("20"), "NONE").unwrap();
        assert!((t.p_at(2.085963, true).unwrap() - 0.05).abs() < 1e-4);
        assert_eq!(StatOf::from_meta(None, None, "NONE"), None);
    }

    /// Two nested octahedra (white inside pial): the ribbon is the shell
    /// between, each voxel owned by a vertex near it.
    #[test]
    fn the_ribbon_is_the_shell_between_white_and_pial() {
        let o = [[1.0f32, 0., 0.], [-1., 0., 0.], [0., 1., 0.], [0., -1., 0.], [0., 0., 1.], [0., 0., -1.]];
        let f: Vec<u32> = [[0, 2, 4], [2, 1, 4], [1, 3, 4], [3, 0, 4], [2, 0, 5], [1, 2, 5], [3, 1, 5], [0, 3, 5]]
            .concat();
        let c = 16.0f32;
        let white: Vec<[f32; 3]> = o.iter().map(|p| p.map(|x| c + 6.0 * x)).collect();
        let pial: Vec<[f32; 3]> = o.iter().map(|p| p.map(|x| c + 12.0 * x)).collect();
        let r = ribbon_voxels(&white, &pial, &f, [33, 33, 33], &vb_core::Affine::IDENTITY);
        assert!(!r.flat.is_empty());
        let at = |i: u32| [i % 33, (i / 33) % 33, i / (33 * 33)].map(|v| v as f32 - c);
        for (&i, &o_) in r.flat.iter().zip(&r.owner) {
            let p = at(i);
            let l1 = p[0].abs() + p[1].abs() + p[2].abs();
            assert!(l1 > 6.0 - 1e-3 && l1 < 12.0 + 1e-3, "{p:?} is not in the shell");
            // Owned by the corner of its octant's face that it leans to.
            let k = o_ as usize;
            let axis = (0..3).find(|&a| o[k][a] != 0.0).unwrap();
            assert!(p[axis] * o[k][axis] >= 0.0, "{p:?} owned by {k}");
        }
        // The centre and the far corner are outside.
        let centre = 16 + 33 * (16 + 33 * 16);
        assert!(!r.flat.contains(&centre));
        assert!(!r.flat.contains(&0));
    }

    /// A FreeSurfer surface file: an octahedron of radius `r` about `c`.
    fn octahedron(path: &Path, c: [f32; 3], r: f32) {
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

    /// The SurfStats workflow on a synthetic hemisphere: an ffs bucket
    /// finds its mesh by fingerprint, opens as sub-bricks, lies on the
    /// slices in the ribbon, clusters on the mesh, and keeps one threshold.
    #[test]
    fn a_bucket_on_its_mesh_on_the_slices_with_one_threshold() {
        let dir = std::env::temp_dir().join(format!("vb-surfstats-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut v = crate::viewer::tests::viewer();
        let d = v.image.dims().0;
        let c = v.image.affine().apply(d.map(|x| f64::from(x) / 2.0)).map(|x| x as f32);
        let (w, p) = (dir.join("lh.white"), dir.join("lh.pial"));
        octahedron(&w, c, 6.0);
        octahedron(&p, c, 12.0);
        for f in [&w, &p] {
            v.meshes.push(MeshLayer::open(f).unwrap());
        }
        let fp = fingerprint_of(&v.meshes[0]);
        let col = |name: &str, code: &str, vals: &str| {
            format!(
                r#"<DataArray Intent="NIFTI_INTENT_NONE" DataType="NIFTI_TYPE_FLOAT32" Encoding="ASCII"><MetaData><MD><Name>Name</Name><Value>{name}</Value></MD>{code}</MetaData><Data>{vals}</Data></DataArray>"#
            )
        };
        let gii = format!(
            r#"<GIFTI><MetaData><MD><Name>mesh_fingerprint</Name><Value>{fp}</Value></MD></MetaData>{}{}</GIFTI>"#,
            col("A#0_Coef", "", "1 1 1 1 1 -1"),
            col("A#0_Tstat", "<MD><Name>StatCode</Name><Value>3</Value></MD><MD><Name>StatParams</Name><Value>20</Value></MD>", "5 5 5 5 5 -5"),
        );
        let map = dir.join("lh.stats.func.gii");
        std::fs::write(&map, gii).unwrap();
        let g = vb_mesh::gifti::read_gifti(&map).unwrap();
        let head = MapHead::of_gifti("lh.stats.func.gii", &g);
        assert_eq!(head.fingerprint.as_deref(), Some(fp.as_str()));
        let k = pick_mesh(&v.meshes, &head).ok().unwrap().mesh();
        v.meshes[k].load_map(&map).unwrap();
        let s = &v.meshes[k].stats[0];
        assert!(!s.series, "named columns are sub-bricks");
        assert_eq!((s.frame, s.frame_name(0).as_str()), (1, "A#0_Coef"), "opens on the statistic");
        // Colour the coefficient, cut by the t.
        let s = &mut v.meshes[k].stats[0];
        s.set_colour(0);
        s.set_cut(1);
        s.threshold = 3.0;
        assert!(v.sync_surface_slices());
        let l = v.overlays.last().unwrap();
        assert!(l.on_mesh.is_some() && l.on.is_some(), "a ribbon layer, cut by the t");
        assert!(l.volume.data.iter().any(|&x| x == 1.0), "the coefficient in the ribbon");
        let cl = l.cutter().clusters();
        assert_eq!(cl.len(), 2, "positive and negative apart");
        assert!(cl[0].area.unwrap() > 0.0 && cl[0].hemi.as_deref() == Some("lh"));
        // One threshold: moved on the slices, the surface follows.
        let i = v.overlays.len() - 1;
        v.overlays[i].cutter_mut().style.threshold = 6.0;
        v.sync_surface_slices();
        assert_eq!(v.meshes[k].stats[0].threshold, 6.0);
        std::fs::remove_dir_all(&dir).ok();
    }
}
