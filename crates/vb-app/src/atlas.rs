//! Brain regions by place (board Pointer): which files are atlases, what
//! they call a point, and where a named region is.
//!
//! An atlas is a label image with a name table, in a space we can match
//! (05″): AFNI `ATLAS_LABEL_TABLE` (in a `.HEAD` or a NIfTI extension), an
//! FSL atlas `.xml` beside the image's folder, a BIDS / TemplateFlow
//! `.tsv`, or a FreeSurfer-style LUT `.txt`. Probability atlases (4D, a
//! region a frame) answer with their candidates above a threshold
//! (05‴, R3). Atlases are never the user's segmentation (05′): they are
//! read only, here, and never reach the label table or the pen.
//!
//! Recognising a file reads its header and the name table beside it,
//! never its voxels (05‴ "读得快"); loading an atlas reads its voxels
//! once and keeps, for a probability atlas, the three most likely
//! regions of each voxel.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vb_core::{Affine, Dims};

/// The space a grid's world coordinates are in (03 A).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Space {
    /// A standard MNI template (any of them: N27, 152 6th gen, 2009c).
    Mni,
    /// Talairach (TT_N27, AFNI +tlrc Talairach atlases).
    Talairach,
    /// This subject's own (scanner) space.
    Native,
    Unknown,
}

impl Space {
    /// The corner mark on the readout (`MNI`, `TAL`, `NATIVE`, `?`).
    pub fn mark(self) -> &'static str {
        match self {
            Space::Mni => "MNI",
            Space::Talairach => "TAL",
            Space::Native => "NATIVE",
            Space::Unknown => "?",
        }
    }

    pub fn standard(self) -> bool {
        matches!(self, Space::Mni | Space::Talairach)
    }
}

/// Hard labels (one integer a voxel) or a probability map per region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Hard,
    Prob,
}

/// What a file is, for the atlas page's chip (05‴).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// Names and a known space: usable.
    Atlas,
    /// A label image in a known space without a name table.
    NoNames,
    /// Names, but the space is not known.
    SpaceUnknown,
    /// Not an atlas (a statistic, an image, a time series).
    Not,
}

impl Verdict {
    /// The chip's words (Chinese, English); probability atlases add 概率.
    pub fn chip(self, kind: Kind) -> (&'static str, &'static str) {
        match (self, kind) {
            (Verdict::Atlas, Kind::Prob) => ("ATLAS · 概率", "ATLAS · PROB"), // i18n: pair
            (Verdict::Atlas, Kind::Hard) => ("ATLAS", "ATLAS"),
            (Verdict::NoNames, _) => ("没名字", "NO NAMES"), // i18n: pair
            (Verdict::SpaceUnknown, _) => ("空间?", "SPACE?"), // i18n: pair
            (Verdict::Not, _) => ("不是", "NOT"), // i18n: pair
        }
    }
}

/// Region names by value (hard) or by frame (probability).
pub type Names = BTreeMap<u32, String>;

/// A file looked at as a possible atlas: its verdict and the reasons.
#[derive(Debug, Clone)]
pub struct Check {
    pub path: PathBuf,
    pub verdict: Verdict,
    pub kind: Kind,
    pub space: Space,
    pub names: Option<Names>,
    /// Where the names came from (`FSL xml`, `AFNI ATLAS_LABEL_TABLE`…).
    pub names_from: String,
    /// Why this space (`space-MNI152…`, `sform 4`, `+tlrc`, a grid).
    pub space_from: String,
    /// A short title for the source column (`HO CORT`, `EZ MPM`).
    pub short: String,
    /// The atlas's own long name when it has one.
    pub title: String,
    pub dims: Dims,
    pub frames: usize,
    pub affine: Affine,
    /// Floating-point voxels (statistics, probabilities).
    pub float: bool,
    /// Why it is not an atlas, for a `Not` verdict.
    pub reason: (String, String),
    /// An FSL summary image or a duplicate at another resolution: listed
    /// but not used unless asked.
    pub variant: bool,
}

impl Check {
    /// Its regions (named values or frames).
    pub fn regions(&self) -> usize {
        self.names.as_ref().map_or(0, |n| n.len())
    }
}

/// File names we look at.
pub fn is_candidate(path: &Path) -> bool {
    let n = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    n.ends_with(".nii")
        || n.ends_with(".nii.gz")
        || n.ends_with(".mgz")
        || n.ends_with(".mgh")
        || (n.ends_with(".head") && n.contains("+tlrc"))
        || (n.ends_with(".head") && n.contains("+orig"))
}

/// Grids of the common MNI templates: (dims, voxel mm).
const MNI_GRIDS: [([u32; 3], f64); 6] = [
    ([91, 109, 91], 2.0),
    ([182, 218, 182], 1.0),
    ([193, 229, 193], 1.0),
    ([97, 115, 97], 2.0),
    ([61, 73, 61], 3.0),
    ([197, 233, 189], 1.0),
];

/// The space a file is in, from its name and header (03 A, 05″).
/// `afni` is the AFNI `TEMPLATE_SPACE` when there is one; `sform` the
/// NIfTI sform code.
pub fn space_of(
    path: &Path,
    afni: Option<&str>,
    sform: Option<i32>,
    dims: Dims,
    affine: &Affine,
) -> (Space, String) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let low = name.to_ascii_lowercase();
    for part in name.split(['_', '.']) {
        for key in ["space-", "tpl-", "atlas-"] {
            if let Some(v) = part.strip_prefix(key) {
                let lv = v.to_ascii_lowercase();
                if lv.starts_with("mni") || lv.starts_with("icbm") {
                    return (Space::Mni, part.to_string());
                }
                if lv.starts_with("tal") {
                    return (Space::Talairach, part.to_string());
                }
                if key == "space-" && (lv == "t1w" || lv == "orig" || lv == "fsnative") {
                    return (Space::Native, part.to_string());
                }
            }
        }
    }
    if let Some(t) = afni {
        let t = t.trim().trim_matches(['\'', '"', '~']).to_ascii_uppercase();
        if t.starts_with("MNI") {
            return (Space::Mni, format!("AFNI {t}"));
        }
        if t.starts_with("TT") || t.starts_with("TLRC") || t.starts_with("TAL") {
            return (Space::Talairach, format!("AFNI {t}"));
        }
        if t == "ORIG" || t == "ACPC" {
            return (Space::Native, format!("AFNI {t}"));
        }
    }
    match sform {
        Some(4) => return (Space::Mni, "sform 4".into()),
        Some(3) => return (Space::Talairach, "sform 3".into()),
        _ => {}
    }
    if low.contains("mni") {
        return (Space::Mni, "MNI".into());
    }
    // The ICBM 2009 templates by their own names (`…_2009b_sym`,
    // `mni_icbm152_…_09c`, BigBrain's `full16_100um_2009b_sym`).
    if let Some(i) = low.find("2009").or_else(|| low.contains("icbm").then(|| low.find("_09")).flatten())
        && low[i..].chars().find(|c| c.is_ascii_alphabetic()).is_some_and(|c| matches!(c, 'a' | 'b' | 'c'))
        && (low.contains("sym") || low.contains("icbm"))
    {
        return (Space::Mni, "ICBM 2009".into());
    }
    if low.contains("icbm") || low.contains("colin27") {
        return (Space::Mni, if low.contains("icbm") { "ICBM" } else { "Colin27" }.into());
    }
    if low.contains("+tlrc") {
        return (Space::Talairach, "+tlrc".into());
    }
    let sp = affine.spacing();
    // The common grids, also finer by a whole factor (the 0.5 and 0.1 mm
    // versions of a 1 mm template).
    for (d, mm) in MNI_GRIDS {
        for k in [1u32, 2, 5, 10] {
            let fine = mm / f64::from(k);
            if dims.0 == d.map(|n| n * k) && sp.iter().all(|s| (s - fine).abs() < 0.01 * fine) {
                return (Space::Mni, format!("{}×{}×{}", dims.0[0], dims.0[1], dims.0[2]));
            }
        }
    }
    if low.contains("+orig") {
        return (Space::Native, "+orig".into());
    }
    (Space::Unknown, String::new())
}

/// NIfTI header facts read here (sform code, datatype, extensions).
struct NiftiFacts {
    dims: Dims,
    frames: usize,
    affine: Affine,
    sform: i32,
    float: bool,
    /// Text of the header extensions (AFNI's XML), lossily decoded.
    ext: String,
}

fn read_nifti_facts(path: &Path) -> Option<NiftiFacts> {
    let h = vb_core::nifti::read_header(path).ok()?;
    let float = matches!(
        h.datatype,
        vb_core::nifti::DataType::F32 | vb_core::nifti::DataType::F64
    ) || (h.scl_slope != 0.0 && h.scl_slope != 1.0 && h.scl_slope.is_finite());
    // The extensions lie between the header and the voxels.
    let start = if h.version == 2 { 544 } else { 348 } + 4;
    let end = (h.vox_offset as usize).max(start);
    let mut ext = String::new();
    if end > start && end - start < 8 << 20 {
        let gz = path.to_string_lossy().to_ascii_lowercase().ends_with(".gz");
        let file = std::fs::File::open(path).ok()?;
        let mut r: Box<dyn Read> = if gz {
            Box::new(flate2::read::MultiGzDecoder::new(std::io::BufReader::new(file)))
        } else {
            Box::new(std::io::BufReader::new(file))
        };
        let mut b = vec![0u8; end];
        if r.read_exact(&mut b).is_ok() {
            ext = String::from_utf8_lossy(&b[start..]).into_owned();
        }
    }
    Some(NiftiFacts {
        dims: h.dims,
        frames: h.frames.max(1) as usize,
        affine: h.affine,
        sform: h.sform_code,
        float,
        ext,
    })
}

/// Undo the escapes AFNI's XML uses inside attribute strings.
fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("\\\"", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The value of `key="…"` in `s` after `from`.
fn attr<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let i = s.find(&format!("{key}=\""))? + key.len() + 2;
    let j = s[i..].find('"')? + i;
    Some(&s[i..j])
}

/// AFNI's `ATLAS_LABEL_TABLE` (`<ATLAS_POINT STRUCT="…" VAL="…"/>`) or
/// `VALUE_LABEL_DTABLE` (`"1" "name"` pairs).
pub fn parse_afni_labels(text: &str) -> Option<Names> {
    let t = unescape(text);
    let mut names = Names::new();
    for point in t.split("<ATLAS_POINT").skip(1) {
        let block = point.split("/>").next().unwrap_or(point);
        if let (Some(s), Some(v)) = (attr(block, "STRUCT"), attr(block, "VAL"))
            && let Ok(v) = v.trim().parse::<u32>()
            && v > 0
        {
            names.insert(v, s.trim().to_string());
        }
    }
    if names.is_empty()
        && let Some(i) = t.find("VALUE_LABEL_DTABLE")
    {
        let body = &t[i..];
        let body = body.split_once('>').map_or(body, |(_, b)| b);
        let body = body.split("</").next().unwrap_or(body);
        let quoted: Vec<&str> = body.split('"').skip(1).step_by(2).collect();
        for pair in quoted.as_chunks::<2>().0 {
            if let Ok(v) = pair[0].trim().parse::<u32>()
                && v > 0
            {
                names.insert(v, pair[1].trim().to_string());
            }
        }
    }
    (!names.is_empty()).then_some(names)
}

