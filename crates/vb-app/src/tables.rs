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

/// What the timeline shows of a run's tables, per frame.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RunTables {
    /// Condition names in order of first onset.
    pub conditions: Vec<String>,
    /// Per frame: 0 outside any event, else 1 + condition index.
    pub events: Option<Vec<u8>>,
    /// Per frame: framewise displacement, mm.
    pub fd: Option<Vec<f32>>,
    /// Where the FD came from: `confounds` (fMRIPrep) or `proc` (PROC's
    /// motion parameters); empty without one.
    pub fd_from: String,
    /// The six motion parameters (trans_x … rot_z), each per frame.
    pub motion: Vec<Vec<f32>>,
}

/// The BIDS entities of a run file name, without its suffix and
/// extension (`sub-01_task-motor_run-1`).
fn run_key(file: &str) -> Option<String> {
    let stem = file.split('.').next()?;
    let parts: Vec<&str> = stem.split('_').filter(|p| p.contains('-')).collect();
    let keep: Vec<&str> = parts
        .into_iter()
        .filter(|p| {
            let k = p.split('-').next().unwrap_or("");
            matches!(
                k,
                "sub" | "ses" | "task" | "acq" | "ce" | "dir" | "rec" | "run" | "echo"
            )
        })
        .collect();
    (!keep.is_empty()).then(|| keep.join("_"))
}

/// Find the events beside a 4D run and the fMRIPrep confounds of the same
/// run (in `derivatives/*/`), sampled per frame of `frames` at `tr`
/// seconds.
pub fn for_run(image: &Path, frames: usize, tr: f64) -> RunTables {
    let mut out = RunTables::default();
    let Some(file) = image.file_name().map(|n| n.to_string_lossy().to_string()) else {
        return out;
    };
    let Some(key) = run_key(&file) else {
        return out;
    };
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
    if let Some(dir) = image.parent()
        && let Some(ev) = list(dir)
            .into_iter()
            .find(|p| p.to_string_lossy().ends_with("_events.tsv") && same(p))
            .and_then(|p| Table::read(&p).ok())
            .and_then(|t| t.events())
    {
        let mut conditions: Vec<String> = Vec::new();
        for (_, _, c) in &ev {
            if !conditions.contains(c) {
                conditions.push(c.clone());
            }
        }
        let per = (0..frames)
            .map(|k| {
                let t = (k as f64 + 0.5) * tr;
                ev.iter()
                    .find(|(on, dur, _)| t >= *on as f64 && t < (*on + dur.max(0.0)) as f64)
                    .map_or(0, |(_, _, c)| {
                        1 + conditions.iter().position(|x| x == c).unwrap_or(0) as u8
                    })
            })
            .collect();
        out.conditions = conditions;
        out.events = Some(per);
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
        let Some(table) = list(&dir)
            .into_iter()
            .find(|p| {
                let n = p.to_string_lossy();
                n.contains("confounds") && n.ends_with(".tsv") && same(p)
            })
            .and_then(|p| Table::read(&p).ok())
        else {
            continue;
        };
        out.fd = table.framewise_displacement().map(per_frame);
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
    if out.fd.is_none()
        && let Some(p) = ffs_motion(image, root)
    {
        out.fd = Some(per_frame(power_fd(&p)));
        out.fd_from = "proc".into();
    } else if out.fd.is_some() {
        out.fd_from = "confounds".into();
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
fn ffs_motion(image: &Path, root: Option<&Path>) -> Option<Vec<[f32; 6]>> {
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
    read_motion(&pick)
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
        std::fs::remove_dir_all(&root).ok();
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
        let t = for_run(&bold, 6, 2.0);
        assert_eq!(t.conditions, ["left", "right"]);
        // Frame centres at 1, 3, 5, 7, 9, 11 s.
        assert_eq!(t.events.unwrap(), [0, 1, 1, 0, 2, 0]);
        assert_eq!(t.fd.unwrap(), [0.0, 0.1, 0.7, 0.2, 0.3, 0.0]);
        std::fs::remove_dir_all(&root).ok();
    }
}
