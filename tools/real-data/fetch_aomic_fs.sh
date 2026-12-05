#!/usr/bin/env bash
# Fetch one real FreeSurfer subject (OpenNeuro ds002785, AOMIC PIOP1, CC0)
# into target/real-fs/sub-0001: the surfaces, per-vertex data, annots and a
# few volumes the 3D surface features use (PIAL / WHITE / INFL / SPHERE /
# FLAT, CURV / THICK / ANNOT, ROIs). About 60 MB. No flat patch: FLAT is
# then the app's own projection of the sphere.
#
#   tools/real-data/fetch_aomic_fs.sh            # from the repository root
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
OUT=$ROOT/target/real-fs/sub-0001
B=https://s3.amazonaws.com/openneuro.org/ds002785/derivatives/freesurfer/sub-0001
mkdir -p "$OUT" && cd "$OUT"
files=(mri/T1.mgz mri/brain.mgz mri/aparc+aseg.mgz mri/ribbon.mgz)
for h in lh rh; do
  for s in pial white inflated sphere smoothwm curv sulc thickness; do files+=("surf/$h.$s"); done
  files+=("label/$h.aparc.annot" "label/$h.aparc.a2009s.annot" "label/$h.V1_exvivo.label")
done
for f in "${files[@]}"; do
  [ -s "$f" ] && continue
  mkdir -p "$(dirname "$f")"; curl -sf -o "$f" "$B/${f//+/%2B}"; echo "got $f"
done
echo "done: $OUT"
