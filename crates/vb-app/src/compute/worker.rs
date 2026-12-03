//! The bridge script (`vb_worker.py`) and how it is called.
//!
//! One Python process stays up per ffs commit (ComputeWindow: a resident
//! worker), so ffs is imported once: requests go in one JSON line at a
//! time and answers come back the same way. If it is not there or breaks,
//! the request is made once more in a process of its own. The script ships
//! inside VoxelBase and is written next to the environments before it
//! starts, so it always matches this build. It ends with VoxelBase: its
//! stdin closes and it leaves its loop.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;

use super::env;

const SCRIPT: &str = include_str!("vb_worker.py");

fn script() -> std::io::Result<PathBuf> {
    let path = env::root().join("vb_worker.py");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(SCRIPT) {
        std::fs::create_dir_all(env::root())?;
        std::fs::write(&path, SCRIPT)?;
    }
    Ok(path)
}

/// The worker that is up: its commit and its pipes.
struct Live {
    commit: String,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);

fn start(commit: &str) -> std::io::Result<Live> {
    let mut child = Command::new(env::bin(commit, "python"))
        .arg(script()?)
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| std::io::Error::other("no stdin"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("no stdout"))?;
    Ok(Live {
        commit: commit.to_string(),
        child,
        stdin,
        stdout: BufReader::new(stdout),
    })
}

/// One request to the resident worker of `commit` (started, or replaced
/// when it is another commit's). None when the worker could not answer.
fn ask(commit: &str, request: &str, input: &serde_json::Value) -> Option<serde_json::Value> {
    let mut live = LIVE.lock().ok()?;
    if live.as_ref().is_none_or(|l| l.commit != commit) {
        *live = None;
        *live = Some(start(commit).ok()?);
    }
    let l = live.as_mut()?;
    let line = serde_json::json!({ "request": request, "input": input }).to_string();
    let answer = (|| {
        writeln!(l.stdin, "{line}").ok()?;
        l.stdin.flush().ok()?;
        let mut out = String::new();
        (l.stdout.read_line(&mut out).ok()? > 0).then_some(())?;
        serde_json::from_str::<serde_json::Value>(&out).ok()
    })();
    if answer.is_none() {
        // Broken: let it go, the next request starts a fresh one.
        *live = None;
    }
    answer
}

/// Stop the resident worker (before its environment is deleted).
pub fn stop() {
    if let Ok(mut live) = LIVE.lock() {
        *live = None;
    }
}

/// One request in a process of its own (the fallback).
fn once(commit: &str, request: &str, input: Option<&str>) -> Result<serde_json::Value, String> {
    let script = script().map_err(|e| e.to_string())?;
    let mut child = Command::new(env::bin(commit, "python"))
        .arg(script)
        .arg(request)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.unwrap_or("").as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    serde_json::from_slice(&out.stdout).map_err(|_| {
        let err = String::from_utf8_lossy(&out.stderr);
        err.lines().last().unwrap_or("no answer").to_string()
    })
}

/// Run `request` with the Python of `commit`, `input` (JSON text) as its
/// input; the JSON it answers. An `error` in that JSON, or no JSON at all,
/// is an Err with the text to show verbatim.
pub fn call(commit: &str, request: &str, input: Option<&str>) -> Result<serde_json::Value, String> {
    let given = match input {
        Some(t) => serde_json::from_str(t).map_err(|e| e.to_string())?,
        None => serde_json::Value::Null,
    };
    let v = match ask(commit, request, &given) {
        Some(v) => v,
        None => once(commit, request, input)?,
    };
    match v.get("error").and_then(|e| e.as_str()) {
        Some(e) => Err(e.to_string()),
        None => Ok(v),
    }
}
