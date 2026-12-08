---
name: rim-segmentation
description: Segment or improve a LayNii rim (1 CSF, 2 WM, 3 GM) on 7T MP2RAGE to the level of a layer-fMRI expert, using only VoxelBase's own code (the app through `voxelbase ctl`, and the `rimqc` example to measure, plan and apply). Use when asked to segment grey/white matter for layer analysis, to fix, check, continue or validate a rim.
---

# Rim segmentation for layer analysis

A rim is the label volume LN2_LAYERS reads: 1 = CSF side (outer), 2 = WM
side (inner), 3 = GM to layer, 0 = ignore. What an expert's rim has:

- one GM piece and one WM piece; no islands, no one-voxel holes;
- the GM/WM border on the image's GM/WM edge, judged locally (B1 makes
  the same tissue brighter or darker across the head);
- CSF between every pair of banks that touch ("kissing" gyri, the two
  hemispheres at the midline), so no GM is layered across a sulcus;
- the cortex a sheet with the topology of a sphere (no handles);
- smooth borders (no one-voxel spikes);
- deep GM (thalamus, basal ganglia), brainstem and ventricles on the WM
  side (2), cerebellum and everything outside the brain on the CSF side (1);
- where the image cannot decide (B1 dropout, a structure with no
  contrast), an expert's best guess from anatomy, said to be a guess (see
  "When computation cannot decide").

Only VoxelBase's own code: never FreeSurfer, SynthSeg or other tools
installed on the machine, not even for a starting point.

Look at the result after every pass (`--crop`): numbers alone mislead
(see the pitfalls).

## Setup

```bash
cargo build --release -p vb-layers --example rimqc
cargo build --release -p vb-app && target/release/voxelbase --ctl IMAGE --labels RIM &   # only to edit in the app
```

`rimqc RIM T1` (T1 = the MP2RAGE UNI on the same grid) prints the report.
Each planning mode writes a ctl plan (paths in mm, as ctl wants), and
sometimes companions `plan.ctl.*` with other labels.

Two ways to apply a plan; they give the same voxels:

- **In the app**, the way a person edits, every step undoable. From zsh,
  ignoring one failed line rather than stopping:
  `while read -r line; do voxelbase ctl ${=line} >/dev/null || echo "$line" >> failed; done < plan.ctl`,
  then `save as` a new name.
- **On the file**: `rimqc RIM T1 --apply OUT plan.ctl [plan.ctl.*]` runs
  `label set`, `stroke` and `merge` exactly as the app does. Use it to
  chain a whole run (50–60 steps), one file per step.

## Starting point

If there is no rim: `rimqc T1 T1 --init rim-s0.nii.gz --inv2 INV2`. INV2
above its noise is the head; an opening of 3 mm of it leaves the brain
apart from the scalp (the skull is dark in INV2). Three UNI classes give
the cuts. WM is the largest bright piece after a 2-voxel opening, grown
(hysteresis) through brain voxels above a lower cut, 30% of the way from
GM to WM: B1 dims whole lobes (temporal at 7T) below one global cut, and
without the growth they go missing. GM is tissue within 4.5 mm of WM
through tissue. Deep GM → 2: GM more than 3 mm from any non-GM, more
than 15 mm inside the brain's closing and more than 5 mm off the midline
(nuclei come in pairs; thick GM on the midline is the medial cortex of
both hemispheres touching), plus GM within 5 mm of it along GM.

Then by eye and anatomy (see "When computation cannot decide"), with
`--box OUT FROM TO I0 I1 J0 J1 K0 K1` (a lasso on the file):
- brainstem GM → 2: a box around midbrain, pons and medulla, placed on a
  midline sagittal and a coronal slice;
- cerebellum → 1: it touches the occipital and temporal lobes across a
  tentorium thinner than the voxels, so no connectivity rule separates it
  (`--flood … --wall … --core R` leaked into the cerebrum every time).
  Follow the tentorium's tent shape, high over the vermis and low at the
  sides, with a few boxes read off coronal slices; keep the inferior
  temporal lobe, which lies lateral to the cerebellum and as low.
