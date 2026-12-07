#!/bin/sh
# More varied public data for the workflow benchmark (bench/), into
# target/real-more/. About 0.6 GB. All OpenNeuro datasets are CC0.
#   ds000001 sub-01  3T, balloon analog risk task with events.tsv
#   ds005165 sub-01  ses-01: T1w, T2w, fieldmaps, localizer runs 1-2 with
#                    events (uncompressed .nii; the dataset fastfuncstuff's
#                    benchmark uses)
#   ds003427 sub-03  multi-echo GRE magnitude and phase, fieldmaps
#   fastfuncstuff    tests/data/afni (AFNI .HEAD/.BRIK, 1D)
#   nibabel          format test files; dcm_qa_nih DICOM with reference NIfTI
#   TemplateFlow     one MNI atlas (Schaefer 2018, 100 parcels)
set -eu
cd "$(dirname "$0")/../.."
out=target/real-more
s3=https://s3.amazonaws.com/openneuro.org

get() { # URL TO
  [ -s "$2" ] && return 0
  mkdir -p "$(dirname "$2")"
  curl -fsSL --retry 3 -o "$2.part" "$1" && mv "$2.part" "$2"
}
ds() { # DATASET PATH…
  d=$1; shift
  get "$s3/$d/dataset_description.json" "$out/$d/dataset_description.json"
  for p in "$@"; do get "$s3/$d/$p" "$out/$d/$p"; done
}

ds ds000001 \
  sub-01/anat/sub-01_T1w.nii.gz sub-01/anat/sub-01_inplaneT2.nii.gz \
  $(for r in 01 02 03; do echo sub-01/func/sub-01_task-balloonanalogrisktask_run-${r}_bold.nii.gz sub-01/func/sub-01_task-balloonanalogrisktask_run-${r}_events.tsv; done) \
  task-balloonanalogrisktask_bold.json

a=sub-01/ses-01
ds ds005165 \
  $a/anat/sub-01_ses-01_T1w.nii $a/anat/sub-01_ses-01_T1w.json \
  $a/anat/sub-01_ses-01_T2w.nii $a/anat/sub-01_ses-01_T2w.json \
  $(for f in magnitude1 magnitude2 phasediff; do echo $a/fmap/sub-01_ses-01_run-1_$f.nii $a/fmap/sub-01_ses-01_run-1_$f.json; done) \
  $(for r in 1 2; do for x in bold.nii bold.json events.tsv; do echo $a/func/sub-01_ses-01_task-localizer_run-${r}_$x; done; done)

ds ds003427 \
  $(for x in part-mag_echo-1 part-phase_echo-1 part-mag_echo-2; do echo sub-03/anat/sub-03_${x}_GRE.nii.gz sub-03/anat/sub-03_${x}_GRE.json; done) \
  $(for f in magnitude1 magnitude2 phasediff; do echo sub-03/fmap/sub-03_$f.nii.gz sub-03/fmap/sub-03_$f.json; done)

ffs=https://raw.githubusercontent.com/dowdlelt/fastfuncstuff/main/tests/data/afni
for f in ones+orig.HEAD ones+orig.BRIK.gz ones.nii.gz X.xmat.1D README.md; do
  get "$ffs/$f" "$out/ffs-afni/$f"
done
# nibabel's format test files (MIT): PAR/REC, MINC 1/2, AFNI, NIfTI-2, MGH.
nib=https://raw.githubusercontent.com/nipy/nibabel/master/nibabel/tests/data
for f in phantom_EPI_asc_CLEAR_2_1.PAR phantom_EPI_asc_CLEAR_2_1.REC \
  phantom_varscale.PAR phantom_varscale.REC phantom_truncated.PAR phantom_truncated.REC \
  small.mnc minc1_4d.mnc minc2_4d.mnc minc2_baddim.mnc minc1_1_scale.mnc \
  example4d+orig.HEAD example4d+orig.BRIK.gz example4d.nii.gz scaled+tlrc.HEAD scaled+tlrc.BRIK \
  bad_datatype+orig.HEAD example_nifti2.nii.gz test.mgz anatomical.nii functional.nii; do
  get "$nib/$f" "$out/nibabel/$f"
done

# DICOM: dcm_qa_nih (Siemens, GE, Philips series with dcm2niix's reference
# NIfTI), about 10 MB, unpacked into its own folder.
if [ ! -d "$out/dcm_qa_nih" ]; then
  get https://codeload.github.com/neurolabusc/dcm_qa_nih/zip/refs/heads/master "$out/dcm_qa_nih.zip"
  mkdir -p "$out/dcm_qa_nih" && unzip -q "$out/dcm_qa_nih.zip" -d "$out/dcm_qa_nih" && rm "$out/dcm_qa_nih.zip"
fi
# An atlas in MNI space (TemplateFlow, CC-BY 4.0): Schaefer 2018, 100
# parcels, 7 networks, 2 mm. 78 KB.
tf=https://templateflow.s3.amazonaws.com/tpl-MNI152NLin2009cAsym
get "$tf/tpl-MNI152NLin2009cAsym_res-02_atlas-Schaefer2018_desc-100Parcels7Networks_dseg.nii.gz" \
  "$out/atlas/tpl-MNI152NLin2009cAsym_res-02_atlas-Schaefer2018_desc-100Parcels7Networks_dseg.nii.gz"
du -sh "$out"
