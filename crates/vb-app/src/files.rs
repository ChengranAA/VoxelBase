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
        || crate::volumes::is_other_volume(path)
        || dicom::looks_like_dicom(path)
}

/// A FreeSurfer subject directory: it has `surf/lh.white` or
/// `surf/rh.white` (ffs_viewer's `is_subject_dir`).
pub fn is_freesurfer_subject(dir: &Path) -> bool {
    dir.join("surf/lh.white").is_file() || dir.join("surf/rh.white").is_file()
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
    /// A FreeSurfer subject directory (`surf/lh.white` …).
    FreeSurfer,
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

/// Why an entry cannot be opened as it is: a short word for the row
/// (always English capitals, like every row tag) and a whole sentence for
/// the 08 FILE page — what it is, why, and what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub word: &'static str,
    zh: &'static str,
    en: &'static str,
}

impl Issue {
    /// The sentence in the interface language.
    pub fn sentence(&self) -> &'static str {
        crate::i18n::tr(self.zh, self.en)
    }

    pub fn mixed_planes() -> Self {
        Issue {
            word: "MIXED PLANES",
            zh: "这个序列有几个方向的切片，不能拼成一个体积。请在扫描软件里分别导出每个方向，或打开其他序列。", // i18n: paired with `en` below
            en: "This series has slices in more than one plane, so they cannot form one volume. Export each plane separately on the scanner, or open another series.",
        }
    }

    pub fn overlapping() -> Self {
        Issue {
            word: "OVERLAPPING",
            zh: "这个序列里有位置重复的切片（多个体积或定位像），不能拼成一个体积。请打开其他序列。", // i18n: paired with `en` below
            en: "This series has slices at the same position (several volumes or localizers), so they cannot form one volume. Open another series.",
        }
    }

    pub fn no_geometry() -> Self {
        Issue {
            word: "NO GEOMETRY",
            zh: "这个序列没有切片位置，不能放进扫描坐标。请打开其他序列。", // i18n: paired with `en` below
            en: "This series has no slice positions, so it cannot be placed in scanner space. Open another series.",
        }
    }

    /// A format recognised by name but not read yet.
    pub fn not_yet(format: &'static str) -> Self {
        let _ = format;
        Issue {
            word: "UNSUPPORTED",
            zh: "这种格式已能识别，但还不能读取。请先在原软件里导出为 NIfTI。", // i18n: paired with `en` below
            en: "This format is recognised but cannot be read yet. Export it as NIfTI in its own software first.",
        }
    }

    pub fn unsupported_color() -> Self {
        Issue {
            word: "UNSUPPORTED",
            zh: "这个序列是彩色或多通道影像，目前只能读灰度影像。", // i18n: paired with `en` below
            en: "This series is a colour or multichannel image. Only greyscale images can be read for now.",
        }
    }
}

/// Where an entry comes from (formats.md §4A): the subject view groups by
/// it and shows one dot per source on the subject row.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// BIDS raw data.
    Raw,
    /// FreeSurfer reconstruction (`derivatives/freesurfer/sub-XX`, or a
    /// subject directory).
    FreeSurfer,
    /// Another pipeline's derivatives (`derivatives/<name>/`: fMRIPrep…).
    Pipeline(String),
    /// DICOM (`sourcedata/sub-XX/`, or a DICOM folder).
    Dicom,
    /// Outside any structure (a plain folder).
    Loose,
}

impl Source {
    /// Upper-case name for group titles.
    pub fn label(&self) -> String {
        match self {
            Source::Raw => "RAW".into(),
            Source::FreeSurfer => "FREESURFER".into(),
            Source::Pipeline(p) => p.to_uppercase(),
            Source::Dicom => "DICOM".into(),
            Source::Loose => "FILES".into(),
        }
    }

    /// Where it lives, in the group title's grey context.
    pub fn place(&self) -> &'static str {
        match self {
            Source::Raw => "BIDS",
            Source::FreeSurfer | Source::Pipeline(_) => "DERIVATIVES",
            Source::Dicom => "SOURCEDATA",
            Source::Loose => "",
        }
    }

    /// Whether opening it is work to do (counts in TODO / progress).
    pub fn is_work(&self) -> bool {
        matches!(self, Source::Raw | Source::Dicom | Source::Loose)
    }
}

/// What an entry becomes on screen (formats.md §5): volumes and 4D runs
/// open (`OPEN >`); surfaces, maps and labels are added as layers
/// (`+ LAYER`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Volume,
    Series4d,
    Surface,
    Mesh,
    SurfaceMap,
    Label,
    Table,
}

impl Class {
    /// Row tag.
    pub fn tag(self) -> &'static str {
        match self {
            Class::Volume => "VOL",
            Class::Series4d => "4D",
            Class::Surface | Class::Mesh => "MESH",
            Class::SurfaceMap => "MAP",
            Class::Label => "LABEL",
            Class::Table => "TABLE",
        }
    }

    /// Opened as the image (as opposed to added as a layer).
    pub fn opens(self) -> bool {
        matches!(self, Class::Volume | Class::Series4d)
    }
}

/// Natural order: `run-2` before `run-10` (digit runs compare as numbers).
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n = String::new();
                while let Some(c) = x.peek().copied().filter(char::is_ascii_digit) {
                    n.push(c);
                    x.next();
                }
                let mut m = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    m.push(d);
                    y.next();
                }
                let (n2, m2) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                let o = n2
                    .len()
                    .cmp(&m2.len())
                    .then(n2.cmp(m2))
                    .then(n.len().cmp(&m.len()));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_ascii_lowercase().cmp(&d.to_ascii_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// The name of a non-NIfTI volume without its extension (`stats+orig`
/// for an AFNI `.HEAD`, `T1` for `T1.mgz`).
fn other_stem(file: &str) -> Option<String> {
    let lower = file.to_ascii_lowercase();
    for ext in [
        ".nii.gz", ".mif.gz", ".hdr.gz", ".mnc.gz", ".head", ".nrrd", ".nhdr", ".mha", ".mhd",
        ".hdr", ".mif", ".mgz", ".mgh", ".vmr", ".vtc", ".vmp", ".srf", ".smp", ".mnc", ".par",
    ] {
        if lower.ends_with(ext) {
            return Some(file[..file.len() - ext.len()].to_string());
        }
    }
    None
}

/// Meshes and GIfTI files by extension: OBJ / STL / `.surf.gii` meshes,
/// `.func.gii` / `.shape.gii` maps, `.label.gii` labels; and run tables
/// (`_events.tsv`, confounds) for the time drawer.
pub fn mesh_class(path: &Path) -> Option<Class> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if crate::tables::is_run_table(path) {
        return Some(Class::Table);
    }
    if name.ends_with(".srf") {
        return Some(Class::Mesh);
    }
    // A FreeSurfer flat map: laid on under its surface.
    if crate::meshes::is_patch(&name) {
        return Some(Class::Surface);
    }
    if name.ends_with(".smp") {
        return Some(Class::SurfaceMap);
    }
    if name.ends_with(".obj") || name.ends_with(".stl") || name.ends_with(".surf.gii") {
        Some(Class::Mesh)
    } else if name.ends_with(".func.gii") || name.ends_with(".shape.gii") {
        Some(Class::SurfaceMap)
    } else if name.ends_with(".label.gii") {
        Some(Class::Label)
    } else {
        None
    }
}

/// BIDS suffixes of 4D runs.
const SERIES_SUFFIXES: [&str; 6] = ["bold", "cbv", "dwi", "asl", "timeseries", "phase"];

