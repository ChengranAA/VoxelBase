//! The bridge script (`vb_worker.py`) and how it is called.
//!
//! One request per process, JSON in and out. The script ships inside
//! VoxelBase and is written next to the environments before each call, so
//! it always matches this build.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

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

/// Run `request` with the Python of `commit`, `input` on stdin; the JSON it
/// prints. An `error` in that JSON, or no JSON at all, is an Err with the
/// text to show verbatim.
pub fn call(commit: &str, request: &str, input: Option<&str>) -> Result<serde_json::Value, String> {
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
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        let err = String::from_utf8_lossy(&out.stderr);
        err.lines().last().unwrap_or("no answer").to_string()
    })?;
    match v.get("error").and_then(|e| e.as_str()) {
        Some(e) => Err(e.to_string()),
        None => Ok(v),
    }
}
