# Workflow benchmark

Scenarios in `workflows/` drive the real app through `voxelbase ctl`, one
fresh app per scenario and language, on public data (see `needs` lines).

```bash
cargo run --release -p vb-app --example workflow -- [W1 W2 …] [--lang zh|en] [--warm] [--accept] [--heavy]
cargo run --release -p vb-app --example workflow -- --coverage   # commands no scenario reaches, without running
```

Output in `target/bench/<time>/`: `report.md` (findings and coverage at the
top), per run `answers.jsonl`, `app.log` and screenshots. Only the last 3 runs
are kept.

## Scenario lines

| line | meaning |
|---|---|
| `## NAME` | a step (timings and findings are grouped by it) |
| `title`, `needs FILE`, `heavy` | header: name, data it needs (skipped if missing), only with `--heavy` |
| `config NAME TEXT` | header: a settings file written before the app starts (e.g. `atlases.json` with atlas paths) |
| any ctl command | must answer with exit code 0 |
| `fail CMD` | must answer with an error (and leave the app as it was) |
| `warn CMD` | must succeed with a warning (exit code 2, `warning` in the answer) |
| `expect KEY OP VALUE` | checks the last answer; KEY is a dotted JSON path, `.len`, or `text`; OP `= != > < >= <= ~ !~ %` (`% 1`: a whole number) |
| `truth FILE I J K [--layer N] [--frame K]` | reads voxel I J K of a NIfTI or MGH with the runner's own reader and checks the app shows the same value at the same scanner position |
| `truth-course FILE I J K` | the same for every frame against `course` (values, mean, tSNR) |
| `synth KIND TO` | writes an edge-case NIfTI with known values: oblique, las, qs-differ, aniso, nan, slope, f64, i8, 2d, 5d, tmap, u8-gz; `shell-rim` and `shell-bold` are a grey-matter shell of known depth and a run over it (W24) |
| `read FILE` | a TSV or CSV the app wrote becomes the answer: `expect rows.N.COLUMN …` |
| `copy FROM TO` (a file or a folder), `cut FROM TO BYTES`, `write TO TEXT` | prepare files in `$OUT` (edits never touch the data; `cut` makes a damaged copy) |
| `shot NAME` | screenshot |

`$DATA` is `target/data/public`, `$TARGET` is `target/`, `$OUT` is the run's
own folder.

## The 1.0 bar

What a researcher must be able to trust before calling this 1.0. Each line
names how the benchmark checks it.

1. **Numbers are the file's numbers.** Every value shown is the file's value
   (scaled) at the file's scanner position: big/little endian, sform, qform,
   layers on other grids, every frame. `truth` (W14).
2. **4D numbers say what they are.** A value from a mean, tSNR or one frame
   is named as such (`value` → `shown`). W14.
3. **Nothing fails silently.** Damaged, empty, foreign and mismatched input
   is refused with one plain sentence, exit code ≠ 0, and the open image is
   left as it was. W15, `fail` lines everywhere.
4. **Edits are never lost and never land on the source.** Saves go where the
   person chose, unsaved work is asked about, data files are not written.
   W4, W11.
5. **Both languages, every message.** Every scenario runs in zh and en;
   untranslated text is a finding.
6. **Fast enough to stay in flow.** Open < 2 s for a 7T volume, command
   answers < 300 ms, no step 1.5× slower than the accepted baseline.
   Timings in every report; an open is timed to its image on screen
   (`ready_ms`), not to the header's name finishing its arrival.
7. **Every operation is scriptable.** Coverage of non-consent ctl commands
   grows toward all of them; each new operation gets a scenario line.
8. **Big data does not break it.** The 2.9 GB template opens, navigates and
   closes (W13, `--heavy`).