/// The class of a NIfTI file: 4D from its BIDS suffix or, outside BIDS,
/// from its header (a few bytes).
fn nifti_class(path: &Path, name: &Name, bids: bool) -> Class {
    if let Some(c) = crate::cifti::kind(path) {
        return c;
    }
    let suffix = name.suffix.as_deref().unwrap_or("").to_ascii_lowercase();
    if SERIES_SUFFIXES.contains(&suffix.as_str()) {
        return Class::Series4d;
    }
    if bids {
        return Class::Volume;
    }
    match vb_core::nifti::read_header(path) {
        Ok(h) if h.frames > 1 => Class::Series4d,
        _ => Class::Volume,
    }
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

/// A BIDS entity (`sub`, `ses`) from the file name, else from a
/// `sub-01/` (`ses-…/`) folder on its path: pipelines such as ffs write
/// `derivatives/<pipeline>/sub-01/stage10.final….nii.gz`.
fn bids_entity(name: &Name, rel: &Path, key: &str) -> String {
    if let Some(v) = name.get(key) {
        return v.to_string();
    }
    let prefix = format!("{key}-");
    rel.parent()
        .into_iter()
        .flat_map(Path::components)
        .filter_map(|c| c.as_os_str().to_str()?.strip_prefix(&prefix).map(str::to_string))
        .find(|v| !v.is_empty() && v.chars().all(|ch| ch.is_ascii_alphanumeric()))
        .unwrap_or_default()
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
    pub source: Source,
    pub class: Class,
    /// Why it cannot be opened, for files that are not DICOM (formats
    /// recognised but not read yet).
    pub unreadable: Option<Issue>,
}

impl Entry {
    /// A file from outside the folder (dropped on the window): its name
    /// and class from the file alone, its place the folder it is in.
    pub fn loose(path: &Path) -> Entry {
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let name = Name::parse(&file).unwrap_or_else(|| Name {
            stem: file.clone(),
            ..Name::default()
        });
        let unreadable = crate::volumes::unsupported(path);
        let class = mesh_class(path).unwrap_or_else(|| match crate::volumes::frames(path) {
            Some(n) if n > 1 && unreadable.is_none() => Class::Series4d,
            _ => Class::Volume,
        });
        Entry {
            path: path.to_path_buf(),
            rel: PathBuf::from(&file),
            subject: name.get("sub").unwrap_or("").to_string(),
            session: name.get("ses").unwrap_or("").to_string(),
            name,
            group: String::new(),
            bytes: std::fs::metadata(path).map_or(0, |m| m.len()),
            dicom: None,
            segmentations: Vec::new(),
            source: Source::Loose,
            unreadable,
            class,
        }
    }

    /// Why the entry cannot be opened, if it cannot.
    pub fn issue(&self) -> Option<&Issue> {
        self.unreadable
            .as_ref()
            .or(self.dicom.as_ref().and_then(|s| s.issue.as_ref()))
    }

    /// Our saved edits for this image, if any.
    pub fn edited(&self) -> Option<&Segmentation> {
        self.segmentations.iter().find(|s| s.ours)
    }

    /// What opening the image loads by default: our edits, else the first
    /// segmentation found.
    pub fn default_segmentation(&self) -> Option<&Segmentation> {
        // An atlas-like label image is not picked up on its own (board
        // Pointer 05′): it sits in LAYERS' ATLAS group instead.
        self.edited().or_else(|| {
            self.segmentations
                .iter()
                .find(|s| s.ours || !crate::atlas::is_reference(&s.path))
        })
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
    /// Files skipped because they hold no image (DICOM reports, raw data).
    pub skipped: usize,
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
                || mesh_class(path).is_some()
                || crate::volumes::is_other_volume(path)
                || crate::volumes::unsupported(path).is_some()
        });
        let mut images = Vec::new();
        let mut segs: Vec<(PathBuf, Name, String, bool)> = Vec::new();
        for (path, bytes) in files {
            let rel = path.strip_prefix(&root).unwrap_or(&path).to_path_buf();
            let file = path.file_name().unwrap().to_string_lossy().to_string();
            // Other volume formats (MGZ, NRRD, MetaImage, Analyze, AFNI,
            // MRtrix) open like NIfTI; formats recognised but not read
            // yet are listed with their reason.
            let other = crate::volumes::is_other_volume(&path);
            let unknown = file_stem(&file).is_none() && mesh_class(&path).is_none();
            if (other || unknown)
                && let Some(stem) = other_stem(&file)
            {
                let unreadable = crate::volumes::unsupported(&path);
                let class = match crate::volumes::frames(&path) {
                    Some(n) if n > 1 && unreadable.is_none() => Class::Series4d,
                    _ => Class::Volume,
                };
                let name = Name::parse(&format!("{stem}.nii")).unwrap_or(Name {
                    stem: stem.clone(),
                    ..Name::default()
                });
                let derivative = bids && rel.starts_with("derivatives");
                let pipeline = rel
                    .components()
                    .nth(1)
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .unwrap_or_default();
                images.push(Entry {
                    subject: if bids {
                        bids_entity(&name, &rel, "sub")
                    } else {
                        String::new()
                    },
                    session: if bids {
                        bids_entity(&name, &rel, "ses")
                    } else {
                        String::new()
                    },
                    group: if bids {
                        rel.parent()
                            .and_then(|p| p.file_name())
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default()
                    } else {
                        rel.parent()
                            .map(|p| p.to_string_lossy().to_string())
                            .unwrap_or_default()
                    },
                    name,
                    path,
                    rel,
                    bytes,
                    dicom: None,
                    segmentations: Vec::new(),
                    source: if derivative {
                        Source::Pipeline(pipeline)
                    } else if bids {
                        Source::Raw
                    } else {
                        Source::Loose
                    },
                    class,
                    unreadable,
                });
                continue;
            }
            // Meshes and GIfTI surfaces, maps and labels: added as layers.
            if let Some(class) = mesh_class(&path) {
                // `_events.tsv` has nothing left to cut after `.tsv`: it
                // keeps that stem, not its whole name (§7.58 4).
                let trimmed = file.trim_end_matches(".gii");
                let stem = match trimmed.strip_suffix(".tsv") {
                    Some(s) => s,
                    None => trimmed.rsplit_once('.').map_or(trimmed, |(s, _)| s),
                }
                .to_string();
                let name = Name::parse(&format!("{stem}.nii")).unwrap_or(Name {
                    stem: stem.clone(),
                    ..Name::default()
                });
                let dir = rel
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let derivative = bids && rel.starts_with("derivatives");
                let pipeline = rel
                    .components()
                    .nth(1)
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .unwrap_or_default();
                images.push(Entry {
                    subject: if bids {
                        bids_entity(&name, &rel, "sub")
                    } else {
                        String::new()
                    },
                    session: if bids {
                        bids_entity(&name, &rel, "ses")
                    } else {
                        String::new()
                    },
                    group: if bids {
                        rel.parent()
                            .and_then(|p| p.file_name())
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default()
                    } else {
                        dir
                    },
                    name,
                    path,
                    rel,
                    bytes,
                    dicom: None,
                    segmentations: Vec::new(),
                    source: if derivative {
                        Source::Pipeline(pipeline)
                    } else if bids {
                        Source::Raw
                    } else {
                        Source::Loose
                    },
                    class,
                    unreadable: None,
                });
                continue;
            }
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
                // Derivative images that are not segmentations (fMRIPrep's
                // preprocessed T1w…) are listed under their pipeline.
                if derivative && !is_segmentation(&name) {
                    if pipeline != PIPELINE {
                        let dt = rel
                            .parent()
                            .and_then(|p| p.file_name())
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                        let class = nifti_class(&path, &name, true);
                        images.push(Entry {
                            subject: bids_entity(&name, &rel, "sub"),
                            session: bids_entity(&name, &rel, "ses"),
                            group: dt,
                            path,
                            rel,
                            name,
                            bytes,
                            dicom: None,
                            segmentations: Vec::new(),
                            source: Source::Pipeline(pipeline),
                            class,
                            unreadable: None,
                        });
                    }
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
            let class = nifti_class(&path, &name, bids);
            let unreadable = crate::volumes::unsupported(&path);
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
                source: if bids { Source::Raw } else { Source::Loose },
                unreadable,
                class,
            });
        }
        // Pair segmentations with images. One in a folder with no image at
        // all (a folder that holds only `rim_auto.nii.gz`) is listed as an
        // image of its own; beside other images an unpaired one stays out.
        let mut orphans = Vec::new();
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
                // An anat segmentation is not offered to a func run (another
                // grid, it could never load): same BIDS datatype only.
                const DATATYPES: [&str; 8] =
                    ["anat", "func", "dwi", "fmap", "perf", "pet", "meg", "eeg"];
                let parent = |p: &Path| {
                    p.parent()
                        .and_then(|d| d.file_name())
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default()
                };
                bids_owners(&images, &name)
                    .into_iter()
                    .filter(|&i| {
                        let own = parent(&images[i].path);
                        !(DATATYPES.contains(&folder.as_str())
                            && DATATYPES.contains(&own.as_str())
                            && own != folder)
                    })
                    .collect()
            } else {
                folder_owners(&images, &path, &name)
            };
            if owners.is_empty()
                && pipeline.is_empty()
                && !images.iter().any(|e| e.path.parent() == path.parent())
            {
                orphans.push((path, name));
                continue;
            }
            for i in owners {
                let score = entities + (images[i].group == folder) as u32;
                images[i].segmentations.push(Segmentation {
                    score,
                    ..seg.clone()
                });
            }
        }
        for (path, name) in orphans {
            let rel = path.strip_prefix(&root).unwrap_or(&path).to_path_buf();
            let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
            let (subject, session, group) = if bids {
                (
                    name.get("sub").unwrap_or("").to_string(),
                    name.get("ses").unwrap_or("").to_string(),
                    rel.parent()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default(),
                )
            } else {
                let dir = rel
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                (String::new(), String::new(), dir)
            };
            let class = nifti_class(&path, &name, bids);
            let unreadable = crate::volumes::unsupported(&path);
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
                source: if bids { Source::Raw } else { Source::Loose },
                unreadable,
                class,
            });
        }
        for e in &mut images {
            e.segmentations.sort_by(|a, b| {
                b.ours
                    .cmp(&a.ours)
                    .then(b.score.cmp(&a.score))
                    .then(a.path.cmp(&b.path))
            });
        }
        let mut skipped = 0;
        if bids {
            // The same subject's DICOM (sourcedata/sub-XX) and FreeSurfer
            // reconstruction (derivatives/freesurfer/sub-XX).
            for dir in subdirs(&root.join("sourcedata")) {
                let Some(sub) = dir_name(&dir).strip_prefix("sub-").map(str::to_string) else {
                    continue;
                };
                let d = Workspace::scan_dicom(&dir);
                skipped += d.skipped;
                for mut e in d.images {
                    e.rel = e.path.strip_prefix(&root).unwrap_or(&e.path).to_path_buf();
                    e.session = e
                        .rel
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy().to_string())
                        .find_map(|c| c.strip_prefix("ses-").map(str::to_string))
                        .unwrap_or_default();
                    e.subject = sub.clone();
                    images.push(e);
                }
            }
            for dir in subdirs(&root.join("derivatives/freesurfer")) {
                if !is_freesurfer_subject(&dir) {
                    continue;
                }
                let name = dir_name(&dir);
                let sub = name.strip_prefix("sub-").unwrap_or(&name).to_string();
                images.extend(freesurfer_entries(&root, &dir, &sub));
            }
        } else {
            // FreeSurfer subject directories inside a plain folder.
            for dir in std::iter::once(root.clone()).chain(subdirs(&root)) {
                if is_freesurfer_subject(&dir) {
                    images.extend(freesurfer_entries(&root, &dir, ""));
                }
            }
        }
        fold_freesurfer_mri(&mut images);
        if bids {
            let links = read_subject_links(&root);
            for e in images.iter_mut().filter(|e| e.subject.is_empty()) {
                if let Some(sub) = links.get(&e.rel) {
                    e.subject = sub.clone();
                }
            }
        }
        sort_entries(&mut images);
        let kind = if !bids && is_freesurfer_subject(&root) {
            Kind::FreeSurfer
        } else {
            kind
        };
        Workspace {
            root,
            kind,
            images,
            skipped,
        }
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
        let (mut series, skipped) = dicom::group_files(files);
        let dir = dicom_save_dir(root);
        let fallback = !dir.as_ref().is_some_and(|d| writable(d));
        // Two series with the same number and description (two studies in
        // one folder) keep apart by a hash of their UID.
        let mut stems: BTreeMap<String, usize> = BTreeMap::new();
        for s in &series {
            *stems.entry(s.file_stem()).or_default() += 1;
        }
        for s in &mut series {
            s.save = match (&dir, fallback) {
                (Some(dir), false) => {
                    let mut stem = s.file_stem();
                    if stems[&stem] > 1 {
                        stem.push_str(&format!("_{}", s.uid_tag()));
                    }
                    dir.join(format!("{stem}_desc-{PIPELINE}_dseg.nii.gz"))
                }
                _ => s.legacy_save_path(),
            };
        }
        let mut images: Vec<_> = series
            .into_iter()
            .map(|series| {
                let path = series.entry_path();
                let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
                let legacy = series.legacy_save_path();
                let saved = if series.save.is_file() {
                    Some(series.save.clone())
                } else {
                    legacy.is_file().then_some(legacy)
                };
                let segmentations = saved
                    .map(|path| Segmentation {
                        path,
                        label: PIPELINE.into(),
                        ours: true,
                        score: 0,
                    })
                    .into_iter()
                    .collect();
                // The folder the series lies in (board Folders 03 A: a
                // study follows its folder).
                let group = series
                    .files
                    .first()
                    .and_then(|f| f.parent())
                    .and_then(|d| d.strip_prefix(root).ok())
                    .map(|d| d.to_string_lossy().to_string())
                    .unwrap_or_default();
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
                    class: if series.is_4d() {
                        Class::Series4d
                    } else {
                        Class::Volume
                    },
                    dicom: Some(series),
                    segmentations,
                    source: Source::Dicom,
                    unreadable: None,
                }
            })
            .collect();
        images.sort_by(|a, b| {
            let key = |e: &Entry| {
                let s = e.dicom.as_ref().unwrap();
                (
                    e.group.clone(),
                    s.study.date.clone(),
                    s.study.uid.clone(),
                    s.number.unwrap_or(i32::MAX),
                    s.folder.clone(),
                    s.echo,
                    e.name.stem.clone(),
                    s.part,
                )
            };
            key(a).cmp(&key(b))
        });
        Self {
            root: root.to_path_buf(),
            kind: Kind::Dicom,
            images,
            skipped,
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
        workspace.skipped += dicom.skipped;
        sort_entries(&mut workspace.images);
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
            // The subject of the first image still to do, at its default
            // underlay (formats.md §4A).
            // Never an entry that cannot be opened (a localizer in mixed
            // planes, a format not read yet).
            let first = ws
                .images
                .iter()
                .filter(|e| e.issue().is_none())
                .find(|e| e.source.is_work() && e.class.opens() && e.edited().is_none())
                .or(ws
                    .images
                    .iter()
                    .find(|e| e.issue().is_none() && e.class.opens()));
            match first {
                Some(e) if ws.is_bids() && !e.subject.is_empty() => ws
                    .suggest_underlay(&e.subject)
                    .map(|i| &ws.images[i])
                    .or(Some(e)),
                other => other,
            }
        } else {
            ws.find(path).map(|index| &ws.images[index])
        };
        let target = match entry {
            Some(entry) => entry.path.clone(),
            None if directory
                && ws
                    .images
                    .iter()
                    .any(|e| matches!(e.class, Class::SurfaceMap | Class::Label)) =>
            {
                return Err(crate::i18n::tr(
                    "这个文件夹里只有画在表面上的数据（CIFTI / GIfTI），没有能单独打开的图像或表面。先打开一个表面，再把它们加上去。",
                    "This folder holds only data drawn on a surface (CIFTI / GIfTI), with no image or surface to open on its own. Open a surface first, then add these to it.",
                )
                .to_owned());
            }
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
        if series.save == path {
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
            Kind::Folder | Kind::Dicom | Kind::FreeSurfer => self.root.file_name().map_or_else(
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

    /// Whether the rows are a tree of folders (02 A): a plain folder or a
    /// DICOM folder, not BIDS (subjects) or a FreeSurfer subject.
    pub fn is_tree(&self) -> bool {
        matches!(self.kind, Kind::Folder | Kind::Dicom)
    }

    /// The folders that hold images, as a tree under the root (key "").
    pub fn folder_tree(&self) -> FolderNode {
        #[derive(Default)]
        struct Trie {
            images: Vec<usize>,
            kids: BTreeMap<String, Trie>,
        }
        let mut root = Trie::default();
        for (i, e) in self.images.iter().enumerate() {
            let mut t = &mut root;
            for part in e.group.split('/').filter(|p| !p.is_empty()) {
                t = t.kids.entry(part.to_string()).or_default();
            }
            t.images.push(i);
        }
        fn total(t: &Trie) -> usize {
            t.images.len() + t.kids.values().map(total).sum::<usize>()
        }
        fn build(name: &str, key: String, t: &Trie) -> FolderNode {
            // Down a chain of single subfolders with nothing of their own.
            let (mut label, mut key, mut t) = (name.to_string(), key, t);
            while t.images.is_empty() && t.kids.len() == 1 {
                let (n, k) = t.kids.iter().next().unwrap();
                label = format!("{label} / {n}");
                key = format!("{key}/{n}");
                t = k;
            }
            let mut kids: Vec<_> = t.kids.iter().collect();
            kids.sort_by(|a, b| natural_cmp(a.0, b.0));
            FolderNode {
                total: total(t),
                images: t.images.clone(),
                children: kids
                    .into_iter()
                    .map(|(n, k)| build(n, format!("{key}/{n}"), k))
                    .collect(),
                label,
                key,
            }
        }
        let mut kids: Vec<_> = root.kids.iter().collect();
        kids.sort_by(|a, b| natural_cmp(a.0, b.0));
        FolderNode {
            label: String::new(),
            key: String::new(),
            total: total(&root),
            images: root.images.clone(),
            children: kids
                .into_iter()
                .map(|(n, k)| build(n, n.to_string(), k))
                .collect(),
        }
    }

    /// The source dots of a subject row, in their fixed order: RAW,
    /// FREESURFER, pipelines (fMRIPrep…), DICOM, VOXELBASE (our edits).
    pub fn sources(&self, subject: &str) -> [bool; 5] {
        let mut on = [false; 5];
        for e in self.images.iter().filter(|e| e.subject == subject) {
            match e.source {
                Source::Raw => on[0] = true,
                Source::FreeSurfer => on[1] = true,
                Source::Pipeline(_) => on[2] = true,
                Source::Dicom => on[3] = true,
                Source::Loose => {}
            }
            if e.edited().is_some() {
                on[4] = true;
            }
        }
        on
    }

    /// The image a subject opens on: the raw anatomical image with the
    /// finest voxels (T1w first on a tie), else FreeSurfer's T1, else its
    /// first image that opens (ffs_viewer's `suggest_underlay`).
    pub fn suggest_underlay(&self, subject: &str) -> Option<usize> {
        const ANAT: [&str; 6] = ["T1w", "MP2RAGE", "UNIT1", "T2w", "FLAIR", "PDw"];
        let voxel = |e: &Entry| {
            vb_core::nifti::read_header(&e.path)
                .map(|h| h.pixdim[0] * h.pixdim[1] * h.pixdim[2])
                .unwrap_or(f64::INFINITY)
        };
        let anat: Vec<usize> = (0..self.images.len())
            .filter(|&i| {
                let e = &self.images[i];
                e.subject == subject
                    && e.source == Source::Raw
                    && e.class == Class::Volume
                    && (e.group == "anat"
                        || e.name.suffix.as_deref().is_some_and(|s| ANAT.contains(&s)))
            })
            .collect();
        let rank = |i: usize| {
            let e = &self.images[i];
            let s = e.name.suffix.as_deref().unwrap_or("");
            (ANAT.iter().position(|a| *a == s).unwrap_or(ANAT.len()), i)
        };
        let best = anat.iter().copied().min_by(|&a, &b| {
            voxel(&self.images[a])
                .total_cmp(&voxel(&self.images[b]))
                .then(rank(a).cmp(&rank(b)))
        });
        best.or_else(|| {
            self.images.iter().position(|e| {
                e.subject == subject && e.source == Source::FreeSurfer && e.name.stem == "T1"
            })
        })
        .or_else(|| {
            self.images
                .iter()
                .position(|e| e.subject == subject && e.class.opens())
        })
    }

    /// Assign an UNASSIGNED entry to a subject (BIDS): remembered in
    /// `derivatives/voxelbase/subjects.tsv`. Never from DICOM patient data.
    pub fn link_subject(&mut self, i: usize, subject: &str) -> std::io::Result<()> {
        let file = self
            .root
            .join("derivatives")
            .join(PIPELINE)
            .join("subjects.tsv");
        let rel = self.images[i].rel.clone();
        let mut links = read_subject_links(&self.root);
        links.insert(rel, subject.to_string());
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut text = String::from("path\tsubject\n");
        for (p, s) in &links {
            text.push_str(&format!("{}\tsub-{s}\n", p.display()));
        }
        std::fs::write(&file, text)?;
        self.images[i].subject = subject.to_string();
        sort_entries(&mut self.images);
        Ok(())
    }

    /// Subjects in natural order.
    pub fn subjects(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in &self.images {
            if !e.subject.is_empty() && !out.contains(&e.subject) {
                out.push(e.subject.clone());
            }
        }
        out.sort_by(|a, b| natural_cmp(a, b));
        out
    }

    /// (images, with any segmentation, with our edits).
    /// Counted over the work (raw, DICOM, loose images), not pipeline
    /// outputs or FreeSurfer files.
    pub fn progress(&self) -> (usize, usize, usize) {
        let work: Vec<&Entry> = self
            .images
            .iter()
            .filter(|e| e.source.is_work() && e.class.opens())
            .collect();
        let segmented = work.iter().filter(|e| !e.segmentations.is_empty()).count();
        let edited = work.iter().filter(|e| e.edited().is_some()).count();
        (work.len(), segmented, edited)
    }

    /// Where edits of image `i` are saved.
    pub fn save_target(&self, i: usize) -> PathBuf {
        let e = &self.images[i];
        if let Some(series) = &e.dicom {
            return series.save.clone();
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

/// Manual subject links of a BIDS dataset: relative path → subject
/// (without `sub-`).
fn read_subject_links(root: &Path) -> BTreeMap<PathBuf, String> {
    let file = root.join("derivatives").join(PIPELINE).join("subjects.tsv");
    let Ok(text) = std::fs::read_to_string(file) else {
        return BTreeMap::new();
    };
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let (p, s) = l.split_once('\t')?;
            Some((
                PathBuf::from(p),
                s.trim().trim_start_matches("sub-").to_string(),
            ))
        })
        .collect()
}

/// Immediate subdirectories, in natural order.
fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir() && !dir_name(p).starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| natural_cmp(&dir_name(a), &dir_name(b)));
    out
}

fn dir_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// The files of one FreeSurfer subject directory as entries: volumes in
/// `mri/` (open), surfaces, per-vertex maps and annotations in `surf/` and
/// `label/` (added as layers). Groups: `MRI`, `SURF · LH`, `SURF · RH`,
/// `MAPS`. `sub` is the BIDS subject it belongs to, or empty.
pub fn freesurfer_entries(root: &Path, dir: &Path, sub: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut add = |path: PathBuf, title: String, group: &str, class: Class| {
        let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
        out.push(Entry {
            rel: path.strip_prefix(root).unwrap_or(&path).to_path_buf(),
            name: Name {
                stem: title,
                ..Name::default()
            },
            subject: sub.to_string(),
            session: String::new(),
            group: group.to_string(),
            bytes,
            dicom: None,
            segmentations: Vec::new(),
            source: Source::FreeSurfer,
            class,
            unreadable: None,
            path,
        });
    };
    for v in FS_VOLUMES {
        for ext in ["mgz", "mgh"] {
            let p = dir.join(format!("mri/{v}.{ext}"));
            if p.is_file() {
                let class = if v.contains("aseg") || v == "wm" {
                    Class::Label
                } else {
                    Class::Volume
                };
                add(p, v.to_string(), "MRI", class);
                break;
            }
        }
    }
    for hemi in ["lh", "rh"] {
        let group = if hemi == "lh" {
            "SURF · LH"
        } else {
            "SURF · RH"
        };
        for s in ["white", "pial", "inflated", "sphere", "smoothwm"] {
            let p = dir.join(format!("surf/{hemi}.{s}"));
            if p.is_file() {
                add(p, format!("{hemi}.{s}"), group, Class::Surface);
            }
        }
    }
    for hemi in ["lh", "rh"] {
        for m in ["thickness", "curv", "sulc", "area"] {
            let p = dir.join(format!("surf/{hemi}.{m}"));
            if p.is_file() {
                add(p, format!("{hemi}.{m}"), "MAPS", Class::SurfaceMap);
            }
        }
        for a in ["aparc", "aparc.a2009s", "aparc.DKTatlas"] {
            let p = dir.join(format!("label/{hemi}.{a}.annot"));
            if p.is_file() {
                add(p, format!("{hemi}.{a}"), "MAPS", Class::Label);
            }
        }
    }
    out
}

/// The FreeSurfer volumes, in the order MRI lists them (T1 first: what a
/// subject opens on).
const FS_VOLUMES: [&str; 8] = ["T1", "orig", "brain", "brainmask", "norm", "aseg", "aparc+aseg", "wm"];

/// A FreeSurfer subject's `mri/` seen twice, once by the folder walk and
/// once as the subject (§7.58 14, 15): the walk's copies of the volumes
/// FreeSurfer lists go, and the rest of `mri/` (ribbon, …) joins the
/// subject's MRI group, labels as labels.
fn fold_freesurfer_mri(images: &mut Vec<Entry>) {
    let fs: Vec<(PathBuf, PathBuf, String)> = images
        .iter()
        .filter(|e| e.source == Source::FreeSurfer && e.group == "MRI")
        .filter_map(|e| Some((e.path.clone(), e.path.parent()?.to_path_buf(), e.subject.clone())))
        .collect();
    if fs.is_empty() {
        return;
    }
    images.retain(|e| e.source == Source::FreeSurfer || !fs.iter().any(|(p, _, _)| *p == e.path));
    for e in images.iter_mut().filter(|e| e.source != Source::FreeSurfer) {
        let Some((_, _, sub)) = fs.iter().find(|(_, dir, _)| e.path.parent() == Some(dir.as_path())) else {
            continue;
        };
        let file = e.path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let stem = file.rsplit_once('.').map_or(file.as_str(), |(s, _)| s).to_string();
        if e.class == Class::Volume && (stem.contains("aseg") || stem.contains("ribbon") || stem == "wm") {
            e.class = Class::Label;
        }
        e.name = Name {
            stem,
            ..Name::default()
        };
        e.source = Source::FreeSurfer;
        e.group = "MRI".to_string();
        e.subject = sub.clone();
    }
}

/// Where a FreeSurfer volume stands in MRI: in [`FS_VOLUMES`] order, the
/// others after.
fn fs_volume_rank(e: &Entry) -> usize {
    if e.source != Source::FreeSurfer || e.group != "MRI" {
        return 0;
    }
    FS_VOLUMES.iter().position(|v| *v == e.name.stem).unwrap_or(FS_VOLUMES.len())
}

/// FreeSurfer groups keep their own order: MRI, SURF · LH, SURF · RH, MAPS.
fn fs_group_rank(e: &Entry) -> usize {
    if e.source != Source::FreeSurfer {
        return 0;
    }
    ["MRI", "SURF · LH", "SURF · RH", "MAPS"]
        .iter()
        .position(|g| *g == e.group)
        .unwrap_or(4)
}

/// Subject, session, source, group, then natural name order.
/// A file lying in the opened folder itself (not in a subfolder, not a
/// DICOM series, not a subject's).
pub fn at_root(e: &Entry) -> bool {
    e.group.is_empty() && e.subject.is_empty() && e.source != Source::FreeSurfer
}

/// A folder in the file tree (board Folders 02 A): only folders that hold
/// images, a chain of folders with one subfolder each and nothing of their
/// own drawn as one row (`ax / axasc35`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderNode {
    /// What the row says: the chain's names joined by ` / `.
    pub label: String,
    /// Its path relative to the workspace root (`dicom/ax/axasc35`).
    pub key: String,
    /// Images directly in it, in workspace order.
    pub images: Vec<usize>,
    /// Images in it and below it.
    pub total: usize,
    pub children: Vec<FolderNode>,
}

