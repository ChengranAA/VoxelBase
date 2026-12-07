//! NIfTI-1 / NIfTI-2 reading and NIfTI-1 writing.
//!
//! Reads are streaming: only the header and the requested frame are read,
//! so the first frame of a large compressed 4D NIfTI does not require
//! decompressing the whole file. Random access into large files is the job
//! of the chunked cache (`vb-store`, planned).

use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::Path;

use flate2::Compression;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;

use crate::{Affine, Dims, Volume};

#[derive(Debug, thiserror::Error)]
pub enum NiftiError {
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("not a NIfTI file (sizeof_hdr = {0})")]
    BadMagic(i32),
    #[error("unsupported datatype code {0}")]
    UnsupportedDatatype(i16),
    #[error("invalid dimensions {0:?}")]
    BadDims(Vec<i64>),
    #[error("frame {frame} out of range (volume has {frames} frames)")]
    FrameOutOfRange { frame: u64, frames: u64 },
}

pub type Result<T> = std::result::Result<T, NiftiError>;

/// Voxel storage type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataType {
    U8,
    I8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
    /// RGB24: three bytes a voxel, read as one packed value
    /// (`r << 16 | g << 8 | b`, exact in an f32).
    Rgb24,
}

impl DataType {
    fn from_code(code: i16) -> Result<Self> {
        Ok(match code {
            2 => Self::U8,
            256 => Self::I8,
            4 => Self::I16,
            512 => Self::U16,
            8 => Self::I32,
            768 => Self::U32,
            16 => Self::F32,
            64 => Self::F64,
            128 => Self::Rgb24,
            c => return Err(NiftiError::UnsupportedDatatype(c)),
        })
    }

    pub fn code(self) -> i16 {
        match self {
            Self::U8 => 2,
            Self::I8 => 256,
            Self::I16 => 4,
            Self::U16 => 512,
            Self::I32 => 8,
            Self::U32 => 768,
            Self::F32 => 16,
            Self::F64 => 64,
            Self::Rgb24 => 128,
        }
    }

    pub fn size(self) -> usize {
        match self {
            Self::U8 | Self::I8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::F64 => 8,
            Self::Rgb24 => 3,
        }
    }
}

/// What a file says its values are (NIfTI's intent, AFNI's
/// BRICK_STATAUX, which share the codes): 3 a t with p1 degrees of
/// freedom, 4 an F with p1 and p2, 5 a z; 0 nothing said.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StatIntent {
    pub code: i32,
    pub params: [f64; 3],
}

impl StatIntent {
    pub const T: i32 = 3;
    pub const F: i32 = 4;
    pub const Z: i32 = 5;
}

/// Parsed header (NIfTI-1 and NIfTI-2 normalised to the same fields).
#[derive(Debug, Clone)]
pub struct NiftiHeader {
    pub version: u8,
    /// Spatial dims.
    pub dims: Dims,
    /// Number of frames (product of dims 4..7), 1 for 3D.
    pub frames: u64,
    pub datatype: DataType,
    pub pixdim: [f64; 4],
    pub vox_offset: u64,
    pub scl_slope: f64,
    pub scl_inter: f64,
    pub affine: Affine,
    pub qform_code: i32,
    pub sform_code: i32,
    /// The qform's own matrix, when its code is set (it may differ from
    /// the sform's, issue #31).
    pub qform_affine: Option<Affine>,
    /// `xyzt_units`: space in bits 0–2, time in bits 3–5 (8 s, 16 ms,
    /// 24 µs).
    pub xyzt_units: i32,
    pub intent: StatIntent,
    big_endian: bool,
}

impl NiftiHeader {
    /// The time between frames in seconds, read in the units the header
    /// declares (issue #15: 2 s, 2000 ms and 2 000 000 µs are one TR);
    /// with no unit declared, a value above 100 is taken as ms. None
    /// without a positive spacing.
    pub fn tr_seconds(&self) -> Option<f64> {
        let t = self.pixdim[3];
        if !(t.is_finite() && t > 0.0) {
            return None;
        }
        Some(match self.xyzt_units & 0x38 {
            8 => t,
            16 => t / 1e3,
            24 => t / 1e6,
            _ if t > 100.0 => t / 1e3,
            _ => t,
        })
    }

    pub fn frame_bytes(&self) -> usize {
        self.dims.len() * self.datatype.size()
    }

    /// Decode raw voxel bytes of this image into `out` (one value per
    /// voxel), with `scl_slope`/`scl_inter` applied.
    pub fn decode_into(&self, raw: &[u8], out: &mut [f32]) {
        let (slope, inter) = self.scaling();
        decode_into(raw, out, self.datatype, self.big_endian, slope, inter);
    }

    /// How a brick store keeps this image: 8- and 16-bit types as they are
    /// (with the scaling), everything else as scaled `f32`.
    pub fn brick_encoding(&self) -> crate::Encoding {
        use crate::BrickType as T;
        let ty = match self.datatype {
            DataType::U8 => T::U8,
            DataType::I8 => T::I8,
            DataType::U16 => T::U16,
            DataType::I16 => T::I16,
            _ => return crate::Encoding::F32,
        };
        let (slope, inter) = self.scaling();
        crate::Encoding {
            ty,
            slope: slope as f32,
            inter: inter as f32,
        }
    }

    /// Decode `raw` into the raw values of [`NiftiHeader::brick_encoding`]:
    /// unscaled for 8- and 16-bit types, else as [`NiftiHeader::decode_into`].
    pub fn decode_stored_into(&self, raw: &[u8], out: &mut [f32]) {
        if self.brick_encoding().ty == crate::BrickType::F32 {
            self.decode_into(raw, out)
        } else {
            decode_into(raw, out, self.datatype, self.big_endian, 1.0, 0.0)
        }
    }

    /// Put raw elements read from the file (whole elements) into
    /// little-endian byte order, in place.
    pub fn to_little_endian(&self, raw: &mut [u8]) {
        let n = self.datatype.size();
        if self.big_endian && n > 1 && self.datatype != DataType::Rgb24 {
            for e in raw.chunks_exact_mut(n) {
                e.reverse();
            }
        }
    }

    fn scaling(&self) -> (f64, f64) {
        if self.scl_slope == 0.0 || !self.scl_slope.is_finite() {
            (1.0, 0.0)
        } else {
            (self.scl_slope, self.scl_inter)
        }
    }
}

