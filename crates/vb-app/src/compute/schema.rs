//! ffs_autoproc's option table, read from the installed ffs (Latest 01).
//!
//! The interface is drawn from this table, not from a list kept in
//! VoxelBase. Options VoxelBase knows ([`CURATED`]) get our own words in
//! both languages; every other option is drawn from its kind with ffs's own
//! name and help; the per-stage `-<stage>_opts` strings are passed as typed.
//! A snapshot per commit is kept, so an old proc.toml is shown with the
//! table it was written against (Latest ⑥ A).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{env, worker};

/// How an option is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// On or off (`store_true` / `store_false`).
    Flag,
    /// Set or not to a fixed value (`store_const`).
    Const,
    /// One of a few words.
    Choice,
    /// Several values.
    List,
    Int,
    Float,
    Text,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Opt {
    pub dest: String,
    pub flags: Vec<String>,
    pub kind: Kind,
    #[serde(default)]
    pub store_false: bool,
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default)]
    pub default: serde_json::Value,
    #[serde(default)]
    pub help: String,
    #[serde(default)]
    pub required: bool,
}

impl Opt {
    /// The flag written on a command line (the first spelling).
    pub fn flag(&self) -> &str {
        self.flags.first().map_or("", String::as_str)
    }

    /// A raw per-stage string (`-moco_opts`): passed as typed (T3).
    pub fn raw(&self) -> bool {
        self.dest.ends_with("_opts")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub title: String,
    pub options: Vec<Opt>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Schema {
    /// Full commit hash ffs was installed from.
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    pub groups: Vec<Group>,
    #[serde(default)]
    pub recipes: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub stage_opt_keys: Vec<String>,
}

/// Options VoxelBase sets itself from the PROC page (scope, where the script
/// goes, running): never drawn as options.
pub const MANAGED: &[&str] = &["bids_dir", "subject", "out", "work_dir", "exec", "recipe", "help"];

/// The recipe ladder, lightest first (Autoproc 02). Only names the
/// installed ffs has are shown.
pub const LADDER: &[&str] = &["bare_bones", "simple", "simple_nonlin", "complete", "extreme"];

/// Options with our own words (T1). Bound by name: a name the installed ffs
/// no longer has falls back to being drawn from its kind (Latest ⑤ A).
pub const CURATED: &[(&str, &str, &str)] = &[
    ("session", "限定 session", "Sessions"), // i18n: pair
    ("task", "限定任务", "Tasks"), // i18n: pair
    ("want_nordic", "NORDIC 去噪", "NORDIC denoising"), // i18n: pair
    ("slicetiming_method", "层时校正方法", "Slice-timing method"), // i18n: pair
    ("slicetiming", "层时文件", "Slice-timing file"), // i18n: pair
    ("TR", "TR（秒）", "TR (s)"), // i18n: pair
    ("fmap_ref", "参考场图", "Reference fieldmap"), // i18n: pair
    ("fmap_pe_dir", "场图相位编码方向", "Fieldmap phase-encoding direction"), // i18n: pair
    ("device", "计算设备", "Compute device"), // i18n: pair
];

/// Our words for a curated option, when `dest` is one.
pub fn curated(dest: &str) -> Option<(&'static str, &'static str)> {
    CURATED.iter().find(|c| c.0 == dest).map(|c| (c.1, c.2))
}

impl Schema {
    /// Every option, in ffs's order.
    pub fn options(&self) -> impl Iterator<Item = &Opt> {
        self.groups.iter().flat_map(|g| g.options.iter())
    }

    pub fn get(&self, dest: &str) -> Option<&Opt> {
        self.options().find(|o| o.dest == dest)
    }

    /// The recipe names in ladder order (unknown ones after).
    pub fn ladder(&self) -> Vec<String> {
        let mut out: Vec<String> = LADDER
            .iter()
            .filter(|r| self.recipes.contains_key(**r))
            .map(|r| r.to_string())
            .collect();
        for r in self.recipes.keys() {
            if !out.contains(r) && r != "simple_linear" {
                out.push(r.clone());
            }
        }
        out
    }

    /// The option table's fingerprint: option names, kinds, choices and
    /// defaults. Two commits with the same fingerprint are the same to us
    /// (Toml ③ A).
    pub fn fingerprint(&self) -> String {
        let mut lines: Vec<String> = self
            .options()
            .map(|o| format!("{}|{:?}|{}|{}", o.dest, o.kind, o.choices.join(","), o.default))
            .collect();
        lines.sort();
        let mut h = Sha256::new();
        for l in &lines {
            h.update(l.as_bytes());
            h.update(b"\n");
        }
        h.finalize().iter().take(4).map(|b| format!("{b:02x}")).collect()
    }

    /// Every option's default that is set, for proc.toml's `[lock]` (TOML
    /// has no null: an unset default is left out).
    pub fn defaults(&self) -> BTreeMap<String, serde_json::Value> {
        self.options()
            .filter(|o| !MANAGED.contains(&o.dest.as_str()) && !o.default.is_null())
            .map(|o| (o.dest.clone(), o.default.clone()))
            .collect()
    }

    /// Where the snapshot of `commit` is kept.
    fn snapshot(commit: &str) -> std::path::PathBuf {
        env::root().join("schemas").join(format!("{commit}.json"))
    }

    /// The table of `commit`: the snapshot, or read from its environment
    /// (about ten seconds the first time) and kept.
    pub fn load(commit: &str) -> Result<Schema, String> {
        if let Ok(text) = std::fs::read_to_string(Self::snapshot(commit))
            && let Ok(s) = serde_json::from_str(&text)
        {
            return Ok(s);
        }
        let v = worker::call(commit, "schema", None)?;
        let s: Schema = serde_json::from_value(v).map_err(|e| e.to_string())?;
        let path = Self::snapshot(commit);
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new(".")));
        let _ = std::fs::write(&path, serde_json::to_string(&s).unwrap_or_default());
        Ok(s)
    }