impl FolderNode {
    /// Every folder key on the way down to `key` (itself included).
    pub fn path_to(&self, key: &str) -> Vec<String> {
        fn walk(n: &FolderNode, key: &str, out: &mut Vec<String>) -> bool {
            if n.key == key {
                out.push(n.key.clone());
                return true;
            }
            for c in &n.children {
                if walk(c, key, out) {
                    out.push(n.key.clone());
                    return true;
                }
            }
            false
        }
        let mut out = Vec::new();
        walk(self, key, &mut out);
        out.reverse();
        out
    }
}

fn sort_entries(images: &mut [Entry]) {
    images.sort_by(|a, b| {
        // UNASSIGNED (no subject) after the subjects.
        (a.subject.is_empty().cmp(&b.subject.is_empty()))
            .then(natural_cmp(&a.subject, &b.subject))
            .then(natural_cmp(&a.session, &b.session))
            // Files in the opened folder itself come first, without a
            // group title (board FolderRows 01 A).
            .then(at_root(b).cmp(&at_root(a)))
            .then(a.source.cmp(&b.source))
            .then(fs_group_rank(a).cmp(&fs_group_rank(b)))
            .then(natural_cmp(&a.group, &b.group))
            .then_with(|| match (&a.dicom, &b.dicom) {
                (Some(x), Some(y)) => (x.study.date.as_str(), x.number.unwrap_or(i32::MAX), x.echo)
                    .cmp(&(y.study.date.as_str(), y.number.unwrap_or(i32::MAX), y.echo)),
                _ => std::cmp::Ordering::Equal,
            })
            .then(fs_volume_rank(a).cmp(&fs_volume_rank(b)))
            .then(natural_cmp(&a.name.stem, &b.name.stem))
            .then(a.rel.cmp(&b.rel))
    });
}

