#!/bin/bash
# Run the Xvfb UI lint (and the motion traces) in a Linux container, from
# macOS or anywhere with Docker. The sources are copied first, so editing
# while it runs does not change what is tested.
#
#   tools/ui-lint/run.sh                 # whole ui_lint suite
#   tools/ui-lint/run.sh motion_traces   # one test
#   UPDATE_GOLDEN=1 tools/ui-lint/run.sh motion_traces
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
snap=$(mktemp -d "${TMPDIR:-/tmp}/vb-ui-lint.XXXXXX")
rsync -a --exclude target --exclude .git "$root/" "$snap/"
docker build -q -t vb-ui-lint "$root/tools/ui-lint" >/dev/null
docker run --rm -v "$snap":/src -v vb-target:/target -v vb-cargo:/usr/local/cargo/registry \
    -e CARGO_TARGET_DIR=/target -e VB_GUI_TEST=1 -e UPDATE_GOLDEN="${UPDATE_GOLDEN:-}" -w /src \
    vb-ui-lint cargo test -p vb-app --test ui_lint "${1:-}" 2>&1 | tail -200 || true
# Golden traces written in the copy come back to the repository.
if [ -n "${UPDATE_GOLDEN:-}" ] && [ -d "$snap/crates/vb-app/tests/motion" ]; then
    mkdir -p "$root/crates/vb-app/tests/motion"
    cp "$snap"/crates/vb-app/tests/motion/*.trace "$root/crates/vb-app/tests/motion/" 2>/dev/null || true
fi
