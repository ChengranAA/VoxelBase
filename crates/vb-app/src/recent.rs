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

/// Everything stored, folders not there right now (an unplugged disk)
/// included, minus what the long clock has run out on (board Idle 04 B).
fn load_all(file: &Path, now: u64) -> Vec<Recent> {
    crate::config::load(file, legacy)
        .unwrap_or_default()
        .into_iter()
        .filter(|r: &Recent| now.saturating_sub(r.when) <= crate::laid::KEPT_DAYS * crate::laid::DAY)
        .collect()
}

/// The list to show: missing paths hidden, at most [`MAX`].
pub fn load(file: &Path) -> Vec<Recent> {
    load_all(file, crate::now_secs())
        .into_iter()
        .filter(|r| r.path.exists())
        .take(MAX)
        .collect()
}

/// Keep [`MAX`] entries that are there; ones that are not wait for their
/// clock (R5).
fn bounded(list: Vec<Recent>) -> Vec<Recent> {
    let mut there = 0;
    list.into_iter()
        .filter(|r| {
            if !r.path.exists() {
                return true;
            }
            there += 1;
            there <= MAX
        })
        .collect()
}

/// Put `path` first (dropping an older entry for it) and save.
pub fn touch(file: &Path, path: &Path, now: u64) -> std::io::Result<Vec<Recent>> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut list = load_all(file, now);
    list.retain(|r| r.path != path);
    list.insert(0, Recent { path, when: now });
    let list = bounded(list);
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
            touch(&file, p, t + i as u64).unwrap();
        }
        let l = load(&file);
        assert_eq!(l.len(), MAX);
        assert_eq!(l[0].path, paths[11]);
        // Reopening moves to the front without duplicating.
        touch(&file, &paths[5], t + 99).unwrap();
        let l = load(&file);
        assert_eq!((l[0].path.clone(), l[0].when), (paths[5].clone(), t + 99));
        assert_eq!(l.iter().filter(|r| r.path == paths[5]).count(), 1);
        // Deleted folders disappear.
        std::fs::remove_dir_all(&paths[5]).unwrap();
        assert!(load(&file).iter().all(|r| r.path != paths[5]));
        touch(&file, &paths[1], t + 100).unwrap();
        std::fs::create_dir_all(&paths[5]).unwrap();
        assert!(load(&file).iter().any(|r| r.path == paths[5]));
        // Taken off by hand.
        remove(&file, &paths[5]).unwrap();
        assert!(load(&file).iter().all(|r| r.path != paths[5]));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cards_fade_with_the_clocks() {
        use crate::laid::DAY;
        assert_eq!(fade(0, 7 * DAY), 0);
        assert_eq!(fade(0, 31 * DAY), 1);
        assert_eq!(fade(0, 151 * DAY), 2);
        assert_eq!(days_left(0, 170 * DAY), 10);
        assert_eq!(days_left(0, 170 * DAY + 1), 10);
    }
}