/// The AFNI attribute `name` from a `.HEAD` or a NIfTI extension.
fn afni_attr(text: &str, name: &str) -> Option<String> {
    let i = text.find(&format!("name = {name}"))
        .or_else(|| text.find(&format!("atr_name=\"{name}\"")))?;
    let rest = &text[i..];
    if rest.starts_with("name =") {
        // .HEAD: name = X / count = n / 'value~
        let q = rest.find('\'')? + 1;
        let body = &rest[q..];
        let end = body.find('~').unwrap_or(body.len());
        Some(body[..end].to_string())
    } else {
        let gt = rest.find('>')? + 1;
        let body = &rest[gt..];
        let end = body.find("</AFNI_atr>").unwrap_or(body.len());
        Some(body[..end].trim().trim_matches('"').to_string())
    }
}

/// An FSL atlas description: the atlas's name and type and the images it
/// names.
#[derive(Debug, Clone)]
struct FslXml {
    name: String,
    short: String,
    prob: bool,
    label_type: bool,
    images: Vec<String>,
    summaries: Vec<String>,
    labels: Vec<(u32, String)>,
}

fn tag<'a>(s: &'a str, t: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let open = format!("<{t}>");
    let close = format!("</{t}>");
    let mut rest = s;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        let Some(j) = after.find(&close) else { break };
        out.push(after[..j].trim());
        rest = &after[j + close.len()..];
    }
    out
}

fn parse_fsl_xml(text: &str) -> Option<FslXml> {
    if !text.contains("<atlas") {
        return None;
    }
    let kind = tag(text, "type").first().map(|s| s.to_ascii_lowercase());
    let mut labels = Vec::new();
    for l in text.split("<label").skip(1) {
        let Some(index) = attr(l, "index").and_then(|v| v.parse::<u32>().ok()) else {
            continue;
        };
        let Some(gt) = l.find('>') else { continue };
        let Some(end) = l.find("</label>") else { continue };
        labels.push((index, unescape(l[gt + 1..end].trim())));
    }
    Some(FslXml {
        name: tag(text, "name").first().map(|s| unescape(s)).unwrap_or_default(),
        short: tag(text, "shortname").first().map(|s| unescape(s)).unwrap_or_default(),
        prob: kind.as_deref() == Some("probabilistic"),
        label_type: kind.as_deref() == Some("label"),
        images: tag(text, "imagefile").iter().map(|s| s.to_string()).collect(),
        summaries: tag(text, "summaryimagefile").iter().map(|s| s.to_string()).collect(),
        labels,
    })
}

/// The FSL `.xml` naming `path` (in the folder above the image's), with
/// whether the image is its probability image.
fn fsl_names(path: &Path) -> Option<(FslXml, Kind, bool)> {
    let dir = path.parent()?;
    let up = dir.parent()?;
    let sub = dir.file_name()?.to_string_lossy().into_owned();
    let stem = crate::names::stem(&path.file_name()?.to_string_lossy()).to_string();
    let want = format!("/{sub}/{stem}");
    for e in std::fs::read_dir(up).ok()?.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "xml") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let Some(x) = parse_fsl_xml(&text) else { continue };
        let image = x.images.contains(&want);
        let summary = x.summaries.contains(&want);
        if !image && !summary {
            continue;
        }
        let kind = if image && x.prob { Kind::Prob } else { Kind::Hard };
        // The summary of a probabilistic atlas, or a 1 mm copy of a 2 mm
        // one: a variant.
        let variant = (summary && !image) || (x.images.len() > 1 && !want.contains("2mm") && want.contains("1mm"));
        return Some((x, kind, variant));
    }
    None
}

/// A `.tsv` (BIDS / TemplateFlow `index name`) or LUT `.txt` (`id name r
/// g b a`) beside the image: same stem, or the dseg / atlas stem.
/// The names in the table beside a label image (`_dseg.tsv`, a LUT),
/// as an atlas would read them.
pub fn table_names(path: &Path) -> Option<Names> {
    side_table(path).map(|(n, _)| n)
}

fn side_table(path: &Path) -> Option<(Names, String)> {
    let dir = path.parent()?;
    let file = path.file_name()?.to_string_lossy().into_owned();
    let stem = crate::names::stem(&file).to_string();
    let mut tries = vec![format!("{stem}.tsv"), format!("{stem}.txt"), format!("{stem}_lut.txt")];
    // TemplateFlow: tpl-X_res-2_atlas-Y_desc-Z_dseg.nii.gz → tpl-X_atlas-Y_desc-Z_dseg.tsv
    let without_res: Vec<&str> = stem
        .split('_')
        .filter(|p| !p.starts_with("res-") && !p.starts_with("space-"))
        .collect();
    tries.push(format!("{}.tsv", without_res.join("_")));
    // …and TemplateFlow's one table for every desc- threshold:
    // tpl-X_res-2_atlas-HOCPA_desc-th25_dseg → tpl-X_atlas-HOCPA_dseg.tsv.
    let without_desc: Vec<&str> = without_res.iter().copied().filter(|p| !p.starts_with("desc-")).collect();
    if without_desc.len() < without_res.len() {
        tries.push(format!("{}.tsv", without_desc.join("_")));
    }
    for t in tries {
        let p = dir.join(&t);
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let names = parse_table(&text);
        if !names.is_empty() {
            let from = if t.ends_with(".tsv") { "tsv" } else { "LUT" };
            return Some((names, format!("{from} · {t}")));
        }
    }
    None
}

/// FreeSurfer's names for `aseg`, `aparc+aseg`, `aparc.DKTatlas+aseg`
/// and `wmparc` (05″: by convention, from its name): the subcortical
/// labels of FreeSurferColorLUT and the Desikan-Killiany cortex
/// (1000 + i left, 2000 + i right; white matter 3000 / 4000).
pub fn freesurfer_names(path: &Path) -> Option<Names> {
    let n = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    // ribbon: 2/41 white matter, 3/42 cortex; SynthSeg writes the same LUT.
    if !["aseg", "aparc", "wmparc", "ribbon", "synthseg"].iter().any(|k| n.contains(k)) {
        return None;
    }
    let mut out: Names = FS_ASEG.iter().map(|&(k, v)| (k, v.to_string())).collect();
    for (i, name) in FS_DK.iter().enumerate() {
        let i = i as u32 + 1;
        out.insert(1000 + i, format!("ctx-lh-{name}"));
        out.insert(2000 + i, format!("ctx-rh-{name}"));
        if n.contains("wmparc") {
            out.insert(3000 + i, format!("wm-lh-{name}"));
            out.insert(4000 + i, format!("wm-rh-{name}"));
        }
    }
    Some(out)
}

const FS_ASEG: [(u32, &str); 45] = [
    (2, "Left-Cerebral-White-Matter"),
    (3, "Left-Cerebral-Cortex"),
    (4, "Left-Lateral-Ventricle"),
    (5, "Left-Inf-Lat-Vent"),
    (7, "Left-Cerebellum-White-Matter"),
    (8, "Left-Cerebellum-Cortex"),
    (10, "Left-Thalamus"),
    (11, "Left-Caudate"),
    (12, "Left-Putamen"),
    (13, "Left-Pallidum"),
    (14, "3rd-Ventricle"),
    (15, "4th-Ventricle"),
    (16, "Brain-Stem"),
    (17, "Left-Hippocampus"),
    (18, "Left-Amygdala"),
    (24, "CSF"),
    (26, "Left-Accumbens-area"),
    (28, "Left-VentralDC"),
    (30, "Left-vessel"),
    (31, "Left-choroid-plexus"),
    (41, "Right-Cerebral-White-Matter"),
    (42, "Right-Cerebral-Cortex"),
    (43, "Right-Lateral-Ventricle"),
    (44, "Right-Inf-Lat-Vent"),
    (46, "Right-Cerebellum-White-Matter"),
    (47, "Right-Cerebellum-Cortex"),
    (49, "Right-Thalamus"),
    (50, "Right-Caudate"),
    (51, "Right-Putamen"),
    (52, "Right-Pallidum"),
    (53, "Right-Hippocampus"),
    (54, "Right-Amygdala"),
    (58, "Right-Accumbens-area"),
    (60, "Right-VentralDC"),
    (62, "Right-vessel"),
    (63, "Right-choroid-plexus"),
    (72, "5th-Ventricle"),
    (77, "WM-hypointensities"),
    (85, "Optic-Chiasm"),
    (251, "CC_Posterior"),
    (252, "CC_Mid_Posterior"),
    (253, "CC_Central"),
    (254, "CC_Mid_Anterior"),
    (255, "CC_Anterior"),
    (5001, "Left-UnsegmentedWhiteMatter"),
];

/// Desikan-Killiany cortical names, 1–35.
const FS_DK: [&str; 35] = [
    "bankssts",
    "caudalanteriorcingulate",
    "caudalmiddlefrontal",
    "corpuscallosum",
    "cuneus",
    "entorhinal",
    "fusiform",
    "inferiorparietal",
    "inferiortemporal",
    "isthmuscingulate",
    "lateraloccipital",
    "lateralorbitofrontal",
    "lingual",
    "medialorbitofrontal",
    "middletemporal",
    "parahippocampal",
    "paracentral",
    "parsopercularis",
    "parsorbitalis",
    "parstriangularis",
    "pericalcarine",
    "postcentral",
    "posteriorcingulate",
    "precentral",
    "precuneus",
    "rostralanteriorcingulate",
    "rostralmiddlefrontal",
    "superiorfrontal",
    "superiorparietal",
    "superiortemporal",
    "supramarginal",
    "frontalpole",
    "temporalpole",
    "transversetemporal",
    "insula",
];

/// `index name …` rows (tab- or space-separated, a header allowed).
pub fn parse_table(text: &str) -> Names {
    let mut names = Names::new();
    let mut header: Option<(usize, usize)> = None;
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = if line.contains('\t') {
            line.split('\t').map(str::trim).collect()
        } else {
            line.split_whitespace().collect()
        };
        if i == 0 || header.is_none() && cols.first().is_some_and(|c| c.parse::<u32>().is_err()) {
            if let (Some(a), Some(b)) = (
                cols.iter().position(|c| c.eq_ignore_ascii_case("index")),
                cols.iter().position(|c| c.eq_ignore_ascii_case("name")),
            ) {
                header = Some((a, b));
                continue;
            }
            if cols.first().is_some_and(|c| c.parse::<u32>().is_err()) {
                continue;
            }
        }
        let (a, b) = header.unwrap_or((0, 1));
        if let (Some(v), Some(n)) = (cols.get(a).and_then(|v| v.parse::<u32>().ok()), cols.get(b))
            && v > 0
            && !n.is_empty()
        {
            names.insert(v, n.to_string());
        }
    }
    names
}

/// Names that are not regions (value 0's name, FSL's unclassified).
fn not_a_region(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    matches!(n.as_str(), "unknown" | "unclassified" | "background" | "*" | "???" | "")
}

/// A short source name for the source column (≤ 10 characters, caps).
fn short_title(path: &Path, title: &str, short: &str) -> String {
    if !short.is_empty() && short.len() <= 10 {
        return short.to_ascii_uppercase();
    }
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = crate::names::stem(&file);
    let stem = stem.split('+').next().unwrap_or(stem);
    let low = stem.to_ascii_lowercase();
    let known = [
        ("atlas-hocpa", "HO CORT"),
        ("atlas-hospa", "HO SUB"),
        ("harvardoxford-cort", "HO CORT"),
        ("harvardoxford-sub", "HO SUB"),
        ("juelich", "JUELICH"),
        ("julich", "JULICH"),
        ("caez_mpm", "EZ MPM"),
        ("caez_ml", "EZ ML"),
        ("caez_gw", "EZ GW"),
        ("caez_lr", "EZ LR"),
        ("schaefer", "SCHAEFER"),
        ("aal", "AAL"),
        ("glasser", "GLASSER"),
        ("bn_atlas", "BN 246"),
        ("brodmann", "BRODMANN"),
        ("talairach", "TAL"),
        ("destrieux", "DESTRIEUX"),
        ("aparc.a2009s", "DESTRIEUX"),
        ("aparc+aseg", "APARC"),
        ("aseg", "ASEG"),
        ("jhu", "JHU"),
        ("cerebellum", "CEREB"),
        ("thalamus", "THALAMUS"),
        ("striatum", "STRIATUM"),
    ];
    if let Some((_, s)) = known.iter().find(|(k, _)| low.contains(k)) {
        return s.to_string();
    }
    let _ = title;
    let mut s: String = stem
        .split(['_', '-', '.'])
        .find(|p| !p.starts_with("tpl") && !p.starts_with("sub") && p.len() > 1)
        .unwrap_or(stem)
        .to_ascii_uppercase();
    s.truncate(10);
    s
}