    /// The snapshot of `commit` if one was kept; never starts Python.
    pub fn cached(commit: &str) -> Option<Schema> {
        let text = std::fs::read_to_string(Self::snapshot(commit)).ok()?;
        serde_json::from_str(&text).ok()
    }
}

/// How the installed ffs differs from what an interface or a proc.toml knew.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diff {
    /// In `new` only.
    pub added: Vec<String>,
    /// In `old` only.
    pub removed: Vec<String>,
    /// In both, with another default: (name, old, new).
    pub defaults: Vec<(String, serde_json::Value, serde_json::Value)>,
}

impl Diff {
    pub fn between(old: &BTreeMap<String, serde_json::Value>, new: &Schema) -> Diff {
        let now = new.defaults();
        let mut d = Diff::default();
        for (k, v) in &now {
            match old.get(k) {
                None => d.added.push(k.clone()),
                Some(o) if o != v => d.defaults.push((k.clone(), o.clone(), v.clone())),
                _ => {}
            }
        }
        d.removed = old.keys().filter(|k| !now.contains_key(*k)).cloned().collect();
        d
    }

    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.defaults.is_empty()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn sample() -> Schema {
        serde_json::from_value(json!({
            "commit": "84518c8f25575718cbb864d513272af984e201db",
            "groups": [
                {"title": "inputs & scope", "options": [
                    {"dest": "bids_dir", "flags": ["-bids_dir"], "kind": "text", "required": true},
                    {"dest": "subject", "flags": ["-subject"], "kind": "text"},
                    {"dest": "session", "flags": ["-session"], "kind": "list"}
                ]},
                {"title": "recipe", "options": [
                    {"dest": "recipe", "flags": ["-recipe"], "kind": "choice", "choices": ["simple", "complete"]}
                ]},
                {"title": "slice timing & motion", "options": [
                    {"dest": "want_nordic", "flags": ["-want_nordic"], "kind": "flag", "default": false},
                    {"dest": "slicetiming_method", "flags": ["-slicetiming_method"], "kind": "choice",
                     "choices": ["integrate", "3d"], "default": "integrate"},
                    {"dest": "fd_thresh", "flags": ["-fd_thresh"], "kind": "float", "default": 0.5},
                    {"dest": "moco_opts", "flags": ["-moco_opts", "-moco-opts"], "kind": "text"}
                ]}
            ],
            "recipes": {"simple": {"distortion": true}, "complete": {}, "simple_linear": {}, "bare_bones": {}},
            "stage_opt_keys": ["moco"]
        }))
        .unwrap()
    }

    #[test]
    fn the_table_reads_and_orders() {
        let s = sample();
        assert_eq!(s.options().count(), 8);
        assert_eq!(s.get("moco_opts").unwrap().flag(), "-moco_opts");
        assert!(s.get("moco_opts").unwrap().raw());
        assert_eq!(s.ladder(), vec!["bare_bones", "simple", "complete"]);
        assert!(curated("want_nordic").is_some()); // i18n: pair
        assert!(curated("fd_thresh").is_none());
    }

    #[test]
    fn the_fingerprint_follows_defaults_not_order() {
        let a = sample();
        let mut b = sample();
        b.groups.reverse();
        assert_eq!(a.fingerprint(), b.fingerprint());
        b.groups[0].options[2].default = json!(0.3);
        assert_ne!(a.fingerprint(), b.fingerprint());
    }

    #[test]
    fn a_diff_names_new_gone_and_changed() {
        let s = sample();
        let mut old = s.defaults();
        old.remove("fd_thresh");
        old.insert("moco_ref".into(), json!("sbref"));
        old.insert("slicetiming_method".into(), json!("3d")); // i18n: pair
        let d = Diff::between(&old, &s);
        assert_eq!(d.added, vec!["fd_thresh"]);
        assert_eq!(d.removed, vec!["moco_ref"]);
        assert_eq!(d.defaults.len(), 1);
        assert!(!old.contains_key("bids_dir") && !s.defaults().contains_key("recipe"));
    }
}
