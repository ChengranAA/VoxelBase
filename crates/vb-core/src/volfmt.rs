//! Volume formats beyond NIfTI and MGH (formats.md §2, F13): NRRD
//! (`.nrrd`, `.nhdr`), MetaImage (`.mha`, `.mhd`), Analyze 7.5 and
//! two-file NIfTI (`.hdr` / `.img`), AFNI (`+orig.HEAD` / `.BRIK[.gz]`) and
//! MRtrix (`.mif`, `.mif.gz`). Each reader turns its header into one
//! [`Layout`] (where the voxels are, their type, the grid in scanner RAS);
//! the voxels themselves are read by one shared path.
//!
//! Formats in LPS (NRRD in LPS, MetaImage, AFNI's DICOM order) are turned
//! into RAS by negating the first two rows of the affine.

// Matrices read clearest with indices (as in `affine.rs`).
#![allow(clippy::needless_range_loop, clippy::manual_memcpy)]

use std::io::{self, BufRead, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::{Affine, Dims, Volume};

/// The formats this module reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Nrrd,
    MetaImage,
    Analyze,
    Afni,
    Mrtrix,
}

impl Format {
    /// Display name (08 FILE page).
    pub fn name(self) -> &'static str {
        match self {
            Format::Nrrd => "NRRD",
            Format::MetaImage => "METAIMAGE",
            Format::Analyze => "ANALYZE",
            Format::Afni => "AFNI",
            Format::Mrtrix => "MRTRIX",
        }
    }
}

/// The format of `path`, by name. AFNI datasets are named by their
/// `.HEAD` (the `.BRIK` belongs to it).
pub fn detect(path: &Path) -> Option<Format> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if name.ends_with(".nrrd") || name.ends_with(".nhdr") {
        Some(Format::Nrrd)
    } else if name.ends_with(".mha") || name.ends_with(".mhd") {
        Some(Format::MetaImage)
    } else if name.ends_with(".hdr") || name.ends_with(".hdr.gz") {
        Some(Format::Analyze)
    } else if name.ends_with(".head")
        && (name.contains("+orig") || name.contains("+tlrc") || name.contains("+acpc"))
    {
        Some(Format::Afni)
    } else if name.ends_with(".mif") || name.ends_with(".mif.gz") {
        Some(Format::Mrtrix)
    } else {
        None
    }
}

/// Voxel type on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Type {
    U8,
    I8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Type {
    fn size(self) -> usize {
        match self {
            Type::U8 | Type::I8 => 1,
            Type::I16 | Type::U16 => 2,
            Type::I32 | Type::U32 | Type::F32 => 4,
            Type::F64 => 8,
        }
    }

    fn value(self, b: &[u8], big: bool) -> f32 {
        macro_rules! num {
            ($t:ty) => {{
                let a = b.try_into().unwrap();
                (if big {
                    <$t>::from_be_bytes(a)
                } else {
                    <$t>::from_le_bytes(a)
                }) as f32
            }};
        }
        match self {
            Type::U8 => b[0] as f32,
            Type::I8 => b[0] as i8 as f32,
            Type::I16 => num!(i16),
            Type::U16 => num!(u16),
            Type::I32 => num!(i32),
            Type::U32 => num!(u32),
            Type::F32 => num!(f32),
            Type::F64 => num!(f64),
        }
    }
}

/// Where and how the voxels are stored.
#[derive(Debug, Clone)]
struct Layout {
    data: PathBuf,
    offset: u64,
    /// Bytes to skip inside the decompressed stream (a `.mif.gz` is one
    /// gzip stream of header and data; `offset` then counts from its start).
    inner: u64,
    gzip: bool,
    zlib: bool,
    ty: Type,
    big: bool,
    dims: Dims,
    frames: usize,
    affine: Affine,
    /// Per frame (AFNI) or one for all: value = raw × scale + inter.
    scale: Vec<f32>,
    inter: f32,
    /// Spatial axis order in the file (fastest first) and direction
    /// (MRtrix layouts; identity otherwise).
    order: [usize; 3],
    flip: [bool; 3],
    labels: Vec<String>,
    stats: Vec<crate::nifti::StatIntent>,
}

/// What a header says, without reading voxels.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub format: Format,
    pub dims: Dims,
    pub frames: usize,
    pub affine: Affine,
    /// AFNI sub-brick labels (`Coef`, `Tstat`…).
    pub labels: Vec<String>,
    /// AFNI sub-brick statistics (BRICK_STATAUX), one per frame; empty
    /// when the file says nothing.
    pub stats: Vec<crate::nifti::StatIntent>,
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Negate x and y: LPS ↔ RAS.
fn lps_to_ras(mut a: Affine) -> Affine {
    for r in 0..2 {
        for c in 0..4 {
            a.0[r][c] = -a.0[r][c];
        }
    }
    a
}

pub(crate) fn numbers(s: &str) -> Vec<f64> {
    s.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')'))
        .filter(|t| !t.is_empty())
        .filter_map(|t| t.parse::<f64>().ok())
        .collect()
}

