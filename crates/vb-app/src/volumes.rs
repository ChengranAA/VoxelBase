//! One door for every volume format that is not read into the brick cache:
//! MGH / MGZ and the formats of `vb_core::volfmt` (NRRD, MetaImage,
//! Analyze and NIfTI pairs, AFNI, MRtrix), plus NIfTI for layers. And the
//! formats that are recognised but not read yet, listed with a reason.

use std::path::Path;

use vb_core::Volume;

use crate::files::Issue;

/// Read through `vb_core::volfmt` or MGH (not NIfTI: that has its own
/// streaming path).
pub fn is_other_volume(path: &Path) -> bool {
    mgh(path) || vb_core::volfmt::detect(path).is_some()
}

fn mgh(path: &Path) -> bool {
    let n = path.to_string_lossy().to_ascii_lowercase();
    n.ends_with(".mgz") || n.ends_with(".mgh")
}

/// Number of frames (volumes) in a file of any supported format.
pub fn frames(path: &Path) -> Option<usize> {
    if mgh(path) {
        return vb_core::mgh::read_header(path)
            .ok()
            .map(|h| h.frames as usize);
    }
    if vb_core::volfmt::detect(path).is_some() {
        return vb_core::volfmt::read_header(path).ok().map(|h| h.frames);
    }
    vb_core::nifti::read_header(path)
        .ok()
        .map(|h| h.frames as usize)
}

/// Frame `k` of a file of any supported format.
pub fn read_frame(path: &Path, k: usize) -> Result<Volume<f32>, String> {
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    if mgh(path) {
        return vb_core::mgh::read_frame(path, k as u32).map_err(|e| err(&e));
    }
    if vb_core::volfmt::detect(path).is_some() {
        return vb_core::volfmt::read_frame(path, k).map_err(|e| err(&e));
    }
    vb_core::nifti::read_frame(path, k as u64)
        .map(|(_, v)| v)
        .map_err(|e| err(&e))
}

/// Format name for the 08 FILE page (NIfTI is named elsewhere).
pub fn format_name(path: &Path) -> Option<String> {
    if mgh(path) {
        let z = path
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".mgz");
        return Some(if z { "MGH · GZIP" } else { "MGH" }.into());
    }
    let f = vb_core::volfmt::detect(path)?;
    let gz = path.to_string_lossy().to_ascii_lowercase().ends_with(".gz");
    Some(format!("{}{}", f.name(), if gz { " · GZIP" } else { "" }))
}

/// For an AFNI dataset: the sub-brick to show as a statistic (a label
/// with Tstat, Zscr, Fstat…), else 0.
pub fn stat_frame(path: &Path) -> usize {
    vb_core::volfmt::read_header(path)
        .map(|h| {
            h.labels
                .iter()
                .position(|l| {
                    let l = l.to_ascii_lowercase();
                    ["tstat", "zscr", "z-score", "fstat", "zstat"]
                        .iter()
                        .any(|k| l.contains(k))
                })
                .unwrap_or(0)
        })
        .unwrap_or(0)
}

/// Formats recognised by name but not read yet: listed, never opened.
pub fn unsupported(path: &Path) -> Option<Issue> {
    let n = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    const CIFTI: [&str; 6] = [
        ".dscalar.nii",
        ".dtseries.nii",
        ".dlabel.nii",
        ".pscalar.nii",
        ".ptseries.nii",
        ".dconn.nii",
    ];
    if CIFTI.iter().any(|e| n.ends_with(e)) {
        return Some(Issue::not_yet("CIFTI"));
    }
    for (ext, name) in [
        (".vmr", "BRAINVOYAGER"),
        (".vtc", "BRAINVOYAGER"),
        (".vmp", "BRAINVOYAGER"),
        (".srf", "BRAINVOYAGER"),
        (".smp", "BRAINVOYAGER"),
        (".mnc", "MINC"),
        (".mnc.gz", "MINC"),
        (".par", "PAR/REC"),
    ] {
        if n.ends_with(ext) {
            return Some(Issue::not_yet(name));
        }
    }
    None
}
