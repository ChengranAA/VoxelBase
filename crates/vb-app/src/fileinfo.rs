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
        Ok(h) => format!("NIFTI-{}{compression}", h.version),
        Err(_) => format!("NIFTI{compression}"),
    }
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
                "KIND", "FORMAT", "GRID", "SPACE", "SERIES", "PATIENT", "FROM", "SOURCE"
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
    fn a_nifti_names_its_version_compression_and_space() {
        let dir = std::env::temp_dir().join(format!("vb-fileinfo-nii-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (img, _) = vb_core::synthetic::mp2rage_phantom();
        let gz = dir.join("T1w.nii.gz");
        vb_core::nifti::write_volume(&gz, &img).unwrap();
        let zst = dir.join("T1w.nii.zst");
        vb_core::nifti::write_volume(&zst, &img).unwrap();
        assert_eq!(nifti_format(&gz), "NIFTI-1 · GZIP");
        assert_eq!(nifti_format(&zst), "NIFTI-1 · ZSTD");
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
