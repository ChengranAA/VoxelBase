//! The settings directory and its JSON files.
//!
//! `$VOXELBASE_CONFIG`, `$XDG_CONFIG_HOME/voxelbase` or
//! `~/.config/voxelbase` holds one JSON file per setting: `interface.json`
//! (language, motion), `quick-menu.json`, `pins.json`, `recent.json` and
//! `laid.json`. A file from before JSON (`<name>.txt` beside it) is read
//! once when the JSON one is missing, written out as JSON and left as it
//! was.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// The settings directory.
pub fn dir() -> PathBuf {
    std::env::var_os("VOXELBASE_CONFIG")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(|p| PathBuf::from(p).join("voxelbase")))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/voxelbase")))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Whether `$VOXELBASE_CONFIG` picked the settings directory.
pub fn overridden() -> bool {
    std::env::var_os("VOXELBASE_CONFIG").is_some()
}

/// `name` in the settings directory.
pub fn path(name: &str) -> PathBuf {
    dir().join(name)
}

/// Read `file`; when it is missing, its `.txt` predecessor through
/// `legacy` (then written out as JSON). Missing or unreadable: None.
pub fn load<T: Serialize + DeserializeOwned>(
    file: &Path,
    legacy: impl FnOnce(&str) -> T,
) -> Option<T> {
    match std::fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).ok(),
        Err(_) => {
            let text = std::fs::read_to_string(file.with_extension("txt")).ok()?;
            let v = legacy(&text);
            let _ = save(file, &v);
            Some(v)
        }
    }
}

/// Write `v` to `file` as indented JSON, through a temporary file so a
/// crash never leaves half a file.
pub fn save<T: Serialize + ?Sized>(file: &Path, v: &T) -> std::io::Result<()> {
    if let Some(d) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    let mut text = serde_json::to_string_pretty(v).map_err(std::io::Error::other)?;
    text.push('\n');
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_first_then_the_old_text_once() {
        let dir = std::env::temp_dir().join(format!("vb-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("x.json");
        assert_eq!(load::<Vec<String>>(&file, |_| vec![]), None);
        std::fs::write(dir.join("x.txt"), "a\nb\n").unwrap();
        let parse = |t: &str| t.lines().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(load(&file, parse), Some(vec!["a".into(), "b".into()]));
        assert!(file.exists(), "converted");
        save(&file, &vec!["c".to_string()]).unwrap();
        assert_eq!(load(&file, parse), Some(vec!["c".into()]), "the JSON wins");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
