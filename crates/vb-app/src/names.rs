//! What a long name keeps on screen (docs/design/names.md §3).
//!
//! Names are data (BIDS, fmriprep, FreeSurfer, DICOM): they are never cut
//! by a character count or given an ellipsis here. These functions only
//! leave out what the screen already says, or what is seldom read
//! (names.md §1.1 H1); the place that draws the result fades it when it
//! still does not fit, and keeps the whole name a hover away.

/// File-name extensions we read, longest first.
const EXTS: [&str; 9] = [
    ".dscalar.nii",
    ".dtseries.nii",
    ".nii.gz",
    ".nii",
    ".mgz",
    ".mgh",
    ".gii",
    ".dcm",
    ".json",
];

/// Entities seldom read in a row (H1): left out unless they tell siblings
/// apart.
const QUIET: [&str; 4] = ["space", "res", "den", "cohort"];

/// `name` without its extension.
pub fn stem(name: &str) -> &str {
    for ext in EXTS {
        if let Some(s) = name.strip_suffix(ext) {
            return s;
        }
    }
    name
}

/// A file name without what the screen already says: the extension, and
/// the subject and session entities at its start (`sub-01_ses-1_task-rest
/// _bold.nii.gz` → `task-rest_bold`). Unchanged when nothing would remain.
pub fn short(name: &str) -> String {
    let n = stem(name);
    let mut rest = n;
    for key in ["sub-", "ses-"] {
        if let Some(after) = rest.strip_prefix(key)
            && let Some((_, tail)) = after.split_once('_')
        {
            rest = tail;
        }
    }
    if rest.is_empty() { n } else { rest }.to_string()
}

/// The key of a BIDS entity (`space-MNI152` → `space`), if it is one.
fn key(part: &str) -> Option<&str> {
    part.split_once('-').map(|(k, _)| k)
}

/// A segmentation's name beside its image (board SubRows 03 A, names.md
/// N8): `label` is `pipeline / stem` (or a bare stem), `image` the image's
/// file name, `siblings` the other choices' labels. Returns (pipeline,
/// core): the entities shared with the image go, `desc-` keeps only its
/// value, and the seldom-read ones (space, res, …) go unless a sibling
/// differs in them.
pub fn seg(label: &str, image: &str, siblings: &[&str]) -> (String, String) {
    let (pipe, stem_) = label.split_once(" / ").unwrap_or(("", label));
    let stem_ = stem(stem_);
    let shared: Vec<&str> = stem(image).split('_').collect();
    let value_of = |s: &str, k: &str| -> Option<String> {
        let s = s.split_once(" / ").map_or(s, |(_, t)| t);
        stem(s)
            .split('_')
            .find(|p| key(p) == Some(k))
            .map(str::to_string)
    };
    let words: Vec<&str> = stem_
        .split('_')
        .filter(|p| !(p.contains('-') && shared.contains(p)))
        .filter(|p| match key(p) {
            Some(k) if QUIET.contains(&k) => {
                let mine = Some(p.to_string());
                siblings.iter().any(|s| value_of(s, k) != mine)
            }
            _ => true,
        })
        .map(|p| p.strip_prefix("desc-").unwrap_or(p))
        .filter(|p| !p.is_empty())
        .collect();
    let core = if words.is_empty() {
        stem_.to_string()
    } else {
        words.join(" ")
    };
    (pipe.to_string(), core)
}

/// A region's name split for the screen (board Pointer 07′): `core` is
/// what the row shows, `quiet` the small words that every region of its
/// atlas carries (GM / WM, ctx, ROI, the network count), `side` L or R
/// when the name says it. Characters are never changed (N5): the parts
/// only leave out what the row says elsewhere (the side mark, the source
/// column).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    pub core: String,
    pub quiet: Vec<String>,
    pub side: Option<char>,
}

fn side_word(w: &str) -> Option<char> {
    match w.to_ascii_lowercase().as_str() {
        "l" | "lh" | "left" => Some('L'),
        "r" | "rh" | "right" => Some('R'),
        _ => None,
    }
}