/// Where edits of a DICOM folder go (formats.md §4F): DICOM inside a BIDS
/// `sourcedata/sub-XX[/ses-YY]` saves as that subject's derivative;
/// otherwise beside the folder, `P0142/` → `P0142-voxelbase/`.
pub fn dicom_save_dir(root: &Path) -> Option<PathBuf> {
    if let Some(bids) = find_bids_root(root)
        && let Ok(rel) = root.strip_prefix(&bids)
    {
        let parts: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();
        if parts.first().map(String::as_str) == Some("sourcedata")
            && let Some(sub) = parts.get(1).filter(|s| s.starts_with("sub-"))
        {
            let mut dir = bids.join("derivatives").join(PIPELINE).join(sub);
            if let Some(ses) = parts.get(2).filter(|s| s.starts_with("ses-")) {
                dir = dir.join(ses);
            }
            return Some(dir);
        }
    }
    let name = root.file_name()?.to_string_lossy().to_string();
    Some(root.with_file_name(format!("{name}-{PIPELINE}")))
}

/// Whether files can be written into `dir` (or, if it does not exist yet,
/// into the nearest existing folder above it). Probes with a file that is
/// removed at once.
pub fn writable(dir: &Path) -> bool {
    let Some(existing) = dir.ancestors().find(|d| d.is_dir()) else {
        return false;
    };
    let probe = existing.join(format!(".{PIPELINE}-write-{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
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

/// Write `bytes` at `path`, making its folder first (a dataset nothing
/// was saved in yet has no `derivatives/voxelbase/`). The error reads as
/// a sentence about the file, not the system's message (§7.58).
pub fn write_making_folder(path: &Path, bytes: impl AsRef<[u8]>) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| write_failed(path, &e))?;
    }
    std::fs::write(path, bytes).map_err(|e| write_failed(path, &e))
}

