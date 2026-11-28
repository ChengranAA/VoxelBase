//! Flood fill: the connected region of one label around a seed.
//!
//! Face connectivity (6 in 3D, 4 within a slice), so a one-voxel-thick
//! boundary — a rim drawn with the brush — is enough to stop the fill,
//! including at diagonal steps.

use std::collections::VecDeque;

use vb_core::{Dims, LabelSource, Voxel};

/// Where a fill may spread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillScope {
    /// The whole volume.
    Volume,
    /// The voxel slice through the seed perpendicular to voxel axis `axis`.
    Slice { axis: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FillResult {
    /// The region (seed first), all with the seed's label.
    Region(Vec<Voxel>),
    /// The region has more than `limit` voxels; nothing is filled (most
    /// likely the boundary leaks, e.g. into the background).
    TooLarge,
    /// The seed is outside the volume.
    Outside,
}

/// Bit-per-voxel visited set over a box (cheap for whole volumes).
struct Visited {
    dims: [usize; 3],
    bits: Vec<u64>,
}

impl Visited {
    fn new(dims: Dims) -> Self {
        let d = dims.0.map(|x| x as usize);
        Self {
            dims: d,
            bits: vec![0; (d[0] * d[1] * d[2]).div_ceil(64)],
        }
    }
    /// Mark `v`; returns false if it already was.
    fn insert(&mut self, v: Voxel) -> bool {
        let i = v[0] as usize + self.dims[0] * (v[1] as usize + self.dims[1] * v[2] as usize);
        let (w, b) = (i / 64, 1u64 << (i % 64));
        let new = self.bits[w] & b == 0;
        self.bits[w] |= b;
        new
    }
}

/// The region of voxels connected to `seed` that share its label.
pub fn flood(labels: &dyn LabelSource, seed: Voxel, scope: FillScope, limit: usize) -> FillResult {
    let dims = labels.dims();
    if !dims.contains(seed.map(|x| x as i64)) {
        return FillResult::Outside;
    }
    let target = labels.label(seed);
    let mut seen = Visited::new(dims);
    let mut out = Vec::new();
    let mut queue = VecDeque::from([seed]);
    seen.insert(seed);
    let fixed = match scope {
        FillScope::Slice { axis } => Some(axis),
        FillScope::Volume => None,
    };
    while let Some(v) = queue.pop_front() {
        out.push(v);
        if out.len() > limit {
            return FillResult::TooLarge;
        }
        for axis in 0..3 {
            if fixed == Some(axis) {
                continue;
            }
            for step in [-1i64, 1] {
                let mut n = v.map(|x| x as i64);
                n[axis] += step;
                if !dims.contains(n) {
                    continue;
                }
                let n = n.map(|x| x as u32);
                if labels.label(n) == target && seen.insert(n) {
                    queue.push_back(n);
                }
            }
        }
    }
    FillResult::Region(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LabelVolume;
    use vb_core::Affine;

    fn vol(dims: [u32; 3], set: impl Fn(Voxel) -> u16) -> LabelVolume {
        let mut l = LabelVolume::new(Dims(dims), Affine::from_spacing([1.0; 3]));
        let mut writes = Vec::new();
        for k in 0..dims[2] {
            for j in 0..dims[1] {
                for i in 0..dims[0] {
                    let x = set([i, j, k]);
                    if x != 0 {
                        writes.push(([i, j, k], x));
                    }
                }
            }
        }
        l.apply(&crate::StrokeOp {
            id: crate::OpId {
                lamport: 1,
                author: 9,
            },
            base: 0,
            writes,
        });
        l
    }

    fn region(r: FillResult) -> Vec<Voxel> {
        match r {
            FillResult::Region(v) => v,
            e => panic!("{e:?}"),
        }
    }

    /// A ring of label 1 (square, one voxel thick) on every slice.
    fn ring() -> LabelVolume {
        vol([12, 12, 4], |[i, j, _]| {
            u16::from(
                (i == 2 || i == 9) && (2..=9).contains(&j)
                    || (j == 2 || j == 9) && (2..=9).contains(&i),
            )
        })
    }

    #[test]
    fn fills_inside_a_closed_ring_only() {
        let l = ring();
        let r = region(flood(
            &l,
            [5, 5, 1],
            FillScope::Slice { axis: 2 },
            usize::MAX,
        ));
        assert_eq!(r.len(), 36, "6×6 interior");
        assert_eq!(r[0], [5, 5, 1], "seed first");
        assert!(
            r.iter()
                .all(|v| v[2] == 1 && (3..=8).contains(&v[0]) && (3..=8).contains(&v[1]))
        );
    }

    #[test]
    fn diagonal_gaps_do_not_leak() {
        // A diagonal line of label 1 from corner to corner separates two triangles.
        let l = vol([8, 8, 1], |[i, j, _]| u16::from(i == j));
        let r = region(flood(
            &l,
            [5, 1, 0],
            FillScope::Slice { axis: 2 },
            usize::MAX,
        ));
        assert_eq!(r.len(), 28, "the lower triangle only");
        assert!(r.iter().all(|v| v[0] > v[1]));
    }

    #[test]
    fn three_d_fill_crosses_slices() {
        let l = ring();
        let r = region(flood(&l, [5, 5, 1], FillScope::Volume, usize::MAX));
        assert_eq!(r.len(), 36 * 4);
    }

    #[test]
    fn fills_the_rim_itself_when_seeded_on_it() {
        let l = ring();
        let r = region(flood(
            &l,
            [2, 2, 0],
            FillScope::Slice { axis: 2 },
            usize::MAX,
        ));
        assert_eq!(r.len(), 28, "the ring's perimeter");
    }

    #[test]
    fn a_leaking_fill_is_refused() {
        let l = ring();
        assert_eq!(
            flood(&l, [0, 0, 0], FillScope::Volume, 100),
            FillResult::TooLarge
        );
        // With enough room it fills the whole outside.
        let r = region(flood(&l, [0, 0, 0], FillScope::Volume, usize::MAX));
        assert_eq!(r.len(), 4 * (144 - 64));
    }

    #[test]
    fn seeds_outside_are_rejected() {
        assert_eq!(
            flood(&ring(), [12, 0, 0], FillScope::Volume, 10),
            FillResult::Outside
        );
    }

    #[test]
    fn slice_scope_works_on_every_axis() {
        let l = vol([6, 6, 6], |_| 0);
        for axis in 0..3 {
            let r = region(flood(&l, [3, 3, 3], FillScope::Slice { axis }, usize::MAX));
            assert_eq!(r.len(), 36);
            assert!(r.iter().all(|v| v[axis] == 3));
        }
    }
}
