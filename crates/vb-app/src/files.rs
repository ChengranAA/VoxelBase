//! The workspace behind the file navigator: every image in a folder, the
//! segmentations that belong to each one, and where edits are saved.
//!
//! Two layouts:
//!
//! * **BIDS** (a `dataset_description.json` at the root): images are
//!   grouped subject → session → datatype, file names are parsed into
//!   entities (`sub-01_ses-1_inv-2_MP2RAGE` → sub, ses, inv + suffix), and
//!   segmentations come from `derivatives/*/` by matching entities. Edits
//!   are saved as a BIDS derivative:
//!   `derivatives/voxelbase/sub-01/ses-1/anat/sub-01_ses-1_desc-voxelbase_dseg.nii.gz`.
//! * **Folder**: any directory tree; images are grouped by folder and a
//!   segmentation belongs to the images of its own folder whose name it
//!   extends (`T1w.nii.gz` ← `T1w_dseg.nii.gz`), or to the only image there.
//!   Edits are saved next to the image as `<image>_voxelbase_dseg.nii.gz`.
//!
//! Scanning only reads directory entries (and NIfTI headers lazily, never
//! here), so it is fast on large datasets.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::dicom;
use vb_core::nifti::file_stem;

/// Supported image file for drop routing.
pub fn is_image_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| file_stem(&name.to_string_lossy()).is_some())
        || dicom::looks_like_dicom(path)
}

/// Name of our BIDS derivative pipeline and of the `desc-` of saved edits.
pub const PIPELINE: &str = "voxelbase";

/// Where a dataset came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// BIDS dataset with its `Name` from `dataset_description.json`.
    Bids {
        name: String,
    },
    Folder,
    Dicom,
}

/// A NIfTI file name split into BIDS entities and suffix.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Name {
    /// Key-value entities in file order (`sub`, `ses`, `acq`, `inv`, …).
    pub entities: Vec<(String, String)>,
    /// The last `_`-separated part (`T1w`, `MP2RAGE`, `dseg`), if it has no
    /// `-`.
    pub suffix: Option<String>,
    /// File name without its NIfTI extension.
    pub stem: String,
}

impl Name {
    pub fn parse(file_name: &str) -> Option<Name> {
        let stem = file_stem(file_name)?;
        let mut name = Name {
            stem: stem.to_string(),
            ..Default::default()
        };
        let parts: Vec<&str> = stem.split('_').collect();
        for (i, p) in parts.iter().enumerate() {
            match p.split_once('-') {
                Some((k, v)) if !k.is_empty() && !v.is_empty() => {
                    name.entities.push((k.to_string(), v.to_string()))
                }
                _ if i == parts.len() - 1 && !p.is_empty() => name.suffix = Some(p.to_string()),
                _ => {}
            }
        }
        Some(name)
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entities
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Entities other than subject and session, as shown on a file row
    /// (`inv-2`, `acq-highres`).
    pub fn detail(&self) -> Vec<String> {
        self.entities
            .iter()
            .filter(|(k, _)| k != "sub" && k != "ses")
            .map(|(k, v)| format!("{k}-{v}"))
            .collect()
    }
}

/// Suffixes and name parts that mark a segmentation rather than an image.
const SEG_SUFFIXES: [&str; 8] = [
    "dseg", "probseg", "mask", "seg", "labels", "label", "rim", "edited",
];

/// Whether a file is a segmentation (by BIDS suffix, `label-` entity or a
/// conventional name part).
pub fn is_segmentation(name: &Name) -> bool {
    let lower = name.stem.to_ascii_lowercase();
    name.suffix
        .as_deref()
        .is_some_and(|s| SEG_SUFFIXES.contains(&s.to_ascii_lowercase().as_str()))
        || name.get("label").is_some()
        || lower
            .split(['_', '-', '.'])
            .any(|p| SEG_SUFFIXES.contains(&p) || p == "aseg" || p == "aparc")
}

/// A segmentation that can be opened with an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segmentation {
    pub path: PathBuf,
    /// Short name for the row: pipeline / file stem.
    pub label: String,
    /// Written by VoxelBase (our derivative or `_voxelbase_dseg`).
    pub ours: bool,
    /// How specifically it names its image: shared entities, plus one if
    /// it sits in the same datatype folder (more = better match).
    pub score: u32,
}