/// What tells apart atlases that share a short name (LayersTidy 01): for
/// each file name, the first part where it differs from the others of its
/// name, its leading number if it has one (`400Parcels7Networks` → `400`);
/// empty for a name no other file shares.
pub fn tell_apart(names: &[String], files: &[String]) -> Vec<String> {
    let parts = |f: &str| -> Vec<String> {
        crate::names::stem(f)
            .split(['_', '-', '.', '+'])
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect()
    };
    let split: Vec<Vec<String>> = files.iter().map(|f| parts(f)).collect();
    (0..names.len())
        .map(|i| {
            let same: Vec<usize> = (0..names.len())
                .filter(|&j| j != i && names[j] == names[i])
                .collect();
            if same.is_empty() {
                return String::new();
            }
            let mine = &split[i];
            let Some(part) = mine
                .iter()
                .enumerate()
                .find(|(k, p)| same.iter().any(|&j| split[j].get(*k) != Some(*p)))
                .map(|(_, p)| p)
            else {
                return (same.iter().filter(|&&j| j < i).count() + 1).to_string();
            };
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            if digits.is_empty() {
                let mut t = part.to_ascii_uppercase();
                t.truncate(8);
                t
            } else {
                digits
            }
        })
        .collect()
}

/// Look at `path` as a possible atlas (header and name tables only).
pub fn check(path: &Path) -> Check {
    let not = |zh: &str, en: &str| (zh.to_string(), en.to_string());
    let mut c = Check {
        path: path.to_path_buf(),
        verdict: Verdict::Not,
        kind: Kind::Hard,
        space: Space::Unknown,
        names: None,
        names_from: String::new(),
        space_from: String::new(),
        short: String::new(),
        title: String::new(),
        dims: Dims([0; 3]),
        frames: 0,
        affine: Affine::IDENTITY,
        float: false,
        reason: not("读不了", "Cannot be read"), // i18n: pair
        variant: false,
    };
    let lower = path.to_string_lossy().to_ascii_lowercase();
    let mut afni_space = None;
    let mut sform = None;
    if lower.ends_with(".head") {
        let Ok(h) = vb_core::volfmt::read_header(path) else { return c };
        let text = std::fs::read_to_string(path).unwrap_or_default();
        c.dims = h.dims;
        c.frames = h.frames;
        c.affine = h.affine;
        c.float = text.contains("BRICK_TYPES") && afni_attr(&text, "BRICK_TYPES").is_none_or(|t| t.contains('3') || t.contains('4'))
            && !text.contains("ATLAS_LABEL_TABLE");
        afni_space = afni_attr(&text, "TEMPLATE_SPACE");
        if let Some(t) = afni_attr(&text, "ATLAS_LABEL_TABLE").or_else(|| afni_attr(&text, "VALUE_LABEL_DTABLE"))
            && let Some(n) = parse_afni_labels(&t)
        {
            c.names = Some(n);
            c.names_from = "AFNI ATLAS_LABEL_TABLE".into();
        }
    } else if lower.ends_with(".mgz") || lower.ends_with(".mgh") {
        let Ok(h) = vb_core::volfmt::read_header(path) else {
            return c;
        };
        c.dims = h.dims;
        c.frames = h.frames;
        c.affine = h.affine;
    } else {
        let Some(f) = read_nifti_facts(path) else { return c };
        c.dims = f.dims;
        c.frames = f.frames;
        c.affine = f.affine;
        c.float = f.float;
        sform = Some(f.sform);
        if !f.ext.is_empty() {
            afni_space = afni_attr(&f.ext, "TEMPLATE_SPACE");
            if let Some(n) = parse_afni_labels(&f.ext) {
                c.names = Some(n);
                c.names_from = if f.ext.contains("ATLAS_LABEL_TABLE") {
                    "AFNI ATLAS_LABEL_TABLE".into()
                } else {
                    "AFNI VALUE_LABEL_DTABLE".into()
                };
            }
        }
    }
    let mut fsl_space = false;
    if c.names.is_none() {
        if let Some((x, kind, variant)) = fsl_names(path) {
            let shift = if kind == Kind::Hard && !x.label_type { 1 } else { 0 };
            let names: Names = x
                .labels
                .iter()
                .filter(|(_, n)| !not_a_region(n))
                .map(|(i, n)| (i + shift, n.clone()))
                .collect();
            c.title = x.name.clone();
            c.short = short_title(path, &x.name, &x.short);
            c.kind = kind;
            c.variant = variant;
            c.names_from = format!("FSL xml · {}", names.len());
            c.names = Some(names);
            fsl_space = true;
        } else if let Some((n, from)) = side_table(path) {
            c.names = Some(n);
            c.names_from = from;
        } else if let Some(n) = freesurfer_names(path) {
            c.names = Some(n);
            c.names_from = "FreeSurferColorLUT".into();
            c.title = "FreeSurfer".into();
        }
    }
    if let Some(n) = c.names.as_mut() {
        n.retain(|_, name| !not_a_region(name));
    }
    let (space, from) = space_of(path, afni_space.as_deref(), sform, c.dims, &c.affine);
    c.space = space;
    c.space_from = from;
    if fsl_space && c.space == Space::Unknown {
        c.space = Space::Mni;
        c.space_from = "FSL xml".into();
    }
    if c.short.is_empty() {
        c.short = short_title(path, &c.title, "");
    }
    // A 4D file with a name per frame is a probability atlas.
    if c.frames > 1 && c.kind == Kind::Hard {
        match &c.names {
            Some(n) if c.float || n.len() + 1 >= c.frames => {
                c.kind = Kind::Prob;
                // Frames count from 0; tables give them from 1 or 0.
                if n.keys().next() == Some(&1) && n.len() == c.frames {
                    let shifted: Names = n.iter().map(|(k, v)| (k - 1, v.clone())).collect();
                    c.names = Some(shifted);
                }
            }
            _ => {
                c.verdict = Verdict::Not;
                c.reason = not("4D、没有名字表（时间序列或多张统计图）", "4D without names (a time series or several maps)"); // i18n: pair
                return c;
            }
        }
    }
    c.verdict = match (&c.names, c.space) {
        (Some(_), Space::Unknown) => Verdict::SpaceUnknown,
        (Some(_), _) => Verdict::Atlas,
        (None, _) if c.float => {
            c.reason = not("浮点、没有名字表（统计图或影像）", "Floating point, no names (a map or an image)"); // i18n: pair
            Verdict::Not
        }
        (None, Space::Unknown) => {
            c.reason = not("没有名字表、空间认不出", "No names, unknown space"); // i18n: pair
            Verdict::Not
        }
        (None, _) => Verdict::NoNames,
    };
    c
}

/// What a source says at a point.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// Regions here, most likely first (one for a hard atlas).
    Here(Vec<Hit>),
    /// Nothing here, but a region within reach: (region, mm).
    Near(Hit, f64),
    /// A probability atlas whose best guess is under the threshold.
    Below,
    /// Outside every region (or outside the atlas's grid).
    Outside,
}

/// A region named at a point.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// Value (hard) or frame + 1 (probability): the region's key.
    pub key: u32,
    /// The full name, as the atlas has it (R1: names are data).
    pub name: String,
    /// Probability 0–1 (probability atlases).
    pub p: Option<f32>,
    /// Side from the coordinate when the atlas has none of its own (R2).
    pub side: Option<char>,
}

/// The probability threshold (05‴): at least `min`, `candidates` at most.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Threshold {
    pub min: f32,
    pub candidates: u8,
}

impl Default for Threshold {
    fn default() -> Self {
        Self {
            min: 0.15,
            candidates: 2,
        }
    }
}

/// How far a region may be and still be named as near (02′).
pub const NEAR_MM: f64 = 5.0;

/// Voxels of an atlas.
enum Data {
    Hard(Vec<u16>),
    /// The three most likely frames of each voxel and their
    /// probabilities in hundredths, best first (0 = none).
    Prob { frame: Vec<[u16; 3]>, p: Vec<[u8; 3]> },
}

/// A box in world mm: (low corner, high corner).
pub type Box3 = ([f64; 3], [f64; 3]);

/// An atlas read into memory.
pub struct Atlas {
    pub check: Check,
    inv: Affine,
    data: Data,
    /// Names carry no side of their own: L / R from x (R2).
    sided_by_x: bool,
    /// Innermost voxel of each region (computed on first ask).
    inner: std::sync::Mutex<BTreeMap<u32, Option<[f64; 3]>>>,
    /// Each region's box in world mm (computed on first ask).
    boxes: std::sync::Mutex<BTreeMap<u32, Option<Box3>>>,
}

/// A name says its side.
fn has_side(name: &str) -> bool {
    crate::names::region(name).side.is_some()
}

impl Atlas {
    /// Read the voxels of a recognised atlas.
    pub fn load(check: &Check) -> Result<Atlas, String> {
        let names = check.names.clone().unwrap_or_default();
        let inv = check
            .affine
            .inverse()
            .ok_or_else(|| "singular affine".to_string())?;
        let n = check.dims.len();
        let data = match check.kind {
            Kind::Hard => {
                let v = crate::volumes::read_frame(&check.path, 0)?;
                Data::Hard(v.data.iter().map(|&x| x.round().clamp(0.0, 65535.0) as u16).collect())
            }
            Kind::Prob => {
                let mut frame = vec![[0u16; 3]; n];
                let mut p = vec![[0u8; 3]; n];
                // Percent or fraction: decided by the first frame with data.
                let mut scale: Option<f32> = None;
                for k in 0..check.frames {
                    let v = crate::volumes::read_frame(&check.path, k)?;
                    let s = *scale.get_or_insert_with(|| {
                        let max = v.data.iter().cloned().fold(0.0f32, f32::max);
                        if max > 1.5 { 1.0 } else { 100.0 }
                    });
                    for (i, &x) in v.data.iter().enumerate() {
                        let q = (x * s).round().clamp(0.0, 100.0) as u8;
                        if q == 0 {
                            continue;
                        }
                        let (f, pp) = (&mut frame[i], &mut p[i]);
                        if q > pp[2] {
                            let mut j = 2;
                            while j > 0 && q > pp[j - 1] {
                                pp[j] = pp[j - 1];
                                f[j] = f[j - 1];
                                j -= 1;
                            }
                            pp[j] = q;
                            f[j] = k as u16;
                        }
                    }
                }
                Data::Prob { frame, p }
            }
        };
        let sided = names.values().filter(|n| has_side(n)).count();
        Ok(Atlas {
            check: check.clone(),
            inv,
            data,
            sided_by_x: sided * 2 < names.len().max(1),
            inner: Default::default(),
            boxes: Default::default(),
        })
    }

    pub fn names(&self) -> &Names {
        static EMPTY: Names = BTreeMap::new();
        self.check.names.as_ref().unwrap_or(&EMPTY)
    }

