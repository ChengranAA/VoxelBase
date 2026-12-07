//! The ROI table (board RoiTable): for each label of a segmentation or
//! atlas, how big it is and, for each source (the base image, a layer),
//! the values inside it. A source on another grid is read at the nearest
//! voxel to each label voxel's world position (03 A): no new values, the
//! same ones the screen shows.

use std::collections::BTreeMap;
use vb_core::{BRICK_SIZE, BRICK_VOXELS, BrickCoord, LabelSource};
use vb_seg::MAX_LABEL;
use vb_core::Affine;

/// What one source holds inside one label.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub mean: f64,
    /// Sample standard deviation (n − 1); 0 for one value.
    pub sd: f64,
    pub median: f64,
    /// Voxels with a finite value: fewer than the label's voxels when the
    /// source does not cover all of it (NaN, outside its grid).
    pub n: usize,
}

/// One label's row.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: u16,
    pub voxels: u64,
    /// The label's voxel nearest its centroid: inside the label even when
    /// the centroid is not (a C-shaped structure).
    pub centre: [u32; 3],
    /// Per source, in the order given; None when no voxel had a value.
    pub stats: Vec<Option<Stats>>,
}

/// A source's value at a label voxel: (voxel on the label grid, its world
/// position) → the value, or None where it has none.
pub type Sample<'a> = &'a dyn Fn([u32; 3], [f64; 3]) -> Option<f32>;

/// Every label present, by id, with each source's statistics.
pub fn table(labels: &dyn LabelSource, affine: &Affine, sources: &[Sample]) -> BTreeMap<u16, Row> {
    // Per label: the sum of its voxels' positions, their count, and each
    // source's values.
    type Acc = ([f64; 3], u64, Vec<Vec<f32>>);
    let mut sums: BTreeMap<u16, Acc> = BTreeMap::new();
    let mut buf = vec![0u16; BRICK_VOXELS];
    each_voxel(labels, &mut buf, |l, v| {
        let e = sums
            .entry(l)
            .or_insert_with(|| ([0.0; 3], 0, vec![Vec::new(); sources.len()]));
        for a in 0..3 {
            e.0[a] += v[a] as f64;
        }
        e.1 += 1;
        if !sources.is_empty() {
            let w = affine.apply(v.map(|x| x as f64));
            for (k, f) in sources.iter().enumerate() {
                if let Some(x) = f(v, w).filter(|x| x.is_finite()) {
                    e.2[k].push(x);
                }
            }
        }
    });
    // The voxel nearest each centroid, in a second pass.
    let centroid: BTreeMap<u16, [f64; 3]> = sums
        .iter()
        .map(|(&l, (c, n, _))| (l, c.map(|x| x / *n as f64)))
        .collect();
    let mut best: BTreeMap<u16, (f64, [u32; 3])> = BTreeMap::new();
    each_voxel(labels, &mut buf, |l, v| {
        let c = centroid[&l];
        let d2: f64 = (0..3).map(|a| (v[a] as f64 - c[a]).powi(2)).sum();
        let b = best.entry(l).or_insert((f64::INFINITY, v));
        if d2 < b.0 {
            *b = (d2, v);
        }
    });
    sums.into_iter()
        .map(|(id, (_, n, values))| {
            let stats = values.into_iter().map(stats).collect();
            (id, Row { id, voxels: n, centre: best[&id].1, stats })
        })
        .collect()
}