/// One image in the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    /// Path relative to the workspace root.
    pub rel: PathBuf,
    pub name: Name,
    /// BIDS subject / session (without prefixes); empty outside BIDS.
    pub subject: String,
    pub session: String,
    /// BIDS datatype folder (`anat`, `func`, …) or, for folders, the
    /// relative directory.
    pub group: String,
    pub bytes: u64,
    pub dicom: Option<dicom::Series>,
    /// Candidate segmentations, ours first.
    pub segmentations: Vec<Segmentation>,
}

impl Entry {
    /// Our saved edits for this image, if any.
    pub fn edited(&self) -> Option<&Segmentation> {
        self.segmentations.iter().find(|s| s.ours)
    }

    /// What opening the image loads by default: our edits, else the first
    /// segmentation found.
    pub fn default_segmentation(&self) -> Option<&Segmentation> {
        self.edited().or(self.segmentations.first())
    }

    /// Title for the row: suffix plus the distinguishing entities
    /// (`MP2RAGE · inv-2`), or the stem outside BIDS.
    pub fn title(&self) -> String {
        match &self.name.suffix {
            Some(s) if !self.subject.is_empty() => {
                let d = self.name.detail();
                if d.is_empty() {
                    s.clone()
                } else {
                    format!("{s} · {}", d.join(" "))
                }
            }
            _ => self.name.stem.clone(),
        }
    }
}

/// A folder of images.
#[derive(Debug, Clone)]
pub struct Workspace {
    pub root: PathBuf,
    pub kind: Kind,
    /// Images, sorted by subject, session, group and name.
    pub images: Vec<Entry>,
}

/// Directories never descended into.
fn skip_dir(name: &str) -> bool {
    name.starts_with('.') || name == "sourcedata" || name.ends_with(".zarr") || name == "code"
}

/// Directory entries visited at most per scan (a file opened from a huge
/// folder such as a home directory must not stall).
const MAX_ENTRIES: usize = 50_000;

fn walk(
    dir: &Path,
    depth: usize,
    out: &mut Vec<(PathBuf, u64)>,
    budget: &mut usize,
    accepts: impl Fn(&Path) -> bool + Copy,
) {
    if depth > 8 || *budget == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<_> = rd.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for e in items {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path();
        // Follow symlinks to files and directories (datalad / git-annex).
        let (is_dir, is_file) = if ft.is_symlink() {
            let m = std::fs::metadata(&path);
            (
                m.as_ref().is_ok_and(|m| m.is_dir()),
                m.as_ref().is_ok_and(|m| m.is_file()),
            )
        } else {
            (ft.is_dir(), ft.is_file())
        };
        if is_dir {
            if !skip_dir(&name) {
                walk(&path, depth + 1, out, budget, accepts);
            }
        } else if is_file && accepts(&path) {
            let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
            out.push((path, bytes));
        }
    }
}

/// The BIDS dataset containing `path` (walking up), if any. A derivative
/// dataset counts only if no raw dataset encloses it.
pub fn find_bids_root(path: &Path) -> Option<PathBuf> {
    let start = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()?.to_path_buf()
    };
    let mut best = None;
    for dir in start.ancestors() {
        if dir.join("dataset_description.json").is_file() {
            best = Some(dir.to_path_buf());
        }
    }
    best
}

/// Where a file should be browsed from: its BIDS root, else its folder.
pub fn workspace_root(path: &Path) -> PathBuf {
    find_bids_root(path).unwrap_or_else(|| {
        if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."))
        }
    })
}

