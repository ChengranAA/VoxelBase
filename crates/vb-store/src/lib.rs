//! Chunked multiscale brick cache.
//!
//! A volume is stored as a Zarr v3 group with one array per resolution
//! level (`0` = full resolution, each next level halves every axis). Chunks
//! are 32³ — exactly the bricks used everywhere else — compressed with zstd,
//! 8 × 8 × 1 of them to a file (Zarr's `sharding_indexed`, the index at the
//! end; stores from before shards hold a file per chunk and still read).
//! 8- and 16-bit images keep their type (and NIfTI scaling, in the
//! `voxelbase` block); everything else is `f32`. Chunks that are entirely
//! zero are not written (Zarr fill value), so background costs nothing.
//! Float images whose values are all whole numbers in 16-bit range are
//! kept as 16 bits. Bricks go through a [`codec::Filter`] before zstd
//! (prediction and byte planes), so the layout follows Zarr v3 but the
//! chunks are VoxelBase's own: the cache is internal. Group attributes
//! follow the OME-NGFF `multiscales` convention and add a `voxelbase`
//! block (affine, window, filter, source fingerprint).
//!
//! * [`convert_nifti`]: stream a NIfTI (`.nii`, `.nii.gz`, or `.nii.zst`) into a store,
//!   in one pass, a slab of 32 slices at a time, without loading the whole volume
//! * [`open_or_convert`]: reuse a cached conversion keyed by the source file
//! * [`BrickStore`]: read bricks (LRU-cached) and single voxels

pub mod codec;
mod convert;
pub mod frames;
mod memory;
mod store;

pub use convert::{Progress, convert_nifti, default_cache_dir, open_or_convert};
pub use memory::{MemoryPyramid, downsample};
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

pub use vb_core::{level_affine, level_dims};
