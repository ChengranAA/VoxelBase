//! Export from the secondary menu (formats.md §4E): any image that reads —
//! DICOM stacks, Siemens mosaics, NIfTI — written as NIfTI (`.nii.gz`, the
//! default, or `.nii.zst`), optionally with a BIDS-style JSON sidecar.
//!
//! Exports go where edits go (§4F): beside a DICOM folder, into
//! `derivatives/voxelbase/` for BIDS, beside the file in a plain folder. The
//! original is never written. The sidecar holds whitelisted acquisition
//! fields only — never patient information.

use std::path::{Path, PathBuf};

use dicom_dictionary_std::tags;
use dicom_object::OpenFileOptions;
use vb_core::Volume;

use crate::files::{Entry, Workspace};

/// What the export submenu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// `.nii.gz` (the default).
    Gzip,
    /// `.nii.zst`.
    Zstd,
    /// `.nii.gz` plus a `.json` sidecar.
    GzipJson,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Gzip, Format::Zstd, Format::GzipJson];

    pub fn extension(self) -> &'static str {
        match self {
            Format::Zstd => ".nii.zst",
            Format::Gzip | Format::GzipJson => ".nii.gz",
        }
    }

    /// Menu label (English capitals like every menu tag).
    pub fn label(self) -> &'static str {
        match self {
            Format::Gzip => "NIFTI",
            Format::Zstd => "NIFTI · ZSTANDARD",
            Format::GzipJson => "NIFTI + JSON",
        }
    }

    pub fn note(self) -> &'static str {
        match self {
            Format::Gzip => ".nii.gz",
            Format::Zstd => ".nii.zst",
            Format::GzipJson => ".nii.gz + .json",
        }
    }
}

/// Whether the entry can be exported (every image that reads; a series
/// with an issue cannot).
pub fn can_export(e: &Entry) -> bool {
    e.issue().is_none() && e.class.opens()
}

/// Where an export of entry `i` goes.
pub fn target(ws: &Workspace, i: usize, format: Format) -> PathBuf {
    let e = &ws.images[i];
    let save = ws.save_target(i);
    let dir = save.parent().unwrap_or(&ws.root).to_path_buf();
    let stem = match &e.dicom {
        Some(s) => s.file_stem(),
        None => e.name.stem.clone(),
    };
    // Never onto the original, nor onto any file already there (issue
    // #34: `anatomy.nii` exported beside a different `anatomy.nii.gz`):
    // the first free name of `stem`, `stem_export`, `stem_export-2`, …
    // (with the sidecar free too).
    let ext = format.extension();
    let taken = |p: &Path| {
        p == e.path
            || p.exists()
            || (format == Format::GzipJson
                && p.with_file_name(format!("{}.json", nifti_stem(p))).exists())
    };
    std::iter::once(format!("{stem}{ext}"))
        .chain(std::iter::once(format!("{stem}_export{ext}")))
        .chain((2..).map(|k| format!("{stem}_export-{k}{ext}")))
        .map(|name| dir.join(name))
        .find(|p| !taken(p))
        .unwrap_or_else(|| dir.join(format!("{stem}_export{ext}")))
}

/// A NIfTI path's name without `.nii`, `.nii.gz` or `.nii.zst`.
fn nifti_stem(p: &Path) -> String {
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    vb_core::nifti::file_stem(&name).unwrap_or(&name).to_string()
}