- hippocampus and amygdala → 2, like the deep nuclei (archicortex and
  nuclei, not six-layer cortex; inside, the hippocampus has a dark band
  that the pial step takes for CSF). They are curved and oblique, so a
  box does not fit: `--tube OUT FROM TO R I J K I J K … [--min V]`
  labels FROM → TO within R voxels of a polyline. Read the long axis on
  a sagittal slice (tail by the atrium, head forward and down), check
  each point on coronal slices, and use two tubes a few voxels apart
  left–right (the body is wider than tall). Run it for GM → 2 and for
  CSF brighter than the CSF/GM cut → 2 (the dark band; the temporal
  horn and cistern stay CSF). Keep the parahippocampal cortex below it
  GM. Then spikes, islands, topology, islands. This is a convention:
  masks drawn by others may call the hippocampus GM.
Check every box and tube on slices in all three planes; a straight edge
left in cortex is a box placed wrong.

Most of the remaining error of a finished rim comes from the start, not
from the steps below: look at the whole brain in three planes before
going on.

## The loop

Each pass: plan from the current file → apply → new file → report →
`--crop` the largest clusters the report lists, and look.

1. **Report.** `rimqc RIM T1`. What a finished rim reaches (0.6–0.7 mm):
   GM/WM border voxels that look like the other tissue 1–3% each way,
   spikes ≈ 0.01%, one-voxel holes in the tens, GM thicker than 5 mm
   < 1%, median thickness 2.5–2.7 mm and p95 ≈ 4 mm, WM in one piece,
   Euler number of WM and of GM+WM in the tens (what is left sits in the
   brainstem and deep GM, which no layer uses). The `mean step across the
   border` (mean image step over every WM|GM and GM|CSF face) needs no
   threshold; compare it within a subject, not across scanners.
2. **Islands.** `--islands plan.ctl --from 2`, apply; then `--from 1`;
   then `--from 3` after any pass that cuts GM. One source label per pass
   (see pitfalls). A piece goes to the label around it; CSF dots inside
   GM go to GM only when GM-bright (dark dots are sulci seen in part:
   keep them); GM pieces touching WM stay (cortex cut off by a sulcus line).
3. **Fused banks.** `--fused plan.ctl`: where two face-neighbouring GM
   voxels have their nearest WM more than 3 mm apart they lie on two
   banks; the darker one, if darker than the local GM median, becomes CSF.
   Twice (the first lines reveal the next ones), then islands 3.
4. **GM/WM border.** `--wm plan.ctl` (`plan.ctl` → 2, `plan.ctl.shrink` →
   3): border voxels past a quarter of the gap on the other side of the
   local cut. Twice, then islands 2. Large dark WM clusters are deep GM
   kept as 2 on purpose. At the end, after the pial passes, grow once
   more with `--at 0` (GM brighter than the local cut itself, three
   passes, then spikes, islands, topology twice): the core of a thin
   gyrus is partial volume, a little above the cut, and the quarter-gap
   margin leaves it GM, so gyri look WM-less near the crown. The report
   cannot see this (GM that looks like WM counts only far-past-the-cut
   voxels); look at thin gyri on sagittal slices.
5. **GM/CSF border.** `--pial plan.ctl` (→ 1): GM touching CSF and not
   WM, darker than a quarter of the way from CSF to the local GM, darkest
   first, each only if it is a simple point of GM+WM. Needed when the
   start was not drawn on this image (it finds almost nothing on a good
   rim). Up to three passes; it should converge. Then spikes and topology
   again (spikes breaks the topology). Do not grow GM the other way: where
   the subarachnoid CSF is grey in UNI it grows up to the skull.
6. **Spikes.** `--spikes plan.ctl` (`plan.ctl.1/2/3`): a GM/WM voxel with
   ≤ 1 face neighbour of its own label takes its neighbours' label.
7. **Topology.** Every handle (Euler number below 1) lets layers run
   where they should not. `--topo plan.ctl 23 --fill` first: the outside
   grows from the volume corner, darkest first; small (≤ 8) GM-bright
   clusters it cannot reach close a handle → GM. Then `--topo plan.ctl 2`
   (WM grows from its brightest voxel, brightest first; what it cannot
   add without a handle is the darkest point of each loop → GM) and
   `--topo plan.ctl 23` (GM+WM, WM first; leftovers → CSF: the sulcal line
   an expert draws along the darkest path). Only cuts ≤ 200 voxels
   touching GM (resp. CSF) are kept, and large ones only when they are
   sheets of GM darker than the GM around them (two banks or hemispheres
   touching). Then islands 3 and 2. Topology wins over a voxel of contrast,
   as an expert would choose. `--show-topo 2|23` marks cuts in `--crop`.
   Order that works: islands → fused ×2 → wm ×2 → spikes → topology →
   islands → spikes → topology → fused ×2 → topology → spikes. Each
   topology round lets the next fused pass see the banks it opened.
