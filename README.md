# VoxelBase

A high-performance MRI viewer, built to be complete and to be beautiful.
It started as a collaborative segmentation tool for 7T laminar MRI, which it
still is; the current goal is a full browsing platform (layered overlays and
thresholds, time series, layouts, surfaces) drawing on AFNI, BrainVoyager,
FreeSurfer/Freeview and ffs_viewer, with analysis tools to follow.
Work in progress, not clinically validated.

| Document | What it holds |
|---|---|
| [`docs/design/language.md`](docs/design/language.md) | The design language: principles, colour, type, dots, rhythm, tiers |
| [`docs/design/prototype/`](docs/design/prototype/) | Every design board (the source of truth agents share) |
| [`docs/HANDOFF.md`](docs/HANDOFF.md) | How we work, current progress, agreed next steps |
| [`docs/DESIGN.md`](docs/DESIGN.md) | Architecture and implementation details |

The original C99 + raylib viewer lives on the
[`legacy`](../../tree/legacy) branch; `docs/HANDOFF.md` lists what it has that this one
does not yet.

## Crates

| Crate | Status | Purpose |
|---|---|---|
| `vb-core` | ✅ | Volumes, affines, streaming NIfTI-1/2 IO (`.nii`, `.nii.gz`), 32³ brick grid |
| `vb-seg`  | ✅ | Sparse bricked label volume, `StrokeOp` with last-writer-wins merge, conflict detection, per-user undo/redo; sphere, adaptive, geodesic brushes; boundary push/pull; flood fill |
| `vb-render` | ✅ | Headless wgpu slice renderer streaming bricks into a GPU pool (page tables, multiresolution fallback, LRU), sparse label pool, statistical overlays (threshold, sign, fade, colour maps), CPU reference, visual regression |
| `vb-app` | ✅ | UI-free `Viewer` (navigation, editing tools, strokes with live preview, undo/redo, save) + the `voxelbase` GPUI shell |
| `vb-store` | ✅ | Zarr v3 multiscale brick cache: streaming NIfTI conversion, LRU reader, in-memory pyramid |
| `vb-sync` | ✅ | Offline-first collaboration: run-length wire protocol, WebSocket server (`voxelbase-server`) numbering ops (authoritative version) with content-keyed rooms and persistent op logs, reconnecting client, local journal |
| `vb-layers` | ✅ | Cortical depth from a rim: equidistant + equivolume (Waehnert) layers, incremental recompute identical to a full one |
| `vb-mesh` | ✅ | Incremental per-brick Surface Nets (seamless, smoothed) + CPU z-buffer renderer with picking, for the 3D QC view |

## Run

```sh
cargo run --release -p vb-app -- [image.nii.gz] [--labels rim.nii.gz]
cargo run --release -p vb-app -- --screen-shot start.png --size 1200x900  # capture the start window
cargo run --release -p vb-app -- --phantom --screenshot out.png --size 1200x900  # offscreen slices
```

Start-window screenshots open the normal GPUI window and exit after capture
(macOS or X11 with ImageMagick `import`). An image path or `--phantom` selects
the existing offscreen slice render.

### Surface and mesh readers

The standalone library API in `vb_mesh::import` reads FreeSurfer binary
triangle surfaces such as `lh.white` and `rh.pial`, OBJ geometry with
triangles or convex polygon faces, and ASCII or binary STL. OBJ and STL
retain their native coordinates. OBJ import uses geometry without materials
or textures.

The FreeSurfer reader preserves vertex order for future surface overlays
and exposes valid embedded reconstruction geometry. The `vb_core::mgh`
module exposes the same geometry model and frame reads for MGH/MGZ images
with valid RAS information. For a standard tkReg RAS surface, use
`Geometry::tkr_to_scanner` with that surface's reconstruction geometry.
Use an explicit matching reference when the embedded geometry is absent.
The readers are available independently of the viewer.

`vb_mesh::freesurfer::FreeSurferSubject::open(path)` catalogs a single
subject directory such as `$SUBJECTS_DIR/sub-01`. It discovers `white` and
`pial` surfaces for either hemisphere and `orig`, `T1`, `brain` and
`brainmask` volumes. Partial directories are supported. Browse the
catalog with `surfaces()` and `volumes()`, then read selected files on
demand. A volume name with both extensions prefers `.mgz`. Surface
alignment uses embedded reconstruction geometry or an explicitly
selected matching reference.

The opt-in integration tests compare an actual FreeSurfer reconstruction
and the distributed `fsaverage` surface with NiBabel, and use public OBJ
and STL fixtures:

```sh
qa=target/surface-qa
mkdir -p "$qa/sample/surf" "$qa/sample/mri" "$qa/meshes"
mne=https://raw.githubusercontent.com/mne-tools/mne-testing-data/20cc221d737a37a6ee3a9c007e91bd69541fefe9/subjects/sample
for file in surf/lh.white mri/T1.mgz; do
    curl -fsSL "$mne/$file" -o "$qa/sample/$file" || exit 1
done
gzip -dc "$qa/sample/mri/T1.mgz" > "$qa/sample/mri/T1.mgh"
models=https://raw.githubusercontent.com/mikedh/trimesh/28802bd988de46663ed599de475f72f3315f5d7c/models
for file in groups.obj quadknot.obj teapot.stl; do
    curl -fsSL "$models/$file" -o "$qa/meshes/$file" || exit 1
done
VOXELBASE_SURFACE_QA="$qa" VOXELBASE_FSAVERAGE="$FREESURFER_HOME/subjects/fsaverage" \
    cargo test -p vb-mesh --test real_import -- --ignored
```

