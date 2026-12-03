//! `proc.toml`: what was chosen for ffs_autoproc, and for which ffs (Toml).
//!
//! The top is for people: the ffs commit, the scope, the recipe, the options
//! that differ from it, per-subject changes and anything an imported command
//! had that ffs did not know. `[lock]` is for the machine: every default of
//! the option table it was written against, like `uv.lock`, so a changed
//! default in a newer ffs is seen instead of silently taken.
//!
//! It lives in the dataset's `code/voxelbase/`, with a copy beside the
//! results at each RUN (Toml ① A). The script is made from it by ffs and is
//! never edited here.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::schema::{Diff, Kind, MANAGED, Schema};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ffs {
    pub commit: String,
    pub date: String,
    /// The option table's fingerprint ([`Schema::fingerprint`]).
    pub schema: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scope {
    pub dataset: String,
    pub subjects: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipe {
    pub base: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcToml {
    pub ffs: Ffs,
    pub scope: Scope,
    pub recipe: Recipe,
    /// Options that differ from the recipe, by ffs's name.
    pub choices: BTreeMap<String, toml::Value>,
    /// Per subject (`sub-07`), on top of `choices`.
    pub subject: BTreeMap<String, BTreeMap<String, toml::Value>>,
    /// Sidecar fields the dataset lacks, given here instead (NotBids 03,
    /// ① A): per subject, per BIDS field. The dataset is not touched; at
    /// RUN they become the ffs options that carry them ([`FILLED`]).
    pub fill: BTreeMap<String, BTreeMap<String, Fill>>,
    /// Command-line words ffs did not know when imported, kept as they were
    /// and not passed on (Toml ⑤ A).
    pub unknown: Vec<String>,
    /// Every default of the table this was written against.
    pub lock: BTreeMap<String, toml::Value>,
}

/// A value given for a missing sidecar field, and when.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fill {
    pub value: toml::Value,
    /// The day it was given (who: the person at this computer).
    #[serde(default)]
    pub date: String,
}

/// The BIDS fields that can be given in proc.toml, and the ffs_autoproc
/// option that carries each to ffs.
pub const FILLED: [(&str, &str); 3] = [
    ("SliceTiming", "slicetiming"),
    ("PhaseEncodingDirection", "fmap_pe_dir"),
    ("TotalReadoutTime", "blip_opts"),
];

/// JSON (from ffs) to TOML. TOML has no null: None.
pub fn to_toml(v: &serde_json::Value) -> Option<toml::Value> {
    use serde_json::Value as J;
    Some(match v {
        J::Null => return None,
        J::Bool(b) => toml::Value::Boolean(*b),
        J::Number(n) => match n.as_i64() {
            Some(i) => toml::Value::Integer(i),
            None => toml::Value::Float(n.as_f64()?),
        },
        J::String(s) => toml::Value::String(s.clone()),
        J::Array(a) => toml::Value::Array(a.iter().filter_map(to_toml).collect()),
        J::Object(o) => {
            toml::Value::Table(o.iter().filter_map(|(k, v)| Some((k.clone(), to_toml(v)?))).collect())
        }
    })
}

/// TOML to JSON, to compare with ffs's defaults.
pub fn to_json(v: &toml::Value) -> serde_json::Value {
    serde_json::to_value(v).unwrap_or(serde_json::Value::Null)
}

/// How a value is written on a command line.
fn word(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => s.clone(),
        toml::Value::Integer(i) => i.to_string(),
        toml::Value::Float(f) => f.to_string(),
        toml::Value::Boolean(b) => b.to_string(),
        other => other.to_string(),
    }
}

/// Where the installed ffs stands against a proc.toml (Toml 04).
#[derive(Clone, Debug, PartialEq)]
pub enum Version {
    /// V0: the same commit. Nothing is said.
    Same,
    /// V1: another commit, nothing this file relies on changed.
    Differs,
    /// V2: defaults the file relied on changed: (name, then, now).
    Defaults(Vec<(String, serde_json::Value, serde_json::Value)>),
    /// V3: options the file sets are gone. RUN waits for a choice.
    Removed(Vec<String>),
}

impl ProcToml {
    /// A new file for `dataset` against `schema`.
    pub fn new(dataset: &Path, schema: &Schema, date: &str) -> ProcToml {
        let mut p = ProcToml {
            scope: Scope { dataset: dataset.display().to_string(), subjects: vec![] },
            recipe: Recipe { base: schema.ladder().into_iter().find(|r| r == "simple") },
            ..ProcToml::default()
        };
        p.relock(schema, date);
        p
    }