struct Buf<'a> {
    b: &'a [u8],
    be: bool,
}

impl Buf<'_> {
    fn arr<const N: usize>(&self, off: usize) -> [u8; N] {
        let mut a = [0; N];
        a.copy_from_slice(&self.b[off..off + N]);
        if self.be {
            a.reverse();
        }
        a
    }
    fn i16(&self, o: usize) -> i16 {
        i16::from_le_bytes(self.arr(o))
    }
    fn i32(&self, o: usize) -> i32 {
        i32::from_le_bytes(self.arr(o))
    }
    fn i64(&self, o: usize) -> i64 {
        i64::from_le_bytes(self.arr(o))
    }
    fn f32(&self, o: usize) -> f64 {
        f32::from_le_bytes(self.arr(o)) as f64
    }
    fn f64(&self, o: usize) -> f64 {
        f64::from_le_bytes(self.arr(o))
    }
}

/// Strip one of the supported single-file NIfTI extensions.
pub fn file_stem(name: &str) -> Option<&str> {
    [".nii.gz", ".nii.zst", ".nii"]
        .into_iter()
        .find_map(|suffix| name.strip_suffix(suffix))
}

fn open(path: &Path) -> Result<Box<dyn Read>> {
    let mut f = BufReader::with_capacity(1 << 20, File::open(path)?);
    let magic = f.fill_buf()?;
    if magic.starts_with(&[0x1f, 0x8b]) {
        Ok(Box::new(BufReader::with_capacity(
            1 << 20,
            MultiGzDecoder::new(f),
        )))
    } else if magic.starts_with(&[0x28, 0xb5, 0x2f, 0xfd])
        || magic.get(..4).is_some_and(|bytes| {
            (0x50..=0x5f).contains(&bytes[0]) && bytes[1..] == [0x2a, 0x4d, 0x18]
        })
    {
        Ok(Box::new(BufReader::with_capacity(
            1 << 20,
            zstd::stream::read::Decoder::with_buffer(f)?,
        )))
    } else {
        Ok(Box::new(f))
    }
}

/// Compressed files from this size up are inflated on several cores
/// (below it, starting the workers costs more than it saves).
const PARALLEL_GZIP: u64 = 32 << 20;

/// [`open`] for reading the voxels: a large `.nii.gz` is inflated in
/// parallel (rapidgzip's method: blocks are decoded speculatively from
/// guessed starts, then their back references resolved), several times
/// gzip's one-core speed. Every member's CRC32 and length are still
/// checked.
fn open_data(path: &Path) -> Result<Box<dyn Read>> {
    let mut magic = [0u8; 2];
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let gz = f.read_exact(&mut magic).is_ok() && magic == [0x1f, 0x8b];
    if !gz || len < PARALLEL_GZIP {
        return open(path);
    }
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let r = rapidgzip_core::Decoder::builder()
        .decoder_threads(threads)
        .build()
        .map_err(std::io::Error::other)?
        .open(path)
        .map_err(std::io::Error::other)?;
    Ok(Box::new(BufReader::with_capacity(1 << 20, r)))
}

fn parse_header(r: &mut dyn Read) -> Result<NiftiHeader> {
    let mut first = [0u8; 4];
    r.read_exact(&mut first)?;
    let le = i32::from_le_bytes(first);
    let be = i32::from_be_bytes(first);
    let (size, big_endian) = match (le, be) {
        (348 | 540, _) => (le, false),
        (_, 348 | 540) => (be, true),
        _ => return Err(NiftiError::BadMagic(le)),
    };
    let mut raw = vec![0u8; size as usize];
    raw[..4].copy_from_slice(&first);
    r.read_exact(&mut raw[4..])?;
    let b = Buf {
        b: &raw,
        be: big_endian,
    };

    let (version, dim, datatype, pixdim, vox_offset, slope, inter, qcode, scode, quat, srow, intent, units);
    if size == 348 {
        version = 1;
        units = raw[123] as i32;
        dim = (0..8).map(|i| b.i16(40 + 2 * i) as i64).collect::<Vec<_>>();
        datatype = b.i16(70);
        pixdim = (0..8).map(|i| b.f32(76 + 4 * i)).collect::<Vec<_>>();
        vox_offset = b.f32(108) as u64;
        slope = b.f32(112);
        inter = b.f32(116);
        qcode = b.i16(252) as i32;
        scode = b.i16(254) as i32;
        quat = (0..6).map(|i| b.f32(256 + 4 * i)).collect::<Vec<_>>();
        srow = (0..12).map(|i| b.f32(280 + 4 * i)).collect::<Vec<_>>();
        intent = StatIntent {
            code: b.i16(68) as i32,
            params: [b.f32(56), b.f32(60), b.f32(64)],
        };
    } else {
        version = 2;
        units = b.i32(500);
        dim = (0..8).map(|i| b.i64(16 + 8 * i)).collect::<Vec<_>>();
        datatype = b.i16(12);
        pixdim = (0..8).map(|i| b.f64(104 + 8 * i)).collect::<Vec<_>>();
        vox_offset = b.i64(168) as u64;
        slope = b.f64(176);
        inter = b.f64(184);
        qcode = b.i32(344);
        scode = b.i32(348);
        quat = (0..6).map(|i| b.f64(352 + 8 * i)).collect::<Vec<_>>();
        srow = (0..12).map(|i| b.f64(400 + 8 * i)).collect::<Vec<_>>();
        intent = StatIntent {
            code: b.i32(504),
            params: [b.f64(80), b.f64(88), b.f64(96)],
        };
    }

    let ndim = dim[0];
    if !(1..=7).contains(&ndim) || dim[1..=ndim as usize].iter().any(|&d| d < 1) {
        return Err(NiftiError::BadDims(dim));
    }
    let d = |i: usize| if (i as i64) <= ndim { dim[i] } else { 1 };
    let spatial = [d(1), d(2), d(3)];
    if spatial.iter().any(|&x| x > u32::MAX as i64) {
        return Err(NiftiError::BadDims(dim));
    }
    let frames = (4..=7).map(|i| d(i) as u64).product();
    let pix3 = [pixdim[1].abs(), pixdim[2].abs(), pixdim[3].abs()];
    let pix3 = pix3.map(|p| if p > 0.0 { p } else { 1.0 });

    let qform_affine = (qcode > 0).then(|| {
        Affine::from_quatern(quat[0], quat[1], quat[2], [quat[3], quat[4], quat[5]], pix3, pixdim[0])
    });
    let affine = if scode > 0 {
        let mut m = Affine::IDENTITY;
        for r in 0..3 {
            m.0[r].copy_from_slice(&srow[4 * r..4 * r + 4]);
        }
        m
    } else if qcode > 0 {
        Affine::from_quatern(
            quat[0],
            quat[1],
            quat[2],
            [quat[3], quat[4], quat[5]],
            pix3,
            pixdim[0],
        )
    } else {
        Affine::from_spacing(pix3)
    };

    Ok(NiftiHeader {
        version,
        dims: Dims(spatial.map(|x| x as u32)),
        frames,
        datatype: DataType::from_code(datatype)?,
        pixdim: [pix3[0], pix3[1], pix3[2], pixdim[4]],
        vox_offset: vox_offset.max(size as u64),
        scl_slope: slope,
        scl_inter: inter,
        affine,
        qform_code: qcode,
        sform_code: scode,
        qform_affine,
        xyzt_units: units,
        intent,
        big_endian,
    })
}

