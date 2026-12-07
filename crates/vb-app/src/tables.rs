//! Tables that belong to a run (formats.md §2, F12): BIDS `events.tsv`
//! (onset, duration, trial_type) and fMRIPrep `desc-confounds_timeseries.tsv`
//! (framewise displacement, DVARS…). They go into the time drawer (P2);
//! this is the reading part.

use std::path::Path;

/// A tab-separated table with a header row. `n/a` cells are `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl Table {
    pub fn read(path: &Path) -> Result<Table, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        let columns: Vec<String> = lines
            .next()
            .ok_or_else(|| format!("{}: empty table", path.display()))?
            .split('\t')
            .map(|c| c.trim().to_string())
            .collect();
        let rows = lines
            .map(|l| l.split('\t').map(|c| c.trim().to_string()).collect())
            .collect();
        Ok(Table { columns, rows })
    }

    /// A numeric column (`n/a` and empty cells are NaN).
    pub fn column(&self, name: &str) -> Option<Vec<f32>> {
        let k = self.columns.iter().position(|c| c == name)?;
        Some(
            self.rows
                .iter()
                .map(|r| {
                    r.get(k)
                        .and_then(|v| v.parse::<f32>().ok())
                        .unwrap_or(f32::NAN)
                })
                .collect(),
        )
    }

    /// Framewise displacement per volume (fMRIPrep confounds), the first
    /// volume's `n/a` as 0.
    pub fn framewise_displacement(&self) -> Option<Vec<f32>> {
        let mut fd = self.column("framewise_displacement")?;
        for v in &mut fd {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
        Some(fd)
    }

    /// Events as (onset s, duration s, condition).
    pub fn events(&self) -> Option<Vec<(f32, f32, String)>> {
        let onset = self.column("onset")?;
        let duration = self.column("duration")?;
        let kind = self.columns.iter().position(|c| c == "trial_type");
        Some(
            self.rows
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    (
                        onset[i],
                        duration[i],
                        kind.and_then(|k| r.get(k).cloned()).unwrap_or_default(),
                    )
                })
                .collect(),
        )
    }
}

/// The chart's categorical colours, in their fixed order (tokens.json
/// `color.chart.categorical`); conditions beyond four share the last.
pub const CONDITION_COLORS: [u32; 4] = [0x4492F6, 0xEE5C3B, 0x17AC77, 0xB46AEA];

/// Condition names as a legend shows them: a part every name shares,
/// cut at `_`, `-` or `.` (`pumps_demean`, `cash_demean` → `pumps`,
/// `cash`), says nothing about which is which and takes the room the
/// telling part needs. The whole name stays in the tip. One name, or
/// names that would come out empty or alike, stay whole.
pub fn short_names(names: &[String]) -> Vec<String> {
    if names.len() < 2 {
        return names.to_vec();
    }
    let sep = |c: char| matches!(c, '_' | '-' | '.');
    // The longest shared ending that starts at a separator.
    let first = &names[0];
    let mut tail = 0;
    for (i, ch) in first.char_indices().rev() {
        if !sep(ch) {
            continue;
        }
        let end = &first[i..];
        if names.iter().all(|n| n.len() > end.len() && n.ends_with(end)) {
            tail = end.len();
        } else {
            break;
        }
    }
    // The longest shared beginning that ends at a separator.
    let mut head = 0;
    for (i, ch) in first.char_indices() {
        if !sep(ch) {
            continue;
        }
        let start = &first[..=i];
        if names.iter().all(|n| n.len() > start.len() + tail && n.starts_with(start)) {
            head = start.len();
        } else {
            break;
        }
    }
    let short: Vec<String> = names.iter().map(|n| n[head..n.len() - tail].to_string()).collect();
    let alike = short.iter().enumerate().any(|(i, a)| a.is_empty() || short[..i].contains(a));
    if alike { names.to_vec() } else { short }
}

/// What the timeline shows of a run's tables, per frame.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RunTables {
    /// Condition names in order of first onset.
    pub conditions: Vec<String>,
    /// Per frame: 0 outside any event, else 1 + condition index (the
    /// event that covers most of the frame; any overlap counts, so a
    /// short event never falls between two frame centres: issue #9).
    pub events: Option<Vec<u8>>,
    /// The events file read, when there is one (a derivative's may be in
    /// the raw BIDS tree: issue #8).
    pub events_from: Option<std::path::PathBuf>,
    /// Per frame: framewise displacement, mm.
    pub fd: Option<Vec<f32>>,
    /// Where the FD came from: `confounds` (fMRIPrep) or `proc` (PROC's
    /// motion parameters); empty without one.
    pub fd_from: String,
    /// The six motion parameters (trans_x … rot_z), each per frame.
    pub motion: Vec<Vec<f32>>,
    /// A motion table left out because its rows are not one per frame
    /// (issue #16): where from (`confounds`, `proc`), its rows, the frames.
    pub fd_unaligned: Option<(String, usize, usize)>,
    /// The file the FD shown was read from.
    pub fd_file: Option<std::path::PathBuf>,
    /// The other FD, when both fMRIPrep and PROC gave one that fits the
    /// frames: a click on the source swaps them (board FDSource 02).
    pub fd_alt: Option<FdSource>,
}

