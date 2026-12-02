//! Whether a folder is something ffs_autoproc can run on (NotBids).
//!
//! Five levels: L0 fits; L1 a folder inside a dataset was opened (the root
//! is found upward); L2 a BIDS dataset missing a few sidecar fields (what can
//! run runs, the rest is dimmed per subject); L3 looks like BIDS but lacks
//! what ffs needs (RUN waits); L4 not BIDS at all (DICOM, loose NIfTI).
//! Only what is certain is said here; ffs's own preflight has the last word.
//! The dataset is only read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Fits,
    Inside,
    Fields,
    Missing,
    NotBids,
}

/// A sidecar field ffs needs and some runs lack.
#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    /// The BIDS field (`SliceTiming`).
    pub field: &'static str,
    /// Subjects with at least one run lacking it.
    pub subjects: Vec<String>,
    /// The stage that needs it (`01`, `04`).
    pub stage: &'static str,
    /// The ffs option that can give it instead, when there is one.
    pub option: Option<&'static str>,
}

/// Something only the dataset itself can fix (L3).
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    /// Where (a path relative to the root, or "根目录" / "root").
    pub at: String,
    pub what_zh: String,
    pub what_en: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Subject {
    pub name: String,
    pub sessions: usize,
    pub runs: usize,
    pub fmaps: usize,
    /// From participants.tsv: column → value.
    pub info: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub level: Level,
    /// The dataset root (for L1, found upward from the opened folder).
    pub root: PathBuf,
    /// For L1: the subject the opened folder was in.
    pub opened_subject: Option<String>,
    pub subjects: Vec<Subject>,
    pub gaps: Vec<Gap>,
    pub problems: Vec<Problem>,
    /// For L4: the folder holds DICOM files.
    pub dicom: bool,
    /// For L4: files seen (to say what the folder is).
    pub files: usize,
}

fn is_nifti(name: &str) -> bool {
    name.ends_with(".nii") || name.ends_with(".nii.gz")
}

fn stem(name: &str) -> &str {
    name.strip_suffix(".nii.gz").or_else(|| name.strip_suffix(".nii")).unwrap_or(name)
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The dataset root at or above `dir`, with the subject folder passed on
/// the way (`sub-04` when `dir` is `ds/sub-04/func`).
pub fn find_root(dir: &Path) -> Option<(PathBuf, Option<String>)> {
    let mut sub = None;
    let mut d = Some(dir);
    while let Some(p) = d {
        if p.join("dataset_description.json").is_file() {
            return Some((p.to_path_buf(), sub));
        }
        let n = name_of(p);
        if n.starts_with("sub-") {
            sub = Some(n);
        }
        d = p.parent();
    }
    None
}

/// Merge a sidecar's fields in (BIDS inheritance: more specific wins, so
/// apply the general ones first).
fn read_json(path: &Path) -> BTreeMap<String, serde_json::Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&t).ok())
        .map(|m| m.into_iter().collect())
        .unwrap_or_default()
}

/// The fields a run's sidecars give it: top-level `task-X_bold.json`, the
/// subject's and the session's, then the run's own.
fn sidecar(root: &Path, file: &Path, task: Option<&str>, suffix: &str) -> BTreeMap<String, serde_json::Value> {
    let mut out = BTreeMap::new();
    let name = name_of(file);
    let own = file.with_file_name(format!("{}.json", stem(&name)));
    let mut layers = vec![];
    if let Some(t) = task {
        layers.push(root.join(format!("task-{t}_{suffix}.json")));
        let mut up = file.parent();
        let mut found = vec![];
        while let Some(d) = up {
            if d == root {
                break;
            }
            for p in entries(d) {
                let n = name_of(&p);
                if n.ends_with(&format!("task-{t}_{suffix}.json")) && p != own {
                    found.push(p);
                }
            }
            up = d.parent();
        }
        found.reverse();
        layers.extend(found);
    }
    layers.push(own);
    for l in layers {
        out.extend(read_json(&l));
    }
    out
}

fn entity<'a>(name: &'a str, key: &str) -> Option<&'a str> {
    name.split('_').find_map(|part| part.strip_prefix(key)?.strip_prefix('-'))
}

fn looks_dicom(dir: &Path, depth: usize, seen: &mut usize) -> bool {
    for p in entries(dir) {
        if *seen > 400 {
            return false;
        }
        if p.is_dir() {
            if depth > 0 && looks_dicom(&p, depth - 1, seen) {
                return true;
            }
            continue;
        }
        *seen += 1;
        let n = name_of(&p).to_ascii_lowercase();
        if n.ends_with(".dcm") || n.ends_with(".ima") {
            return true;
        }
        let mut head = [0u8; 132];
        if let Ok(mut f) = std::fs::File::open(&p) {
            use std::io::Read;
            if f.read_exact(&mut head).is_ok() && &head[128..132] == b"DICM" {
                return true;
            }
        }
    }
    false
}