pub fn read_header(path: impl AsRef<Path>) -> Result<NiftiHeader> {
    parse_header(&mut *open(path.as_ref())?)
}

/// What AFNI wrote into a NIfTI file's header extension (code 4, an XML
/// copy of its .HEAD): each sub-brick's label and statistic.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AfniBricks {
    pub labels: Vec<String>,
    /// One per frame; code 0 where AFNI says the sub-brick is no statistic.
    pub stats: Vec<StatIntent>,
}

/// The AFNI extension of a NIfTI file, when it has one.
pub fn read_afni_extension(path: impl AsRef<Path>) -> Result<Option<AfniBricks>> {
    let path = path.as_ref();
    let frames = read_header(path)?.frames as usize;
    Ok(read_extensions(path)?
        .into_iter()
        .find(|(code, _)| *code == 4)
        .map(|(_, data)| afni_xml(&String::from_utf8_lossy(&data), frames)))
}

/// Every header extension of a NIfTI file, its code and data, in order
/// (what an export carries on, issue #35).
pub fn read_extensions(path: impl AsRef<Path>) -> Result<Vec<(i32, Vec<u8>)>> {
    let mut out = Vec::new();
    let mut r = open(path.as_ref())?;
    let h = parse_header(&mut *r)?;
    let start = if h.version == 1 { 348u64 } else { 540 };
    // The extender (four bytes, the first not 0 when extensions follow),
    // then esize (a multiple of 16, its own 8 bytes included), ecode, data.
    if h.vox_offset < start + 4 + 8 {
        return Ok(out);
    }
    let mut ext = [0u8; 4];
    if r.read_exact(&mut ext).is_err() || ext[0] == 0 {
        return Ok(out);
    }
    let mut at = start + 4;
    let word = |b: [u8; 4]| {
        if h.big_endian {
            i32::from_be_bytes(b)
        } else {
            i32::from_le_bytes(b)
        }
    };
    while at + 8 <= h.vox_offset {
        let mut two = [0u8; 8];
        if r.read_exact(&mut two).is_err() {
            break;
        }
        let size = word(two[..4].try_into().unwrap());
        let code = word(two[4..].try_into().unwrap());
        if size < 8 || at + size as u64 > h.vox_offset || size > 64 << 20 {
            break;
        }
        let mut data = vec![0u8; size as usize - 8];
        r.read_exact(&mut data)?;
        at += size as u64;
        // The padding to 16 bytes is the writer's, not the data's.
        while data.last() == Some(&0) {
            data.pop();
        }
        out.push((code, data));
    }
    Ok(out)
}

/// Put one header extension (`code`, `data`) into an uncompressed
/// NIfTI-1 file written here (no extension yet): what AFNI's writer adds,
/// for tests.
#[doc(hidden)]
pub fn add_extension(path: impl AsRef<Path>, code: i32, data: &[u8]) -> Result<()> {
    let path = path.as_ref();
    let old = std::fs::read(path)?;
    let h = parse_header(&mut &old[..])?;
    let mut data = data.to_vec();
    while !(data.len() + 8).is_multiple_of(16) {
        data.push(0);
    }
    let esize = data.len() as i32 + 8;
    let mut new = old[..348].to_vec();
    new[108..112].copy_from_slice(&((352 + esize) as f32).to_le_bytes());
    new.extend([1, 0, 0, 0]);
    new.extend(esize.to_le_bytes());
    new.extend(code.to_le_bytes());
    new.extend(&data);
    new.extend(&old[h.vox_offset as usize..]);
    std::fs::write(path, new)?;
    Ok(())
}

/// BRICK_LABS and BRICK_STATAUX out of AFNI's `<AFNI_atr atr_name="…">`
/// elements.
fn afni_xml(text: &str, frames: usize) -> AfniBricks {
    let attr = |name: &str| -> Option<String> {
        let key = format!("atr_name=\"{name}\"");
        let at = text.find(&key)?;
        let body = &text[at + key.len()..];
        let body = &body[body.find('>')? + 1..];
        let body = &body[..body.find("</AFNI_atr>")?];
        Some(
            body.replace("&quot;", "\"")
                .replace("&apos;", "'")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&"),
        )
    };
    let aux = attr("BRICK_STATAUX")
        .map(|s| crate::volfmt::numbers(&s))
        .unwrap_or_default();
    let (labels, stats) = crate::volfmt::afni_bricks(attr("BRICK_LABS").as_deref(), &aux, frames);
    AfniBricks { labels, stats }
}

