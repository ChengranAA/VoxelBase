//! The shared brick grid.
//!
//! Every large volume (intensity cache, GPU residency, label edits, mesh
//! updates, sync) is partitioned into `BRICK_SIZE`³ bricks with the same
//! coordinates, so a change can be tracked once and reused everywhere.

use crate::{Dims, Voxel};

pub const BRICK_SIZE: u32 = 32;
pub const BRICK_VOXELS: usize = (BRICK_SIZE * BRICK_SIZE * BRICK_SIZE) as usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BrickCoord(pub [u32; 3]);

impl BrickCoord {
    #[inline]
    pub fn of(v: Voxel) -> Self {
        BrickCoord([v[0] / BRICK_SIZE, v[1] / BRICK_SIZE, v[2] / BRICK_SIZE])
    }

    /// Index of a voxel inside its brick (x fastest).
    #[inline]
    pub fn local_index(v: Voxel) -> usize {
        let s = BRICK_SIZE;
        ((v[0] % s) + s * ((v[1] % s) + s * (v[2] % s))) as usize
    }

    /// First voxel of the brick.
    pub fn origin(&self) -> Voxel {
        [
            self.0[0] * BRICK_SIZE,
            self.0[1] * BRICK_SIZE,
            self.0[2] * BRICK_SIZE,
        ]
    }
}

/// Brick layout of a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrickGrid {
    pub dims: Dims,
    pub bricks: [u32; 3],
}

impl BrickGrid {
    pub fn new(dims: Dims) -> Self {
        let b = |n: u32| n.div_ceil(BRICK_SIZE);
        Self {
            dims,
            bricks: [b(dims.0[0]), b(dims.0[1]), b(dims.0[2])],
        }
    }

    pub fn brick_count(&self) -> usize {
        self.bricks.iter().map(|&b| b as usize).product()
    }

    #[inline]
    pub fn brick_index(&self, c: BrickCoord) -> usize {
        let [bx, by, _] = self.bricks;
        c.0[0] as usize + bx as usize * (c.0[1] as usize + by as usize * c.0[2] as usize)
    }
}

/// Dimensions of pyramid level `level` (each level halves every axis, rounding up).
pub fn level_dims(base: Dims, level: u32) -> Dims {
    Dims(base.0.map(|d| d.div_ceil(1 << level).max(1)))
}

/// Affine of pyramid level `level`: voxel `i` at level `l` is centred on
/// full-resolution coordinate `2^l·i + (2^l−1)/2` (the mean of its children).
#[allow(clippy::needless_range_loop)]
pub fn level_affine(base: &crate::Affine, level: u32) -> crate::Affine {
    let s = (1u64 << level) as f64;
    let t = (s - 1.0) / 2.0;
    let m = &base.0;
    let mut out = *base;
    for r in 0..3 {
        for c in 0..3 {
            out.0[r][c] = m[r][c] * s;
        }
        out.0[r][3] = m[r][3] + t * (m[r][0] + m[r][1] + m[r][2]);
    }
    out
}

/// A multiresolution volume readable one brick at a time: an out-of-core
/// store or an in-memory pyramid. Level 0 is full resolution; every level
/// is the 2×2×2 mean of the one below, down to a single brick.
pub trait BrickSource: Send + Sync {
    fn level_count(&self) -> u32;
    /// Full-resolution dims.
    fn base_dims(&self) -> Dims;
    /// Full-resolution affine.
    fn base_affine(&self) -> crate::Affine;
    /// One brick (x fastest, `BRICK_VOXELS` long, zero outside the volume).
    fn brick(&self, level: u32, c: BrickCoord) -> std::sync::Arc<[f32]>;
    /// [`BrickSource::brick`], or `None` when the source knows without
    /// reading that the brick is all zero (a store does not keep those):
    /// a renderer then need not upload it.
    fn stored_brick(&self, level: u32, c: BrickCoord) -> Option<std::sync::Arc<[f32]>> {
        Some(self.brick(level, c))
    }
}

/// Label values from here up are drawn with a sequential colormap instead of
/// categorical colours: `SEQUENTIAL_LABEL_BASE + k` for step `k` = 1..=n
/// (used for cortical layers, where colour should follow depth).
pub const SEQUENTIAL_LABEL_BASE: u16 = 0x8000;

/// Anything that can answer "which label is at this voxel" on a brick grid:
/// a dense label image or a sparse bricked label volume. Renderers read
/// labels through this so they do not care about the storage.
pub trait LabelSource {
    fn dims(&self) -> Dims;

    fn label(&self, v: Voxel) -> u16;

    /// Copy brick `c` into `out` (`BRICK_VOXELS` long, x fastest). Voxels
    /// past the volume edge are 0. Implementations may override this with
    /// a faster bulk copy.
    fn copy_brick(&self, c: BrickCoord, out: &mut [u16]) {
        let dims = self.dims();
        let o = c.origin();
        let s = BRICK_SIZE;
        for z in 0..s {
            for y in 0..s {
                for x in 0..s {
                    let v = [o[0] + x, o[1] + y, o[2] + z];
                    let inside = v[0] < dims.0[0] && v[1] < dims.0[1] && v[2] < dims.0[2];
                    out[(x + s * (y + s * z)) as usize] = if inside { self.label(v) } else { 0 };
                }
            }
        }
    }
}

impl<T: LabelSource + ?Sized> LabelSource for &T {
    fn dims(&self) -> Dims {
        (**self).dims()
    }

    fn label(&self, v: Voxel) -> u16 {
        (**self).label(v)
    }

    fn copy_brick(&self, c: BrickCoord, out: &mut [u16]) {
        (**self).copy_brick(c, out)
    }
}

impl LabelSource for crate::Volume<u16> {
    fn dims(&self) -> Dims {
        self.dims
    }

    fn label(&self, v: Voxel) -> u16 {
        self.get(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_layout() {
        let g = BrickGrid::new(Dims([280, 280, 220]));
        assert_eq!(g.bricks, [9, 9, 7]);
        let v = [33, 64, 219];
        assert_eq!(BrickCoord::of(v), BrickCoord([1, 2, 6]));
        assert_eq!(BrickCoord::local_index(v), 1 + 32 * (32 * 27));
    }
}
