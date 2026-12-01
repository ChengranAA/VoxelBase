//! Dense CIFTI-2 (`.dscalar.nii`, `.dtseries.nii`, `.dlabel.nii`) as
//! surface maps (formats.md §2, F13): a NIfTI-2 file whose extension
//! (code 32) holds XML naming, per brain structure, which surface vertices
//! the columns of the data matrix belong to. Surface structures become
//! per-vertex maps on a loaded surface with that many vertices; volume
//! structures (subcortical) are skipped.

use std::io::Read;
use std::path::Path;

/// One surface structure's values (the first map / time point), by vertex.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceValues {
    /// `CIFTI_STRUCTURE_CORTEX_LEFT` …
    pub structure: String,
    /// Values per surface vertex (NaN where the CIFTI has none, e.g. the
    /// medial wall).
    pub values: Vec<f32>,
}

/// What a dense CIFTI holds for surfaces.
#[derive(Debug, Clone, PartialEq)]
pub struct Cifti {
    pub surfaces: Vec<SurfaceValues>,
    /// dlabel: key → RGB.
    pub labels: Vec<(i32, [u8; 3])>,
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let at = tag.find(&key)? + key.len();
    let end = tag[at..].find('"')?;
    Some(&tag[at..at + end])
}

/// Read a dense CIFTI-2 file.
pub fn read(path: &Path) -> Result<Cifti, String> {
    let err = |m: &str| format!("{}: {m}", path.display());
    let mut b = Vec::new();
    std::fs::File::open(path)
        .and_then(|mut f| f.read_to_end(&mut b))
        .map_err(|e| err(&e.to_string()))?;
    if b.len() < 544 || i32::from_le_bytes(b[0..4].try_into().unwrap()) != 540 {
        return Err(err("not a little-endian NIfTI-2 (CIFTI-2) file"));
    }
    let i16at = |o: usize| i16::from_le_bytes([b[o], b[o + 1]]);
    let i64at = |o: usize| i64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let datatype = i16at(12);
    let dim: Vec<i64> = (0..8).map(|i| i64at(16 + 8 * i)).collect();
    let vox_offset = i64at(168) as usize;
    // Extensions after the 540-byte header and 4-byte extender.
    let mut xml = String::new();
    let mut at = 544;
    if b[540] != 0 {
        while at + 8 <= vox_offset.min(b.len()) {
            let size = i32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
            let code = i32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap());
            if size < 8 || at + size > b.len() {
                break;
            }
            if code == 32 {
                xml = String::from_utf8_lossy(&b[at + 8..at + size])
                    .trim_end_matches('\0')
                    .to_string();
            }
            at += size;
        }
    }
    if xml.is_empty() {
        return Err(err("no CIFTI XML extension"));
    }
    // Matrix: rows = maps or time points (dim 5), columns = grayordinates
    // (dim 6); the row index runs fastest.
    let rows = dim[5].max(1) as usize;
    let cols = dim[6].max(1) as usize;
    let size = match datatype {
        16 | 8 => 4,
        64 => 8,
        _ => return Err(err("unsupported CIFTI data type")),
    };
    let value = |r: usize, c: usize| -> f32 {
        let o = vox_offset + (r + c * rows) * size;
        match (datatype, b.get(o..o + size)) {
            (16, Some(x)) => f32::from_le_bytes(x.try_into().unwrap()),
            (8, Some(x)) => i32::from_le_bytes(x.try_into().unwrap()) as f32,
            (64, Some(x)) => f64::from_le_bytes(x.try_into().unwrap()) as f32,
            _ => f32::NAN,
        }
    };
    let mut surfaces = Vec::new();
    for part in xml.split("<BrainModel").skip(1) {
        let tag = &part[..part.find('>').unwrap_or(0)];
        if attr(tag, "ModelType") != Some("CIFTI_MODEL_TYPE_SURFACE") {
            continue;
        }
        let structure = attr(tag, "BrainStructure").unwrap_or("").to_string();
        let offset: usize = attr(tag, "IndexOffset")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let count: usize = attr(tag, "IndexCount")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let n: usize = attr(tag, "SurfaceNumberOfVertices")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let indices: Vec<usize> = part
            .split("<VertexIndices>")
            .nth(1)
            .and_then(|t| t.split("</VertexIndices>").next())
            .map(|t| {
                t.split_whitespace()
                    .filter_map(|v| v.parse().ok())
                    .collect()
            })
            .unwrap_or_else(|| (0..count).collect());
        let mut values = vec![f32::NAN; n];
        for (k, &v) in indices.iter().enumerate().take(count) {
            if v < n && offset + k < cols {
                values[v] = value(0, offset + k);
            }
        }
        surfaces.push(SurfaceValues { structure, values });
    }
    // The first map's label table (each map of a dlabel has its own; the
    // values shown are the first map's).
    let table = xml
        .find("<LabelTable")
        .map(|at| {
            let rest = &xml[at..];
            &rest[..rest.find("</LabelTable>").unwrap_or(rest.len())]
        })
        .unwrap_or("");
    let mut labels = Vec::new();
    for part in table.split("<Label ").skip(1) {
        let key = attr(part, "Key").and_then(|k| k.parse().ok());
        let ch = |n| {
            attr(part, n)
                .and_then(|v| v.parse::<f64>().ok())
                .map_or(0, |v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        };
        if let Some(key) = key {
            labels.push((key, [ch("Red"), ch("Green"), ch("Blue")]));
        }
    }
    Ok(Cifti { surfaces, labels })
}

