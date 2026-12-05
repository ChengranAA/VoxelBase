//! Core data model for VoxelBase.
//!
//! This crate has no GPU or UI dependencies so it can be used from the
//! viewer, the CLI, the sync server and plugins alike.

pub mod affine;
pub mod brick;
pub mod bv;
pub mod mgh;
pub mod minc;
pub mod nifti;
pub mod parrec;
pub mod synthetic;
pub mod volfmt;
pub mod volume;

pub use affine::Affine;
pub use brick::{
    BRICK_SIZE, BRICK_VOXELS, BrickCoord, BrickGrid, BrickSource, BrickType, Encoding, LabelSource,
    SEQUENTIAL_LABEL_BASE, level_affine, level_dims,
};
pub use volume::{
    Dims, IntensitySource, Volume, Voxel, prefetch_around, prefetch_near, sample_level,
};
