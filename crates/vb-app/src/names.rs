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
}
