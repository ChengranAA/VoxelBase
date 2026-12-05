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

    /// Make the voxels in the box `lo..=hi` ready to read before reading
    /// them one by one. A source read over the network asks for all
    /// their bricks at once (one round trip instead of one per brick);
    /// others need nothing.
    fn prefetch(&self, _lo: Voxel, _hi: Voxel) {}

    /// Pyramid levels kept beside the full resolution (level 0); each
    /// halves every axis ([`crate::level_dims`]).
    fn levels(&self) -> u32 {
        1
    }

    /// One voxel of level `level` (below [`IntensitySource::levels`]):
    /// the mean of its full-resolution children.
    fn level_value(&self, level: u32, v: Voxel) -> f32 {
        debug_assert_eq!(level, 0);
        self.value(v)
    }

    /// The whole brick `c` of level `level` (x fastest, zero past the
    /// edge), for a source that stores bricks: a reader of many nearby
    /// voxels then asks once per brick, not once per voxel. `None`: read
    /// voxels with [`IntensitySource::level_value`].
    fn level_brick(&self, _level: u32, _c: crate::BrickCoord) -> Option<std::sync::Arc<[f32]>> {
        None
    }
}

/// The coarsest level of `image` still at least two voxels per sample
/// along each axis when `samples` are spread over it (eight voxels per
/// sample): where an overview reads its values. An ordinary image stays
/// on level 0; a very large one is read from a level a few bricks big
/// instead of one brick per sample from disk.
pub fn sample_level(image: &dyn IntensitySource, samples: usize) -> u32 {
    let base = image.dims();
    let mut l = 0;
    while l + 1 < image.levels()
        && crate::level_dims(base, l + 1).len() >= samples.saturating_mul(8)
    {
        l += 1;
    }
    l
}

/// Prefetch the box around `voxels` (see [`IntensitySource::prefetch`]).
pub fn prefetch_around(image: &dyn IntensitySource, voxels: impl IntoIterator<Item = Voxel>) {
    let mut it = voxels.into_iter();
    let Some(first) = it.next() else {
        return;
    };
    let (lo, hi) = it.fold((first, first), |(lo, hi), v| {
        ([0, 1, 2].map(|a| lo[a].min(v[a])), [0, 1, 2].map(|a| hi[a].max(v[a])))
    });
    image.prefetch(lo, hi);
}

/// Prefetch the box within `radius_mm` of `center`.
pub fn prefetch_near(image: &dyn IntensitySource, center: Voxel, radius_mm: f64) {
    let sp = image.spacing();
    let d = image.dims().0;
    let h = [0, 1, 2].map(|a| (radius_mm / sp[a]).ceil().max(1.0) as u32);
    image.prefetch(
        [0, 1, 2].map(|a| center[a].saturating_sub(h[a])),
        [0, 1, 2].map(|a| (center[a] + h[a]).min(d[a].saturating_sub(1))),
    );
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