fn layout(path: &Path) -> io::Result<(Format, Layout)> {
    let f = detect(path).ok_or_else(|| bad("unknown volume format"))?;
    let l = match f {
        Format::Nrrd => nrrd(path)?,
        Format::MetaImage => metaimage(path)?,
        Format::Analyze => analyze(path)?,
        Format::Afni => afni(path)?,
        Format::Mrtrix => mrtrix(path)?,
    };
    if l.dims.0.contains(&0) || l.frames == 0 {
        return Err(bad("empty volume"));
    }
    Ok((f, l))
}

/// Read the header of a supported file.
pub fn read_header(path: impl AsRef<Path>) -> io::Result<Header> {
    let (format, l) = layout(path.as_ref())?;
    Ok(Header {
        format,
        dims: l.dims,
        frames: l.frames,
        affine: l.affine,
        labels: l.labels,
        stats: l.stats,
    })
}

/// Read frame `k` (zero-based) as a volume in scanner RAS.
pub fn read_frame(path: impl AsRef<Path>, k: usize) -> io::Result<Volume<f32>> {
    let (_, l) = layout(path.as_ref())?;
    if k >= l.frames {
        return Err(bad("frame index out of range"));
    }
    let n = l.dims.len();
    let bytes = n * l.ty.size();
    let mut file = std::fs::File::open(&l.data)?;
    let mut raw = vec![0u8; bytes];
    let start = l.offset + (k * bytes) as u64;
    if l.gzip || l.zlib {
        file.seek(SeekFrom::Start(l.offset))?;
        let mut r: Box<dyn Read> = if l.gzip {
            Box::new(flate2::read::MultiGzDecoder::new(io::BufReader::new(file)))
        } else {
            Box::new(flate2::read::ZlibDecoder::new(io::BufReader::new(file)))
        };
        io::copy(
            &mut (&mut r).take(l.inner + (k * bytes) as u64),
            &mut io::sink(),
        )?;
        r.read_exact(&mut raw)?;
    } else {
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut raw)?;
    }
    let scale = l.scale.get(k).or(l.scale.first()).copied().unwrap_or(1.0);
    let scale = if scale == 0.0 { 1.0 } else { scale };
    let values: Vec<f32> = raw
        .chunks_exact(l.ty.size())
        .map(|b| l.ty.value(b, l.big) * scale + l.inter)
        .collect();
    // Reorder into x-fastest voxels when the file stores another order.
    let d = l.dims.0.map(|x| x as usize);
    if l.order == [0, 1, 2] && l.flip == [false; 3] {
        return Ok(Volume {
            dims: l.dims,
            affine: l.affine,
            data: values,
        });
    }
    let mut stride = [0usize; 3];
    let mut s = 1;
    for &axis in &l.order {
        stride[axis] = s;
        s *= d[axis];
    }
    let mut data = vec![0f32; n];
    for z in 0..d[2] {
        for y in 0..d[1] {
            for x in 0..d[0] {
                let v = [x, y, z];
                let at: usize = (0..3)
                    .map(|a| stride[a] * if l.flip[a] { d[a] - 1 - v[a] } else { v[a] })
                    .sum();
                data[x + d[0] * (y + d[1] * z)] = values[at];
            }
        }
    }
    Ok(Volume {
        dims: l.dims,
        affine: l.affine,
        data,
    })
}

/// Lines of a text header up to a blank line (NRRD) or `END` (MRtrix), and
/// the byte offset right after it.
fn text_header(path: &Path, end: impl Fn(&str) -> bool) -> io::Result<(Vec<String>, u64)> {
    let mut r = io::BufReader::new(std::fs::File::open(path)?);
    let mut lines = Vec::new();
    let mut offset = 0u64;
    loop {
        let mut buf = Vec::new();
        let n = r.read_until(b'\n', &mut buf)?;
        if n == 0 {
            break;
        }
        offset += n as u64;
        let line = String::from_utf8_lossy(&buf).trim_end().to_string();
        if end(&line) {
            break;
        }
        lines.push(line);
        if lines.len() > 10_000 {
            return Err(bad("header too long"));
        }
    }
    Ok((lines, offset))
}

fn nrrd_type(t: &str) -> Option<Type> {
    Some(match t {
        "uchar" | "unsigned char" | "uint8" | "uint8_t" => Type::U8,
        "signed char" | "int8" | "int8_t" => Type::I8,
        "short" | "short int" | "signed short" | "int16" | "int16_t" => Type::I16,
        "ushort" | "unsigned short" | "uint16" | "uint16_t" => Type::U16,
        "int" | "signed int" | "int32" | "int32_t" => Type::I32,
        "uint" | "unsigned int" | "uint32" | "uint32_t" => Type::U32,
        "float" => Type::F32,
        "double" => Type::F64,
        _ => return None,
    })
}

