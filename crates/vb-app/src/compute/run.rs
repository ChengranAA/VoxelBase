//! Running ffs_autoproc for a subject: ffs writes the script, bash runs it.
//!
//! No progress, only waiting and time (Main): the script prints
//! `== stageNN: … ==` as each stage starts, and each stage is timed from
//! that. The script is never edited by VoxelBase; when it was changed
//! outside since ffs wrote it, the changed one is run as it is, and the run
//! record says so and keeps a copy (Autoproc ④ A).
//!
//! Everything a run leaves is in `<dataset>/derivatives/voxelbase-ffs/
//! <subject>/`: the script, its log, `vb_script.json` (the script's
//! fingerprint) and `vb_run.json` (the last run).

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::env;
use super::proc_toml::ProcToml;
use super::schema::Schema;

/// The results folder of `dataset`.
pub fn results(dataset: &Path) -> PathBuf {
    dataset.join("derivatives").join("voxelbase-ffs")
}

/// Where `subject`'s run lives.
pub fn work_dir(dataset: &Path, subject: &str) -> PathBuf {
    results(dataset).join(subject)
}

pub fn script_path(dataset: &Path, subject: &str) -> PathBuf {
    work_dir(dataset, subject).join(format!("proc_{subject}.sh"))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StageTime {
    /// `02`, `preflight`, `QC`.
    pub stage: String,
    /// ffs's words after the number (`moco`).
    pub label: String,
    pub secs: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Done,
    Failed,
    Stopped,
}

/// `vb_run.json`: the last run of a subject.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub commit: String,
    pub started: u64,
    pub secs: f64,
    pub status: Status,
    pub stages: Vec<StageTime>,
    /// The script was changed outside VoxelBase before this run.
    pub external: bool,
    /// The copy of that script, relative to the work folder.
    pub external_copy: Option<String>,
    /// ffs's first error line, verbatim.
    pub error: Option<String>,
    /// The ffs_autoproc arguments it ran with.
    pub argv: Vec<String>,
}

impl Record {
    /// It ran with other settings than `proc` gives `subject` now: ffs
    /// keeps the outputs it already has, so a new RUN only adds what is
    /// missing (the row says so).
    pub fn settings_changed(&self, proc: &ProcToml, subject: &str, schema: &Schema) -> bool {
        !self.argv.is_empty() && self.argv != proc.argv(subject, schema)
    }

    pub fn read(dataset: &Path, subject: &str) -> Option<Record> {
        let text = std::fs::read_to_string(work_dir(dataset, subject).join("vb_run.json")).ok()?;
        serde_json::from_str(&text).ok()
    }
}

/// `vb_script.json`: the fingerprint of the script as ffs wrote it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Written {
    sha256: String,
    commit: String,
    at: u64,
}

fn sha(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect())
}

/// When the script was changed outside VoxelBase: the time of the change
/// (Unix seconds). None when it is as ffs wrote it, or there is none.
pub fn external_change(dataset: &Path, subject: &str) -> Option<u64> {
    let script = script_path(dataset, subject);
    let now = sha(&script)?;
    let text = std::fs::read_to_string(work_dir(dataset, subject).join("vb_script.json")).ok()?;
    let w: Written = serde_json::from_str(&text).ok()?;
    if w.sha256 == now {
        return None;
    }
    let t = std::fs::metadata(&script).and_then(|m| m.modified()).ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}

/// A stage line the script prints: (`02`, `moco`), (`preflight`, …).
pub fn stage_of(line: &str) -> Option<(String, String)> {
    let body = line.trim().strip_prefix("== ")?.strip_suffix(" ==")?;
    let (head, label) = body.split_once(':').map_or((body, ""), |(h, l)| (h, l.trim()));
    let head = head.trim();
    if let Some(n) = head.strip_prefix("stage") {
        let digits: String = n.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            return None;
        }
        return Some((digits, label.to_string()));
    }
    if head == "preflight" {
        return Some(("preflight".into(), label.to_string()));
    }
    if head.starts_with("QC") {
        return Some(("QC".into(), label.to_string()));
    }
    None
}

/// What a run tells the interface, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// ffs is writing the script.
    Writing { subject: String },
    /// A stage began (the previous one ended).
    Stage { subject: String, stage: String, label: String },
    /// A line of output (kept for the full log view).
    Line { subject: String, line: String },
    /// The subject finished; its record is written.
    Finished { subject: String, record: Record },
}