8. **Two contrasts, every border voxel at once.** `--mrf OUT --inv2 INV2
   --only-gw --beta 0.5` writes a new rim. Features: UNI and log INV2,
   smoothed 0.5 mm, z-scored. Each label gets a Gaussian per 16³ block
   from confident voxels in the 48³ around (B1 taken out), one covariance
   pooled from GM and WM; ICM over voxels ≤ 3 from GM, a change only if it
   is a simple point of WM and of GM+WM, and not against UNI: a voxel
   clearly on one side of the local UNI GM/WM cut (past 0.1 of the gap,
   `--veto`, −1 turns it off) does not move to the other class. INV2
   fades at the bottom of the brain (orbitofrontal, inferior temporal),
   and without the veto the MRF thins WM there; a fade correction of
   INV2 (`--bias MM`) did not help. Then islands 3, 2, spikes,
   topology, islands. It raises the WM−GM step; UNI alone changes
   nothing, so the gain is INV2's. Not on the CSF side (the CSF class
   holds dura and vessels). Without INV2, the T1 map can be the second
   feature.
9. **Anatomy by shape: vessels and dura.** `--ridge plan.ctl`: Hessian of
   UNI smoothed 0.7 mm. Vessels are bright tubes, dura, falx and sinuses
   bright sheets, with dark CSF on both sides. GM on the pial side, on a
   ridge, brighter than halfway to the local WM and not touching WM →
   CSF. Do not apply `plan.ctl.gm` (flat GM-bright CSF: missed cortex or
   sulcal partial volume, undecided). Then islands 3, spikes.
10. **Anatomy by thickness.** `--far plan.ctl [--mm 5] [--deep I J K …]`:
   cortex is ≤ ~4.5 mm thick, so GM farther than 5 mm from WM along GM is
   not cortex: seams of fused banks or hemispheres, sinus, GM in the
   Sylvian cistern, extracranial strips → CSF. Look at the largest
   clusters first; nuclei (amygdala, hippocampus, brainstem) are not
   six-layer cortex: name them with `--deep` (→ 2). Then islands 3,
   topology 23, islands 3, spikes, topology 2, islands 2.
   Do not judge steps 9–10 by the GM−CSF step: vessels made CSF are
   bright, so the step falls while the labels get righter.
11. **Look.** `--crop I J K out.png [--half 36] [--show-fused] [--plain]
   [--win LO HI]`: axial | coronal | sagittal through a voxel; yellow
   GM/WM, cyan GM/CSF, red WM/CSF; GM tinted green, WM blue;
   `RIMQC_SCALE` sets the zoom. Check the largest clusters of each problem
   the report lists, the midline, the temporal poles and the brainstem.
   In noisy places add `--smooth 1`; `--hist` gives a box's values per
   label.

## When computation cannot decide

Some places no rule can settle: B1 dropout, a border with no contrast in
any image, a cluster that a number cannot classify (a nucleus or a seam?
cortex or dura?). Do what a human expert does: look, and use anatomy.

- **Look first.** `--crop` in all three planes, `--plain` beside the
  labels, a narrow `--win` for low contrast, `--smooth 1` for noise; follow
  the structure across slices from where it is clear to where it is not.
- **Bring the priors.** Where sulci and gyri run and how they continue
  from the neighbouring slices and the other hemisphere; cortex 1.5–4.5
  mm thick, thinner in the calcarine and on the banks of the central
  sulcus; GM always between WM and CSF; which nuclei lie where (thalamus,
  basal ganglia, amygdala, hippocampus) and which are not six-layer
  cortex; dura, falx, tentorium and sinuses as sheets; vessels in the
  sulci; the usual dropout sites (inferior and anterior temporal,
  orbitofrontal).
- **Draw the best guess** with the app's tools (stroke, brush with a
  range, lasso, grow/shrink) or name clusters for a rimqc mode (`--deep`).
  Continue what is clear into what is not, rather than inventing shapes:
  carry a gyrus's WM core and GM thickness from the slices where it is
  visible, and keep the left/right symmetry where the image gives none.
- **Say it is a guess.** List the region (voxel box), what was guessed
  and from what; keep it apart where it matters (a separate label or file
  named "estimate", or a note in the report) so whoever analyses layers
  there can mask it.