/// Export entry `i`; `progress` gets 0..1. Returns the written image.
pub fn export(
    ws: &Workspace,
    i: usize,
    format: Format,
    mut progress: impl FnMut(f64),
) -> Result<PathBuf, String> {
    let e = &ws.images[i];
    if let Some(issue) = e.issue() {
        return Err(issue.sentence().to_owned());
    }
    let out = target(ws, i, format);
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    }
    let mut tr = None;
    match &e.dicom {
        Some(s) if s.mosaic => {
            let m = crate::dicom::mosaic::MosaicSeries::open(&s.files)?;
            let n = m.frame_count();
            let mut frames = Vec::with_capacity(n);
            for k in 0..n {
                frames.push(m.frame(k)?);
                progress(0.95 * (k + 1) as f64 / n as f64);
            }
            tr = m.tr_seconds();
            write(&out, &frames, tr.unwrap_or(1.0), Default::default())?;
        }
        Some(s) if s.volumes > 1 => {
            let vols = crate::dicom::split_volumes(s)?;
            let n = vols.len();
            let mut frames = Vec::with_capacity(n);
            for (k, v) in vols.iter().enumerate() {
                frames.push(crate::dicom::read(v, |_| {})?);
                progress(0.95 * (k + 1) as f64 / n as f64);
            }
            tr = s.tr_ms.map(|t| t as f64 / 1e3);
            write(&out, &frames, tr.unwrap_or(1.0), Default::default())?;
        }
        Some(s) => {
            let v = crate::dicom::read(s, |p| progress(0.9 * p))?;
            write(&out, std::slice::from_ref(&v), 1.0, Default::default())?;
        }
        None if crate::volumes::is_other_volume(&e.path) => {
            let n = crate::volumes::frames(&e.path).unwrap_or(1).max(1);
            let mut frames = Vec::with_capacity(n);
            for k in 0..n {
                frames.push(crate::volumes::read_frame(&e.path, k)?);
                progress(0.95 * (k + 1) as f64 / n as f64);
            }
            write(&out, &frames, 1.0, Default::default())?;
        }
        None => {
            let h = vb_core::nifti::read_header(&e.path).map_err(|err| err.to_string())?;
            let n = h.frames.max(1);
            let mut frames = Vec::with_capacity(n as usize);
            for k in 0..n {
                let (_, v) =
                    vb_core::nifti::read_frame(&e.path, k).map_err(|err| err.to_string())?;
                frames.push(v);
                progress(0.95 * (k + 1) as f64 / n as f64);
            }
            // The writer stores seconds (issue #15: the source may be in
            // ms or µs).
            let secs = h.tr_seconds().unwrap_or(h.pixdim[3]);
            if n > 1 {
                tr = Some(secs);
            }
            let forms = vb_core::nifti::Forms::of_header(&h);
            // The header extensions go along (issue #35: an AFNI bucket's
            // frame labels and degrees of freedom).
            let ext = vb_core::nifti::read_extensions(&e.path).unwrap_or_default();
            if ext.is_empty() {
                write(&out, &frames, secs.max(f64::MIN_POSITIVE), forms)?;
            } else {
                vb_core::nifti::write_series_with(&out, &frames, secs.max(f64::MIN_POSITIVE), forms, &ext)
                    .map_err(|err| err.to_string())?;
            }
        }
    }
    if format == Format::GzipJson {
        let json = sidecar(e, tr);
        let name = out
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let stem = vb_core::nifti::file_stem(&name)
            .unwrap_or(&name)
            .to_string();
        std::fs::write(out.with_file_name(format!("{stem}.json")), json)
            .map_err(|err| err.to_string())?;
    }
    progress(1.0);
    Ok(out)
}

/// Write `frames` in the space `forms` says (a NIfTI source's own codes,
/// issue #17; scanner for DICOM and other formats).
fn write(path: &Path, frames: &[Volume<f32>], tr: f64, forms: vb_core::nifti::Forms) -> Result<(), String> {
    if frames.len() == 1 {
        vb_core::nifti::write_volume_in(path, &frames[0], forms)
    } else {
        vb_core::nifti::write_series_in(path, frames, tr, forms)
    }
    .map_err(|err| err.to_string())
}

/// The fields a sidecar may carry: acquisition parameters only.
pub const SIDECAR_FIELDS: [&str; 12] = [
    "Modality",
    "MagneticFieldStrength",
    "Manufacturer",
    "ManufacturersModelName",
    "SeriesDescription",
    "SeriesNumber",
    "ProtocolName",
    "RepetitionTime",
    "EchoTime",
    "FlipAngle",
    "SliceThickness",
    "PhaseEncodingAxis",
];

