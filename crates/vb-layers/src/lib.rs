//! Cortical depth and layers from a rim segmentation, computed incrementally.
//!
//! Input is a LAYNII-style rim: `outer` (CSF/pial border), `inner` (WM
//! border) and `gm` (grey matter between them). For every GM voxel:
//!
//! * `d_in`, `d_out`: geodesic distance (mm, 26-neighbourhood, through GM
//!   only) to the nearest inner / outer border voxel, capped at
//!   [`LayerParams::max_thickness_mm`];
//! * equidistant depth `ρ = d_in / (d_in + d_out)`: 0 at the WM border,
//!   1 at the CSF border;
//! * equivolume depth (Waehnert et al. 2014, area varying linearly across
//!   the cortex): `α = (2·a_in·ρ + (a_out − a_in)·ρ²) / (a_in + a_out)`,
//!   where `a_in`, `a_out` are local inner/outer surface areas. They are
//!   estimated from territories: the number of GM voxels whose nearest
//!   inner (outer) border voxel is the same one is inversely proportional
//!   to the local inner (outer) area, so `a_out / a_in = n_in / n_out`
//!   (smoothed over neighbouring border voxels).
//!
//! Layers are `1..=n`, layer 1 next to the WM border.
//!
//! **Incremental**: a voxel's result depends only on data within
//! `max_thickness` (equidistant) or `2·max_thickness` (equivolume) plus 2 voxels, and ties are broken by source index, so
//! recomputing a box around edited bricks (with that margin) gives exactly
//! the same values as a full recompute. [`LayerField::update`] does this.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use vb_core::{
    Affine, BRICK_SIZE, BRICK_VOXELS, BrickCoord, Dims, LabelSource, SEQUENTIAL_LABEL_BASE, Voxel,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Equidistant,
    Equivolume,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerParams {
    pub layers: u16,
    pub method: Method,
    /// Distances beyond this are not followed (thicker "cortex" gets no layers).
    pub max_thickness_mm: f64,
    pub outer: u16,
    pub inner: u16,
    pub gm: u16,
    /// More labels layered with `gm` (0: none), e.g. both hemispheres.
    pub gm_more: [u16; 3],
    /// More labels of the inner boundary with `inner` (0: none).
    pub inner_more: [u16; 3],
    /// Every other label, background too, is the outer boundary (any
    /// segmentation; `outer` is then unused). Off: only `outer` is (rim).
    pub outer_rest: bool,
}

/// What a label is to the layering: outside, inner boundary, grey matter
/// (0: none of these).
const C_OUT: u16 = 1;
const C_IN: u16 = 2;
const C_GM: u16 = 3;

impl LayerParams {
    /// Whether label `l` is layered.
    pub fn is_gm(&self, l: u16) -> bool {
        l != 0 && (l == self.gm || self.gm_more.contains(&l))
    }

    /// Whether label `l` is the inner boundary.
    pub fn is_inner(&self, l: u16) -> bool {
        l != 0 && (l == self.inner || self.inner_more.contains(&l))
    }

    /// The labels layered, `gm` first.
    pub fn gm_labels(&self) -> Vec<u16> {
        std::iter::once(self.gm)
            .chain(self.gm_more.iter().copied().filter(|&l| l != 0))
            .collect()
    }

    /// `l` as the layering sees it (C_OUT, C_IN, C_GM or 0).
    fn class(&self, l: u16) -> u16 {
        if self.is_gm(l) {
            C_GM
        } else if self.is_inner(l) {
            C_IN
        } else if self.outer_rest || (l != 0 && l == self.outer) {
            C_OUT
        } else {
            0
        }
    }
}

impl Default for LayerParams {
    fn default() -> Self {
        Self {
            layers: 6,
            method: Method::Equivolume,
            max_thickness_mm: 6.0,
            outer: 1,
            inner: 2,
            gm: 3,
            gm_more: [0; 3],
            inner_more: [0; 3],
            outer_rest: false,
        }
    }
}

/// Per-voxel result for GM voxels reached from both borders.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Depth {
    pub d_in: f32,
    pub d_out: f32,
    pub equidistant: f32,
    pub equivolume: f32,
    pub layer: u16,
}