fn count_files(dir: &Path, depth: usize) -> usize {
    entries(dir)
        .iter()
        .map(|p| if p.is_dir() { if depth > 0 { count_files(p, depth - 1) } else { 0 } } else { 1 })
        .sum()
}

fn participants(root: &Path) -> BTreeMap<String, BTreeMap<String, String>> {
    let Ok(text) = std::fs::read_to_string(root.join("participants.tsv")) else {
        return BTreeMap::new();
    };
    let mut lines = text.lines();
    let head: Vec<&str> = lines.next().unwrap_or("").split('\t').collect();
    lines
        .filter_map(|l| {
            let cells: Vec<&str> = l.split('\t').collect();
            let id = cells.first()?.trim().to_string();
            let info = head.iter().zip(&cells).skip(1).map(|(h, c)| (h.trim().to_string(), c.trim().to_string())).collect();
            Some((id, info))
        })
        .collect()
}

/// Look at `dir` (the folder opened on the left).
pub fn check(dir: &Path) -> Check {
    let mut c = Check {
        level: Level::Fits,
        root: dir.to_path_buf(),
        opened_subject: None,
        subjects: vec![],
        gaps: vec![],
        problems: vec![],
        dicom: false,
        files: 0,
    };
    let found = find_root(dir);
    if let Some((root, sub)) = &found {
        c.root = root.clone();
        if root != dir {
            c.level = Level::Inside;
            c.opened_subject = sub.clone();
        }
    }
    let root = c.root.clone();
    let subs: Vec<PathBuf> = entries(&root).into_iter().filter(|p| p.is_dir() && name_of(p).starts_with("sub-")).collect();
    if found.is_none() {
        if subs.is_empty() {
            c.level = Level::NotBids;
            let mut seen = 0;
            c.dicom = looks_dicom(dir, 3, &mut seen);
            c.files = count_files(dir, 3);
            return c;
        }
        c.problems.push(Problem {
            at: "/".into(),
            what_zh: "没有 dataset_description.json".into(), // i18n: data (paired with the English beside it)
            what_en: "no dataset_description.json".into(),
        });
    }
    let info = participants(&root);
    let mut gaps: BTreeMap<&'static str, (BTreeSet<String>, &'static str, Option<&'static str>)> = BTreeMap::new();
    for sp in subs {
        let sname = name_of(&sp);
        let mut s = Subject { name: sname.clone(), info: info.get(&sname).cloned().unwrap_or_default(), ..Subject::default() };
        let sessions: Vec<PathBuf> = entries(&sp).into_iter().filter(|p| p.is_dir() && name_of(p).starts_with("ses-")).collect();
        s.sessions = sessions.len();
        let homes = if sessions.is_empty() { vec![sp.clone()] } else { sessions };
        let mut bad_names = vec![];
        for h in &homes {
            for f in entries(&h.join("func")) {
                let n = name_of(&f);
                if !is_nifti(&n) || !stem(&n).ends_with("_bold") {
                    continue;
                }
                let Some(task) = entity(stem(&n), "task") else {
                    bad_names.push(n);
                    continue;
                };
                s.runs += 1;
                let side = sidecar(&root, &f, Some(task), "bold");
                // TR comes from the NIfTI header when the sidecar has none,
                // so only slice timing is a gap: without it ffs turns 01 off.
                if !side.contains_key("SliceTiming") {
                    gaps.entry("SliceTiming")
                        .or_insert((BTreeSet::new(), "01", Some("slicetiming")))
                        .0
                        .insert(sname.clone());
                }
            }
            for f in entries(&h.join("fmap")) {
                let n = name_of(&f);
                if !is_nifti(&n) || !stem(&n).ends_with("_epi") {
                    continue;
                }
                s.fmaps += 1;
                let side = sidecar(&root, &f, None, "epi");
                for (field, option) in [("PhaseEncodingDirection", Some("fmap_pe_dir")), ("TotalReadoutTime", None)] {
                    if !side.contains_key(field) {
                        gaps.entry(field).or_insert((BTreeSet::new(), "04", option)).0.insert(sname.clone());
                    }
                }
            }
        }
        let rel = sp.strip_prefix(&root).unwrap_or(&sp).display().to_string();
        if !bad_names.is_empty() {
            c.problems.push(Problem {
                at: format!("{rel}/func"),
                what_zh: format!("{} 个文件名不合规 · 如 {}（缺 task-）", bad_names.len(), bad_names[0]), // i18n: data (paired with the English beside it)
                what_en: format!("{} file names off · e.g. {} (no task-)", bad_names.len(), bad_names[0]),
            });
        }
        // A subject with no functional runs (anatomy only) is valid BIDS:
        // it is listed and cannot be chosen, it is not a problem.
        c.subjects.push(s);
    }
    c.gaps = gaps
        .into_iter()
        .map(|(field, (subjects, stage, option))| Gap { field, subjects: subjects.into_iter().collect(), stage, option })
        .collect();
    if !c.problems.is_empty() {
        c.level = Level::Missing;
    } else if !c.gaps.is_empty() && c.level == Level::Fits {
        c.level = Level::Fields;
    }
    c
}