    fn name_of(&self, key: u32) -> Option<&str> {
        let n = self.names();
        match self.data {
            Data::Hard(_) => n.get(&key).map(String::as_str),
            Data::Prob { .. } => n.get(&(key - 1)).map(String::as_str),
        }
    }

    fn index(&self, w: [f64; 3]) -> Option<usize> {
        let v = self.inv.apply(w);
        let d = self.check.dims.0;
        let i = [0, 1, 2].map(|a| v[a].round() as i64);
        (0..3)
            .all(|a| i[a] >= 0 && i[a] < d[a] as i64)
            .then(|| (i[0] + d[0] as i64 * (i[1] + d[1] as i64 * i[2])) as usize)
    }

    fn side(&self, w: [f64; 3]) -> Option<char> {
        self.sided_by_x.then_some(if w[0] < 0.0 { 'L' } else { 'R' })
    }

    /// The regions at voxel `i`, most likely first, under `th`.
    fn hits_at(&self, i: usize, th: Threshold, w: [f64; 3]) -> Result<Vec<Hit>, bool> {
        match &self.data {
            Data::Hard(d) => {
                let k = d[i] as u32;
                match self.name_of(k) {
                    Some(n) if k > 0 => Ok(vec![Hit {
                        key: k,
                        name: n.to_string(),
                        p: None,
                        side: self.side(w),
                    }]),
                    _ => Err(false),
                }
            }
            Data::Prob { frame, p } => {
                let (f, q) = (frame[i], p[i]);
                if q[0] == 0 {
                    return Err(false);
                }
                let min = (th.min * 100.0).round() as u8;
                let hits: Vec<Hit> = (0..3)
                    .take(th.candidates.max(1) as usize)
                    .filter(|&j| q[j] > 0 && q[j] >= min.max(1))
                    .filter_map(|j| {
                        let key = f[j] as u32 + 1;
                        self.name_of(key).map(|n| Hit {
                            key,
                            name: n.to_string(),
                            p: Some(q[j] as f32 / 100.0),
                            side: self.side(w),
                        })
                    })
                    .collect();
                if hits.is_empty() { Err(true) } else { Ok(hits) }
            }
        }
    }

    /// What this atlas calls world point `w` (in its own space).
    pub fn answer(&self, w: [f64; 3], th: Threshold) -> Answer {
        let Some(i) = self.index(w) else { return Answer::Outside };
        match self.hits_at(i, th, w) {
            Ok(h) => Answer::Here(h),
            Err(below) => match self.nearest(w, th, NEAR_MM) {
                Some((h, d)) => Answer::Near(h, d),
                None if below => Answer::Below,
                None => Answer::Outside,
            },
        }
    }

    /// The region key at `w`, for outlines (the best guess above the
    /// threshold).
    pub fn key_at(&self, w: [f64; 3], th: Threshold) -> Option<u32> {
        let i = self.index(w)?;
        match &self.data {
            Data::Hard(d) => Some(d[i] as u32).filter(|&k| k > 0),
            Data::Prob { frame, p } => {
                let min = ((th.min * 100.0).round() as u8).max(1);
                (p[i][0] >= min).then(|| frame[i][0] as u32 + 1)
            }
        }
    }

    /// The closest region within `mm` of `w`.
    pub fn nearest(&self, w: [f64; 3], th: Threshold, mm: f64) -> Option<(Hit, f64)> {
        let sp = self.check.affine.spacing();
        let step = sp.iter().cloned().fold(f64::INFINITY, f64::min).max(0.5);
        let r = (mm / step).ceil() as i64;
        let mut best: Option<(Hit, f64)> = None;
        for dz in -r..=r {
            for dy in -r..=r {
                for dx in -r..=r {
                    let d = ((dx * dx + dy * dy + dz * dz) as f64).sqrt() * step;
                    if d > mm || d == 0.0 || best.as_ref().is_some_and(|b| b.1 <= d) {
                        continue;
                    }
                    let q = [w[0] + dx as f64 * step, w[1] + dy as f64 * step, w[2] + dz as f64 * step];
                    if let Some(i) = self.index(q)
                        && let Ok(mut h) = self.hits_at(i, th, q)
                    {
                        best = Some((h.remove(0), d));
                    }
                }
            }
        }
        best
    }

    /// Every region: (key, name).
    pub fn regions(&self) -> Vec<(u32, String)> {
        let shift = matches!(self.data, Data::Prob { .. }) as u32;
        self.names().iter().map(|(k, n)| (k + shift, n.clone())).collect()
    }

    /// Voxel centres (world) of region `key`, with `x_sign` limiting to
    /// one side (−1 left, +1 right, 0 both).
    fn voxels_of(&self, key: u32) -> Vec<usize> {
        match &self.data {
            Data::Hard(d) => d.iter().enumerate().filter(|(_, k)| **k as u32 == key).map(|(i, _)| i).collect(),
            Data::Prob { frame, p } => frame
                .iter()
                .zip(p)
                .enumerate()
                .filter(|(_, (f, q))| f[0] as u32 + 1 == key && q[0] >= 25)
                .map(|(i, _)| i)
                .collect(),
        }
    }

    fn world_of(&self, i: usize) -> [f64; 3] {
        let d = self.check.dims.0.map(|x| x as usize);
        let v = [(i % d[0]) as f64, ((i / d[0]) % d[1]) as f64, (i / (d[0] * d[1])) as f64];
        self.check.affine.apply(v)
    }

    /// The region's innermost point on one side (−1 left, +1 right, 0
    /// either): the voxel furthest from its edge, not its centre of mass,
    /// which a curved region may not contain (04 A).
    pub fn innermost(&self, key: u32, side: i8) -> Option<[f64; 3]> {
        if let Some(v) = self.inner.lock().ok()?.get(&(key * 4 + (side + 1) as u32)) {
            return *v;
        }
        let d = self.check.dims.0.map(|x| x as usize);
        let all = self.voxels_of(key);
        let set: Vec<usize> = all
            .into_iter()
            .filter(|&i| {
                let x = self.world_of(i)[0];
                side == 0 || (side < 0 && x < 0.0) || (side > 0 && x >= 0.0)
            })
            .collect();
        let found = if set.is_empty() {
            None
        } else {
            // Distance (in steps) to the edge by repeated erosion.
            let n = d[0] * d[1] * d[2];
            let mut inside = vec![false; n];
            for &i in &set {
                inside[i] = true;
            }
            let mut last = set.clone();
            let mut current = set;
            loop {
                let next: Vec<usize> = current
                    .iter()
                    .copied()
                    .filter(|&i| {
                        let (x, y, z) = (i % d[0], (i / d[0]) % d[1], i / (d[0] * d[1]));
                        let ok = |c: usize, lim: usize, dd: isize| {
                            let t = c as isize + dd;
                            t >= 0 && (t as usize) < lim
                        };
                        [(-1isize, 0isize, 0isize), (1, 0, 0), (0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1)]
                            .iter()
                            .all(|&(a, b, cc)| {
                                ok(x, d[0], a) && ok(y, d[1], b) && ok(z, d[2], cc) && {
                                    let j = ((x as isize + a) + d[0] as isize * ((y as isize + b) + d[1] as isize * (z as isize + cc))) as usize;
                                    inside[j]
                                }
                            })
                    })
                    .collect();
                if next.is_empty() {
                    break;
                }
                for &i in &current {
                    inside[i] = false;
                }
                for &i in &next {
                    inside[i] = true;
                }
                last = next.clone();
                current = next;
            }
            // The middle one of the last layer standing.
            let c = last.iter().fold([0.0; 3], |s, &i| {
                let w = self.world_of(i);
                [s[0] + w[0], s[1] + w[1], s[2] + w[2]]
            });
            let m = c.map(|x| x / last.len() as f64);
            last.iter()
                .map(|&i| self.world_of(i))
                .min_by(|a, b| {
                    let da = (0..3).map(|k| (a[k] - m[k]).powi(2)).sum::<f64>();
                    let db = (0..3).map(|k| (b[k] - m[k]).powi(2)).sum::<f64>();
                    da.total_cmp(&db)
                })
        };
        if let Ok(mut m) = self.inner.lock() {
            m.insert(key * 4 + (side + 1) as u32, found);
        }
        found
    }

    /// The box around region `key` in world mm (every voxel that may
    /// draw it), for drawing its edge only where it can be.
    pub fn bounds(&self, key: u32) -> Option<Box3> {
        if let Some(b) = self.boxes.lock().ok()?.get(&key) {
            return *b;
        }
        let idx: Vec<usize> = match &self.data {
            Data::Hard(d) => d
                .iter()
                .enumerate()
                .filter(|(_, k)| **k as u32 == key)
                .map(|(i, _)| i)
                .collect(),
            Data::Prob { frame, p } => frame
                .iter()
                .zip(p)
                .enumerate()
                .filter(|(_, (f, q))| f[0] as u32 + 1 == key && q[0] > 0)
                .map(|(i, _)| i)
                .collect(),
        };
        let half = self.check.affine.spacing().map(|s| s / 2.0 + 0.01);
        let b = idx.iter().fold(None, |acc: Option<Box3>, &i| {
            let w = self.world_of(i);
            Some(match acc {
                None => (w, w),
                Some((lo, hi)) => (
                    [0, 1, 2].map(|a| lo[a].min(w[a])),
                    [0, 1, 2].map(|a| hi[a].max(w[a])),
                ),
            })
        });
        let b = b.map(|(lo, hi)| {
            (
                [0, 1, 2].map(|a| lo[a] - half[a]),
                [0, 1, 2].map(|a| hi[a] + half[a]),
            )
        });
        if let Ok(mut m) = self.boxes.lock() {
            m.insert(key, b);
        }
        b
    }

    /// Every voxel of region `key`, in the atlas's world (for copying a
    /// region into the user's segmentation).
    pub fn points(&self, key: u32, th: Threshold) -> Vec<[f64; 3]> {
        let min = ((th.min * 100.0).round() as u8).max(1);
        let idx: Vec<usize> = match &self.data {
            Data::Hard(d) => d
                .iter()
                .enumerate()
                .filter(|(_, k)| **k as u32 == key)
                .map(|(i, _)| i)
                .collect(),
            Data::Prob { frame, p } => frame
                .iter()
                .zip(p)
                .enumerate()
                .filter(|(_, (f, q))| f[0] as u32 + 1 == key && q[0] >= min)
                .map(|(i, _)| i)
                .collect(),
        };
        idx.into_iter().map(|i| self.world_of(i)).collect()
    }

    /// Which sides of region `key` exist (left, right) when the atlas
    /// names no side (for ⌘K's "L 14 mm · R 61 mm").
    pub fn sides(&self) -> bool {
        self.sided_by_x
    }
}

/// A region drawn on the slices (board Pointer 01 B, 02′, 04 A): its
/// edge in white, never filled with colour; `dashed` for the nearest
/// region of a point outside every region; `fill` a white wash (the
/// flash after ⌘K takes you there).
#[derive(Clone)]
pub struct Edge {
    pub atlas: std::sync::Arc<Atlas>,
    pub key: u32,
    /// From the image's world to the atlas's.
    pub reach: Reach,
    pub th: Threshold,
    /// Opacity of the edge, 0–1.
    pub alpha: f32,
    pub dashed: bool,
    pub fill: f32,
}

impl Edge {
    /// Same region drawn the same way (nothing to redraw).
    pub fn same(&self, o: &Edge) -> bool {
        std::sync::Arc::ptr_eq(&self.atlas, &o.atlas)
            && self.key == o.key
            && self.dashed == o.dashed
            && (self.alpha - o.alpha).abs() < 0.01
            && (self.fill - o.fill).abs() < 0.01
    }
}