/// Sparse bricked layer and depth maps.
pub struct LayerField {
    dims: Dims,
    affine: Affine,
    params: LayerParams,
    layers: HashMap<BrickCoord, Box<[u16]>>,
    depth: HashMap<BrickCoord, Box<[f32]>>,
    /// Local cortical thickness `d_in + d_out` (mm) at GM voxels.
    thickness: HashMap<BrickCoord, Box<[f32]>>,
}

/// A brick's new layers, depth and thickness.
type BrickResult = (BrickCoord, Box<[u16]>, Box<[f32]>, Box<[f32]>);

const N26: usize = 26;

fn neighbours(spacing: [f64; 3]) -> [([i64; 3], f64); N26] {
    let mut out = [([0i64; 3], 0.0); N26];
    let mut i = 0;
    for dz in -1i64..=1 {
        for dy in -1i64..=1 {
            for dx in -1i64..=1 {
                if (dx, dy, dz) != (0, 0, 0) {
                    let l = ((dx as f64 * spacing[0]).powi(2)
                        + (dy as f64 * spacing[1]).powi(2)
                        + (dz as f64 * spacing[2]).powi(2))
                    .sqrt();
                    out[i] = ([dx, dy, dz], l);
                    i += 1;
                }
            }
        }
    }
    out
}

/// A box of voxels `[lo, hi)` with dense scratch arrays.
struct Region {
    lo: [u32; 3],
    size: [usize; 3],
}

impl Region {
    fn len(&self) -> usize {
        self.size[0] * self.size[1] * self.size[2]
    }
    fn index(&self, v: [i64; 3]) -> Option<usize> {
        let l = [0, 1, 2].map(|a| v[a] - self.lo[a] as i64);
        if (0..3).all(|a| l[a] >= 0 && (l[a] as usize) < self.size[a]) {
            Some(l[0] as usize + self.size[0] * (l[1] as usize + self.size[1] * l[2] as usize))
        } else {
            None
        }
    }
    fn voxel(&self, i: usize) -> Voxel {
        let x = i % self.size[0];
        let y = (i / self.size[0]) % self.size[1];
        let z = i / (self.size[0] * self.size[1]);
        [
            self.lo[0] + x as u32,
            self.lo[1] + y as u32,
            self.lo[2] + z as u32,
        ]
    }
}

/// Multi-source geodesic distance through GM from all voxels labelled
/// `source`, capped. Ties are broken by the source's global index so the
/// result does not depend on the region.
fn distances(
    r: &Region,
    labels: &[u16],
    source: u16,
    gm: u16,
    cap: f64,
    nb: &[([i64; 3], f64); N26],
    dims: Dims,
) -> (Vec<f64>, Vec<u64>) {
    let n = r.len();
    let mut dist = vec![f64::INFINITY; n];
    let mut src = vec![u64::MAX; n];
    let mut heap = BinaryHeap::new();
    for i in 0..n {
        if labels[i] == source {
            let g = dims.index(r.voxel(i)) as u64;
            dist[i] = 0.0;
            src[i] = g;
            heap.push(Reverse((0u64, g, i)));
        }
    }
    while let Some(Reverse((dbits, s, i))) = heap.pop() {
        let d = f64::from_bits(dbits);
        if d > dist[i] || (d == dist[i] && s > src[i]) {
            continue;
        }
        let v = r.voxel(i).map(|x| x as i64);
        for &(o, len) in nb {
            let Some(j) = r.index([v[0] + o[0], v[1] + o[1], v[2] + o[2]]) else {
                continue;
            };
            if labels[j] != gm {
                continue;
            }
            let nd = d + len;
            if nd > cap {
                continue;
            }
            if nd < dist[j] || (nd == dist[j] && s < src[j]) {
                dist[j] = nd;
                src[j] = s;
                heap.push(Reverse((nd.to_bits(), s, j)));
            }
        }
    }
    (dist, src)
}

