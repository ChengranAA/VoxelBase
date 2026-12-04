#!/bin/bash
# Run the Xvfb UI lint (and the motion traces) in a Linux container, from
# macOS or anywhere with Docker. The sources are copied first, so editing
# while it runs does not change what is tested.
#
#   tools/ui-lint/run.sh                 # day to day: only the tests the
#                                        # change touches (tools/ui-lint/pick.py),
#                                        # smallest size, both languages
#   tools/ui-lint/run.sh --all           # whole suite but the motion
#                                        # tests, every size: a full
#                                        # check, by hand (~6 min)
#   tools/ui-lint/run.sh --motion        # only the motion tests (traces,
#                                        # frozen transitions, the fold, the
#                                        # notice); pre-push adds them when
#                                        # the motion code changed
#   tools/ui-lint/run.sh --quick         # every test, smallest size only, no
#                                        # motion tests (~2 min)
#   tools/ui-lint/run.sh --quick a_bids  # quick, one test
#   tools/ui-lint/run.sh motion_traces   # one test, every size
#   UPDATE_GOLDEN=1 tools/ui-lint/run.sh motion_traces
#   RUST_TEST_THREADS=4 tools/ui-lint/run.sh --all   # fewer apps at once
#                                        # (a loaded machine)
#   VB_LINT_REV=<commit> tools/ui-lint/run.sh --all   # that commit, not the
#                                        # working tree
#
# Exits non-zero when a test fails.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
quick=""
filters=()
skip=()
# Tests that step animations or hold them part-way: slow, and only about
# motion, so they run on their own (--motion).
motion=(motion_traces transitions_hold_their_shape a_fold_turns_round_cleanly a_note_for_me_plays_notice)
no_motion=()
for t in "${motion[@]}"; do
    no_motion+=(--skip "$t")
done
case "${1:-}" in
    "")
        # VB_PICK_BASE / VB_PICK_HEAD: the commits a push sends (pre-push).
        picked=$(python3 "$root/tools/ui-lint/pick.py" ${VB_PICK_BASE:+"$VB_PICK_BASE"} ${VB_PICK_HEAD:+"$VB_PICK_HEAD"})
        if [ -z "$picked" ]; then
            echo "ui-lint: the change touches no UI test (tools/ui-lint/run.sh --all runs them all)"
            exit 0
        fi
        quick=1
        if [ "$picked" = "ALL" ]; then
            echo "ui-lint: shared ground changed: every test, smallest size"
            skip=("${no_motion[@]}")
        else
            echo "ui-lint: the change touches:" $picked
            # shellcheck disable=SC2206
            filters=($picked --exact)
        fi
        ;;
    --all)
        skip=("${no_motion[@]}")
        ;;
    --motion)
        filters=("${motion[@]}" --exact)
        ;;
    --quick)
        quick=1
        skip=("${no_motion[@]}")
        if [ -n "${2:-}" ]; then
            filters=("$2")
        fi
        ;;
    *)
        filters=("$1")
        ;;
esac
snap=$(mktemp -d "${TMPDIR:-/tmp}/vb-ui-lint.XXXXXX")
if [ -n "${VB_LINT_REV:-}" ]; then
    # A commit exactly as committed (the pre-push hook: what is pushed, not
    # the working tree).
    git -C "$root" archive "$VB_LINT_REV" | tar -x -C "$snap"
else
    rsync -a --exclude target --exclude .git "$root/" "$snap/"
fi
# Fresh times on every copied file: the build cache (the vb-target volume)
# is shared, and git archive stamps files with the commit's time, rsync
# with the working tree's, so cargo could take an older copy for built and
# test a stale binary.
find "$snap" -type f -exec touch {} +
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
# Fewer apps at once on a loaded machine (each runs its own Xvfb).
threads=()
if [ -n "${RUST_TEST_THREADS:-}" ]; then
    threads=(-e RUST_TEST_THREADS="$RUST_TEST_THREADS")
fi
docker build -q -t vb-ui-lint "$root/tools/ui-lint" >/dev/null
status=0
docker run --rm -v "$snap":/src -v vb-target:/target -v vb-cargo:/usr/local/cargo/registry -v vb-cargo-git:/usr/local/cargo/git \
    -e CARGO_TARGET_DIR=/target -e VB_GUI_TEST=1 -e UPDATE_GOLDEN="${UPDATE_GOLDEN:-}" -e VB_LINT_QUICK="$quick" -e VB_LINT_TIMING="${VB_LINT_TIMING:-}" ${threads[@]+"${threads[@]}"} ${real[@]+"${real[@]}"} ${shots[@]+"${shots[@]}"} -w /src \
    vb-ui-lint cargo test -p vb-app --test ui_lint -- ${VB_LINT_TIMING:+--nocapture} ${filters[@]+"${filters[@]}"} ${skip[@]+"${skip[@]}"} 2>&1 | tail -${VB_LINT_TAIL:-200} || status=$?
# Golden traces written in the copy come back to the repository.
if [ -n "${UPDATE_GOLDEN:-}" ] && [ -d "$snap/crates/vb-app/tests/motion" ]; then
    mkdir -p "$root/crates/vb-app/tests/motion"
    cp "$snap"/crates/vb-app/tests/motion/*.trace "$root/crates/vb-app/tests/motion/" 2>/dev/null || true
fi

if [ -n "${VB_GALLERY:-}" ] && [ -d "$snap/gallery-out" ]; then
    mkdir -p "$VB_GALLERY"
    cp "$snap"/gallery-out/*.png "$VB_GALLERY/" 2>/dev/null || true
fi
rm -rf "$snap"
exit "$status"
