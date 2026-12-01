//! BrainVoyager files (formats.md §2, F13): VMR anatomy, VTC time courses,
//! VMP volume maps, SRF surfaces and SMP surface maps. Layouts follow the
//! open-source bvbabel readers (the official format pages were not
//! reachable): little-endian, strings null-terminated, colours 3 bytes.
//!
//! BrainVoyager's system axes: X runs front → back, Y top → bottom, Z right
//! → left (radiological), in a framing cube centred at 128 (1 mm). Scanner
//! RAS here is R = 128 − Z, A = 128 − X, S = 128 − Y (checked on
//! BrainVoyager's own Colin27 and ICBM152 VMRs against AFNI's templates,
//! `tests/real_readers.rs`); the 08 FILE page says
//! `BV SYSTEM`, since a scan's true scanner position lives in
//! BrainVoyager's transformation files, not in these.

use std::io;
use std::path::Path;

use crate::{Affine, Dims, Volume};

fn bad(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("BrainVoyager: {m}"))
}

struct Cursor<'a> {
    b: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        let s = self
            .b
            .get(self.at..self.at + n)
            .ok_or_else(|| bad("file too short"))?;
        self.at += n;
        Ok(s)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn i16(&mut self) -> io::Result<i16> {
        Ok(i16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> io::Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> io::Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn string(&mut self) -> io::Result<String> {
        let rest = &self.b[self.at.min(self.b.len())..];
        let n = rest
            .iter()
            .position(|&c| c == 0)
            .ok_or_else(|| bad("unterminated string"))?;
        let s = String::from_utf8_lossy(&rest[..n]).to_string();
        self.at += n + 1;
        Ok(s)
    }
}

/// Voxel (x, y, z) of the BV system → scanner RAS (mm).
pub fn system_to_ras() -> Affine {
    Affine([
        [0.0, 0.0, -1.0, 128.0],
        [-1.0, 0.0, 0.0, 128.0],
        [0.0, -1.0, 0.0, 128.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// A sub-grid of the BV system (VTC, VMP): voxel i covers system voxels
/// `start + i·res … start + (i+1)·res − 1`.
fn grid_affine(start: [f64; 3], res: f64) -> Affine {
    let mut s = Affine::IDENTITY;
    for (a, st) in start.iter().enumerate() {
        s.0[a][a] = res;
        s.0[a][3] = st + (res - 1.0) / 2.0;
    }
    system_to_ras().compose(s)
}

/// Read a VMR (versions 1 to 4; the post-header is not needed here).
pub fn read_vmr(path: impl AsRef<Path>) -> io::Result<Volume<f32>> {
    let b = std::fs::read(path)?;
    let u16at = |o: usize| {
        b.get(o..o + 2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]) as usize)
    };
    // Version 1 has no version field: its three dimensions fill the file.
    let (off, dims) = match (u16at(0), u16at(2), u16at(4)) {
        (Some(x), Some(y), Some(z)) if 6 + x * y * z == b.len() => (6, [x, y, z]),
        _ => {
            let (x, y, z) = (
                u16at(2).ok_or_else(|| bad("too short"))?,
                u16at(4).ok_or_else(|| bad("too short"))?,
                u16at(6).ok_or_else(|| bad("too short"))?,
            );
            if x * y * z == 0 || 8 + x * y * z > b.len() {
                return Err(bad("VMR dimensions do not fit the file"));
            }
            (8, [x, y, z])
        }
    };
    let n = dims[0] * dims[1] * dims[2];
    Ok(Volume {
        dims: Dims(dims.map(|v| v as u32)),
        affine: system_to_ras(),
        data: b[off..off + n].iter().map(|&v| v as f32).collect(),
    })
}

/// A VTC's header.
#[derive(Debug, Clone, PartialEq)]
pub struct Vtc {
    pub dims: Dims,
    pub frames: usize,
    /// Seconds.
    pub tr: f64,
    pub affine: Affine,
    float: bool,
    data_at: usize,
}

fn vtc_header(b: &[u8]) -> io::Result<Vtc> {
    let mut c = Cursor { b, at: 0 };
    let _version = c.i16()?;
    let _fmr = c.string()?;
    if c.i16()? > 0 {
        let _protocol = c.string()?;
    }
    let _current = c.i16()?;
    let kind = c.i16()?;
    let frames = c.i16()?.max(0) as usize;
    let res = c.i16()?.max(1) as f64;
    let mut se = [0f64; 6];
    for v in &mut se {
        *v = c.i16()? as f64;
    }
    let _lr = c.u8()?;
    let _space = c.u8()?;
    let tr = c.f32()? as f64 / 1000.0;
    let d = |a: f64, b: f64| ((b - a) / res).max(0.0) as u32;
    Ok(Vtc {
        dims: Dims([d(se[0], se[1]), d(se[2], se[3]), d(se[4], se[5])]),
        frames: frames.max(1),
        tr,
        affine: grid_affine([se[0], se[2], se[4]], res),
        float: kind == 2,
        data_at: c.at,
    })
}

/// The header of a VTC.
pub fn read_vtc_header(path: impl AsRef<Path>) -> io::Result<Vtc> {
    vtc_header(&std::fs::read(path)?)
}

/// Volume `k` of a VTC (time runs fastest in the file).
pub fn read_vtc_frame(path: impl AsRef<Path>, k: usize) -> io::Result<Volume<f32>> {
    let b = std::fs::read(path)?;
    let h = vtc_header(&b)?;
    if k >= h.frames {
        return Err(bad("frame index out of range"));
    }
    let size = if h.float { 4 } else { 2 };
    let n = h.dims.len();
    let mut data = Vec::with_capacity(n);
    for v in 0..n {
        let o = h.data_at + (v * h.frames + k) * size;
        let c = b
            .get(o..o + size)
            .ok_or_else(|| bad("VTC data too short"))?;
        data.push(if h.float {
            f32::from_le_bytes(c.try_into().unwrap())
        } else {
            i16::from_le_bytes([c[0], c[1]]) as f32
        });
    }
    Ok(Volume {
        dims: h.dims,
        affine: h.affine,
        data,
    })
}

/// A VMP's header: its maps' names and where the data is.
///
/// A cross-correlation map (map type 3) packs two numbers into each value:
/// the lag in the integer part, the correlation in the fraction. It is
/// read as two maps, its lag and its correlation (as bvbabel does).
#[derive(Debug, Clone, PartialEq)]
pub struct Vmp {
    pub dims: Dims,
    pub affine: Affine,
    pub names: Vec<String>,
    /// For each of `names`: the map in the file, and which part of it.
    parts: Vec<(usize, Part)>,
    data_at: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    Whole,
    Lag,
    Correlation,
}

fn vmp_header(b: &[u8]) -> io::Result<Vmp> {
    let mut c = Cursor { b, at: 0 };
    let _id = c.i32()?;
    let version = c.i16()?;
    let _doc = c.i16()?;
    if version < 6 {
        return Err(bad("VMP before version 6 is not read"));
    }
    let maps = c.i32()?.max(0) as usize;
    let times = c.i32()?.max(0) as usize;
    let params = c.i32()?.max(0) as usize;
    for _ in 0..4 {
        c.i32()?;
    }
    let mut se = [0f64; 6];
    for v in &mut se {
        *v = c.i32()? as f64;
    }
    let res = c.i32()?.max(1) as f64;
    // The anatomy's dimensions (the VMR the maps were made on, e.g. 256³),
    // not the map grid's: that comes from the ranges above.
    let _anatomy = (c.i32()?, c.i32()?, c.i32()?);
    for _ in 0..3 {
        c.string()?;
    }
    let mut names = Vec::with_capacity(maps);
    let mut parts = Vec::with_capacity(maps);
    for m in 0..maps {
        let kind = c.i32()?;
        c.f32()?;
        c.f32()?;
        let name = c.string()?;
        if kind == 3 {
            names.push(format!("{name} · lag"));
            parts.push((m, Part::Lag));
            names.push(format!("{name} · r"));
            parts.push((m, Part::Correlation));
        } else {
            names.push(name);
            parts.push((m, Part::Whole));
        }
        c.take(12)?; // four RGB colours
        c.u8()?;
        c.string()?;
        c.f32()?;
        if kind == 3 {
            c.take(16)?;
        }
        c.i32()?;
        c.u8()?;
        c.take(12)?;
        c.u8()?;
        c.i32()?;
        let fdr = c.i32()?.max(0) as usize;
        c.take(fdr * 12)?;
        c.i32()?;
    }
    if times > 0 {
        c.take(maps * times * 4)?;
    }
    if params > 0 {
        for _ in 0..params {
            c.string()?;
        }
        c.take(maps * params * 4)?;
    }
    let d = |a: f64, b: f64| ((b - a) / res).max(0.0) as u32;
    let dims = Dims([d(se[0], se[1]), d(se[2], se[3]), d(se[4], se[5])]);
    let want = maps * dims.len() * 4;
    if b.len() < c.at + want {
        return Err(bad("VMP shorter than its maps"));
    }
    Ok(Vmp {
        dims,
        affine: grid_affine([se[0], se[2], se[4]], res),
        names,
        parts,
        data_at: c.at,
    })
}

/// The header of a VMP (version 6).
pub fn read_vmp_header(path: impl AsRef<Path>) -> io::Result<Vmp> {
    vmp_header(&std::fs::read(path)?)
}

/// Map `k` of a VMP (maps are the slowest axis).
pub fn read_vmp_map(path: impl AsRef<Path>, k: usize) -> io::Result<Volume<f32>> {
    let b = std::fs::read(path)?;
    let h = vmp_header(&b)?;
    let Some(&(m, part)) = h.parts.get(k) else {
        return Err(bad("map index out of range"));
    };
    let n = h.dims.len();
    let o = h.data_at + m * n * 4;
    let raw = b
        .get(o..o + n * 4)
        .ok_or_else(|| bad("VMP data too short"))?;
    Ok(Volume {
        dims: h.dims,
        affine: h.affine,
        data: raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                let v = f32::from_le_bytes(*c);
                match part {
                    Part::Whole => v,
                    Part::Lag => v.floor(),
                    Part::Correlation => v - v.floor(),
                }
            })
            .collect(),
    })
}

/// Positions and triangles of a surface.
pub type Mesh = (Vec<[f32; 3]>, Vec<[u32; 3]>);

/// An SRF surface: positions in scanner RAS (from the BV system) and
/// triangles.
pub fn read_srf(path: impl AsRef<Path>) -> io::Result<Mesh> {
    let b = std::fs::read(path)?;
    let mut c = Cursor { b: &b, at: 0 };
    let version = c.f32()?;
    let _kind = c.i32()?;
    let nv = c.i32()?.max(0) as usize;
    let nt = c.i32()?.max(0) as usize;
    c.take(12)?;
    let mut xyz = [Vec::new(), Vec::new(), Vec::new()];
    for axis in &mut xyz {
        for _ in 0..nv {
            axis.push(c.f32()?);
        }
    }
    c.take(nv * 12)?; // normals
    if version >= 1.0 {
        c.take(32)?; // convex and concave colours
    }
    c.take(nv * 4)?; // vertex colours
    for _ in 0..nv {
        let n = c.i32()?.max(0) as usize;
        c.take(n * 4)?;
    }
    let mut tris = Vec::with_capacity(nt);
    for _ in 0..nt {
        let t = [c.i32()?, c.i32()?, c.i32()?];
        if t.iter().any(|&i| i < 0 || i as usize >= nv) {
            return Err(bad("SRF triangle index out of range"));
        }
        tris.push(t.map(|i| i as u32));
    }
    let m = system_to_ras();
    let positions = (0..nv)
        .map(|i| {
            m.apply([xyz[0][i] as f64, xyz[1][i] as f64, xyz[2][i] as f64])
                .map(|v| v as f32)
        })
        .collect();
    Ok((positions, tris))
}

/// An SMP's maps: (name, one value per vertex).
pub fn read_smp(path: impl AsRef<Path>) -> io::Result<Vec<(String, Vec<f32>)>> {
    let b = std::fs::read(path)?;
    let mut c = Cursor { b: &b, at: 0 };
    let version = c.u16()?;
    let nv = c.i32()?.max(0) as usize;
    let maps = c.i16()?.max(0) as usize;
    let _srf = c.string()?;
    let mut out = Vec::with_capacity(maps);
    for _ in 0..maps {
        let kind = c.i32()?;
        if version >= 3 && kind == 3 {
            c.take(16)?;
        }
        c.i32()?;
        c.u8()?;
        c.f32()?;
        c.f32()?;
        if version >= 4 {
            c.i32()?;
        }
        c.i32()?;
        c.i32()?;
        if version >= 5 {
            c.i32()?;
        }
        c.i32()?;
        if version >= 2 {
            c.take(6)?;
            if version >= 4 {
                c.take(6)?;
            }
            c.u8()?;
            if version >= 5 {
                c.string()?;
            }
            c.f32()?;
        }
        let name = c.string()?;
        let mut values = Vec::with_capacity(nv);
        for _ in 0..nv {
            values.push(c.f32()?);
        }
        out.push((name, values));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("vb-bv-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn vmr_versions_one_and_four_read_in_bv_system_axes() {
        let dir = tmp("vmr");
        let mut v1 = Vec::new();
        for d in [3u16, 2, 2] {
            v1.extend(d.to_le_bytes());
        }
        v1.extend(0u8..12);
        std::fs::write(dir.join("a.vmr"), &v1).unwrap();
        let a = read_vmr(dir.join("a.vmr")).unwrap();
        assert_eq!(a.dims, Dims([3, 2, 2]));
        let mut v4 = 4u16.to_le_bytes().to_vec();
        for d in [3u16, 2, 2] {
            v4.extend(d.to_le_bytes());
        }
        v4.extend(0u8..12);
        v4.extend([0u8; 40]);
        std::fs::write(dir.join("b.vmr"), &v4).unwrap();
        assert_eq!(read_vmr(dir.join("b.vmr")).unwrap().data, a.data);
        // X front → back, Y top → bottom, Z right → left.
        let m = system_to_ras();
        let step = |v: [f64; 3]| {
            let (p, q) = (m.apply([0.0; 3]), m.apply(v));
            [q[0] - p[0], q[1] - p[1], q[2] - p[2]]
        };
        assert_eq!(step([1.0, 0.0, 0.0]), [0.0, -1.0, 0.0]);
        assert_eq!(step([0.0, 1.0, 0.0]), [0.0, 0.0, -1.0]);
        assert_eq!(step([0.0, 0.0, 1.0]), [-1.0, 0.0, 0.0]);
        assert_eq!(m.apply([128.0; 3]), [0.0; 3]);
        std::fs::remove_dir_all(&dir).ok();
    }

    fn put16(b: &mut Vec<u8>, v: i16) {
        b.extend(v.to_le_bytes());
    }

    #[test]
    fn a_vtc_reads_frames_with_time_fastest() {
        let dir = tmp("vtc");
        let mut b = Vec::new();
        put16(&mut b, 3);
        b.extend(b"run.fmr\0");
        put16(&mut b, 0); // no protocol
        put16(&mut b, 0);
        put16(&mut b, 2); // float
        put16(&mut b, 2); // two time points
        put16(&mut b, 3); // resolution
        for v in [100i16, 106, 110, 113, 120, 123] {
            put16(&mut b, v);
        }
        b.push(1);
        b.push(1);
        b.extend(2000f32.to_le_bytes());
        // 2×1×1 voxels × 2 time points, time fastest.
        for v in [1f32, 2.0, 3.0, 4.0] {
            b.extend(v.to_le_bytes());
        }
        std::fs::write(dir.join("a.vtc"), &b).unwrap();
        let h = read_vtc_header(dir.join("a.vtc")).unwrap();
        assert_eq!((h.dims, h.frames, h.tr), (Dims([2, 1, 1]), 2, 2.0));
        assert_eq!(
            read_vtc_frame(dir.join("a.vtc"), 0).unwrap().data,
            [1.0, 3.0]
        );
        assert_eq!(
            read_vtc_frame(dir.join("a.vtc"), 1).unwrap().data,
            [2.0, 4.0]
        );
        // Voxel 0 is the middle of system voxels 100..102 → x = 101.
        let p = h.affine.apply([0.0, 0.0, 0.0]);
        assert_eq!(p, [128.0 - 121.0, 128.0 - 101.0, 128.0 - 111.0]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_srf_and_its_smp_read() {
        let dir = tmp("srf");
        let mut s = Vec::new();
        s.extend(4f32.to_le_bytes());
        s.extend(0i32.to_le_bytes());
        s.extend(3i32.to_le_bytes());
        s.extend(1i32.to_le_bytes());
        s.extend([0u8; 12]);
        for axis in [
            [128f32, 129.0, 128.0],
            [128.0, 128.0, 127.0],
            [128.0, 128.0, 128.0],
        ] {
            for v in axis {
                s.extend(v.to_le_bytes());
            }
        }
        s.extend([0u8; 36]); // normals
        s.extend([0u8; 32]); // curvature colours
        s.extend([0u8; 12]); // vertex colours
        for _ in 0..3 {
            s.extend(0i32.to_le_bytes()); // no neighbours
        }
        for i in [0i32, 1, 2] {
            s.extend(i.to_le_bytes());
        }
        s.extend(0i32.to_le_bytes());
        s.push(0);
        std::fs::write(dir.join("lh.srf"), &s).unwrap();
        let (p, t) = read_srf(dir.join("lh.srf")).unwrap();
        assert_eq!(t, [[0, 1, 2]]);
        assert_eq!(p[0], [0.0, 0.0, 0.0]);
        assert_eq!(p[1], [0.0, -1.0, 0.0]);
        assert_eq!(p[2], [0.0, 0.0, 1.0]);
        let mut m = 5u16.to_le_bytes().to_vec();
        m.extend(3i32.to_le_bytes());
        put16(&mut m, 1);
        m.extend(b"lh.srf\0");
        m.extend(1i32.to_le_bytes()); // t map
        m.extend(0i32.to_le_bytes());
        m.push(0);
        m.extend([0u8; 8]);
        m.extend(0i32.to_le_bytes()); // include > max
        m.extend([0u8; 8]); // df
        m.extend(3i32.to_le_bytes()); // pos / neg
        m.extend(0i32.to_le_bytes()); // bonferroni
        m.extend([0u8; 12]); // colours
        m.push(0);
        m.extend(b"<default>\0");
        m.extend(1f32.to_le_bytes());
        m.extend(b"motor\0");
        for v in [1.5f32, -2.0, 0.5] {
            m.extend(v.to_le_bytes());
        }
        std::fs::write(dir.join("lh.smp"), &m).unwrap();
        let maps = read_smp(dir.join("lh.smp")).unwrap();
        assert_eq!(maps, [("motor".to_string(), vec![1.5, -2.0, 0.5])]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_vmp_reads_its_named_maps() {
        let dir = tmp("vmp");
        let mut b = Vec::new();
        let i32s = |b: &mut Vec<u8>, v: &[i32]| v.iter().for_each(|x| b.extend(x.to_le_bytes()));
        i32s(&mut b, &[0x5652_4D50]);
        put16(&mut b, 6);
        put16(&mut b, 1);
        i32s(&mut b, &[2, 0, 0, 0, 0, 0, 0]);
        i32s(&mut b, &[100, 102, 110, 111, 120, 121, 1, 2, 1, 1]);
        b.extend(b"a.vtc\0\0\0");
        for name in ["tstat", "beta"] {
            i32s(&mut b, &[1]);
            b.extend(2f32.to_le_bytes());
            b.extend(8f32.to_le_bytes());
            b.extend(name.as_bytes());
            b.push(0);
            b.extend([0u8; 12]);
            b.push(1);
            b.extend(b"<default>\0");
            b.extend(1f32.to_le_bytes());
            i32s(&mut b, &[0]);
            b.push(0);
            i32s(&mut b, &[0, 0, 0]);
            b.push(3);
            i32s(&mut b, &[2, 0, 0]);
        }
        for v in [1f32, 2.0, 3.0, 4.0] {
            b.extend(v.to_le_bytes());
        }
        std::fs::write(dir.join("a.vmp"), &b).unwrap();
        let h = read_vmp_header(dir.join("a.vmp")).unwrap();
        assert_eq!(h.names, ["tstat", "beta"]);
        assert_eq!(h.dims, Dims([2, 1, 1]));
        assert_eq!(read_vmp_map(dir.join("a.vmp"), 1).unwrap().data, [3.0, 4.0]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_cross_correlation_map_reads_as_its_lag_and_its_correlation() {
        let dir = tmp("vmp-lag");
        let mut b = Vec::new();
        let i32s = |b: &mut Vec<u8>, v: &[i32]| v.iter().for_each(|x| b.extend(x.to_le_bytes()));
        i32s(&mut b, &[0x5652_4D50]);
        put16(&mut b, 6);
        put16(&mut b, 1);
        i32s(&mut b, &[1, 0, 0, 0, 0, 0, 0]);
        i32s(&mut b, &[100, 102, 110, 111, 120, 121, 1, 2, 1, 1]);
        b.extend(b"a.vtc\0\0\0");
        i32s(&mut b, &[3]);
        b.extend(0.2f32.to_le_bytes());
        b.extend(0.8f32.to_le_bytes());
        b.extend(b"<CROSS-CORRELATION>\0");
        b.extend([0u8; 12]);
        b.push(1);
        b.extend(b"<default>\0");
        b.extend(1f32.to_le_bytes());
        i32s(&mut b, &[17, 0, 16, 0]); // lags, shown range, correlation or lag
        i32s(&mut b, &[0]);
        b.push(0);
        i32s(&mut b, &[0, 0, 0]);
        b.push(3);
        i32s(&mut b, &[2, 0, 0]);
        for v in [3.25f32, 0.0] {
            b.extend(v.to_le_bytes());
        }
        std::fs::write(dir.join("a.vmp"), &b).unwrap();
        let h = read_vmp_header(dir.join("a.vmp")).unwrap();
        assert_eq!(
            h.names,
            ["<CROSS-CORRELATION> · lag", "<CROSS-CORRELATION> · r"]
        );
        assert_eq!(read_vmp_map(dir.join("a.vmp"), 0).unwrap().data, [3.0, 0.0]);
        assert_eq!(
            read_vmp_map(dir.join("a.vmp"), 1).unwrap().data,
            [0.25, 0.0]
        );
        assert!(read_vmp_map(dir.join("a.vmp"), 2).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
