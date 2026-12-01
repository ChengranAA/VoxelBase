//! Philips PAR/REC (v4, v4.1, v4.2), formats.md §2 (F13). The PAR text
//! header gives a slice table; the REC file holds the slices in its own
//! order. Values are display values (pixel × rescale slope + intercept).
//!
//! Geometry follows NiBabel's axis conventions: acquisition axes go to
//! PSL (posterior, superior, left) by the slice orientation, then PSL to
//! RAS; the volume is centred on the off-centre point. Slice angulation is
//! **not** applied: an angulated scan says so (`Header::warning`).

use std::io;
use std::path::{Path, PathBuf};

use crate::{Affine, Dims, Volume};

fn bad(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("PAR/REC: {m}"))
}

#[derive(Debug, Clone)]
struct Slice {
    number: usize,
    dynamic: usize,
    index: usize,
    bits: usize,
    res: [usize; 2],
    intercept: f64,
    slope: f64,
    angulation: [f64; 3],
    offcentre: [f64; 3],
    thickness: f64,
    gap: f64,
    orientation: u8,
    spacing: [f64; 2],
}

/// What the header says.
#[derive(Debug, Clone)]
pub struct Header {
    pub dims: Dims,
    pub frames: usize,
    pub affine: Affine,
    /// Set when the geometry is approximate (angulated slices).
    pub warning: Option<&'static str>,
    slices: Vec<Slice>,
    rec: PathBuf,
}

fn parse(path: &Path) -> io::Result<Header> {
    let text = std::fs::read_to_string(path)?;
    let mut slices = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with('.') {
            continue;
        }
        let v: Vec<f64> = l
            .split_whitespace()
            .filter_map(|t| t.parse().ok())
            .collect();
        if v.len() < 30 {
            continue;
        }
        slices.push(Slice {
            number: v[0] as usize,
            dynamic: v[2] as usize,
            index: v[6] as usize,
            bits: v[7] as usize,
            res: [v[9] as usize, v[10] as usize],
            intercept: v[11],
            slope: if v[12] == 0.0 { 1.0 } else { v[12] },
            angulation: [v[16], v[17], v[18]],
            offcentre: [v[19], v[20], v[21]],
            thickness: v[22],
            gap: v[23],
            orientation: v[25] as u8,
            spacing: [v[28], v[29]],
        });
    }
    let first = slices.first().ok_or_else(|| bad("no slice table"))?.clone();
    let nslices = slices.iter().map(|s| s.number).max().unwrap_or(1);
    let frames = slices.iter().map(|s| s.dynamic).max().unwrap_or(1).max(1);
    if slices
        .iter()
        .any(|s| s.res != first.res || s.bits != first.bits)
    {
        return Err(bad("slices of different sizes"));
    }
    let dims = Dims([first.res[0] as u32, first.res[1] as u32, nslices as u32]);
    // Acquisition axes → PSL, then PSL → RAS (NiBabel's tables).
    let acq_to_psl: [[f64; 3]; 3] = match first.orientation {
        2 => [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]],
        3 => [[0.0, 0.0, 1.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]],
        _ => [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
    };
    let psl_to_ras = [[0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let zooms = [
        first.spacing[0],
        first.spacing[1],
        first.thickness + first.gap,
    ];
    let mut m = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            m[r][c] = (0..3)
                .map(|k| psl_to_ras[r][k] * acq_to_psl[k][c])
                .sum::<f64>()
                * zooms[c];
        }
    }
    // Off-centre (ap, fh, rl) is a PSL point.
    let oc = first.offcentre;
    let centre_ras = [-oc[2], -oc[0], oc[1]];
    let mid = dims.0.map(|d| (d as f64 - 1.0) / 2.0);
    let mut a = Affine::IDENTITY;
    for r in 0..3 {
        a.0[r][..3].copy_from_slice(&m[r]);
        a.0[r][3] = centre_ras[r] - (0..3).map(|c| m[r][c] * mid[c]).sum::<f64>();
    }
    let warning = first
        .angulation
        .iter()
        .any(|v| v.abs() > 1e-3)
        .then_some("ANGULATION IGNORED");
    let stem = path.to_string_lossy().to_string();
    let stem = &stem[..stem.len() - 4];
    let rec = [".REC", ".rec"]
        .iter()
        .map(|e| PathBuf::from(format!("{stem}{e}")))
        .find(|p| p.is_file())
        .ok_or_else(|| bad("the .REC next to the .PAR is missing"))?;
    Ok(Header {
        dims,
        frames,
        affine: a,
        warning,
        slices,
        rec,
    })
}