The interface has its own design language
([`docs/design/language.md`](docs/design/language.md)), which grew out of a
study of Nothing's: the image comes first and is never covered or animated;
the chrome is monochrome on an ink ground, with colour reserved for data,
yellow only for Save and red only as dots; Geist, Geist Mono labels and Doto
dot-matrix numbers; dot fields that carry information and, at 96 BPM, the
rhythm of the work; calm by default, details on demand. A 3×8 dot "glyph" in
the header shows who is here, sync state and notes addressed to you.
Behaviour lives in `vb_app::Viewer`; the look lives in
`crates/vb-app/src/bin/voxelbase/ui.rs`.

Opening an image converts it once into a brick cache (`--cache DIR`, default
`~/.cache/voxelbase`); later opens reuse it, and only the bricks on screen are
read and sent to the GPU, so volumes larger than RAM or VRAM work. Without an
image a synthetic MP2RAGE-like phantom is shown.

| | |
|---|---|
| view | left drag = crosshair (navigate tool), right drag = crosshair (any tool), wheel = one slice, ctrl+wheel or `+`/`-` = zoom, `0` reset, `l` labels on/off, `c` colormap |
| tools | `v` navigate, `b` brush, `a` adaptive, `g` geodesic, `o` grow border, `i` shrink border (`t` cycles); all also on the tool rail |
| edit | `1`–`9` label, `e` erase, `[` `]` brush size (mm), `d` 2D/3D, `k` keep other labels, `esc` cancel stroke |
| layers | `y` show cortical layers from the rim (1 CSF border, 2 WM border, 3 GM), updated live while editing; `u` equivolume / equidistant; `,` `.` fewer / more layers |
| history | ctrl+z undo, ctrl+shift+z / ctrl+y redo (own edits only), ctrl+s save (`--save FILE`) |

Linux build dependencies for GPUI (Ubuntu): `libxkbcommon-dev
libxkbcommon-x11-dev libwayland-dev libvulkan-dev libfontconfig-dev
libx11-xcb-dev libxcb1-dev`.

## Edit together

```sh
cargo run --release -p vb-sync --bin voxelbase-server -- --listen 0.0.0.0:7878 --data ./ops
cargo run --release -p vb-app -- image.nii.gz --labels rim.nii.gz --join ws://server:7878/ --name ana
```

Everyone who opens the same image and initial labels lands in the same room
(the room is a content hash; the server never receives image data). Edits merge
per voxel (last writer wins), undo only reverts your own strokes, late joiners
catch up on what they miss, and each window shows the others' crosshairs.

Offline first: the app starts without waiting for the server and keeps every
edit in a local journal (`<cache>/sessions`). Edits made while offline, or
before a crash, are sent when the server is reachable again; the server numbers
ops in arrival order, which is the room's authoritative version.

Concurrent overwrites (two people painting the same voxels without having seen
each other's stroke) are hatched in magenta and counted in the header; `n` jumps
to the next one, `m` keeps your labels, `h` accepts theirs. A resolution is a
normal undoable edit.

## 3D QC

The fourth pane shows the segmentation's surface, re-meshed brick by brick as
anyone edits (a stroke shows while it is drawn). Drag to rotate, wheel to zoom,
click to move the crosshair to the surface point; `x` cycles all labels / one
rim label, `r` resets the view, `s` hides it.

## Collaboration extras

- **Notes board**: press `;` to pin a note at the crosshair (`@name …` to ask
  someone). Notes sync to everyone, pop a notification for the people they
  concern, show as pins in the slices and in 3D, and can be resolved.
- **Quick ring**: space (or the middle button) opens a radial menu at the
  pointer with a brush-size dial and seven customisable slots.
- **Oblique slices**: shift + right drag (or alt + arrows) tilts a pane around
  the crosshair; `\` resets.

## Performance

On a real 7T MP2RAGE (OpenNeuro ds001168, 240×320×320 @ 0.7 mm) the window
shows in about 0.5 s and the first frame needs about 0.4 s. The 3D surface
builds in the background (half resolution by default for large volumes:
140 ms, 1.2 M triangles; `w` for full resolution). A stroke re-meshes in about
60 ms. Resident memory is about 95 MB at the first frame. Reproduce with
`cargo run --release -p vb-app --example startup -- DIR UNI.nii.gz [INV2.nii.gz]`.
Details in `docs/DESIGN.md` §14.1.

## Editing

Tools: navigate (v), brush (b), adaptive brush (a), geodesic brush (g), grow /
shrink a border (o / i), fill (f). `d` toggles 2D/3D, `k` protects other labels,
`e` erases. Shift+click draws a straight line from the end of the last stroke;
alt+click picks the label under the pointer. `p` is a lasso fill; `z`
interpolates the active label between drawn slices; the tool card has an
intensity window (paint only within a value range) and merge / replace for the
label under the crosshair. Labels have names, colours, visibility and locks,
are shared with collaborators, and load / save as ITK-SNAP tables (FreeSurfer
LUTs import too).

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