/// Why `path` could not be written, in a short bilingual sentence that
/// names the file only (the whole path does not fit a toast).
pub fn write_failed(path: &Path, e: &std::io::Error) -> String {
    use crate::i18n::tr;
    use std::io::ErrorKind as K;
    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let why = match e.kind() {
        K::PermissionDenied | K::ReadOnlyFilesystem => tr("文件夹不可写", "the folder is read-only"),
        K::StorageFull => tr("磁盘已满", "the disk is full"),
        K::NotFound => tr("文件夹不存在", "the folder does not exist"),
        _ => tr("写入出错", "the write failed"),
    };
    if crate::i18n::english() {
        format!("Cannot write {name}: {why}")
    } else {
        format!("无法写入 {name}：{why}")
    }
}

/// `path` if nothing is there yet, else the first free `…-2`, `…-3` beside
/// it (before a `.nii.gz` / `.nii` / other extension).
pub fn fresh_beside(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cut = [".nii.gz", ".nii", ".mgz", ".mgh"]
        .iter()
        .find_map(|e| {
            name.to_ascii_lowercase()
                .ends_with(e)
                .then(|| name.len() - e.len())
        })
        .or_else(|| name.rfind('.').filter(|&i| i > 0))
        .unwrap_or(name.len());
    let (stem, ext) = name.split_at(cut);
    (2..)
        .map(|n| path.with_file_name(format!("{stem}-{n}{ext}")))
        .find(|p| !p.exists())
        .unwrap_or_else(|| path.to_path_buf())
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_fresh_name_never_lands_on_a_file() {
        let dir = std::env::temp_dir().join(format!("vb-fresh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("sub-01_desc-rim_dseg.nii.gz");
        assert_eq!(fresh_beside(&p), p);
        std::fs::write(&p, b"x").unwrap();
        assert_eq!(fresh_beside(&p), dir.join("sub-01_desc-rim_dseg-2.nii.gz"));
        std::fs::write(dir.join("sub-01_desc-rim_dseg-2.nii.gz"), b"x").unwrap();
        assert_eq!(fresh_beside(&p), dir.join("sub-01_desc-rim_dseg-3.nii.gz"));
        let _ = std::fs::remove_dir_all(&dir);
    }
    use super::*;

    #[test]
    fn a_pipelines_subject_comes_from_its_folder() {
        let n = Name::parse("stage10.final.ses-test.task-x.nii.gz").unwrap();
        let rel = Path::new("derivatives/voxelbase-ffs/sub-01/stage10.final.ses-test.task-x.nii.gz");
        assert_eq!(bids_entity(&n, rel, "sub"), "01");
        // ffs writes sessions into dotted names, not as entities: none here.
        assert_eq!(bids_entity(&n, rel, "ses"), "");
        let own = Name::parse("sub-02_T1w.nii.gz").unwrap();
        assert_eq!(bids_entity(&own, rel, "sub"), "02");
        let loose = Name::parse("mean.nii.gz").unwrap();
        assert_eq!(bids_entity(&loose, Path::new("derivatives/x/mean.nii.gz"), "sub"), "");
    }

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
    fn folders_form_a_tree_with_single_chains_drawn_as_one_row() {
        let d = tmp("tree");
        for f in [
            "a.nii.gz",
            "dicom/ax/axasc35/s.nii.gz",
            "dicom/cor/c.nii.gz",
            "compression/raw/r.nii.gz",
            "compression/rle/r.nii.gz",
        ] {
            touch(&d.join(f));
        }
        let ws = Workspace::scan(&d);
        assert!(ws.is_tree());
        let t = ws.folder_tree();
        assert_eq!(t.total, 5);
        assert_eq!(t.images.len(), 1, "a.nii.gz lies in the root");
        let names: Vec<_> = t.children.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(names, ["compression", "dicom"]);
        let dicom = &t.children[1];
        assert_eq!(dicom.total, 2);
        let kids: Vec<_> = dicom
            .children
            .iter()
            .map(|c| (c.label.as_str(), c.key.as_str()))
            .collect();
        assert_eq!(
            kids,
            [("ax / axasc35", "dicom/ax/axasc35"), ("cor", "dicom/cor")]
        );
        assert_eq!(
            t.path_to("dicom/ax/axasc35"),
            ["", "dicom", "dicom/ax/axasc35"]
        );
        let _ = std::fs::remove_dir_all(&d);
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
        // Raw images in natural order; fMRIPrep's image under its
        // pipeline; no sourcedata NIfTI or hidden folders.
        let raw: Vec<String> = ws
            .images
            .iter()
            .filter(|e| e.source == Source::Raw)
            .map(|e| e.title())
            .collect();
        assert_eq!(raw, ["MP2RAGE · inv-2", "T1w", "T1w", "T1w"]);
        let prep: Vec<&Entry> = ws
            .images
            .iter()
            .filter(|e| e.source == Source::Pipeline("fmriprep".into()))
            .collect();
        assert_eq!(prep.len(), 1);
        assert_eq!(prep[0].subject, "01");
        assert!(ws.images.iter().all(|e| !e.rel.starts_with(".git")));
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
        let s1: Vec<_> = ws
            .images
            .iter()
            .filter(|e| e.subject == "01" && e.source == Source::Raw)
            .collect();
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
        // Only the functional one: the session-wide anat segmentation sits
        // on another grid and could never load on the run.
        assert_eq!(bold.segmentations.len(), 1);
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
    fn a_segmentation_no_image_owns_is_an_image_of_its_own() {
        let root = tmp("orphan");
        touch(&root.join("rim_auto.nii.gz"));
        let ws = Workspace::scan(&root);
        assert_eq!(ws.images.len(), 1);
        assert_eq!(ws.images[0].rel, Path::new("rim_auto.nii.gz"));
        assert!(ws.images[0].segmentations.is_empty());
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

    #[test]
    fn a_series_copied_into_two_folders_is_one_row_per_folder() {
        use crate::dicom::testdata::stack;
        let root = tmp("dicom-copies");
        // The same images (same instance UIDs) twice, as a raw and an RLE
        // copy would be.
        stack(&root.join("raw"), "1.2.3.40", 4, "ct");
        stack(&root.join("rle"), "1.2.3.40", 4, "ct");
        let ws = Workspace::scan_dicom(&root);
        assert_eq!(ws.images.len(), 2);
        for (e, folder) in ws.images.iter().zip(["raw", "rle"]) {
            let s = e.dicom.as_ref().unwrap();
            assert_eq!(s.folder.as_deref(), Some(folder));
            assert_eq!(s.files.len(), 3);
            assert!(e.issue().is_none());
            assert_eq!(crate::dicom::read(s, |_| {}).unwrap().dims.0, [4, 4, 3]);
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_image_with_no_place_in_space_opens_on_a_grid() {
        use crate::dicom::testdata::{Slice, write};
        let root = tmp("dicom-unplaced");
        std::fs::create_dir_all(&root).unwrap();
        for i in 0..3 {
            write(
                &root.join(format!("{i}.dcm")),
                &Slice {
                    series: "1.2.3.41",
                    instance: 3 - i,
                    placed: false,
                    ..Slice::default()
                },
            );
        }
        let ws = Workspace::scan_dicom(&root);
        let e = &ws.images[0];
        let s = e.dicom.as_ref().unwrap();
        assert!(s.unplaced && e.issue().is_none());
        let v = crate::dicom::read(s, |_| {}).unwrap();
        assert_eq!(v.dims.0, [4, 4, 3]);
        // In instance order: the first slice is instance 1 (pixels 100…).
        assert_eq!(v.data[0], 100.0);
        let o = crate::open::open_entry(&e.path, Some(e), None, false, None, |_| {}).unwrap();
        assert_eq!(o.warnings.len(), 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn dicom_folders_list_series_by_study_and_save_beside_the_folder() {
        use crate::dicom::testdata::{Slice, stack, write};
        let base = tmp("dicom");
        let root = base.join("P0142");
        stack(&root.join("a"), "1.2.3.10", 10, "bold_run");
        stack(&root.join("b"), "1.2.3.2", 2, "t1_mprage_sag");
        // Two echoes in one series become two rows.
        for (i, echo) in [(0, 1), (1, 1), (2, 2), (3, 2)] {
            write(
                &root.join(format!("me_{i}.dcm")),
                &Slice {
                    series: "1.2.3.5",
                    number: 5,
                    description: "gre_me",
                    echo: Some(echo),
                    z: (i % 2) as f64,
                    instance: i + 1,
                    ..Slice::default()
                },
            );
        }
        // Slices in two planes.
        for (i, o) in ["1\\0\\0\\0\\1\\0", "1\\0\\0\\0\\0\\1"]
            .into_iter()
            .enumerate()
        {
            write(
                &root.join(format!("loc_{i}.dcm")),
                &Slice {
                    series: "1.2.3.1",
                    number: 1,
                    description: "localizer",
                    orientation: o,
                    instance: i as i32 + 1,
                    ..Slice::default()
                },
            );
        }
        // Two volumes at the same positions: a 4D run stored slice by slice.
        for i in 0..4 {
            write(
                &root.join(format!("dup_{i}.dcm")),
                &Slice {
                    series: "1.2.3.7",
                    number: 7,
                    description: "two_volumes",
                    z: (i % 2) as f64,
                    instance: i + 1,
                    ..Slice::default()
                },
            );
        }
        write(
            &root.join("rgb.dcm"),
            &Slice {
                series: "1.2.3.9",
                number: 9,
                description: "screenshot",
                color: true,
                ..Slice::default()
            },
        );
        write(
            &root.join("report.dcm"),
            &Slice {
                series: "1.2.3.99",
                image: false,
                ..Slice::default()
            },
        );
        let ws = Workspace::scan_folder(&root);
        assert_eq!(ws.kind, Kind::Dicom);
        assert_eq!(ws.skipped, 1);
        let titles: Vec<&str> = ws.images.iter().map(|e| e.name.stem.as_str()).collect();
        assert_eq!(
            titles,
            // By folder (board Folders 03 A): the root's, then a/, then b/.
            [
                "1 localizer",
                "5 gre_me · E1",
                "5 gre_me · E2",
                "7 two_volumes",
                "9 screenshot",
                "10 bold_run",
                "2 t1_mprage_sag"
            ]
        );
        // The group is the folder; the study stays on the series.
        let groups: Vec<&str> = ws.images.iter().map(|e| e.group.as_str()).collect();
        assert_eq!(groups, ["", "", "", "", "", "a", "b"]);
        assert!(ws.images.iter().all(|e| {
            e.dicom.as_ref().unwrap().study.label() == "STUDY · 2024-03-18 · Brain"
        }));
        let issue = |t: &str| {
            ws.images
                .iter()
                .find(|e| e.name.stem == t)
                .and_then(|e| e.dicom.as_ref().unwrap().issue.as_ref())
                .map(|i| i.word)
        };
        assert_eq!(issue("1 localizer"), Some("MIXED PLANES"));
        assert_eq!(issue("7 two_volumes"), None);
        let run = ws.images.iter().find(|e| e.name.stem == "7 two_volumes").unwrap();
        assert_eq!(run.dicom.as_ref().unwrap().volumes, 2);
        assert_eq!(issue("9 screenshot"), Some("UNSUPPORTED"));
        assert_eq!(issue("2 t1_mprage_sag"), None);
        assert_eq!(issue("5 gre_me · E2"), None);
        let t1 = ws
            .images
            .iter()
            .position(|e| e.name.stem == "2 t1_mprage_sag")
            .unwrap();
        let series = ws.images[t1].dicom.as_ref().unwrap();
        assert_eq!(series.geometry(), "3 SL · 1.0");
        assert_eq!(
            ws.save_target(t1),
            base.join("P0142-voxelbase/002_t1_mprage_sag_desc-voxelbase_dseg.nii.gz")
        );
        // Patient information never reaches anything the interface shows.
        for e in &ws.images {
            let s = e.dicom.as_ref().unwrap();
            for text in [&e.name.stem, &e.group, &s.title, &s.description] {
                assert!(!text.contains("Doe") && !text.contains("Jane"), "{text}");
            }
        }
        // The volume reads, and a save there is found again.
        let volume = crate::dicom::read(series, |_| {}).unwrap();
        assert_eq!(volume.dims, vb_core::Dims([4, 4, 3]));
        touch(&ws.save_target(t1));
        let again = Workspace::scan_folder(&root);
        assert!(again.images[t1].edited().is_some());
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn dicom_in_bids_sourcedata_saves_as_the_subjects_derivative() {
        let root = tmp("dicom-bids");
        touch(&root.join("dataset_description.json"));
        let dicom = root.join("sourcedata/sub-07/ses-2/dicom");
        crate::dicom::testdata::stack(&dicom, "1.2.3.4", 4, "t2 space");
        let ws = Workspace::scan_dicom(&dicom);
        assert_eq!(
            ws.save_target(0),
            root.join("derivatives/voxelbase/sub-07/ses-2/004_t2_space_desc-voxelbase_dseg.nii.gz")
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_freesurfer_folder_lists_mri_once_and_opens_on_t1() {
        let root = tmp("fs-alone");
        for f in [
            "surf/lh.white",
            "mri/aparc+aseg.mgz",
            "mri/brain.mgz",
            "mri/T1.mgz",
            "mri/ribbon.mgz",
        ] {
            touch(&root.join(f));
        }
        let ws = Workspace::scan(&root);
        let mri: Vec<(&str, &str, Class)> = ws
            .images
            .iter()
            .filter(|e| e.path.parent() == Some(root.join("mri").as_path()))
            .map(|e| (e.group.as_str(), e.name.stem.as_str(), e.class))
            .collect();
        assert_eq!(
            mri,
            [
                ("MRI", "T1", Class::Volume),
                ("MRI", "brain", Class::Volume),
                ("MRI", "aparc+aseg", Class::Label),
                ("MRI", "ribbon", Class::Label),
            ]
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_subject_gathers_its_sources() {
        use vb_core::{Affine, Dims, Volume};
        let root = tmp("subjects");
        std::fs::write(
            root.join("dataset_description.json"),
            r#"{ "Name": "mixed", "BIDSVersion": "1.9.0" }"#,
        )
        .unwrap();
        let vol = |spacing: f64| Volume {
            dims: Dims([4, 4, 4]),
            affine: Affine([
                [spacing, 0.0, 0.0, 0.0],
                [0.0, spacing, 0.0, 0.0],
                [0.0, 0.0, spacing, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]),
            data: vec![1.0f32; 64],
        };
        let write = |rel: &str, spacing: f64| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            vb_core::nifti::write_volume(&p, &vol(spacing)).unwrap();
        };
        write("sub-01/anat/sub-01_T2w.nii.gz", 0.8);
        write("sub-01/anat/sub-01_T1w.nii.gz", 1.0);
        write("sub-02/anat/sub-02_T1w.nii.gz", 1.0);
        write(
            "derivatives/fmriprep/sub-02/anat/sub-02_desc-preproc_T1w.nii.gz",
            1.0,
        );
        touch(&root.join("derivatives/voxelbase/sub-02/anat/sub-02_desc-voxelbase_dseg.nii.gz"));
        for f in [
            "surf/lh.white",
            "surf/lh.pial",
            "surf/lh.thickness",
            "mri/T1.mgz",
        ] {
            touch(&root.join("derivatives/freesurfer/sub-01").join(f));
        }
        crate::dicom::testdata::stack(&root.join("sourcedata/sub-01/dicom"), "1.2.3.2", 2, "t1");
        write("extra/phantom_scan.nii.gz", 1.0);
        let mut ws = Workspace::scan(&root);
        // RAW, FREESURFER, pipelines, DICOM, VOXELBASE.
        assert_eq!(ws.sources("01"), [true, true, false, true, false]);
        assert_eq!(ws.sources("02"), [true, false, true, false, true]);
        let fs: Vec<(&str, Class)> = ws
            .images
            .iter()
            .filter(|e| e.source == Source::FreeSurfer)
            .map(|e| (e.name.stem.as_str(), e.class))
            .collect();
        assert_eq!(
            fs,
            [
                ("T1", Class::Volume),
                ("lh.pial", Class::Surface),
                ("lh.white", Class::Surface),
                ("lh.thickness", Class::SurfaceMap)
            ]
        );
        // The finer T2w is the underlay of sub-01 (0.8 mm against 1.0 mm).
        let u = ws.suggest_underlay("01").unwrap();
        assert_eq!(ws.images[u].name.suffix.as_deref(), Some("T2w"));
        // Unassigned until linked by hand; the link is kept.
        let extra = ws.images.iter().position(|e| e.subject.is_empty()).unwrap();
        assert_eq!(ws.groups().last().unwrap().0, "");
        ws.link_subject(extra, "02").unwrap();
        let again = Workspace::scan(&root);
        let e = again
            .images
            .iter()
            .find(|e| e.rel == Path::new("extra/phantom_scan.nii.gz"))
            .unwrap();
        assert_eq!(e.subject, "02");
        assert_eq!(again.subjects(), ["01", "02"]);
        // Opening the dataset opens a subject at its underlay.
        let (_, target) = Workspace::for_input(&root).unwrap();
        assert_eq!(target, root.join("sub-01/anat/sub-01_T2w.nii.gz"));
        assert!(natural_cmp("run-2", "run-10").is_lt());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn other_volume_formats_list_and_open() {
        let root = tmp("formats");
        let ramp: Vec<u8> = (0..12i16).flat_map(|v| v.to_le_bytes()).collect();
        let mut nrrd = b"NRRD0004\ntype: short\ndimension: 3\nspace: RAS\nsizes: 3 2 2\nspace directions: (1,0,0) (0,1,0) (0,0,1)\nencoding: raw\n\n".to_vec();
        nrrd.extend(&ramp);
        std::fs::write(root.join("T1.nrrd"), nrrd).unwrap();
        let head = "type = integer-attribute\nname = DATASET_DIMENSIONS\ncount = 3\n 3 2 2\n\ntype = integer-attribute\nname = DATASET_RANK\ncount = 2\n 3 2\n\ntype = integer-attribute\nname = BRICK_TYPES\ncount = 2\n 1 1\n\ntype = string-attribute\nname = BRICK_LABS\ncount = 12\n'Coef~Tstat~\n\ntype = float-attribute\nname = IJK_TO_DICOM_REAL\ncount = 12\n 1 0 0 0 0 1 0 0 0 0 1 0\n";
        std::fs::write(root.join("stats+orig.HEAD"), head).unwrap();
        let mut brik = ramp.clone();
        brik.extend(ramp.iter().map(|b| b.wrapping_mul(2)));
        std::fs::write(root.join("stats+orig.BRIK"), brik).unwrap();
        let mut vmr = Vec::new();
        for d in [3u16, 2, 2] {
            vmr.extend(d.to_le_bytes());
        }
        vmr.extend(0u8..12);
        std::fs::write(root.join("anat.vmr"), vmr).unwrap();
        touch(&root.join("conn.dconn.nii"));
        crate::cifti::write_test(&root.join("sub.dscalar.nii"), [1.0, 2.0, 3.0]);
        let ws = Workspace::scan(&root);
        let find = |stem: &str| ws.images.iter().find(|e| e.name.stem == stem).unwrap();
        assert_eq!(
            ws.images.len(),
            5,
            "{:?}",
            ws.images.iter().map(|e| &e.name.stem).collect::<Vec<_>>()
        );
        assert_eq!(find("T1").class, Class::Volume);
        assert!(find("T1").issue().is_none());
        assert_eq!(find("stats+orig").class, Class::Series4d);
        assert!(find("anat").issue().is_none());
        assert_eq!(
            find("conn.dconn").issue().map(|i| i.word),
            Some("UNSUPPORTED")
        );
        assert_eq!(find("sub.dscalar").class, Class::SurfaceMap);
        // Opening: NRRD as a volume; the unsupported file says why.
        let t1 = find("T1");
        let doc = crate::open::open_entry(&t1.path, Some(t1), None, false, None, |_| {}).unwrap();
        assert_eq!(doc.viewer.image.dims(), vb_core::Dims([3, 2, 2]));
        let vmr = find("anat");
        let doc = crate::open::open_entry(&vmr.path, Some(vmr), None, false, None, |_| {}).unwrap();
        assert_eq!(doc.viewer.image.dims(), vb_core::Dims([3, 2, 2]));
        let vtc = find("conn.dconn");
        assert!(crate::open::open_entry(&vtc.path, Some(vtc), None, false, None, |_| {}).is_err());
        // The AFNI statistic sub-brick becomes the layer.
        let layer = crate::overlays::Layer::open(&root.join("stats+orig.HEAD")).unwrap();
        assert_eq!(layer.volume.data[1], 2.0);
        assert_eq!(layer.name, "stats+orig");
        let info = crate::fileinfo::describe(Some(&ws), Some(t1), &t1.path, None);
        assert!(
            info.fields
                .iter()
                .any(|f| f.key == "FORMAT" && f.value == "NRRD")
        );
        std::fs::remove_dir_all(&root).ok();
    }
}