    /// Point the file at `schema` (its commit, fingerprint and defaults).
    pub fn relock(&mut self, schema: &Schema, date: &str) {
        self.ffs = Ffs {
            commit: schema.commit.clone().unwrap_or_default(),
            date: date.to_string(),
            schema: schema.fingerprint(),
        };
        self.lock = schema.defaults().iter().filter_map(|(k, v)| Some((k.clone(), to_toml(v)?))).collect();
    }

    /// `code/voxelbase/proc.toml` in `dataset`.
    pub fn path(dataset: &Path) -> PathBuf {
        dataset.join("code").join("voxelbase").join("proc.toml")
    }

    pub fn read(path: &Path) -> Result<ProcToml, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        toml::from_str(&text).map_err(|e| e.to_string())
    }

    /// The file's text, with a line on top saying what it is.
    pub fn text(&self) -> String {
        let body = toml::to_string(self).unwrap_or_default();
        format!("# ffs_autoproc settings written by VoxelBase. Edit freely; [lock] is ffs's defaults at [ffs].commit.\n\n{body}")
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, self.text())?;
        self.write_fill_files()?;
        std::fs::rename(tmp, path)
    }

    /// The value of `dest` for `subject` (its own, else the shared one).
    pub fn value(&self, subject: Option<&str>, dest: &str) -> Option<&toml::Value> {
        subject
            .and_then(|s| self.subject.get(s))
            .and_then(|m| m.get(dest))
            .or_else(|| self.choices.get(dest))
    }

    /// Set (Some) or clear (None) a shared option.
    pub fn set(&mut self, dest: &str, v: Option<toml::Value>) {
        match v {
            Some(v) => self.choices.insert(dest.to_string(), v),
            None => self.choices.remove(dest),
        };
    }

    /// The ffs_autoproc arguments for `subject` (scope, recipe, options).
    /// Options the table does not have are left out: [`ProcToml::version`]
    /// says Removed and RUN waits before it gets here.
    pub fn argv(&self, subject: &str, schema: &Schema) -> Vec<String> {
        let mut a = vec!["-bids_dir".to_string(), self.scope.dataset.clone(), "-subject".into(), subject.into()];
        if let Some(r) = &self.recipe.base {
            a.extend(["-recipe".to_string(), r.clone()]);
        }
        let mut merged = self.choices.clone();
        if let Some(own) = self.subject.get(subject) {
            merged.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        self.carry_fills(subject, schema, &mut merged);
        for o in schema.options() {
            let Some(v) = merged.get(&o.dest) else { continue };
            match o.kind {
                Kind::Flag => {
                    if v.as_bool() == Some(!o.store_false) {
                        a.push(o.flag().into());
                    }
                }
                Kind::Const => {
                    if v.as_bool() == Some(true) {
                        a.push(o.flag().into());
                    }
                }
                Kind::List => {
                    let items: Vec<String> = match v {
                        toml::Value::Array(xs) => xs.iter().map(word).collect(),
                        one => one_or_split(&word(one)),
                    };
                    if !items.is_empty() {
                        a.push(o.flag().into());
                        a.extend(items);
                    }
                }
                _ => {
                    a.push(o.flag().into());
                    a.push(word(v));
                }
            }
        }
        a
    }

    /// The values given for `subject`'s missing fields, as the options
    /// that carry them: slice timing as a file of offsets (written beside
    /// proc.toml), the fieldmaps' phase-encoding label as `-fmap_pe_dir`,
    /// the readout time added to ffs_blipflip's options. What the person
    /// set by hand for that option stays first.
    fn carry_fills(
        &self,
        subject: &str,
        schema: &Schema,
        merged: &mut BTreeMap<String, toml::Value>,
    ) {
        let Some(fills) = self.fill.get(subject) else {
            return;
        };
        for (field, f) in fills {
            let Some((_, dest)) = FILLED.iter().find(|(name, _)| *name == field.as_str()) else {
                continue;
            };
            let Some(o) = schema.get(dest) else { continue };
            match field.as_str() {
                "SliceTiming" => {
                    let file = Self::fill_file(Path::new(&self.scope.dataset), subject, field);
                    merged
                        .entry(dest.to_string())
                        .or_insert(toml::Value::String(file.display().to_string()));
                }
                "TotalReadoutTime" => {
                    let base = merged
                        .get(*dest)
                        .and_then(|v| v.as_str().map(str::to_string))
                        .or_else(|| o.default.as_str().map(str::to_string))
                        .unwrap_or_default();
                    let add = format!("-readout {}", word(&f.value));
                    let all = if base.trim().is_empty() {
                        add
                    } else {
                        format!("{} {add}", base.trim())
                    };
                    merged.insert(dest.to_string(), toml::Value::String(all));
                }
                _ => {
                    merged.entry(dest.to_string()).or_insert(f.value.clone());
                }
            }
        }
    }

    /// Where a filled field that ffs takes as a file is written.
    pub fn fill_file(dataset: &Path, subject: &str, field: &str) -> PathBuf {
        Self::path(dataset)
            .with_file_name("fill")
            .join(format!("{subject}_{field}.txt"))
    }

    /// Write the files the fills need (slice timing: one offset a line).
    pub fn write_fill_files(&self) -> std::io::Result<()> {
        let dataset = Path::new(&self.scope.dataset);
        for (sub, fills) in &self.fill {
            if let Some(f) = fills.get("SliceTiming") {
                let lines: Vec<String> = match &f.value {
                    toml::Value::Array(xs) => xs.iter().map(word).collect(),
                    one => one_or_split(&word(one)),
                };
                let path = Self::fill_file(dataset, sub, "SliceTiming");
                if let Some(d) = path.parent() {
                    std::fs::create_dir_all(d)?;
                }
                std::fs::write(path, lines.join("\n") + "\n")?;
            }
        }
        Ok(())
    }

    /// What `subject` has of its own, unlike everyone (its options and the
    /// fields given for it), as (name, value) for reading.
    pub fn own(&self, subject: &str) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .subject
            .get(subject)
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), word(v)))
            .collect();
        out.extend(
            self.fill
                .get(subject)
                .into_iter()
                .flatten()
                .map(|(k, f)| (k.clone(), word(&f.value))),
        );
        out
    }

    pub fn own_count(&self, subject: &str) -> usize {
        self.subject.get(subject).map_or(0, BTreeMap::len)
            + self.fill.get(subject).map_or(0, BTreeMap::len)
    }

    /// Drop one of `subject`'s own values (an option or a filled field).
    pub fn clear_own(&mut self, subject: &str, key: &str) {
        for m in [self.subject.get_mut(subject)].into_iter().flatten() {
            m.remove(key);
        }
        if let Some(m) = self.fill.get_mut(subject) {
            m.remove(key);
        }
        self.subject.retain(|_, m| !m.is_empty());
        self.fill.retain(|_, m| !m.is_empty());
    }

    /// Give `field` for each of `subjects` (NotBids 03).
    pub fn set_fill(&mut self, subjects: &[String], field: &str, value: toml::Value, date: &str) {
        for s in subjects {
            self.fill.entry(s.clone()).or_default().insert(
                field.to_string(),
                Fill {
                    value: value.clone(),
                    date: date.to_string(),
                },
            );
        }
    }

    /// The command a person would type for `subject` (Toml 01).
    pub fn command(&self, subject: &str, schema: &Schema) -> String {
        let mut words = vec!["ffs_autoproc".to_string()];
        words.extend(self.argv(subject, schema));
        super::cmdline::join(&words)
    }

    /// A file from what ffs's own parser read off a command line (`values`
    /// by name) and the words it did not know.
    pub fn from_parsed(
        values: &serde_json::Map<String, serde_json::Value>,
        unknown: &[String],
        schema: &Schema,
        date: &str,
    ) -> ProcToml {
        let mut p = ProcToml::default();
        p.relock(schema, date);
        for (k, v) in values {
            match k.as_str() {
                "bids_dir" => p.scope.dataset = v.as_str().unwrap_or_default().to_string(),
                "subject" => {
                    let s = v.as_str().unwrap_or_default();
                    let s = if s.starts_with("sub-") { s.to_string() } else { format!("sub-{s}") };
                    p.scope.subjects = vec![s];
                }
                "recipe" => p.recipe.base = v.as_str().map(str::to_string),
                k if MANAGED.contains(&k) => {}
                k => {
                    if let Some(t) = to_toml(v) {
                        p.choices.insert(k.to_string(), t);
                    }
                }
            }
        }
        p.unknown = unknown.to_vec();
        p
    }

    /// Where `schema` (the installed ffs) stands against this file.
    pub fn version(&self, schema: &Schema) -> Version {
        if schema.commit.as_deref() == Some(self.ffs.commit.as_str()) {
            return Version::Same;
        }
        let mut used: Vec<&String> = self.choices.keys().collect();
        used.extend(self.subject.values().flat_map(|m| m.keys()));
        let mut gone: Vec<String> = used.into_iter().filter(|k| schema.get(k).is_none()).cloned().collect();
        gone.sort();
        gone.dedup();
        if !gone.is_empty() {
            return Version::Removed(gone);
        }
        let lock: BTreeMap<String, serde_json::Value> =
            self.lock.iter().map(|(k, v)| (k.clone(), to_json(v))).collect();
        let d = Diff::between(&lock, schema);
        // Only defaults this file takes as they are matter.
        let changed: Vec<_> = d.defaults.into_iter().filter(|(k, _, _)| !self.choices.contains_key(k)).collect();
        if changed.is_empty() { Version::Differs } else { Version::Defaults(changed) }
    }

    /// Move the file to `schema` (Toml 05 "升级"): options that are gone are
    /// dropped, defaults in `keep` stay at their old value through
    /// `[choices]`, the rest follow the new defaults.
    pub fn upgrade(&mut self, schema: &Schema, keep: &[String], date: &str) {
        for k in keep {
            if let Some(old) = self.lock.get(k).cloned() {
                self.choices.insert(k.clone(), old);
            }
        }
        self.choices.retain(|k, _| schema.get(k).is_some());
        for m in self.subject.values_mut() {
            m.retain(|k, _| schema.get(k).is_some());
        }
        self.relock(schema, date);
    }
}