/// Draw `edge` over a rendered view.
pub fn draw_edge(edge: &Edge, view: &vb_render::View, img: &mut vb_render::Image) {
    if edge.alpha <= 0.0 && edge.fill <= 0.0 {
        return;
    }
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 {
        return;
    }
    // Only the pixels the region's box can reach.
    let Some((lo, hi)) = edge.atlas.bounds(edge.key) else { return };
    let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for k in 0..8 {
        let c = [
            if k & 1 == 0 { lo[0] } else { hi[0] },
            if k & 2 == 0 { lo[1] } else { hi[1] },
            if k & 4 == 0 { lo[2] } else { hi[2] },
        ];
        // Through a warp the box cannot be carried back: the whole view.
        let Some(c) = edge.reach.back(c) else {
            x0 = i64::MIN / 4;
            y0 = i64::MIN / 4;
            x1 = i64::MAX / 4;
            y1 = i64::MAX / 4;
            break;
        };
        let (px, py) = view.world_to_pixel(c);
        x0 = x0.min(px);
        y0 = y0.min(py);
        x1 = x1.max(px);
        y1 = y1.max(py);
    }
    let clampx = |v: i64| v.clamp(0, w as i64) as usize;
    let clampy = |v: i64| v.clamp(0, h as i64) as usize;
    let (x0, x1, y0, y1) = (clampx(x0 - 2), clampx(x1 + 3), clampy(y0 - 2), clampy(y1 + 3));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let mut inside = vec![false; w * h];
    let mut any = false;
    for y in y0..y1 {
        for x in x0..x1 {
            let p = view.pixel_to_world(x as f64, y as f64);
            let Some(q) = edge.reach.there(p) else {
                continue;
            };
            if edge.atlas.key_at(q, edge.th) == Some(edge.key) {
                inside[y * w + x] = true;
                any = true;
            }
        }
    }
    if !any {
        return;
    }
    let blend = |img: &mut vb_render::Image, i: usize, a: f32| {
        for o in &mut img.rgba[4 * i..4 * i + 3] {
            let f = *o as f32;
            *o = (f + (255.0 - f) * a).round() as u8;
        }
    };
    for y in y0..y1 {
        for x in x0..x1 {
            let i = y * w + x;
            if !inside[i] {
                continue;
            }
            let out = |dx: isize, dy: isize| {
                let (nx, ny) = (x as isize + dx, y as isize + dy);
                nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize
                    || !inside[ny as usize * w + nx as usize]
            };
            let rim = out(-1, 0) || out(1, 0) || out(0, -1) || out(0, 1);
            if rim {
                if edge.dashed && ((x + y) / 4) % 2 == 1 {
                    continue;
                }
                blend(img, i, edge.alpha * 0.9);
            } else if edge.fill > 0.0 {
                blend(img, i, edge.fill);
            }
        }
    }
}

/// A region lit in the 3D view (04 C: "区描边时 3D 里同一个区一起亮"):
/// every pixel whose surface point lies in it, whitened by the edge's
/// opacity.
pub fn glow_3d(edge: &Edge, world: &[[f32; 3]], depth: &[f32], img: &mut vb_render::Image) {
    use rayon::prelude::*;
    let a = (edge.alpha * 0.35 + edge.fill * 2.0).min(0.6);
    if a <= 0.01 || edge.dashed {
        return;
    }
    let n = (img.width * img.height) as usize;
    if world.len() < n || depth.len() < n {
        return;
    }
    img.rgba[..4 * n]
        .par_chunks_mut(4)
        .enumerate()
        .for_each(|(i, px)| {
            if !depth[i].is_finite() {
                return;
            }
            let inside = edge
                .reach
                .there(world[i].map(|x| x as f64))
                .and_then(|q| edge.atlas.key_at(q, edge.th))
                == Some(edge.key);
            if inside {
                for o in &mut px[..3] {
                    let f = *o as f32;
                    *o = (f + (255.0 - f) * a).round() as u8;
                }
            }
        });
}

/// How a point of the image reaches an atlas (03 A): through the spaces
/// (MNI ↔ Talairach), and for a native image with a transform to MNI
/// through that transform ("MNI ≈").
#[derive(Clone)]
pub struct Reach {
    pub from: Space,
    pub to: Space,
    pub via: Option<std::sync::Arc<ToMni>>,
}

impl Reach {
    /// The same world on both sides (an atlas on the image's own grid).
    pub fn same(space: Space) -> Reach {
        Reach {
            from: space,
            to: space,
            via: None,
        }
    }

    /// Image world → atlas world.
    pub fn there(&self, w: [f64; 3]) -> Option<[f64; 3]> {
        match &self.via {
            Some(x) if self.from == Space::Native => convert(x.apply(w)?, Space::Mni, self.to),
            _ => convert(w, self.from, self.to),
        }
    }

    /// Atlas world → image world.
    pub fn back(&self, q: [f64; 3]) -> Option<[f64; 3]> {
        match &self.via {
            Some(x) if self.from == Space::Native => x.invert(convert(q, self.to, Space::Mni)?),
            _ => convert(q, self.to, self.from),
        }
    }

    /// Through a transform, not exact (the readout writes ≈).
    pub fn near(&self) -> bool {
        self.via.is_some() && self.from == Space::Native
    }

    /// Same way (nothing to redraw).
    pub fn same_as(&self, o: &Reach) -> bool {
        self.from == o.from
            && self.to == o.to
            && match (&self.via, &o.via) {
                (None, None) => true,
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                _ => false,
            }
    }
}

/// A native image's way to MNI (03 A "MNI ≈"): FreeSurfer's
/// `talairach.xfm` (affine, to MNI305) or fMRIPrep's
/// `from-MNI…_to-T1w_mode-image_xfm.h5` (affine and warp).
pub struct ToMni {
    /// The file it was read from, for the readout's hover.
    pub file: PathBuf,
    /// Affine only (FreeSurfer): about ±5 mm.
    pub affine_only: bool,
    /// ITK steps in file order, in LPS (an ITK composite applies the last
    /// first); FreeSurfer's one affine is RAS.
    steps: Vec<Step>,
    lps: bool,
    /// The file maps the other way (MNI → image): it is inverted.
    inverted: bool,
}

enum Step {
    Affine(Affine, Affine),
    Warp(Warp),
}

impl Step {
    fn apply(&self, p: [f64; 3]) -> [f64; 3] {
        match self {
            Step::Affine(m, _) => m.apply(p),
            Step::Warp(w) => {
                let d = w.at(p);
                [p[0] + d[0], p[1] + d[1], p[2] + d[2]]
            }
        }
    }

    fn invert(&self, q: [f64; 3]) -> [f64; 3] {
        match self {
            Step::Affine(_, inv) => inv.apply(q),
            // p + d(p) = q, by a few fixed-point steps.
            Step::Warp(w) => {
                let mut p = q;
                for _ in 0..16 {
                    let d = w.at(p);
                    p = [q[0] - d[0], q[1] - d[1], q[2] - d[2]];
                }
                p
            }
        }
    }
}

/// A displacement field on a grid (ITK: LPS points, LPS vectors).
pub struct Warp {
    dims: [usize; 3],
    inv: Affine,
    /// The displacement at each grid point, x fastest.
    d: Vec<[f32; 3]>,
}

impl Warp {
    /// `affine`: grid index → point.
    pub fn new(dims: [usize; 3], affine: Affine, d: Vec<[f32; 3]>) -> Option<Warp> {
        let inv = affine.inverse()?;
        (d.len() == dims[0] * dims[1] * dims[2]).then_some(Warp { dims, inv, d })
    }

    /// The displacement at point `w`, trilinear (zero outside).
    fn at(&self, w: [f64; 3]) -> [f64; 3] {
        let v = self.inv.apply(w);
        let mut out = [0.0; 3];
        let f = v.map(|x| x.floor());
        for corner in 0..8 {
            let mut weight = 1.0;
            let mut idx = [0usize; 3];
            for a in 0..3 {
                let up = (corner >> a) & 1 == 1;
                let i = f[a] as i64 + up as i64;
                if i < 0 || i >= self.dims[a] as i64 {
                    weight = 0.0;
                    break;
                }
                idx[a] = i as usize;
                let t = v[a] - f[a];
                weight *= if up { t } else { 1.0 - t };
            }
            if weight == 0.0 {
                continue;
            }
            let d = self.d[idx[0] + self.dims[0] * (idx[1] + self.dims[1] * idx[2])];
            for a in 0..3 {
                out[a] += weight * d[a] as f64;
            }
        }
        out
    }
}

fn lps(p: [f64; 3]) -> [f64; 3] {
    [-p[0], -p[1], p[2]]
}

impl ToMni {
    /// One RAS affine, image world → MNI (FreeSurfer).
    pub fn affine(file: PathBuf, m: Affine) -> Option<ToMni> {
        let inv = m.inverse()?;
        Some(ToMni {
            file,
            affine_only: true,
            steps: vec![Step::Affine(m, inv)],
            lps: false,
            inverted: false,
        })
    }

    fn forward(&self, p: [f64; 3]) -> [f64; 3] {
        let mut p = if self.lps { lps(p) } else { p };
        for s in self.steps.iter().rev() {
            p = s.apply(p);
        }
        if self.lps { lps(p) } else { p }
    }

    fn backward(&self, q: [f64; 3]) -> [f64; 3] {
        let mut q = if self.lps { lps(q) } else { q };
        for s in &self.steps {
            q = s.invert(q);
        }
        if self.lps { lps(q) } else { q }
    }

    /// Image world → MNI.
    pub fn apply(&self, w: [f64; 3]) -> Option<[f64; 3]> {
        Some(if self.inverted {
            self.backward(w)
        } else {
            self.forward(w)
        })
    }

    /// MNI → image world.
    pub fn invert(&self, m: [f64; 3]) -> Option<[f64; 3]> {
        Some(if self.inverted {
            self.forward(m)
        } else {
            self.backward(m)
        })
    }
}

/// FreeSurfer's `talairach.xfm`: the `Linear_Transform` rows.
pub fn parse_xfm(text: &str) -> Option<Affine> {
    let at = text.find("Linear_Transform")?;
    let body = &text[at..];
    let body = &body[body.find('=')? + 1..];
    let nums: Vec<f64> = body
        .split(|c: char| c.is_whitespace() || c == ';')
        .filter(|t| !t.is_empty())
        .map_while(|t| t.parse().ok())
        .take(12)
        .collect();
    (nums.len() == 12).then(|| {
        Affine([
            [nums[0], nums[1], nums[2], nums[3]],
            [nums[4], nums[5], nums[6], nums[7]],
            [nums[8], nums[9], nums[10], nums[11]],
            [0.0, 0.0, 0.0, 1.0],
        ])
    })
}

