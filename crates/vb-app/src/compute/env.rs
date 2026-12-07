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
    // uv's own CPython, never one found on PATH: FSL's or conda's Python
    // brings its own libomp, torch another, and ffs_moco aborts with
    // "OMP: Error #15" on the first run.
    let result = run(Command::new(&uv)
        .args(["venv", "-q", "--python", "3.12", "--python-preference", "only-managed"])
        .arg(&dir))
    .and_then(|()| {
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

/// FreeSurfer's home: `FREESURFER_HOME` when it holds the setup script,
/// else the newest `/Applications/freesurfer/<version>`, else
/// `/usr/local/freesurfer`. An app started from the Finder has no
/// FREESURFER_HOME, and ffs's anatomy stages fail with "freesurfer has
/// not been properly sourced" without it.
pub fn freesurfer_home() -> Option<PathBuf> {
    let ok = |p: &Path| p.join("SetUpFreeSurfer.sh").is_file();
    if let Some(h) = std::env::var_os("FREESURFER_HOME").map(PathBuf::from)
        && ok(&h)
    {
        return Some(h);
    }
    freesurfer_in(Path::new("/Applications/freesurfer")).or_else(|| {
        let p = PathBuf::from("/usr/local/freesurfer");
        ok(&p).then_some(p)
    })
}

/// The newest version folder under `root` with the setup script (or
/// `root` itself when it is one).
fn freesurfer_in(root: &Path) -> Option<PathBuf> {
    if root.join("SetUpFreeSurfer.sh").is_file() {
        return Some(root.to_path_buf());
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("SetUpFreeSurfer.sh").is_file())
        .collect();
    found.sort_by_key(|a| version_key(a));
    found.pop()
}

fn version_key(p: &Path) -> Vec<u64> {
    p.file_name()
        .map(|n| n.to_string_lossy().split('.').map(|s| s.parse().unwrap_or(0)).collect())
        .unwrap_or_default()
}

/// Shell lines run before a PROC script or a tool: source FreeSurfer
/// (`VB_FS_HOME`, when found) and put the environment's bin back in
/// front of whatever its setup prepended (`VB_ENV_BIN`).
pub const SHELL_PRELUDE: &str = "if [ -n \"$VB_FS_HOME\" ]; then export FREESURFER_HOME=\"$VB_FS_HOME\"; . \"$VB_FS_HOME/SetUpFreeSurfer.sh\" >/dev/null 2>&1; fi; export PATH=\"$VB_ENV_BIN:$PATH\"; ";

/// Set what [`SHELL_PRELUDE`] reads on `cmd`.
pub fn prelude_env(cmd: &mut Command, commit: &str) {
    if let Some(h) = freesurfer_home() {
        cmd.env("VB_FS_HOME", h);
    }
    cmd.env("VB_ENV_BIN", bin(commit, "python").parent().map(Path::to_path_buf).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(human(2_100_000_000), "2.1 GB");
        assert_eq!(human(340_000_000), "340 MB");
    }

    #[test]
    fn freesurfer_is_the_newest_version_with_its_setup() {
        let root = std::env::temp_dir().join(format!("vb-fs-{}", std::process::id()));
        for v in ["7.4.1", "8.1.0", "8.0.0", "notes"] {
            std::fs::create_dir_all(root.join(v)).unwrap();
        }
        for v in ["7.4.1", "8.1.0", "8.0.0"] {
            std::fs::write(root.join(v).join("SetUpFreeSurfer.sh"), "").unwrap();
        }
        assert_eq!(freesurfer_in(&root), Some(root.join("8.1.0")));
        assert_eq!(freesurfer_in(&root.join("notes")), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