/// The header of a PAR file.
pub fn read_header(path: impl AsRef<Path>) -> io::Result<Header> {
    parse(path.as_ref())
}

/// Frame (dynamic) `k`, zero-based.
pub fn read_frame(path: impl AsRef<Path>, k: usize) -> io::Result<Volume<f32>> {
    let h = parse(path.as_ref())?;
    if k >= h.frames {
        return Err(bad("frame index out of range"));
    }
    let rec = std::fs::read(&h.rec)?;
    let [nx, ny, nz] = h.dims.0.map(|d| d as usize);
    let bytes = h.slices[0].bits / 8;
    let plane = nx * ny;
    let mut data = vec![0f32; plane * nz];
    for s in h.slices.iter().filter(|s| s.dynamic == k + 1) {
        let at = s.index * plane * bytes;
        let raw = rec
            .get(at..at + plane * bytes)
            .ok_or_else(|| bad("REC too short"))?;
        let z = s.number - 1;
        for (i, c) in raw.chunks_exact(bytes).enumerate() {
            let pv = match bytes {
                1 => c[0] as f64,
                _ => i16::from_le_bytes([c[0], c[1]]) as f64,
            };
            data[z * plane + i] = (pv * s.slope + s.intercept) as f32;
        }
    }
    Ok(Volume {
        dims: h.dims,
        affine: h.affine,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_par_rec_pair_reads_two_dynamics() {
        let dir = std::env::temp_dir().join(format!("vb-parrec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut par = String::from("# === IMAGE INFORMATION ===\n");
        // 2 slices × 2 dynamics, 3×2 pixels, 16 bit; REC order: dyn 2 first.
        for (number, dynamic, index) in [(1, 1, 2), (2, 1, 3), (1, 2, 0), (2, 2, 1)] {
            par.push_str(&format!(
                "{number} 1 {dynamic} 1 0 2 {index} 16 100 3 2 1.0 2.0 1.0 0 0 0 0 0 0 0 0 4.0 1.0 1 1 0 2 2.0 2.0 0 0 0\n"
            ));
        }
        std::fs::write(dir.join("a.PAR"), par).unwrap();
        let mut rec = Vec::new();
        for slice in 0..4i16 {
            for p in 0..6i16 {
                rec.extend((slice * 10 + p).to_le_bytes());
            }
        }
        std::fs::write(dir.join("a.REC"), rec).unwrap();
        let h = read_header(dir.join("a.PAR")).unwrap();
        assert_eq!((h.dims, h.frames), (Dims([3, 2, 2]), 2));
        assert!(h.warning.is_none());
        let v = read_frame(dir.join("a.PAR"), 0).unwrap();
        // Dynamic 1 is REC slices 2 and 3; value = pixel × 2 + 1.
        assert_eq!(v.data[0], 41.0);
        assert_eq!(v.data[6], 61.0);
        // Pixel spacing 2 mm in plane, slice thickness 4 + gap 1.
        let spacing = v.affine.spacing();
        assert!((spacing[0] - 2.0).abs() < 1e-9 && (spacing[2] - 5.0).abs() < 1e-9);
        std::fs::remove_dir_all(&dir).ok();
    }
}
