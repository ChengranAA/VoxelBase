//! What the 08 FILE page says about the open file (design: formats.md §4C,
//! board Formats). Fixed fields in a fixed order: KIND, FORMAT, GRID, SPACE,
//! SERIES and PATIENT (DICOM), FROM, SOURCE. Built once when a file opens,
//! from its header, the workspace entry and the opened grid — never from
//! patient information: for DICOM the PATIENT field always says HIDDEN.

use std::path::Path;

use vb_core::{Affine, Dims};

use crate::files::{Entry, Issue, Kind, Workspace};

/// One `KEY value` row. `quiet` rows are drawn in reference grey.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub key: &'static str,
    pub value: String,
    pub quiet: bool,
}

/// Everything the page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct FileInfo {
    /// File or series name (T0 of the page).
    pub name: String,
    /// The page's corner tag: `VOLUME`, `4D`, or the issue word.
    pub class: &'static str,
    pub fields: Vec<Field>,
    pub issue: Option<Issue>,
}

/// Format name of a NIfTI file, from its first bytes: `NIFTI-1 · GZIP`.
pub fn nifti_format(path: &Path) -> String {
    let compression = {
        let mut magic = [0u8; 4];
        let n = std::fs::File::open(path)
            .and_then(|mut f| std::io::Read::read(&mut f, &mut magic))
            .unwrap_or(0);
        if n >= 2 && magic[..2] == [0x1f, 0x8b] {
            " · GZIP"
        } else if n == 4 && magic == [0x28, 0xb5, 0x2f, 0xfd] {
            " · ZSTD"
        } else {
            ""
        }
    };
    match vb_core::nifti::read_header(path) {
        Ok(h) => format!("NIFTI-{}{compression} · {}", h.version, type_word(h.datatype)),
        Err(_) => format!("NIFTI{compression}"),
    }
}

/// How the values are stored, as tools print it.
fn type_word(t: vb_core::nifti::DataType) -> &'static str {
    use vb_core::nifti::DataType as T;
    match t {
        T::U8 => "UINT8",
        T::I8 => "INT8",
        T::I16 => "INT16",
        T::U16 => "UINT16",
        T::I32 => "INT32",
        T::U32 => "UINT32",
        T::F32 => "FLOAT32",
        T::F64 => "FLOAT64",
        T::Rgb24 => "RGB24",
    }
}

/// A NIfTI file's scaling (`scl_slope`, `scl_inter`) when it changes the
/// stored numbers: the values shown are the scaled ones, and a researcher
/// comparing with another tool needs to know. `None` for 1 and 0 (or a
/// slope of 0, which means none).
pub fn nifti_scale(path: &Path) -> Option<String> {
    let h = vb_core::nifti::read_header(path).ok()?;
    let (m, b) = (h.scl_slope, h.scl_inter);
    if m == 0.0 || !m.is_finite() || ((m - 1.0).abs() < 1e-12 && b == 0.0) {
        return None;
    }
    Some(if b == 0.0 { format!("×{m}") } else { format!("×{m} {} {}", if b < 0.0 { "−" } else { "+" }, b.abs()) })
}

/// A NIfTI file's placement when it needs a word: both forms set and
/// they disagree (tools that read the other one put the image elsewhere;
/// the farthest corner apart, in mm), or neither set (only the voxel
/// size is known). `None` in the usual case, where SPACE says enough.
pub fn nifti_xform(path: &Path) -> Option<String> {
    let h = vb_core::nifti::read_header(path).ok()?;
    if h.sform_code <= 0 && h.qform_code <= 0 {
        return Some("NONE · VOXEL SIZE ONLY".into());
    }
    let q = h.qform_affine.filter(|_| h.sform_code > 0)?;
    let [x, y, z] = h.dims.0.map(|d| f64::from(d.max(1) - 1));
    let far = (0..8)
        .map(|i| {
            let p = [x * f64::from(i & 1), y * f64::from((i >> 1) & 1), z * f64::from((i >> 2) & 1)];
            let (a, b) = (h.affine.apply(p), q.apply(p));
            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
        })
        .fold(0.0, f64::max);
    (far >= 0.5).then(|| format!("SFORM ≠ QFORM · {far:.1} MM APART"))
}