/// One FD the run could show: where from (`confounds`, `proc`), the
/// file, the values per frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FdSource {
    pub from: String,
    pub file: std::path::PathBuf,
    pub fd: Vec<f32>,
}

impl RunTables {
    /// Show the other FD source, when there is one (board FDSource 02).
    pub fn switch_fd(&mut self) -> bool {
        let Some(alt) = self.fd_alt.take() else {
            return false;
        };
        if let (Some(fd), Some(file)) = (self.fd.take(), self.fd_file.take()) {
            self.fd_alt = Some(FdSource { from: std::mem::take(&mut self.fd_from), file, fd });
        }
        self.fd = Some(alt.fd);
        self.fd_from = alt.from;
        self.fd_file = Some(alt.file);
        true
    }

    /// Show the FD from `from` when the run has it (opened from PROC's QC:
    /// board FDSource F4).
    pub fn prefer_fd(&mut self, from: &str) {
        if self.fd_from != from && self.fd_alt.as_ref().is_some_and(|a| a.from == from) {
            self.switch_fd();
        }
    }

    /// The FD source's short name for the timeline: `FMRIPREP`, `PROC`.
    pub fn fd_source_word(from: &str) -> &'static str {
        if from == "proc" { "proc" } else { "fmriprep" }
    }

    /// What to tell the user when a motion table was left out.
    pub fn fd_note(&self) -> Option<String> {
        let (from, rows, frames) = self.fd_unaligned.as_ref()?;
        let from = if from == "proc" { "PROC" } else { "confounds" };
        Some(if crate::i18n::english() {
            format!("The {from} motion has {rows} rows for {frames} volumes: FD is not shown, as it would sit on the wrong volumes")
        } else {
            format!("{from} 的运动有 {rows} 行，影像有 {frames} 帧：对不上帧，FD 不显示")
        })
    }
}

/// The acquisition's BIDS entities of a file name (no space, desc, suffix
/// or extension), numbers as numbers (`run-02` is `run-2`).
fn entities(file: &str) -> Vec<(String, String)> {
    let stem = file.split('.').next().unwrap_or("");
    stem.split('_')
        .filter_map(|p| p.split_once('-'))
        .filter(|(k, _)| {
            matches!(
                *k,
                "sub" | "ses" | "task" | "acq" | "ce" | "dir" | "rec" | "run" | "echo"
            )
        })
        .map(|(k, v)| {
            let v = match (k, v.parse::<u64>()) {
                ("run" | "echo", Ok(n)) => n.to_string(),
                _ => v.to_string(),
            };
            (k.to_string(), v)
        })
        .collect()
}

/// The BIDS entities of a run file name, without its suffix and
/// extension (`sub-01_task-motor_run-1`), numbers normalised.
fn run_key(file: &str) -> Option<String> {
    let e = entities(file);
    (!e.is_empty()).then(|| {
        e.iter()
            .map(|(k, v)| format!("{k}-{v}"))
            .collect::<Vec<_>>()
            .join("_")
    })
}

/// Whether `files` are the echoes of one acquisition: the same BIDS
/// entities but for `echo`, and each with one (issue #18).
pub fn echoes_of_one(files: &[std::path::PathBuf]) -> bool {
    let of = |p: &std::path::PathBuf| {
        let e = p.file_name().map(|n| entities(&n.to_string_lossy())).unwrap_or_default();
        let echo = e.iter().any(|(k, _)| k == "echo");
        let rest: Vec<_> = e.into_iter().filter(|(k, _)| k != "echo").collect();
        (echo, rest)
    };
    let all: Vec<_> = files.iter().map(of).collect();
    all.iter().all(|(echo, rest)| *echo && !rest.is_empty() && *rest == all[0].1)
}