/// An ITK transform file (`.h5`), its steps in file order.
fn read_itk_h5(path: &Path) -> Result<Vec<Step>, String> {
    let f = hdf5_reader::Hdf5File::open(path).map_err(|e| e.to_string())?;
    let mut steps = Vec::new();
    for i in 0..16 {
        let base = format!("/TransformGroup/{i}");
        let Ok(kind) = f.dataset(&format!("{base}/TransformType")) else {
            if i == 0 {
                return Err("no TransformGroup".into());
            }
            break;
        };
        let kind = kind
            .read_strings()
            .ok()
            .and_then(|v| v.into_iter().next())
            .or_else(|| kind.read_string().ok())
            .unwrap_or_default();
        if kind.starts_with("CompositeTransform") {
            continue;
        }
        let read = |name: &str| -> Result<Vec<f64>, String> {
            let d = f
                .dataset(&format!("{base}/{name}"))
                .map_err(|e| e.to_string())?;
            match d.read_array::<f64>() {
                Ok(a) => Ok(a.iter().copied().collect()),
                Err(_) => d
                    .read_array::<f32>()
                    .map(|a| a.iter().map(|&x| x as f64).collect())
                    .map_err(|e| e.to_string()),
            }
        };
        let params = read("TransformParameters")?;
        let fixed = read("TransformFixedParameters").unwrap_or_default();
        if kind.starts_with("AffineTransform") || kind.starts_with("MatrixOffsetTransformBase") {
            if params.len() != 12 {
                return Err(format!("{kind}: {} parameters", params.len()));
            }
            let m = [
                [params[0], params[1], params[2]],
                [params[3], params[4], params[5]],
                [params[6], params[7], params[8]],
            ];
            let t = [params[9], params[10], params[11]];
            let c = if fixed.len() >= 3 {
                [fixed[0], fixed[1], fixed[2]]
            } else {
                [0.0; 3]
            };
            // T(x) = M (x − c) + c + t.
            let off = [0, 1, 2].map(|r| t[r] + c[r] - (0..3).map(|k| m[r][k] * c[k]).sum::<f64>());
            let a = Affine([
                [m[0][0], m[0][1], m[0][2], off[0]],
                [m[1][0], m[1][1], m[1][2], off[1]],
                [m[2][0], m[2][1], m[2][2], off[2]],
                [0.0, 0.0, 0.0, 1.0],
            ]);
            let inv = a.inverse().ok_or("singular affine")?;
            steps.push(Step::Affine(a, inv));
        } else if kind.starts_with("DisplacementFieldTransform") {
            if fixed.len() < 18 {
                return Err("displacement field without its grid".into());
            }
            let dims = [fixed[0] as usize, fixed[1] as usize, fixed[2] as usize];
            let (o, sp, dir) = (&fixed[3..6], &fixed[6..9], &fixed[9..18]);
            let a = Affine([
                [dir[0] * sp[0], dir[1] * sp[1], dir[2] * sp[2], o[0]],
                [dir[3] * sp[0], dir[4] * sp[1], dir[5] * sp[2], o[1]],
                [dir[6] * sp[0], dir[7] * sp[1], dir[8] * sp[2], o[2]],
                [0.0, 0.0, 0.0, 1.0],
            ]);
            let d: Vec<[f32; 3]> = params
                .as_chunks::<3>()
                .0
                .iter()
                .map(|v| [v[0] as f32, v[1] as f32, v[2] as f32])
                .collect();
            steps.push(Step::Warp(Warp::new(dims, a, d).ok_or("field size")?));
        } else {
            return Err(format!("{kind} is not read"));
        }
    }
    if steps.is_empty() {
        return Err("no transform".into());
    }
    Ok(steps)
}

/// The open image's way to MNI, when one lies where the tools put it
/// (03 A): FreeSurfer `mri/transforms/talairach.xfm` beside an `.mgz`, or
/// fMRIPrep's `_xfm.h5` in the subject's `anat` folder for an image in
/// T1w space. None when there is no such file.
pub fn find_to_mni(image: &Path) -> Option<ToMni> {
    let dir = image.parent()?;
    let name = image.file_name()?.to_string_lossy().into_owned();
    // FreeSurfer.
    if dir.file_name().is_some_and(|d| d == "mri") {
        let xfm = dir.join("transforms").join("talairach.xfm");
        if let Ok(text) = std::fs::read_to_string(&xfm)
            && let Some(m) = parse_xfm(&text)
        {
            return ToMni::affine(xfm, m);
        }
    }
    // fMRIPrep: only for images in the T1w space.
    let space = name.split('_').find_map(|p| p.strip_prefix("space-"));
    if space.is_some_and(|s| s != "T1w") {
        return None;
    }
    let sub = name.split('_').find(|p| p.starts_with("sub-"))?.to_string();
    let mut dirs = vec![dir.to_path_buf()];
    if let Some(up) = dir.parent() {
        dirs.push(up.join("anat"));
        if let Some(up2) = up.parent() {
            dirs.push(up2.join("anat"));
        }
    }
    let mut found: Vec<(u8, PathBuf, bool)> = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let f = e.file_name().to_string_lossy().into_owned();
            if !f.starts_with(&sub) || !f.ends_with("_xfm.h5") || !f.contains("mode-image") {
                continue;
            }
            let rank = |t: &str| match t {
                t if t.starts_with("MNI152NLin2009cAsym") => Some(0),
                t if t.starts_with("MNI152NLin6Asym") => Some(1),
                t if t.starts_with("MNI") => Some(2),
                _ => None,
            };
            let ent = |k: &str| {
                f.split('_')
                    .find_map(|p| p.strip_prefix(k))
                    .map(str::to_string)
            };
            let (Some(from), Some(to)) = (ent("from-"), ent("to-")) else {
                continue;
            };
            // from-MNI_to-T1w maps T1w points to MNI (ITK); preferred.
            if to == "T1w"
                && let Some(r) = rank(&from)
            {
                found.push((r * 2, e.path(), false));
            } else if from == "T1w"
                && let Some(r) = rank(&to)
            {
                found.push((r * 2 + 1, e.path(), true));
            }
        }
    }
    found.sort();
    for (_, path, inverted) in found {
        if let Ok(steps) = read_itk_h5(&path) {
            let affine_only = steps.iter().all(|s| matches!(s, Step::Affine(..)));
            return Some(ToMni {
                file: path,
                affine_only,
                steps,
                lps: true,
                inverted,
            });
        }
    }
    None
}

/// An atlas's lines on the slices (05 A: the eye in LAYERS): every edge
/// between regions in thin white, the region under the crosshair
/// brighter; never filled (05′).
#[derive(Clone)]
pub struct Lines {
    pub atlas: std::sync::Arc<Atlas>,
    pub reach: Reach,
    pub th: Threshold,
    /// The region at the crosshair (drawn brighter).
    pub current: Option<u32>,
}

impl Lines {
    pub fn same(&self, o: &Lines) -> bool {
        std::sync::Arc::ptr_eq(&self.atlas, &o.atlas)
            && self.reach.same_as(&o.reach)
            && self.current == o.current
            && self.th.min == o.th.min
    }
}

/// Draw an atlas's lines over a rendered view.
pub fn draw_lines(l: &Lines, view: &vb_render::View, img: &mut vb_render::Image) {
    use rayon::prelude::*;
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 {
        return;
    }
    let mut keys = vec![0u32; w * h];
    keys.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, k) in row.iter_mut().enumerate() {
            let p = view.pixel_to_world(x as f64, y as f64);
            *k = l
                .reach
                .there(p)
                .and_then(|q| l.atlas.key_at(q, l.th))
                .unwrap_or(0);
        }
    });
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let k = keys[i];
            let right = if x + 1 < w { keys[i + 1] } else { k };
            let down = if y + 1 < h { keys[i + w] } else { k };
            let other = if right != k {
                right
            } else if down != k {
                down
            } else {
                continue;
            };
            let lit = l.current.is_some_and(|c| c == k || c == other);
            let a = if lit { 0.85 } else { 0.38 };
            for o in &mut img.rgba[4 * i..4 * i + 3] {
                let f = *o as f32;
                *o = (f + (255.0 - f) * a).round() as u8;
            }
        }
    }
}

/// MNI ↔ Talairach (Lancaster 2007, icbm_other2tal).
const ICBM2TAL: [[f64; 4]; 3] = [
    [0.9357, 0.0029, -0.0072, -1.0423],
    [-0.0065, 0.9396, -0.0726, -1.3940],
    [0.0103, 0.0752, 0.8967, 3.6475],
];

/// A point in `from` space in `to` space, when there is a way.
pub fn convert(w: [f64; 3], from: Space, to: Space) -> Option<[f64; 3]> {
    if from == to {
        return Some(w);
    }
    let m = Affine([
        ICBM2TAL[0],
        ICBM2TAL[1],
        ICBM2TAL[2],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    match (from, to) {
        (Space::Mni, Space::Talairach) => Some(m.apply(w)),
        (Space::Talairach, Space::Mni) => m.inverse().map(|i| i.apply(w)),
        _ => None,
    }
}

/// The settings for one file (05‴ "存").
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileSet {
    /// Used when pointing (None: the verdict's default).
    #[serde(rename = "use")]
    pub use_: Option<bool>,
    /// The verdict changed by hand.
    #[serde(rename = "override")]
    pub override_: Option<Verdict>,
    /// The space chosen by hand.
    pub space: Option<Space>,
    /// A name table imported by hand.
    pub names: Option<PathBuf>,
    /// Numbers only, no names wanted.
    pub numbers: bool,
    /// This atlas's own threshold.
    pub min: Option<f32>,
}

/// `atlases.json` (05‴).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub paths: Vec<PathBuf>,
    pub prob: Threshold,
    pub files: BTreeMap<String, FileSet>,
    pub order: Vec<String>,
    /// Each folder's ATLAS group (05 A): keyed by the folder's path.
    pub folders: BTreeMap<String, FolderSet>,
}

/// One folder's ATLAS group in LAYERS (05 A): what it adds, what it draws,
/// its own order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderSet {
    /// Atlases dropped into this folder (beside those found in it).
    pub added: Vec<PathBuf>,
    /// Taken out of this folder's group.
    pub removed: Vec<PathBuf>,
    /// Lines drawn (the eye).
    pub shown: Vec<PathBuf>,
    /// The group's order, dragged (the sources' order, 02 A).
    pub order: Vec<PathBuf>,
    /// The group folded to its head and one line of names (LayersTidy 01 A).
    pub folded: bool,
}

impl Settings {
    pub fn path() -> PathBuf {
        crate::config::path("atlases.json")
    }

    pub fn load() -> Self {
        crate::config::load(&Self::path(), |_| Self::default()).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        crate::config::save(&Self::path(), self)
    }

    pub fn file(&self, p: &Path) -> FileSet {
        self.files.get(&p.to_string_lossy().into_owned()).cloned().unwrap_or_default()
    }

    pub fn file_mut(&mut self, p: &Path) -> &mut FileSet {
        self.files.entry(p.to_string_lossy().into_owned()).or_default()
    }

    /// The threshold for one atlas (its own minimum if set).
    pub fn threshold(&self, p: &Path) -> Threshold {
        Threshold {
            min: self.file(p).min.unwrap_or(self.prob.min),
            ..self.prob
        }
    }
}

/// A check with the hand-made changes of the settings applied.
pub fn settled(mut c: Check, s: &FileSet) -> Check {
    if let Some(sp) = s.space {
        c.space = sp;
        c.space_from = "手选 / chosen".into(); // i18n: pair
        if c.verdict == Verdict::SpaceUnknown {
            c.verdict = Verdict::Atlas;
        }
    }
    if let Some(p) = &s.names
        && let Ok(text) = std::fs::read_to_string(p)
    {
        let n = parse_table(&text);
        if !n.is_empty() {
            c.names = Some(n);
            c.names_from = format!("{}", p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
            if c.verdict == Verdict::NoNames {
                c.verdict = Verdict::Atlas;
            }
        }
    }
    if s.numbers && c.verdict == Verdict::NoNames {
        c.verdict = Verdict::Atlas;
    }
    if let Some(v) = s.override_ {
        c.verdict = v;
    }
    c
}

/// A label image someone else made, with its names (05′ "分不清时"):
/// opened as an atlas, read only, never picked as the segmentation on its
/// own. Ours (a VoxelBase `.labels.txt` beside it) and nameless label
/// images stay segmentations.
pub fn is_reference(path: &Path) -> bool {
    if crate::label_table_path(path).exists() {
        return false;
    }
    let c = check(path);
    c.names.is_some() && c.kind == Kind::Hard && c.verdict != Verdict::Not
}

/// Whether a checked file is used when pointing.
pub fn used(c: &Check, s: &FileSet) -> bool {
    c.verdict == Verdict::Atlas && s.use_.unwrap_or(!c.variant)
}

/// The volume files under `root` (itself, or two folders down).
pub fn files_under(root: &Path) -> Vec<PathBuf> {
    fn walk(p: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for e in entries {
            if e.is_dir() {
                if depth > 0 && !e.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                    walk(&e, depth - 1, out);
                }
            } else if is_candidate(&e) {
                out.push(e);
            }
        }
    }
    let mut out = Vec::new();
    if root.is_dir() {
        walk(root, 2, &mut out);
    } else if is_candidate(root) {
        out.push(root.to_path_buf());
    }
    out
}

