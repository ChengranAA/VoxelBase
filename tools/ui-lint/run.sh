#!/bin/bash
# Run the UI lint (and the motion traces) on this machine: the real app in
# background windows, driven through `voxelbase ctl` (input, probe, shot).
# The same on macOS and on a Linux desktop; nothing else to install.
#
#   tools/ui-lint/run.sh                 # day to day: only the tests the
#                                        # change touches (tools/ui-lint/pick.py),
#                                        # smallest size, both languages
#   tools/ui-lint/run.sh --all           # whole suite but the motion
#                                        # tests, every size: a full
#                                        # check, by hand
#   tools/ui-lint/run.sh --motion        # only the motion tests (traces,
#                                        # frozen transitions, the fold, the
#                                        # notice); pre-push adds them when
#                                        # the motion code changed
#   tools/ui-lint/run.sh --quick         # every test, smallest size only, no
#                                        # motion tests
#   tools/ui-lint/run.sh --quick a_bids  # quick, one test
#   tools/ui-lint/run.sh motion_traces   # one test, every size
#   UPDATE_GOLDEN=1 tools/ui-lint/run.sh motion_traces
#   RUST_TEST_THREADS=4 tools/ui-lint/run.sh --all   # fewer apps at once
#                                        # (a loaded machine)
#   VB_LINT_REV=<commit> tools/ui-lint/run.sh --all   # that commit, not the
#                                        # working tree (built in a copy)
#
# The windows sit just off the screen's edge, on top and click-through:
# the person at the machine keeps the screen, keyboard and mouse.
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
src="$root"
snap=""
if [ -n "${VB_LINT_REV:-}" ]; then
    # A commit exactly as committed (the pre-push hook: what is pushed, not
    # the working tree), built in a copy with its own build folder.
    snap=$(mktemp -d "${TMPDIR:-/tmp}/vb-ui-lint.XXXXXX")
    git -C "$root" archive "$VB_LINT_REV" | tar -x -C "$snap"
    # Fresh times on every file: git archive stamps them with the commit's
    # time, so cargo could take an older build of the shared folder for
    # current and test a stale binary.
    find "$snap" -type f -exec touch {} +
    src="$snap"
    export CARGO_TARGET_DIR="$root/target/ui-lint"
fi
# Varied real data (crates/vb-core/examples/real_variants.rs), when made.
if [ -d "$root/target/real-variants" ]; then
    export VB_REAL_VARIANTS="$root/target/real-variants"
fi
export VB_GUI_TEST=1 VB_LINT_QUICK="$quick"
status=0
(cd "$src" && cargo test --release -p vb-app --test ui_lint -- ${VB_LINT_TIMING:+--nocapture} ${filters[@]+"${filters[@]}"} ${skip[@]+"${skip[@]}"}) 2>&1 | tail -${VB_LINT_TAIL:-200} || status=$?
# Golden traces written in a copy come back to the repository.
if [ -n "$snap" ] && [ -n "${UPDATE_GOLDEN:-}" ] && [ -d "$snap/crates/vb-app/tests/motion" ]; then
    mkdir -p "$root/crates/vb-app/tests/motion"
    cp "$snap"/crates/vb-app/tests/motion/*.trace "$root/crates/vb-app/tests/motion/" 2>/dev/null || true
fi

if [ -n "$snap" ]; then
    rm -rf "$snap"
fi
exit "$status"