fn nrrd(path: &Path) -> io::Result<Layout> {
    let (lines, offset) = text_header(path, |l| l.is_empty())?;
    if !lines.first().is_some_and(|l| l.starts_with("NRRD")) {
        return Err(bad("not a NRRD file"));
    }
    let get = |k: &str| {
        lines.iter().find_map(|l| {
            let (key, v) = l.split_once(':')?;
            (key.trim().eq_ignore_ascii_case(k))
                .then(|| v.trim_start_matches('=').trim().to_string())
        })
    };
    let ty = get("type")
        .and_then(|t| nrrd_type(&t))
        .ok_or_else(|| bad("unsupported NRRD type"))?;
    let sizes: Vec<usize> = get("sizes")
        .map(|s| numbers(&s).into_iter().map(|v| v as usize).collect())
        .ok_or_else(|| bad("NRRD without sizes"))?;
    // Spatial axes: those with a direction; a "none" axis must be last.
    let directions = get("space directions").unwrap_or_default();
    let mut dirs: Vec<Option<[f64; 3]>> = Vec::new();
    for part in directions.split_whitespace() {
        if part == "none" {
            dirs.push(None);
        } else {
            let v = numbers(part);
            dirs.push((v.len() == 3).then(|| [v[0], v[1], v[2]]));
        }
    }
    if dirs.is_empty() {
        let sp = get("spacings").map(|s| numbers(&s)).unwrap_or_default();
        for a in 0..sizes.len().min(3) {
            let mut v = [0.0; 3];
            v[a] = sp.get(a).copied().filter(|x| x.is_finite()).unwrap_or(1.0);
            dirs.push(Some(v));
        }
    }
    if dirs.iter().take(3).any(Option::is_none) || sizes.len() < 3 {
        return Err(bad("NRRD: only spatial axes first are supported"));
    }
    let frames = sizes.iter().skip(3).product::<usize>().max(1);
    let origin = get("space origin").map(|s| numbers(&s)).unwrap_or_default();
    let mut a = Affine::IDENTITY;
    for (c, d) in dirs.iter().take(3).enumerate() {
        let d = d.unwrap();
        for r in 0..3 {
            a.0[r][c] = d[r];
        }
    }
    for r in 0..3 {
        a.0[r][3] = origin.get(r).copied().unwrap_or(0.0);
    }
    let space = get("space").unwrap_or_default().to_ascii_lowercase();
    if space.starts_with("left") || space == "lps" || space.starts_with("scanner") {
        a = lps_to_ras(a);
    }
    let encoding = get("encoding").unwrap_or_else(|| "raw".into());
    let (data, offset) = match get("data file").or_else(|| get("datafile")) {
        Some(f) if !f.starts_with("LIST") => (
            path.parent().unwrap_or(Path::new(".")).join(f),
            get("byte skip").and_then(|v| v.parse().ok()).unwrap_or(0),
        ),
        Some(_) => return Err(bad("NRRD data file lists are not supported")),
        None => (path.to_path_buf(), offset),
    };
    Ok(Layout {
        data,
        offset,
        inner: 0,
        gzip: matches!(encoding.as_str(), "gzip" | "gz"),
        zlib: false,
        ty,
        big: get("endian").as_deref() == Some("big"),
        dims: Dims([sizes[0] as u32, sizes[1] as u32, sizes[2] as u32]),
        frames,
        affine: a,
        scale: vec![1.0],
        inter: 0.0,
        order: [0, 1, 2],
        flip: [false; 3],
        labels: Vec::new(),
        stats: Vec::new(),
    })
}

