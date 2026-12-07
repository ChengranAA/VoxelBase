//! Which labels the cortical layering uses (board SegLayer 03 A): one or
//! more labels are layered; the inner boundary is the label they touch
//! most, the rest (background too) is outside. A LAYNII rim (1 / 2 / 3)
//! keeps its own convention.

use std::collections::HashMap;

use vb_core::{BRICK_SIZE, BRICK_VOXELS, BrickCoord, LabelSource};
use vb_layers::LayerParams;
use vb_seg::MAX_LABEL;

use crate::Viewer;

/// The labels a folder layered, as it remembers them (laid.json "cortex").
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CortexMemory {
    /// The segmentation's file name.
    pub seg: String,
    pub labels: Vec<u16>,
}

/// Every non-zero label of `labels` with its voxel count, most first.
pub fn counts(labels: &dyn LabelSource) -> Vec<(u16, u64)> {
    Counts::full(labels).sorted.as_ref().clone()
}

/// Bricks of `labels` that may hold a label (a sparse segmentation keeps
/// none of the rest: a large image's grid is mostly empty bricks).
fn bricks(labels: &dyn LabelSource) -> impl Iterator<Item = BrickCoord> + '_ {
    let d = labels.dims().0;
    let n = d.map(|x| x.div_ceil(BRICK_SIZE));
    (0..n[2])
        .flat_map(move |z| (0..n[1]).flat_map(move |y| (0..n[0]).map(move |x| BrickCoord([x, y, z]))))
        .filter(|&c| !labels.known_empty(c))
}

/// The labels' voxel counts, kept brick by brick so an edit recounts the
/// bricks it touched, not the whole segmentation (a stroke on a 0.1 mm
/// image counted 270 000 bricks again).
#[derive(Debug, Default, Clone)]
pub struct Counts {
    per_brick: HashMap<BrickCoord, Vec<(u16, u32)>>,
    totals: HashMap<u16, u64>,
    /// Every non-zero label with its count, most first.
    pub sorted: std::sync::Arc<Vec<(u16, u64)>>,
}

impl Counts {
    pub fn full(labels: &dyn LabelSource) -> Counts {
        let mut c = Counts::default();
        let mut buf = vec![0u16; BRICK_VOXELS];
        for b in bricks(labels).collect::<Vec<_>>() {
            c.add(labels, b, &mut buf);
        }
        c.resort();
        c
    }

    /// Count brick `b` again (it changed).
    pub fn recount(&mut self, labels: &dyn LabelSource, changed: impl IntoIterator<Item = BrickCoord>) {
        let mut buf = vec![0u16; BRICK_VOXELS];
        for b in changed {
            if let Some(old) = self.per_brick.remove(&b) {
                for (l, n) in old {
                    if let Some(t) = self.totals.get_mut(&l) {
                        *t -= u64::from(n);
                        if *t == 0 {
                            self.totals.remove(&l);
                        }
                    }
                }
            }
            if !labels.known_empty(b) {
                self.add(labels, b, &mut buf);
            }
        }
        self.resort();
    }

    fn add(&mut self, labels: &dyn LabelSource, b: BrickCoord, buf: &mut [u16]) {
        labels.copy_brick(b, buf);
        let mut here: Vec<(u16, u32)> = Vec::new();
        for &l in buf.iter() {
            if l == 0 || l > MAX_LABEL {
                continue;
            }
            match here.iter_mut().find(|(k, _)| *k == l) {
                Some((_, n)) => *n += 1,
                None => here.push((l, 1)),
            }
        }
        for &(l, n) in &here {
            *self.totals.entry(l).or_default() += u64::from(n);
        }
        if !here.is_empty() {
            self.per_brick.insert(b, here);
        }
    }

