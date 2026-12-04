//! The space a file says it is in (board SpaceCheck 01): from its BIDS
//! name (`space-`), its header (NIfTI sform / qform code, AFNI's view),
//! or where it came from (FreeSurfer's `surf/`, a BIDS file of a subject
//! without `space-`). Never from its coordinates (R1). A base and a layer
//! that say different spaces are not drawn together until asked (02 A);
//! one that says nothing is drawn, marked unverified (05 A).

use std::path::Path;

/// Where a file is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Space {
    /// A template: `MNI152NLin2009cAsym`, `MNI` (a header's code 4,
    /// which names no version: R3), `Talairach`, `fsaverage`, `fsLR`.
    Template(String),
    /// A subject's own space; the subject when the file says it.
    Native(Option<String>),
    /// The file does not say.
    Unknown,
}

/// A base and a layer, compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agree {
    Same,
    Differ,
    /// One of them does not say.
    Unknown,
}

impl Space {
    /// Surface templates: never on a volume (R3).
    fn surface_only(&self) -> bool {
        matches!(self, Space::Template(t) if {
            let t = t.to_ascii_lowercase();
            t.starts_with("fsaverage") || t == "fslr"
        })
    }

    /// Short words for a row: `MNI152NLin2009cAsym`, `本人 sub-01`.
    pub fn words(&self) -> String {
        let en = crate::i18n::english();
        match self {
            Space::Template(t) => t.clone(),
            Space::Native(Some(s)) => {
                if en {
                    format!("native {s}")
                } else {
                    format!("本人 {s}")
                }
            }
            Space::Native(None) => (if en { "native" } else { "本人" }).to_string(),
            Space::Unknown => (if en { "unverified" } else { "未核实" }).to_string(),
        }
    }
}

/// Whether a layer in `layer` may be drawn on a base in `base`. A grid of
/// its own is no other space (R2): only the names are compared.
pub fn agree(base: &Space, layer: &Space) -> Agree {
    if layer.surface_only() {
        return Agree::Differ;
    }
    match (base, layer) {
        (Space::Unknown, _) | (_, Space::Unknown) => Agree::Unknown,
        (Space::Native(a), Space::Native(b)) => match (a, b) {
            // R6: subjects compared only when both say theirs.
            (Some(a), Some(b)) if a != b => Agree::Differ,
            _ => Agree::Same,
        },
        (Space::Template(a), Space::Template(b)) => {
            let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
            let mni = |t: &str| t.starts_with("mni") || t.starts_with("icbm");
            // `MNI` names no version: any MNI template is it (R3).
            if a == b || (mni(&a) && mni(&b) && (a == "mni" || b == "mni")) {
                Agree::Same
            } else {
                Agree::Differ
            }
        }
        _ => Agree::Differ,
    }
}

