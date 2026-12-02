//! Recently opened folders and files, for the start screen.
//!
//! `recent.json` in the settings directory ([`crate::config`]): a list of
//! `{"path", "when"}`, newest first.

use std::path::{Path, PathBuf};

/// Entries kept.
pub const MAX: usize = 9;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Recent {
    pub path: PathBuf,
    /// Unix seconds of the last open.
    pub when: u64,
}

pub fn default_path() -> PathBuf {
    crate::config::path("recent.json")
}

/// The list before JSON: `<unix seconds>\t<path>` per line.
fn legacy(text: &str) -> Vec<Recent> {
    text.lines()
        .filter_map(|l| {
            let (t, p) = l.split_once('\t')?;
            Some(Recent {
                path: PathBuf::from(p),
                when: t.parse().unwrap_or(0),
            })
        })
        .collect()
}

/// Read the list (missing or unreadable: empty; vanished paths dropped).
pub fn load(file: &Path) -> Vec<Recent> {
    crate::config::load(file, legacy)
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.path.exists())
        .take(MAX)
        .collect()
}

/// Put `path` first (dropping an older entry for it) and save.
pub fn touch(file: &Path, path: &Path, now: u64) -> std::io::Result<Vec<Recent>> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut list = load(file);
    list.retain(|r| r.path != path);
    list.insert(0, Recent { path, when: now });
    list.truncate(MAX);
    crate::config::save(file, &list)?;
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_unique_bounded_and_existing_only() {
        let dir = std::env::temp_dir().join(format!("vb-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cfg/recent.json");
        assert!(load(&file).is_empty());
        let paths: Vec<PathBuf> = (0..12)
            .map(|i| {
                let p = dir.join(format!("d{i}"));
                std::fs::create_dir_all(&p).unwrap();
                std::fs::canonicalize(p).unwrap()
            })
            .collect();
        for (i, p) in paths.iter().enumerate() {
            touch(&file, p, i as u64).unwrap();
        }
        let l = load(&file);
        assert_eq!(l.len(), MAX);
        assert_eq!(l[0].path, paths[11]);
        // Reopening moves to the front without duplicating.
        touch(&file, &paths[5], 99).unwrap();
        let l = load(&file);
        assert_eq!((l[0].path.clone(), l[0].when), (paths[5].clone(), 99));
        assert_eq!(l.iter().filter(|r| r.path == paths[5]).count(), 1);
        // Deleted folders disappear.
        std::fs::remove_dir_all(&paths[5]).unwrap();
        assert!(load(&file).iter().all(|r| r.path != paths[5]));
        std::fs::remove_dir_all(&dir).ok();
    }
}