impl Check {
    /// Subjects RUN can take: with functional runs, nothing wrong in them,
    /// and a dataset root.
    pub fn runnable(&self, subject: &str) -> bool {
        self.subjects.iter().any(|s| s.name == subject && s.runs > 0)
            && !self.problems.iter().any(|p| p.at.split('/').any(|seg| seg == subject))
            && !self.problems.iter().any(|p| p.at == "/")
    }

    /// The stages dimmed for `subject` by missing fields.
    pub fn dimmed(&self, subject: &str) -> Vec<&'static str> {
        let mut v: Vec<&'static str> =
            self.gaps.iter().filter(|g| g.subjects.iter().any(|s| s == subject)).map(|g| g.stage).collect();
        v.dedup();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vb-bids-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn the_five_levels() {
        let ds = tmp("levels");
        touch(&ds.join("dataset_description.json"), "{}");
        touch(&ds.join("task-loc_bold.json"), r#"{"RepetitionTime": 2.0, "SliceTiming": [0, 1]}"#);
        touch(&ds.join("participants.tsv"), "participant_id\tgroup\nsub-01\tcontrol\n");
        touch(&ds.join("sub-01/func/sub-01_task-loc_run-1_bold.nii.gz"), "");
        let c = check(&ds);
        assert_eq!(c.level, Level::Fits);
        assert_eq!(c.subjects[0].runs, 1);
        assert_eq!(c.subjects[0].info["group"], "control");

        let c = check(&ds.join("sub-01/func"));
        assert_eq!((c.level, c.opened_subject.as_deref()), (Level::Inside, Some("sub-01")));
        assert_eq!(c.root, ds);

        touch(&ds.join("sub-02/fmap/sub-02_dir-AP_epi.nii.gz"), "");
        touch(&ds.join("sub-02/fmap/sub-02_dir-AP_epi.json"), r#"{"PhaseEncodingDirection": "j-"}"#);
        touch(&ds.join("sub-02/func/sub-02_task-loc_bold.nii.gz"), "");
        touch(&ds.join("sub-02/func/sub-02_task-loc_bold.json"), r#"{"SliceTiming": null}"#);
        let c = check(&ds);
        assert_eq!(c.level, Level::Fields);
        assert_eq!(c.gaps.len(), 1);
        assert_eq!((c.gaps[0].field, c.gaps[0].stage), ("TotalReadoutTime", "04"));
        assert_eq!(c.dimmed("sub-02"), vec!["04"]);
        assert!(c.runnable("sub-02"));

        touch(&ds.join("sub-01/func/sub-01_rest.nii.gz"), "");
        assert_eq!(check(&ds).level, Level::Fields, "a non-bold file is not ours to judge");
        touch(&ds.join("sub-03/anat/sub-03_T1w.nii.gz"), "");
        touch(&ds.join("sub-01/func/sub-01_run-2_bold.nii.gz"), "");
        let c = check(&ds);
        assert_eq!(c.level, Level::Missing);
        assert!(!c.problems.iter().any(|p| p.at == "sub-03"), "anatomy only is not a problem");
        assert!(!c.runnable("sub-03") && !c.runnable("sub-01") && c.runnable("sub-02"));

        let dcm = tmp("dicom");
        let mut bytes = vec![0u8; 128];
        bytes.extend_from_slice(b"DICM");
        std::fs::create_dir_all(dcm.join("s1")).unwrap();
        std::fs::write(dcm.join("s1/IM0001"), bytes).unwrap();
        let c = check(&dcm);
        assert_eq!(c.level, Level::NotBids);
        assert!(c.dicom);
        let _ = std::fs::remove_dir_all(ds);
        let _ = std::fs::remove_dir_all(dcm);
    }
}
