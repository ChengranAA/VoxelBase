# VoxelBase — notes for Claude

Start every new conversation by reading [`docs/HANDOFF.md`](docs/HANDOFF.md):
it holds the user's design principles, the prototype canvas, the current
progress and the agreed next steps. Implementation details live in
[`docs/DESIGN.md`](docs/DESIGN.md).

Standing rules (details in HANDOFF §1):

- Design first: put UI designs on the design canvas artifact
  (https://claude.ai/artifact/4AE1LK3kkk8nqAsf5p2Qz1, copy in
  `docs/design/prototype/`) and implement only after the user approves.
- Report any workflow (ergonomic) change you make on your own.
- Native window; match colours only. Reply in Chinese by default.
- "可以不是最好用的，但一定要是最好看的": calm by default, details on demand.
- Keep HANDOFF.md current when progress or plans change.
- Every interface string is bilingual: `tr(中文, English)`; body text goes
  through `ui::prose`; run the UI lint (both languages) after UI changes.
- Work on `main` (the old C version is on `legacy`).
- Before committing: `cargo test --workspace` and
  `cargo clippy --workspace --all-targets` clean.