/// Mean territory size over a border voxel and its border neighbours that
/// have a territory (smooths voxel-level noise).
fn smoothed(counts: &HashMap<u64, u32>, g: u64, dims: Dims) -> f64 {
    let [nx, ny, _] = dims.0.map(|d| d as u64);
    let v = [g % nx, (g / nx) % ny, g / (nx * ny)].map(|x| x as i64);
    let (mut sum, mut n) = (0f64, 0u32);
    for dz in -1i64..=1 {
        for dy in -1i64..=1 {
            for dx in -1i64..=1 {
                let q = [v[0] + dx, v[1] + dy, v[2] + dz];
                if !dims.contains(q) {
                    continue;
                }
                let k = q[0] as u64 + nx * (q[1] as u64 + ny * q[2] as u64);
                if let Some(&c) = counts.get(&k) {
                    sum += c as f64;
                    n += 1;
                }
            }
        }
    }
    if n == 0 { 1.0 } else { sum / n as f64 }
}

/// Volume fraction below equidistant depth `rho` when the area grows
/// linearly from `a_in` to `a_out` across the cortex.
pub fn equivolume(rho: f64, a_in: f64, a_out: f64) -> f64 {
    let s = a_in + a_out;
    if s <= 0.0 {
        return rho;
    }
    ((2.0 * a_in * rho + (a_out - a_in) * rho * rho) / s).clamp(0.0, 1.0)
}

impl LayerField {
    pub fn new(dims: Dims, affine: Affine, params: LayerParams) -> Self {
        Self {
            dims,
            affine,
            params,
            layers: HashMap::new(),
            depth: HashMap::new(),
            thickness: HashMap::new(),
        }
    }

    pub fn params(&self) -> LayerParams {
        self.params
    }

    /// Change parameters; the caller must recompute ([`LayerField::compute_all`]).
    pub fn set_params(&mut self, params: LayerParams) {
        self.params = params;
    }

    pub fn dims(&self) -> Dims {
        self.dims
    }

    /// Layer at `v` (1..=n), 0 if none.
    pub fn layer(&self, v: Voxel) -> u16 {
        self.layers
            .get(&BrickCoord::of(v))
            .map_or(0, |b| b[BrickCoord::local_index(v)])
    }

    /// Equidistant (or equivolume, per params) depth in [0, 1] at `v`.
    pub fn depth(&self, v: Voxel) -> Option<f32> {
        let d = self.depth.get(&BrickCoord::of(v))?[BrickCoord::local_index(v)];
        d.is_finite().then_some(d)
    }

    /// Local cortical thickness at GM voxel `v`, mm: the sum of its
    /// geodesic distances to the inner and outer borders.
    pub fn thickness(&self, v: Voxel) -> Option<f32> {
        let t = self.thickness.get(&BrickCoord::of(v))?[BrickCoord::local_index(v)];
        t.is_finite().then_some(t)
    }