/// A standard atlas that can be fetched (board Pointer 05 A, R5): only
/// when the user presses GET, after seeing where from, how big and under
/// what licence. TemplateFlow's copies, each with its `.tsv` of names
/// (checked: the table's index is the voxel value).
pub struct Offer {
    pub key: &'static str,
    /// The row's name.
    pub name: &'static str,
    /// (URL, file name here) — the image first, then its names.
    pub files: &'static [(&'static str, &'static str)],
    pub bytes: u64,
    /// Licence (Chinese, English).
    pub licence: (&'static str, &'static str),
}

const TF: &str = "https://templateflow.s3.amazonaws.com/tpl-MNI152NLin6Asym/";

pub const OFFERS: [Offer; 4] = [
    Offer {
        key: "ho-cort",
        name: "Harvard-Oxford cortical",
        files: &[
            (
                "https://templateflow.s3.amazonaws.com/tpl-MNI152NLin6Asym/tpl-MNI152NLin6Asym_res-01_atlas-HOCPA_desc-th25_dseg.nii.gz",
                "tpl-MNI152NLin6Asym_res-01_atlas-HOCPA_desc-th25_dseg.nii.gz",
            ),
            (
                "https://templateflow.s3.amazonaws.com/tpl-MNI152NLin6Asym/tpl-MNI152NLin6Asym_atlas-HOCPA_dseg.tsv",
                "tpl-MNI152NLin6Asym_res-01_atlas-HOCPA_desc-th25_dseg.tsv",
            ),
        ],
        bytes: 266_805 + 1_608,
        licence: ("FSL 许可 · 非商用", "FSL licence · non-commercial"), // i18n: pair
    },
    Offer {
        key: "ho-sub",
        name: "Harvard-Oxford subcortical",
        files: &[
            (
                "https://templateflow.s3.amazonaws.com/tpl-MNI152NLin6Asym/tpl-MNI152NLin6Asym_res-01_atlas-HOSPA_desc-th25_dseg.nii.gz",
                "tpl-MNI152NLin6Asym_res-01_atlas-HOSPA_desc-th25_dseg.nii.gz",
            ),
            (
                "https://templateflow.s3.amazonaws.com/tpl-MNI152NLin6Asym/tpl-MNI152NLin6Asym_atlas-HOSPA_dseg.tsv",
                "tpl-MNI152NLin6Asym_res-01_atlas-HOSPA_desc-th25_dseg.tsv",
            ),
        ],
        bytes: 258_131 + 678,
        licence: ("FSL 许可 · 非商用", "FSL licence · non-commercial"), // i18n: pair
    },
    Offer {
        key: "schaefer-400-7",
        name: "Schaefer 2018 · 400 · 7",
        files: &[
            (
                "https://templateflow.s3.amazonaws.com/tpl-MNI152NLin6Asym/tpl-MNI152NLin6Asym_res-01_atlas-Schaefer2018_desc-400Parcels7Networks_dseg.nii.gz",
                "tpl-MNI152NLin6Asym_res-01_atlas-Schaefer2018_desc-400Parcels7Networks_dseg.nii.gz",
            ),
            (
                "https://templateflow.s3.amazonaws.com/tpl-MNI152NLin6Asym/tpl-MNI152NLin6Asym_atlas-Schaefer2018_desc-400Parcels7Networks_dseg.tsv",
                "tpl-MNI152NLin6Asym_res-01_atlas-Schaefer2018_desc-400Parcels7Networks_dseg.tsv",
            ),
        ],
        bytes: 452_948 + 15_164,
        licence: ("MIT", "MIT"),
    },
    Offer {
        key: "schaefer-100-7",
        name: "Schaefer 2018 · 100 · 7",
        files: &[
            (
                "https://templateflow.s3.amazonaws.com/tpl-MNI152NLin6Asym/tpl-MNI152NLin6Asym_res-01_atlas-Schaefer2018_desc-100Parcels7Networks_dseg.nii.gz",
                "tpl-MNI152NLin6Asym_res-01_atlas-Schaefer2018_desc-100Parcels7Networks_dseg.nii.gz",
            ),
            (
                "https://templateflow.s3.amazonaws.com/tpl-MNI152NLin6Asym/tpl-MNI152NLin6Asym_atlas-Schaefer2018_desc-100Parcels7Networks_dseg.tsv",
                "tpl-MNI152NLin6Asym_res-01_atlas-Schaefer2018_desc-100Parcels7Networks_dseg.tsv",
            ),
        ],
        bytes: 390_177 + 3_701,
        licence: ("MIT", "MIT"),
    },
];

impl Offer {
    /// The image once fetched.
    pub fn path(&self) -> PathBuf {
        downloads_dir().join(self.files[0].1)
    }

    pub fn fetched(&self) -> bool {
        self.files
            .iter()
            .all(|(_, f)| downloads_dir().join(f).is_file())
    }

    /// "0.5 MB".
    pub fn size(&self) -> String {
        format!("{:.1} MB", self.bytes as f64 / 1e6)
    }

    /// Where it comes from, for the confirmation (host and folder).
    pub fn source(&self) -> &'static str {
        TF
    }
}

/// Where fetched atlases go: beside the settings.
pub fn downloads_dir() -> PathBuf {
    crate::config::path("atlases")
}

