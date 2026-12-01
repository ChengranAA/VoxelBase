//! MINC 1 (netCDF classic) volumes (formats.md §2, F13). MINC 2 is HDF5,
//! which this does not read. The header is parsed per the netCDF classic
//! format; the image is scaled slice by slice with `image-min` /
//! `image-max` like `mincextract` does, and placed with each space
//! dimension's `start`, `step` and `direction_cosines` (MINC world
//! coordinates are RAS).

// Matrices read clearest with indices.
#![allow(clippy::needless_range_loop)]

use std::io;
use std::path::Path;

use crate::{Affine, Dims, Volume};

fn bad(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("MINC: {m}"))
}

#[derive(Debug, Clone)]
enum Val {
    Text(String),
    Nums(Vec<f64>),
}

#[derive(Debug, Clone)]
struct Var {
    name: String,
    dims: Vec<usize>,
    atts: Vec<(String, Val)>,
    kind: u32,
    begin: u64,
}

impl Var {
    fn att(&self, n: &str) -> Option<&Val> {
        self.atts.iter().find(|(k, _)| k == n).map(|(_, v)| v)
    }
    fn nums(&self, n: &str) -> Option<&[f64]> {
        match self.att(n)? {
            Val::Nums(v) => Some(v),
            _ => None,
        }
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    offset64: bool,
}

impl Reader<'_> {
    fn u32(&mut self) -> io::Result<u32> {
        let v = self
            .b
            .get(self.at..self.at + 4)
            .ok_or_else(|| bad("truncated header"))?;
        self.at += 4;
        Ok(u32::from_be_bytes(v.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        let v = self
            .b
            .get(self.at..self.at + 8)
            .ok_or_else(|| bad("truncated header"))?;
        self.at += 8;
        Ok(u64::from_be_bytes(v.try_into().unwrap()))
    }
    fn name(&mut self) -> io::Result<String> {
        let n = self.u32()? as usize;
        let s = self
            .b
            .get(self.at..self.at + n)
            .ok_or_else(|| bad("truncated name"))?;
        self.at += n.div_ceil(4) * 4;
        Ok(String::from_utf8_lossy(s).to_string())
    }
    fn values(&mut self, kind: u32, n: usize) -> io::Result<Val> {
        let size = type_size(kind)?;
        let len = size * n;
        let raw = self
            .b
            .get(self.at..self.at + len)
            .ok_or_else(|| bad("truncated values"))?;
        self.at += len.div_ceil(4) * 4;
        if kind == 2 {
            return Ok(Val::Text(
                String::from_utf8_lossy(raw)
                    .trim_end_matches('\0')
                    .to_string(),
            ));
        }
        Ok(Val::Nums(
            raw.chunks_exact(size).map(|c| number(kind, c)).collect(),
        ))
    }
    fn atts(&mut self) -> io::Result<Vec<(String, Val)>> {
        let tag = self.u32()?;
        let n = self.u32()? as usize;
        if tag == 0 && n == 0 {
            return Ok(Vec::new());
        }
        if tag != 0x0C {
            return Err(bad("expected an attribute list"));
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            let name = self.name()?;
            let kind = self.u32()?;
            let count = self.u32()? as usize;
            out.push((name, self.values(kind, count)?));
        }
        Ok(out)
    }
}

fn type_size(kind: u32) -> io::Result<usize> {
    Ok(match kind {
        1 | 2 => 1,
        3 => 2,
        4 | 5 => 4,
        6 => 8,
        _ => return Err(bad("unknown netCDF type")),
    })
}

fn number(kind: u32, c: &[u8]) -> f64 {
    match kind {
        1 => c[0] as i8 as f64,
        2 => c[0] as f64,
        3 => i16::from_be_bytes([c[0], c[1]]) as f64,
        4 => i32::from_be_bytes(c.try_into().unwrap()) as f64,
        5 => f32::from_be_bytes(c.try_into().unwrap()) as f64,
        _ => f64::from_be_bytes(c.try_into().unwrap()),
    }
}

struct Minc {
    dims: Vec<(String, usize)>,
    vars: Vec<Var>,
}

fn parse(b: &[u8]) -> io::Result<Minc> {
    if b.len() < 4 || &b[..3] != b"CDF" || !matches!(b[3], 1 | 2) {
        return Err(bad("not a netCDF (MINC 1) file; MINC 2 (HDF5) is not read"));
    }
    let mut r = Reader {
        b,
        at: 4,
        offset64: b[3] == 2,
    };
    let _records = r.u32()?;
    let mut dims = Vec::new();
    let tag = r.u32()?;
    let n = r.u32()? as usize;
    if tag == 0x0A {
        for _ in 0..n {
            let name = r.name()?;
            let len = r.u32()? as usize;
            dims.push((name, len));
        }
    }
    let _global = r.atts()?;
    let tag = r.u32()?;
    let n = r.u32()? as usize;
    let mut vars = Vec::new();
    if tag == 0x0B {
        for _ in 0..n {
            let name = r.name()?;
            let nd = r.u32()? as usize;
            let mut ids = Vec::with_capacity(nd);
            for _ in 0..nd {
                ids.push(r.u32()? as usize);
            }
            let atts = r.atts()?;
            let kind = r.u32()?;
            let _vsize = r.u32()?;
            let begin = if r.offset64 {
                r.u64()?
            } else {
                r.u32()? as u64
            };
            vars.push(Var {
                name,
                dims: ids,
                atts,
                kind,
                begin,
            });
        }
    }
    Ok(Minc { dims, vars })
}

impl Minc {
    fn var(&self, n: &str) -> Option<&Var> {
        self.vars.iter().find(|v| v.name == n)
    }
}

/// Read a MINC 1 file: (frames, affine, first frame or frame `k`).
pub fn read(path: impl AsRef<Path>, k: usize) -> io::Result<(usize, Volume<f32>)> {
    let path = path.as_ref();
    let mut b = std::fs::read(path)?;
    if path.to_string_lossy().to_ascii_lowercase().ends_with(".gz") {
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::MultiGzDecoder::new(&b[..]), &mut out)?;
        b = out;
    }
    let m = parse(&b)?;
    let image = m.var("image").ok_or_else(|| bad("no image variable"))?;
    // Image dimensions, slowest first; the last three spatial ones make
    // the grid, a leading `time` makes frames.
    let names: Vec<(String, usize)> = image.dims.iter().map(|&i| m.dims[i].clone()).collect();
    let spatial: Vec<usize> = (0..names.len())
        .filter(|&i| names[i].0.ends_with("space"))
        .collect();
    if spatial.len() != 3 || spatial != [names.len() - 3, names.len() - 2, names.len() - 1] {
        return Err(bad("expected three space dimensions last"));
    }
    let frames = names
        .iter()
        .take(names.len() - 3)
        .map(|(_, n)| *n)
        .product::<usize>()
        .max(1);
    if k >= frames {
        return Err(bad("frame index out of range"));
    }
    // Voxel axis order of our volume: the fastest file axis is x.
    let fast = &names[names.len() - 1];
    let mid = &names[names.len() - 2];
    let slow = &names[names.len() - 3];
    let dims = Dims([fast.1 as u32, mid.1 as u32, slow.1 as u32]);
    let mut a = Affine::IDENTITY;
    for (col, (name, _)) in [fast, mid, slow].into_iter().enumerate() {
        let v = m.var(name);
        let step = v
            .and_then(|v| v.nums("step"))
            .and_then(|s| s.first())
            .copied()
            .unwrap_or(1.0);
        let start = v
            .and_then(|v| v.nums("start"))
            .and_then(|s| s.first())
            .copied()
            .unwrap_or(0.0);
        let axis = match name.as_str() {
            "xspace" => 0,
            "yspace" => 1,
            _ => 2,
        };
        let mut dir = [0.0; 3];
        dir[axis] = 1.0;
        if let Some(c) = v
            .and_then(|v| v.nums("direction_cosines"))
            .filter(|c| c.len() == 3)
        {
            dir = [c[0], c[1], c[2]];
        }
        for row in 0..3 {
            a.0[row][col] = dir[row] * step;
            a.0[row][3] += dir[row] * start;
        }
    }
    let size = type_size(image.kind)?;
    let n = dims.len();
    let at = image.begin as usize + k * n * size;
    let raw = b
        .get(at..at + n * size)
        .ok_or_else(|| bad("truncated image"))?;
    let unsigned = matches!(image.att("signtype"), Some(Val::Text(t)) if t.starts_with("unsigned"));
    let value = |c: &[u8]| -> f64 {
        match (image.kind, unsigned) {
            (1, true) => c[0] as f64,
            (3, true) => u16::from_be_bytes([c[0], c[1]]) as f64,
            (4, true) => u32::from_be_bytes(c.try_into().unwrap()) as f64,
            _ => number(image.kind, c),
        }
    };
    // Scaling: valid range → image-min..image-max, per slice when those
    // vary along the slowest dimension(s).
    let (vmin, vmax) = match image.nums("valid_range") {
        Some(r) if r.len() == 2 => (r[0], r[1]),
        _ if image.kind == 5 || image.kind == 6 => (0.0, 1.0),
        _ => {
            let bits = 8 * size as u32;
            if unsigned {
                (0.0, (2f64.powi(bits as i32)) - 1.0)
            } else {
                (
                    -(2f64.powi(bits as i32 - 1)),
                    2f64.powi(bits as i32 - 1) - 1.0,
                )
            }
        }
    };
    let float = image.kind == 5 || image.kind == 6;
    let per = |var: &str| -> Vec<f64> {
        m.var(var)
            .and_then(|v| {
                let len: usize = v
                    .dims
                    .iter()
                    .map(|&i| m.dims[i].1)
                    .product::<usize>()
                    .max(1);
                let sz = type_size(v.kind).ok()?;
                let raw = b.get(v.begin as usize..v.begin as usize + len * sz)?;
                Some(raw.chunks_exact(sz).map(|c| number(v.kind, c)).collect())
            })
            .unwrap_or_default()
    };
    let (imin, imax) = (per("image-min"), per("image-max"));
    let slice_len = (fast.1 * mid.1).max(1);
    let slices_per_frame = slow.1;
    let data = raw
        .chunks_exact(size)
        .enumerate()
        .map(|(i, c)| {
            let v = value(c);
            if float || imin.is_empty() || imax.is_empty() {
                return v as f32;
            }
            let s = k * slices_per_frame + i / slice_len;
            let lo = imin.get(s).or(imin.first()).copied().unwrap_or(0.0);
            let hi = imax.get(s).or(imax.first()).copied().unwrap_or(1.0);
            (((v - vmin) / (vmax - vmin).max(1e-12)) * (hi - lo) + lo) as f32
        })
        .collect();
    Ok((
        frames,
        Volume {
            dims,
            affine: a,
            data,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny MINC 1 file written by hand per the netCDF classic layout:
    /// zspace 2 × yspace 2 × xspace 3, unsigned bytes 0..11 scaled to
    /// 0..110 by image-min / image-max.
    pub(crate) fn tiny() -> Vec<u8> {
        let mut h = Vec::new();
        let u32b = |h: &mut Vec<u8>, v: u32| h.extend(v.to_be_bytes());
        let name = |h: &mut Vec<u8>, s: &str| {
            h.extend((s.len() as u32).to_be_bytes());
            h.extend(s.as_bytes());
            while !h.len().is_multiple_of(4) {
                h.push(0);
            }
        };
        h.extend(b"CDF\x01");
        u32b(&mut h, 0);
        // dims
        u32b(&mut h, 0x0A);
        u32b(&mut h, 3);
        for (n, l) in [("zspace", 2), ("yspace", 2), ("xspace", 3)] {
            name(&mut h, n);
            u32b(&mut h, l);
        }
        u32b(&mut h, 0);
        u32b(&mut h, 0); // no global attributes
        // vars: xspace, yspace, zspace (no data), image, image-min, image-max
        let att_d = |h: &mut Vec<u8>, n: &str, vals: &[f64]| {
            name(h, n);
            h.extend(6u32.to_be_bytes());
            h.extend((vals.len() as u32).to_be_bytes());
            for v in vals {
                h.extend(v.to_be_bytes());
            }
        };
        u32b(&mut h, 0x0B);
        u32b(&mut h, 6);
        let mut begins = Vec::new();
        for (n, step, start) in [
            ("xspace", 2.0, -10.0),
            ("yspace", 2.0, -20.0),
            ("zspace", 3.0, 5.0),
        ] {
            name(&mut h, n);
            u32b(&mut h, 0);
            u32b(&mut h, 0x0C);
            u32b(&mut h, 2);
            att_d(&mut h, "step", &[step]);
            att_d(&mut h, "start", &[start]);
            u32b(&mut h, 4); // int
            u32b(&mut h, 4);
            u32b(&mut h, 0);
        }
        // image: byte, unsigned, valid_range 0..11
        name(&mut h, "image");
        u32b(&mut h, 3);
        for d in [0, 1, 2] {
            u32b(&mut h, d);
        }
        u32b(&mut h, 0x0C);
        u32b(&mut h, 2);
        name(&mut h, "signtype");
        u32b(&mut h, 2);
        u32b(&mut h, 8);
        h.extend(b"unsigned");
        att_d(&mut h, "valid_range", &[0.0, 11.0]);
        u32b(&mut h, 1);
        u32b(&mut h, 12);
        begins.push(h.len());
        u32b(&mut h, 0);
        for n in ["image-min", "image-max"] {
            name(&mut h, n);
            u32b(&mut h, 1);
            u32b(&mut h, 0); // per zspace slice
            u32b(&mut h, 0);
            u32b(&mut h, 0);
            u32b(&mut h, 6);
            u32b(&mut h, 16);
            begins.push(h.len());
            u32b(&mut h, 0);
        }
        // data
        let image_at = h.len();
        h.extend(0u8..12);
        h.extend([0, 0, 0, 0]);
        let min_at = h.len();
        for v in [0.0f64, 0.0] {
            h.extend(v.to_be_bytes());
        }
        let max_at = h.len();
        for v in [110.0f64, 110.0] {
            h.extend(v.to_be_bytes());
        }
        for (slot, at) in begins.iter().zip([image_at, min_at, max_at]) {
            h[*slot..*slot + 4].copy_from_slice(&(at as u32).to_be_bytes());
        }
        h
    }

    #[test]
    fn a_minc1_file_reads_with_scaling_and_geometry() {
        let dir = std::env::temp_dir().join(format!("vb-minc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.mnc");
        std::fs::write(&p, tiny()).unwrap();
        let (frames, v) = read(&p, 0).unwrap();
        assert_eq!(frames, 1);
        assert_eq!(v.dims, Dims([3, 2, 2]));
        assert_eq!(v.data, (0..12).map(|i| i as f32 * 10.0).collect::<Vec<_>>());
        assert_eq!(v.affine.0[0], [2.0, 0.0, 0.0, -10.0]);
        assert_eq!(v.affine.0[2], [0.0, 0.0, 3.0, 5.0]);
        assert!(parse(b"\x89HDF\r\n").is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