fn dataset_name(root: &Path) -> String {
    let fallback = root.file_name().map_or_else(
        || "dataset".to_string(),
        |n| n.to_string_lossy().to_string(),
    );
    let Ok(text) = std::fs::read_to_string(root.join("dataset_description.json")) else {
        return fallback;
    };
    // `"Name": "..."` without a JSON dependency.
    text.split("\"Name\"")
        .nth(1)
        .and_then(|rest| rest.split_once(':'))
        .and_then(|(_, v)| v.trim_start().strip_prefix('"'))
        .and_then(|v| v.split_once('"'))
        .map(|(n, _)| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or(fallback)
}

impl Workspace {
    pub fn scan(root: &Path) -> Workspace {
        let root = root.to_path_buf();
        let bids = root.join("dataset_description.json").is_file();
        let kind = if bids {
            Kind::Bids {
                name: dataset_name(&root),
            }
        } else {
            Kind::Folder
        };
        let mut files = Vec::new();
        walk(&root, 0, &mut files, &mut MAX_ENTRIES.clone(), |path| {
            path.file_name()
                .is_some_and(|name| file_stem(&name.to_string_lossy()).is_some())
        });
        let mut images = Vec::new();
        let mut segs: Vec<(PathBuf, Name, String, bool)> = Vec::new();
        for (path, bytes) in files {
            let rel = path.strip_prefix(&root).unwrap_or(&path).to_path_buf();
            let file = path.file_name().unwrap().to_string_lossy().to_string();
            let Some(name) = Name::parse(&file) else {
                continue;
            };
            let first = rel
                .components()
                .next()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .unwrap_or_default();
            let derivative = bids && first == "derivatives";
            if derivative || is_segmentation(&name) {
                // derivatives/<pipeline>/… names the pipeline.
                let pipeline = if derivative {
                    rel.components()
                        .nth(1)
                        .map(|c| c.as_os_str().to_string_lossy().to_string())
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let ours = pipeline == PIPELINE
                    || name.get("desc") == Some(PIPELINE)
                    || name.stem.ends_with(&format!("_{PIPELINE}_dseg"));
                // Derivative images that are not segmentations (e.g.
                // preprocessed T1w) are not listed: raw data is the work.
                if derivative && !is_segmentation(&name) {
                    continue;
                }
                segs.push((path, name, pipeline, ours));
                continue;
            }
            let (subject, session, group) = if bids {
                let dt = rel
                    .parent()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                (
                    name.get("sub").unwrap_or("").to_string(),
                    name.get("ses").unwrap_or("").to_string(),
                    dt,
                )
            } else {
                let dir = rel
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                (String::new(), String::new(), dir)
            };
            images.push(Entry {
                path,
                rel,
                name,
                subject,
                session,
                group,
                bytes,
                dicom: None,
                segmentations: Vec::new(),
            });
        }
        // Pair segmentations with images.
        for (path, name, pipeline, ours) in segs {
            let label = if pipeline.is_empty() {
                name.stem.clone()
            } else {
                format!("{pipeline} / {}", name.stem)
            };
            let seg = Segmentation {
                path: path.clone(),
                label,
                ours,
                score: 0,
            };
            let folder = path
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let entities = name
                .entities
                .iter()
                .filter(|(k, _)| {
                    !["desc", "label", "space", "res", "den", "atlas"].contains(&k.as_str())
                })
                .count() as u32;
            let owners: Vec<usize> = if bids && name.get("sub").is_some() {
                bids_owners(&images, &name)
            } else {
                folder_owners(&images, &path, &name)
            };
            for i in owners {
                let score = entities + (images[i].group == folder) as u32;
                images[i].segmentations.push(Segmentation {
                    score,
                    ..seg.clone()
                });
            }
        }
        for e in &mut images {
            e.segmentations.sort_by(|a, b| {
                b.ours
                    .cmp(&a.ours)
                    .then(b.score.cmp(&a.score))
                    .then(a.path.cmp(&b.path))
            });
        }
        images.sort_by(|a, b| {
            (&a.subject, &a.session, &a.group, &a.name.stem).cmp(&(
                &b.subject,
                &b.session,
                &b.group,
                &b.name.stem,
            ))
        });
        Workspace { root, kind, images }
    }

    pub fn scan_dicom(root: &Path) -> Self {
        let mut files = Vec::new();
        walk(
            root,
            0,
            &mut files,
            &mut MAX_ENTRIES.clone(),
            dicom::looks_like_dicom,
        );
        let mut images: Vec<_> = dicom::group_files(files)
            .into_iter()
            .map(|series| {
                let path = series.files[0].clone();
                let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
                let group = rel
                    .parent()
                    .map_or_else(String::new, |p| p.display().to_string());
                let saved = series.save_path();
                let segmentations = saved
                    .is_file()
                    .then(|| Segmentation {
                        path: saved,
                        label: "voxelbase".into(),
                        ours: true,
                        score: 0,
                    })
                    .into_iter()
                    .collect();
                Entry {
                    path,
                    rel,
                    name: Name {
                        stem: series.title.clone(),
                        ..Name::default()
                    },
                    subject: String::new(),
                    session: String::new(),
                    group,
                    bytes: series.bytes,
                    dicom: Some(series),
                    segmentations,
                }
            })
            .collect();
        images.sort_by(|a, b| {
            (&a.group, &a.name.stem, &a.rel).cmp(&(&b.group, &b.name.stem, &b.rel))
        });
        Self {
            root: root.to_path_buf(),
            kind: Kind::Dicom,
            images,
        }
    }

    pub fn scan_folder(root: &Path) -> Self {
        let mut workspace = Self::scan(root);
        if workspace.is_bids() && !workspace.images.is_empty() {
            return workspace;
        }
        let dicom = Self::scan_dicom(root);
        if dicom.images.is_empty() {
            return workspace;
        }
        if workspace.images.is_empty() {
            return dicom;
        }
        workspace.images.extend(dicom.images);
        workspace.images.sort_by(|a, b| {
            (&a.group, &a.name.stem, &a.rel).cmp(&(&b.group, &b.name.stem, &b.rel))
        });
        workspace
    }

    /// Resolve an input opened from outside the file navigator.
    pub fn for_input(path: &Path) -> Result<(Self, PathBuf), String> {
        if !path.exists() {
            return Err(format!("{}: file or folder does not exist", path.display()));
        }
        let directory = path.is_dir();
        let dicom = !directory
            && path
                .file_name()
                .is_none_or(|name| file_stem(&name.to_string_lossy()).is_none())
            && dicom::looks_like_dicom(path);
        let ws = if dicom {
            Self::scan_dicom(
                path.parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new(".")),
            )
        } else if directory {
            Self::scan_folder(&workspace_root(path))
        } else {
            Self::scan(&workspace_root(path))
        };
        let entry = if directory {
            ws.images
                .iter()
                .find(|e| e.edited().is_none())
                .or(ws.images.first())
        } else {
            ws.find(path).map(|index| &ws.images[index])
        };
        let target = match entry {
            Some(entry) => entry.path.clone(),
            None if directory => {
                return Err(crate::i18n::tr(
                    "这个文件夹里没有 NIfTI 图像或 DICOM 序列。",
                    "This folder contains no NIfTI images or DICOM series.",
                )
                .to_owned());
            }
            None if dicom => {
                return Err(crate::i18n::tr(
                    "这个文件不能作为 DICOM 图像读取。",
                    "This file could not be read as a DICOM image.",
                )
                .to_owned());
            }
            None => path.to_path_buf(),
        };
        Ok((ws, target))
    }

    pub fn rescan(&self) -> Self {
        match self.kind {
            Kind::Dicom => Self::scan_dicom(&self.root),
            Kind::Folder if self.images.iter().any(|entry| entry.dicom.is_some()) => {
                Self::scan_folder(&self.root)
            }
            _ => Self::scan(&self.root),
        }
    }

    /// Refresh the saved label entry without rereading the DICOM headers.
    pub fn record_dicom_save(&mut self, i: usize, path: &Path) -> bool {
        let entry = &mut self.images[i];
        let Some(series) = &entry.dicom else {
            return false;
        };
        if series.save_path() == path {
            entry.segmentations = vec![Segmentation {
                path: path.to_path_buf(),
                label: "voxelbase".into(),
                ours: true,
                score: 0,
            }];
        }
        true
    }

    pub fn is_bids(&self) -> bool {
        matches!(self.kind, Kind::Bids { .. })
    }

    pub fn title(&self) -> String {
        match &self.kind {
            Kind::Bids { name } => name.clone(),
            Kind::Folder | Kind::Dicom => self.root.file_name().map_or_else(
                || self.root.display().to_string(),
                |n| n.to_string_lossy().to_string(),
            ),
        }
    }

    pub fn find(&self, path: &Path) -> Option<usize> {
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        self.images.iter().position(|e| e.path == path).or_else(|| {
            let want = canon(path);
            self.images.iter().position(|e| {
                canon(&e.path) == want
                    || e.dicom
                        .as_ref()
                        .is_some_and(|s| s.files.iter().any(|p| p == path || canon(p) == want))
            })
        })
    }

    /// Subjects in order, with their image indices (BIDS), or one group
    /// per folder.
    pub fn groups(&self) -> Vec<(String, Vec<usize>)> {
        let mut out: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, e) in self.images.iter().enumerate() {
            let key = if self.is_bids() {
                e.subject.clone()
            } else {
                e.group.clone()
            };
            match out.last_mut() {
                Some((k, v)) if *k == key => v.push(i),
                _ => out.push((key, vec![i])),
            }
        }
        out
    }

    /// (images, with any segmentation, with our edits).
    pub fn progress(&self) -> (usize, usize, usize) {
        let segmented = self
            .images
            .iter()
            .filter(|e| !e.segmentations.is_empty())
            .count();
        let edited = self.images.iter().filter(|e| e.edited().is_some()).count();
        (self.images.len(), segmented, edited)
    }

    /// Where edits of image `i` are saved.
    pub fn save_target(&self, i: usize) -> PathBuf {
        let e = &self.images[i];
        if let Some(series) = &e.dicom {
            return series.save_path();
        }
        if let Some(s) = e.edited() {
            return s.path.clone();
        }
        if self.is_bids() && !e.subject.is_empty() {
            let mut dir = self
                .root
                .join("derivatives")
                .join(PIPELINE)
                .join(format!("sub-{}", e.subject));
            if !e.session.is_empty() {
                dir = dir.join(format!("ses-{}", e.session));
            }
            if !e.group.is_empty() {
                dir = dir.join(&e.group);
            }
            let ents: Vec<String> = e
                .name
                .entities
                .iter()
                .filter(|(k, _)| k != "desc")
                .map(|(k, v)| format!("{k}-{v}"))
                .collect();
            // Keep the source suffix distinguishable when entities alone do
            // not (T1w vs MP2RAGE in the same session).
            let mut name = ents.join("_");
            if let Some(s) = &e.name.suffix
                && self.images.iter().any(|o| {
                    o.subject == e.subject
                        && o.session == e.session
                        && o.name.entities == e.name.entities
                        && o.name.suffix != e.name.suffix
                })
            {
                name.push_str(&format!("_acq-{s}"));
            }
            dir.join(format!("{name}_desc-{PIPELINE}_dseg.nii.gz"))
        } else {
            e.path
                .with_file_name(format!("{}_{PIPELINE}_dseg.nii.gz", e.name.stem))
        }
    }
}

