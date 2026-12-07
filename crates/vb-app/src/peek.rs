//! What the idle screen's card says about the file under the pointer
//! (board Idle 01 A): read from its header and its BIDS sidecar only,
//! never from the voxels, so it is there as soon as the pointer is.

use std::path::Path;

use crate::files::{Class, Entry};

/// The card's content.
#[derive(Debug, Clone, PartialEq)]
pub struct Peek {
    pub name: String,
    /// Folder-relative path.
    pub rel: String,
    pub bytes: u64,
    /// Unix seconds of the last change.
    pub modified: Option<u64>,
    /// Numbers that change from file to file, drawn large (SIZE, VOXEL).
    pub big: Vec<(&'static str, String)>,
    /// The rest, one `KEY value` row each.
    pub rows: Vec<(&'static str, String)>,
    /// 2 edited, 1 labelled, 0 to do (the progress dot's levels).
    pub state: u8,
}

fn data_type(t: vb_core::nifti::DataType) -> &'static str {
    use vb_core::nifti::DataType::*;
    match t {
        U8 => "UINT8",
        I8 => "INT8",
        I16 => "INT16",
        U16 => "UINT16",
        I32 => "INT32",
        U32 => "UINT32",
        F32 => "FLOAT32",
        F64 => "FLOAT64",
        Rgb24 => "RGB24",
    }
}

/// `sub-01_T1w.nii.gz` → its sidecar, by BIDS inheritance: every
/// `.json` beside it or in a folder above (up to the dataset's root) whose
/// suffix is the file's and whose entities the file has, the farther and
/// less specific first, the file's own `sub-01_T1w.json` last.
fn sidecar(path: &Path) -> Option<serde_json::Value> {
    let name = path.file_name()?.to_string_lossy();
    let stem = crate::names::stem(&name).to_string();
    let (suffix, mine) = bids_parts(&stem);
    let dir = path.parent()?;
    let mut dirs = vec![dir.to_path_buf()];
    dirs.extend(crate::tables::up_to_root(dir));
    // (depth: 0 beside, more above; entities matched; file)
    let mut found: Vec<(usize, usize, std::path::PathBuf)> = Vec::new();
    for (depth, d) in dirs.iter().enumerate() {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for p in rd.flatten().map(|e| e.path()) {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let Some(js) = n.strip_suffix(".json") else { continue };
            let (s, has) = bids_parts(js);
            if s == suffix && !suffix.is_empty() && has.iter().all(|e| mine.contains(e)) {
                found.push((depth, has.len(), p));
            }
        }
    }
    if found.is_empty() {
        return None;
    }
    // Farthest first, then fewest entities: the nearest, most specific
    // overrides.
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut out = serde_json::Map::new();
    for (_, _, p) in found {
        if let Some(serde_json::Value::Object(m)) =
            std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok())
        {
            out.extend(m);
        }
    }
    Some(serde_json::Value::Object(out))
}

/// `sub-01_task-x_bold` → ("bold", ["sub-01", "task-x"]).
fn bids_parts(stem: &str) -> (String, Vec<String>) {
    let parts: Vec<&str> = stem.split('_').collect();
    let suffix = parts.last().filter(|s| !s.contains('-')).map(|s| s.to_string()).unwrap_or_default();
    let ents = parts.iter().filter(|p| p.contains('-')).map(|s| s.to_string()).collect();
    (suffix, ents)
}

fn seconds(s: f64) -> String {
    if s >= 10.0 {
        format!("{s:.0} S")
    } else {
        format!("{s:.1} S")
    }
}

