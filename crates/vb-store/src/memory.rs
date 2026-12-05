//! In-memory pyramid for volumes that fit in RAM (and for tests), with the
//! same levels and brick layout as an on-disk store.

use std::sync::Arc;

use rayon::prelude::*;
use vb_core::{
    Affine, BRICK_SIZE, BRICK_VOXELS, BrickCoord, BrickSource, Dims, IntensitySource, Volume,
    Voxel, level_affine, level_dims,
};

/// All pyramid levels held densely in memory.
pub struct MemoryPyramid {
    levels: Vec<Volume<f32>>,
}

/// 2×2×2 mean of in-bounds children (the rule used by the converter).
pub fn downsample(prev: &Volume<f32>, base_affine: &Affine, level: u32) -> Volume<f32> {
    let dims = Dims(prev.dims.0.map(|d| d.div_ceil(2).max(1)));
    let [nx, ny, nz] = dims.0;
    let mut data = vec![0f32; dims.len()];
    data.par_chunks_mut((nx * ny) as usize)
        .enumerate()
        .for_each(|(z, plane)| {
            let z = z as u32;
            for y in 0..ny {
                for x in 0..nx {
                    let (mut s, mut n) = (0f32, 0u32);
                    for d in 0..8u32 {
                        let q = [2 * x + (d & 1), 2 * y + ((d >> 1) & 1), 2 * z + (d >> 2)];
                        if q[0] < prev.dims.0[0] && q[1] < prev.dims.0[1] && q[2] < prev.dims.0[2] {
                            s += prev.get(q);
                            n += 1;
                        }
                    }
                    plane[(x + nx * y) as usize] = s / n.max(1) as f32;
                }
            }
        });
    let _ = nz;
    Volume {
        dims,
        affine: level_affine(base_affine, level),
        data,
    }
}

impl MemoryPyramid {
    pub fn from_volume(base: Volume<f32>) -> Self {
        let affine = base.affine;
        let mut levels = vec![base];
        let mut l = 0;
        while levels[l as usize].dims.0.iter().any(|&d| d > BRICK_SIZE) {
            l += 1;
            let next = downsample(&levels[l as usize - 1], &affine, l);
            debug_assert_eq!(next.dims, level_dims(levels[0].dims, l));
            levels.push(next);
        }
        Self { levels }
    }

    pub fn level(&self, l: u32) -> &Volume<f32> {
        &self.levels[l as usize]
    }
}

impl BrickSource for MemoryPyramid {
    fn level_count(&self) -> u32 {
        self.levels.len() as u32
    }

    fn base_dims(&self) -> Dims {
        self.levels[0].dims
    }

    fn base_affine(&self) -> Affine {
        self.levels[0].affine
    }

    fn brick(&self, level: u32, c: BrickCoord) -> Arc<[f32]> {
        let v = &self.levels[level as usize];
        let mut out = vec![0f32; BRICK_VOXELS];
        let o = c.origin();
        let s = BRICK_SIZE;
        for z in 0..s.min(v.dims.0[2].saturating_sub(o[2])) {
            for y in 0..s.min(v.dims.0[1].saturating_sub(o[1])) {
                for x in 0..s.min(v.dims.0[0].saturating_sub(o[0])) {
                    out[(x + s * (y + s * z)) as usize] = v.get([o[0] + x, o[1] + y, o[2] + z]);
                }
            }
        }
        out.into()
    }
}

impl IntensitySource for MemoryPyramid {
    fn dims(&self) -> Dims {
        self.levels[0].dims
    }

    fn affine(&self) -> Affine {
        self.levels[0].affine
    }

    fn value(&self, v: Voxel) -> f32 {
        self.levels[0].get(v)
    }

    fn levels(&self) -> u32 {
        self.levels.len() as u32
    }

    fn level_value(&self, level: u32, v: Voxel) -> f32 {
        self.levels[level as usize].get(v)
    }
}
