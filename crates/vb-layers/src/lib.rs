//! Cortical depth and layers from a rim segmentation, as LayNii's
//! `LN2_LAYERS` computes them.
//!
//! Input is a LayNii-style rim: `outer` (CSF/pial border), `inner` (WM
//! border) and `gm` (grey matter between them). The layering is
//! `LN2_LAYERS` v2.10.0 with its default options (see [`laynii`]): the
//! same distances, curvature, equivolume weights, smoothing and binning,
//! in the same `f32` arithmetic, about ten times faster. With LayNii's
//! 3.141592 every layer and depth is bit for bit LayNii's; with the real π
//! (used here) depths move by at most ~2·10⁻⁵, so a voxel sitting on a
//! layer boundary can land in the neighbouring layer.
//!
//! Layers are `1..=n`, layer 1 next to the WM border.
//!
//! The layering is global (a distance can run through the whole rim and
//! the equivolume weights are smoothed 100 times), so an edit means a full
//! recompute: [`LayerField::update`] recomputes everything.

pub mod laynii;

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::AtomicBool;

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
            outer: 1,
            inner: 2,
            gm: 3,
            gm_more: [0; 3],
            inner_more: [0; 3],
            outer_rest: false,
        }
    }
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

    /// Recompute everything. Returns the bricks whose layers changed.
    pub fn compute_all(&mut self, labels: &dyn LabelSource) -> BTreeSet<BrickCoord> {
        self.compute_all_with(labels, &|_, _| {}, None)
            .expect("not cancelled")
    }

    /// [`LayerField::compute_all`] reporting `(steps done, steps)` as it
    /// goes. Returns `None`, leaving the field unchanged, if `cancel` is set
    /// before the end.
    pub fn compute_all_with(
        &mut self,
        labels: &dyn LabelSource,
        progress: &(dyn Fn(usize, usize) + Sync),
        cancel: Option<&AtomicBool>,
    ) -> Option<BTreeSet<BrickCoord>> {
        let p = self.params;
        let d = self.dims.0;
        let [nx, ny, _] = d.map(|x| x as usize);
        // Labels as LayNii's rim: 1 outer, 2 inner, 3 grey matter; with
        // `outer_rest` unlabelled voxels are outer too.
        let mut rim = vec![p.class(0) as u8; self.dims.len()];
        let mut buf = vec![0u16; BRICK_VOXELS];
        let mut any_gm = false;
        let s = BRICK_SIZE as usize;
        for bz in 0..d[2].div_ceil(BRICK_SIZE) {
            for by in 0..d[1].div_ceil(BRICK_SIZE) {
                for bx in 0..d[0].div_ceil(BRICK_SIZE) {
                    let c = BrickCoord([bx, by, bz]);
                    labels.copy_brick(c, &mut buf);
                    let o = c.origin().map(|x| x as usize);
                    for (li, &l) in buf.iter().enumerate() {
                        if l == 0 {
                            continue;
                        }
                        let v = [o[0] + li % s, o[1] + (li / s) % s, o[2] + li / (s * s)];
                        if (0..3).any(|a| v[a] >= d[a] as usize) {
                            continue;
                        }
                        let k = p.class(l) as u8;
                        any_gm |= k == laynii::GM;
                        rim[v[0] + nx * (v[1] + ny * v[2])] = k;
                    }
                }
            }
        }
        let mut changed: BTreeSet<BrickCoord> = self.layers.keys().copied().collect();
        if !any_gm {
            progress(1, 1);
            self.layers.clear();
            self.depth.clear();
            self.thickness.clear();
            return Some(changed);
        }
        // LayNii's voxel size is the header's pixdim (f32).
        let pix = self.affine.spacing().map(|x| x as f32);
        let out = laynii::run(
            &rim,
            d,
            pix,
            p.layers,
            p.method == Method::Equivolume,
            cancel,
            progress,
        )?;
        drop(rim);
        // Grey matter is in index order: gather it brick by brick.
        let mut bricks: HashMap<BrickCoord, BrickResult> = HashMap::new();
        for (t, &i) in out.gm.iter().enumerate() {
            let i = i as usize;
            let v = [i % nx, (i / nx) % ny, i / (nx * ny)].map(|x| x as u32);
            let c = BrickCoord::of(v);
            let li = BrickCoord::local_index(v);
            let r = bricks.entry(c).or_insert_with(|| {
                (
                    c,
                    vec![0u16; BRICK_VOXELS].into_boxed_slice(),
                    vec![f32::NAN; BRICK_VOXELS].into_boxed_slice(),
                    vec![f32::NAN; BRICK_VOXELS].into_boxed_slice(),
                )
            });
            r.1[li] = out.layers[t];
            r.2[li] = out.metric[t];
            r.3[li] = out.d_in[t] + out.d_out[t];
        }
        let results: Vec<BrickResult> = bricks.into_values().collect();
        self.layers.clear();
        self.depth.clear();
        self.thickness.clear();
        changed.extend(self.apply(results));
        Some(changed)
    }

    /// Same as [`LayerField::compute_all`] (kept for callers that named the
    /// one-box reference).
    #[doc(hidden)]
    pub fn compute_all_untiled(&mut self, labels: &dyn LabelSource) -> BTreeSet<BrickCoord> {
        self.compute_all(labels)
    }

    /// Bring the field up to date after edits in `dirty` bricks: LayNii's
    /// layering is global, so this recomputes everything. Returns the
    /// bricks whose layers changed.
    pub fn update(
        &mut self,
        labels: &dyn LabelSource,
        dirty: &BTreeSet<BrickCoord>,
    ) -> BTreeSet<BrickCoord> {
        if dirty.is_empty() {
            return BTreeSet::new();
        }
        let before = std::mem::take(&mut self.layers);
        self.depth.clear();
        self.thickness.clear();
        self.compute_all(labels);
        // Only bricks whose layers differ from before.
        let mut changed = BTreeSet::new();
        for (c, b) in &before {
            if self.layers.get(c) != Some(b) {
                changed.insert(*c);
            }
        }
        for c in self.layers.keys() {
            if !before.contains_key(c) {
                changed.insert(*c);
            }
        }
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
            if lay.iter().all(|&l| l == 0) && dep.iter().all(|d| d.is_nan()) {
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

    /// A flat slab: WM below, GM 10 voxels thick, CSF above. Every column
    /// is the same, so depth rises with z and layers are equal thirds.
    #[test]
    fn a_flat_slab_layers_evenly() {
        let (nx, ny, nz) = (8u32, 8u32, 16u32);
        let mut rim = vec![0u8; (nx * ny * nz) as usize];
        for z in 0..nz {
            for i in 0..(nx * ny) as usize {
                rim[i + (z * nx * ny) as usize] = match z {
                    0..=2 => laynii::INNER,
                    3..=12 => laynii::GM,
                    _ => laynii::OUTER,
                };
            }
        }
        for equivol in [false, true] {
            let o = laynii::run(&rim, [nx, ny, nz], [1.0; 3], 5, equivol, None, &|_, _| {})
                .unwrap();
            assert_eq!(o.gm.len(), (nx * ny * 10) as usize);
            let at = |z: u32| {
                let g = 4 + nx * (4 + ny * z);
                o.gm.binary_search(&g).expect("grey matter")
            };
            let layers: Vec<u16> = (3..=12).map(|z| o.layers[at(z)]).collect();
            assert_eq!(layers, [1, 1, 2, 2, 3, 3, 4, 4, 5, 5], "equivol {equivol}");
            for z in 3..12 {
                assert!(o.metric[at(z)] < o.metric[at(z + 1)]);
            }
            assert_eq!(o.d_in[at(3)], 1.0);
        }
    }
}
