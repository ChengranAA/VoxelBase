//! One door for every volume format that is not read into the brick cache:
//! MGH / MGZ and the formats of `vb_core::volfmt` (NRRD, MetaImage,
//! Analyze and NIfTI pairs, AFNI, MRtrix), plus NIfTI for layers. And the
//! formats that are recognised but not read yet, listed with a reason.

use std::path::Path;

use vb_core::Volume;

use crate::files::Issue;

/// Read here rather than streamed: MGH, `vb_core::volfmt`, MINC 1,
/// PAR/REC, BrainVoyager VMR.
pub fn is_other_volume(path: &Path) -> bool {
    mgh(path) || vb_core::volfmt::detect(path).is_some() || own(path).is_some()
}

fn mgh(path: &Path) -> bool {
    let n = path.to_string_lossy().to_ascii_lowercase();
    n.ends_with(".mgz") || n.ends_with(".mgh")
}

/// Formats with a reader module of their own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Own {
    Minc,
    ParRec,
    Vmr,
    Vtc,
    Vmp,
}

fn own(path: &Path) -> Option<Own> {
    let n = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if (n.ends_with(".mnc") || n.ends_with(".mnc.gz")) && !hdf5(path) {
        Some(Own::Minc)
    } else if n.ends_with(".par") {
        Some(Own::ParRec)
    } else if n.ends_with(".vmr") {
        Some(Own::Vmr)
    } else if n.ends_with(".vtc") {
        Some(Own::Vtc)
    } else if n.ends_with(".vmp") {
        Some(Own::Vmp)
    } else {
        None
    }
}

/// MINC 2 files are HDF5 (they start with `\x89HDF`), not read.
fn hdf5(path: &Path) -> bool {
    let mut b = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b))
        .is_ok()
        && b == *b"\x89HDF"
}

/// Number of frames (volumes) in a file of any supported format.
/// A run with fewer frames than its header promises (a PAR whose scan was
/// stopped early), in one sentence: the frames that are there still open.
pub fn stopped_early(path: &Path) -> Option<String> {
    if !matches!(own(path), Some(Own::ParRec)) {
        return None;
    }
    let h = vb_core::parrec::read_header(path).ok()?;
    let declared = h.declared.filter(|&d| d > h.frames)?;
    Some(
        crate::i18n::tr(
            "头信息写着 {d} 个动态，文件里只有 {n} 个：扫描可能中途停了，打开的是已有的这些。",
            "The header promises {d} dynamics, the file holds {n}: the scan was likely stopped early; these are what opens.",
        )
        .replace("{d}", &declared.to_string())
        .replace("{n}", &h.frames.to_string()),
    )
}

pub fn frames(path: &Path) -> Option<usize> {
    if mgh(path) {
        return vb_core::mgh::read_header(path)
            .ok()
            .map(|h| h.frames as usize);
    }
    match own(path) {
        Some(Own::Minc) => return vb_core::minc::read(path, 0).ok().map(|(n, _)| n),
        Some(Own::ParRec) => return vb_core::parrec::read_header(path).ok().map(|h| h.frames),
        Some(Own::Vmr) => return Some(1),
        Some(Own::Vtc) => return vb_core::bv::read_vtc_header(path).ok().map(|h| h.frames),
        Some(Own::Vmp) => {
            return vb_core::bv::read_vmp_header(path)
                .ok()
                .map(|h| h.names.len());
        }
        None => {}
    }
    if vb_core::volfmt::detect(path).is_some() {
        return vb_core::volfmt::read_header(path).ok().map(|h| h.frames);
    }
    vb_core::nifti::read_header(path)
        .ok()
        .map(|h| h.frames as usize)
}

/// A name for every frame: AFNI sub-brick labels and BrainVoyager map
/// names when the file has them, else 01, 02… (board ThreshOn 03 A).
pub fn frame_names(path: &Path) -> Vec<String> {
    let n = frames(path).unwrap_or(1).max(1);
    let named = match own(path) {
        Some(Own::Vmp) => vb_core::bv::read_vmp_header(path).ok().map(|h| h.names),
        Some(_) => None,
        None => afni_bricks(path).map(|(l, _)| l),
    };
    match named {
        Some(l) if l.len() == n && l.iter().all(|x| !x.trim().is_empty()) => l,
        _ => numbered(n),
    }
}

/// 01, 02… for `n` frames without names.
pub fn numbered(n: usize) -> Vec<String> {
    (1..=n.max(1)).map(|k| format!("{k:02}")).collect()
}

