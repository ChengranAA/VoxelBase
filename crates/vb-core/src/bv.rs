//! BrainVoyager VMR anatomical volumes (formats.md §2, F13): the version-1
//! layout (three u16 dimensions, then bytes) and version 2+ (a u16 version
//! before them; a trailing post-header is ignored).
//!
//! BrainVoyager stores voxels in its "system" axes; this maps them as the
//! BrainVoyager documentation describes (x posterior, y inferior, z left),
//! centred on the volume. The 08 FILE page says `BV SYSTEM` for these, as
//! the exact scanner position is in BrainVoyager's own transformation
//! files, not in the VMR.

use std::io;
use std::path::Path;

use crate::{Affine, Dims, Volume};

fn bad(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("VMR: {m}"))
}

/// Read a VMR.
pub fn read_vmr(path: impl AsRef<Path>) -> io::Result<Volume<f32>> {
    let b = std::fs::read(path)?;
    let u16at = |o: usize| {
        b.get(o..o + 2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]) as usize)
    };
    let v1 = (u16at(0), u16at(2), u16at(4));
    let (off, dims) = match v1 {
        (Some(x), Some(y), Some(z)) if 6 + x * y * z == b.len() => (6, [x, y, z]),
        _ => {
            let (x, y, z) = (
                u16at(2).ok_or_else(|| bad("too short"))?,
                u16at(4).ok_or_else(|| bad("too short"))?,
                u16at(6).ok_or_else(|| bad("too short"))?,
            );
            if 8 + x * y * z > b.len() || x * y * z == 0 {
                return Err(bad("dimensions do not fit the file"));
            }
            (8, [x, y, z])
        }
    };
    let n = dims[0] * dims[1] * dims[2];
    let data = b[off..off + n].iter().map(|&v| v as f32).collect();
    let d = Dims(dims.map(|v| v as u32));
    // BV system axes: x → posterior, y → inferior, z → left (1 mm).
    let mid = dims.map(|v| (v as f64 - 1.0) / 2.0);
    let affine = Affine([
        [0.0, 0.0, -1.0, mid[2]],
        [-1.0, 0.0, 0.0, mid[0]],
        [0.0, -1.0, 0.0, mid[1]],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    Ok(Volume {
        dims: d,
        affine,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vmr_versions_one_and_four_read() {
        let dir = std::env::temp_dir().join(format!("vb-vmr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut v1 = Vec::new();
        for d in [3u16, 2, 2] {
            v1.extend(d.to_le_bytes());
        }
        v1.extend(0u8..12);
        std::fs::write(dir.join("a.vmr"), &v1).unwrap();
        let a = read_vmr(dir.join("a.vmr")).unwrap();
        assert_eq!(a.dims, Dims([3, 2, 2]));
        assert_eq!(a.data[11], 11.0);
        let mut v4 = 4u16.to_le_bytes().to_vec();
        for d in [3u16, 2, 2] {
            v4.extend(d.to_le_bytes());
        }
        v4.extend(0u8..12);
        v4.extend([0u8; 40]);
        std::fs::write(dir.join("b.vmr"), &v4).unwrap();
        let b = read_vmr(dir.join("b.vmr")).unwrap();
        assert_eq!(b.data, a.data);
        // The centre voxel is at the origin.
        let c = b.affine.apply([1.0, 0.5, 0.5]);
        assert!(c.iter().all(|v| v.abs() < 1e-9));
        std::fs::remove_dir_all(&dir).ok();
    }
}