/// Of `runs` (an id and its file), one per acquisition (its BIDS
/// entities, `run-02` = `run-2`): the raw file when there is one, else the
/// first; files without entities each stand alone. Order kept.
pub fn one_per_acquisition<T: Copy>(runs: &[(T, &Path)]) -> Vec<T> {
    let derived = |p: &Path| p.components().any(|c| c.as_os_str() == "derivatives");
    let key = |p: &Path| p.file_name().and_then(|n| run_key(&n.to_string_lossy()));
    let mut out: Vec<(Option<String>, T, bool)> = Vec::new();
    for &(id, p) in runs {
        let k = key(p);
        match out.iter_mut().find(|(o, _, _)| o.is_some() && *o == k) {
            Some(slot) if slot.2 && !derived(p) => {
                slot.1 = id;
                slot.2 = false;
            }
            Some(_) => {}
            None => out.push((k, id, derived(p))),
        }
    }
    out.into_iter().map(|(_, id, _)| id).collect()
}

/// The events of `image`, by BIDS inheritance: beside it first, then, for a
/// derivative (`…/derivatives/<pipeline>/…`), in the raw tree at the same
/// place and the folders above it. A file applies when every entity it
/// names is the image's (an echo the events leave out included); the most
/// specific one wins, and on a tie the nearest.
/// The folders above `dir`, nearest first, up to and with the BIDS
/// dataset's root (the first holding dataset_description.json); none
/// when there is no root above.
pub fn up_to_root(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if dir.join("dataset_description.json").is_file() {
        return out;
    }
    for a in dir.ancestors().skip(1) {
        out.push(a.to_path_buf());
        if a.join("dataset_description.json").is_file() {
            return out;
        }
    }
    Vec::new()
}

pub fn events_file(image: &Path) -> Option<std::path::PathBuf> {
    let file = image.file_name()?.to_string_lossy().to_string();
    let mut want = entities(&file);
    let dir = image.parent()?;
    let mut dirs = vec![dir.to_path_buf()];
    // ffs names its outputs with dots (`stage10.final.ses-test.task-x`)
    // in the subject's folder: the run is those entities, the subject the
    // folder, and its events are the raw run's (IMP-43).
    let mut sub_func: Option<std::path::PathBuf> = None;
    if want.is_empty() {
        want = entities(&file.replace('.', "_"));
        let sub = dir
            .components()
            .rev()
            .find_map(|c| c.as_os_str().to_str()?.strip_prefix("sub-").map(str::to_string));
        if let Some(sub) = sub {
            let ses = want.iter().find(|(k, _)| k == "ses").map(|(_, v)| format!("ses-{v}"));
            let mut rel = std::path::PathBuf::from(format!("sub-{sub}"));
            rel.extend(ses);
            sub_func = Some(rel.join("func"));
            want.push(("sub".into(), sub));
        }
    }
    // BIDS inheritance: the folders above, up to the dataset's root
    // (`task-X_events.tsv` at the root of ds000114 and many others).
    dirs.extend(up_to_root(dir));
    // The raw tree: the folder above `derivatives`, with the path below
    // the pipeline's folder.
    let comps: Vec<_> = dir.components().collect();
    if let Some(d) = comps.iter().rposition(|c| c.as_os_str() == "derivatives")
        && d + 1 < comps.len()
    {
        let raw: std::path::PathBuf = comps[..d].iter().collect();
        if let Some(f) = &sub_func {
            dirs.push(raw.join(f));
        }
        let rel: std::path::PathBuf = comps[d + 2..].iter().collect();
        let mut at = raw.join(&rel);
        loop {
            dirs.push(at.clone());
            if at == raw || !at.pop() {
                break;
            }
        }
    }
    let mut best: Option<(usize, usize, std::path::PathBuf)> = None;
    for (rank, d) in dirs.iter().enumerate() {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        let mut names: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        names.sort();
        for p in names {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if !n.ends_with("_events.tsv") {
                continue;
            }
            let has = entities(&n);
            if has.is_empty() || !has.iter().all(|e| want.contains(e)) {
                continue;
            }
            let better = match &best {
                None => true,
                Some((k, r, _)) => has.len() > *k || (has.len() == *k && rank < *r),
            };
            if better {
                best = Some((has.len(), rank, p));
            }
        }
    }
    best.map(|(_, _, p)| p)
}

/// Per frame of `frames` at `tr` s: 1 + the condition of the event that
/// covers most of the frame, 0 for none. An event of no duration marks
/// the frame it falls in.
fn events_per_frame(ev: &[(f32, f32, String)], conditions: &[String], frames: usize, tr: f64) -> Vec<u8> {
    (0..frames)
        .map(|k| {
            let (a, b) = (k as f64 * tr, (k + 1) as f64 * tr);
            let mut pick: Option<(f64, &String)> = None;
            for (on, dur, c) in ev {
                let (on, dur) = (*on as f64, dur.max(0.0) as f64);
                let cover = if dur == 0.0 {
                    if on >= a && on < b { 1e-9 } else { 0.0 }
                } else {
                    (b.min(on + dur) - a.max(on)).max(0.0)
                };
                if cover > 0.0 && pick.is_none_or(|(c0, _)| cover > c0) {
                    pick = Some((cover, c));
                }
            }
            pick.map_or(0, |(_, c)| 1 + conditions.iter().position(|x| x == c).unwrap_or(0) as u8)
        })
        .collect()
}

