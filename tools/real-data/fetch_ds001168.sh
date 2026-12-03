#!/usr/bin/env bash
# Fetch the real 7T data used for renders and manual testing (OpenNeuro
# ds001168, public) into target/real-bids, then derive crude rims.
#
#   tools/real-data/fetch_ds001168.sh            # from the repository root
#
# About 1 GB. The rims are automatic and crude: good enough to exercise
# layers, QC and 4D sampling, not a real segmentation.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
OUT=$ROOT/target/real-bids
B=https://s3.amazonaws.com/openneuro.org/ds001168
mkdir -p "$OUT" && cd "$OUT"
curl -sf -o dataset_description.json $B/dataset_description.json
for f in \
  sub-01/ses-1/anat/sub-01_ses-1_T1w.nii.gz \
  sub-01/ses-1/anat/sub-01_ses-1_T1map.nii.gz \
  sub-01/ses-1/anat/sub-01_ses-1_inv-1_mp2rage.nii.gz \
  sub-01/ses-1/anat/sub-01_ses-1_inv-2_mp2rage.nii.gz \
  sub-01/ses-1/func/sub-01_ses-1_task-rest_acq-prefrontal_bold.nii.gz \
  sub-02/ses-1/anat/sub-02_ses-1_T1w.nii.gz \
  sub-02/ses-1/anat/sub-02_ses-1_T1map.nii.gz \
  sub-03/ses-1/anat/sub-03_ses-1_T1w.nii.gz; do
  [ -s "$f" ] && continue
  mkdir -p "$(dirname "$f")"; curl -sf -o "$f" "$B/$f"; echo "got $f"
done

# UNI without the MP2RAGE background noise (O'Brien et al. 2014), for
# pictures and the promo film; needs LayNii, skipped when it is missing.
A=sub-01/ses-1/anat
N=derivatives/denoise/$A/sub-01_ses-1_desc-denoised_T1w.nii.gz
if command -v LN_MP2RAGE_DNOISE >/dev/null && [ ! -s "$N" ]; then
  mkdir -p "$(dirname "$N")"
  LN_MP2RAGE_DNOISE -INV1 $A/sub-01_ses-1_inv-1_mp2rage.nii.gz \
    -INV2 $A/sub-01_ses-1_inv-2_mp2rage.nii.gz -UNI $A/sub-01_ses-1_T1w.nii.gz \
    -beta 0.2 -output "$N" >/dev/null && echo "denoised $N"
fi

# Anatomical rim (1 CSF border, 2 WM border, 3 GM) from UNI + INV2.
D=derivatives/autorim/sub-01/ses-1
mkdir -p $D/anat $D/func
cd "$ROOT"
cargo run --release -p vb-app --example startup -- target/real-data \
  "$OUT/sub-01/ses-1/anat/sub-01_ses-1_T1w.nii.gz" \
  "$OUT/sub-01/ses-1/anat/sub-01_ses-1_inv-2_mp2rage.nii.gz" >/dev/null || true
ln -sf "$ROOT/target/real-data/rim_auto.nii.gz" \
  "$OUT/$D/anat/sub-01_ses-1_desc-rim_dseg.nii.gz"

# EPI rim on the BOLD grid, for 4D laminar sampling (needs numpy + scipy).
python3 "$ROOT/tools/real-data/epi_rim.py" \
  "$OUT/sub-01/ses-1/func/sub-01_ses-1_task-rest_acq-prefrontal_bold.nii.gz" \
  "$OUT/$D/func/sub-01_ses-1_task-rest_acq-prefrontal_desc-rim_dseg.nii.gz"
echo "done: $OUT"