/// Words of FreeSurfer's run-together names, longest first (names.md §3).
const FS_WORDS: [&str; 46] = [
    "supramarginal", "parahippocampal", "pericalcarine", "transverse", "entorhinal",
    "precentral", "postcentral", "precuneus", "paracentral", "parsopercularis",
    "parsorbitalis", "parstriangularis", "fusiform", "isthmus", "cingulate",
    "posterior", "anterior", "superior", "inferior", "middle", "lateral", "medial",
    "occipital", "temporal", "frontal", "parietal", "orbitofrontal", "lingual",
    "cuneus", "insula", "temporalpole", "frontalpole", "bankssts", "caudal",
    "rostral", "opercularis", "orbitalis", "triangularis", "pars", "pole",
    "banks", "sts", "unknown", "corpuscallosum", "gyrus", "sulcus",
];

/// `caudalanteriorcingulate` → `caudal anterior cingulate`, when every
/// piece is a known word; else unchanged.
fn split_words(s: &str) -> String {
    if s.contains(['_', '-', ' ']) || s.chars().any(|c| c.is_ascii_uppercase()) {
        return s.to_string();
    }
    let mut out: Vec<&str> = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        let mut words: Vec<&str> = FS_WORDS.to_vec();
        words.sort_by_key(|w| std::cmp::Reverse(w.len()));
        let Some(w) = words.iter().find(|w| rest.starts_with(**w)) else {
            return s.to_string();
        };
        // Keep compounds that read as one (temporalpole) whole only when
        // nothing shorter fits: prefer the split.
        let w = match *w {
            "temporalpole" => "temporal",
            "frontalpole" => "frontal",
            "parsopercularis" | "parsorbitalis" | "parstriangularis" => "pars",
            x => x,
        };
        out.push(&rest[..w.len()]);
        rest = &rest[w.len()..];
    }
    out.join(" ")
}

/// Split an atlas's region name (07′ table).
pub fn region(full: &str) -> Region {
    let full = full.trim();
    let mut quiet = Vec::new();
    let mut side = None;
    // FreeSurfer: ctx-lh-x, ctx_lh_x, Left-x, wm-lh-x.
    let mut s = full.to_string();
    for (pre, q) in [("ctx-", "ctx"), ("ctx_", "ctx"), ("wm-", "wm"), ("wm_", "wm")] {
        if let Some(r) = s.strip_prefix(pre) {
            quiet.push(q.to_string());
            s = r.to_string();
            break;
        }
    }
    for (pre, sd) in [("lh-", 'L'), ("rh-", 'R'), ("lh_", 'L'), ("rh_", 'R'), ("Left-", 'L'), ("Right-", 'R'), ("Left ", 'L'), ("Right ", 'R'), ("L_", 'L'), ("R_", 'R')] {
        if let Some(r) = s.strip_prefix(pre) {
            side = Some(sd);
            s = r.to_string();
            break;
        }
    }
    // Schaefer: 7Networks_LH_SomMot_12.
    if let Some((net, r)) = s.split_once('_')
        && net.ends_with("Networks")
    {
        quiet.push(net.to_string());
        s = r.to_string();
        if let Some((h, r)) = s.split_once('_')
            && let Some(sd) = side_word(h)
        {
            side = Some(sd);
            s = r.to_string();
        }
    }
    // Juelich: "GM Primary somatosensory cortex BA3b R".
    for pre in ["GM ", "WM "] {
        if let Some(r) = s.strip_prefix(pre) {
            quiet.push(pre.trim().to_string());
            s = r.to_string();
        }
    }
    // A side at the end: "… R", "…_L".
    for sep in [' ', '_', '.'] {
        if side.is_none()
            && let Some((head, tail)) = s.rsplit_once(sep)
            && let Some(sd) = side_word(tail)
            && !head.is_empty()
        {
            side = Some(sd);
            s = head.to_string();
        }
    }
    // Glasser: …_ROI.
    if let Some(head) = s.strip_suffix("_ROI") {
        quiet.push("ROI".into());
        s = head.to_string();
    }
    let core = split_words(&s);
    Region {
        core: if core.is_empty() { full.to_string() } else { core },
        quiet,
        side,
    }
}