/// Find the events beside a 4D run and the fMRIPrep confounds of the same
/// run (in `derivatives/*/`), sampled per frame of `frames` at `tr`
/// seconds.
pub fn for_run(image: &Path, frames: usize, tr: f64) -> RunTables {
    let mut out = RunTables::default();
    let Some(file) = image.file_name().map(|n| n.to_string_lossy().to_string()) else {
        return out;
    };
    // Not a BIDS run name (ffs's `stage10.final.ses-x.task-y`): no
    // confounds match it, but its events are still found (IMP-43).
    let key = run_key(&file).unwrap_or_default();
    let same = |p: &Path| {
        p.file_name()
            .and_then(|n| run_key(&n.to_string_lossy()))
            .is_some_and(|k| k == key || k.replace("_echo-1", "") == key)
    };
    let list = |dir: &Path| -> Vec<std::path::PathBuf> {
        std::fs::read_dir(dir)
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    };
    let from = events_file(image);
    if let Some(ev) = from
        .as_deref()
        .and_then(|p| Table::read(p).ok())
        .and_then(|t| t.events())
    {
        let mut conditions: Vec<String> = Vec::new();
        for (_, _, c) in &ev {
            if !conditions.contains(c) {
                conditions.push(c.clone());
            }
        }
        out.events = Some(events_per_frame(&ev, &conditions, frames, tr));
        out.conditions = conditions;
        out.events_from = from;
    }
    // fMRIPrep: <dataset>/derivatives/<pipeline>/sub-XX/[ses-YY/]func/.
    let root = image
        .ancestors()
        .find(|a| a.join("dataset_description.json").is_file());
    // The confounds sit beside a preprocessed run, or under the dataset's
    // derivatives for a raw one.
    let mut dirs: Vec<std::path::PathBuf> =
        image.parent().map(Path::to_path_buf).into_iter().collect();
    if let Some(root) = root {
        let rel = image.parent().and_then(|p| p.strip_prefix(root).ok());
        for pipe in list(&root.join("derivatives")) {
            dirs.push(rel.map_or(pipe.clone(), |r| pipe.join(r)));
        }
    }
    let per_frame = |v: Vec<f32>| -> Vec<f32> {
        (0..frames)
            .map(|k| v.get(k).copied().unwrap_or(0.0))
            .collect()
    };
    for dir in dirs {
        let Some((file, table)) = list(&dir)
            .into_iter()
            .find(|p| {
                let n = p.to_string_lossy();
                n.contains("confounds") && n.ends_with(".tsv") && same(p)
            })
            .and_then(|p| Table::read(&p).ok().map(|t| (p, t)))
        else {
            continue;
        };
        // One row per volume, or nothing: a row more or less puts every
        // value on the wrong volume (issue #16).
        if table.rows.len() != frames {
            out.fd_unaligned = Some(("confounds".into(), table.rows.len(), frames));
            break;
        }
        out.fd = table.framewise_displacement().map(per_frame);
        out.fd_file = out.fd.is_some().then_some(file);
        let motion: Vec<Vec<f32>> = ["trans_x", "trans_y", "trans_z", "rot_x", "rot_y", "rot_z"]
            .iter()
            .filter_map(|c| table.column(c))
            .map(|v| {
                per_frame(
                    v.into_iter()
                        .map(|x| if x.is_finite() { x } else { 0.0 })
                        .collect(),
                )
            })
            .collect();
        if motion.len() == 6 {
            out.motion = motion;
        }
        break;
    }
    // No confounds: PROC's own motion (ffs autoproc stage02), the run's
    // six parameters, as Power FD (board MaskFD 03 A).
    // With confounds too, PROC's is the other source to switch to
    // (board FDSource 02 A: fMRIPrep first).
    if out.fd.is_some() {
        out.fd_from = "confounds".into();
    }
    if out.fd_unaligned.is_none()
        && let Some((file, p)) = ffs_motion(image, root)
    {
        if p.len() != frames {
            if out.fd.is_none() {
                out.fd_unaligned = Some(("proc".into(), p.len(), frames));
            }
        } else if out.fd.is_none() {
            out.fd = Some(per_frame(power_fd(&p)));
            out.fd_from = "proc".into();
            out.fd_file = Some(file);
        } else {
            out.fd_alt = Some(FdSource { from: "proc".into(), file, fd: power_fd(&p) });
        }
    }
    out
}