/// Read one frame of a (possibly 4D) image as `f32`, with `scl_slope`/`scl_inter` applied.
pub fn read_frame(path: impl AsRef<Path>, frame: u64) -> Result<(NiftiHeader, Volume<f32>)> {
    let mut r = open_data(path.as_ref())?;
    let h = parse_header(&mut *r)?;
    if frame >= h.frames {
        return Err(NiftiError::FrameOutOfRange {
            frame,
            frames: h.frames,
        });
    }
    let hdr_size = if h.version == 1 { 348 } else { 540 };
    let skip = (h.vox_offset - hdr_size) + frame * h.frame_bytes() as u64;
    io::copy(&mut (&mut r).take(skip), &mut io::sink())?;

    let mut raw = vec![0u8; h.frame_bytes()];
    r.read_exact(&mut raw)?;
    // The last frame: read the few bytes left so a compressed file's
    // CRC32 and length are checked (see `SliceReader::finish`).
    if frame + 1 == h.frames {
        io::copy(&mut r, &mut io::sink())?;
    }
    let (slope, inter) = h.scaling();
    let data = decode(&raw, h.datatype, h.big_endian, slope, inter);
    let vol = Volume {
        dims: h.dims,
        affine: h.affine,
        data,
    };
    Ok((h, vol))
}

/// Streams one frame of an image a few z-slices at a time, so volumes larger
/// than memory can be converted (e.g. into the brick cache).
pub struct SliceReader {
    header: NiftiHeader,
    reader: Box<dyn Read>,
    next_z: u32,
}

impl SliceReader {
    pub fn open(path: impl AsRef<Path>, frame: u64) -> Result<Self> {
        let mut reader = open_data(path.as_ref())?;
        let header = parse_header(&mut *reader)?;
        if frame >= header.frames {
            return Err(NiftiError::FrameOutOfRange {
                frame,
                frames: header.frames,
            });
        }
        let hdr_size = if header.version == 1 { 348 } else { 540 };
        let skip = (header.vox_offset - hdr_size) + frame * header.frame_bytes() as u64;
        io::copy(&mut (&mut reader).take(skip), &mut io::sink())?;
        Ok(Self {
            header,
            reader,
            next_z: 0,
        })
    }

    pub fn header(&self) -> &NiftiHeader {
        &self.header
    }

    /// Continue with the next frame of the stream (after reading every
    /// slice of this one).
    pub fn next_frame(&mut self) {
        self.next_z = 0;
    }

    /// Next z index to be read.
    pub fn next_z(&self) -> u32 {
        self.next_z
    }

    /// Read up to `n` z-slices (x fastest, then y, then z). Returns an
    /// empty vector at the end of the frame.
    pub fn read_slices(&mut self, n: u32) -> Result<Vec<f32>> {
        let raw = self.read_raw(n)?;
        let mut out = vec![0f32; raw.len() / self.header.datatype.size()];
        self.header.decode_into(&raw, &mut out);
        Ok(out)
    }

    /// Read up to `n` z-slices as the file stores them (decode with
    /// [`NiftiHeader::decode_into`]). Empty at the end of the frame.
    pub fn read_raw(&mut self, n: u32) -> Result<Vec<u8>> {
        let mut raw = Vec::new();
        self.read_raw_into(n, &mut raw)?;
        Ok(raw)
    }

    /// Read what is left of the file, so a compressed file's checks run:
    /// gzip's CRC32 and length are compared only at its end, which reading
    /// the voxels alone never reaches. An error means the voxels read were
    /// not what the file holds. For the last frame this is a few bytes.
    pub fn finish(mut self) -> Result<()> {
        io::copy(&mut self.reader, &mut io::sink())?;
        Ok(())
    }

    /// [`SliceReader::read_raw`] into `raw` (resized; its memory reused).
    pub fn read_raw_into(&mut self, n: u32, raw: &mut Vec<u8>) -> Result<()> {
        let [nx, ny, nz] = self.header.dims.0;
        let n = n.min(nz - self.next_z);
        raw.resize(nx as usize * ny as usize * n as usize * self.header.datatype.size(), 0);
        self.reader.read_exact(raw)?;
        self.next_z += n;
        Ok(())
    }
}

/// Read the first frame.
pub fn read_volume(path: impl AsRef<Path>) -> Result<Volume<f32>> {
    Ok(read_frame(path, 0)?.1)
}

/// Read a label image (rounded, clamped to `u16`).
pub fn read_labels(path: impl AsRef<Path>) -> Result<Volume<u16>> {
    let v = read_volume(path)?;
    let data = v
        .data
        .iter()
        .map(|&x| x.round().clamp(0.0, u16::MAX as f32) as u16)
        .collect();
    Ok(Volume {
        dims: v.dims,
        affine: v.affine,
        data,
    })
}

fn decode(raw: &[u8], dt: DataType, be: bool, slope: f64, inter: f64) -> Vec<f32> {
    let mut out = vec![0f32; raw.len() / dt.size()];
    decode_into(raw, &mut out, dt, be, slope, inter);
    out
}

/// Decode `raw` into `out` (one value per element of `raw`).
fn decode_into(raw: &[u8], out: &mut [f32], dt: DataType, be: bool, slope: f64, inter: f64) {
    macro_rules! conv {
        ($t:ty, $n:expr) => {
            for (o, c) in out.iter_mut().zip(raw.chunks_exact($n)) {
                let mut a = [0u8; $n];
                a.copy_from_slice(c);
                if be {
                    a.reverse();
                }
                *o = (<$t>::from_le_bytes(a) as f64 * slope + inter) as f32;
            }
        };
    }
    match dt {
        DataType::U8 => conv!(u8, 1),
        DataType::I8 => conv!(i8, 1),
        DataType::I16 => conv!(i16, 2),
        DataType::U16 => conv!(u16, 2),
        DataType::I32 => conv!(i32, 4),
        DataType::U32 => conv!(u32, 4),
        DataType::F32 => conv!(f32, 4),
        DataType::F64 => conv!(f64, 8),
        // Packed, not scaled: the colour is the value.
        DataType::Rgb24 => {
            for (o, c) in out.iter_mut().zip(raw.as_chunks::<3>().0) {
                *o = ((u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2])) as f32;
            }
        }
    }
}

/// Element types that can be written to NIfTI.
pub trait NiftiElement: Copy {
    const DATATYPE: DataType;
    fn write_le(&self, out: &mut Vec<u8>);
}

macro_rules! element {
    ($t:ty, $dt:expr) => {
        impl NiftiElement for $t {
            const DATATYPE: DataType = $dt;
            fn write_le(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_le_bytes());
            }
        }
    };
}
element!(u8, DataType::U8);
element!(i16, DataType::I16);
element!(u16, DataType::U16);
element!(f32, DataType::F32);