    /// Thickness near `v`: at `v`, else the median of GM voxels within one
    /// voxel (surface points lie on border voxels, not in GM).
    pub fn thickness_near(&self, v: Voxel) -> Option<f32> {
        if let Some(t) = self.thickness(v) {
            return Some(t);
        }
        let mut found = Vec::new();
        for dz in -1i64..=1 {
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let n = [v[0] as i64 + dx, v[1] as i64 + dy, v[2] as i64 + dz];
                    if self.dims.contains(n)
                        && let Some(t) = self.thickness(n.map(|x| x as u32))
                    {
                        found.push(t);
                    }
                }
            }
        }
        if found.is_empty() {
            return None;
        }
        let mid = found.len() / 2;
        Some(*found.select_nth_unstable_by(mid, f32::total_cmp).1)
    }

    /// How far (voxels) a label change can influence results: distances
    /// reach `max_thickness`; equivolume territories reach twice that, plus
    /// the one-voxel territory smoothing.
    fn margin_voxels(&self) -> u32 {
        let min_sp = self
            .affine
            .spacing()
            .iter()
            .cloned()
            .fold(f64::INFINITY, f64::min);
        let reach = match self.params.method {
            Method::Equidistant => self.params.max_thickness_mm,
            Method::Equivolume => 2.0 * self.params.max_thickness_mm,
        };
        (reach / min_sp).ceil() as u32 + 2
    }

    /// Recompute everything, tile by tile (bricks plus the dependency
    /// margin), so scratch memory stays bounded however large the volume;
    /// tiles without grey matter are skipped. Tiles run in parallel on all
    /// cores. Gives the same result as one box over the whole volume.
    /// Returns the bricks whose layers changed.
    pub fn compute_all(&mut self, labels: &(dyn LabelSource + Sync)) -> BTreeSet<BrickCoord> {
        self.compute_all_with(labels, &|_, _| {}, None)
            .expect("not cancelled")
    }

    /// [`LayerField::compute_all`] reporting `(tiles done, tiles)` as it
    /// goes, from any worker thread. Returns `None`, leaving the field
    /// unchanged, if `cancel` is set before the end.
    pub fn compute_all_with(
        &mut self,
        labels: &(dyn LabelSource + Sync),
        progress: &(dyn Fn(usize, usize) + Sync),
        cancel: Option<&AtomicBool>,
    ) -> Option<BTreeSet<BrickCoord>> {
        // VOXELBASE_THREADS caps the workers (1 = the old serial path).
        let threads = std::env::var("VOXELBASE_THREADS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| n > 0)
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()));
        // Smaller tiles recompute more margin but keep every core busy and
        // scratch memory per thread small.
        let tile = if threads > 1 {
            2 * BRICK_SIZE
        } else {
            4 * BRICK_SIZE
        };
        let d = self.dims.0;
        let mut tiles = Vec::new();
        for tz in (0..d[2]).step_by(tile as usize) {
            for ty in (0..d[1]).step_by(tile as usize) {
                for tx in (0..d[0]).step_by(tile as usize) {
                    tiles.push([tx, ty, tz]);
                }
            }
        }
        let total = tiles.len();
        let next = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        let out: Mutex<Vec<BrickResult>> = Mutex::new(Vec::new());
        let m = self.margin_voxels();
        // A fresh field: tiles never read old results.
        let fresh = LayerField::new(self.dims, self.affine, self.params);
        let work = || {
            let mut buf = vec![0u16; BRICK_VOXELS];
            loop {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    return;
                }
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(&wlo) = tiles.get(i) else { return };
                let whi = [0, 1, 2].map(|a| (wlo[a] + tile).min(d[a]));
                if fresh.has_gm(labels, wlo, whi, &mut buf) {
                    let clo = wlo.map(|x| x.saturating_sub(m));
                    let chi = [0, 1, 2].map(|a| (whi[a] + m).min(d[a]));
                    let r = fresh.tile_bricks(labels, clo, chi, wlo, whi);
                    out.lock().unwrap().extend(r);
                }
                progress(done.fetch_add(1, Ordering::Relaxed) + 1, total);
            }
        };
        std::thread::scope(|sc| {
            for _ in 1..threads.min(total.max(1)) {
                sc.spawn(work);
            }
            work();
        });
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return None;
        }
        let mut changed: BTreeSet<BrickCoord> = self.layers.keys().copied().collect();
        self.layers.clear();
        self.depth.clear();
        self.thickness.clear();
        changed.extend(self.apply(out.into_inner().unwrap()));
        Some(changed)
    }

    /// Whether `[wlo, whi)` holds any grey matter.
    fn has_gm(
        &self,
        labels: &dyn LabelSource,
        wlo: [u32; 3],
        whi: [u32; 3],
        buf: &mut [u16],
    ) -> bool {
        for bz in wlo[2] / BRICK_SIZE..whi[2].div_ceil(BRICK_SIZE) {
            for by in wlo[1] / BRICK_SIZE..whi[1].div_ceil(BRICK_SIZE) {
                for bx in wlo[0] / BRICK_SIZE..whi[0].div_ceil(BRICK_SIZE) {
                    labels.copy_brick(BrickCoord([bx, by, bz]), buf);
                    if buf.iter().any(|&l| self.params.is_gm(l)) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Reference: everything in one box (unbounded scratch memory).
    #[doc(hidden)]
    pub fn compute_all_untiled(&mut self, labels: &dyn LabelSource) -> BTreeSet<BrickCoord> {
        let [nx, ny, nz] = self.dims.0;
        let r = self.tile_bricks(labels, [0, 0, 0], [nx, ny, nz], [0, 0, 0], [nx, ny, nz]);
        self.apply(r)
    }

    /// Recompute around `dirty` bricks (of the label volume) after an edit.
    /// Returns the bricks whose layers changed.
    pub fn update(
        &mut self,
        labels: &dyn LabelSource,
        dirty: &BTreeSet<BrickCoord>,
    ) -> BTreeSet<BrickCoord> {
        let mut changed = BTreeSet::new();
        if dirty.is_empty() {
            return changed;
        }
        // One box around all dirty bricks (strokes are local).
        let mut lo = [u32::MAX; 3];
        let mut hi = [0u32; 3];
        for c in dirty {
            let o = c.origin();
            for a in 0..3 {
                lo[a] = lo[a].min(o[a]);
                hi[a] = hi[a].max((o[a] + BRICK_SIZE).min(self.dims.0[a]));
            }
        }
        // Voxels whose result can change: within the dependency radius of an edit.
        let m = self.margin_voxels();
        let wlo = lo.map(|x| x.saturating_sub(m));
        let whi = [0, 1, 2].map(|a| (hi[a] + m).min(self.dims.0[a]));
        // ...and everything they depend on.
        let clo = wlo.map(|x| x.saturating_sub(m));
        let chi = [0, 1, 2].map(|a| (whi[a] + m).min(self.dims.0[a]));
        let r = self.tile_bricks(labels, clo, chi, wlo, whi);
        changed.extend(self.apply(r));
        changed
    }

    /// Store brick results; returns the bricks whose layers changed.
    fn apply(&mut self, results: Vec<BrickResult>) -> BTreeSet<BrickCoord> {
        let mut changed = BTreeSet::new();
        for (c, lay, dep, thick) in results {
            let before = self.layers.get(&c);
            let same = match before {
                Some(b) => **b == *lay,
                None => lay.iter().all(|&l| l == 0),
            };
            if !same {
                changed.insert(c);
            }
            if lay.iter().all(|&l| l == 0) {
                self.layers.remove(&c);
                self.depth.remove(&c);
                self.thickness.remove(&c);
            } else {
                self.layers.insert(c, lay);
                self.depth.insert(c, dep);
                self.thickness.insert(c, thick);
            }
        }
        changed
    }

    /// Compute in `[clo, chi)`; return the new contents of the bricks of
    /// `[wlo, whi)` (voxels of those bricks outside the box keep their
    /// current values). Reads `self` only, so tiles can run in parallel.
    fn tile_bricks(
        &self,
        labels: &dyn LabelSource,
        clo: [u32; 3],
        chi: [u32; 3],
        wlo: [u32; 3],
        whi: [u32; 3],
    ) -> Vec<BrickResult> {
        let p = self.params;
        let r = Region {
            lo: clo,
            size: [0, 1, 2].map(|a| (chi[a] - clo[a]) as usize),
        };
        let n = r.len();
        // Labels as the layering sees them; with `outer_rest` unlabelled
        // voxels are outside too.
        let mut lab = vec![p.class(0); n];
        // Read labels brick by brick.
        let mut buf = vec![0u16; BRICK_VOXELS];
        let blo = clo.map(|x| x / BRICK_SIZE);
        let bhi = chi.map(|x| x.div_ceil(BRICK_SIZE));
        for bz in blo[2]..bhi[2] {
            for by in blo[1]..bhi[1] {
                for bx in blo[0]..bhi[0] {
                    let c = BrickCoord([bx, by, bz]);
                    labels.copy_brick(c, &mut buf);
                    let o = c.origin();
                    for (li, &l) in buf.iter().enumerate() {
                        if l == 0 {
                            continue;
                        }
                        let s = BRICK_SIZE as usize;
                        let v = [
                            o[0] + (li % s) as u32,
                            o[1] + ((li / s) % s) as u32,
                            o[2] + (li / (s * s)) as u32,
                        ];
                        if let Some(i) = r.index(v.map(|x| x as i64)) {
                            lab[i] = p.class(l);
                        }
                    }
                }
            }
        }

        let nb = neighbours(self.affine.spacing());
        let cap = p.max_thickness_mm;
        let (d_in, s_in) = distances(&r, &lab, C_IN, C_GM, cap, &nb, self.dims);
        let (d_out, s_out) = distances(&r, &lab, C_OUT, C_GM, cap, &nb, self.dims);

        let mut n_in: HashMap<u64, u32> = HashMap::new();
        let mut n_out: HashMap<u64, u32> = HashMap::new();
        if p.method == Method::Equivolume {
            for i in 0..n {
                if lab[i] == C_GM && d_in[i].is_finite() && d_out[i].is_finite() {
                    *n_in.entry(s_in[i]).or_default() += 1;
                    *n_out.entry(s_out[i]).or_default() += 1;
                }
            }
        }

        // Results for the bricks of [wlo, whi).
        let mut out = Vec::new();
        let wblo = wlo.map(|x| x / BRICK_SIZE);
        let wbhi = whi.map(|x| x.div_ceil(BRICK_SIZE));
        for bz in wblo[2]..wbhi[2] {
            for by in wblo[1]..wbhi[1] {
                for bx in wblo[0]..wbhi[0] {
                    let c = BrickCoord([bx, by, bz]);
                    let mut lay = self.layers.get(&c).map_or_else(
                        || vec![0u16; BRICK_VOXELS].into_boxed_slice(),
                        |b| b.clone(),
                    );
                    let mut dep = self.depth.get(&c).map_or_else(
                        || vec![f32::NAN; BRICK_VOXELS].into_boxed_slice(),
                        |b| b.clone(),
                    );
                    let mut thick = self.thickness.get(&c).map_or_else(
                        || vec![f32::NAN; BRICK_VOXELS].into_boxed_slice(),
                        |b| b.clone(),
                    );
                    let o = c.origin();
                    for z in 0..BRICK_SIZE {
                        for y in 0..BRICK_SIZE {
                            for x in 0..BRICK_SIZE {
                                let v = [o[0] + x, o[1] + y, o[2] + z];
                                if (0..3).any(|a| v[a] < wlo[a] || v[a] >= whi[a]) {
                                    continue;
                                }
                                let li = (x + BRICK_SIZE * (y + BRICK_SIZE * z)) as usize;
                                let i = r
                                    .index(v.map(|q| q as i64))
                                    .expect("write box inside compute box");
                                thick[li] = if lab[i] == C_GM
                                    && d_in[i].is_finite()
                                    && d_out[i].is_finite()
                                {
                                    (d_in[i] + d_out[i]) as f32
                                } else {
                                    f32::NAN
                                };
                                let (layer, depth) = if lab[i] == C_GM
                                    && d_in[i].is_finite()
                                    && d_out[i].is_finite()
                                {
                                    let rho = d_in[i] / (d_in[i] + d_out[i]);
                                    let frac = match p.method {
                                        Method::Equidistant => rho,
                                        Method::Equivolume => {
                                            // a_out / a_in = n_in / n_out.
                                            let a_in = 1.0 / smoothed(&n_in, s_in[i], self.dims);
                                            let a_out = 1.0 / smoothed(&n_out, s_out[i], self.dims);
                                            equivolume(rho, a_in, a_out)
                                        }
                                    };
                                    let k = ((frac * p.layers as f64).floor() as u16)
                                        .min(p.layers - 1)
                                        + 1;
                                    (k, frac as f32)
                                } else {
                                    (0, f32::NAN)
                                };
                                lay[li] = layer;
                                dep[li] = depth;
                            }
                        }
                    }
                    out.push((c, lay, dep, thick));
                }
            }
        }
        out
    }
}

/// Layers for display: `SEQUENTIAL_LABEL_BASE + layer`, so renderers draw a
/// depth colormap instead of categorical label colours.
impl LabelSource for LayerField {
    fn dims(&self) -> Dims {
        self.dims
    }

    fn label(&self, v: Voxel) -> u16 {
        match self.layer(v) {
            0 => 0,
            l => SEQUENTIAL_LABEL_BASE + l,
        }
    }

    fn copy_brick(&self, c: BrickCoord, out: &mut [u16]) {
        match self.layers.get(&c) {
            Some(b) => {
                for (o, &l) in out.iter_mut().zip(b.iter()) {
                    *o = if l == 0 { 0 } else { SEQUENTIAL_LABEL_BASE + l };
                }
            }
            None => out.fill(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equivolume_formula() {
        // Flat cortex: volume fraction equals depth.
        assert!((equivolume(0.3, 1.0, 1.0) - 0.3).abs() < 1e-12);
        // Endpoints are fixed.
        assert_eq!(equivolume(0.0, 1.0, 3.0), 0.0);
        assert!((equivolume(1.0, 1.0, 3.0) - 1.0).abs() < 1e-12);
        // Outer area larger (gyral crown): the outer half holds more volume.
        assert!(equivolume(0.5, 1.0, 3.0) < 0.5);
    }
}