/// Frame `k` of a file of any supported format.
pub fn read_frame(path: &Path, k: usize) -> Result<Volume<f32>, String> {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let err = |e: &dyn std::fmt::Display| format!("{name}: {e}");
    if mgh(path) {
        return vb_core::mgh::read_frame(path, k as u32).map_err(|e| err(&e));
    }
    match own(path) {
        Some(Own::Minc) => {
            return vb_core::minc::read(path, k)
                .map(|(_, v)| v)
                .map_err(|e| err(&e));
        }
        Some(Own::ParRec) => return vb_core::parrec::read_frame(path, k).map_err(|e| err(&e)),
        Some(Own::Vmr) => return vb_core::bv::read_vmr(path).map_err(|e| err(&e)),
        Some(Own::Vtc) => return vb_core::bv::read_vtc_frame(path, k).map_err(|e| err(&e)),
        Some(Own::Vmp) => return vb_core::bv::read_vmp_map(path, k).map_err(|e| err(&e)),
        None => {}
    }
    if vb_core::volfmt::detect(path).is_some() {
        return vb_core::volfmt::read_frame(path, k).map_err(|e| err(&e));
    }
    vb_core::nifti::read_frame(path, k as u64)
        .map(|(_, v)| v)
        .map_err(|e| crate::open::unreadable(path, &e))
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
    match own(path) {
        Some(Own::Minc) => return Some("MINC 1".into()),
        Some(Own::ParRec) => return Some("PAR/REC".into()),
        Some(Own::Vmr) => return Some("BRAINVOYAGER VMR".into()),
        Some(Own::Vtc) => return Some("BRAINVOYAGER VTC".into()),
        Some(Own::Vmp) => return Some("BRAINVOYAGER VMP".into()),
        None => {}
    }
    let f = vb_core::volfmt::detect(path)?;
    let gz = path.to_string_lossy().to_ascii_lowercase().ends_with(".gz");
    Some(format!("{}{}", f.name(), if gz { " · GZIP" } else { "" }))
}

/// AFNI's sub-brick labels and statistics: from a .HEAD, or from the
/// extension AFNI writes into a NIfTI file.
fn afni_bricks(path: &Path) -> Option<(Vec<String>, Vec<vb_core::nifti::StatIntent>)> {
    if mgh(path) || own(path).is_some() {
        return None;
    }
    match vb_core::volfmt::detect(path) {
        Some(vb_core::volfmt::Format::Afni) => {
            vb_core::volfmt::read_header(path).ok().map(|h| (h.labels, h.stats))
        }
        Some(_) => None,
        None => vb_core::nifti::read_afni_extension(path)
            .ok()
            .flatten()
            .map(|a| (a.labels, a.stats)),
    }
}

/// For an AFNI dataset: the sub-brick to show as a statistic (a label
/// with Tstat, Zscr, Fstat…), else 0.
pub fn stat_frame(path: &Path) -> usize {
    afni_bricks(path)
        .and_then(|(labels, _)| {
            labels.iter().position(|l| {
                let l = l.to_ascii_lowercase();
                ["tstat", "zscr", "z-score", "fstat", "zstat"]
                    .iter()
                    .any(|k| l.contains(k))
            })
        })
        .unwrap_or(0)
}

/// What frame `k` of a file says it is (board ColorMaps T1): AFNI's
/// BRICK_STATAUX (a .HEAD, or a NIfTI's AFNI extension), else NIfTI's
/// intent (one for all frames); nothing for the other formats.
pub fn frame_stat(path: &Path, k: usize) -> vb_core::nifti::StatIntent {
    if mgh(path) || own(path).is_some() {
        return Default::default();
    }
    if let Some((_, stats)) = afni_bricks(path) {
        return stats.get(k).copied().unwrap_or_default();
    }
    if vb_core::volfmt::detect(path).is_some() {
        return Default::default();
    }
    vb_core::nifti::read_header(path).map(|h| h.intent).unwrap_or_default()
}

/// Whether the file says, frame by frame, which frames are statistics
/// (AFNI): a frame it says nothing of is then no statistic, not a guess.
pub fn frames_say(path: &Path) -> bool {
    afni_bricks(path).is_some_and(|(_, stats)| stats.iter().any(|s| s.code != 0))
}

/// The space a format's grid is in, when it is not scanner RAS.
pub fn space_name(path: &Path) -> Option<&'static str> {
    matches!(own(path), Some(Own::Vmr | Own::Vtc | Own::Vmp)).then_some("BV SYSTEM")
}

/// Formats recognised by name but not read yet: listed, never opened.
pub fn unsupported(path: &Path) -> Option<Issue> {
    let n = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    // Parcellated and connectivity CIFTI (dense ones are surface maps).
    const CIFTI: [&str; 3] = [".pscalar.nii", ".ptseries.nii", ".dconn.nii"];
    if CIFTI.iter().any(|e| n.ends_with(e)) {
        return Some(Issue::not_yet("CIFTI"));
    }
    if (n.ends_with(".mnc") || n.ends_with(".mnc.gz")) && hdf5(path) {
        return Some(Issue::not_yet("MINC 2"));
    }
    None
}