/// A list typed as one string: split on spaces and commas.
fn one_or_split(s: &str) -> Vec<String> {
    s.split([' ', ',']).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::super::schema::tests::sample;
    use super::*;
    use serde_json::json;

    #[test]
    fn a_new_file_round_trips_through_toml() {
        let s = sample();
        let mut p = ProcToml::new(Path::new("/data/ds"), &s, "2026-12-02");
        p.scope.subjects = vec!["sub-01".into()];
        p.set("want_nordic", Some(toml::Value::Boolean(true)));
        p.subject.entry("sub-07".into()).or_default().insert("fd_thresh".into(), toml::Value::Float(0.3));
        let text = p.text();
        assert!(text.contains("[lock]") && text.contains("want_nordic = true"));
        let back: ProcToml = toml::from_str(&text).unwrap();
        assert_eq!(back, p);
        assert_eq!(p.recipe.base.as_deref(), Some("simple"));
        assert_eq!(p.version(&s), Version::Same);
    }

    #[test]
    fn arguments_follow_the_table() {
        let s = sample();
        let mut p = ProcToml::new(Path::new("/data/ds"), &s, "d");
        p.set("want_nordic", Some(toml::Value::Boolean(true)));
        p.set("moco_opts", Some(toml::Value::String("-cost lpa".into())));
        p.set("session", Some(toml::Value::String("ses-1 ses-2".into())));
        p.subject.entry("sub-07".into()).or_default().insert("fd_thresh".into(), toml::Value::Float(0.3));
        assert_eq!(
            p.argv("sub-01", &s),
            ["-bids_dir", "/data/ds", "-subject", "sub-01", "-recipe", "simple", "-session", "ses-1", "ses-2",
             "-want_nordic", "-moco_opts", "-cost lpa"]
        );
        assert!(p.argv("sub-07", &s).ends_with(&["-fd_thresh".to_string(), "0.3".into(), "-moco_opts".into(), "-cost lpa".into()]));
        assert!(p.command("sub-01", &s).contains("-moco_opts '-cost lpa'"));
    }

    #[test]
    fn an_imported_command_keeps_what_ffs_did_not_know() {
        let s = sample();
        let values = json!({"bids_dir": "/d", "subject": "01", "recipe": "simple", "want_nordic": true,
                            "moco_opts": "-cost lpa"});
        let p = ProcToml::from_parsed(values.as_object().unwrap(), &["-blip_method".into(), "topup".into()], &s, "d");
        assert_eq!(p.scope.subjects, vec!["sub-01"]);
        assert_eq!(p.unknown, vec!["-blip_method", "topup"]);
        assert_eq!(p.choices.len(), 2);
    }

    #[test]
    fn versions_read_as_the_four_states() {
        let s = sample();
        let mut p = ProcToml::new(Path::new("/d"), &s, "d");
        let mut newer = s.clone();
        newer.commit = Some("9d07e55".into());
        assert_eq!(p.version(&newer), Version::Differs);
        newer.groups[2].options[2].default = json!(0.3);
        assert!(matches!(p.version(&newer), Version::Defaults(ref d) if d[0].0 == "fd_thresh"));
        p.set("fd_thresh", Some(toml::Value::Float(0.5)));
        assert_eq!(p.version(&newer), Version::Differs, "a value set by hand does not follow defaults");
        p.set("moco_ref", Some(toml::Value::String("mean".into())));
        assert_eq!(p.version(&newer), Version::Removed(vec!["moco_ref".into()]));
        p.upgrade(&newer, &[], "d2");
        assert_eq!(p.version(&newer), Version::Same);
        assert!(!p.choices.contains_key("moco_ref"));
    }
}
