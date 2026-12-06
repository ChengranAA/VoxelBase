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

/// Element type of the bricks a source keeps (see [`Encoding`]): 8- and
/// 16-bit images stay 8 and 16 bits on disk, in memory and on the GPU;
/// everything else is kept as `f32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrickType {
    U8,
    I8,
    U16,
    I16,
    F32,
}

impl BrickType {
    /// Bytes per element.
    pub fn size(self) -> usize {
        match self {
            Self::U8 | Self::I8 => 1,
            Self::U16 | Self::I16 => 2,
            Self::F32 => 4,
        }
    }

    /// Bytes per brick.
    pub fn brick_bytes(self) -> usize {
        BRICK_VOXELS * self.size()
    }

    /// Zarr `data_type`.
    pub fn zarr_name(self) -> &'static str {
        match self {
            Self::U8 => "uint8",
            Self::I8 => "int8",
            Self::U16 => "uint16",
            Self::I16 => "int16",
            Self::F32 => "float32",
        }
    }

    pub fn from_zarr_name(name: &str) -> Option<Self> {
        Some(match name {
            "uint8" => Self::U8,
            "int8" => Self::I8,
            "uint16" => Self::U16,
            "int16" => Self::I16,
            "float32" => Self::F32,
            _ => return None,
        })
    }

    /// Smallest and largest raw value.
    pub fn range(self) -> (f32, f32) {
        match self {
            Self::U8 => (0.0, u8::MAX as f32),
            Self::I8 => (i8::MIN as f32, i8::MAX as f32),
            Self::U16 => (0.0, u16::MAX as f32),
            Self::I16 => (i16::MIN as f32, i16::MAX as f32),
            Self::F32 => (f32::MIN, f32::MAX),
        }
    }

    /// Write raw values `v` (rounded to the nearest integer and clamped for
    /// integer types) into `out` as little-endian elements.
    pub fn encode_le(self, v: &[f32], out: &mut [u8]) {
        macro_rules! put {
            ($t:ty, $n:expr) => {
                for (o, x) in out.as_chunks_mut::<$n>().0.iter_mut().zip(v) {
                    *o = (x.round() as $t).to_le_bytes(); // `as` saturates
                }
            };
        }
        match self {
            Self::U8 => put!(u8, 1),
            Self::I8 => put!(i8, 1),
            Self::U16 => put!(u16, 2),
            Self::I16 => put!(i16, 2),
            Self::F32 => {
                for (o, x) in out.as_chunks_mut::<4>().0.iter_mut().zip(v) {
                    *o = x.to_le_bytes();
                }
            }
        }
    }
}

/// How a source's raw brick elements map to values:
/// `value = raw · slope + inter` (NIfTI `scl_slope` / `scl_inter`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Encoding {
    pub ty: BrickType,
    pub slope: f32,
    pub inter: f32,
}

impl Encoding {
    /// Plain `f32` values.
    pub const F32: Self = Self {
        ty: BrickType::F32,
        slope: 1.0,
        inter: 0.0,
    };

    /// The value of raw element `raw`.
    #[inline]
    pub fn value(&self, raw: f32) -> f32 {
        raw * self.slope + self.inter
    }

    /// The value every element of a brick not stored has (raw zero).
    pub fn blank(&self) -> f32 {
        self.inter
    }

    /// Values of the raw elements `raw` (native byte order) into `out`.
    pub fn decode(&self, raw: &[u8], out: &mut [f32]) {
        let (a, b) = (self.slope, self.inter);
        macro_rules! get {
            ($t:ty, $n:expr) => {
                let src = raw.as_chunks::<$n>().0;
                if a == 1.0 && b == 0.0 {
                    for (o, c) in out.iter_mut().zip(src) {
                        *o = <$t>::from_ne_bytes(*c) as f32;
                    }
                } else {
                    for (o, c) in out.iter_mut().zip(src) {
                        *o = <$t>::from_ne_bytes(*c) as f32 * a + b;
                    }
                }
            };
        }
        match self.ty {
            BrickType::U8 => {
                get!(u8, 1);
            }
            BrickType::I8 => {
                get!(i8, 1);
            }
            BrickType::U16 => {
                get!(u16, 2);
            }
            BrickType::I16 => {
                get!(i16, 2);
            }
            BrickType::F32 => {
                get!(f32, 4);
            }
        }
    }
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
    /// One brick of values (x fastest, `BRICK_VOXELS` long, blank outside
    /// the volume).
    fn brick(&self, level: u32, c: BrickCoord) -> std::sync::Arc<[f32]>;
    /// How [`BrickSource::raw_brick`]'s elements map to values. A source
    /// that overrides this must override `raw_brick` too.
    fn encoding(&self) -> Encoding {
        Encoding::F32
    }
    /// Brick `c` as kept: `BRICK_VOXELS` raw elements of
    /// [`BrickSource::encoding`]'s type in native byte order (a GPU takes
    /// them as they are), or `None` when the source knows without reading
    /// that every element is zero (a store does not keep those).
    fn raw_brick(&self, level: u32, c: BrickCoord) -> Option<std::sync::Arc<[u8]>> {
        let b = self.brick(level, c);
        Some(b.iter().flat_map(|v| v.to_ne_bytes()).collect())
    }
    /// The bricks about to be read, most wanted first: a source that is
    /// slow one brick at a time (over a network) may ask for them all at
    /// once. A hint; nothing need come of it.
    fn want(&self, _keys: &[(u32, BrickCoord)]) {}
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

    /// Whether brick `c` is all 0 known without reading it (a sparse
    /// volume keeps no such brick). False when not known.
    fn known_empty(&self, _c: BrickCoord) -> bool {
        false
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

    fn known_empty(&self, c: BrickCoord) -> bool {
        (**self).known_empty(c)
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

    #[test]
    fn raw_elements_round_trip_every_type() {
        let v = [0.0f32, 1.4, -1.6, 200.0, 300.0, -40000.0, 70000.0, 0.5];
        for (ty, want) in [
            (BrickType::U8, [0.0, 1.0, 0.0, 200.0, 255.0, 0.0, 255.0, 1.0]),
            (BrickType::I8, [0.0, 1.0, -2.0, 127.0, 127.0, -128.0, 127.0, 1.0]),
            (BrickType::U16, [0.0, 1.0, 0.0, 200.0, 300.0, 0.0, 65535.0, 1.0]),
            (BrickType::I16, [0.0, 1.0, -2.0, 200.0, 300.0, -32768.0, 32767.0, 1.0]),
            (BrickType::F32, v),
        ] {
            let mut raw = vec![0u8; v.len() * ty.size()];
            ty.encode_le(&v, &mut raw);
            let e = Encoding { ty, slope: 0.5, inter: 10.0 };
            let mut out = [0f32; 8];
            e.decode(&raw, &mut out); // little-endian host
            assert_eq!(out, want.map(|w| w * 0.5 + 10.0), "{ty:?}");
            assert_eq!(BrickType::from_zarr_name(ty.zarr_name()), Some(ty));
        }
    }
}
