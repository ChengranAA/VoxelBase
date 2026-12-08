---
name: rim-segmentation
description: Segment or improve a LayNii rim (1 CSF, 2 WM, 3 GM) on 7T MP2RAGE to the level of a layer-fMRI expert, using VoxelBase's own tools through `voxelbase ctl` and measuring with the `rimqc` example. Use when asked to segment grey/white matter for layer analysis, to fix, check or continue a rim.
---

# Rim segmentation for layer analysis

A rim is the label volume LN2_LAYERS reads: 1 = CSF side (outer), 2 = WM
side (inner), 3 = GM to layer, 0 = ignore. What an expert's rim has:

- one GM piece and one WM piece; no islands, no one-voxel holes;
- the GM/WM border on the image's GM/WM edge, judged locally (B1 makes
  the same tissue brighter or darker across the head);
- CSF between every pair of banks that touch ("kissing" gyri, the two
  hemispheres at the midline), so no GM is layered across a sulcus;
- smooth borders (no one-voxel spikes);
- deep GM (thalamus, basal ganglia), brainstem and ventricles on the WM
  side (2), cerebellum and everything outside the brain on the CSF side (1);
- regions with no usable contrast (B1 dropout) marked 1 and reported, not
  guessed.

The edits are made the way a person makes them: in the running app, with
its tools, every edit undoable. `rimqc` only measures and plans; the app
makes every change. Look at the result after every pass (`--crop`); the
numbers alone have misled before (see the dark dots below).

## Setup

```bash
cargo build --release -p vb-app && target/release/voxelbase --ctl IMAGE --labels RIM &
export VOXELBASE_CTL=/path/to/ctl.sock   # if the app was started with its own socket; lsof -p PID shows it
cargo build --release -p vb-layers --example rimqc
```

`rimqc RIM T1` (T1 = the MP2RAGE UNI on the same grid) prints the report;
the other modes are below. All paths in its plans are mm, as ctl wants.

Run a plan from zsh with word splitting, ignoring one failed line rather
than stopping (`ctl run` stops at the first error):

```zsh
while read -r line; do voxelbase ctl ${=line} >/dev/null || echo "$line" >> failed; done < plan.ctl
```

### Without the app, and from another start

`rimqc RIM T1 --apply OUT PLAN…` does what the app does with a plan
(`label set`, `stroke`, `merge`) straight on the file: equal voxel for
voxel to the app on sub-01. Use it to chain a whole run (sub-02 took 52
steps), one file per step, and look at the crops in between.

No rim yet: `mri_synthseg --i T1w --o seg --robust` (FreeSurfer), then
`mri_convert -rl T1w -rt nearest seg seg07` onto the T1 grid, then
`rimqc seg07 T1 --from-synthseg rim-s0.nii.gz` (cortex → 3; WM,
ventricles, deep GM, brainstem, ventral DC, choroid plexus → 2;
cerebellum, hippocampus, amygdala, CSF → 1). Its 1 mm cortex spills into
the sulci: run step 4b (pial) after step 9.

## The loop

Each pass: plan from the file the app has → apply in the app → `save as`
a new name → QC that file → `--crop` the largest clusters and look.

1. **Report.** `rimqc RIM T1`. Targets reached on ds001168 sub-01 (0.7 mm):
   GM/WM border voxels that look like the other tissue ≈ 1% each way,
   spikes 0.013%, one-voxel holes 170, GM thicker than 5 mm 4.9% (crowns,
   fundi and tangential cuts keep some), WM in one piece, Euler number of
   WM −45 and of GM+WM −366 (the rest is in the brainstem and basal
   ganglia boxes, which no layer uses).

   Order that got there: islands → fused ×2 → wm ×2 → spikes (v4k), then
   topology (below) → islands 3 → islands 2 → spikes → topology again →
   fused ×2 → islands 3 → topology → islands 3 → spikes. Each topology
   round lets the next fused pass see the banks it opened.
2. **Islands.** `--islands plan.ctl --from 2`, apply, save; then
   `--from 1`, apply, save; then `--from 3` after any pass that cuts GM.
   One source label per pass (see pitfalls). Rules: a piece goes to the
   label around it; CSF dots inside GM go to GM only when GM-bright (dark
   dots are sulcal CSF seen in part — keep them); GM pieces touching WM
   stay (cortex cut off by a sulcus line).
