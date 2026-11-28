//! Dense 3D volumes.

use crate::Affine;

/// Integer voxel position `[i, j, k]`.
pub type Voxel = [u32; 3];

/// Volume extent in voxels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Dims(pub [u32; 3]);

impl Dims {
    pub fn len(&self) -> usize {
        self.0.iter().map(|&d| d as usize).product()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn contains(&self, v: [i64; 3]) -> bool {
        (0..3).all(|a| v[a] >= 0 && v[a] < self.0[a] as i64)
    }

    /// Linear index, x fastest (NIfTI order).
    #[inline]
    pub fn index(&self, v: Voxel) -> usize {
        let [nx, ny, _] = self.0;
        v[0] as usize + nx as usize * (v[1] as usize + ny as usize * v[2] as usize)
    }
}

/// A dense 3D volume with its voxel-to-world transform.
#[derive(Debug, Clone)]
pub struct Volume<T> {
    pub dims: Dims,
    pub affine: Affine,
    pub data: Vec<T>,
}

impl<T: Copy> Volume<T> {
    pub fn filled(dims: Dims, affine: Affine, value: T) -> Self {
        Self {
            dims,
            affine,
            data: vec![value; dims.len()],
        }
    }

    #[inline]
    pub fn get(&self, v: Voxel) -> T {
        self.data[self.dims.index(v)]
    }

    #[inline]
    pub fn set(&mut self, v: Voxel, value: T) {
        let i = self.dims.index(v);
        self.data[i] = value;
    }

    /// Voxel spacing in mm.
    pub fn spacing(&self) -> [f64; 3] {
        self.affine.spacing()
    }
}

/// Read access to intensities on a voxel grid, wherever they live: a dense
/// in-memory volume or an out-of-core brick store. Brushes, the CPU
/// renderer and the viewer only use this, so volumes larger than memory
/// work the same way as small ones.
pub trait IntensitySource: Send + Sync {
    fn dims(&self) -> Dims;
    fn affine(&self) -> Affine;
    fn value(&self, v: Voxel) -> f32;

    /// Voxel size in mm.
    fn spacing(&self) -> [f64; 3] {
        self.affine().spacing()
    }
}

impl IntensitySource for Volume<f32> {
    fn dims(&self) -> Dims {
        self.dims
    }

    fn affine(&self) -> Affine {
        self.affine
    }

    #[inline]
    fn value(&self, v: Voxel) -> f32 {
        self.get(v)
    }
}

impl Volume<f32> {
    /// Min and max over finite values.
    pub fn range(&self) -> (f32, f32) {
        self.data
            .iter()
            .filter(|v| v.is_finite())
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| {
                (lo.min(v), hi.max(v))
            })
    }
}