/// Fetch an offer's files (blocking; run off the main thread) with the
/// system's `curl`, HTTPS only, each into a `.part` first. Returns the
/// image's path.
pub fn fetch(offer: &Offer) -> Result<PathBuf, String> {
    let dir = downloads_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for (url, name) in offer.files {
        let to = dir.join(name);
        if to.is_file() {
            continue;
        }
        let part = dir.join(format!("{name}.part"));
        let out = std::process::Command::new("curl")
            .args([
                "--fail",
                "--location",
                "--silent",
                "--show-error",
                "--proto",
                "=https",
                "--max-time",
                "300",
                "-o",
            ])
            .arg(&part)
            .arg(url)
            .output()
            .map_err(|e| format!("curl: {e}"))?;
        if !out.status.success() {
            let _ = std::fs::remove_file(&part);
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        std::fs::rename(&part, &to).map_err(|e| e.to_string())?;
    }
    Ok(offer.path())
}

/// Places on this machine that hold atlases, when they exist (05‴ "本机还找到").
pub fn found_on_machine() -> Vec<(String, PathBuf)> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut out = Vec::new();
    if let Some(f) = std::env::var_os("FSLDIR") {
        out.push(("FSL".to_string(), PathBuf::from(f).join("data/atlases")));
    }
    out.push(("FSL".to_string(), home.join("fsl/data/atlases")));
    out.push(("AFNI".to_string(), home.join("abin")));
    out.push(("TemplateFlow".to_string(), home.join(".cache/templateflow")));
    if let Some(f) = std::env::var_os("FREESURFER_HOME") {
        out.push(("FreeSurfer".to_string(), PathBuf::from(f).join("average")));
    }
    let mut seen = Vec::new();
    out.retain(|(_, p)| {
        let keep = p.is_dir() && !seen.contains(p);
        seen.push(p.clone());
        keep
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlases_of_one_name_are_told_apart() {
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let names = n(&["SCHAEFER", "HO CORT", "SCHAEFER"]);
        let files = n(&[
            "tpl-MNI152NLin2009cAsym_atlas-Schaefer2018_desc-100Parcels7Networks_dseg.nii.gz",
            "HarvardOxford-cort-maxprob-thr25-2mm.nii.gz",
            "tpl-MNI152NLin2009cAsym_atlas-Schaefer2018_desc-400Parcels7Networks_dseg.nii.gz",
        ]);
        assert_eq!(tell_apart(&names, &files), n(&["100", "", "400"]));
        let same = n(&["A", "A"]);
        assert_eq!(tell_apart(&same, &n(&["x.nii", "x.nii"])), n(&["1", "2"]));
        assert_eq!(
            tell_apart(&same, &n(&["a_left.nii", "a_right.nii"])),
            n(&["LEFT", "RIGHT"])
        );
    }

    #[test]
    fn afni_tables_both_kinds() {
        let t = "<atlas_point_list>\n<ATLAS_POINT\n data_type=\"atlas_point\"\n STRUCT=\"Area_4a\"\n VAL=\"12\"\n/>\n<ATLAS_POINT STRUCT=\\\"Amygdala_(CM)\\\" VAL=\\\"133\\\" />";
        let n = parse_afni_labels(t).unwrap();
        assert_eq!(n.get(&12).map(String::as_str), Some("Area_4a"));
        assert_eq!(n.get(&133).map(String::as_str), Some("Amygdala_(CM)"));
        let d = "<VALUE_LABEL_DTABLE\n ni_type=\"2*String\"\n ni_dimen=\"2\" >\n\"1\" \"L_V1_ROI\"\n\"2\" \"L_MST_ROI\"\n</VALUE_LABEL_DTABLE>";
        let n = parse_afni_labels(d).unwrap();
        assert_eq!(n.len(), 2);
        assert_eq!(n[&1], "L_V1_ROI");
    }

    #[test]
    fn fsl_xml_and_tables() {
        let x = parse_fsl_xml("<atlas><header><name>Harvard-Oxford Cortical</name><shortname>HOCPA</shortname><type>Probabilistic</type><images><imagefile>/HarvardOxford/HarvardOxford-cort-prob-2mm</imagefile><summaryimagefile>/HarvardOxford/HarvardOxford-cort-maxprob-thr25-2mm</summaryimagefile></images></header><data><label index=\"0\" x=\"1\">Frontal Pole</label><label index=\"1\">Insular Cortex</label></data></atlas>").unwrap();
        assert!(x.prob);
        assert_eq!(x.labels, vec![(0, "Frontal Pole".into()), (1, "Insular Cortex".into())]);
        let t = parse_table("index\tname\tcolor\n1\tSomMot_12\t#fff\n2\tVis_1\t#000\n");
        assert_eq!(t[&1], "SomMot_12");
        let lut = parse_table("#No. Label Name: R G B A\n0 Unknown 0 0 0 0\n17 Left-Hippocampus 220 216 20 0\n");
        assert_eq!(lut.len(), 1);
        assert_eq!(lut[&17], "Left-Hippocampus");
    }

    #[test]
    fn spaces_from_names_headers_and_grids() {
        let a = Affine::from_spacing([2.0; 3]);
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(space_of(&p("tpl-MNI152NLin2009cAsym_res-01_atlas-Schaefer2018_dseg.nii.gz"), None, Some(1), Dims([1; 3]), &a).0, Space::Mni);
        assert_eq!(space_of(&p("sub-01_space-T1w_dseg.nii.gz"), None, Some(1), Dims([1; 3]), &a).0, Space::Native);
        assert_eq!(space_of(&p("x.nii"), Some("MNI_N27"), None, Dims([1; 3]), &a).0, Space::Mni);
        assert_eq!(space_of(&p("TT_caez_mpm_22+tlrc.HEAD"), Some("TLRC"), None, Dims([1; 3]), &a).0, Space::Talairach);
        assert_eq!(space_of(&p("x.nii"), None, Some(4), Dims([1; 3]), &a).0, Space::Mni);
        assert_eq!(space_of(&p("lab_rois.nii"), None, Some(1), Dims([91, 109, 91]), &a).0, Space::Mni);
        assert_eq!(space_of(&p("t1.nii"), None, Some(1), Dims([176, 256, 256]), &a).0, Space::Unknown);
        // The ICBM 2009 templates by name, and a 1 mm grid made finer.
        let tenth = Affine::from_spacing([0.1; 3]);
        assert_eq!(space_of(&p("full16_100um_2009b_sym.nii"), None, Some(0), Dims([8; 3]), &a).0, Space::Mni);
        assert_eq!(space_of(&p("brain.nii"), None, Some(0), Dims([1970, 2330, 1890]), &tenth).0, Space::Mni);
        assert_eq!(space_of(&p("scan_2009.nii"), None, Some(0), Dims([8; 3]), &a).0, Space::Unknown);
    }

    #[test]
    fn mni_and_talairach_round_trip() {
        let w = [-34.0, -28.0, 52.0];
        let t = convert(w, Space::Mni, Space::Talairach).unwrap();
        assert!((t[2] - 52.0).abs() > 1.0, "{t:?}");
        let back = convert(t, Space::Talairach, Space::Mni).unwrap();
        assert!((0..3).all(|a| (back[a] - w[a]).abs() < 1e-6));
        assert!(convert(w, Space::Native, Space::Mni).is_none());
    }

    fn tiny_atlas(prob: bool) -> Atlas {
        // 10 × 10 × 10 at 1 mm, origin at the corner: region 1 a cube at
        // x 2–6, region 2 at x 7–8.
        let dims = Dims([10, 10, 10]);
        let affine = Affine::from_spacing([1.0; 3]);
        let mut names = Names::new();
        let mut check = check(Path::new("/nonexistent.nii"));
        let data = if prob {
            names.insert(0, "Area A".into());
            names.insert(1, "Area B".into());
            let n = dims.len();
            let mut frame = vec![[0u16; 3]; n];
            let mut p = vec![[0u8; 3]; n];
            for z in 2..7 {
                for y in 2..7 {
                    for x in 2..7 {
                        let i = x + 10 * (y + 10 * z);
                        frame[i] = [0, 1, 0];
                        p[i] = [if x == 2 { 10 } else { 60 }, 20, 0];
                    }
                }
            }
            check.kind = Kind::Prob;
            Data::Prob { frame, p }
        } else {
            names.insert(1, "Left-Hippocampus".into());
            names.insert(2, "Precentral Gyrus".into());
            let mut d = vec![0u16; dims.len()];
            for z in 2..7 {
                for y in 2..7 {
                    for x in 2..9 {
                        d[x + 10 * (y + 10 * z)] = if x < 7 { 1 } else { 2 };
                    }
                }
            }
            Data::Hard(d)
        };
        check.dims = dims;
        check.affine = affine;
        check.names = Some(names);
        Atlas {
            check,
            inv: affine.inverse().unwrap(),
            data,
            sided_by_x: false,
            inner: Default::default(),
            boxes: Default::default(),
        }
    }

    #[test]
    fn hard_atlas_names_near_and_innermost() {
        let a = tiny_atlas(false);
        let th = Threshold::default();
        match a.answer([4.0, 4.0, 4.0], th) {
            Answer::Here(h) => assert_eq!(h[0].name, "Left-Hippocampus"),
            x => panic!("{x:?}"),
        }
        match a.answer([4.0, 4.0, 8.0], th) {
            Answer::Near(h, d) => {
                assert_eq!(h.key, 1);
                assert!((d - 2.0).abs() < 1e-9, "{d}");
            }
            x => panic!("{x:?}"),
        }
        assert_eq!(a.answer([40.0, 4.0, 4.0], th), Answer::Outside);
        let c = a.innermost(1, 0).unwrap();
        assert_eq!(c, [4.0, 4.0, 4.0]);
        assert_eq!(a.key_at([7.0, 4.0, 4.0], th), Some(2));
    }

    #[test]
    fn probability_threshold_and_candidates() {
        let a = tiny_atlas(true);
        let th = Threshold::default();
        match a.answer([4.0, 4.0, 4.0], th) {
            Answer::Here(h) => {
                assert_eq!(h.len(), 2);
                assert_eq!(h[0].name, "Area A");
                assert_eq!(h[0].p, Some(0.6));
                assert_eq!(h[1].name, "Area B");
            }
            x => panic!("{x:?}"),
        }
        let one = Threshold { candidates: 1, ..th };
        assert!(matches!(a.answer([4.0, 4.0, 4.0], one), Answer::Here(h) if h.len() == 1));
        let high = Threshold { min: 0.25, ..th };
        assert!(matches!(a.answer([4.0, 4.0, 4.0], high), Answer::Here(h) if h.len() == 1));
        // At x 2 the best is 20 % (B) after A's 10 %: under 25 % it is
        // below, but a region is within reach.
        assert!(matches!(a.answer([2.0, 4.0, 4.0], high), Answer::Near(_, _)));
        assert_eq!(a.key_at([4.0, 4.0, 4.0], th), Some(1));
    }

    #[test]
    fn settings_round_trip_and_thresholds() {
        let mut s = Settings::default();
        assert_eq!(s.prob, Threshold { min: 0.15, candidates: 2 });
        s.file_mut(Path::new("/a/ho.nii.gz")).min = Some(0.25);
        assert_eq!(s.threshold(Path::new("/a/ho.nii.gz")).min, 0.25);
        assert_eq!(s.threshold(Path::new("/a/other.nii.gz")).min, 0.15);
        let text = serde_json::to_string(&s).unwrap();
        assert!(text.contains("\"prob\":{\"min\":0.15,\"candidates\":2}"), "{text}");
        assert!(text.contains("\"use\":null"), "{text}");
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn freesurfer_xfm_is_read() {
        // Made-up numbers in the file's layout.
        let t = "MNI Transform File\n\nTransform_Type = Linear;\nLinear_Transform =\n   1.5 0.25 0 -4\n  0 2 0.5 10\n   0 0 3 -6 ;\n";
        let m = parse_xfm(t).unwrap();
        assert_eq!(m.0[0], [1.5, 0.25, 0.0, -4.0]);
        assert_eq!(m.0[2][3], -6.0);
        assert!(parse_xfm("Linear_Transform = 1 2 3;").is_none());
    }

    #[test]
    fn freesurfer_names_by_file_name() {
        let n = freesurfer_names(Path::new("/s/mri/aparc+aseg.mgz")).unwrap();
        assert_eq!(n[&17], "Left-Hippocampus");
        assert_eq!(n[&1024], "ctx-lh-precentral");
        assert_eq!(n[&2035], "ctx-rh-insula");
        assert!(!n.contains_key(&3024));
        let w = freesurfer_names(Path::new("/s/mri/wmparc.mgz")).unwrap();
        assert_eq!(w[&4024], "wm-rh-precentral");
        assert!(freesurfer_names(Path::new("/s/mri/T1.mgz")).is_none());
        // ribbon: hemispheres' white matter and cortex, not the rim's names.
        let r = freesurfer_names(Path::new("/s/mri/ribbon.mgz")).unwrap();
        assert_eq!(r[&41], "Right-Cerebral-White-Matter");
        assert_eq!(r[&42], "Right-Cerebral-Cortex");
    }

    #[test]
    fn reach_goes_there_and_back() {
        let mni_tal = Reach {
            from: Space::Mni,
            to: Space::Talairach,
            via: None,
        };
        let p = [-34.0, -28.0, 52.0];
        let q = mni_tal.there(p).unwrap();
        let b = mni_tal.back(q).unwrap();
        assert!((0..3).all(|a| (b[a] - p[a]).abs() < 1e-6), "{b:?}");
        assert!(!mni_tal.near());
        // A native image through an affine to MNI.
        let m = Affine([
            [1.1, 0.0, 0.0, 2.0],
            [0.0, 0.9, 0.1, -30.0],
            [0.0, -0.1, 1.2, 20.0],
            [0.0, 0.0, 0.0, 1.0],
        ]);
        let via = std::sync::Arc::new(ToMni::affine(PathBuf::from("talairach.xfm"), m).unwrap());
        let r = Reach {
            from: Space::Native,
            to: Space::Mni,
            via: Some(via),
        };
        assert!(r.near());
        let q = r.there(p).unwrap();
        assert!((q[0] - (1.1 * p[0] + 2.0)).abs() < 1e-9);
        let b = r.back(q).unwrap();
        assert!((0..3).all(|a| (b[a] - p[a]).abs() < 1e-6), "{b:?}");
    }

    #[test]
    fn a_warp_is_undone() {
        // A smooth shift on a 10 mm grid: 3 mm in x, 1 mm in z.
        let dims = [12, 12, 12];
        let grid = Affine([
            [10.0, 0.0, 0.0, -60.0],
            [0.0, 10.0, 0.0, -60.0],
            [0.0, 0.0, 10.0, -60.0],
            [0.0, 0.0, 0.0, 1.0],
        ]);
        let d: Vec<[f32; 3]> = (0..12 * 12 * 12)
            .map(|i| {
                let x = (i % 12) as f32;
                [3.0 + 0.1 * x, 0.0, 1.0]
            })
            .collect();
        let warp = Warp::new(dims, grid, d).unwrap();
        let x = ToMni {
            file: PathBuf::from("x_xfm.h5"),
            affine_only: false,
            steps: vec![Step::Warp(warp)],
            lps: false,
            inverted: false,
        };
        let p = [5.0, -12.0, 7.0];
        let q = x.apply(p).unwrap();
        assert!((q[2] - 8.0).abs() < 1e-6 && q[0] > 8.0, "{q:?}");
        let b = x.invert(q).unwrap();
        assert!((0..3).all(|a| (b[a] - p[a]).abs() < 1e-3), "{b:?}");
        // LPS files: x and y flip on the way in and out.
        let lps_x = ToMni {
            lps: true,
            inverted: true,
            ..x
        };
        let back = lps_x.invert(lps_x.apply(p).unwrap()).unwrap();
        assert!((0..3).all(|a| (back[a] - p[a]).abs() < 1e-3), "{back:?}");
    }

    #[test]
    fn folder_sets_round_trip() {
        let mut s = Settings::default();
        let set = s.folders.entry("/data/ds".into()).or_default();
        set.shown.push(PathBuf::from("/a/ho.nii.gz"));
        set.order = vec![PathBuf::from("/a/ez.nii.gz"), PathBuf::from("/a/ho.nii.gz")];
        let text = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back, s);
        // Old files without folders still read.
        let old: Settings = serde_json::from_str("{\"paths\":[]}").unwrap();
        assert!(old.folders.is_empty());
    }

    #[test]
    fn a_templateflow_desc_threshold_finds_the_one_table() {
        let d = std::env::temp_dir().join(format!("vb-tf-desc-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("tpl-MNI_atlas-HOCPA_dseg.tsv"), "index\tname\n1\tFrontal Pole\n2\tInsular Cortex\n").unwrap();
        let names = table_names(&d.join("tpl-MNI_res-02_atlas-HOCPA_desc-th25_dseg.nii.gz")).unwrap();
        assert_eq!(names[&1], "Frontal Pole");
        let _ = std::fs::remove_dir_all(&d);
    }
}