/// What space a file's transforms say they are in: the NIfTI qform and
/// sform codes (1 scanner, 2 aligned, 3 Talairach, 4 MNI, 5 template).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Forms {
    pub qform: i32,
    pub sform: i32,
    /// The source's own qform matrix and the affine it was read with:
    /// written on the same grid, the qform keeps its own matrix rather
    /// than taking the sform's (issue #31).
    pub kept: Option<(Affine, Affine)>,
}

impl Default for Forms {
    /// Nothing known: the affine is the scanner's, sform only.
    fn default() -> Forms {
        Forms { qform: 0, sform: 1, kept: None }
    }
}

impl Forms {
    /// The codes, and the qform's own matrix, of a header.
    pub fn of_header(h: &NiftiHeader) -> Forms {
        Forms {
            qform: h.qform_code,
            sform: h.sform_code,
            kept: h.qform_affine.map(|q| (q, h.affine)),
        }
    }

    /// Only the codes (two files saying the same spaces).
    pub fn codes(&self) -> (i32, i32) {
        (self.qform, self.sform)
    }

    /// The codes of the file at `path`, when its header reads.
    pub fn of(path: impl AsRef<Path>) -> Option<Forms> {
        let h = read_header(path).ok()?;
        Some(Forms::of_header(&h))
    }
}

/// Write a 3D volume as NIfTI-1 with optional gzip or Zstandard compression.
/// The sform carries the affine, as scanner coordinates.
pub fn write_volume<T: NiftiElement>(path: impl AsRef<Path>, vol: &Volume<T>) -> Result<()> {
    write_frames(path, &[vol], 1.0, Forms::default())
}

/// Write a 3D volume keeping the space its source said it was in (an edit
/// on the same grid, issue #14): the sform with the source's code (its
/// qform's, when it had only that), and the qform too, with its code, when
/// the affine is a rotation and scaling; else the qform is left unset
/// rather than saying a space it does not hold.
pub fn write_volume_in<T: NiftiElement>(path: impl AsRef<Path>, vol: &Volume<T>, forms: Forms) -> Result<()> {
    write_frames(path, &[vol], 1.0, forms)
}

/// The quaternion of `a` (b, c, d), its offset and qfac, when its 3×3 part
/// is a rotation times spacing (NIfTI's qform can hold nothing else).
fn quatern_of(a: &Affine) -> Option<([f64; 3], [f64; 3], f64)> {
    let sp = a.spacing();
    if sp.iter().any(|s| *s <= 0.0) {
        return None;
    }
    let mut r: [[f64; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| a.0[i][j] / sp[j]));
    let det = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
        - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
        + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
    let qfac = if det < 0.0 { -1.0 } else { 1.0 };
    for row in &mut r {
        row[2] *= qfac;
    }
    for i in 0..3 {
        for j in 0..3 {
            let dot: f64 = (0..3).map(|k| r[k][i] * r[k][j]).sum();
            if (dot - if i == j { 1.0 } else { 0.0 }).abs() > 1e-4 {
                return None;
            }
        }
    }
    let (r11, r12, r13) = (r[0][0], r[0][1], r[0][2]);
    let (r21, r22, r23) = (r[1][0], r[1][1], r[1][2]);
    let (r31, r32, r33) = (r[2][0], r[2][1], r[2][2]);
    let t = r11 + r22 + r33 + 1.0;
    let (mut qa, mut b, mut c, mut d);
    if t > 0.5 {
        qa = 0.5 * t.sqrt();
        b = 0.25 * (r32 - r23) / qa;
        c = 0.25 * (r13 - r31) / qa;
        d = 0.25 * (r21 - r12) / qa;
    } else {
        let xd = 1.0 + r11 - (r22 + r33);
        let yd = 1.0 + r22 - (r11 + r33);
        let zd = 1.0 + r33 - (r11 + r22);
        if xd > 1.0 {
            b = 0.5 * xd.sqrt();
            c = 0.25 * (r12 + r21) / b;
            d = 0.25 * (r13 + r31) / b;
            qa = 0.25 * (r32 - r23) / b;
        } else if yd > 1.0 {
            c = 0.5 * yd.sqrt();
            b = 0.25 * (r12 + r21) / c;
            d = 0.25 * (r23 + r32) / c;
            qa = 0.25 * (r13 - r31) / c;
        } else {
            d = 0.5 * zd.sqrt();
            b = 0.25 * (r13 + r31) / d;
            c = 0.25 * (r23 + r32) / d;
            qa = 0.25 * (r21 - r12) / d;
        }
        if qa < 0.0 {
            (b, c, d) = (-b, -c, -d);
            qa = -qa;
        }
    }
    let _ = qa;
    Some(([b, c, d], [a.0[0][3], a.0[1][3], a.0[2][3]], qfac))
}

/// Write a 4D series (frames on one grid, `tr` seconds apart).
pub fn write_series<T: NiftiElement>(
    path: impl AsRef<Path>,
    frames: &[Volume<T>],
    tr: f64,
) -> Result<()> {
    write_series_in(path, frames, tr, Forms::default())
}

/// A 4D series keeping the space its source said it was in (issue #17).
pub fn write_series_in<T: NiftiElement>(
    path: impl AsRef<Path>,
    frames: &[Volume<T>],
    tr: f64,
    forms: Forms,
) -> Result<()> {
    let refs: Vec<&Volume<T>> = frames.iter().collect();
    write_frames(path, &refs, tr, forms)
}

/// [`write_series_in`] with header extensions carried on from a source
/// (an AFNI bucket's labels and statistics, issue #35).
pub fn write_series_with<T: NiftiElement>(
    path: impl AsRef<Path>,
    frames: &[Volume<T>],
    tr: f64,
    forms: Forms,
    extensions: &[(i32, Vec<u8>)],
) -> Result<()> {
    let refs: Vec<&Volume<T>> = frames.iter().collect();
    write_frames_ext(path, &refs, tr, forms, extensions)
}

fn write_frames<T: NiftiElement>(
    path: impl AsRef<Path>,
    frames: &[&Volume<T>],
    tr: f64,
    forms: Forms,
) -> Result<()> {
    write_frames_ext(path, frames, tr, forms, &[])
}

