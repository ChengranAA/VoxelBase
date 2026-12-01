//! Functional coverage (laid on as a layer, board "Implicit"): how many runs'
//! fields of view reach each voxel of the anatomy.

use rayon::prelude::*;
use vb_core::{Affine, Dims, Volume};

/// A run's field of view: its grid and where it sits in the world.
#[derive(Debug, Clone, Copy)]
pub struct Fov {
    pub dims: Dims,
    pub affine: Affine,
}

/// Per anatomical voxel, the number of runs whose field of view contains
/// it (a run voxel's extent is ±½ voxel around its centre).
pub fn count(dims: Dims, affine: Affine, runs: &[Fov]) -> Volume<f32> {
    // World → run voxel, composed once per run with anatomy voxel → world.
    let maps: Vec<(Affine, [f64; 3])> = runs
        .iter()
        .filter_map(|r| {
            let inv = r.affine.inverse()?;
            Some((inv.compose(affine), r.dims.0.map(|d| d as f64 - 0.5)))
        })
        .collect();
    let [nx, ny, _] = dims.0.map(|d| d as usize);
    let mut data = vec![0.0f32; dims.len()];
    data.par_chunks_mut(nx * ny)
        .enumerate()
        .for_each(|(k, plane)| {
            for (i, v) in plane.iter_mut().enumerate() {
                let p = [(i % nx) as f64, (i / nx) as f64, k as f64];
                *v = maps
                    .iter()
                    .filter(|(m, hi)| {
                        let q = m.apply(p);
                        (0..3).all(|a| q[a] >= -0.5 && q[a] < hi[a])
                    })
                    .count() as f32;
            }
        });
    Volume { dims, affine, data }
}

/// Share of the voxels in `mask` (non-zero) that no run reaches, 0..1.
pub fn missed(count: &Volume<f32>, mask: impl Fn(usize) -> bool) -> f64 {
    let (mut inside, mut miss) = (0usize, 0usize);
    for (i, &c) in count.data.iter().enumerate() {
        if mask(i) {
            inside += 1;
            miss += (c == 0.0) as usize;
        }
    }
    if inside == 0 {
        0.0
    } else {
        miss as f64 / inside as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_slabs_count_twice_where_they_meet() {
        // Anatomy 10³ at 1 mm; two runs of 10×10×4 at 1 mm, slabs at z 0–3
        // and z 2–5.
        let dims = Dims([10, 10, 10]);
        let slab = |z0: f64| Fov {
            dims: Dims([10, 10, 4]),
            affine: {
                let mut a = Affine::IDENTITY;
                a.0[2][3] = z0;
                a
            },
        };
        let c = count(dims, Affine::IDENTITY, &[slab(0.0), slab(2.0)]);
        let at = |z: u32| c.get([5, 5, z]);
        assert_eq!(
            [at(0), at(1), at(2), at(3), at(4), at(5), at(6), at(9)],
            [1.0, 1.0, 2.0, 2.0, 1.0, 1.0, 0.0, 0.0]
        );
        assert!((missed(&c, |_| true) - 0.4).abs() < 1e-9, "z 6–9 is missed");
        // Coarser run voxels: 2 mm, 5×5×1 covers z −1..1 (centre 0).
        let thick = Fov {
            dims: Dims([5, 5, 1]),
            affine: Affine::from_spacing([2.0, 2.0, 2.0]),
        };
        let c = count(dims, Affine::IDENTITY, &[thick]);
        assert_eq!(
            (c.get([0, 0, 0]), c.get([8, 8, 0]), c.get([0, 0, 1])),
            (1.0, 1.0, 0.0)
        );
    }
}
