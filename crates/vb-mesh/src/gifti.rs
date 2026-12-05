//! GIfTI (`.surf.gii`, `.func.gii`, `.shape.gii`, `.label.gii`): surfaces,
//! per-vertex maps and labels. A small reader for the parts we use — data
//! arrays in ASCII, Base64, GZip-Base64 or an external binary file, little
//! or big endian,
//! FLOAT32 / INT32 / UINT8 — without an XML dependency.

use std::io::{self, Read};
use std::path::Path;

use base64::Engine;

use crate::import::TriangleMesh;

/// What a GIfTI file holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gifti {
    /// From a POINTSET and a TRIANGLE array.
    pub mesh: Option<TriangleMesh>,
    /// Every other array (one value per vertex): maps, or label keys.
    pub arrays: Vec<Vec<f32>>,
    /// Label table: key → RGB.
    pub labels: Vec<(i32, [u8; 3])>,
    /// By `arrays`: each array's intent and metadata.
    pub columns: Vec<Column>,
    /// The file's own metadata (`mesh_fingerprint`, `ClustSim_…`,
    /// `subject`, `mesh`, …).
    pub meta: Vec<(String, String)>,
}

/// One data array's intent (without `NIFTI_INTENT_`) and metadata
/// (`Name`, `StatCode`, `StatParams`, …).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Column {
    pub intent: String,
    pub meta: Vec<(String, String)>,
}

impl Column {
    pub fn get(&self, key: &str) -> Option<&str> {
        find_meta(&self.meta, key)
    }
}

fn find_meta<'a>(meta: &'a [(String, String)], key: &str) -> Option<&'a str> {
    meta.iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
}

/// The `<MD><Name>…</Name><Value>…</Value></MD>` entries of a block.
fn metadata(block: &str) -> Vec<(String, String)> {
    block
        .split("<MD>")
        .skip(1)
        .filter_map(|md| {
            let md = &md[..md.find("</MD>").unwrap_or(md.len())];
            let name = inner(md, "Name")?;
            let value = inner(md, "Value").unwrap_or("");
            Some((unescape(name), unescape(value)))
        })
        .collect()
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// A mesh's fingerprint as ffs writes it into the maps it makes
/// (`mesh_fingerprint`): `V{vertices}_F{faces}_` and the first 12 hex
/// digits of the SHA-1 of the faces as little-endian int32.
pub fn mesh_fingerprint(vertices: usize, triangles: &[[u32; 3]]) -> String {
    let mut h = sha1_smol::Sha1::new();
    let mut buf = Vec::with_capacity(triangles.len() * 12);
    for t in triangles {
        for &i in t {
            buf.extend_from_slice(&(i as i32).to_le_bytes());
        }
    }
    h.update(&buf);
    let hex = h.digest().to_string();
    format!("V{vertices}_F{}_{}", triangles.len(), &hex[..12])
}

impl Gifti {
    /// A file-level metadata value (non-empty).
    pub fn meta(&self, key: &str) -> Option<&str> {
        find_meta(&self.meta, key)
    }

    /// Per-vertex colours from the first array and the label table.
    pub fn label_colors(&self) -> Option<Vec<[u8; 3]>> {
        let keys = self.arrays.first()?;
        if self.labels.is_empty() {
            return None;
        }
        Some(
            keys.iter()
                .map(|&k| {
                    self.labels
                        .iter()
                        .find(|(key, _)| *key == k as i32 && k != 0.0)
                        .map_or([0x80, 0x80, 0x80], |(_, c)| *c)
                })
                .collect(),
        )
    }
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// The value of `name="…"` in a tag.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let at = tag.find(&key)? + key.len();
    let end = tag[at..].find('"')?;
    Some(&tag[at..at + end])
}

/// Text between `<name>` and `</name>` (CDATA unwrapped).
fn inner<'a>(block: &'a str, name: &str) -> Option<&'a str> {
    // `<Data` must not match `<DataSpace>` (in a coordinate transform).
    let open = [format!("<{name}>"), format!("<{name} ")]
        .iter()
        .filter_map(|t| block.find(t.as_str()))
        .min()?;
    let start = open + block[open..].find('>')? + 1;
    let end = start + block[start..].find(&format!("</{name}>"))?;
    let text = block[start..end].trim();
    Some(
        text.strip_prefix("<![CDATA[")
            .and_then(|t| t.strip_suffix("]]>"))
            .unwrap_or(text),
    )
}