/// Space of a NIfTI file: the BIDS `space-` entity, else from its form
/// codes (scanner, aligned, Talairach, MNI).
pub fn nifti_space(entry: Option<&Entry>, path: &Path) -> String {
    if let Some(space) = entry.and_then(|e| e.name.get("space")) {
        return space.to_string();
    }
    let code = vb_core::nifti::read_header(path)
        .map(|h| {
            if h.sform_code > 0 {
                h.sform_code
            } else {
                h.qform_code
            }
        })
        .unwrap_or(0);
    match code {
        2 => "ALIGNED",
        3 => "TALAIRACH",
        4 => "MNI 152",
        _ => "SCANNER RAS",
    }
    .to_string()
}

/// `176×256×256 · 1.00 MM` (voxel size when isotropic, else all three),
/// plus ` · 150 VOL` for a 4D run.
/// Which way each voxel axis runs in world space, as the three letters
/// tools print (`RAS`, `LAS`, `LPI`): the world axis each one follows most,
/// with its sign. A flipped first axis (LAS, as many scanners write) is
/// what a researcher checks before trusting left and right.
pub fn orientation(affine: &Affine) -> String {
    let m = affine.0;
    (0..3)
        .map(|j| {
            let (i, v) = (0..3)
                .map(|i| (i, m[i][j]))
                .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .unwrap_or((j, 1.0));
            let pos = ['R', 'A', 'S'];
            let neg = ['L', 'P', 'I'];
            if v >= 0.0 { pos[i] } else { neg[i] }
        })
        .collect()
}

pub fn grid(dims: Dims, affine: &Affine, frames: usize) -> String {
    let [x, y, z] = dims.0;
    let s = affine.spacing();
    let size = if (s[0] - s[1]).abs() < 1e-3 && (s[1] - s[2]).abs() < 1e-3 {
        format!("{:.2} MM", s[0])
    } else {
        format!("{:.2}×{:.2}×{:.2} MM", s[0], s[1], s[2])
    };
    let mut out = format!("{x}×{y}×{z} · {size}");
    if frames > 1 {
        out.push_str(&format!(" · {frames} VOL"));
    }
    out
}

