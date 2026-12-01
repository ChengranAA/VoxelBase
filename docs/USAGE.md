# Using and developing VoxelBase

The reference that used to be the README: how to run it, every key, the
formats it reads, how to edit together, the library APIs and the tests
against real data. For the design language see
[`design/language.md`](design/language.md); for architecture,
[`DESIGN.md`](DESIGN.md); for progress and plans, [`HANDOFF.md`](HANDOFF.md).

The original C99 + raylib viewer lives on the `legacy` branch;
[`HANDOFF.md`](HANDOFF.md) lists what it has that this one does not yet.

## Crates

| Crate | Status | Purpose |
|---|---|---|
| `vb-core` | ✅ | Volumes, affines, streaming NIfTI-1/2 IO (`.nii`, `.nii.gz`, `.nii.zst`), 32³ brick grid |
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
cargo run --release -p vb-app -- image.nii.gz --screen-shot out.png --size 1200x900  # offscreen slices
```

Start-window screenshots open the normal GPUI window and exit after capture
(macOS or X11 with ImageMagick `import`). An image path selects
the existing offscreen slice render.

Opening a 3D NIfTI image converts it once into a brick cache (`--cache DIR`, default
`~/.cache/voxelbase`); later opens reuse it, and only the bricks on screen are
read and sent to the GPU, so volumes larger than RAM or VRAM work. Launch
without an image to open the start screen.

### Keys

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

## Image formats

- NIfTI opens from files and workspaces, including 4D `.nii.zst` and Zstandard-compressed label maps. Use `--save labels.nii.zst` to write compressed labels.
- DICOM loads directly with [DICOM-rs](https://github.com/Enet4/dicom-rs), with OpenJPEG for JPEG 2000. Open a DICOM folder to browse its series by study, or any file of a series. Classic slice stacks and enhanced multiframe images become 3D volumes; Siemens mosaics open as 4D runs. Series that cannot form one volume are listed with the reason. Patient information is never shown or exported.
- DICOM originals are read-only. Segmentations and exports go beside the folder (`P0142/` → `P0142-voxelbase/`), or into `derivatives/voxelbase/sub-XX/` for DICOM under a BIDS `sourcedata/sub-XX/`; when that is not writable, into `$VOXELBASE_CONFIG/dicom-labels`.
- Also read: MGH/MGZ, NRRD, MetaImage, Analyze and two-file NIfTI, AFNI `.HEAD/.BRIK`, MRtrix `.mif`/`.mif.gz`, MINC 1, Philips PAR/REC, BrainVoyager VMR/VTC/VMP/SRF/SMP; FreeSurfer surfaces, OBJ, STL and GIfTI as mesh layers with curvature, thickness, annotations and GIfTI maps; dense CIFTI-2 as surface maps. MINC 2 (HDF5) and parcellated CIFTI are listed but not read. See [`design/formats.md`](design/formats.md).
- Export from a file's ⋯ menu: NIfTI `.nii.gz` (default), `.nii.zst`, or NIfTI with a BIDS-style JSON sidecar.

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

## Look and feel

The interface has its own design language
([`design/language.md`](design/language.md)), which grew out of a
study of Nothing's: the image comes first and is never covered or animated;
the chrome is monochrome on an ink ground, with colour reserved for data,
yellow only for Save and red only as dots; Geist, Geist Mono labels and Doto
dot-matrix numbers; dot fields that carry information and, at 96 BPM, the
rhythm of the work; calm by default, details on demand. A 3×8 dot "glyph" in
the header shows who is here, sync state and notes addressed to you.
Behaviour lives in `vb_app::Viewer`; the look lives in
`crates/vb-app/src/bin/voxelbase/ui.rs`.

## Performance

On a real 7T MP2RAGE (OpenNeuro ds001168, 240×320×320 @ 0.7 mm) the window
shows in about 0.5 s and the first frame needs about 0.4 s. The 3D surface
builds in the background (half resolution by default for large volumes:
140 ms, 1.2 M triangles; `w` for full resolution). A stroke re-meshes in about
60 ms. Resident memory is about 95 MB at the first frame. Reproduce with
`cargo run --release -p vb-app --example startup -- DIR UNI.nii.gz [INV2.nii.gz]`.
Details in [`DESIGN.md`](DESIGN.md) §14.1.

## Library APIs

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

### Siemens mosaic

`vb_app::dicom::mosaic::MosaicSeries::open(paths)` inspects one classic
Siemens MR acquisition with CSA2 headers. It exposes grid dimensions, the RAS
affine, frame count and nominal TR in seconds. `frame(index)` decodes one
volume on demand and returns a `Volume<f32>`. The API accepts files in any
order. It sorts by Temporal Position Identifier when present on every file
and by Instance Number when absent. Supply one echo and one spatial grid per
call. This API is currently available to library callers.

## Tests with real images

### Formats

The opt-in `real_formats` tests use [3D Slicer's de-identified head MRI](https://github.com/Slicer/Slicer/blob/main/Applications/SlicerApp/Testing/Python/DICOMReaders.py), an [enhanced CT fixture from pydicom](https://github.com/pydicom/pydicom-data/blob/abc42b90985fb6cf385aa4af766d2c9c94a257a4/data_store/data/eCT_Supplemental.dcm), and T1w/BOLD scans from [OpenNeuro ds001168](https://openneuro.org/datasets/ds001168). With the OpenNeuro dataset under `target/real-bids`, prepare the fixtures and run:

```sh
qa=target/format-qa
mkdir -p "$qa/enhanced-ct"
sha=899f3f8617ca53bad7dca0b2908478319e708b48ff41dfa64b6bac1d76529928
curl -fL "https://github.com/Slicer/SlicerTestingData/releases/download/SHA256/$sha" -o "$qa/slicer-mr.zip"
printf '%s  %s\n' "$sha" "$qa/slicer-mr.zip" | shasum -a 256 -c
unzip -o "$qa/slicer-mr.zip" -d "$qa/slicer-mr"
curl -fL "https://raw.githubusercontent.com/pydicom/pydicom-data/abc42b90985fb6cf385aa4af766d2c9c94a257a4/data_store/data/eCT_Supplemental.dcm" -o "$qa/enhanced-ct/scan.dcm"
session=target/real-bids/sub-01/ses-1
for file in "$session/anat/sub-01_ses-1_T1w.nii.gz" "$session/func/sub-01_ses-1_task-rest_acq-prefrontal_bold.nii.gz"; do
    name=${file##*/}
    gzip -dc "$file" | zstd -o "$qa/${name%.gz}.zst"
done
VOXELBASE_FORMAT_QA="$qa" VOXELBASE_FORMAT_BIDS=target/real-bids \
    cargo test -p vb-app --test real_formats -- --ignored
```

### Readers against other software

The opt-in `real_readers` tests check every reader on real files against
independent software, with nothing downloaded: Philips PAR/REC, MINC 1 and
GIfTI from NiBabel's test data; AFNI's TT_N27 template as AFNI wrote it and
as ANTs (NRRD, MetaImage), MRtrix (`.mif`, `.mif.gz`), FreeSurfer (MGZ,
MINC) and AFNI (Analyze) convert it; CIFTI-2 written by NiBabel. NiBabel's
reading is the reference, compared voxel by voxel in world coordinates.
BrainVoyager is checked on its own files: its Colin27 VMR must land on
AFNI's Colin27 (and fit worse mirrored), a subject's VMP, SRF and SMP
must fit its VMR, and a real VMR and VMP, and a VTC written from a real
BOLD run, must match [bvbabel](https://github.com/ofgulban/bvbabel) value
for value in RAS order (set `BVBABEL_DIR`, `BV_VMR`, `BV_VMP`, `BOLD`).
With a bvbabel checkout as `BVBABEL_DIR`, every file in its `test_data`
(VMR versions 2 and 4, VTC, VMPs including a lag / correlation map, SRFs,
an SMP) must match it too.
Connectome Workbench CIFTI files come from NiBabel's
[nitest-cifti2](https://github.com/demianw/nibabel-nitest-cifti2) data
(about 4 MB; set `CIFTI_REAL` to their folder):

```sh
mkdir -p target/cifti-real
base=https://raw.githubusercontent.com/demianw/nibabel-nitest-cifti2/master
for f in ones.dscalar.nii Conte69.MyelinAndCorrThickness.32k_fs_LR.dscalar.nii \
         Conte69.MyelinAndCorrThickness.32k_fs_LR.dtseries.nii \
         Conte69.parcellations_VGD11b.32k_fs_LR.dlabel.nii; do
    curl -fsSL "$base/$f" -o "target/cifti-real/$f"
done
```

```sh
FS_LICENSE=~/freesurfer/license.txt NIBABEL_PYTHON=/path/to/python-with-nibabel \
    tools/real-readers/prepare.sh target/real-readers
VOXELBASE_REAL_READERS=$PWD/target/real-readers \
VOXELBASE_REAL_MNI=$PWD/target/real-readers/MNI_caez_N27+tlrc.HEAD \
VOXELBASE_REAL_BV_MNI_VMR=~/Documents/BrainVoyager/MNITemplates/MNI_Colin27_T1_BRAIN.vmr \
VOXELBASE_REAL_BV_SUBJECT=~/Documents/BrainVoyager/SampleData/NB_GSGData \
    cargo test -p vb-app --test real_readers -- --ignored
```

### Surfaces and meshes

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

### Siemens mosaic

Use two real Siemens Prisma EPI series from the pinned
[dcm_qa_mosaic dataset](https://github.com/neurolabusc/dcm_qa_mosaic/tree/8d2dfb0efce9145e2912eed31838e0eb52c7b42a/In)
to check both foot-to-head and head-to-foot slice numbering against NiBabel:

```sh
qa=target/format-qa/siemens-mosaic
base=https://raw.githubusercontent.com/neurolabusc/dcm_qa_mosaic/8d2dfb0efce9145e2912eed31838e0eb52c7b42a/In
for pair in ep2d_Asc_2:0001 ep2d_Int_HF_5:0004; do
    series=${pair%:*}
    prefix=${pair#*:}
    mkdir -p "$qa/In/$series"
    for index in 0001 0002 0003 0004 0005 0006; do
        name="IM-$prefix-$index.dcm"
        curl -fsSL "$base/$series/$name" -o "$qa/In/$series/$name" || exit 1
    done
done
VOXELBASE_MOSAIC_QA="$qa/In" cargo test -p vb-app --test real_mosaic -- --ignored
```

## Build

Every push to `main` and every pull request runs
[CI](../.github/workflows/ci.yml): clippy (`-D warnings`) and the tests on
Linux, with the GPU tests on Mesa's lavapipe; clippy on macOS; and the whole
UI lint, every test at every size in both languages, under Xvfb
(`tools/ci/ui-lint.sh`). Before a push, the hook in `tools/hooks` (install
with `git config core.hooksPath tools/hooks`) runs only the UI lint tests
the pushed commits touch, in Docker; `VB_SKIP_UI_LINT=1` skips it. The
whole suite locally is `tools/ui-lint/run.sh --all`.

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