3. **Fused banks.** `--fused plan.ctl`: where two face-neighbouring GM
   voxels have their nearest WM more than 3 mm apart they lie on two
   banks; the darker one, if darker than the local GM median, becomes CSF.
   Run it twice: the first lines reveal the next ones. Then islands
   `--from 3`.
4. **GM/WM border.** `--wm plan.ctl` (writes `plan.ctl` → 2 and
   `plan.ctl.shrink` → 3): border voxels clearly on the other side of the
   local cut (past a quarter of the gap). Two passes, then islands
   `--from 2`. Large dark WM clusters are deep GM kept as 2 on purpose.
4b. **GM/CSF border.** `--pial plan.ctl` (→ 1): GM touching CSF and not
   WM, darker than a quarter of the way from CSF to the local GM median,
   darkest first, each only if it is a simple point of GM+WM. The CSF
   level is k-means over tissue plus the CSF beside GM; over tissue alone
   the darkest class is GM and it peels the cortex away (150 mL in three
   passes). Do not smooth: sulcal CSF blurs up to GM. Three passes
   converge (sub-02: 87k → 32k → 13k). It leaves one-voxel GM tips, and
   spikes removes them without a topology check (Euler −5 → −304), so
   follow with spikes, islands 3, topology 2, topology 23, islands 3,
   islands 2. Not needed when the start was drawn on this image (sub-01:
   5.4k voxels, 0.5% of GM).
5. **Spikes.** `--spikes plan.ctl` (`plan.ctl.1/2/3`): a GM/WM voxel with
   ≤ 1 face neighbour of its own label takes its neighbours' label.
6. **Topology.** Cortex is a sheet with the topology of a sphere: every
   handle (Euler number below 1) lets layers run through where they
   should not. `--topo plan.ctl 23 --fill` first: the outside grows
   from the volume corner, darkest first; what it cannot reach in small
   (≤ 8), all GM-bright clusters is a bright dot closing a handle → GM.
   Then `--topo plan.ctl 2` (WM grows from its brightest deep voxel,
   brightest first; what it cannot add without making a handle is the
   darkest point of each loop → GM) and `--topo plan.ctl 23` (GM+WM, WM
   first; the leftovers → CSF: this is the sulcal line an expert draws,
   from a dark dot out to the sulcus along the darkest path). Only cut
   clusters ≤ 200 voxels touching GM (resp. CSF) are kept: big sheets are
   the brainstem and basal ganglia drawn as boxes, which no layer uses.
   Large cuts are kept only when they are sheets of GM (≥ 90%) darker on
   average than the GM around them: two hemispheres or two banks touching
   (the occipital poles at the midline were the largest). Cuts split off
   bits: run islands `--from 3` and `--from 2` after. Cutting WM handles
   moves some bright voxels to GM (GM that looks like WM 0.77 → 1.0%): the
   sheet topology wins over a voxel of contrast, as an expert would choose.
   `--show-topo 2|23` marks the cuts in magenta in `--crop`.
7. **Beyond a person: two contrasts, every border voxel at once.**
   `--mrf OUT.nii.gz --inv2 INV2 --only-gw --beta 0.5` writes a new rim
   itself (not through the app). Features: UNI and log INV2, smoothed
   0.5 mm, z-scored over the brain. Each label gets a Gaussian per 16³
   block from its confident voxels in the 48³ around (B1 taken out), one
   covariance pooled from GM and WM (a class's own lets broad GM win
   every partial-volume voxel). ICM over voxels ≤ 3 from GM; a change is
   made only if it is a simple point of WM (26 and 6) and of GM+WM, so
   the topology from step 6 survives. Then load it (`seg load`) and run
   islands 3, islands 2, spikes, topology, islands 3 in the app.
   Judge it by the threshold-free `mean step across the border`
   (mean image step over every WM|GM and GM|CSF face): on sub-01 the
   WM−GM step rose 537 → 576, GM > 5 mm 4.87 → 4.5%, median thickness
   2.80 → 2.68 mm. UNI alone changes nothing (the wm passes already put
   the border on UNI), so the gain is INV2's, and it shows on UNI's own
   step. Not on the CSF side: the CSF class (two voxels out from GM)
   holds dura and vessels, and the GM−CSF step fell 532 → 485.