fn decode(tag: &str, data: &str, dir: &Path) -> io::Result<Vec<f64>> {
    let encoding = attr(tag, "Encoding").unwrap_or("ASCII");
    let datatype = attr(tag, "DataType").unwrap_or("NIFTI_TYPE_FLOAT32");
    if encoding == "ASCII" {
        return data
            .split_whitespace()
            .map(|v| v.parse::<f64>().map_err(|_| invalid("bad ASCII value")))
            .collect();
    }
    let width = match datatype {
        "NIFTI_TYPE_UINT8" => 1,
        "NIFTI_TYPE_INT32" | "NIFTI_TYPE_FLOAT32" => 4,
        other => return Err(invalid(format!("unsupported GIfTI data type {other}"))),
    };
    let mut bytes = if encoding == "ExternalFileBinary" {
        // Raw values in another file, next to this one.
        let name = attr(tag, "ExternalFileName").unwrap_or("");
        let offset: u64 = attr(tag, "ExternalFileOffset")
            .and_then(|o| o.trim().parse().ok())
            .unwrap_or(0);
        let rank: usize = attr(tag, "Dimensionality")
            .and_then(|d| d.parse().ok())
            .unwrap_or(1);
        let count: usize = (0..rank)
            .map(|k| {
                attr(tag, &format!("Dim{k}"))
                    .and_then(|d| d.parse::<usize>().ok())
                    .unwrap_or(1)
            })
            .product();
        let mut f = std::fs::File::open(dir.join(name))?;
        std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(offset))?;
        let mut b = vec![0u8; count * width];
        f.read_exact(&mut b)?;
        b
    } else {
        let clean: String = data.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(clean)
            .map_err(|_| invalid("bad Base64 data"))?
    };
    if encoding == "GZipBase64Binary" {
        let mut out = Vec::new();
        if flate2::read::ZlibDecoder::new(&bytes[..])
            .read_to_end(&mut out)
            .is_err()
        {
            out.clear();
            flate2::read::GzDecoder::new(&bytes[..]).read_to_end(&mut out)?;
        }
        bytes = out;
    }
    let big = attr(tag, "Endian") == Some("BigEndian");
    Ok(bytes
        .chunks_exact(width)
        .map(|b| match (datatype, big) {
            ("NIFTI_TYPE_UINT8", _) => b[0] as f64,
            ("NIFTI_TYPE_INT32", false) => i32::from_le_bytes(b.try_into().unwrap()) as f64,
            ("NIFTI_TYPE_INT32", true) => i32::from_be_bytes(b.try_into().unwrap()) as f64,
            (_, false) => f32::from_le_bytes(b.try_into().unwrap()) as f64,
            (_, true) => f32::from_be_bytes(b.try_into().unwrap()) as f64,
        })
        .collect())
}

/// Read a GIfTI file.
/// A GIfTI surface's vertex and triangle counts from its DataArray tags,
/// without decoding the data (board FsShapes 02).
pub fn surface_counts(path: impl AsRef<Path>) -> io::Result<(usize, usize)> {
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut points = None;
    let mut triangles = None;
    for block in text.split("<DataArray").skip(1) {
        let tag = &block[..block.find('>').unwrap_or(0)];
        let rows = || {
            let d0 = attr(tag, "Dim0").and_then(|v| v.parse::<usize>().ok());
            let d1 = attr(tag, "Dim1").and_then(|v| v.parse::<usize>().ok());
            // Column-major files may give the three first.
            match (d0, d1) {
                (Some(3), Some(n)) if n != 3 => Some(n),
                (d, _) => d,
            }
        };
        match attr(tag, "Intent").unwrap_or("") {
            "NIFTI_INTENT_POINTSET" => points = rows(),
            "NIFTI_INTENT_TRIANGLE" => triangles = rows(),
            _ => {}
        }
    }
    match (points, triangles) {
        (Some(p), Some(t)) => Ok((p, t)),
        _ => Err(invalid("no surface in this GIfTI file")),
    }
}