/// BIDS: a derivative belongs to images whose entities it repeats (ignoring
/// derivative-only entities such as desc, label, space, res).
fn bids_owners(images: &[Entry], seg: &Name) -> Vec<usize> {
    const DERIVED: [&str; 6] = ["desc", "label", "space", "res", "den", "atlas"];
    let core: BTreeMap<&str, &str> = seg
        .entities
        .iter()
        .filter(|(k, _)| !DERIVED.contains(&k.as_str()) && k != "acq")
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let base =
        (0..images.len()).filter(|&i| core.iter().all(|(k, v)| images[i].name.get(k) == Some(*v)));
    match seg.get("acq") {
        None => base.collect(),
        // A real acq entity of the source, or the source suffix that we
        // write as acq- to tell T1w and UNIT1 edits apart.
        Some(acq) => {
            let base: Vec<usize> = base.collect();
            let real: Vec<usize> = base
                .iter()
                .copied()
                .filter(|&i| images[i].name.get("acq") == Some(acq))
                .collect();
            if !real.is_empty() {
                return real;
            }
            base.into_iter()
                .filter(|&i| images[i].name.suffix.as_deref() == Some(acq))
                .collect()
        }
    }
}

/// Folders: images in the same directory whose stem the segmentation's
/// name starts with; else every image in that directory if there is one.
fn folder_owners(images: &[Entry], path: &Path, seg: &Name) -> Vec<usize> {
    let dir = path.parent();
    let here: Vec<usize> = (0..images.len())
        .filter(|&i| images[i].path.parent() == dir)
        .collect();
    let prefixed: Vec<usize> = here
        .iter()
        .copied()
        .filter(|&i| {
            let s = &images[i].name.stem;
            seg.stem.len() > s.len() && seg.stem.starts_with(s.as_str())
        })
        .collect();
    if !prefixed.is_empty() {
        // The longest matching stem wins (T1w_brain over T1w).
        let best = prefixed
            .iter()
            .map(|&i| images[i].name.stem.len())
            .max()
            .unwrap();
        return prefixed
            .into_iter()
            .filter(|&i| images[i].name.stem.len() == best)
            .collect();
    }
    if here.len() == 1 { here } else { Vec::new() }
}