/// A run's BIDS entities that name it across pipelines: session, task
/// and run number (`run-010` and `run-10` are one).
pub fn run_entities(name: &str) -> (Option<String>, Option<String>, Option<u32>) {
    let (mut ses, mut task, mut run) = (None, None, None);
    for part in name.split(['_', '.']) {
        if let Some(v) = part.strip_prefix("ses-") {
            ses = Some(v.to_string());
        } else if let Some(v) = part.strip_prefix("task-") {
            task = Some(v.to_string());
        } else if let Some(v) = part.strip_prefix("run-") {
            run = v.parse().ok();
        }
    }
    (ses, task, run)
}

/// The motion file ffs autoproc wrote for the run `image`
/// (`stage02.moco.ses-S.task-T.run-R.motion.1D`, in the subject's folder
/// under `derivatives/voxelbase-ffs/`, or beside a run PROC wrote), read
/// as six parameters per frame: roll, pitch, yaw (degrees), dS, dL, dP (mm).
fn ffs_motion(image: &Path, root: Option<&Path>) -> Option<(std::path::PathBuf, Vec<[f32; 6]>)> {
    let file = image.file_name()?.to_string_lossy().to_string();
    let want = run_entities(&file);
    let subject = file
        .split(['_', '.'])
        .find(|p| p.starts_with("sub-"))
        .map(str::to_string);
    let mut dirs = Vec::new();
    if let (Some(root), Some(sub)) = (root, &subject) {
        dirs.push(root.join("derivatives").join("voxelbase-ffs").join(sub));
    }
    // A run PROC wrote: its own folder and the two above it.
    if image.components().any(|c| c.as_os_str() == "voxelbase-ffs") {
        dirs.extend(image.ancestors().skip(1).take(3).map(Path::to_path_buf));
    }
    let mut found = Vec::new();
    for d in dirs {
        motion_files(&d, 3, &mut found);
    }
    found.sort();
    found.dedup();
    let pick = found.into_iter().find(|p| {
        let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let have = run_entities(&n);
        have.1 == want.1 && have.0 == want.0 && (have.2 == want.2 || want.2.is_none())
    })?;
    read_motion(&pick).map(|m| (pick, m))
}

/// `*.motion.1D` files under `dir`, `depth` folders down.
fn motion_files(dir: &Path, depth: usize, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth > 0 {
                motion_files(&p, depth - 1, out);
            }
        } else if p.to_string_lossy().ends_with(".motion.1D") {
            out.push(p);
        }
    }
}

/// An AFNI 1D file of six columns, one row per frame (`#` comments).
fn read_motion(path: &Path) -> Option<Vec<[f32; 6]>> {
    let text = std::fs::read_to_string(path).ok()?;
    let rows: Vec<[f32; 6]> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let v: Vec<f32> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            (v.len() >= 6).then(|| [v[0], v[1], v[2], v[3], v[4], v[5]])
        })
        .collect();
    (!rows.is_empty()).then_some(rows)
}

/// Framewise displacement (Power 2012), mm: the change of the three
/// rotations (degrees, as arc on a 50 mm sphere) and three shifts (mm)
/// from the frame before, summed; 0 for the first frame.
pub fn power_fd(p: &[[f32; 6]]) -> Vec<f32> {
    let arc = 50.0 * std::f32::consts::PI / 180.0;
    (0..p.len())
        .map(|k| {
            if k == 0 {
                return 0.0;
            }
            (0..6)
                .map(|c| {
                    let d = (p[k][c] - p[k - 1][c]).abs();
                    if c < 3 { d * arc } else { d }
                })
                .sum()
        })
        .collect()
}

/// One run PROC moved, as the moco stage left it (board MaskFD 04 A).
#[derive(Debug, Clone, PartialEq)]
pub struct ProcRun {
    /// `task-loc run-2`.
    pub label: String,
    pub ses: Option<String>,
    pub task: Option<String>,
    pub run: Option<u32>,
    /// Power FD per frame, mm.
    pub fd: Vec<f32>,
}