8. **Anatomy by shape: vessels and dura.** `--ridge plan.ctl`: Hessian
   eigenvalues of UNI smoothed 0.7 mm. Vessels are bright tubes, dura,
   falx and sinuses bright sheets, each with dark CSF on both sides
   (−λ3 above the 95th percentile of interior GM). GM on the pial side,
   on a ridge, brighter than halfway to the local WM and not touching WM
   → CSF (`plan.ctl`; 10 418 voxels on sub-01: the falx at the posterior
   midline, vessels lying in sulci). Run with `PLANS_EXTRA=/dev/null` so
   `plan.ctl.gm` (flat GM-bright CSF: possible missed cortex, but also
   sulcal partial volume) is not painted. Then islands 3 (it frees GM
   strips of dura and tentorium), spikes.
9. **Anatomy by thickness.** `--far plan.ctl [--mm 5] [--deep I J K …]`:
   cortex is ≤ ~4.5 mm thick, so GM farther than 5 mm from WM along GM is
   not cortex: the seam of fused banks or hemispheres, sinus in the
   fissure, GM in the Sylvian cistern, extracranial strips → CSF. Look at
   the largest clusters first; the medial temporal ones (amygdala,
   hippocampus, both sides) are nuclei, not six-layer cortex: name them
   with `--deep` (→ 2 in `plan.ctl.deep`). Then islands 3, topology 23,
   islands 3, spikes, topology 2, islands 2. On sub-01: > 5 mm 4.5 →
   0.4%, thickness p95 4.8 → 4.1 mm, holes 110 → 49. Islands 2 then
   turned the deep nuclei (cut off from the WM) into 1: both exclude them
   from layering.
   Do not judge steps 8–9 by the GM−CSF step: vessels made CSF are
   bright, so the step falls (536 → 494) while the labels get righter.
10. **Look.** `--crop I J K out.png [--half 36] [--show-fused]`: axial |
   coronal | sagittal through a voxel, ×4; yellow GM/WM, cyan GM/CSF, red
   WM/CSF; GM tinted green, WM blue. Check the largest clusters of each
   problem the report lists, and the midline. In noisy places add
   `--smooth 1`; `--hist` gives a box's values per label.

## Tools in the app, as ctl uses them

- `merge X Y Z`: the connected (6-neighbour) piece under the point takes
  the current label (`label set L`). It has no size limit.
- One voxel: `tool brush`, `brush 3d`, `brush size 0.3`, `brush range
  off`, then `stroke X1 Y1 Z1 X2 Y2 Z2` paints the voxels along the line
  (one voxel wide). ~35 ms per command.
- `grow|shrink X Y Z --steps K` moves one label's border inside a sphere of
  the brush radius, respecting `brush range`.

## Pitfalls (each happened)

- **A merge floods the background.** Merges create their target label,
  which can join pieces the plan listed as separate: a WM island turned
  CSF connected a CSF dot to the background, and merging the dot turned
  the whole background into GM. Plan one source label per pass, from the
  saved result of the previous pass.
- **`save` writes where the app thinks, not where you think.** After `seg
  load`, `save` wrote the default `*_desc-voxelbase_dseg.nii.gz`, not the
  loaded file; the next plan was made from the stale file. Always `save as`
  a new name and plan from that name. (`save as` refuses an existing name.)
- **Undo is not a rollback.** Thousands of undos left the app in a state
  whose counts matched the saved file but whose voxels did not. To go
  back, `save as` a scratch name (so nothing is unsaved) and `seg load` the
  good file.
- **zsh does not split `$line`**: use `${=line}`, or every command fails.
- **Dark CSF dots in GM are sulci.** Filling them as "vessel dots" fused
  the banks they marked (thick GM rose from 7.9% to 9.5%).
- **A global GM/WM threshold is wrong by B1:** it called 9.7% of the GM
  border WM-like; local blocks gave 2.4%.
