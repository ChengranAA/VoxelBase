#!/bin/bash
# Run the Xvfb UI lint (and the motion traces) in a Linux container, from
# macOS or anywhere with Docker. The sources are copied first, so editing
# while it runs does not change what is tested.
#
#   tools/ui-lint/run.sh                 # whole ui_lint suite (~6 min)
#   tools/ui-lint/run.sh --quick         # smallest size only, both languages,
#                                        # no motion traces (~2 min); day to day
#   tools/ui-lint/run.sh --quick a_bids  # quick, one test
#   tools/ui-lint/run.sh motion_traces   # one test
#   UPDATE_GOLDEN=1 tools/ui-lint/run.sh motion_traces
set -euo pipefail
quick=""
skip=()
if [ "${1:-}" = "--quick" ]; then
    quick=1
    skip=(-- --skip motion_traces --skip transitions_hold_their_shape)
    shift
fi
root=$(cd "$(dirname "$0")/../.." && pwd)
snap=$(mktemp -d "${TMPDIR:-/tmp}/vb-ui-lint.XXXXXX")
rsync -a --exclude target --exclude .git "$root/" "$snap/"
# Varied real data (crates/vb-core/examples/real_variants.rs), when made.
real=()
if [ -d "$root/target/real-variants" ]; then
    real=(-v "$root/target/real-variants":/real-variants:ro -e VB_REAL_VARIANTS=/real-variants)
fi
# Screenshots for a person (VB_GALLERY=<host dir>): written in the copy,
# brought back afterwards.
shots=()
if [ -n "${VB_GALLERY:-}" ]; then
    shots=(-e VB_GALLERY=/src/gallery-out)
fi
docker build -q -t vb-ui-lint "$root/tools/ui-lint" >/dev/null
docker run --rm -v "$snap":/src -v vb-target:/target -v vb-cargo:/usr/local/cargo/registry \
    -e CARGO_TARGET_DIR=/target -e VB_GUI_TEST=1 -e UPDATE_GOLDEN="${UPDATE_GOLDEN:-}" -e VB_LINT_QUICK="$quick" ${real[@]+"${real[@]}"} ${shots[@]+"${shots[@]}"} -w /src \
    vb-ui-lint cargo test -p vb-app --test ui_lint "${1:-}" ${skip[@]+"${skip[@]}"} 2>&1 | tail -${VB_LINT_TAIL:-200} || true
# Golden traces written in the copy come back to the repository.
if [ -n "${UPDATE_GOLDEN:-}" ] && [ -d "$snap/crates/vb-app/tests/motion" ]; then
    mkdir -p "$root/crates/vb-app/tests/motion"
    cp "$snap"/crates/vb-app/tests/motion/*.trace "$root/crates/vb-app/tests/motion/" 2>/dev/null || true
fi

if [ -n "${VB_GALLERY:-}" ] && [ -d "$snap/gallery-out" ]; then
    mkdir -p "$VB_GALLERY"
    cp "$snap"/gallery-out/*.png "$VB_GALLERY/" 2>/dev/null || true
fi