/// Write `derivatives/voxelbase/dataset_description.json` if a BIDS save
/// goes there and it does not exist yet.
pub fn ensure_derivative_description(save: &Path) -> std::io::Result<()> {
    let Some(pipeline_dir) = save.ancestors().find(|a| {
        a.file_name().is_some_and(|n| n == PIPELINE)
            && a.parent().is_some_and(|p| p.ends_with("derivatives"))
    }) else {
        return Ok(());
    };
    let desc = pipeline_dir.join("dataset_description.json");
    if desc.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(pipeline_dir)?;
    std::fs::write(
        desc,
        format!(
            "{{\n  \"Name\": \"VoxelBase segmentations\",\n  \"BIDSVersion\": \"1.9.0\",\n  \"DatasetType\": \"derivative\",\n  \"GeneratedBy\": [{{ \"Name\": \"VoxelBase\", \"Version\": \"{}\" }}]\n}}\n",
            env!("CARGO_PKG_VERSION")
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vb-files-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn parses_bids_names() {
        let n = Name::parse("sub-01_ses-1_inv-2_MP2RAGE.nii.gz").unwrap();
        assert_eq!(n.get("sub"), Some("01"));
        assert_eq!(n.get("inv"), Some("2"));
        assert_eq!(n.suffix.as_deref(), Some("MP2RAGE"));
        assert_eq!(n.detail(), vec!["inv-2"]);
        assert!(Name::parse("notes.txt").is_none());
        let plain = Name::parse("brain.nii").unwrap();
        assert_eq!(plain.suffix.as_deref(), Some("brain"));
        assert!(plain.entities.is_empty());
        assert!(is_segmentation(
            &Name::parse("sub-01_desc-aseg_dseg.nii.gz").unwrap()
        ));
        assert!(is_segmentation(&Name::parse("rim_auto.nii.gz").unwrap()));
        assert!(is_segmentation(
            &Name::parse("sub-01_label-GM_probseg.nii.gz").unwrap()
        ));
        assert!(!is_segmentation(&Name::parse("sub-01_T1w.nii.gz").unwrap()));
    }

    #[test]
    fn bids_dataset_groups_pairs_and_saves_as_derivative() {
        let root = tmp("bids");
        std::fs::write(
            root.join("dataset_description.json"),
            r#"{ "Name": "7T laminar", "BIDSVersion": "1.9.0" }"#,
        )
        .unwrap();
        for f in [
            "sub-01/ses-1/anat/sub-01_ses-1_T1w.nii.gz",
            "sub-01/ses-1/anat/sub-01_ses-1_inv-2_MP2RAGE.nii.gz",
            "sub-02/ses-1/anat/sub-02_ses-1_T1w.nii.gz",
            "sub-02/ses-2/anat/sub-02_ses-2_T1w.nii.gz",
            "derivatives/fmriprep/sub-01/ses-1/anat/sub-01_ses-1_desc-aseg_dseg.nii.gz",
            "derivatives/fmriprep/sub-01/ses-1/anat/sub-01_ses-1_desc-preproc_T1w.nii.gz",
            "derivatives/voxelbase/sub-02/ses-1/anat/sub-02_ses-1_desc-voxelbase_dseg.nii.gz",
            "sourcedata/raw.nii.gz",
            ".git/annex.nii.gz",
        ] {
            touch(&root.join(f));
        }
        let ws = Workspace::scan(&root);
        assert_eq!(
            ws.kind,
            Kind::Bids {
                name: "7T laminar".into()
            }
        );
        // Raw images only: no derivatives, sourcedata or hidden folders.
        let titles: Vec<String> = ws.images.iter().map(|e| e.title()).collect();
        assert_eq!(titles, ["T1w", "MP2RAGE · inv-2", "T1w", "T1w"]);
        let groups = ws.groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, "01");
        let e = &ws.images[ws
            .find(&root.join("sub-02/ses-1/anat/sub-02_ses-1_T1w.nii.gz"))
            .unwrap()];
        assert_eq!(
            (e.subject.as_str(), e.session.as_str(), e.group.as_str()),
            ("02", "1", "anat")
        );
        assert!(e.edited().is_some());
        // fmriprep aseg belongs to both sub-01 ses-1 images, not to sub-02.
        let s1: Vec<_> = ws.images.iter().filter(|e| e.subject == "01").collect();
        assert!(
            s1.iter()
                .all(|e| e.segmentations.len() == 1 && !e.segmentations[0].ours)
        );
        assert_eq!(
            s1[0].segmentations[0].label,
            "fmriprep / sub-01_ses-1_desc-aseg_dseg"
        );
        assert_eq!(ws.progress(), (4, 3, 1));
        // Saving: our derivative path, suffix kept apart when needed.
        let t1 = ws
            .find(&root.join("sub-01/ses-1/anat/sub-01_ses-1_T1w.nii.gz"))
            .unwrap();
        assert_eq!(
            ws.save_target(t1),
            root.join(
                "derivatives/voxelbase/sub-01/ses-1/anat/sub-01_ses-1_desc-voxelbase_dseg.nii.gz"
            )
        );
        let s22 = ws
            .find(&root.join("sub-02/ses-2/anat/sub-02_ses-2_T1w.nii.gz"))
            .unwrap();
        assert!(
            ws.save_target(s22)
                .ends_with("sub-02/ses-2/anat/sub-02_ses-2_desc-voxelbase_dseg.nii.gz")
        );
        // Existing edits are reused.
        let s21 = ws
            .find(&root.join("sub-02/ses-1/anat/sub-02_ses-1_T1w.nii.gz"))
            .unwrap();
        assert_eq!(ws.save_target(s21), ws.images[s21].edited().unwrap().path);
        // The description is written once, where the save goes.
        let save = ws.save_target(t1);
        ensure_derivative_description(&save).unwrap();
        let desc =
            std::fs::read_to_string(root.join("derivatives/voxelbase/dataset_description.json"))
                .unwrap();
        assert!(desc.contains("\"DatasetType\": \"derivative\""));
        // Found from a file deep inside.
        assert_eq!(
            find_bids_root(&root.join("sub-01/ses-1/anat/sub-01_ses-1_T1w.nii.gz")),
            Some(root.clone())
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn bids_saves_distinguish_images_that_share_entities() {
        let root = tmp("bids2");
        std::fs::write(root.join("dataset_description.json"), "{}").unwrap();
        touch(&root.join("sub-01/anat/sub-01_T1w.nii.gz"));
        touch(&root.join("sub-01/anat/sub-01_UNIT1.nii.gz"));
        let ws = Workspace::scan(&root);
        let a = ws.save_target(0);
        let b = ws.save_target(1);
        assert_ne!(a, b);
        assert!(
            a.to_string_lossy()
                .ends_with("sub-01_acq-T1w_desc-voxelbase_dseg.nii.gz")
        );
        // A file saved that way pairs back with its own image only.
        touch(&b);
        let ws = Workspace::scan(&root);
        let unit1 = ws
            .images
            .iter()
            .find(|e| e.name.suffix.as_deref() == Some("UNIT1"))
            .unwrap();
        let t1 = ws
            .images
            .iter()
            .find(|e| e.name.suffix.as_deref() == Some("T1w"))
            .unwrap();
        assert!(unit1.edited().is_some());
        assert!(t1.segmentations.is_empty());
        assert_eq!(ws.title(), root.file_name().unwrap().to_string_lossy());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_most_specific_segmentation_comes_first() {
        let root = tmp("specific");
        std::fs::write(root.join("dataset_description.json"), "{}").unwrap();
        for f in [
            "sub-01/ses-1/anat/sub-01_ses-1_T1w.nii.gz",
            "sub-01/ses-1/func/sub-01_ses-1_task-rest_acq-pfc_bold.nii.gz",
            "derivatives/auto/sub-01/ses-1/anat/sub-01_ses-1_desc-rim_dseg.nii.gz",
            "derivatives/auto/sub-01/ses-1/func/sub-01_ses-1_task-rest_acq-pfc_desc-rim_dseg.nii.gz",
        ] {
            touch(&root.join(f));
        }
        let ws = Workspace::scan(&root);
        let bold = ws
            .images
            .iter()
            .find(|e| e.name.suffix.as_deref() == Some("bold"))
            .unwrap();
        // Both pair (the session-wide one matches by entities), the
        // functional one first.
        assert_eq!(bold.segmentations.len(), 2);
        assert!(bold.segmentations[0].label.contains("task-rest_acq-pfc"));
        let t1 = ws
            .images
            .iter()
            .find(|e| e.name.suffix.as_deref() == Some("T1w"))
            .unwrap();
        assert_eq!(t1.segmentations.len(), 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn plain_folders_pair_by_name_or_single_image() {
        let root = tmp("plain");
        for f in [
            "a/uni.nii.gz",
            "a/rim_auto.nii.gz",
            "b/T1w.nii",
            "b/T1w_brain.nii.gz",
            "b/T1w_brain_dseg.nii.gz",
            "b/T1w_seg.nii.gz",
            "b/other_labels.nii.gz",
        ] {
            touch(&root.join(f));
        }
        let ws = Workspace::scan(&root);
        assert_eq!(ws.kind, Kind::Folder);
        let get = |rel: &str| ws.images.iter().find(|e| e.rel == Path::new(rel)).unwrap();
        assert_eq!(ws.images.len(), 3);
        // Only image in its folder takes the folder's segmentation.
        assert_eq!(get("a/uni.nii.gz").segmentations.len(), 1);
        // Longest stem wins; unrelated names in a busy folder are not paired.
        assert_eq!(
            get("b/T1w_brain.nii.gz").segmentations[0].label,
            "T1w_brain_dseg"
        );
        assert_eq!(get("b/T1w.nii").segmentations.len(), 1);
        assert_eq!(get("b/T1w.nii").segmentations[0].label, "T1w_seg");
        assert_eq!(
            ws.groups().iter().map(|g| g.0.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(
            ws.save_target(ws.find(&root.join("a/uni.nii.gz")).unwrap()),
            root.join("a/uni_voxelbase_dseg.nii.gz")
        );
        assert_eq!(workspace_root(&root.join("a/uni.nii.gz")), root.join("a"));
        // Our own saves are recognised and preferred.
        touch(&root.join("a/uni_voxelbase_dseg.nii.gz"));
        let ws = Workspace::scan(&root);
        let uni = ws
            .images
            .iter()
            .find(|e| e.rel == Path::new("a/uni.nii.gz"))
            .unwrap();
        assert!(uni.default_segmentation().unwrap().ours);
        std::fs::remove_dir_all(&root).ok();
    }
}
