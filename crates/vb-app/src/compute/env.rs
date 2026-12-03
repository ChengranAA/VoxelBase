//! The Python environments ffs runs in, one per ffs commit, made with uv.
//!
//! `<data>/compute/envs/<commit>/` is a uv virtual environment with ffs
//! installed from its repository at that commit. `<data>` is
//! `$VOXELBASE_DATA`, `$XDG_DATA_HOME/voxelbase` or
//! `~/.local/share/voxelbase`: an environment is about 2 GB, so it does not
//! live with the settings.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::FFS_REPO;

/// The data directory of the compute unit.
pub fn root() -> PathBuf {
    std::env::var_os("VOXELBASE_DATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_DATA_HOME").map(|p| PathBuf::from(p).join("voxelbase")))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share/voxelbase")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("compute")
}

/// The environment of `commit`.
pub fn env_dir(commit: &str) -> PathBuf {
    root().join("envs").join(commit)
}

/// An executable in the environment of `commit` (`python`, `ffs_autoproc`).
pub fn bin(commit: &str, name: &str) -> PathBuf {
    let dir = env_dir(commit);
    if cfg!(windows) {
        dir.join("Scripts").join(format!("{name}.exe"))
    } else {
        dir.join("bin").join(name)
    }
}

/// Whether `commit` is installed (its ffs_autoproc exists).
pub fn installed(commit: &str) -> bool {
    bin(commit, "ffs_autoproc").exists()
}

/// Where uv is: on PATH, or where its installers put it.
pub fn uv() -> Option<PathBuf> {
    let name = if cfg!(windows) { "uv.exe" } else { "uv" };
    let mut places: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        places.push(home.join(".local/bin"));
        places.push(home.join(".cargo/bin"));
    }
    places.push(PathBuf::from("/opt/homebrew/bin"));
    places.push(PathBuf::from("/usr/local/bin"));
    places.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// The newest commit on ffs's default branch (`git ls-remote`). None when
/// offline or git is missing: the caller then says nothing (Latest 03).
pub fn latest_commit() -> Option<String> {
    let out = Command::new("git").args(["ls-remote", FFS_REPO, "HEAD"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let hash = text.split_whitespace().next()?;
    (hash.len() == 40 && hash.chars().all(|c| c.is_ascii_hexdigit())).then(|| hash.to_string())
}

/// What went wrong while installing, in the tool's own words.
#[derive(Debug)]
pub struct InstallError(pub String);

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn run(cmd: &mut Command) -> Result<(), InstallError> {
    let out = cmd.output().map_err(|e| InstallError(e.to_string()))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let tail: Vec<&str> = err.lines().rev().take(12).collect();
    Err(InstallError(tail.into_iter().rev().collect::<Vec<_>>().join("\n")))
}

/// Make the environment of `commit` and install ffs into it. Blocking (a
/// minute or more: torch is large); run it off the interface thread. A
/// half-made environment is removed.
pub fn install(commit: &str) -> Result<(), InstallError> {
    let uv = uv().ok_or_else(|| InstallError("uv not found".into()))?;
    let dir = env_dir(commit);
    if installed(commit) {
        return Ok(());
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.parent().unwrap_or(Path::new(".")))
        .map_err(|e| InstallError(e.to_string()))?;
    let result = run(Command::new(&uv).args(["venv", "-q", "--python", "3.12"]).arg(&dir)).and_then(|()| {
        run(Command::new(&uv)
            .args(["pip", "install", "-q", "--python"])
            .arg(bin(commit, "python"))
            .arg(format!("fastfuncstuff @ git+{FFS_REPO}@{commit}")))
    });
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    result
}

/// Remove every environment except `keep` (the current and the previous
/// one, Latest ③ A).
pub fn prune(keep: &[&str]) {
    let Ok(rd) = std::fs::read_dir(root().join("envs")) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !keep.contains(&name.as_str()) {
            super::worker::stop();
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Delete the compute environment (every ffs environment and the
/// option-table snapshots). uv's own cache is shared with the user's other
/// projects and is left alone. Results, run records and proc.toml files
/// live with the data and are kept (Menu ③ A).
pub fn delete_all() -> std::io::Result<()> {
    super::worker::stop();
    let r = root();
    if r.exists() {
        std::fs::remove_dir_all(&r)?;
    }
    Ok(())
}

/// Bytes under `dir`, following no links.
pub fn size(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

/// "2.1 GB".
pub fn human(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(human(2_100_000_000), "2.1 GB");
        assert_eq!(human(340_000_000), "340 MB");
    }
}
