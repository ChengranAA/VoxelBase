//! The compute unit: ffs_autoproc (fastfuncstuff) run from VoxelBase.
//!
//! VoxelBase never imports ffs. It keeps a Python environment per ffs
//! commit (made with uv), reads ffs's own option table through a small
//! bridge script ([`worker`]), writes what was chosen into `proc.toml`
//! ([`proc_toml`]), asks ffs to write the script and runs it with bash
//! ([`run`]). Design: the Compute boards (`docs/design/prototype/Compute*`).
//!
//! ffs changes fast and has no releases, so a version is a git commit and
//! the interface follows whatever ffs is installed ([`schema`]): options it
//! knows are drawn its own way, every other option is drawn from its type.

pub mod bids;
pub mod cmdline;
pub mod env;
pub mod proc_toml;
pub mod qc;
pub mod run;
pub mod schema;
pub mod tools;
pub mod worker;

use serde::{Deserialize, Serialize};

/// ffs's repository.
pub const FFS_REPO: &str = "https://github.com/dowdlelt/fastfuncstuff";

/// The ffs commit this VoxelBase's curated controls were checked against.
/// Only shown ("界面验证到 …") and used by the development check; newer
/// commits are installed as they come.
pub const VERIFIED_FFS: &str = "84518c8";

/// What the compute unit remembers (`compute.json` in the settings
/// directory).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The workspace menu's switch. A new install starts on; nothing is
    /// downloaded until the first RUN (Menu ④ A).
    pub enabled: bool,
    /// The ffs commit in use (full hash), once one is installed.
    pub current: Option<String>,
    /// The one before it, kept for going back (Latest ③ A).
    pub previous: Option<String>,
    /// Unix seconds of the last look for a newer commit (at most daily).
    pub last_check: u64,
    /// The newest commit seen at that look, when it is not `current`.
    pub newer: Option<String>,
    /// TOOLS groups unfolded, per folder (ComputeTools 01 A: "展开的组记在
    /// 这个文件夹里").
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub tool_groups: std::collections::BTreeMap<String, Vec<String>>,
}

impl Settings {
    fn file() -> std::path::PathBuf {
        crate::config::path("compute.json")
    }

    /// Read `compute.json`; a missing file is a new install (enabled).
    pub fn load() -> Settings {
        crate::config::load(&Self::file(), |_| Settings::default()).unwrap_or(Settings {
            enabled: true,
            ..Settings::default()
        })
    }

    pub fn save(&self) -> std::io::Result<()> {
        crate::config::save(&Self::file(), self)
    }

    /// Whether to look for a newer ffs now: at most once a day.
    pub fn check_due(&self, now: u64) -> bool {
        now.saturating_sub(self.last_check) >= 24 * 3600
    }
}

/// The first `n` characters of a commit, for showing.
pub fn short(commit: &str) -> &str {
    &commit[..commit.len().min(7)]
}

/// Seconds since the Unix epoch.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_at_most_once_a_day() {
        let s = Settings { last_check: 1_000_000, ..Settings::default() };
        assert!(!s.check_due(1_000_000 + 3600));
        assert!(s.check_due(1_000_000 + 24 * 3600));
        assert_eq!(short("84518c8abcdef"), "84518c8");
        assert_eq!(short("abc"), "abc");
    }
}