fn metaimage(path: &Path) -> io::Result<Layout> {
    let (lines, offset) = text_header(path, |l| {
        l.trim_start()
            .to_ascii_lowercase()
            .starts_with("elementdatafile")
    })?;
    // The data file line itself ended the header: read it again.
    let text = std::fs::read(path)?;
    let head = String::from_utf8_lossy(&text[..(offset as usize).min(text.len())]).to_string();
    let get = |k: &str| {
        head.lines().find_map(|l| {
            let (key, v) = l.split_once('=')?;
            key.trim()
                .eq_ignore_ascii_case(k)
                .then(|| v.trim().to_string())
        })
    };
    let _ = lines;
    let n: Vec<usize> = get("DimSize")
        .map(|s| numbers(&s).into_iter().map(|v| v as usize).collect())
        .ok_or_else(|| bad("MetaImage without DimSize"))?;
    if n.len() < 3 {
        return Err(bad("MetaImage: 2D images are not volumes"));
    }
    let ty = match get("ElementType").as_deref() {
        Some("MET_UCHAR") => Type::U8,
        Some("MET_CHAR") => Type::I8,
        Some("MET_SHORT") => Type::I16,
        Some("MET_USHORT") => Type::U16,
        Some("MET_INT") => Type::I32,
        Some("MET_UINT") => Type::U32,
        Some("MET_FLOAT") => Type::F32,
        Some("MET_DOUBLE") => Type::F64,
        _ => return Err(bad("unsupported MetaImage element type")),
    };
    if get("ElementNumberOfChannels").is_some_and(|c| c.trim() != "1") {
        return Err(bad("MetaImage with several channels"));
    }
    let spacing = get("ElementSpacing")
        .or_else(|| get("ElementSize"))
        .map(|s| numbers(&s))
        .unwrap_or_else(|| vec![1.0; 3]);
    let origin = get("Offset")
        .or_else(|| get("Origin"))
        .or_else(|| get("Position"))
        .map(|s| numbers(&s))
        .unwrap_or_else(|| vec![0.0; 3]);
    let tm = get("TransformMatrix")
        .or_else(|| get("Rotation"))
        .or_else(|| get("Orientation"))
        .map(|s| numbers(&s))
        .filter(|v| v.len() >= 9)
        .unwrap_or_else(|| vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    let mut a = Affine::IDENTITY;
    for c in 0..3 {
        // Row c of the matrix is the direction of axis c (ITK MetaIO).
        for r in 0..3 {
            a.0[r][c] = tm[c * 3 + r] * spacing.get(c).copied().unwrap_or(1.0);
        }
    }
    for r in 0..3 {
        a.0[r][3] = origin.get(r).copied().unwrap_or(0.0);
    }
    let file = get("ElementDataFile").unwrap_or_else(|| "LOCAL".into());
    let (data, offset) = if file == "LOCAL" {
        (path.to_path_buf(), offset)
    } else {
        (path.parent().unwrap_or(Path::new(".")).join(file), 0)
    };
    let msb = get("ElementByteOrderMSB")
        .or_else(|| get("BinaryDataByteOrderMSB"))
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    Ok(Layout {
        data,
        offset,
        inner: 0,
        gzip: false,
        zlib: get("CompressedData").is_some_and(|v| v.eq_ignore_ascii_case("true")),
        ty,
        big: msb,
        dims: Dims([n[0] as u32, n[1] as u32, n[2] as u32]),
        frames: n.iter().skip(3).product::<usize>().max(1),
        affine: lps_to_ras(a),
        scale: vec![1.0],
        inter: 0.0,
        order: [0, 1, 2],
        flip: [false; 3],
        labels: Vec::new(),
        stats: Vec::new(),
    })
}

fn analyze(path: &Path) -> io::Result<Layout> {
    let name = path.to_string_lossy().to_string();
    let gz = name.to_ascii_lowercase().ends_with(".gz");
    let mut h = vec![0u8; 348];
    let file = std::fs::File::open(path)?;
    if gz {
        flate2::read::MultiGzDecoder::new(file).read_exact(&mut h)?;
    } else {
        io::BufReader::new(file).read_exact(&mut h)?;
    }
    let big = match (
        i32::from_le_bytes(h[0..4].try_into().unwrap()),
        i32::from_be_bytes(h[0..4].try_into().unwrap()),
    ) {
        (348, _) => false,
        (_, 348) => true,
        _ => return Err(bad("not an Analyze / NIfTI header")),
    };
    let i16_at = |o: usize| {
        let b = [h[o], h[o + 1]];
        if big {
            i16::from_be_bytes(b)
        } else {
            i16::from_le_bytes(b)
        }
    };
    let f32_at = |o: usize| {
        let b = h[o..o + 4].try_into().unwrap();
        if big {
            f32::from_be_bytes(b)
        } else {
            f32::from_le_bytes(b)
        }
    };
    let dim: Vec<i64> = (0..8).map(|i| i16_at(40 + 2 * i) as i64).collect();
    let ty = match i16_at(70) {
        2 => Type::U8,
        4 => Type::I16,
        8 => Type::I32,
        16 => Type::F32,
        64 => Type::F64,
        256 => Type::I8,
        512 => Type::U16,
        768 => Type::U32,
        t => return Err(bad(format!("unsupported Analyze data type {t}"))),
    };
    let pix: Vec<f64> = (0..8).map(|i| f32_at(76 + 4 * i) as f64).collect();
    let sp = [pix[1], pix[2], pix[3]].map(|v| if v.abs() > 0.0 { v.abs() } else { 1.0 });
    let nifti = &h[344..347] == b"ni1";
    let dims = Dims([
        dim[1].max(1) as u32,
        dim[2].max(1) as u32,
        dim[3].max(1) as u32,
    ]);
    let frames = (4..=dim[0].clamp(3, 7) as usize)
        .map(|i| dim[i].max(1) as usize)
        .product::<usize>()
        .max(1);
    let (mut scale, mut inter) = (1.0f32, 0.0f32);
    let affine = if nifti {
        let slope = f32_at(112);
        if slope != 0.0 && slope.is_finite() {
            scale = slope;
            inter = f32_at(116);
        }
        let (qcode, scode) = (i16_at(252), i16_at(254));
        if scode > 0 {
            let mut a = Affine::IDENTITY;
            for r in 0..3 {
                for c in 0..4 {
                    a.0[r][c] = f32_at(280 + 16 * r + 4 * c) as f64;
                }
            }
            a
        } else if qcode > 0 {
            let (b, c, d) = (f32_at(256) as f64, f32_at(260) as f64, f32_at(264) as f64);
            let a0 = (1.0 - (b * b + c * c + d * d)).max(0.0).sqrt();
            let qfac = if pix[0] < 0.0 { -1.0 } else { 1.0 };
            let r = [
                [
                    a0 * a0 + b * b - c * c - d * d,
                    2.0 * (b * c - a0 * d),
                    2.0 * (b * d + a0 * c),
                ],
                [
                    2.0 * (b * c + a0 * d),
                    a0 * a0 + c * c - b * b - d * d,
                    2.0 * (c * d - a0 * b),
                ],
                [
                    2.0 * (b * d - a0 * c),
                    2.0 * (c * d + a0 * b),
                    a0 * a0 + d * d - c * c - b * b,
                ],
            ];
            let s = [sp[0], sp[1], sp[2] * qfac];
            let mut a = Affine::IDENTITY;
            for i in 0..3 {
                for j in 0..3 {
                    a.0[i][j] = r[i][j] * s[j];
                }
                a.0[i][3] = f32_at(268 + 4 * i) as f64;
            }
            a
        } else {
            Affine::from_spacing(sp)
        }
    } else {
        // Analyze 7.5 has no orientation: radiological (LAS), the SPM
        // origin when set, else the centre of the grid.
        let origin = [i16_at(253), i16_at(255), i16_at(257)];
        let o = if origin.iter().all(|&v| v > 0)
            && origin.iter().zip(dims.0).all(|(&v, d)| (v as u32) <= d)
        {
            origin.map(|v| v as f64 - 1.0)
        } else {
            dims.0.map(|d| (d as f64 - 1.0) / 2.0)
        };
        Affine([
            [-sp[0], 0.0, 0.0, sp[0] * o[0]],
            [0.0, sp[1], 0.0, -sp[1] * o[1]],
            [0.0, 0.0, sp[2], -sp[2] * o[2]],
            [0.0, 0.0, 0.0, 1.0],
        ])
    };
    let stem = name.trim_end_matches(".gz");
    let stem = &stem[..stem.len() - 4];
    let data = [".img", ".img.gz", ".IMG"]
        .iter()
        .map(|e| PathBuf::from(format!("{stem}{e}")))
        .find(|p| p.is_file())
        .ok_or_else(|| bad("the .img file next to the .hdr is missing"))?;
    let offset = if nifti {
        f32_at(108).max(0.0) as u64
    } else {
        0
    };
    Ok(Layout {
        gzip: data.to_string_lossy().ends_with(".gz"),
        data,
        offset,
        inner: 0,
        zlib: false,
        ty,
        big,
        dims,
        frames,
        affine,
        scale: vec![scale],
        inter,
        order: [0, 1, 2],
        flip: [false; 3],
        labels: Vec::new(),
        stats: Vec::new(),
    })
}

/// AFNI attributes: name → values (numbers) or text.
fn afni_attrs(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for block in text.split("type").skip(1) {
        let Some(name) = block.lines().find_map(|l| {
            l.trim()
                .strip_prefix("name")
                .map(|v| v.trim_start_matches([' ', '=']).trim().to_string())
        }) else {
            continue;
        };
        let Some(count_at) = block.find("count") else {
            continue;
        };
        let after = &block[count_at..];
        let body = after.split_once('\n').map_or("", |(_, b)| b);
        out.push((name, body.to_string()));
    }
    out
}

/// AFNI's sub-brick labels (BRICK_LABS, `~` between them) and statistics
/// (BRICK_STATAUX: runs of brick, code, count, parameters), from a .HEAD
/// or from the AFNI extension of a NIfTI file.
pub fn afni_bricks(
    labs: Option<&str>,
    aux: &[f64],
    frames: usize,
) -> (Vec<String>, Vec<crate::nifti::StatIntent>) {
    let labels = labs
        .map(|s| {
            s.trim()
                .trim_start_matches(['\'', '"'])
                .trim_end_matches('"')
                .trim_end_matches('~')
                .split('~')
                .map(|l| l.trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    let mut stats = vec![crate::nifti::StatIntent::default(); frames];
    let mut i = 0;
    while i + 2 < aux.len() {
        let (k, code, n) = (aux[i] as usize, aux[i + 1] as i32, aux[i + 2].max(0.0) as usize);
        let mut params = [0.0; 3];
        for (j, p) in aux.iter().skip(i + 3).take(n.min(3)).enumerate() {
            params[j] = *p;
        }
        if let Some(s) = stats.get_mut(k) {
            *s = crate::nifti::StatIntent { code, params };
        }
        i += 3 + n;
    }
    (labels, stats)
}

fn afni(path: &Path) -> io::Result<Layout> {
    let text = std::fs::read_to_string(path)?;
    let attrs = afni_attrs(&text);
    let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let nums = |k: &str| get(k).map(numbers).unwrap_or_default();
    let d = nums("DATASET_DIMENSIONS");
    if d.len() < 3 {
        return Err(bad("AFNI header without DATASET_DIMENSIONS"));
    }
    let rank = nums("DATASET_RANK");
    let frames = rank.get(1).copied().unwrap_or(1.0).max(1.0) as usize;
    let types = nums("BRICK_TYPES");
    let ty = match types.first().copied().unwrap_or(1.0) as i64 {
        0 => Type::U8,
        1 => Type::I16,
        3 => Type::F32,
        t => return Err(bad(format!("unsupported AFNI brick type {t}"))),
    };
    if types.iter().any(|&t| t != types[0]) {
        return Err(bad("AFNI sub-bricks of different types"));
    }
    let big = get("BYTEORDER_STRING").is_some_and(|s| s.contains("MSB_FIRST"));
    let m = nums("IJK_TO_DICOM_REAL");
    let affine = if m.len() >= 12 {
        let mut a = Affine::IDENTITY;
        for r in 0..3 {
            for c in 0..4 {
                a.0[r][c] = m[4 * r + c];
            }
        }
        a
    } else {
        // ORIGIN, DELTA and ORIENT_SPECIFIC (0 R-L, 1 L-R, 2 P-A, 3 A-P,
        // 4 I-S, 5 S-I), all in DICOM (LPS) order.
        let origin = nums("ORIGIN");
        let delta = nums("DELTA");
        let orient = nums("ORIENT_SPECIFIC");
        if origin.len() < 3 || delta.len() < 3 || orient.len() < 3 {
            return Err(bad("AFNI header without geometry"));
        }
        let mut a = Affine::IDENTITY;
        for c in 0..3 {
            let code = orient[c] as usize;
            let axis = code / 2;
            for r in 0..3 {
                a.0[r][c] = 0.0;
            }
            a.0[axis][c] = delta[c];
            a.0[axis][3] = origin[c];
        }
        a
    };
    let facs = nums("BRICK_FLOAT_FACS");
    let (labels, stats) = afni_bricks(get("BRICK_LABS"), &nums("BRICK_STATAUX"), frames);
    let name = path.to_string_lossy().to_string();
    let stem = &name[..name.len() - 5];
    let data = [".BRIK", ".BRIK.gz", ".brik", ".brik.gz"]
        .iter()
        .map(|e| PathBuf::from(format!("{stem}{e}")))
        .find(|p| p.is_file())
        .ok_or_else(|| bad("the .BRIK next to the .HEAD is missing"))?;
    Ok(Layout {
        gzip: data.to_string_lossy().ends_with(".gz"),
        data,
        offset: 0,
        inner: 0,
        zlib: false,
        ty,
        big,
        dims: Dims([d[0] as u32, d[1] as u32, d[2] as u32]),
        frames,
        affine: lps_to_ras(affine),
        scale: if facs.is_empty() {
            vec![1.0]
        } else {
            facs.iter().map(|&f| f as f32).collect()
        },
        inter: 0.0,
        order: [0, 1, 2],
        flip: [false; 3],
        labels,
        stats,
    })
}

fn mrtrix(path: &Path) -> io::Result<Layout> {
    let gz = path.to_string_lossy().to_ascii_lowercase().ends_with(".gz");
    // A .mif.gz is a gzip stream of the whole file: read its header from
    // the stream.
    let (lines, _) = if gz {
        let mut text = Vec::new();
        flate2::read::MultiGzDecoder::new(std::fs::File::open(path)?)
            .take(1 << 20)
            .read_to_end(&mut text)?;
        let s = String::from_utf8_lossy(&text);
        let mut lines = Vec::new();
        for l in s.lines() {
            if l.trim() == "END" {
                break;
            }
            lines.push(l.to_string());
        }
        (lines, 0)
    } else {
        text_header(path, |l| l.trim() == "END")?
    };
    if !lines.first().is_some_and(|l| l.trim() == "mrtrix image") {
        return Err(bad("not an MRtrix image"));
    }
    let all = |k: &str| -> Vec<String> {
        lines
            .iter()
            .filter_map(|l| {
                let (key, v) = l.split_once(':')?;
                (key.trim() == k).then(|| v.trim().to_string())
            })
            .collect()
    };
    let one = |k: &str| all(k).into_iter().next();
    let dim: Vec<usize> = one("dim")
        .map(|s| numbers(&s).into_iter().map(|v| v as usize).collect())
        .ok_or_else(|| bad("MRtrix without dim"))?;
    if dim.len() < 3 {
        return Err(bad("MRtrix image with fewer than three axes"));
    }
    let vox = one("vox")
        .map(|s| numbers(&s))
        .unwrap_or_else(|| vec![1.0; 3]);
    let dt = one("datatype").unwrap_or_default();
    let big = dt.ends_with("BE");
    let ty = match dt.trim_end_matches("LE").trim_end_matches("BE") {
        "UInt8" => Type::U8,
        "Int8" => Type::I8,
        "Int16" => Type::I16,
        "UInt16" => Type::U16,
        "Int32" => Type::I32,
        "UInt32" => Type::U32,
        "Float32" => Type::F32,
        "Float64" => Type::F64,
        other => return Err(bad(format!("unsupported MRtrix datatype {other}"))),
    };
    let rows: Vec<Vec<f64>> = all("transform").iter().map(|s| numbers(s)).collect();
    let mut a = Affine::IDENTITY;
    for (r, row) in rows.iter().take(3).enumerate() {
        for c in 0..4.min(row.len()) {
            a.0[r][c] = row[c];
        }
    }
    for c in 0..3 {
        let s = vox.get(c).copied().filter(|v| v.is_finite()).unwrap_or(1.0);
        for r in 0..3 {
            a.0[r][c] *= s;
        }
    }
    // Layout `+0,+1,+2,+3`: rank (0 fastest) and direction of each axis.
    let lay: Vec<(bool, usize)> = one("layout")
        .unwrap_or_else(|| "+0,+1,+2,+3".into())
        .split(',')
        .filter_map(|t| {
            let t = t.trim();
            let flip = t.starts_with('-');
            t.trim_start_matches(['+', '-'])
                .parse()
                .ok()
                .map(|r| (flip, r))
        })
        .collect();
    let mut order = [0usize, 1, 2];
    let mut flip = [false; 3];
    if lay.len() >= 3 {
        if lay.iter().skip(3).any(|&(_, r)| r < 3) || lay.iter().take(3).any(|&(_, r)| r > 2) {
            return Err(bad(
                "MRtrix layouts with volumes inside the slice order are not supported",
            ));
        }
        let mut axes: Vec<usize> = (0..3).collect();
        axes.sort_by_key(|&a| lay[a].1);
        order = [axes[0], axes[1], axes[2]];
        flip = [lay[0].0, lay[1].0, lay[2].0];
    }
    let file = one("file").ok_or_else(|| bad("MRtrix without file"))?;
    let mut parts = file.split_whitespace();
    let name = parts.next().unwrap_or(".");
    let offset: u64 = parts.next().and_then(|o| o.parse().ok()).unwrap_or(0);
    let data = if name == "." {
        path.to_path_buf()
    } else {
        path.parent().unwrap_or(Path::new(".")).join(name)
    };
    let (inter, scale) = one("scaling")
        .map(|s| numbers(&s))
        .filter(|v| v.len() == 2)
        .map_or((0.0, 1.0), |v| (v[0] as f32, v[1] as f32));
    let whole = gz && name == ".";
    Ok(Layout {
        gzip: whole,
        data,
        offset: if whole { 0 } else { offset },
        inner: if whole { offset } else { 0 },
        zlib: false,
        ty,
        big,
        dims: Dims([dim[0] as u32, dim[1] as u32, dim[2] as u32]),
        frames: dim.iter().skip(3).product::<usize>().max(1),
        affine: a,
        scale: vec![scale],
        inter,
        order,
        flip,
        labels: Vec::new(),
        stats: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vb-volfmt-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 3×2×2 int16 values 0..12, x fastest.
    fn ramp() -> Vec<u8> {
        (0..12i16).flat_map(|v| v.to_le_bytes()).collect()
    }

    fn check(v: &Volume<f32>) {
        assert_eq!(v.dims, Dims([3, 2, 2]));
        assert_eq!(v.data, (0..12).map(|x| x as f32).collect::<Vec<_>>());
    }

    #[test]
    fn nrrd_attached_and_gzip_in_lps() {
        let d = tmp("nrrd");
        let mut f = b"NRRD0004\ntype: short\ndimension: 3\nspace: left-posterior-superior\nsizes: 3 2 2\nspace directions: (2,0,0) (0,2,0) (0,0,3)\nkinds: domain domain domain\nendian: little\nencoding: raw\nspace origin: (10,20,30)\n\n".to_vec();
        f.extend(ramp());
        let p = d.join("a.nrrd");
        std::fs::write(&p, f).unwrap();
        let v = read_frame(&p, 0).unwrap();
        check(&v);
        // LPS (10, 20, 30) is RAS (−10, −20, 30); x and y flip.
        assert_eq!(v.affine.0[0], [-2.0, 0.0, 0.0, -10.0]);
        assert_eq!(v.affine.0[1], [0.0, -2.0, 0.0, -20.0]);
        assert_eq!(v.affine.0[2], [0.0, 0.0, 3.0, 30.0]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &ramp()).unwrap();
        let mut f = b"NRRD0004\ntype: int16\ndimension: 3\nspace: RAS\nsizes: 3 2 2\nspace directions: (1,0,0) (0,1,0) (0,0,1)\nencoding: gzip\n\n".to_vec();
        f.extend(gz.finish().unwrap());
        let p = d.join("b.nrrd");
        std::fs::write(&p, f).unwrap();
        check(&read_frame(&p, 0).unwrap());
        assert_eq!(read_header(&p).unwrap().affine, Affine::IDENTITY);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn metaimage_detached() {
        let d = tmp("mhd");
        std::fs::write(d.join("a.raw"), ramp()).unwrap();
        let p = d.join("a.mhd");
        std::fs::write(&p, "ObjectType = Image\nNDims = 3\nDimSize = 3 2 2\nElementType = MET_SHORT\nElementSpacing = 1 1 2\nOffset = 1 2 3\nTransformMatrix = 1 0 0 0 1 0 0 0 1\nElementDataFile = a.raw\n").unwrap();
        let v = read_frame(&p, 0).unwrap();
        check(&v);
        assert_eq!(v.affine.0[0], [-1.0, 0.0, 0.0, -1.0]);
        assert_eq!(v.affine.0[2], [0.0, 0.0, 2.0, 3.0]);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn analyze_pair_and_nifti_pair() {
        let d = tmp("hdr");
        let mut h = vec![0u8; 348];
        h[0..4].copy_from_slice(&348i32.to_le_bytes());
        for (i, v) in [3i16, 3, 2, 2, 1, 1, 1, 1].iter().enumerate() {
            h[40 + 2 * i..42 + 2 * i].copy_from_slice(&v.to_le_bytes());
        }
        h[70..72].copy_from_slice(&4i16.to_le_bytes());
        for (i, v) in [1f32, 2.0, 2.0, 2.0].iter().enumerate() {
            h[76 + 4 * i..80 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        std::fs::write(d.join("a.hdr"), &h).unwrap();
        std::fs::write(d.join("a.img"), ramp()).unwrap();
        let v = read_frame(d.join("a.hdr"), 0).unwrap();
        check(&v);
        // Radiological: x runs right to left.
        assert!(v.affine.0[0][0] < 0.0);
        // NIfTI pair with an sform.
        h[344..348].copy_from_slice(b"ni1\0");
        h[254..256].copy_from_slice(&1i16.to_le_bytes());
        let srow = [
            [2f32, 0.0, 0.0, -5.0],
            [0.0, 2.0, 0.0, -6.0],
            [0.0, 0.0, 2.0, -7.0],
        ];
        for (r, row) in srow.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                h[280 + 16 * r + 4 * c..284 + 16 * r + 4 * c].copy_from_slice(&v.to_le_bytes());
            }
        }
        std::fs::write(d.join("b.hdr"), &h).unwrap();
        std::fs::write(d.join("b.img"), ramp()).unwrap();
        let v = read_frame(d.join("b.hdr"), 0).unwrap();
        check(&v);
        assert_eq!(v.affine.0[1], [0.0, 2.0, 0.0, -6.0]);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn afni_head_and_brik_with_two_sub_bricks() {
        let d = tmp("afni");
        let head = "\ntype = integer-attribute\nname = DATASET_DIMENSIONS\ncount = 5\n 3 2 2 0 0\n\ntype = integer-attribute\nname = DATASET_RANK\ncount = 8\n 3 2 0 0 0 0 0 0\n\ntype = integer-attribute\nname = BRICK_TYPES\ncount = 2\n 1 1\n\ntype = float-attribute\nname = BRICK_FLOAT_FACS\ncount = 2\n 0 0.5\n\ntype = string-attribute\nname = BRICK_LABS\ncount = 12\n'Coef~Tstat~\n\ntype = string-attribute\nname = BYTEORDER_STRING\ncount = 10\n'LSB_FIRST~\n\ntype = float-attribute\nname = IJK_TO_DICOM_REAL\ncount = 12\n 1 0 0 -10 0 1 0 -20 0 0 1 30\n";
        std::fs::write(d.join("stats+orig.HEAD"), head).unwrap();
        let mut brik = ramp();
        brik.extend(ramp());
        std::fs::write(d.join("stats+orig.BRIK"), brik).unwrap();
        let p = d.join("stats+orig.HEAD");
        let h = read_header(&p).unwrap();
        assert_eq!(h.frames, 2);
        assert_eq!(h.labels, ["Coef", "Tstat"]);
        // DICOM (LPS) −10, −20 → RAS 10, 20.
        assert_eq!(h.affine.0[0][3], 10.0);
        assert_eq!(h.affine.0[1][3], 20.0);
        check(&read_frame(&p, 0).unwrap());
        let t = read_frame(&p, 1).unwrap();
        assert_eq!(t.data[2], 1.0);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn mrtrix_with_a_flipped_layout() {
        let d = tmp("mif");
        // Stored with x reversed: file order x = 2, 1, 0.
        let mut header = String::from(
            "mrtrix image\ndim: 3,2,2\nvox: 1,1,1\nlayout: -0,+1,+2\ndatatype: Int16LE\ntransform: 1,0,0,0\ntransform: 0,1,0,0\ntransform: 0,0,1,0\nfile: . ",
        );
        let base = header.len() + 8;
        header.push_str(&format!("{base}\nEND\n"));
        let mut bytes = header.into_bytes();
        bytes.resize(base, b' ');
        for z in 0..2 {
            for y in 0..2 {
                for x in (0..3).rev() {
                    bytes.extend(((x + 3 * (y + 2 * z)) as i16).to_le_bytes());
                }
            }
        }
        let p = d.join("a.mif");
        std::fs::write(&p, &bytes).unwrap();
        check(&read_frame(&p, 0).unwrap());
        // .mif.gz is one gzip stream of the whole file: the data offset
        // counts from the start of the decompressed stream.
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &bytes).unwrap();
        let pz = d.join("a.mif.gz");
        std::fs::write(&pz, gz.finish().unwrap()).unwrap();
        check(&read_frame(&pz, 0).unwrap());
        std::fs::remove_dir_all(&d).ok();
    }
}
