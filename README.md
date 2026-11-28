# VoxelBase (Rust rewrite)

Collaborative, high-resolution segmentation and viewing for 7T laminar MRI.
Work in progress, not clinically validated.

The design lives in [`docs/DESIGN.md`](docs/DESIGN.md). The original C99 + raylib
viewer is kept in [`legacy/`](legacy/) as a porting reference.

## Crates

| Crate | Status | Purpose |
|---|---|---|
| `vb-core` | ✅ | Volumes, affines, streaming NIfTI-1/2 IO (`.nii`, `.nii.gz`), 32³ brick grid |
| `vb-seg`  | ✅ | Sparse bricked label volume, `StrokeOp` with last-writer-wins merge, per-user undo/redo, sphere + adaptive brushes |
| `vb-mesh`, `vb-store`, `vb-render`, `vb-sync`, `vb-app` | planned | Surface Nets QC, Zarr cache, wgpu, collaboration server, GPUI app |

## Build

```sh
cargo test
```
