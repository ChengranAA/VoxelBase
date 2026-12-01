#!/bin/bash
# The whole UI lint on a Linux machine with Xvfb (CI; locally
# tools/ui-lint/run.sh runs it in Docker). Many windows share one software
# renderer, so under the whole suite a test can miss a frame: each failed
# test runs again on its own, and only a test that fails alone too fails
# the run. The log is kept in target/ui-lint.log.
set -uo pipefail
mkdir -p target
log=target/ui-lint.log
export VB_GUI_TEST=1
if cargo test -p vb-app --test ui_lint 2>&1 | tee "$log"; then
    exit 0
fi
failed=$(awk '/^failures:$/ {n++; next} n == 2 && /^    [a-z_0-9]+$/ {print $1}' "$log")
if [ -z "$failed" ]; then
    echo "ui-lint: the suite failed before any test reported" >&2
    exit 1
fi
still=""
for t in $failed; do
    echo "ui-lint: $t again, on its own …" >&2
    if ! cargo test -p vb-app --test ui_lint -- "$t" --exact 2>&1 | tee -a "$log"; then
        still="$still $t"
    fi
done
if [ -n "$still" ]; then
    echo "ui-lint: fails on its own too:$still" >&2
    exit 1
fi
echo "ui-lint: every failed test passes on its own (a frame missed under load)" >&2
