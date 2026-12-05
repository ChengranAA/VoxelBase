//! A volume read across the cortical ribbon (board SurfStats 03 A): every
//! vertex carries its white and pial points (scanner mm) and areas; a
//! colour is read at equivolume depths between them, the values combined,
//! thresholded as on the slices and looked up in the layer's colours. On
//! the graphics card this happens for every pixel (`gpu.wgsl`, `ribbon`),
//! the white and pial points interpolated across each triangle, so a fine
//! volume shows its own voxels on a coarse or inflated mesh; on the CPU it
//! happens per vertex, which is also the reference the card is held to.

use std::sync::Arc;

use vb_core::{Affine, Volume};

/// The volume fractions read across the ribbon: the centres of five
/// equivolume bins, as ffs_autoproc samples a surface target.
pub const DEPTHS: [f32; 5] = [0.1, 0.3, 0.5, 0.7, 0.9];

/// Colours in the lookup table, over `-lut_max ..= lut_max`.
pub const LUT_N: usize = 1024;

/// A volume to read in mm.
#[derive(Clone)]
pub struct Grid {
    pub volume: Arc<Volume<f32>>,
    /// Read the nearest voxel (masks, labels, a layer's own values), not
    /// blended.
    pub nearest: bool,
    /// World mm → voxel.
    pub inv: Affine,
}

impl Grid {
    pub fn new(volume: Arc<Volume<f32>>, nearest: bool) -> Option<Grid> {
        let inv = volume.affine.inverse()?;
        Some(Grid { volume, nearest, inv })
    }

    /// The value at world `p`; None outside the grid.
    pub fn at(&self, p: [f64; 3]) -> Option<f32> {
        let c = self.inv.apply(p);
        let d = self.volume.dims.0;
        let get = |v: [u32; 3]| self.volume.data[self.volume.dims.index(v)];
        if self.nearest {
            let v = c.map(f64::round);
            if (0..3).any(|a| v[a] < 0.0 || v[a] >= d[a] as f64) {
                return None;
            }
            return Some(get(v.map(|x| x as u32)));
        }
        if (0..3).any(|a| c[a] < -0.5 || c[a] > d[a] as f64 - 0.5) {
            return None;
        }
        let base = [0, 1, 2].map(|a| c[a].floor().clamp(0.0, (d[a] - 1) as f64));
        let w = [0, 1, 2].map(|a| (c[a] - base[a]).clamp(0.0, 1.0) as f32);
        let mut acc = 0.0;
        for k in 0..2u32 {
            for j in 0..2u32 {
                for i in 0..2u32 {
                    let f = [i, j, k];
                    let wt: f32 = (0..3)
                        .map(|a| if f[a] == 1 { w[a] } else { 1.0 - w[a] })
                        .product();
                    if wt > 0.0 {
                        let v = [0, 1, 2].map(|a| (base[a] as u32 + f[a]).min(d[a] - 1));
                        acc += wt * get(v);
                    }
                }
            }
        }
        Some(acc)
    }
}

/// Which values pass: past `threshold` in size, of the allowed sign.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Test {
    pub threshold: f32,
    pub positive: bool,
    pub negative: bool,
}

impl Test {
    pub fn passes(&self, v: f32) -> bool {
        v.is_finite()
            && ((v > 0.0 && self.positive) || (v < 0.0 && self.negative))
            && v.abs() >= self.threshold
    }
}

/// How the depths read become one value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Combine {
    #[default]
    Mean,
    /// The value farthest from 0, its sign kept.
    Max,
    Median,
}

impl Combine {
    /// One value from those read (None when none was read).
    pub fn of(self, mut xs: Vec<f32>) -> Option<f32> {
        if xs.is_empty() {
            return None;
        }
        Some(match self {
            Combine::Mean => xs.iter().sum::<f32>() / xs.len() as f32,
            Combine::Max => xs
                .into_iter()
                .fold(0.0, |m: f32, x| if x.abs() > m.abs() { x } else { m }),
            Combine::Median => {
                xs.sort_by(f32::total_cmp);
                let n = xs.len();
                if n % 2 == 1 {
                    xs[n / 2]
                } else {
                    0.5 * (xs[n / 2 - 1] + xs[n / 2])
                }
            }
        })
    }

    pub fn next(self) -> Combine {
        match self {
            Combine::Mean => Combine::Max,
            Combine::Max => Combine::Median,
            Combine::Median => Combine::Mean,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Combine::Mean => "MEAN",
            Combine::Max => "MAX",
            Combine::Median => "MEDIAN",
        }
    }

    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    pub(crate) fn code(self) -> u32 {
        match self {
            Combine::Mean => 0,
            Combine::Max => 1,
            Combine::Median => 2,
        }
    }
}

/// One mesh's ribbon: per vertex, its white and pial points (scanner mm)
/// and the area around it on each.
#[derive(Clone, Debug, Default)]
pub struct RibbonMesh {
    pub white: Vec<[f32; 3]>,
    pub pial: Vec<[f32; 3]>,
    pub white_area: Vec<f32>,
    pub pial_area: Vec<f32>,
}

/// The depth (white 0 … pial 1) enclosing volume fraction `alpha`, the
/// area varying linearly from white to pial (Waehnert et al. 2014, per
/// vertex as pycortex and ffs do): in a crown the mid-volume point sits
/// nearer pial, in a fundus nearer white.
pub fn equivolume_depth(alpha: f64, white_area: f64, pial_area: f64) -> f64 {
    let delta = pial_area - white_area;
    if delta.abs() <= 1e-4 * (white_area + pial_area).max(1e-12) {
        return alpha;
    }
    let root = ((1.0 - alpha) * white_area * white_area + alpha * pial_area * pial_area)
        .max(0.0)
        .sqrt();
    ((root - white_area) / delta).clamp(0.0, 1.0)
}

