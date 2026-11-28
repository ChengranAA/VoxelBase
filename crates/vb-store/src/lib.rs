//! Chunked multiscale brick cache.
//!
//! A volume is stored as a Zarr v3 group with one array per resolution
//! level (`0` = full resolution, each next level halves every axis). Chunks
//! are 32³ — exactly the bricks used everywhere else — compressed with zstd.
//! Chunks that are entirely zero are not written (Zarr fill value), so
//! background costs nothing. Group attributes follow the OME-NGFF
//! `multiscales` convention and add a `voxelbase` block (affine, window,
//! source fingerprint), so the cache is also readable from Python
//! (`zarr.open_group(path)`).
//!
//! * [`convert_nifti`]: stream a NIfTI (`.nii` / `.nii.gz`) into a store,
//!   a slab of 32 slices at a time, without loading the whole volume
//! * [`open_or_convert`]: reuse a cached conversion keyed by the source file
//! * [`BrickStore`]: read bricks (LRU-cached) and single voxels

mod convert;
mod store;

pub use convert::{Progress, convert_nifti, default_cache_dir, open_or_convert};
pub use store::{BrickStore, LevelInfo};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("nifti: {0}")]
    Nifti(#[from] vb_core::nifti::NiftiError),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid store {path}: {reason}")]
    Invalid { path: String, reason: String },
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// Affine of resolution `level` given the full-resolution affine: voxel
/// `i` at level `l` is centred on full-resolution coordinate `2^l·i + (2^l−1)/2`.
#[allow(clippy::needless_range_loop)]
pub fn level_affine(base: &vb_core::Affine, level: u32) -> vb_core::Affine {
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

/// Dimensions of resolution `level`.
pub fn level_dims(base: vb_core::Dims, level: u32) -> vb_core::Dims {
    vb_core::Dims(base.0.map(|d| d.div_ceil(1 << level).max(1)))
}