/// Chinese for common gyri and nuclei (board Pointer R1): shown, dim,
/// after the name in the Chinese interface. Cytoarchitectonic areas and
/// network numbers are not translated.
const GLOSS: [(&str, &str); 72] = [
    ("precentral", "中央前回"), // i18n: data (shown only in the Chinese interface)
    ("postcentral", "中央后回"), // i18n: data (shown only in the Chinese interface)
    ("superior frontal", "额上回"), // i18n: data (shown only in the Chinese interface)
    ("middle frontal", "额中回"), // i18n: data (shown only in the Chinese interface)
    ("inferior frontal", "额下回"), // i18n: data (shown only in the Chinese interface)
    ("frontal pole", "额极"), // i18n: data (shown only in the Chinese interface)
    ("frontal_sup", "额上回"), // i18n: data (shown only in the Chinese interface)
    ("frontal_mid", "额中回"), // i18n: data (shown only in the Chinese interface)
    ("frontal_inf", "额下回"), // i18n: data (shown only in the Chinese interface)
    ("insula", "岛叶"), // i18n: data (shown only in the Chinese interface)
    ("insular", "岛叶"), // i18n: data (shown only in the Chinese interface)
    ("superior temporal", "颞上回"), // i18n: data (shown only in the Chinese interface)
    ("middle temporal", "颞中回"), // i18n: data (shown only in the Chinese interface)
    ("inferior temporal", "颞下回"), // i18n: data (shown only in the Chinese interface)
    ("temporal_sup", "颞上回"), // i18n: data (shown only in the Chinese interface)
    ("temporal_mid", "颞中回"), // i18n: data (shown only in the Chinese interface)
    ("temporal_inf", "颞下回"), // i18n: data (shown only in the Chinese interface)
    ("temporal pole", "颞极"), // i18n: data (shown only in the Chinese interface)
    ("fusiform", "梭状回"), // i18n: data (shown only in the Chinese interface)
    ("parahippocampal", "海马旁回"), // i18n: data (shown only in the Chinese interface)
    ("hippocampus", "海马"), // i18n: data (shown only in the Chinese interface)
    ("amygdala", "杏仁核"), // i18n: data (shown only in the Chinese interface)
    ("thalamus", "丘脑"), // i18n: data (shown only in the Chinese interface)
    ("caudate", "尾状核"), // i18n: data (shown only in the Chinese interface)
    ("putamen", "壳核"), // i18n: data (shown only in the Chinese interface)
    ("pallidum", "苍白球"), // i18n: data (shown only in the Chinese interface)
    ("accumbens", "伏隔核"), // i18n: data (shown only in the Chinese interface)
    ("brain-stem", "脑干"), // i18n: data (shown only in the Chinese interface)
    ("brainstem", "脑干"), // i18n: data (shown only in the Chinese interface)
    ("brain stem", "脑干"), // i18n: data (shown only in the Chinese interface)
    ("cerebellum", "小脑"), // i18n: data (shown only in the Chinese interface)
    ("cerebellar", "小脑"), // i18n: data (shown only in the Chinese interface)
    ("lateral ventricle", "侧脑室"), // i18n: data (shown only in the Chinese interface)
    ("lateral-ventricle", "侧脑室"), // i18n: data (shown only in the Chinese interface)
    ("cerebral white matter", "大脑白质"), // i18n: data (shown only in the Chinese interface)
    ("cerebral-white-matter", "大脑白质"), // i18n: data (shown only in the Chinese interface)
    ("cerebral cortex", "大脑皮层"), // i18n: data (shown only in the Chinese interface)
    ("cerebral-cortex", "大脑皮层"), // i18n: data (shown only in the Chinese interface)
    ("supramarginal", "缘上回"), // i18n: data (shown only in the Chinese interface)
    ("angular", "角回"), // i18n: data (shown only in the Chinese interface)
    ("superior parietal", "顶上小叶"), // i18n: data (shown only in the Chinese interface)
    ("parietal_sup", "顶上小叶"), // i18n: data (shown only in the Chinese interface)
    ("inferior parietal", "顶下小叶"), // i18n: data (shown only in the Chinese interface)
    ("parietal_inf", "顶下小叶"), // i18n: data (shown only in the Chinese interface)
    ("precuneus", "楔前叶"), // i18n: data (shown only in the Chinese interface)
    ("cuneus", "楔叶"), // i18n: data (shown only in the Chinese interface)
    ("lingual", "舌回"), // i18n: data (shown only in the Chinese interface)
    ("lateral occipital", "枕外侧"), // i18n: data (shown only in the Chinese interface)
    ("occipital pole", "枕极"), // i18n: data (shown only in the Chinese interface)
    ("occipital_sup", "枕上回"), // i18n: data (shown only in the Chinese interface)
    ("occipital_mid", "枕中回"), // i18n: data (shown only in the Chinese interface)
    ("occipital_inf", "枕下回"), // i18n: data (shown only in the Chinese interface)
    ("intracalcarine", "距状沟内"), // i18n: data (shown only in the Chinese interface)
    ("calcarine", "距状沟"), // i18n: data (shown only in the Chinese interface)
    ("pericalcarine", "距状沟周"), // i18n: data (shown only in the Chinese interface)
    ("cingulate", "扣带回"), // i18n: data (shown only in the Chinese interface)
    ("cingulum", "扣带回"), // i18n: data (shown only in the Chinese interface)
    ("paracentral", "中央旁小叶"), // i18n: data (shown only in the Chinese interface)
    ("paracingulate", "扣带旁回"), // i18n: data (shown only in the Chinese interface)
    ("supplementary motor", "辅助运动区"), // i18n: data (shown only in the Chinese interface)
    ("supp_motor", "辅助运动区"), // i18n: data (shown only in the Chinese interface)
    ("orbitofrontal", "眶额"), // i18n: data (shown only in the Chinese interface)
    ("frontal orbital", "眶额"), // i18n: data (shown only in the Chinese interface)
    ("frontal medial", "额内侧"), // i18n: data (shown only in the Chinese interface)
    ("heschl", "颞横回"), // i18n: data (shown only in the Chinese interface)
    ("transverse temporal", "颞横回"), // i18n: data (shown only in the Chinese interface)
    ("planum temporale", "颞平面"), // i18n: data (shown only in the Chinese interface)
    ("planum polare", "极平面"), // i18n: data (shown only in the Chinese interface)
    ("rolandic", "中央沟盖"), // i18n: data (shown only in the Chinese interface)
    ("olfactory", "嗅皮层"), // i18n: data (shown only in the Chinese interface)
    ("rectus", "直回"), // i18n: data (shown only in the Chinese interface)
    ("ventral dc", "腹侧间脑"), // i18n: data (shown only in the Chinese interface)
];