pub fn read_gifti(path: impl AsRef<Path>) -> io::Result<Gifti> {
    let path = path.as_ref();
    let dir = path.parent().unwrap_or(Path::new("."));
    let text = std::fs::read_to_string(path)?;
    if !text.contains("<GIFTI") {
        return Err(invalid("not a GIfTI file"));
    }
    let mut g = Gifti::default();
    if let Some(table) = inner(&text, "LabelTable") {
        for part in table.split("<Label").skip(1) {
            // `Index` in files from before GIfTI 1.0.
            let key = attr(part, "Key")
                .or_else(|| attr(part, "Index"))
                .and_then(|k| k.parse::<i32>().ok());
            let channel = |n| {
                attr(part, n)
                    .and_then(|v| v.parse::<f64>().ok())
                    .map_or(0, |v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
            };
            if let Some(key) = key {
                g.labels
                    .push((key, [channel("Red"), channel("Green"), channel("Blue")]));
            }
        }
    }
    // The file's metadata: before the first array (and the label table).
    let head = &text[..text.find("<DataArray").unwrap_or(text.len())];
    let head = &head[..head.find("<LabelTable").unwrap_or(head.len())];
    g.meta = metadata(head);
    let mut points = None;
    let mut triangles = None;
    for block in text.split("<DataArray").skip(1) {
        let tag = &block[..block.find('>').unwrap_or(0)];
        let block = &block[..block.find("</DataArray>").unwrap_or(block.len())];
        let intent = attr(tag, "Intent").unwrap_or("");
        let column = Column {
            intent: intent.trim_start_matches("NIFTI_INTENT_").to_string(),
            meta: inner(block, "MetaData").map(metadata).unwrap_or_default(),
        };
        let data = inner(block, "Data").unwrap_or("");
        let values = decode(tag, data, dir)?;
        match intent {
            "NIFTI_INTENT_POINTSET" => {
                // Column-major arrays are rare; RowMajorOrder is the norm.
                let mut p: Vec<[f32; 3]> = values
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|c| [c[0] as f32, c[1] as f32, c[2] as f32])
                    .collect();
                if attr(tag, "ArrayIndexingOrder") == Some("ColumnMajorOrder") {
                    let n = values.len() / 3;
                    p = (0..n)
                        .map(|i| {
                            [
                                values[i] as f32,
                                values[n + i] as f32,
                                values[2 * n + i] as f32,
                            ]
                        })
                        .collect();
                }
                points = Some(p);
            }
            "NIFTI_INTENT_TRIANGLE" => {
                triangles = Some(
                    values
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .map(|c| [c[0] as u32, c[1] as u32, c[2] as u32])
                        .collect::<Vec<_>>(),
                );
            }
            _ => {
                g.arrays
                    .push(values.into_iter().map(|v| v as f32).collect());
                g.columns.push(column);
            }
        }
    }
    if let (Some(positions), Some(triangles)) = (points, triangles) {
        if triangles
            .iter()
            .flatten()
            .any(|&i| i as usize >= positions.len())
        {
            return Err(invalid("GIfTI triangle index out of range"));
        }
        g.mesh = Some(TriangleMesh {
            positions,
            triangles,
        });
    }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn surfaces_maps_and_labels_read_in_every_encoding() {
        let dir = std::env::temp_dir().join(format!("vb-gifti-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let floats: Vec<u8> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&floats).unwrap();
        let gz = base64::engine::general_purpose::STANDARD.encode(z.finish().unwrap());
        let tris = base64::engine::general_purpose::STANDARD.encode(
            [0i32, 1, 2]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<u8>>(),
        );
        let surf = format!(
            r#"<?xml version="1.0"?><GIFTI Version="1.0" NumberOfDataArrays="2">
<DataArray Intent="NIFTI_INTENT_POINTSET" DataType="NIFTI_TYPE_FLOAT32" ArrayIndexingOrder="RowMajorOrder" Dimensionality="2" Dim0="3" Dim1="3" Encoding="GZipBase64Binary" Endian="LittleEndian"><Data>{gz}</Data></DataArray>
<DataArray Intent="NIFTI_INTENT_TRIANGLE" DataType="NIFTI_TYPE_INT32" Dimensionality="2" Dim0="1" Dim1="3" Encoding="Base64Binary" Endian="LittleEndian"><Data>{tris}</Data></DataArray>
</GIFTI>"#
        );
        let p = dir.join("lh.surf.gii");
        std::fs::write(&p, surf).unwrap();
        let g = read_gifti(&p).unwrap();
        let m = g.mesh.unwrap();
        assert_eq!(
            m.positions,
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
        assert_eq!(m.triangles, [[0, 1, 2]]);
        assert_eq!(surface_counts(&p).unwrap(), (3, 1));
        let label = r#"<GIFTI><LabelTable><Label Key="0" Red="0" Green="0" Blue="0"><![CDATA[???]]></Label><Label Key="5" Red="1" Green="0.5" Blue="0"><![CDATA[motor]]></Label></LabelTable>
<DataArray Intent="NIFTI_INTENT_LABEL" DataType="NIFTI_TYPE_INT32" Encoding="ASCII"><Data>5 0 5</Data></DataArray></GIFTI>"#;
        let p = dir.join("lh.label.gii");
        std::fs::write(&p, label).unwrap();
        let g = read_gifti(&p).unwrap();
        assert_eq!(
            g.label_colors().unwrap(),
            [[255, 128, 0], [0x80, 0x80, 0x80], [255, 128, 0]]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_coordinate_transform_and_old_label_indices_are_not_data() {
        // `<DataSpace>` comes before `<Data>`; labels by `Index` (pre-1.0).
        let g = r#"<GIFTI><LabelTable><Label Index="0"><![CDATA[???]]></Label><Label Index="2"><![CDATA[x]]></Label></LabelTable>
<DataArray Intent="NIFTI_INTENT_POINTSET" DataType="NIFTI_TYPE_FLOAT32" Encoding="ASCII">
<CoordinateSystemTransformMatrix><DataSpace><![CDATA[NIFTI_XFORM_TALAIRACH]]></DataSpace><TransformedSpace><![CDATA[NIFTI_XFORM_TALAIRACH]]></TransformedSpace><MatrixData>1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1</MatrixData></CoordinateSystemTransformMatrix>
<Data>0 0 0 1 0 0 0 1 0</Data></DataArray>
<DataArray Intent="NIFTI_INTENT_TRIANGLE" DataType="NIFTI_TYPE_INT32" Encoding="ASCII"><Data>0 1 2</Data></DataArray></GIFTI>"#;
        let dir = std::env::temp_dir().join(format!("vb-gifti-ds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.surf.gii");
        std::fs::write(&p, g).unwrap();
        let r = read_gifti(&p).unwrap();
        assert_eq!(r.mesh.unwrap().positions[1], [1.0, 0.0, 0.0]);
        assert_eq!(r.labels.iter().map(|l| l.0).collect::<Vec<_>>(), [0, 2]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn file_and_array_metadata_and_the_fingerprint_read() {
        let g = r#"<GIFTI><MetaData><MD><Name><![CDATA[mesh_fingerprint]]></Name><Value><![CDATA[V3_F1_abc]]></Value></MD><MD><Name>subject</Name><Value>/a/b</Value></MD></MetaData>
<DataArray Intent="NIFTI_INTENT_TTEST" DataType="NIFTI_TYPE_FLOAT32" Encoding="ASCII"><MetaData><MD><Name>Name</Name><Value><![CDATA[A-B#1_Tstat]]></Value></MD><MD><Name>StatParams</Name><Value>21</Value></MD></MetaData><Data>1 2 3</Data></DataArray></GIFTI>"#;
        let dir = std::env::temp_dir().join(format!("vb-gifti-md-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("lh.stats.func.gii");
        std::fs::write(&p, g).unwrap();
        let r = read_gifti(&p).unwrap();
        assert_eq!(r.meta("mesh_fingerprint"), Some("V3_F1_abc"));
        assert_eq!(r.meta("subject"), Some("/a/b"));
        assert_eq!(r.columns[0].intent, "TTEST");
        assert_eq!(r.columns[0].get("Name"), Some("A-B#1_Tstat"));
        assert_eq!(r.columns[0].get("StatParams"), Some("21"));
        std::fs::remove_dir_all(&dir).ok();
        // sha1 of the int32 bytes 0,1,2 (little endian).
        let f = mesh_fingerprint(3, &[[0, 1, 2]]);
        assert_eq!(f, "V3_F1_727432515ae3");
    }
}