fn write_frames_ext<T: NiftiElement>(
    path: impl AsRef<Path>,
    frames: &[&Volume<T>],
    tr: f64,
    forms: Forms,
    extensions: &[(i32, Vec<u8>)],
) -> Result<()> {
    let path = path.as_ref();
    let vol = frames[0];
    let n = frames.len();
    let dt = T::DATATYPE;
    let h = header(dt, vol.dims, &vol.affine, n, tr, forms, extensions)?;
    let mut body = Vec::with_capacity(n * vol.data.len() * dt.size());
    for f in frames {
        for v in &f.data {
            v.write_le(&mut body);
        }
    }
    write_out(path, &h, |w| w.write_all(&body))
}

/// Write a 3D volume slice by slice, never holding it whole: `slice(z,
/// buf)` fills the zeroed `buf` (x fastest) with slice `z`. For volumes
/// kept sparse (a segmentation of a 100 µm template is 17 GB dense).
pub fn write_volume_slices<T: NiftiElement + Default>(
    path: impl AsRef<Path>,
    dims: Dims,
    affine: Affine,
    forms: Forms,
    mut slice: impl FnMut(u32, &mut [T]),
) -> Result<()> {
    let dt = T::DATATYPE;
    let h = header(dt, dims, &affine, 1, 1.0, forms, &[])?;
    let [nx, ny, nz] = dims.0;
    let mut buf = vec![T::default(); nx as usize * ny as usize];
    let mut bytes = Vec::with_capacity(buf.len() * dt.size());
    write_out(path.as_ref(), &h, |w| {
        for z in 0..nz {
            buf.fill(T::default());
            slice(z, &mut buf);
            bytes.clear();
            for v in &buf {
                v.write_le(&mut bytes);
            }
            w.write_all(&bytes)?;
        }
        Ok(())
    })
}

/// A NIfTI-1 header (and its extensions) for `n` frames on `dims`/`affine`.
fn header(
    dt: DataType,
    vdims: Dims,
    affine: &Affine,
    n: usize,
    tr: f64,
    forms: Forms,
    extensions: &[(i32, Vec<u8>)],
) -> Result<Vec<u8>> {
    let mut h = vec![0u8; 352];
    let put = |h: &mut Vec<u8>, off: usize, bytes: &[u8]| {
        h[off..off + bytes.len()].copy_from_slice(bytes)
    };
    put(&mut h, 0, &348i32.to_le_bytes());
    let dims = [
        if n > 1 { 4i16 } else { 3 },
        vdims.0[0] as i16,
        vdims.0[1] as i16,
        vdims.0[2] as i16,
        n as i16,
        1,
        1,
        1,
    ];
    if vdims.0.iter().any(|&d| d > i16::MAX as u32) {
        return Err(NiftiError::BadDims(
            vdims.0.iter().map(|&d| d as i64).collect(),
        ));
    }
    for (i, d) in dims.iter().enumerate() {
        put(&mut h, 40 + 2 * i, &d.to_le_bytes());
    }
    put(&mut h, 70, &dt.code().to_le_bytes());
    put(&mut h, 72, &((dt.size() * 8) as i16).to_le_bytes());
    let sp = affine.spacing();
    let pixdim = [
        1.0f32,
        sp[0] as f32,
        sp[1] as f32,
        sp[2] as f32,
        tr as f32,
        1.0,
        1.0,
        1.0,
    ];
    for (i, p) in pixdim.iter().enumerate() {
        put(&mut h, 76 + 4 * i, &p.to_le_bytes());
    }
    put(&mut h, 108, &352f32.to_le_bytes());
    put(&mut h, 112, &1f32.to_le_bytes());
    put(&mut h, 123, &[2u8 | 8]); // xyzt_units: mm, s
    // The sform carries the affine, in the space its source said (its
    // qform's code when it had only that); the qform, with its code, only
    // where it can hold the same affine.
    let scode = if forms.sform > 0 { forms.sform } else if forms.qform > 0 { forms.qform } else { 1 };
    put(&mut h, 254, &(scode as i16).to_le_bytes());
    // The source's own qform when the grid is the one it was read on
    // (issue #31: a scanner qform beside an MNI sform stays itself).
    let same = |a: &Affine, b: &Affine| (0..3).all(|r| (0..4).all(|c| (a.0[r][c] - b.0[r][c]).abs() < 1e-4));
    let qaffine = match forms.kept {
        Some((q, read_as)) if same(&read_as, affine) => q,
        _ => *affine,
    };
    if forms.qform > 0
        && let Some((q, off, qfac)) = quatern_of(&qaffine)
    {
        put(&mut h, 252, &(forms.qform as i16).to_le_bytes());
        put(&mut h, 76, &(qfac as f32).to_le_bytes());
        // The qform takes its axis scales from pixdim: the qform's own
        // (issue #31: a 1.8 × 2.0 × 2.2 mm scanner qform beside a 2 mm
        // MNI sform); the sform holds its own matrix whole.
        let qs = qaffine.spacing();
        for (i, v) in qs.iter().enumerate() {
            put(&mut h, 80 + 4 * i, &(*v as f32).to_le_bytes());
        }
        for (i, v) in q.iter().chain(off.iter()).enumerate() {
            put(&mut h, 256 + 4 * i, &(*v as f32).to_le_bytes());
        }
    }
    for (r, row) in affine.0.iter().take(3).enumerate() {
        for (c, x) in row.iter().enumerate() {
            put(
                &mut h,
                280 + 16 * r + 4 * c,
                &(*x as f32).to_le_bytes(),
            );
        }
    }
    put(&mut h, 344, b"n+1\0");
    if !extensions.is_empty() {
        h[348] = 1;
        for (code, data) in extensions {
            let mut data = data.clone();
            while !(data.len() + 8).is_multiple_of(16) {
                data.push(0);
            }
            h.extend((data.len() as i32 + 8).to_le_bytes());
            h.extend(code.to_le_bytes());
            h.extend(&data);
        }
        let at = h.len() as f32;
        put(&mut h, 108, &at.to_le_bytes());
    }

    Ok(h)
}

