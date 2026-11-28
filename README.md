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
| `vb-app` | ✅ | `Viewer` state (layout, click/scroll/zoom) + `voxelbase` GPUI shell |
| `vb-mesh`, `vb-store`, `vb-sync` | planned | Surface Nets QC, Zarr cache, collaboration server |

## Run

```sh
cargo run --release -p vb-app -- [image.nii.gz] [--labels rim.nii.gz]
cargo run --release -p vb-app -- --screenshot out.png --size 1200x900   # no window
```

Without an image a synthetic MP2RAGE-like phantom is shown. Click/drag moves
the crosshair, the wheel moves one slice per notch, ctrl+wheel or `+`/`-`
zooms, `0` resets, `l` toggles labels, `c` cycles the colormap.

Linux build dependencies for GPUI (Ubuntu): `libxkbcommon-dev
libxkbcommon-x11-dev libwayland-dev libvulkan-dev libfontconfig-dev
libx11-xcb-dev libxcb1-dev`.

## Build

```sh
cargo test

# regenerate visual goldens after an intended rendering change
UPDATE_GOLDEN=1 cargo test -p vb-render --test visual
```

GPU tests use any available adapter; on headless Linux install Mesa's
software Vulkan driver (`mesa-vulkan-drivers`, lavapipe). Set
`VB_REQUIRE_GPU=1` to fail instead of skipping when no adapter exists.

End-to-end GUI test (real GPUI window under Xvfb, driven with xdotool, panes
compared pixel-for-pixel with the offline render):

```sh
sudo apt install xvfb xdotool imagemagick mesa-vulkan-drivers
VB_GUI_TEST=1 cargo test -p vb-app --test gui
```
