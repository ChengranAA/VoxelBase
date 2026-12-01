#!/bin/bash
# Fixtures for `cargo test -p vb-app --test real_readers -- --ignored`:
# real files read by other software, the same real template written by
# other software, GIfTI test files, and CIFTI-2 written by NiBabel, each
# with NiBabel's reading of it as the reference.
#
#   tools/real-readers/prepare.sh OUT
#
# Needs (all optional; a missing tool skips its cases): AFNI (abin with
# TT_N27+tlrc), ANTs ConvertImage, MRtrix mrconvert, FreeSurfer
# mri_convert, and a Python with nibabel (NIBABEL_PYTHON) whose test data
# holds the Philips PAR/REC and MINC 1 samples. mri_convert reads its
# licence from FS_LICENSE. Nothing is downloaded.
set -uo pipefail
out=$(mkdir -p "$1" && cd "$1" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
py=${NIBABEL_PYTHON:-python3}
abin=${AFNI_DIR:-$HOME/abin}
nbdata=$("$py" -I -c 'import nibabel, os; print(os.path.join(os.path.dirname(nibabel.__file__), "tests", "data"))')
cases=()
add() { cases+=("$1=$2${3:+@$3}"); }

# Real files read by NiBabel.
for f in phantom_EPI_asc_CLEAR_2_1 phantom_varscale; do
    [ -f "$nbdata/$f.PAR" ] && add "parrec-$f" "$nbdata/$f.PAR"
done
for f in tiny small minc1_1_scale minc1_4d minc1-no-att; do
    # MINC 2 (HDF5) is listed, not read: only MINC 1 here.
    [ -f "$nbdata/$f.mnc" ] && [ "$(head -c 4 "$nbdata/$f.mnc" | tail -c 3)" != "HDF" ] &&
        add "minc-$f" "$nbdata/$f.mnc"
done
[ -f "$nbdata/test.mgz" ] && add mgz-test "$nbdata/test.mgz"

# A real template (AFNI's TT_N27) written by each tool.
tt="$abin/TT_N27+tlrc"
if [ -f "$tt.HEAD" ]; then
    cp "$tt.HEAD" "$out/" && cp "$tt".BRIK* "$out/"
    (cd "$out" && "$abin/3dAFNItoNIFTI" -prefix tt_ref.nii "$tt" >/dev/null 2>&1)
    add afni-tt "$(ls "$out"/tt_ref.nii*)"; echo "$out/TT_N27+tlrc.HEAD" >"$out/afni-tt.src"
    for a in TT_caez_mpm_22 MNI_caez_N27; do
        if [ -f "$abin/$a+tlrc.HEAD" ]; then
            cp "$abin/$a+tlrc.HEAD" "$out/" && cp "$abin/$a+tlrc".BRIK* "$out/"
            (cd "$out" && "$abin/3dAFNItoNIFTI" -prefix "${a}_ref.nii" "$abin/$a+tlrc" >/dev/null 2>&1)
            add "afni-$a" "$(ls "$out/${a}_ref.nii"*)"
            echo "$out/$a+tlrc.HEAD" >"$out/afni-$a.src"
        fi
    done
    ref=$(ls "$out"/tt_ref.nii*)
    if command -v ConvertImage >/dev/null; then
        for e in nrrd mha mhd; do
            ConvertImage 3 "$ref" "$out/tt.$e" 0 >/dev/null 2>&1 && add "itk-$e" "$ref" && echo "$out/tt.$e" >"$out/itk-$e.src"
        done
    fi
    if command -v mrconvert >/dev/null; then
        for e in mif mif.gz; do
            mrconvert -quiet -force "$ref" "$out/tt.$e" && add "mrtrix-${e/./}" "$ref" && echo "$out/tt.$e" >"$out/mrtrix-${e/./}.src"
        done
    fi
    if command -v mri_convert >/dev/null; then
        mri_convert "$ref" "$out/tt.mgz" >/dev/null 2>&1 && add fs-mgz "$ref" && echo "$out/tt.mgz" >"$out/fs-mgz.src"
        mri_convert "$ref" "$out/tt.mnc" >/dev/null 2>&1 && add fs-mnc "$ref" && echo "$out/tt.mnc" >"$out/fs-mnc.src"
    fi
    (cd "$out" && "$abin/3dAFNItoANALYZE" tt_ana "$tt" >/dev/null 2>&1) &&
        add afni-analyze "$out/tt_ana_0000.hdr" data && echo "$out/tt_ana_0000.hdr" >"$out/afni-analyze.src"
fi
"$py" -I "$here/reference.py" "$out" "${cases[@]}"
# GIfTI from NiBabel's test data; CIFTI-2 written by NiBabel.
gdata="$nbdata/../../gifti/tests/data"
gii=()
for f in ascii base64bin gzipbase64 label rh.aparc.annot rh.shape.curv task.func external; do
    [ -f "$gdata/$f.gii" ] && gii+=("$gdata/$f.gii")
done
[ ${#gii[@]} -gt 0 ] && "$py" -I "$here/gifti_reference.py" "$out" "${gii[@]}"
"$py" -I "$here/cifti_reference.py" "$out"
# Connectome Workbench CIFTI files, if downloaded (CIFTI_REAL; see README).
if [ -d "${CIFTI_REAL:-}" ]; then
    "$py" -I "$here/cifti_reference.py" "$out" "$CIFTI_REAL"/*.nii
fi
# BrainVoyager through bvbabel (BVBABEL_DIR: the folder holding the
# bvbabel package): a real VMR and VMP (BV_VMR, BV_VMP) and a VTC it writes
# from a real BOLD run (BOLD).
if [ -n "${BVBABEL_DIR:-}" ] && [ -f "${BV_VMR:-}" ] && [ -f "${BV_VMP:-}" ] && [ -f "${BOLD:-}" ]; then
    "$py" -I "$here/bv_reference.py" "$out" "$BVBABEL_DIR" "$BV_VMR" "$BV_VMP" "$BOLD"
fi
# bvbabel's own test data (a bvbabel checkout: BVBABEL_DIR/test_data):
# VMR versions 2 and 4, a VTC, a partial-box VMP and a lag / correlation
# VMP, SRFs and an SMP, unpacked into OUT/bvbabel.
if [ -d "${BVBABEL_DIR:-}/test_data" ]; then
    "$py" -I "$here/bvbabel_testdata.py" "$out" "$BVBABEL_DIR"
fi