/// Write `h` then the body, gzip or Zstandard by the file's ending.
fn write_out(path: &Path, h: &[u8], mut body: impl FnMut(&mut dyn Write) -> io::Result<()>) -> Result<()> {
    let file = BufWriter::new(File::create(path)?);
    if path.extension().is_some_and(|e| e == "gz") {
        let mut w = GzEncoder::new(file, Compression::fast());
        w.write_all(h)?;
        body(&mut w)?;
        w.finish()?.flush()?;
    } else if path.extension().is_some_and(|e| e == "zst") {
        let mut w = zstd::stream::write::Encoder::new(file, 3)?;
        w.write_all(h)?;
        body(&mut w)?;
        w.finish()?.flush()?;
    } else {
        let mut w = file;
        w.write_all(h)?;
        body(&mut w)?;
        w.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {

    /// An RGB24 NIfTI-1 file of `nx × 1 × 1` voxels with these colours.
    pub(crate) fn write_rgb24(path: &Path, rgb: &[[u8; 3]]) {
        let nx = rgb.len();
        let flat: Vec<u8> = rgb.iter().flatten().copied().collect();
        let vol = Volume { dims: Dims([3 * nx as u32, 1, 1]), affine: Affine::IDENTITY, data: flat };
        write_volume(path, &vol).unwrap();
        let mut b = std::fs::read(path).unwrap();
        b[42..44].copy_from_slice(&(nx as i16).to_le_bytes()); // dim[1]
        b[70..72].copy_from_slice(&128i16.to_le_bytes()); // datatype
        b[72..74].copy_from_slice(&24i16.to_le_bytes()); // bitpix
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn rgb24_reads_as_packed_colours() {
        let dir = std::env::temp_dir().join(format!("vb-rgb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("c.nii");
        write_rgb24(&p, &[[255, 0, 0], [0, 128, 255], [1, 2, 3]]);
        assert_eq!(read_header(&p).unwrap().datatype, DataType::Rgb24);
        let v = read_volume(&p).unwrap();
        assert_eq!(v.dims.0, [3, 1, 1]);
        assert_eq!(v.data, vec![0xFF0000 as f32, 0x0080FF as f32, 0x010203 as f32]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vb-core-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn sample() -> Volume<f32> {
        let dims = Dims([5, 4, 3]);
        let mut affine = Affine::from_spacing([0.8, 0.8, 0.8]);
        affine.0[0][3] = -100.0;
        let data = (0..dims.len()).map(|i| i as f32 * 0.5).collect();
        Volume { dims, affine, data }
    }

    #[test]
    fn tr_reads_in_its_declared_unit() {
        // Issue #15: 2 s as s, ms and µs; no unit, the old guess.
        let p = tmp("tr.nii");
        let v = sample();
        write_series(&p, &[v.clone(), v.clone()], 2.0).unwrap();
        let mut bytes = std::fs::read(&p).unwrap();
        for (units, t, want) in [(10u8, 2.0f32, 2.0), (18, 2000.0, 2.0), (26, 2_000_000.0, 2.0), (2, 2000.0, 2.0), (2, 2.0, 2.0)] {
            bytes[123] = units;
            bytes[92..96].copy_from_slice(&t.to_le_bytes());
            std::fs::write(&p, &bytes).unwrap();
            let h = read_header(&p).unwrap();
            assert_eq!(h.tr_seconds(), Some(want), "units {units}, pixdim {t}");
        }
    }

    #[test]
    fn an_edit_keeps_its_space() {
        // Issue #14: an MNI file (sform 4, qform 4) saved again stays MNI,
        // and its qform alone gives the same affine.
        let mut v = sample();
        // A rotation about z and an LR flip, as real headers have.
        let (cz, sz) = (0.3f64.cos(), 0.3f64.sin());
        v.affine.0[0][0] = -0.8 * cz;
        v.affine.0[0][1] = -0.8 * sz;
        v.affine.0[1][0] = -0.8 * sz;
        v.affine.0[1][1] = 0.8 * cz;
        let p = tmp("mni.nii");
        write_volume_in(&p, &v, Forms { qform: 4, sform: 4, kept: None }).unwrap();
        let h = read_header(&p).unwrap();
        assert_eq!((h.qform_code, h.sform_code), (4, 4));
        let mut bytes = std::fs::read(&p).unwrap();
        bytes[254..256].copy_from_slice(&0i16.to_le_bytes());
        std::fs::write(&p, &bytes).unwrap();
        let q = read_header(&p).unwrap().affine;
        for r in 0..3 {
            for c in 0..4 {
                assert!((q.0[r][c] - v.affine.0[r][c]).abs() < 1e-4, "{r},{c}: {:?} vs {:?}", q.0, v.affine.0);
            }
        }
        // Only an sform said MNI: the qform stays unset.
        write_volume_in(&p, &v, Forms { qform: 0, sform: 4, kept: None }).unwrap();
        let h = read_header(&p).unwrap();
        assert_eq!((h.qform_code, h.sform_code), (0, 4));
        // A shear has no qform: unset, not a wrong space.
        v.affine.0[0][1] += 0.3;
        write_volume_in(&p, &v, Forms { qform: 4, sform: 4, kept: None }).unwrap();
        let h = read_header(&p).unwrap();
        assert_eq!((h.qform_code, h.sform_code), (0, 4));
    }

    #[test]
    fn roundtrip_plain_gzip_and_zstd() {
        let v = sample();
        for name in ["a.nii", "a.nii.gz", "a.nii.zst"] {
            let p = tmp(name);
            write_volume(&p, &v).unwrap();
            let h = read_header(&p).unwrap();
            assert_eq!(h.dims, v.dims);
            assert_eq!(h.frames, 1);
            assert_eq!(h.sform_code, 1);
            let r = read_volume(&p).unwrap();
            assert_eq!(r.data, v.data);
            assert!((r.affine.0[0][3] + 100.0).abs() < 1e-6);
            assert!((r.spacing()[1] - 0.8).abs() < 1e-6);
        }
    }

    /// What AFNI writes for a bucket of an F, a coefficient and a t.
    pub const AFNI_XML: &str = "<?xml version='1.0' ?>\n<AFNI_attributes ni_form=\"ni_group\" >\n\
        <AFNI_atr ni_type=\"String\" ni_dimen=\"1\" atr_name=\"BRICK_LABS\" >\n \
        \"Full_Fstat~face#0_Coef~face#0_Tstat\"\n</AFNI_atr>\n\
        <AFNI_atr ni_type=\"float\" ni_dimen=\"8\" atr_name=\"BRICK_STATAUX\" >\n \
        0 4 2 6 520 2 3 1 520\n</AFNI_atr>\n</AFNI_attributes>\n";

    #[test]
    fn afni_extension_names_its_sub_bricks() {
        let v = sample();
        let p = tmp("bucket.nii");
        write_series(&p, &[v.clone(), v.clone(), v.clone()], 1.0).unwrap();
        assert_eq!(read_afni_extension(&p).unwrap(), None, "no extension");
        add_extension(&p, 4, AFNI_XML.as_bytes()).unwrap();
        let a = read_afni_extension(&p).unwrap().unwrap();
        assert_eq!(a.labels, ["Full_Fstat", "face#0_Coef", "face#0_Tstat"]);
        assert_eq!(a.stats[0], StatIntent { code: 4, params: [6.0, 520.0, 0.0] });
        assert_eq!(a.stats[1].code, 0, "a coefficient is no statistic");
        assert_eq!(a.stats[2], StatIntent { code: 3, params: [520.0, 0.0, 0.0] });
        assert_eq!(read_frame(&p, 2).unwrap().1.data, v.data, "voxels still found");
    }

    #[test]
    fn slice_reader_streams_the_frame() {
        let v = sample();
        let p = tmp("slices.nii.gz");
        write_volume(&p, &v).unwrap();
        let mut r = SliceReader::open(&p, 0).unwrap();
        let mut all = Vec::new();
        loop {
            let s = r.read_slices(2).unwrap();
            if s.is_empty() {
                break;
            }
            all.extend(s);
        }
        assert_eq!(all, v.data);
        assert_eq!(r.next_z(), 3);
    }

    #[test]
    fn labels_roundtrip() {
        let mut v = Volume::filled(Dims([3, 3, 3]), Affine::IDENTITY, 0u16);
        v.set([1, 2, 0], 2);
        v.set([2, 2, 2], 3);
        let p = tmp("seg.nii.zst");
        write_volume(&p, &v).unwrap();
        let r = read_labels(&p).unwrap();
        assert_eq!(r.data, v.data);
    }

    #[test]
    fn reads_frame_of_4d_nifti2() {
        // Hand-build a tiny big-endian NIfTI-2 4D int16 file with slope.
        let mut h = vec![0u8; 544];
        let put = |h: &mut Vec<u8>, o: usize, b: &[u8]| {
            let mut b = b.to_vec();
            b.reverse(); // to big endian
            h[o..o + b.len()].copy_from_slice(&b);
        };
        put(&mut h, 0, &540i32.to_le_bytes());
        h[4..12].copy_from_slice(b"n+2\0\r\n\x1a\n");
        put(&mut h, 12, &4i16.to_le_bytes());
        for (i, d) in [4i64, 2, 2, 1, 3, 1, 1, 1].iter().enumerate() {
            put(&mut h, 16 + 8 * i, &d.to_le_bytes());
        }
        for (i, p) in [1.0f64, 2.0, 2.0, 2.0, 1.5, 0.0, 0.0, 0.0]
            .iter()
            .enumerate()
        {
            put(&mut h, 104 + 8 * i, &p.to_le_bytes());
        }
        put(&mut h, 168, &544i64.to_le_bytes());
        put(&mut h, 176, &2.0f64.to_le_bytes());
        put(&mut h, 184, &1.0f64.to_le_bytes());
        for t in 0..3i16 {
            for i in 0..4i16 {
                h.extend_from_slice(&(t * 10 + i).to_be_bytes());
            }
        }
        let p = tmp("four.nii");
        std::fs::write(&p, &h).unwrap();
        let (hdr, v) = read_frame(&p, 2).unwrap();
        assert_eq!(hdr.version, 2);
        assert_eq!(hdr.frames, 3);
        assert_eq!(v.data, vec![41.0, 43.0, 45.0, 47.0]);
        assert!((v.spacing()[0] - 2.0).abs() < 1e-9);
        assert!(matches!(
            read_frame(&p, 3),
            Err(NiftiError::FrameOutOfRange { .. })
        ));
    }

    #[test]
    fn a_scanner_qform_beside_an_mni_sform_stays_itself() {
        // Issue #31: the qform 12 mm off the sform, codes 1 and 4.
        let p = tmp("qs.nii");
        let v = Volume::filled(Dims([4, 4, 4]), Affine::from_spacing([2.0; 3]), 1.0f32);
        let mut q = v.affine;
        q.0[0][3] += 12.0;
        let forms = Forms { qform: 1, sform: 4, kept: Some((q, v.affine)) };
        write_volume_in(&p, &v, forms).unwrap();
        let h = read_header(&p).unwrap();
        assert_eq!((h.qform_code, h.sform_code), (1, 4));
        assert!((h.affine.0[0][3] - v.affine.0[0][3]).abs() < 1e-4, "sform as it was");
        assert!((h.qform_affine.unwrap().0[0][3] - q.0[0][3]).abs() < 1e-4, "qform keeps its 12 mm");
        // Read back, its forms carry the qform on.
        let again = Forms::of(&p).unwrap();
        assert!((again.kept.unwrap().0.0[0][3] - q.0[0][3]).abs() < 1e-4);
        // Distinct scales too (the retest): a 1.8 × 2.0 × 2.2 mm qform
        // beside the 2 mm sform keeps its scales.
        let mut scaled = q;
        for (c, k) in [1.8 / 2.0, 1.0, 2.2 / 2.0].iter().enumerate() {
            for row in scaled.0.iter_mut().take(3) {
                row[c] *= k;
            }
        }
        write_volume_in(&p, &v, Forms { qform: 1, sform: 4, kept: Some((scaled, v.affine)) }).unwrap();
        let h = read_header(&p).unwrap();
        let back = h.qform_affine.unwrap();
        for r in 0..3 {
            for c in 0..4 {
                assert!((back.0[r][c] - scaled.0[r][c]).abs() < 1e-4, "qform [{r}][{c}]");
                assert!((h.affine.0[r][c] - v.affine.0[r][c]).abs() < 1e-4, "sform [{r}][{c}]");
            }
        }
        // Another grid: the qform takes the new affine, not the old one.
        let mut moved = v.clone();
        moved.affine.0[1][3] += 5.0;
        write_volume_in(&p, &moved, forms).unwrap();
        let h = read_header(&p).unwrap();
        assert!((h.qform_affine.unwrap().0[1][3] - moved.affine.0[1][3]).abs() < 1e-4);
        std::fs::remove_file(&p).ok();
    }
}