/// Dense CIFTI by name: surface maps (`dscalar`, `dtseries`) or labels
/// (`dlabel`).
pub fn kind(path: &Path) -> Option<crate::files::Class> {
    let n = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if n.ends_with(".dscalar.nii") || n.ends_with(".dtseries.nii") {
        Some(crate::files::Class::SurfaceMap)
    } else if n.ends_with(".dlabel.nii") {
        Some(crate::files::Class::Label)
    } else {
        None
    }
}

/// A small dense CIFTI-2 file for tests: left cortex with 4 vertices,
/// columns for vertices 0, 2 and 3; one map of `values`; a label table
/// (and a second map's table, which is not the first map's).
#[doc(hidden)]
pub fn write_test(path: &Path, values: [f32; 3]) {
    let xml = r#"<?xml version="1.0"?><CIFTI Version="2"><Matrix><MatrixIndicesMap AppliesToMatrixDimension="0" IndicesMapToDataType="CIFTI_INDEX_TYPE_LABELS"><NamedMap><MapName>m</MapName><LabelTable><Label Key="0" Red="0" Green="0" Blue="0" Alpha="0">???</Label><Label Key="2" Red="1" Green="0" Blue="0" Alpha="1">motor</Label></LabelTable></NamedMap><NamedMap><MapName>n</MapName><LabelTable><Label Key="9" Red="0" Green="1" Blue="0" Alpha="1">other map</Label></LabelTable></NamedMap></MatrixIndicesMap><MatrixIndicesMap AppliesToMatrixDimension="1" IndicesMapToDataType="CIFTI_INDEX_TYPE_BRAIN_MODELS"><BrainModel IndexOffset="0" IndexCount="3" ModelType="CIFTI_MODEL_TYPE_SURFACE" BrainStructure="CIFTI_STRUCTURE_CORTEX_LEFT" SurfaceNumberOfVertices="4"><VertexIndices>0 2 3</VertexIndices></BrainModel></MatrixIndicesMap></Matrix></CIFTI>"#;
    let mut ext = xml.as_bytes().to_vec();
    while !(ext.len() + 8).is_multiple_of(16) {
        ext.push(0);
    }
    let esize = ext.len() + 8;
    let vox = 544 + esize;
    let mut h = vec![0u8; 540];
    h[0..4].copy_from_slice(&540i32.to_le_bytes());
    h[4..8].copy_from_slice(b"n+2\0");
    h[12..14].copy_from_slice(&16i16.to_le_bytes());
    h[14..16].copy_from_slice(&32i16.to_le_bytes());
    for (i, d) in [6i64, 1, 1, 1, 1, 1, 3, 1].iter().enumerate() {
        h[16 + 8 * i..24 + 8 * i].copy_from_slice(&d.to_le_bytes());
    }
    h[168..176].copy_from_slice(&(vox as i64).to_le_bytes());
    h.extend([1u8, 0, 0, 0]);
    h.extend((esize as i32).to_le_bytes());
    h.extend(32i32.to_le_bytes());
    h.extend(ext);
    for v in values {
        h.extend(v.to_le_bytes());
    }
    std::fs::write(path, h).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dense_cifti_maps_onto_its_surface_vertices() {
        let dir = std::env::temp_dir().join(format!("vb-cifti-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.dscalar.nii");
        write_test(&p, [1.5, 2.0, -1.0]);
        let c = read(&p).unwrap();
        assert_eq!(c.surfaces.len(), 1);
        assert_eq!(c.surfaces[0].structure, "CIFTI_STRUCTURE_CORTEX_LEFT");
        let v = &c.surfaces[0].values;
        assert_eq!(v.len(), 4);
        assert_eq!((v[0], v[2], v[3]), (1.5, 2.0, -1.0));
        assert!(v[1].is_nan());
        assert_eq!(c.labels[1], (2, [255, 0, 0]));
        // Only the first map's table.
        assert_eq!(c.labels.len(), 2);
        assert_eq!(kind(&p), Some(crate::files::Class::SurfaceMap));
        std::fs::remove_dir_all(&dir).ok();
    }
}