- **INV2 can add GM, never remove tissue:** in low-B1 temporal lobe a low
  INV2 cut erased whole gyri (from the first rim).
- **B1 dropout (inferior temporal at 7T):** UNI, INV1, INV2 and the T1 map
  all lose GM/WM contrast; mark it 1 and say so. Tried on ds001168 sub-01
  (right inferior temporal, k ≈ 115–140): smoothed 1 mm (`--smooth 1
  --crop`), gyri show faintly, but `--hist` shows the UNI noise outside
  the brain has the same values as the tissue (≈ 2000–2800) and INV2
  falls to a third of the cortex above. Growing GM a voxel layer at a
  time with local cuts on the smoothed image barely advanced, filled
  sulcal dots instead and raised thick GM (6.15 → 6.31%): dropped.
  Report the region; whoever analyses layers there should mask it.
- **GM with no WM core outside the brain:** the thickest leftover
  clusters (anterior temporal, beside the orbit) are strips of
  extracranial tissue as bright as GM in UNI. Islands keep them when they
  touch WM somewhere; remove them by hand after looking, not by number.
- **Check that a parameter acts.** The first MRF runs gave the same
  voxels for β from 0.3 to 100: the covariance was rebuilt from its
  inverse with e^(−ln det) instead of e^(ln det), so the data term was
  flat and the "MRF" was a majority vote. Sweep one parameter and expect
  the result to move before believing any run.
- **Plans need `tool brush` first:** after `open` the app's tool resets
  and every `stroke` fails ("先选一支笔"). `write_paint` now writes it.

## Second subject (ds001168 sub-02, SynthSeg start, no INV2)

The same steps, with the T1map as `--inv2` for the MRF and `--pial` after
step 9. Order: islands 2/1/3 → fused ×2 → islands 3 → wm ×2 → islands 2
→ spikes → topology (fill, 2, 23) → islands → spikes → topology → fused
×2 → topology → spikes → MRF → cleanup → topology → ridge → islands 3 →
spikes → far → islands 3 → topology 23 → spikes → topology 2 → islands
2 → pial ×3 → spikes → islands 3 → topology 2, 23 → islands 3, 2.
Result next to sub-01 v7: GM/WM look-alike 0.64 / 1.06% (1.82 / 0.91),
GM look-alike CSF 1.28% (0.09), WM−GM step 659 (577), GM−CSF 393 (494),
WM Euler 1 (−29), GM+WM −5 (−122), holes 0 (49), > 5 mm 0.53% (0.40),
thickness median 2.68 (2.68), p95 4.11 (4.08), spikes 0.034% (0.012).
The method carries over; the pial side was the gap.

## Small deep nuclei (tried: LGN, ds001168 sub-01)

Not reliably possible from 0.7 mm MP2RAGE alone. Found the right LGN by
anatomy (follow the optic tract from behind the chiasm, coronal, back
around the cerebral peduncle; on sagittal slices ~ 20 mm off the midline
it is the oval cap on the underside of the posterior thalamus, above the
ambient cistern, with the posterior cerebral artery just below), but its
UNI value (~3500) equals the white matter around it (myelinated optic
fibres run through it), and INV2 there is dominated by the inferior
receive/B1 fall-off. No border to draw: report the position, not a mask — unless the user
asks for a best guess. Then: a new segmentation (`seg choose none`, `open
T1`, `label new "LGN-R estimate"`), a 3D brush of radius 2.5 mm with
`brush range 2000 4300` (keeps it out of the cistern's CSF and the bright
arteries) stroked 7 voxels front to back through the centre: a capsule of
~10 × 5 × 5 mm, 125–135 mm³ (histology: 90–160 mm³). If the range cuts a
side to a sliver, the centre is on the cistern: undo, move it 2 voxels up,
redraw. Check with `--crop … --show-other` (labels > 3 in magenta). Name
the labels and the file "estimate".
LGN needs PD- or T2*-weighted images, higher resolution, or a
probabilistic atlas registered to the subject. Viewing aids:
`--plain --win LO HI` and `RIMQC_SCALE=8` for `--crop`; `montage` (ImageMagick)
to put several slices in one image.