- **A guess is still checked.** It keeps the topology and the thickness
  rules, and passes the report like every other edit.

### The expert loop

The system is the algorithms and you together: the algorithms say where
they are unsure and check every change; you look, name the anatomy and
decide. One round:

1. **Where to look.** The report's "largest clusters" list is the queue,
   biggest first, plus every place drawn by eye. Topology cuts merge into
   one sheet (many small handles touching), so their cluster size is not
   the size of one fault: look with `--show-topo` instead of ranking.
2. **Look wide, then close.** `RIMQC_SCALE=2 --half 80` labelled and
   `--plain` side by side to know where you are (name the structure
   before judging it), then `--half 30` on the doubt.
3. **Verdict per place**: right, wrong (what it should be and why), or a
   convention question (a choice of what to call the tissue, not an
   error of the image: hippocampus and amygdala, deep nuclei, brainstem).
   Convention questions go to the user; do not settle them by guessing.
   Filling the enclosed CSF pockets a relabel leaves behind made the WM
   topology much worse; leave them.
4. **A fix is a hypothesis.** Say what number it should change (Euler,
   a cluster, a step) and test it on a copy before applying. If the
   number does not move, or gets worse, the hypothesis was wrong: drop
   the change, do not keep its code. Filling the ventricles with WM and
   cutting the brainstem below the midbrain were both tried for the deep
   GM+WM handles and neither removed them.
5. **Apply, re-run the report, write down** what was decided, from what,
   and which places are guesses.

## Validating

Against an independent reference, never only against the report.
`--compare MASK…` (hand-drawn masks on the same grid, 1 GM and 3 WM)
prints, on the mask's voxels, what the rim says, and Dice of GM, WM and
GM+WM in the mask's box. First look at a mask over the image: hand masks
often fill the sulci with GM (unresolved sulci count as GM), so a low GM
Dice can be a convention, not an error; then WM and GM+WM are the fair
numbers. A region where the rim says CSF and the mask says WM is tissue
the start never reached (usually dropout). Check every region improved
from the start to the end.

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
- **`save` writes where the app thinks.** After `seg load`, `save` wrote
  the default `*_desc-voxelbase_dseg.nii.gz`, not the loaded file. Always
  `save as` a new name and plan from that name.
- **Undo is not a rollback.** Thousands of undos left counts that matched
  the saved file but voxels that did not. To go back, `save as` a scratch
  name and `seg load` the good file.
- **Plans need `tool brush` first:** after `open` the tool resets and
  every `stroke` fails. `write_paint` writes it.
- **zsh does not split `$line`**: use `${=line}`.
- **Dark CSF dots in GM are sulci.** Filling them as "vessel dots" fused
  the banks they marked.
- **A global threshold is wrong by B1**, for GM/WM and for CSF/GM: use
  local cuts (16³ blocks). For the CSF level, take k-means over tissue
  plus the CSF within 2 voxels of GM; over tissue alone the darkest class
  is GM and a pial pass peels the cortex away.
- **Do not smooth before a CSF/GM decision:** sulcal CSF blurs up to GM.
- **INV2 can add GM, never remove tissue:** in low-B1 temporal lobe a low
  INV2 cut erased whole gyri.
- **B1 dropout (inferior and anterior temporal at 7T):** UNI, INV1, INV2
  and the T1 map all lose GM/WM contrast, and UNI's noise outside the
  brain takes tissue values. Growing GM there with local cuts on a
  smoothed image filled sulcal dots instead: computation cannot decide
  there, so make the best guess by eye and anatomy (above) and report
  the region as estimated.
- **Bright GM with no WM core outside the brain** (beside the orbit, the
  temporal pole) is extracranial tissue. Remove it after looking, not by
  number.
- **Deep GM found by "depth" alone eats the cingulate:** a closing of the
  brain also closes the interhemispheric fissure. Limit growth from a
  nucleus core to a few mm.
- **Ventricles can be slits** (young subjects): do not rely on finding
  them as large CSF bodies.
- **Check that a parameter acts.** An MRF gave the same voxels for β from
  0.3 to 100 because the covariance was rebuilt wrongly. Sweep one
  parameter and expect the result to move before believing any run.
- **A pass that does not converge is wrong.** Three passes of the same
  rule should shrink fast (e.g. 87k → 32k → 13k); if they stay level, the
  rule is eating real tissue: look, and roll back.
