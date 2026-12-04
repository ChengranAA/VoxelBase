<p align="center"><img src="docs/readme/header.svg" alt="VOXELBASE" width="100%"></p>

<p align="center"><b>The image comes first. The interface stays quiet.</b><br>
An MRI viewer for reading, segmenting and checking brains, alone or together.</p>

<p align="center"><img src="docs/readme/hero.png" alt="VoxelBase: a 7T T1w with cortical labels, three views, the cursor readout and the brush card" width="100%"></p>

> *It doesn't have to be the easiest tool you use, but it must be the most beautiful one.*

Monochrome on ink. Colour belongs to the data. Yellow only for Save, red only as a dot.
Calm by default, details when you ask.

&nbsp;

### `01 / OPEN`

Open a folder and it is all there: NIfTI, DICOM, MGH, NRRD, AFNI, MRtrix,
MINC, PAR/REC, BrainVoyager, surfaces and CIFTI. Several folders side by side,
subfolders as a tree. Patient information is never shown.

<details>
<summary><sub><code>EVERY FORMAT</code></sub></summary>

&nbsp;

NIfTI-1/2 (`.nii`, `.nii.gz`, `.nii.zst`) · DICOM folders by study and series,
enhanced multiframe, Siemens mosaics as 4D runs, JPEG 2000 · MGH/MGZ · NRRD ·
MetaImage · Analyze · AFNI `.HEAD/.BRIK` · MRtrix `.mif` · MINC 1 · Philips
PAR/REC · BrainVoyager VMR/VTC/VMP/SRF/SMP · FreeSurfer surfaces, GIfTI, OBJ,
STL with curvature, thickness and annotations · dense CIFTI-2 on surfaces.

Each reader is checked voxel by voxel against NiBabel, AFNI, FreeSurfer,
MRtrix, ANTs and bvbabel on real data.
</details>

&nbsp;

### `02 / READ`

A DICOM series opens as film. Square tiles round the slice you are on, a
localizer that shows where each tile sits, the current slice framed in red.
Scroll a row, ⇧ a page, double-click to see one slice alone.

<p align="center"><img src="docs/readme/mosaic.png" alt="MOSAIC: a sagittal DICOM series as tiles with a localizer" width="100%"></p>

&nbsp;

### `03 / FAST`

Volumes are cut into 32³ bricks and streamed to the GPU. Only what is on
screen is loaded, so a volume larger than memory still opens at once.

<p align="center"><img src="docs/readme/stats.svg" alt="0.5 s window, 0.4 s first frame, 95 MB, 60 ms stroke re-mesh on a 7T MP2RAGE" width="100%"></p>

&nbsp;

### `04 / TOGETHER`

Everyone paints the same labels at the same time. You see each other's
cursors, notes arrive where they point, and undo only takes back your own
strokes. Offline work waits in a journal and catches up later. A conflict is
hatched in the image until someone decides.

<p align="center"><img src="docs/readme/together.png" alt="A note from a colleague, their cursor in the image, the presence glyph and the offline journal" width="100%"></p>

&nbsp;

### `05 / SEGMENT`

Made for 7T cortical layers. Sphere, adaptive and geodesic brushes; grow and
shrink a border; lasso, fill and interpolate between slices. Depth from the
rim, equidistant or equivolume, updates while you paint. The 3D surface
re-meshes brick by brick under your stroke.

&nbsp;

---

```sh
cargo run --release -p vb-app -- path/to/folder-or-image
```

<sub><code>USER MANUAL (中文, step by step)</code> → [docs/manual/README.md](docs/manual/README.md)
&nbsp;·&nbsp; <code>KEYS · FORMATS · EDITING TOGETHER · LIBRARY APIS · TESTS</code> → [docs/USAGE.md](docs/USAGE.md)
&nbsp;·&nbsp; <code>DESIGN LANGUAGE</code> → [docs/design/language.md](docs/design/language.md)
&nbsp;·&nbsp; <code>ARCHITECTURE</code> → [docs/DESIGN.md](docs/DESIGN.md)
&nbsp;·&nbsp; <code>PROGRESS</code> → [docs/HANDOFF.md](docs/HANDOFF.md)</sub>

<sub>Rust · GPUI · wgpu. Work in progress, not clinically validated. The original C viewer is on the [`legacy`](../../tree/legacy) branch.
Pictures: real renders from VoxelBase, framed in HTML (`tools/readme/`).</sub>