/// The running script, to stop it.
#[derive(Clone, Default)]
pub struct Handle(Arc<Mutex<Option<Child>>>, Arc<std::sync::atomic::AtomicBool>);

impl Handle {
    /// Stop the run: the script and everything it started.
    pub fn stop(&self) {
        self.1.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut g) = self.0.lock()
            && let Some(child) = g.as_mut()
        {
            #[cfg(unix)]
            {
                let _ = Command::new("kill").arg("-TERM").arg(format!("-{}", child.id())).status();
            }
            let _ = child.kill();
        }
    }

    pub fn stopped(&self) -> bool {
        self.1.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Keep `child` so [`Handle::stop`] reaches it.
    pub fn hold(&self, child: Child) {
        if let Ok(mut g) = self.0.lock() {
            *g = Some(child);
        }
    }

    /// Wait for the held process; true when it ended well.
    pub fn wait(&self) -> bool {
        let child = self.0.lock().ok().and_then(|mut g| g.take());
        child.and_then(|mut c| c.wait().ok()).is_some_and(|s| s.success())
    }
}

/// The line that says why ffs stopped: an ERROR line, else one that
/// reads like a diagnostic (issue #18: "multiple -input files require
/// -reg_echo", not the last settings line), else the last line.
pub fn first_error(out: &str) -> Option<String> {
    let said = |l: &&str| {
        let t = l.trim_start();
        t.starts_with("ERROR") || t.starts_with("error") || t.starts_with("ffs_autoproc:")
    };
    let reads_like = |l: &&str| {
        let t = l.to_ascii_lowercase();
        ["error", "require", "cannot", "can't", "failed", "fatal", "not found", "no such", "invalid", "usage"]
            .iter()
            .any(|w| t.contains(w))
    };
    out.lines()
        .find(said)
        .or_else(|| out.lines().find(reads_like))
        .or_else(|| out.lines().rev().find(|l| !l.trim().is_empty()))
        .map(|l| l.trim().to_string())
}