/// The runs whose motion PROC wrote under `work_dir` (a subject's folder
/// in `derivatives/voxelbase-ffs/`), in order.
pub fn proc_runs(work_dir: &Path) -> Vec<ProcRun> {
    let mut files = Vec::new();
    motion_files(work_dir, 3, &mut files);
    files.sort();
    files
        .into_iter()
        .filter_map(|p| {
            let n = p.file_name()?.to_string_lossy().to_string();
            let (ses, task, run) = run_entities(&n);
            let fd = power_fd(&read_motion(&p)?);
            let label = [
                ses.as_ref().map(|s| format!("ses-{s}")),
                task.as_ref().map(|t| format!("task-{t}")),
                run.map(|r| format!("run-{r}")),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
            Some(ProcRun { label, ses, task, run, fd })
        })
        .collect()
}

/// The raw BOLD run of `subject` in the dataset at `root` that `r` is.
pub fn bold_of(root: &Path, subject: &str, r: &ProcRun) -> Option<std::path::PathBuf> {
    let mut dirs = vec![root.join(subject).join("func")];
    if let Some(s) = &r.ses {
        dirs.insert(0, root.join(subject).join(format!("ses-{s}")).join("func"));
    }
    dirs.into_iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
        .find(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let bold = n.ends_with("_bold.nii.gz") || n.ends_with("_bold.nii");
            let (ses, task, run) = run_entities(&n);
            bold && (ses, task) == (r.ses.clone(), r.task.clone()) && (run == r.run || r.run.is_none())
        })
}

/// The frame with the largest FD and its value (board MaskFD 04).
pub fn fd_peak(fd: &[f32]) -> Option<(usize, f32)> {
    fd.iter()
        .copied()
        .enumerate()
        .filter(|(_, v)| v.is_finite())
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .filter(|(_, v)| *v > 0.0)
}

