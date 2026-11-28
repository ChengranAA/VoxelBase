# VoxelBase (Rust rewrite)

Collaborative, high-resolution segmentation and viewing for 7T laminar MRI.
Work in progress, not clinically validated.

The design lives in [`docs/DESIGN.md`](docs/DESIGN.md). The original C99 + raylib
viewer is kept in [`legacy/`](legacy/) as a porting reference.

## Crates

| Crate | Status | Purpose |
|---|---|---|
| `vb-core` | ✅ | Volumes, affines, streaming NIfTI-1/2 IO (`.nii`, `.nii.gz`), 32³ brick grid |
| `vb-seg`  | ✅ | Sparse bricked label volume, `StrokeOp` with last-writer-wins merge, per-user undo/redo; sphere, adaptive, geodesic brushes; boundary push/pull |
| `vb-render` | ✅ | Headless wgpu slice renderer (orthogonal + oblique, colormaps, label overlay, crosshair), CPU reference, PNG visual regression |
| `vb-mesh`, `vb-store`, `vb-sync`, `vb-app` | planned | Surface Nets QC, Zarr cache, collaboration server, GPUI app |

## Build

```sh
cargo test

# regenerate visual goldens after an intended rendering change
UPDATE_GOLDEN=1 cargo test -p vb-render --test visual
```

GPU tests use any available adapter; on headless Linux install Mesa's
software Vulkan driver (`mesa-vulkan-drivers`, lavapipe). Set
`VB_REQUIRE_GPU=1` to fail instead of skipping when no adapter exists.