/// A third of each incident triangle's area, per vertex (mm²).
pub fn vertex_areas(positions: &[[f32; 3]], indices: &[u32]) -> Vec<f32> {
    let mut out = vec![0.0f64; positions.len()];
    for t in indices.as_chunks::<3>().0 {
        let p = |i: u32| positions[i as usize].map(f64::from);
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let third = 0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() / 3.0;
        for &i in t {
            out[i as usize] += third;
        }
    }
    out.into_iter().map(|a| a as f32).collect()
}

impl RibbonMesh {
    /// From a white and a pial mesh of the same vertices and triangles.
    pub fn new(white: &[[f32; 3]], pial: &[[f32; 3]], indices: &[u32]) -> RibbonMesh {
        RibbonMesh {
            white: white.to_vec(),
            pial: pial.to_vec(),
            white_area: vertex_areas(white, indices),
            pial_area: vertex_areas(pial, indices),
        }
    }

    /// The points vertex `i` reads at, depths `DEPTHS[layers]`.
    pub fn points(&self, i: usize, layers: (usize, usize)) -> Vec<[f64; 3]> {
        let (a, b) = (self.white[i].map(f64::from), self.pial[i].map(f64::from));
        let (aw, ap) = (f64::from(self.white_area[i]), f64::from(self.pial_area[i]));
        DEPTHS[layers.0.min(DEPTHS.len() - 1)..=layers.1.min(DEPTHS.len() - 1)]
            .iter()
            .map(|al| {
                let d = equivolume_depth(f64::from(*al), aw, ap);
                std::array::from_fn(|k| a[k] + d * (b[k] - a[k]))
            })
            .collect()
    }
}

/// What a ribbon shows and how (one layer: its values, the layer hanging
/// under it, MIN, its colours).
#[derive(Clone)]
pub struct Ribbon {
    /// Changes whenever anything below does (the card uploads again).
    pub key: u64,
    /// By the index of the chunk drawn; None: drawn in its own colours.
    pub meshes: Vec<Option<Arc<RibbonMesh>>>,
    /// The layer's own values and which pass.
    pub value: Grid,
    pub own: Test,
    /// The layer hanging under it (cutting or limiting): read, combined
    /// and tested the same way; where it does not pass, nothing shows.
    pub hang: Option<(Grid, Test)>,
    /// MIN: big enough clusters are > 0.5 here (nearest), at the middle
    /// depth read.
    pub kept: Option<Grid>,
    /// First and last of `DEPTHS` read.
    pub layers: (usize, usize),
    pub combine: Combine,
    /// The colour of a value that passes, over `-lut_max ..= lut_max`
    /// (`LUT_N` entries; past the ends the ends).
    pub lut: Vec<[u8; 3]>,
    pub lut_max: f32,
    /// The CPU's colours per chunk, made once for this ribbon.
    pub cpu: CpuColours,
}

/// Per mesh (by where its points are), every vertex's colour across the
/// ribbon (the CPU's way), made the first time it is asked for.
#[derive(Clone, Default)]
pub struct CpuColours(Arc<std::sync::Mutex<std::collections::HashMap<usize, VertexColours>>>);

/// Every vertex's colour across the ribbon; None where it does not show.
pub type VertexColours = Arc<Vec<Option<[u8; 3]>>>;

impl Ribbon {
    /// The colour at `pts` (one point per depth read), or None where the
    /// layer does not show.
    pub fn colour(&self, pts: &[[f64; 3]]) -> Option<[u8; 3]> {
        let mid = *pts.get(pts.len() / 2)?;
        if let Some((g, t)) = &self.hang {
            let c = self.combine.of(pts.iter().filter_map(|p| g.at(*p)).collect())?;
            if !t.passes(c) {
                return None;
            }
        }
        let x = self
            .combine
            .of(pts.iter().filter_map(|p| self.value.at(*p)).collect())?;
        if !self.own.passes(x) {
            return None;
        }
        if let Some(k) = &self.kept
            && !k.at(mid).is_some_and(|v| v > 0.5)
        {
            return None;
        }
        Some(self.lookup(x))
    }

    pub fn lookup(&self, x: f32) -> [u8; 3] {
        let n = self.lut.len().max(1);
        let t = (x / self.lut_max.abs().max(1e-12)) * 0.5 + 0.5;
        let i = (t * (n - 1) as f32).round().clamp(0.0, (n - 1) as f32) as usize;
        self.lut.get(i).copied().unwrap_or([255, 255, 255])
    }

    /// Vertex `i` of chunk `k`, read across its ribbon (the CPU's way).
    pub fn vertex_colour(&self, k: usize, i: usize) -> Option<[u8; 3]> {
        let m = self.meshes.get(k)?.as_ref()?;
        (i < m.white.len()).then(|| self.colour(&m.points(i, self.layers)))?
    }

    /// Every vertex of chunk `k` (None: no ribbon there), kept.
    pub fn vertex_colours(&self, k: usize) -> Option<VertexColours> {
        use rayon::prelude::*;
        let m = self.meshes.get(k)?.as_ref()?;
        let id = Arc::as_ptr(m) as usize;
        let mut cache = self.cpu.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = cache.get(&id) {
            return Some(c.clone());
        }
        let c: VertexColours = Arc::new(
            (0..m.white.len())
                .into_par_iter()
                .map(|i| self.colour(&m.points(i, self.layers)))
                .collect(),
        );
        cache.insert(id, c.clone());
        Some(c)
    }
}