/// A TSV the time drawer will take: BIDS events or confounds.
pub fn is_run_table(path: &Path) -> bool {
    let n = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    n.ends_with("_events.tsv") || n.contains("confounds") && n.ends_with(".tsv")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legend_names_lose_what_they_share() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(short_names(&v(&["pumps_demean", "explode_demean", "cash_demean", "control_pumps_demean"])), v(&["pumps", "explode", "cash", "control_pumps"]));
        assert_eq!(short_names(&v(&["cond-left_hand", "cond-right_hand"])), v(&["left", "right"]));
        // Nothing shared at a separator, one name, or names that would come out alike: whole.
        assert_eq!(short_names(&v(&["faces", "houses"])), v(&["faces", "houses"]));
        assert_eq!(short_names(&v(&["go_demean"])), v(&["go_demean"]));
        assert_eq!(short_names(&v(&["a_x", "a_x_y"])), v(&["x", "x_y"]));
        assert_eq!(short_names(&v(&["run_1", "run_1"])), v(&["run_1", "run_1"]));
    }

    #[test]
    fn events_and_confounds_read() {
        let dir = std::env::temp_dir().join(format!("vb-tables-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ev = dir.join("sub-01_task-motor_events.tsv");
        std::fs::write(
            &ev,
            "onset\tduration\ttrial_type\n0\t12\tleft\n24.5\t12\tright\n",
        )
        .unwrap();
        let t = Table::read(&ev).unwrap();
        assert_eq!(
            t.events().unwrap(),
            [(0.0, 12.0, "left".into()), (24.5, 12.0, "right".into())]
        );
        let cf = dir.join("sub-01_task-motor_desc-confounds_timeseries.tsv");
        std::fs::write(
            &cf,
            "global_signal\tframewise_displacement\n1\tn/a\n2\t0.12\n3\t0.4\n",
        )
        .unwrap();
        let c = Table::read(&cf).unwrap();
        assert_eq!(c.framewise_displacement().unwrap(), [0.0, 0.12, 0.4]);
        assert!(is_run_table(&ev) && is_run_table(&cf));
        assert!(!is_run_table(&dir.join("participants.tsv")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn procs_motion_gives_power_fd_per_run() {
        let root = std::env::temp_dir().join(format!("vb-proc-fd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let func = root.join("sub-01/func");
        let proc = root.join("derivatives/voxelbase-ffs/sub-01/out");
        std::fs::create_dir_all(&func).unwrap();
        std::fs::create_dir_all(&proc).unwrap();
        std::fs::write(root.join("dataset_description.json"), "{}").unwrap();
        let bold = func.join("sub-01_task-loc_run-2_bold.nii.gz");
        std::fs::write(&bold, b"x").unwrap();
        // Run 1: still. Run 2: 0.5 mm in dS at frame 2, then a 1° yaw.
        std::fs::write(proc.join("stage02.moco.task-loc.run-01.motion.1D"), "0 0 0 0 0 0\n0 0 0 0 0 0\n").unwrap();
        std::fs::write(
            proc.join("stage02.moco.task-loc.run-02.motion.1D"),
            "0 0 0 0 0 0\n0 0 0 0 0 0\n0 0 0 0.5 0 0\n0 0 1 0.5 0 0\n",
        )
        .unwrap();
        let t = for_run(&bold, 4, 2.0);
        let fd = t.fd.unwrap();
        assert_eq!(t.fd_from, "proc");
        assert_eq!(&fd[..3], [0.0, 0.0, 0.5]);
        assert!((fd[3] - 0.8727).abs() < 1e-3, "1° on a 50 mm sphere: {}", fd[3]);
        assert_eq!(fd_peak(&fd).map(|p| p.0), Some(3));
        let runs = proc_runs(&root.join("derivatives/voxelbase-ffs/sub-01"));
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[1].label, "task-loc run-2");
        assert_eq!(bold_of(&root, "sub-01", &runs[1]), Some(bold.clone()));
        assert_eq!(bold_of(&root, "sub-01", &runs[0]), None, "run 1 not on disk here");
        // Issue #7: with fMRIPrep's confounds too, those first, PROC's
        // the other to switch to.
        std::fs::write(
            func.join("sub-01_task-loc_run-2_desc-confounds_timeseries.tsv"),
            "framewise_displacement\nn/a\n0.1\n0.9\n0.2\n",
        )
        .unwrap();
        let mut t = for_run(&bold, 4, 2.0);
        assert_eq!(t.fd_from, "confounds");
        assert_eq!(t.fd.as_deref().and_then(fd_peak).map(|p| p.0), Some(2));
        assert_eq!(t.fd_alt.as_ref().map(|a| a.from.as_str()), Some("proc"));
        assert!(t.switch_fd());
        assert_eq!(t.fd_from, "proc");
        assert_eq!(t.fd.as_deref().and_then(fd_peak).map(|p| p.0), Some(3));
        assert!(t.fd_file.as_ref().is_some_and(|f| f.to_string_lossy().ends_with("run-02.motion.1D")));
        t.prefer_fd("confounds");
        assert_eq!(t.fd_from, "confounds");
        t.prefer_fd("confounds");
        assert_eq!(t.fd_from, "confounds", "already shown: stays");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_derivative_finds_its_raw_events() {
        // Issue #8: fMRIPrep's run in derivatives, the events in raw BIDS.
        let root = std::env::temp_dir().join(format!("vb-deriv-events-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let func = root.join("sub-01/func");
        let prep = root.join("derivatives/fmriprep/sub-01/func");
        std::fs::create_dir_all(&func).unwrap();
        std::fs::create_dir_all(&prep).unwrap();
        std::fs::write(root.join("task-flanker_events.tsv"), "onset\tduration\ttrial_type\n0\t2\tall\n").unwrap();
        let raw = func.join("sub-01_task-flanker_run-02_events.tsv");
        std::fs::write(&raw, "onset\tduration\ttrial_type\n2\t2\tcong\n").unwrap();
        std::fs::write(
            func.join("sub-01_task-flanker_run-1_events.tsv"),
            "onset\tduration\ttrial_type\n0\t2\tother\n",
        )
        .unwrap();
        let bold = prep.join("sub-01_task-flanker_run-2_space-T1w_desc-preproc_bold.nii.gz");
        std::fs::write(&bold, b"x").unwrap();
        let t = for_run(&bold, 3, 2.0);
        assert_eq!(t.events_from.as_deref(), Some(raw.as_path()), "run-02 is run-2; the specific file wins");
        assert_eq!(t.conditions, ["cong"]);
        assert_eq!(t.events.unwrap(), [0, 1, 0]);
        // Only the dataset-wide file: inherited.
        std::fs::remove_file(&raw).unwrap();
        let t = for_run(&bold, 3, 2.0);
        assert_eq!(t.events_from, Some(root.join("task-flanker_events.tsv")));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_raw_run_and_its_derivative_are_one_acquisition() {
        // Issue #6: two raw runs plus their fMRIPrep copies are 2 runs.
        let p = |s: &'static str| Path::new(s);
        let runs = [
            (0, p("/d/derivatives/fmriprep/sub-01/func/sub-01_task-flanker_run-1_space-T1w_desc-preproc_bold.nii.gz")),
            (1, p("/d/sub-01/func/sub-01_task-flanker_run-01_bold.nii.gz")),
            (2, p("/d/sub-01/func/sub-01_task-flanker_run-2_bold.nii.gz")),
            (3, p("/d/derivatives/fmriprep/sub-01/func/sub-01_task-flanker_run-2_space-T1w_desc-preproc_bold.nii.gz")),
            (4, p("/d/derivatives/fmriprep/sub-01/func/sub-01_task-rest_bold.nii.gz")),
        ];
        assert_eq!(one_per_acquisition(&runs), [1, 2, 4], "the raw copies, rest only derived");
    }

    #[test]
    fn echoes_are_one_acquisition_and_runs_are_not() {
        let f = |n: &str| std::path::PathBuf::from(n);
        assert!(echoes_of_one(&[f("sub-01_task-a_run-1_echo-1_bold.nii.gz"), f("sub-01_task-a_run-1_echo-2_bold.nii.gz")]));
        assert!(!echoes_of_one(&[f("sub-01_task-a_run-1_bold.nii.gz"), f("sub-01_task-a_run-2_bold.nii.gz")]));
        assert!(!echoes_of_one(&[f("sub-01_task-a_run-1_echo-1_bold.nii.gz"), f("sub-01_task-a_run-2_echo-1_bold.nii.gz")]));
    }

    #[test]
    fn short_events_never_fall_between_frame_centres() {
        // Issue #9: TR 2 s, 0.772 s events off the centres (1, 3, 5 s).
        let ev = vec![
            (0.1, 0.772, "a".to_string()),
            (2.0, 0.772, "b".to_string()),
            (4.9, 0.0, "a".to_string()),
        ];
        let c = vec!["a".to_string(), "b".to_string()];
        assert_eq!(events_per_frame(&ev, &c, 4, 2.0), [1, 2, 1, 0]);
    }

    #[test]
    fn a_runs_events_and_confounds_are_found_per_frame() {
        let root = std::env::temp_dir().join(format!("vb-run-tables-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let func = root.join("sub-01/func");
        let prep = root.join("derivatives/fmriprep/sub-01/func");
        std::fs::create_dir_all(&func).unwrap();
        std::fs::create_dir_all(&prep).unwrap();
        std::fs::write(root.join("dataset_description.json"), "{}").unwrap();
        let bold = func.join("sub-01_task-motor_run-1_bold.nii.gz");
        std::fs::write(&bold, b"x").unwrap();
        std::fs::write(
            func.join("sub-01_task-motor_run-1_events.tsv"),
            "onset\tduration\ttrial_type\n2\t4\tleft\n8\t2\tright\n",
        )
        .unwrap();
        std::fs::write(
            func.join("sub-01_task-motor_run-2_events.tsv"),
            "onset\tduration\ttrial_type\n0\t20\tother\n",
        )
        .unwrap();
        std::fs::write(
            prep.join("sub-01_task-motor_run-1_desc-confounds_timeseries.tsv"),
            "framewise_displacement\nn/a\n0.1\n0.7\n0.2\n0.3\n",
        )
        .unwrap();
        // Issue #16: a row short, or a row over, and no FD at all.
        assert_eq!(for_run(&bold, 4, 2.0).fd, None);
        let short = for_run(&bold, 6, 2.0);
        assert!(short.fd.is_none() && short.fd_note().is_some(), "{:?}", short.fd_unaligned);
        std::fs::write(
            prep.join("sub-01_task-motor_run-1_desc-confounds_timeseries.tsv"),
            "framewise_displacement\nn/a\n0.1\n0.7\n0.2\n0.3\n0.0\n",
        )
        .unwrap();
        let t = for_run(&bold, 6, 2.0);
        assert!(t.fd_unaligned.is_none());
        assert_eq!(t.conditions, ["left", "right"]);
        // Frame centres at 1, 3, 5, 7, 9, 11 s.
        assert_eq!(t.events.unwrap(), [0, 1, 1, 0, 2, 0]);
        assert_eq!(t.fd.unwrap(), [0.0, 0.1, 0.7, 0.2, 0.3, 0.0]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn raw_events_are_inherited_from_the_dataset_root() {
        let root = std::env::temp_dir().join(format!("vb-raw-events-{}", std::process::id()));
        let func = root.join("sub-01/ses-test/func");
        std::fs::create_dir_all(&func).unwrap();
        std::fs::write(root.join("dataset_description.json"), "{}").unwrap();
        std::fs::write(root.join("task-ffl_events.tsv"), "onset\tduration\ttrial_type\n10\t15\tFinger\n").unwrap();
        std::fs::write(root.join("task-rest_events.tsv"), "onset\tduration\n").unwrap();
        let img = func.join("sub-01_ses-test_task-ffl_bold.nii.gz");
        assert_eq!(events_file(&img), Some(root.join("task-ffl_events.tsv")));
        // A run's own file is the more specific one.
        let own = func.join("sub-01_ses-test_task-ffl_events.tsv");
        std::fs::write(&own, "onset\tduration\ttrial_type\n0\t5\tA\n").unwrap();
        assert_eq!(events_file(&img), Some(own.clone()));
        // ffs's preprocessed run in derivatives takes the raw run's events.
        let ffs = root.join("derivatives/voxelbase-ffs/sub-01");
        std::fs::create_dir_all(&ffs).unwrap();
        let fin = ffs.join("stage10.final.ses-test.task-ffl.nii.gz");
        assert_eq!(events_file(&fin), Some(own));
        let other = ffs.join("stage10.final.ses-test.task-rest.nii.gz");
        assert_eq!(events_file(&other), Some(root.join("task-rest_events.tsv")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