/// Run `subject` (blocking; call it off the interface thread). Events go to
/// `tx`; the record is written and returned.
pub fn run_subject(
    commit: &str,
    proc: &ProcToml,
    schema: &Schema,
    subject: &str,
    tx: &Sender<Event>,
    handle: &Handle,
) -> Record {
    let dataset = PathBuf::from(&proc.scope.dataset);
    let work = work_dir(&dataset, subject);
    let script = script_path(&dataset, subject);
    let started = super::now();
    let clock = Instant::now();
    let mut rec = Record {
        commit: commit.to_string(),
        started,
        argv: proc.argv(subject, schema),
        ..Record::default()
    };
    let say = |e: Event| {
        let _ = tx.send(e);
    };
    let finish = |mut rec: Record, clock: Instant| {
        rec.secs = clock.elapsed().as_secs_f64();
        let _ = std::fs::create_dir_all(&work);
        let _ = std::fs::write(work.join("vb_run.json"), serde_json::to_string_pretty(&rec).unwrap_or_default());
        say(Event::Finished { subject: subject.to_string(), record: rec.clone() });
        rec
    };
    if let Err(e) = std::fs::create_dir_all(&work) {
        rec.status = Status::Failed;
        rec.error = Some(e.to_string());
        return finish(rec, clock);
    }
    // A copy of the settings beside the results (Toml ① A).
    let _ = proc.write(&results(&dataset).join("proc.toml"));

    if external_change(&dataset, subject).is_some() {
        rec.external = true;
        let name = format!("proc_{subject}.external-{started}.sh");
        if std::fs::copy(&script, work.join(&name)).is_ok() {
            rec.external_copy = Some(name);
        }
    } else {
        say(Event::Writing { subject: subject.to_string() });
        let mut argv = proc.argv(subject, schema);
        argv.extend(["-out".into(), script.display().to_string(), "-work_dir".into(), work.display().to_string()]);
        let out = Command::new(env::bin(commit, "ffs_autoproc")).args(&argv).current_dir(&work).output();
        let out = match out {
            Ok(o) => o,
            Err(e) => {
                rec.status = Status::Failed;
                rec.error = Some(e.to_string());
                return finish(rec, clock);
            }
        };
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let _ = std::fs::write(work.join(format!("proc_{subject}.write.log")), &text);
        for l in text.lines() {
            say(Event::Line { subject: subject.to_string(), line: l.to_string() });
        }
        if !out.status.success() {
            rec.status = Status::Failed;
            rec.error = first_error(&text);
            rec.stages.push(StageTime { stage: "preflight".into(), label: String::new(), secs: clock.elapsed().as_secs_f64() });
            return finish(rec, clock);
        }
        let w = Written { sha256: sha(&script).unwrap_or_default(), commit: commit.to_string(), at: super::now() };
        let _ = std::fs::write(work.join("vb_script.json"), serde_json::to_string_pretty(&w).unwrap_or_default());
    }
    if handle.stopped() {
        rec.status = Status::Stopped;
        return finish(rec, clock);
    }

    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut paths = vec![env::bin(commit, "python").parent().map(Path::to_path_buf).unwrap_or_default()];
    paths.extend(std::env::split_paths(&path));
    let mut cmd = Command::new("bash");
    env::prelude_env(&mut cmd, commit);
    cmd.arg("-c")
        .arg(format!("{}bash \"$1\" 2>&1", env::SHELL_PRELUDE))
        .arg("_")
        .arg(&script)
        .current_dir(&work)
        .env("PATH", std::env::join_paths(paths).unwrap_or(path))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            rec.status = Status::Failed;
            rec.error = Some(e.to_string());
            return finish(rec, clock);
        }
    };
    let stdout = child.stdout.take();
    if let Ok(mut g) = handle.0.lock() {
        *g = Some(child);
    }
    let mut log = std::fs::File::create(work.join(format!("proc_{subject}.log"))).ok();
    let mut current: Option<(StageTime, Instant)> = None;
    let mut last_lines: Vec<String> = vec![];
    if let Some(out) = stdout {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(f) = log.as_mut() {
                use std::io::Write;
                let _ = writeln!(f, "{line}");
            }
            if let Some((stage, label)) = stage_of(&line) {
                if let Some((mut t, at)) = current.take() {
                    t.secs = at.elapsed().as_secs_f64();
                    rec.stages.push(t);
                }
                say(Event::Stage { subject: subject.to_string(), stage: stage.clone(), label: label.clone() });
                current = Some((StageTime { stage, label, secs: 0.0 }, Instant::now()));
            }
            last_lines.push(line.clone());
            if last_lines.len() > 40 {
                last_lines.remove(0);
            }
            say(Event::Line { subject: subject.to_string(), line });
        }
    }
    let status = handle.0.lock().ok().and_then(|mut g| g.take()).and_then(|mut c| c.wait().ok());
    if let Some((mut t, at)) = current.take() {
        t.secs = at.elapsed().as_secs_f64();
        rec.stages.push(t);
    }
    rec.status = if handle.stopped() {
        Status::Stopped
    } else if status.is_some_and(|s| s.success()) {
        Status::Done
    } else {
        rec.error = first_error(&last_lines.join("\n"));
        Status::Failed
    };
    finish(rec, clock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_lines_are_read() {
        assert_eq!(stage_of("== stage02: moco =="), Some(("02".into(), "moco".into())));
        assert_eq!(stage_of("== stage08b: runs → grandmean space (single resample) ==").unwrap().0, "08");
        assert_eq!(stage_of("== preflight: inputs + tools ==").unwrap().0, "preflight");
        assert_eq!(stage_of("== QC report ==").unwrap().0, "QC");
        assert_eq!(stage_of("echo == stage02"), None);
        assert_eq!(first_error("wrote x\nERROR task-a: bad\n"), Some("ERROR task-a: bad".into()));
        // Issue #18: the diagnostic, not the settings printed after it.
        assert_eq!(
            first_error("ffs_moco: multiple -input files require -reg_echo N|mean\nfinal data resampling: wsinc5\n"),
            Some("ffs_moco: multiple -input files require -reg_echo N|mean".into())
        );
    }

    #[test]
    fn a_script_changed_outside_is_seen() {
        let ds = std::env::temp_dir().join(format!("vb-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ds);
        let work = work_dir(&ds, "sub-01");
        std::fs::create_dir_all(&work).unwrap();
        let script = script_path(&ds, "sub-01");
        std::fs::write(&script, "echo hi\n").unwrap();
        let w = Written { sha256: sha(&script).unwrap(), commit: "c".into(), at: 0 };
        std::fs::write(work.join("vb_script.json"), serde_json::to_string(&w).unwrap()).unwrap();
        assert_eq!(external_change(&ds, "sub-01"), None);
        std::fs::write(&script, "echo changed\n").unwrap();
        assert!(external_change(&ds, "sub-01").is_some());
        let _ = std::fs::remove_dir_all(ds);
    }
}
