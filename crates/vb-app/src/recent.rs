//! Recently opened folders and files, for the start screen.
//!
//! One line per entry, `<unix seconds>\t<path>`, newest first, in
//! `$VOXELBASE_CONFIG/recent.txt` (default `~/.config/voxelbase`).

use std::path::{Path, PathBuf};

/// Entries kept.
pub const MAX: usize = 9;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recent {
    pub path: PathBuf,
    /// Unix seconds of the last open.
    pub when: u64,
}

pub fn default_path() -> PathBuf {
    crate::quick::QuickMenu::default_path().with_file_name("recent.txt")
}

/// Read the list (missing or unreadable: empty; vanished paths dropped).
pub fn load(file: &Path) -> Vec<Recent> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| {
            let (t, p) = l.split_once('\t')?;
            let path = PathBuf::from(p);
            path.exists().then(|| Recent {
                path,
                when: t.parse().unwrap_or(0),
            })
        })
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
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text: String = list
        .iter()
        .map(|r| format!("{}\t{}\n", r.when, r.path.display()))
        .collect();
    std::fs::write(file, text)?;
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
        let file = dir.join("cfg/recent.txt");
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