/// The subject a path names: `sub-01` in the file name, else a folder.
fn bids_subject(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy().to_string();
    name.split(['_', '.'])
        .find(|p| p.starts_with("sub-") && p.len() > 4)
        .map(str::to_string)
        .or_else(|| {
            path.ancestors()
                .skip(1)
                .filter_map(|a| a.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .find(|n| n.starts_with("sub-") && n.len() > 4)
        })
}

/// The `space-` a BIDS name says, as a space.
fn from_name(name: &str, path: &Path) -> Option<Space> {
    let stem = name.split('.').next().unwrap_or(name);
    let v = stem.split('_').find_map(|p| p.strip_prefix("space-"))?;
    let lv = v.to_ascii_lowercase();
    Some(match lv.as_str() {
        "t1w" | "t2w" | "orig" | "fsnative" | "anat" | "native" | "scanner" | "boldref" | "func" => {
            Space::Native(bids_subject(path))
        }
        "fslr" => Space::Template("fsLR".into()),
        _ if lv.starts_with("tal") => Space::Template("Talairach".into()),
        _ => Space::Template(v.to_string()),
    })
}

/// A FreeSurfer subject's file (`<subject>/surf/lh.pial`,
/// `<subject>/mri/T1.mgz`): the subject's space, named by its folder.
fn freesurfer(path: &Path) -> Option<Space> {
    let dir = path.parent()?;
    let kind = dir.file_name()?.to_string_lossy();
    if kind != "surf" && kind != "mri" && kind != "label" {
        return None;
    }
    let subject = dir.parent()?.file_name()?.to_string_lossy().to_string();
    if subject == "fsaverage" || subject.starts_with("fsaverage") {
        return Some(Space::Template(subject));
    }
    // A FreeSurfer subject folder in BIDS derivatives is named `sub-01`;
    // elsewhere the folder name is all there is.
    let fs_dir = dir.parent()?;
    let is_fs = fs_dir.join("surf").is_dir() || fs_dir.join("mri").is_dir() || kind == "surf";
    is_fs.then_some(Space::Native(Some(subject)))
}

/// What a file says about its space (01), in order: its BIDS name, a
/// FreeSurfer subject folder, its header, a BIDS subject's file without
/// `space-` (a subject's own space, as BIDS has it). `header` is the
/// NIfTI (sform, qform) codes when it is a NIfTI.
pub fn of_file(path: &Path, header: Option<(i32, i32)>) -> Space {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if let Some(s) = from_name(&name, path) {
        return s;
    }
    if let Some(s) = freesurfer(path) {
        return s;
    }
    let low = name.to_ascii_lowercase();
    if low.contains("+tlrc.") {
        return Space::Template("Talairach".into());
    }
    if low.contains("+orig.") {
        return Space::Native(None);
    }
    if let Some((sform, qform)) = header {
        let code = if sform > 0 { sform } else { qform };
        match code {
            4 => return Space::Template("MNI".into()),
            3 => return Space::Template("Talairach".into()),
            // Scanner coordinates: some subject's own space (R6).
            1 => return Space::Native(bids_subject(path).filter(|_| name.starts_with("sub-"))),
            // 2 (aligned to something) and 0 say nothing of which space.
            _ => {}
        }
    }
    if name.starts_with("sub-") {
        return Space::Native(bids_subject(path));
    }
    Space::Unknown
}

/// [`of_file`], reading a NIfTI's header for its codes.
pub fn of_path(path: &Path) -> Space {
    let low = path.to_string_lossy().to_ascii_lowercase();
    let nifti = low.ends_with(".nii") || low.ends_with(".nii.gz");
    let codes = nifti
        .then(|| vb_core::nifti::read_header(path).ok())
        .flatten()
        .map(|h| (h.sform_code, h.qform_code));
    of_file(path, codes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn t(s: &str) -> Space {
        Space::Template(s.into())
    }
    fn me(s: &str) -> Space {
        Space::Native(Some(s.into()))
    }

    #[test]
    fn the_seven_files_of_board_01() {
        let p = Path::new;
        let mni = of_file(
            p("/d/derivatives/fmriprep/sub-01/anat/sub-01_space-MNI152NLin2009cAsym_res-2_desc-preproc_T1w.nii.gz"),
            Some((4, 4)),
        );
        assert_eq!(mni, t("MNI152NLin2009cAsym"), "space- first; res- is a grid");
        assert_eq!(
            of_file(p("/d/derivatives/fmriprep/sub-01/anat/sub-01_desc-preproc_T1w.nii.gz"), Some((2, 1))),
            me("sub-01")
        );
        assert_eq!(of_file(p("/d/sourcedata/freesurfer/sub-01/surf/lh.pial"), None), me("sub-01"));
        assert_eq!(
            of_file(p("/d/derivatives/fmriprep/sub-01/anat/sub-01_hemi-L_space-fsaverage_pial.surf.gii"), None),
            t("fsaverage")
        );
        assert_eq!(of_file(p("/x/zstat1.nii.gz"), Some((4, 0))), t("MNI"));
        assert_eq!(of_file(p("/x/zstat1.nii.gz"), Some((1, 1))), Space::Native(None));
        assert_eq!(of_file(p("/x/stats.nii"), Some((0, 0))), Space::Unknown);
        assert_eq!(of_file(p("/x/stats.nii"), Some((2, 2))), Space::Unknown, "aligned: to what?");
        assert_eq!(of_file(p("/x/stats+tlrc.HEAD"), None), t("Talairach"));
    }

    #[test]
    fn spaces_agree_by_name_not_grid() {
        let mni = t("MNI152NLin2009cAsym");
        // Issue #5: a native pial on MNI.
        assert_eq!(agree(&mni, &me("sub-01")), Agree::Differ);
        assert_eq!(agree(&me("sub-01"), &me("sub-01")), Agree::Same);
        assert_eq!(agree(&me("sub-01"), &me("sub-02")), Agree::Differ, "R6");
        assert_eq!(agree(&me("sub-01"), &Space::Native(None)), Agree::Same);
        assert_eq!(agree(&mni, &t("MNI")), Agree::Same, "R3: code 4 is any MNI");
        assert_eq!(agree(&mni, &t("MNI152NLin6Asym")), Agree::Differ);
        assert_eq!(agree(&mni, &t("fsaverage")), Agree::Differ, "fsaverage never on a volume");
        assert_eq!(agree(&mni, &Space::Unknown), Agree::Unknown);
        assert_eq!(agree(&Space::Unknown, &mni), Agree::Unknown);
    }
}