/// A BIDS-style JSON sidecar (times in seconds). For DICOM the fields come
/// from the first file's header, by whitelist; for NIfTI only the TR.
pub fn sidecar(e: &Entry, tr: Option<f64>) -> String {
    let mut fields: Vec<(&str, String)> = Vec::new();
    let quote = |s: &str| {
        let escaped: String = s
            .chars()
            .flat_map(|c| match c {
                '"' => vec!['\\', '"'],
                '\\' => vec!['\\', '\\'],
                c if c.is_control() => vec![],
                c => vec![c],
            })
            .collect();
        format!("\"{escaped}\"")
    };
    if let Some(s) = &e.dicom
        && let Some(first) = s.files.first()
        && let Ok(obj) = OpenFileOptions::new()
            .read_until(tags::PIXEL_DATA)
            .open_file(first)
    {
        let text = |tag| {
            obj.element(tag)
                .ok()
                .and_then(|v| {
                    v.to_str()
                        .ok()
                        .map(|t| t.trim_matches([' ', '\0']).to_string())
                })
                .filter(|t| !t.is_empty())
        };
        let num = |tag| text(tag).and_then(|t| t.split('\\').next()?.trim().parse::<f64>().ok());
        let ms = |tag| num(tag).map(|v| format!("{}", v / 1000.0));
        let put_text = |fields: &mut Vec<(&str, String)>, key, tag| {
            if let Some(v) = text(tag) {
                fields.push((key, quote(&v)));
            }
        };
        put_text(&mut fields, "Modality", tags::MODALITY);
        if let Some(v) = num(tags::MAGNETIC_FIELD_STRENGTH) {
            fields.push(("MagneticFieldStrength", format!("{v}")));
        }
        put_text(&mut fields, "Manufacturer", tags::MANUFACTURER);
        put_text(
            &mut fields,
            "ManufacturersModelName",
            tags::MANUFACTURER_MODEL_NAME,
        );
        put_text(&mut fields, "SeriesDescription", tags::SERIES_DESCRIPTION);
        if let Some(v) = num(tags::SERIES_NUMBER) {
            fields.push(("SeriesNumber", format!("{}", v as i64)));
        }
        put_text(&mut fields, "ProtocolName", tags::PROTOCOL_NAME);
        if let Some(v) = ms(tags::REPETITION_TIME) {
            fields.push(("RepetitionTime", v));
        }
        if let Some(v) = ms(tags::ECHO_TIME) {
            fields.push(("EchoTime", v));
        }
        if let Some(v) = num(tags::FLIP_ANGLE) {
            fields.push(("FlipAngle", format!("{v}")));
        }
        if let Some(v) = num(tags::SLICE_THICKNESS) {
            fields.push(("SliceThickness", format!("{v}")));
        }
        // ROW → columns change along i; COL → along j (no sign: the
        // polarity is not in the standard header).
        match text(tags::IN_PLANE_PHASE_ENCODING_DIRECTION).as_deref() {
            Some("ROW") => fields.push(("PhaseEncodingAxis", quote("i"))),
            Some("COL") => fields.push(("PhaseEncodingAxis", quote("j"))),
            _ => {}
        }
    } else if let Some(tr) = tr {
        fields.push(("RepetitionTime", format!("{tr}")));
    }
    debug_assert!(fields.iter().all(|(k, _)| SIDECAR_FIELDS.contains(k)));
    let body: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("  \"{k}\": {v}"))
        .collect();
    format!("{{\n{}\n}}\n", body.join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dicom_series_exports_beside_its_folder_with_a_clean_sidecar() {
        let base = std::env::temp_dir().join(format!("vb-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("P0142");
        crate::dicom::testdata::stack(&root, "1.2.3.2", 2, "t1_mprage_sag");
        let ws = Workspace::scan_dicom(&root);
        let out = export(&ws, 0, Format::GzipJson, |_| {}).unwrap();
        assert_eq!(out, base.join("P0142-voxelbase/002_t1_mprage_sag.nii.gz"));
        let v = vb_core::nifti::read_volume(&out).unwrap();
        let direct = crate::dicom::read(ws.images[0].dicom.as_ref().unwrap(), |_| {}).unwrap();
        assert_eq!(v.dims, direct.dims);
        assert_eq!(v.data, direct.data);
        for (a, b) in v
            .affine
            .0
            .iter()
            .flatten()
            .zip(direct.affine.0.iter().flatten())
        {
            assert!((a - b).abs() < 1e-3);
        }
        let json =
            std::fs::read_to_string(base.join("P0142-voxelbase/002_t1_mprage_sag.json")).unwrap();
        assert!(json.contains("\"RepetitionTime\": 2.3"), "{json}");
        assert!(json.contains("\"SeriesNumber\": 2"), "{json}");
        assert!(!json.contains("Doe") && !json.contains("Patient"), "{json}");
        for line in json.lines().filter(|l| l.contains(':')) {
            let key = line
                .trim()
                .trim_start_matches('"')
                .split('"')
                .next()
                .unwrap();
            assert!(SIDECAR_FIELDS.contains(&key), "{key}");
        }
        // Zstandard next to it.
        let zst = export(&ws, 0, Format::Zstd, |_| {}).unwrap();
        assert!(zst.to_string_lossy().ends_with("002_t1_mprage_sag.nii.zst"));
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_nifti_export_never_overwrites_its_original() {
        let dir = std::env::temp_dir().join(format!("vb-export-nii-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (img, _) = vb_core::synthetic::mp2rage_phantom();
        let src = dir.join("T1w.nii.gz");
        // An MNI file (issue #17): the export says MNI too.
        let mni = vb_core::nifti::Forms { qform: 4, sform: 4, kept: None };
        vb_core::nifti::write_volume_in(&src, &img, mni).unwrap();
        let before = std::fs::read(&src).unwrap();
        let ws = Workspace::scan(&dir);
        let out = export(&ws, 0, Format::Gzip, |_| {}).unwrap();
        assert_ne!(out, src);
        assert_eq!(std::fs::read(&src).unwrap(), before);
        let zst = export(&ws, 0, Format::Zstd, |_| {}).unwrap();
        assert_eq!(zst, dir.join("T1w.nii.zst"));
        assert_eq!(vb_core::nifti::read_volume(&zst).unwrap().data, img.data);
        assert_eq!(vb_core::nifti::Forms::of(&zst).map(|f| f.codes()), Some(mni.codes()));
        assert_eq!(vb_core::nifti::Forms::of(&out).map(|f| f.codes()), Some(mni.codes()));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_export_never_lands_on_a_file_that_is_there() {
        // Issue #34: anatomy.nii exported beside a different
        // anatomy.nii.gz; issue #35: an AFNI bucket keeps its labels.
        let dir = std::env::temp_dir().join(format!("vb-export-free-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let v = Volume::filled(vb_core::Dims([3, 3, 3]), vb_core::Affine::from_spacing([1.0; 3]), 1.0f32);
        let w = Volume::filled(v.dims, v.affine, 2.0f32);
        let src = dir.join("anatomy.nii");
        vb_core::nifti::write_volume(&src, &v).unwrap();
        let xml = "<AFNI_attributes>\n<AFNI_atr ni_type=\"String\" ni_dimen=\"1\" atr_name=\"BRICK_LABS\" >\n \"T_stat\"\n</AFNI_atr>\n</AFNI_attributes>";
        vb_core::nifti::add_extension(&src, 4, xml.as_bytes()).unwrap();
        let other = dir.join("anatomy.nii.gz");
        vb_core::nifti::write_volume(&other, &w).unwrap();
        let before = std::fs::read(&other).unwrap();
        let ws = Workspace::scan(&dir);
        let i = ws.images.iter().position(|e| e.path == src).unwrap();
        let out = export(&ws, i, Format::Gzip, |_| {}).unwrap();
        assert_eq!(out, dir.join("anatomy_export.nii.gz"));
        assert_eq!(std::fs::read(&other).unwrap(), before, "the other file untouched");
        // Again: a third name, not over the first export.
        let ws = Workspace::scan(&dir);
        let i = ws.images.iter().position(|e| e.path == src).unwrap();
        assert_eq!(export(&ws, i, Format::Gzip, |_| {}).unwrap(), dir.join("anatomy_export-2.nii.gz"));
        let labels = vb_core::nifti::read_afni_extension(&out).unwrap().unwrap().labels;
        assert_eq!(labels, ["T_stat"]);
        std::fs::remove_dir_all(&dir).ok();
    }
}
