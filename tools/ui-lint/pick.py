#!/usr/bin/env python3
"""Which UI lint tests a change touches (day to day and before a push,
tools/hooks/pre-push, only those run; the whole suite, run.sh --all, when
a full check is wanted).

    tools/ui-lint/pick.py [BASE [HEAD]]

The change is the working tree (staged, unstaged and untracked files)
against BASE (default: where the branch left its upstream, else HEAD);
with HEAD, the commits BASE..HEAD alone (what a push sends).
Prints one test name per line; `ALL` alone means "run everything"; nothing
means no test is touched.

A test is picked when
  - its own body changed (in tests/ui_lint.rs);
  - it names a probe id, text or key that a changed line of the app names
    (string literals; `"mesh-{k}"` matches a test's `"mesh-0"`);
  - a motion trace or the motion code changed (the motion tests, which
    otherwise run only with run.sh --motion).
Shared ground (the UI helpers, the lint itself, dependencies, the renderer)
picks everything. A change to the app that names nothing any test names
falls back to a smoke set, so something always looks at the screen.
"""

import os
import re
import subprocess
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
LINT = "crates/vb-app/tests/ui_lint.rs"

# Changes here can move anything on screen.
SHARED = (
    "crates/vb-app/src/bin/voxelbase/ui.rs",
    "crates/vb-app/src/i18n.rs",
    "crates/vb-app/src/layout.rs",
    "crates/vb-render/",
    "tools/ui-lint/Dockerfile",
    "tools/ui-lint/run.sh",
    "Cargo.lock",
    "Cargo.toml",
    "vendor/",
)
# Code the screen depends on (others, e.g. vb-store, only through these).
APP = ("crates/vb-app/src/", "crates/vb-mesh/src/", "crates/vb-core/src/", "crates/vb-seg/src/")
# Always cheap and always worth it: the lint's own rules.
ALWAYS = ["lint_rules_catch_what_they_should"]
SMOKE = ["the_start_screen", "the_phantom_window_zh"]
MOTION = ("crates/vb-app/tests/motion/", "crates/vb-app/src/motion.rs",
          "crates/vb-app/src/bin/voxelbase/motion.rs")

# Run on their own (run.sh --motion); picked only when motion changed.
MOTION_TESTS = ["motion_traces", "transitions_hold_their_shape",
                "a_fold_turns_round_cleanly", "a_note_for_me_plays_notice"]

# Literals too common to mean anything.
COMMON = {"", "zh", "en", "x", "y", "z", "file", "none", "Button", "Text", "Float",
          "Panel", "Region", "Escape", "Return", "rest"}


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True).stdout


def base_ref(arg):
    if arg:
        return arg
    up = git("rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}").strip()
    if up:
        mb = git("merge-base", "HEAD", up).strip()
        if mb:
            return mb
    return "HEAD"


def tests_in(text):
    """{name: (first line, last line, body)} of every #[test] fn."""
    lines = text.splitlines()
    starts = []
    for i, l in enumerate(lines):
        if l.startswith("#[test]"):
            for j in range(i + 1, min(i + 4, len(lines))):
                m = re.match(r"fn (\w+)\(", lines[j])
                if m:
                    starts.append((i, m.group(1)))
                    break
    out = {}
    for k, (i, name) in enumerate(starts):
        end = starts[k + 1][0] - 1 if k + 1 < len(starts) else len(lines) - 1
        out[name] = (i + 1, end + 1, "\n".join(lines[i:end + 1]))
    return out


def literals(line):
    out = set()
    for s in re.findall(r'"((?:[^"\\]|\\.)*)"', line):
        s = s.split("{")[0]
        if len(s) >= 4 and s not in COMMON and not s.isspace():
            out.add(s)
    return out


def main():
    base = base_ref(sys.argv[1] if len(sys.argv) > 1 else None)
    head = sys.argv[2] if len(sys.argv) > 2 else None
    span = [base, head] if head else [base]
    changed = set(git("diff", "--name-only", *span).split())
    untracked = set() if head else set(git("ls-files", "--others", "--exclude-standard").split())
    changed |= untracked
    if any(f.startswith(SHARED) for f in changed):
        print("ALL")
        return
    if head:
        tests = tests_in(git("show", f"{head}:{LINT}"))
    else:
        with open(os.path.join(ROOT, LINT), encoding="utf-8") as f:
            tests = tests_in(f.read())
    picked = set()
    # Tests whose own lines changed.
    if LINT in changed:
        if LINT in untracked:
            print("ALL")
            return
        for m in re.finditer(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@",
                             git("diff", "-U0", *span, "--", LINT), re.M):
            lo = int(m.group(1))
            hi = lo + max(int(m.group(2) or 1), 1) - 1
            for name, (a, b, _) in tests.items():
                if a <= hi and lo <= b:
                    picked.add(name)
    # What the app's changed lines name.
    app = sorted(f for f in changed if f.startswith(APP) and f.endswith(".rs"))
    names = set()
    for f in app:
        if f in untracked:
            with open(os.path.join(ROOT, f), encoding="utf-8") as h:
                body = h.read().splitlines()
        else:
            body = [l[1:] for l in git("diff", "-U0", *span, "--", f).splitlines()
                    if l[:1] in "+-" and not l.startswith(("+++", "---"))]
        for l in body:
            names |= literals(l)
    for name, (_, _, body) in tests.items():
        if any(f'"{n}' in body for n in names):
            picked.add(name)
    if any(f.startswith(MOTION) for f in changed):
        picked.update(MOTION_TESTS)
    elif LINT not in changed:
        picked.difference_update(MOTION_TESTS)
    if app and not picked:
        picked.update(SMOKE)
    if picked or app:
        picked.update(ALWAYS)
    for name in sorted(picked):
        if name in tests:
            print(name)


if __name__ == "__main__":
    main()