    fn resort(&mut self) {
        let mut v: Vec<(u16, u64)> = self.totals.iter().map(|(&l, &n)| (l, n)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        self.sorted = std::sync::Arc::new(v);
    }
}

/// For each label in `gm`, the non-zero label (not in `gm`) its voxels
/// touch most across faces.
pub fn most_touched(labels: &dyn LabelSource, gm: &[u16]) -> Vec<u16> {
    let d = labels.dims().0;
    let mut touch: HashMap<(u16, u16), u64> = HashMap::new();
    let mut buf = vec![0u16; BRICK_VOXELS];
    let s = BRICK_SIZE;
    for bz in 0..d[2].div_ceil(s) {
        for by in 0..d[1].div_ceil(s) {
            for bx in 0..d[0].div_ceil(s) {
                let c = BrickCoord([bx, by, bz]);
                if labels.known_empty(c) {
                    continue;
                }
                labels.copy_brick(c, &mut buf);
                if !buf.iter().any(|l| gm.contains(l)) {
                    continue;
                }
                let o = c.origin();
                for (i, &l) in buf.iter().enumerate() {
                    if l == 0 || !gm.contains(&l) {
                        continue;
                    }
                    let i = i as u32;
                    let v = [o[0] + i % s, o[1] + (i / s) % s, o[2] + i / (s * s)];
                    for (a, step) in [(0, -1i64), (0, 1), (1, -1), (1, 1), (2, -1), (2, 1)] {
                        let q = v[a] as i64 + step;
                        if q < 0 || q >= d[a] as i64 {
                            continue;
                        }
                        let mut w = v;
                        w[a] = q as u32;
                        let m = labels.label(w);
                        if m != 0 && !gm.contains(&m) {
                            *touch.entry((l, m)).or_default() += 1;
                        }
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for &g in gm {
        let best = touch
            .iter()
            .filter(|((a, _), _)| *a == g)
            .max_by(|x, y| x.1.cmp(y.1).then(y.0.1.cmp(&x.0.1)))
            .map(|((_, m), _)| *m);
        if let Some(m) = best.filter(|m| !out.contains(m)) {
            out.push(m);
        }
    }
    out
}

/// Whether the present labels are a LAYNII rim (1 CSF, 2 WM, 3 GM).
pub fn is_rim(present: &[(u16, u64)]) -> bool {
    let has = |l: u16| present.iter().any(|&(k, _)| k == l);
    has(1) && has(2) && has(3) && present.len() <= 4
}

/// Whether anything here can be layered: two labels at least (one
/// layered, one inside it).
pub fn layerable(present: &[(u16, u64)]) -> bool {
    present.len() >= 2
}

impl Viewer {
    /// Layer `gm` (up to four labels): the rim's own boundaries for a rim,
    /// else the label each touches most inside and the rest outside.
    pub fn layer_labels(&mut self, gm: &[u16], present: &[(u16, u64)]) {
        let mut p = self.layer_params;
        let gm: Vec<u16> = gm.iter().copied().filter(|&l| l != 0).take(4).collect();
        if gm == [3] && is_rim(present) {
            let d = LayerParams::default();
            (p.gm, p.inner, p.outer, p.gm_more, p.inner_more, p.outer_rest) =
                (3, d.inner, d.outer, [0; 3], [0; 3], false);
        } else {
            let inner = most_touched(&self.labels(), &gm);
            let more = |v: &[u16]| {
                let mut a = [0u16; 3];
                for (k, &l) in v.iter().skip(1).take(3).enumerate() {
                    a[k] = l;
                }
                a
            };
            p.gm = gm.first().copied().unwrap_or(0);
            p.gm_more = more(&gm);
            p.inner = inner.first().copied().unwrap_or(0);
            p.inner_more = more(&inner);
            p.outer_rest = true;
        }
        if p != self.layer_params {
            self.set_layer_params(p);
        }
    }

    /// The labels to layer when nothing was chosen: the rim's 3; else the
    /// labels named as cortex (aseg's ctx / Cerebral-Cortex), largest
    /// first; else none.
    pub fn guess_cortex(&self, present: &[(u16, u64)]) -> Vec<u16> {
        if is_rim(present) {
            return vec![3];
        }
        present
            .iter()
            .filter(|&&(l, _)| {
                let name = self
                    .label_table()
                    .get(l)
                    .map(|i| i.name.to_lowercase())
                    .unwrap_or_default();
                name.contains("cortex") && !name.contains("white")
                    || name.starts_with("ctx")
                    || name.contains("grey matter")
                    || name.contains("gray matter")
            })
            .map(|&(l, _)| l)
            .take(2)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vb_core::{Affine, Dims, Volume};
    use vb_seg::LabelVolume;

    #[test]
    fn the_inside_is_what_the_layer_touches_most() {
        // A slab: 41 under 42 under nothing, a speck of 7 inside 42.
        let mut v = Volume::filled(Dims([8, 8, 8]), Affine::from_spacing([1.0; 3]), 0u16);
        for z in 0..8 {
            for y in 0..8 {
                for x in 0..8 {
                    let l = match z {
                        0..=2 => 41,
                        3..=5 => 42,
                        _ => 0,
                    };
                    v.set([x, y, z], l);
                }
            }
        }
        v.set([4, 4, 4], 7);
        let l = LabelVolume::from_dense(&v);
        let c = counts(&l);
        assert_eq!(c[0].0, 41);
        assert_eq!(c.iter().find(|x| x.0 == 7).unwrap().1, 1);
        assert_eq!(most_touched(&l, &[42]), vec![41]);
        assert!(!is_rim(&c) && layerable(&c));
    }
}