/// The page for the open image. `opened` is the grid as loaded (dims,
/// affine, frames) when the file is open; an entry that cannot be opened
/// passes `None` and shows its issue.
pub fn describe(
    ws: Option<&Workspace>,
    entry: Option<&Entry>,
    path: &Path,
    opened: Option<(Dims, Affine, usize)>,
) -> FileInfo {
    let field = |key, value: String| Field {
        quiet: value == "—",
        key,
        value,
    };
    let series = entry.and_then(|e| e.dicom.as_ref());
    let issue = entry.and_then(|e| e.issue().cloned());
    let frames = opened.map_or(1, |o| o.2);
    let class = match (&issue, series.is_some_and(|s| s.is_4d()) || frames > 1) {
        (Some(i), _) => i.word,
        (None, true) => "4D",
        (None, false) => "VOLUME",
    };
    let kind = if frames > 1 || series.is_some_and(|s| s.is_4d()) {
        crate::i18n::tr("4D 序列", "4D SERIES")
    } else {
        crate::i18n::tr("体积", "VOLUME")
    };
    let mut fields = vec![field("KIND", kind.to_string())];
    let name;
    match series {
        Some(s) => {
            name = s.title.clone();
            let files = s.files.len();
            let unit = if files == 1 { "FILE" } else { "FILES" };
            fields.push(field(
                "FORMAT",
                if s.mosaic {
                    format!("DICOM · MOSAIC · {files} {unit}")
                } else {
                    format!("DICOM · {files} {unit}")
                },
            ));
            fields.push(field(
                "GRID",
                opened.map_or_else(|| "—".into(), |(d, a, f)| grid(d, &a, f)),
            ));
            if let Some((_, a, _)) = opened {
                fields.push(field("ORIENT", orientation(&a)));
            }
            fields.push(field(
                "SPACE",
                if issue.is_some() {
                    "—"
                } else {
                    "SCANNER RAS"
                }
                .into(),
            ));
            let mut line = match s.number {
                Some(n) => format!("{n} · {}", s.description),
                None => s.description.clone(),
            };
            if let Some(e) = s.echo {
                line.push_str(&format!(" · ECHO {e}"));
            }
            fields.push(field("SERIES", line));
            if let Some(tr) = s.tr_ms.filter(|&t| t > 0) {
                fields.push(field("SCAN", format!("TR {:.1} S", f64::from(tr) / 1000.0)));
            }
            fields.push(Field {
                key: "PATIENT",
                value: "HIDDEN".into(),
                quiet: true,
            });
        }
        None => {
            name = path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().to_string());
            fields.push(field(
                "FORMAT",
                crate::volumes::format_name(path).unwrap_or_else(|| nifti_format(path)),
            ));
            fields.push(field(
                "GRID",
                opened.map_or_else(|| "—".into(), |(d, a, f)| grid(d, &a, f)),
            ));
            if let Some((_, a, _)) = opened {
                fields.push(field("ORIENT", orientation(&a)));
            }
            if let Some(scale) = nifti_scale(path) {
                fields.push(field("SCALE", scale));
            }
            if let Some(x) = nifti_xform(path).filter(|_| issue.is_none()) {
                fields.push(field("XFORM", x));
            }
            if let Some(scan) = crate::peek::scan_line(path) {
                fields.push(field("SCAN", scan));
            }
            fields.push(field(
                "SPACE",
                if issue.is_some() {
                    "—".into()
                } else if let Some(space) = crate::volumes::space_name(path) {
                    space.into()
                } else if crate::volumes::is_other_volume(path) {
                    "SCANNER RAS".into()
                } else {
                    nifti_space(entry, path)
                },
            ));
        }
    }
    if let (Some(ws), Some(e)) = (ws, entry) {
        let dir = e
            .rel
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        fields.push(field(
            "FROM",
            // The opened folder itself by its name, not `./`.
            if dir.is_empty() {
                ws.root
                    .file_name()
                    .map_or_else(|| "./".into(), |n| format!("{}/", n.to_string_lossy()))
            } else {
                format!("{dir}/")
            },
        ));
        let read_only = ws.kind == Kind::Dicom
            || series.is_some()
            || !crate::files::writable(
                ws.save_target(ws.find(&e.path).unwrap_or(0))
                    .parent()
                    .unwrap_or(&ws.root),
            );
        fields.push(field(
            "SOURCE",
            if read_only { "READ-ONLY" } else { "READ-WRITE" }.into(),
        ));
    } else {
        fields.push(field("SOURCE", "READ-WRITE".into()));
    }
    FileInfo {
        name,
        class,
        fields,
        issue,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orientation_names_each_axis() {
        let diag = |x: f64, y: f64, z: f64| Affine([[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0], [0.0, 0.0, 0.0, 1.0]]);
        assert_eq!(orientation(&diag(1.0, 1.33, 1.33)), "RAS");
        // ds000001's BOLD: the first axis runs right to left.
        assert_eq!(orientation(&diag(-3.125, 3.125, 4.0)), "LAS");
        assert_eq!(orientation(&diag(-1.0, -1.0, -1.0)), "LPI");
        // A sagittal acquisition: voxel x runs along A, y along S, z along R.
        let sag = Affine([[0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
        assert_eq!(orientation(&sag), "ASR");
    }

    #[test]
    fn a_dicom_series_reads_without_patient_information() {
        let base = std::env::temp_dir().join(format!("vb-fileinfo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("P0142");
        crate::dicom::testdata::stack(&root, "1.2.3.2", 2, "t1_mprage_sag");
        let ws = Workspace::scan_dicom(&root);
        let e = &ws.images[0];
        let v = crate::dicom::read(e.dicom.as_ref().unwrap(), |_| {}).unwrap();
        let info = describe(Some(&ws), Some(e), &e.path, Some((v.dims, v.affine, 1)));
        let keys: Vec<&str> = info.fields.iter().map(|f| f.key).collect();
        assert_eq!(
            keys,
            [
                "KIND", "FORMAT", "GRID", "ORIENT", "SPACE", "SERIES", "SCAN", "PATIENT", "FROM", "SOURCE"
            ]
        );
        let value = |k: &str| {
            info.fields
                .iter()
                .find(|f| f.key == k)
                .unwrap()
                .value
                .clone()
        };
        assert_eq!(value("FORMAT"), "DICOM · 3 FILES");
        assert_eq!(value("GRID"), "4×4×3 · 1.00 MM");
        assert_eq!(value("PATIENT"), "HIDDEN");
        assert_eq!(value("SOURCE"), "READ-ONLY");
        assert_eq!(info.class, "VOLUME");
        let all = format!("{info:?}");
        assert!(!all.contains("Doe") && !all.contains("Jane"), "{all}");
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn xform_speaks_only_when_the_forms_disagree_or_are_missing() {
        let dir = std::env::temp_dir().join(format!("vb-fileinfo-xform-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (img, _) = vb_core::synthetic::mp2rage_phantom();
        let nii = dir.join("a.nii");
        vb_core::nifti::write_volume(&nii, &img).unwrap();
        let mut b = std::fs::read(&nii).unwrap();
        // Both forms on, agreeing: nothing to say.
        b[252..254].copy_from_slice(&1i16.to_le_bytes());
        b[254..256].copy_from_slice(&1i16.to_le_bytes());
        std::fs::write(&nii, &b).unwrap();
        let h = vb_core::nifti::read_header(&nii).unwrap();
        let q = h.qform_affine.unwrap();
        for (r, row) in q.0.iter().take(3).enumerate() {
            for (c, v) in row.iter().enumerate() {
                let at = 280 + 4 * (4 * r + c);
                b[at..at + 4].copy_from_slice(&(*v as f32).to_le_bytes());
            }
        }
        std::fs::write(&nii, &b).unwrap();
        assert_eq!(nifti_xform(&nii), None);
        // The sform moved 10 mm along x.
        let x = f32::from_le_bytes(b[292..296].try_into().unwrap()) + 10.0;
        b[292..296].copy_from_slice(&x.to_le_bytes());
        std::fs::write(&nii, &b).unwrap();
        assert_eq!(nifti_xform(&nii).as_deref(), Some("SFORM ≠ QFORM · 10.0 MM APART"));
        // Neither form.
        b[252..256].fill(0);
        std::fs::write(&nii, &b).unwrap();
        assert_eq!(nifti_xform(&nii).as_deref(), Some("NONE · VOXEL SIZE ONLY"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_nifti_names_its_version_compression_and_space() {
        let dir = std::env::temp_dir().join(format!("vb-fileinfo-nii-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (img, _) = vb_core::synthetic::mp2rage_phantom();
        let gz = dir.join("T1w.nii.gz");
        vb_core::nifti::write_volume(&gz, &img).unwrap();
        let zst = dir.join("T1w.nii.zst");
        vb_core::nifti::write_volume(&zst, &img).unwrap();
        assert_eq!(nifti_format(&gz), "NIFTI-1 · GZIP · FLOAT32");
        assert_eq!(nifti_format(&zst), "NIFTI-1 · ZSTD · FLOAT32");
        let ws = Workspace::scan(&dir);
        let i = ws.find(&gz).unwrap();
        let info = describe(
            Some(&ws),
            Some(&ws.images[i]),
            &gz,
            Some((img.dims, img.affine, 1)),
        );
        let get = |k: &str| {
            info.fields
                .iter()
                .find(|f| f.key == k)
                .map(|f| f.value.clone())
        };
        assert_eq!(get("SPACE").as_deref(), Some("SCANNER RAS"));
        assert_eq!(get("SOURCE").as_deref(), Some("READ-WRITE"));
        assert_eq!(get("PATIENT"), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_series_that_cannot_open_carries_its_issue() {
        use crate::dicom::testdata::{Slice, write};
        let root = std::env::temp_dir().join(format!("vb-fileinfo-issue-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for (i, o) in ["1\\0\\0\\0\\1\\0", "1\\0\\0\\0\\0\\1"]
            .into_iter()
            .enumerate()
        {
            write(
                &root.join(format!("{i}.dcm")),
                &Slice {
                    orientation: o,
                    instance: i as i32 + 1,
                    ..Slice::default()
                },
            );
        }
        let ws = Workspace::scan_dicom(&root);
        let e = &ws.images[0];
        let info = describe(Some(&ws), Some(e), &e.path, None);
        assert_eq!(info.class, "MIXED PLANES");
        assert!(info.issue.is_some());
        assert!(info.fields.iter().any(|f| f.key == "GRID" && f.quiet));
        std::fs::remove_dir_all(&root).ok();
    }
}
