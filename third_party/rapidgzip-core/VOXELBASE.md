# rapidgzip-core 0.3.2, patched for VoxelBase

Upstream: crates.io `rapidgzip-core` 0.3.2 (BSD-3-Clause OR MIT, licences
here). Used through `[patch.crates-io]` in the workspace `Cargo.toml`.
Only `src/backend.rs` differs from the published crate.

## Why

Brain images have long runs of zeros at their edges, which gzip packs at a
ratio of several hundred to one. A speculative chunk there decodes past the
output limit (20 × the compressed chunk size). In 0.3.2:

1. one failed chunk made the rest of the member decode on one thread;
2. a failing candidate start was followed by the next bit, and the next,
   each decoding the limit again (5–10 s per chunk at the end of a file);
3. a first chunk past the limit made the admission screen choose the
   sequential path for the whole file.

The 100 µm MNI template (3.08 GB gz → 17.35 GB) decoded at one core's speed,
8.8 s, whatever the settings.

## What changed (`src/backend.rs`)

- `inflate_until`: exact decoding from a bit through the first block
  boundary at or after a stop bit (`Z_BLOCK`), with no output limit,
  carrying the window on; output is handed on in full buffers (filled
  across blocks: pigz files have a small block every 128 KiB).
- The marker pipeline: a chunk that failed on the output limit (or does not
  meet the previous one) is decoded with `inflate_until` up to its stop, and
  the pipeline goes on in parallel with the next chunk (before:
  `inflate_from_block` to the end of the member). Other failures (no
  boundary found, e.g. stored blocks) still decode the rest in order:
  without this, zeros followed by incompressible data got 3–5× slower.
- `run_estimated_task`: a candidate that fails on the output limit gives the
  chunk up at once (it is almost surely the real boundary; any later
  candidate would decode as much again).
- `probe_marker_admission`: a first chunk past the limit admits the marker
  path instead of choosing sequential.

## Result

Template: 8.8 s → 2.2 s (10 cores, idle machine), output byte-identical to
the uncompressed file; CRC32 and length still checked.

Tested (2026-12-06): the crate's own suite passes (243; 8 ignored need
bgzip / gztool / indexed_gzip). Output compared with `gzip -dc` for 0.3.2
and the patch at 1/3/10 threads and 1/4 MiB chunks on multi-member, stored
blocks, zero/data stripes (gzip, pigz, pigz -i), all zeros, a sparse mask,
a label-map-like file and the template: all identical, none slower. Public OpenNeuro images
(T1w, BOLD): unchanged, about 4× gzip.

Worth sending upstream: a draft issue with a self-contained reproducer is in
`docs/upstream/rapidgzip-rust-high-ratio-issue.md` (not posted).