/// The Chinese gloss of a region's name, when it is a common one.
pub fn gloss(full: &str) -> Option<&'static str> {
    let r = region(full);
    let low = r.core.to_ascii_lowercase();
    // Longest key first, so "superior frontal" wins over "frontal".
    let mut best: Option<(&str, &str)> = None;
    for (k, v) in GLOSS {
        if low.contains(k) && best.is_none_or(|(bk, _)| k.len() > bk.len()) {
            best = Some((k, v));
        }
    }
    best.map(|(_, v)| v)
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMG: &str = "sub-CC110033_ses-01_acq-mprage_rec-norm_T1w.nii.gz";

    #[test]
    fn short_leaves_out_subject_session_and_extension() {
        assert_eq!(
            short("sub-01_ses-1_task-rest_bold.nii.gz"),
            "task-rest_bold"
        );
        assert_eq!(short("lh.pial"), "lh.pial");
        assert_eq!(short("sub-01.nii.gz"), "sub-01");
        assert_eq!(stem("x.dscalar.nii"), "x");
    }

    #[test]
    fn a_segmentation_keeps_what_tells_it_apart() {
        let a = "fmriprep / sub-CC110033_ses-01_acq-mprage_rec-norm_space-MNI152NLin2009cAsym_res-2_desc-aparcaseg_dseg.nii.gz";
        let b = "fmriprep / sub-CC110033_ses-01_acq-mprage_rec-norm_space-MNI152NLin2009cAsym_res-2_desc-aseg_dseg.nii.gz";
        // Same space and resolution: both go (the four-line name of
        // 2026-12-02 becomes one line).
        assert_eq!(
            seg(a, IMG, &[b]),
            ("fmriprep".into(), "aparcaseg dseg".into())
        );
        assert_eq!(seg(b, IMG, &[a]).1, "aseg dseg");
    }

    #[test]
    fn a_quiet_entity_stays_when_siblings_differ_in_it() {
        let a = "fmriprep / sub-01_space-MNI152NLin2009cAsym_desc-aseg_dseg";
        let b = "fmriprep / sub-01_space-T1w_desc-aseg_dseg";
        assert_eq!(
            seg(a, "sub-01_T1w.nii.gz", &[b]).1,
            "space-MNI152NLin2009cAsym aseg dseg"
        );
        assert_eq!(seg(b, "sub-01_T1w.nii.gz", &[a]).1, "space-T1w aseg dseg");
    }

    #[test]
    fn nothing_left_keeps_the_stem() {
        assert_eq!(seg("ours / sub-01_T1w", "sub-01_T1w.nii.gz", &[]).1, "T1w");
        assert_eq!(seg("ours / sub-01", "sub-01_T1w.nii.gz", &[]).1, "sub-01");
        assert_eq!(seg("aseg.mgz", "T1.mgz", &[]), ("".into(), "aseg".into()));
    }
    #[test]
    fn region_names_keep_their_characters_and_lose_what_rows_say() {
        let r = region("7Networks_LH_SomMot_12");
        assert_eq!((r.core.as_str(), r.side, r.quiet.clone()), ("SomMot_12", Some('L'), vec!["7Networks".to_string()]));
        let r = region("Frontal_Inf_Orb_2_L");
        assert_eq!((r.core.as_str(), r.side), ("Frontal_Inf_Orb_2", Some('L')));
        let r = region("GM Primary somatosensory cortex BA3b R");
        assert_eq!((r.core.as_str(), r.side), ("Primary somatosensory cortex BA3b", Some('R')));
        assert_eq!(r.quiet, vec!["GM".to_string()]);
        let r = region("ctx_lh_G_and_S_cingul-Mid-Post");
        assert_eq!((r.core.as_str(), r.side), ("G_and_S_cingul-Mid-Post", Some('L')));
        let r = region("ctx-lh-caudalanteriorcingulate");
        assert_eq!((r.core.as_str(), r.side), ("caudal anterior cingulate", Some('L')));
        let r = region("L_V1_ROI");
        assert_eq!((r.core.as_str(), r.side, r.quiet.clone()), ("V1", Some('L'), vec!["ROI".to_string()]));
        let r = region("Lateral Occipital Cortex, superior division");
        assert_eq!((r.core.as_str(), r.side), ("Lateral Occipital Cortex, superior division", None));
        let r = region("Left-Hippocampus");
        assert_eq!((r.core.as_str(), r.side), ("Hippocampus", Some('L')));
        assert_eq!(region("Area_4a").core, "Area_4a");
    }

    #[test]
    fn common_regions_have_a_chinese_gloss() {
        assert_eq!(gloss("Precentral Gyrus"), Some("中央前回"));
        assert_eq!(gloss("Superior Frontal Gyrus"), Some("额上回"));
        assert_eq!(gloss("Left-Hippocampus"), Some("海马"));
        assert_eq!(gloss("Area_4a"), None);
        assert_eq!(gloss("7Networks_LH_SomMot_12"), None);
    }
}