/// The acquisition in one line: `7 T · MP2RAGE · TR 5.0 S · TE 2.0 MS`.
fn scan(json: &serde_json::Value) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(t) = json.get("MagneticFieldStrength").and_then(|v| v.as_f64()) {
        parts.push(format!("{} T", (t * 10.0).round() / 10.0));
    }
    for key in ["PulseSequenceType", "SequenceName", "ScanningSequence"] {
        if let Some(s) = json.get(key).and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
            parts.push(s.to_uppercase());
            break;
        }
    }
    if let Some(tr) = json.get("RepetitionTime").and_then(|v| v.as_f64()) {
        parts.push(format!("TR {}", seconds(tr)));
    }
    if let Some(te) = json.get("EchoTime").and_then(|v| v.as_f64()) {
        parts.push(format!("TE {:.1} MS", te * 1000.0));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The acquisition line for an image file, for the FILE card: the BIDS
/// sidecar's (`3 T · EPI · TR 2.0 S · TE 30.0 MS`), else the header's
/// TR for a 4D run. `None` when neither says anything.
pub fn scan_line(path: &Path) -> Option<String> {
    if let Some(line) = sidecar(path).as_ref().and_then(scan) {
        return Some(line);
    }
    let h = vb_core::nifti::read_header(path).ok()?;
    let tr = h.tr_seconds().filter(|&t| t > 0.0 && h.frames > 1)?;
    Some(format!("TR {}", seconds(tr)))
}

/// Read what the card needs for `e`.
pub fn peek(e: &Entry) -> Peek {
    let name = e
        .path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().to_string());
    let meta = std::fs::metadata(&e.path).ok();
    let modified = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    let mut big = Vec::new();
    let mut rows = Vec::new();
    if let Some(s) = &e.dicom {
        big.push(("IMAGES", s.files.len().to_string()));
        let mut what = s.number.map_or_else(String::new, |n| format!("#{n} "));
        what.push_str(&s.description);
        rows.push(("SERIES", what.trim().to_string()));
        if !s.modality.is_empty() {
            rows.push(("KIND", s.modality.clone()));
        }
        if let Some(tr) = s.tr_ms {
            rows.push(("TR", seconds(f64::from(tr) / 1000.0)));
        }
    } else if matches!(e.class, Class::Volume | Class::Series4d | Class::Label)
        && let Ok(h) = vb_core::nifti::read_header(&e.path)
    {
        let [x, y, z] = h.dims.0;
        big.push(("SIZE", format!("{x} × {y} × {z}")));
        let s = h.affine.spacing();
        big.push((
            "VOXEL",
            if (s[0] - s[1]).abs() < 1e-3 && (s[1] - s[2]).abs() < 1e-3 {
                format!("{:.2} MM", s[0])
            } else {
                format!("{:.2} × {:.2} × {:.2} MM", s[0], s[1], s[2])
            },
        ));
        if h.frames > 1 {
            let tr = h.tr_seconds().unwrap_or(0.0);
            rows.push((
                "FRAMES",
                if tr > 0.0 {
                    format!("{} × {}", h.frames, seconds(tr))
                } else {
                    h.frames.to_string()
                },
            ));
        }
        rows.push(("SPACE", crate::fileinfo::nifti_space(Some(e), &e.path)));
        rows.push(("TYPE", data_type(h.datatype).to_string()));
    }
    if let Some(json) = sidecar(&e.path) {
        if let Some(task) = json.get("TaskName").and_then(|v| v.as_str()) {
            rows.push(("TASK", task.to_string()));
        }
        if let Some(s) = scan(&json) {
            rows.push(("SCAN", s));
        }
    }
    if !e.segmentations.is_empty() {
        let labels: Vec<&str> = e.segmentations.iter().map(|s| s.label.as_str()).collect();
        rows.push(("WITH", labels.join(" · ")));
    }
    let state = if e.edited().is_some() {
        2
    } else if e.segmentations.is_empty() {
        0
    } else {
        1
    };
    Peek {
        name,
        rel: e.rel.to_string_lossy().to_string(),
        bytes: meta.map_or(e.bytes, |m| m.len()),
        modified,
        big,
        rows,
        state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sidecar_says_how_it_was_scanned() {
        let json = serde_json::json!({
            "MagneticFieldStrength": 7,
            "PulseSequenceType": "mp2rage",
            "RepetitionTime": 5.0,
            "EchoTime": 0.002,
        });
        assert_eq!(scan(&json).unwrap(), "7 T · MP2RAGE · TR 5.0 S · TE 2.0 MS");
        assert_eq!(scan(&serde_json::json!({})), None);
    }

    #[test]
    fn a_sidecar_inherits_from_the_dataset_root() {
        let root = std::env::temp_dir().join(format!("vb-peek-inherit-{}", std::process::id()));
        let func = root.join("sub-01/ses-test/func");
        std::fs::create_dir_all(&func).unwrap();
        std::fs::write(root.join("dataset_description.json"), "{}").unwrap();
        std::fs::write(root.join("task-ffl_bold.json"), r#"{"RepetitionTime": 2.5, "EchoTime": 0.05}"#).unwrap();
        std::fs::write(root.join("task-other_bold.json"), r#"{"EchoTime": 0.9}"#).unwrap();
        std::fs::write(func.join("sub-01_ses-test_task-ffl_bold.json"), r#"{"EchoTime": 0.03}"#).unwrap();
        let img = func.join("sub-01_ses-test_task-ffl_bold.nii.gz");
        let j = sidecar(&img).unwrap();
        assert_eq!(j["RepetitionTime"], 2.5);
        // The run's own file overrides the root's.
        assert_eq!(j["EchoTime"], 0.03);
        // Only the root's: still found.
        std::fs::remove_file(func.join("sub-01_ses-test_task-ffl_bold.json")).unwrap();
        assert_eq!(sidecar(&img).unwrap()["EchoTime"], 0.05);
        let _ = std::fs::remove_dir_all(&root);
    }
}