/// Call `f(label, voxel)` for every labelled voxel, brick by brick.
fn each_voxel(labels: &dyn LabelSource, buf: &mut [u16], mut f: impl FnMut(u16, [u32; 3])) {
    let d = labels.dims().0;
    let s = BRICK_SIZE;
    for bz in 0..d[2].div_ceil(s) {
        for by in 0..d[1].div_ceil(s) {
            for bx in 0..d[0].div_ceil(s) {
                let c = BrickCoord([bx, by, bz]);
                labels.copy_brick(c, buf);
                let o = c.origin();
                for (i, &l) in buf.iter().enumerate() {
                    if l == 0 || l > MAX_LABEL {
                        continue;
                    }
                    let v = [o[0] + (i as u32 % s), o[1] + (i as u32 / s) % s, o[2] + i as u32 / (s * s)];
                    if v[0] < d[0] && v[1] < d[1] && v[2] < d[2] {
                        f(l, v);
                    }
                }
            }
        }
    }
}

/// Mean, SD, median and count of `v`; None when empty.
pub fn stats(mut v: Vec<f32>) -> Option<Stats> {
    let n = v.len();
    if n == 0 {
        return None;
    }
    let mean = v.iter().map(|&x| x as f64).sum::<f64>() / n as f64;
    let sd = if n > 1 {
        (v.iter().map(|&x| (x as f64 - mean).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt()
    } else {
        0.0
    };
    let mid = n / 2;
    let (_, &mut hi, _) = v.select_nth_unstable_by(mid, f32::total_cmp);
    let median = if n % 2 == 1 {
        hi as f64
    } else {
        let lo = v[..mid].iter().copied().fold(f32::NEG_INFINITY, f32::max);
        (lo as f64 + hi as f64) / 2.0
    };
    Some(Stats { mean, sd, median, n })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vb_core::{Dims, Volume};

    struct L(Volume<u16>);
    impl LabelSource for L {
        fn dims(&self) -> Dims {
            self.0.dims
        }
        fn label(&self, v: [u32; 3]) -> u16 {
            self.0.get(v)
        }
    }

    #[test]
    fn stats_are_mean_sd_median_and_count() {
        let s = stats(vec![1.0, 2.0, 3.0, 10.0]).unwrap();
        assert_eq!(s.mean, 4.0);
        assert_eq!(s.median, 2.5);
        assert_eq!(s.n, 4);
        assert!((s.sd - 4.0826).abs() < 1e-3);
        assert_eq!(stats(vec![5.0]).unwrap().sd, 0.0);
        assert_eq!(stats(vec![]), None);
    }

    #[test]
    fn rows_per_label_with_each_source_and_a_centre_inside() {
        let dims = Dims([40, 4, 4]);
        let mut lab = Volume { dims, affine: Affine::IDENTITY, data: vec![0u16; dims.len()] };
        // Label 2: a C along x at y 0 and y 3 joined at x 0: its centroid
        // falls between the arms, outside it.
        for x in 0..10 {
            lab.set([x, 0, 0], 2);
            lab.set([x, 3, 0], 2);
        }
        lab.set([0, 1, 0], 2);
        lab.set([0, 2, 0], 2);
        // Label 7: x 30..40 of row y 1, z 1 (10 voxels).
        for x in 30..40 {
            lab.set([x, 1, 1], 7);
        }
        let base = |v: [u32; 3], _: [f64; 3]| Some(v[0] as f32);
        // A layer that covers only x < 35 and has a NaN at x 30.
        let layer = |_: [u32; 3], w: [f64; 3]| {
            if w[0] >= 35.0 {
                None
            } else if w[0] == 30.0 {
                Some(f32::NAN)
            } else {
                Some(1.0)
            }
        };
        let t = table(&L(lab), &Affine::IDENTITY, &[&base, &layer]);
        assert_eq!(t.len(), 2);
        let c = &t[&2];
        assert_eq!(c.voxels, 22);
        // The centre is one of the label's own voxels.
        assert!(c.centre[1] == 0 || c.centre[1] == 3 || c.centre[0] == 0);
        let r = &t[&7];
        assert_eq!(r.voxels, 10);
        assert_eq!(r.stats[0].unwrap().mean, 34.5);
        let l = r.stats[1].unwrap();
        assert_eq!((l.n, l.mean), (4, 1.0));
    }
}
