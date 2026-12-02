//! FreeSurfer MGH/MGZ volumes with scanner RAS and tkReg RAS geometry.

use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read},
    path::Path,
};

use flate2::bufread::MultiGzDecoder;

use crate::{Affine, Dims, Volume};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DataType {
    U8,
    I16,
    I32,
    F32,
}

impl DataType {
    fn bytes(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::I16 => 2,
            Self::I32 | Self::F32 => 4,
        }
    }

    fn decode(self, value: &[u8]) -> f32 {
        match self {
            Self::U8 => f32::from(value[0]),
            Self::I16 => f32::from(i16::from_be_bytes(value.try_into().unwrap())),
            Self::I32 => i32::from_be_bytes(value.try_into().unwrap()) as f32,
            Self::F32 => f32::from_be_bytes(value.try_into().unwrap()),
        }
    }
}

/// FreeSurfer volume geometry shared by MGH headers and surface footers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub dims: Dims,
    pub vox_to_scanner: Affine,
    pub vox_to_tkr: Affine,
}

impl Geometry {
    /// Build geometry from voxel spacing, the scanner RAS direction vector
    /// of each voxel axis, and the scanner RAS center of the image.
    pub fn from_ras(
        dims: Dims,
        spacing: [f64; 3],
        directions: [[f64; 3]; 3],
        center: [f64; 3],
    ) -> io::Result<Self> {
        if dims.0.contains(&0) || spacing.iter().any(|&v| !v.is_finite() || v <= 0.0) {
            return Err(invalid(
                "invalid FreeSurfer volume dimensions or voxel spacing",
            ));
        }
        let half = dims.0.map(|v| f64::from(v) / 2.0);
        let [sx, sy, sz] = spacing;
        let [hx, hy, hz] = std::array::from_fn(|i| half[i] * spacing[i]);
        let vox_to_tkr = Affine([
            [-sx, 0.0, 0.0, hx],
            [0.0, 0.0, sz, -hz],
            [0.0, -sy, 0.0, hy],
            [0.0, 0.0, 0.0, 1.0],
        ]);
        let mut vox_to_scanner = Affine::IDENTITY;
        for (row, values) in vox_to_scanner.0[..3].iter_mut().enumerate() {
            for (column, spacing) in spacing.into_iter().enumerate() {
                values[column] = directions[column][row] * spacing;
            }
            let displacement = (0..3).map(|i| values[i] * half[i]).sum::<f64>();
            values[3] = center[row] - displacement;
        }
        if vox_to_scanner
            .0
            .iter()
            .chain(&vox_to_tkr.0)
            .flatten()
            .any(|v| !v.is_finite())
            || vox_to_scanner.inverse().is_none()
            || vox_to_tkr.inverse().is_none()
        {
            return Err(invalid("invalid FreeSurfer RAS transform"));
        }
        Ok(Self {
            dims,
            vox_to_scanner,
            vox_to_tkr,
        })
    }

    /// Convert surface tkReg RAS into scanner RAS using the reconstruction
    /// reference geometry.
    pub fn tkr_to_scanner(&self) -> Option<Affine> {
        Some(self.vox_to_scanner.compose(self.vox_to_tkr.inverse()?))
    }
}

/// A FreeSurfer MGH/MGZ header with valid RAS information.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Header {
    pub geometry: Geometry,
    pub frames: u32,
    datatype: DataType,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn open(path: &Path) -> io::Result<Box<dyn Read>> {
    let mut file = BufReader::new(File::open(path)?);
    if file.fill_buf()?.starts_with(&[0x1f, 0x8b]) {
        Ok(Box::new(BufReader::new(MultiGzDecoder::new(file))))
    } else {
        Ok(Box::new(file))
    }
}

fn parse_header(reader: &mut dyn Read) -> io::Result<Header> {
    let mut buf = [0; 284];
    reader.read_exact(&mut buf)?;
    let bytes = |offset: usize| buf[offset..offset + 4].try_into().unwrap();
    let signed = |offset| i32::from_be_bytes(bytes(offset));
    let float = |offset| f64::from(f32::from_be_bytes(bytes(offset)));
    if signed(0) != 1 {
        return Err(invalid("unsupported MGH version"));
    }
    let [x, y, z, frames] = [4, 8, 12, 16].map(signed);
    if [x, y, z, frames].into_iter().any(|v| v <= 0) {
        return Err(invalid("invalid MGH image dimensions"));
    }
    let dims = Dims([x as u32, y as u32, z as u32]);
    let datatype = match signed(20) {
        0 => DataType::U8,
        1 => DataType::I32,
        3 => DataType::F32,
        4 => DataType::I16,
        code => return Err(invalid(format!("unsupported MGH voxel type {code}"))),
    };
    if i16::from_be_bytes([buf[28], buf[29]]) <= 0 {
        return Err(invalid("MGH header has no valid scanner RAS geometry"));
    }
    let geometry = Geometry::from_ras(
        dims,
        [30, 34, 38].map(float),
        std::array::from_fn(|column| std::array::from_fn(|row| float(42 + 4 * (column * 3 + row)))),
        [78, 82, 86].map(float),
    )?;
    Ok(Header {
        geometry,
        frames: frames as u32,
        datatype,
    })
}

/// A per-vertex MGH/MGZ (`lh.sig.mgh` from mri_glmfit, mris_preproc):
/// dimensions N×1×1, any number of frames, geometry not needed. Returns
/// the vertex count and each frame's values; None when the file is a
/// volume (more than one voxel across the 2nd or 3rd axis).
pub fn read_vertex_values(path: impl AsRef<Path>) -> io::Result<Option<(usize, Vec<Vec<f32>>)>> {
    let mut reader = open(path.as_ref())?;
    let mut buf = [0; 284];
    reader.read_exact(&mut buf)?;
    let signed = |offset: usize| i32::from_be_bytes(buf[offset..offset + 4].try_into().unwrap());
    if signed(0) != 1 {
        return Err(invalid("unsupported MGH version"));
    }
    let [x, y, z, frames] = [4, 8, 12, 16].map(signed);
    if [x, y, z, frames].into_iter().any(|v| v <= 0) {
        return Err(invalid("invalid MGH image dimensions"));
    }
    // mris_preproc may store N as x·y·z with y or z > 1 when N is large
    // (the "nvox" trick); a per-vertex file has one of those as its count
    // only when the other two are 1.
    if y != 1 || z != 1 {
        return Ok(None);
    }
    let datatype = match signed(20) {
        0 => DataType::U8,
        1 => DataType::I32,
        3 => DataType::F32,
        4 => DataType::I16,
        code => return Err(invalid(format!("unsupported MGH voxel type {code}"))),
    };
    let n = x as usize;
    let width = datatype.bytes();
    let mut out = Vec::with_capacity(frames as usize);
    let mut raw = vec![0u8; n * width];
    for _ in 0..frames {
        reader.read_exact(&mut raw)?;
        out.push(raw.chunks_exact(width).map(|b| datatype.decode(b)).collect());
    }
    Ok(Some((n, out)))
}

/// Whether an MGH/MGZ holds values per vertex (N×1×1) rather than a
/// volume; reads only the header.
pub fn is_per_vertex(path: impl AsRef<Path>) -> bool {
    let Ok(mut reader) = open(path.as_ref()) else {
        return false;
    };
    let mut buf = [0; 20];
    if reader.read_exact(&mut buf).is_err() {
        return false;
    }
    let signed = |offset: usize| i32::from_be_bytes(buf[offset..offset + 4].try_into().unwrap());
    signed(0) == 1 && signed(4) > 1 && signed(8) == 1 && signed(12) == 1
}

pub fn read_header(path: impl AsRef<Path>) -> io::Result<Header> {
    parse_header(&mut *open(path.as_ref())?)
}

/// Read one zero-based, x-fastest frame without loading the other frames.
/// MGH stores unscaled voxel values. MGZ is the gzip-compressed representation.
pub fn read_frame(path: impl AsRef<Path>, frame: u32) -> io::Result<Volume<f32>> {
    let mut reader = open(path.as_ref())?;
    let header = parse_header(&mut *reader)?;
    if frame >= header.frames {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "MGH frame index out of range",
        ));
    }
    let width = header.datatype.bytes();
    let count = header
        .geometry
        .dims
        .0
        .into_iter()
        .try_fold(1usize, |n, d| n.checked_mul(d as usize))
        .ok_or_else(|| invalid("MGH voxel count exceeds address space"))?;
    let skip = (count as u64)
        .checked_mul(width as u64)
        .and_then(|n| n.checked_mul(frame as u64))
        .ok_or_else(|| invalid("MGH frame offset exceeds address space"))?;
    if io::copy(&mut reader.by_ref().take(skip), &mut io::sink())? != skip {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    let mut data = Vec::new();
    let mut block = [0; 65536];
    let elements = block.len() / width;
    for offset in (0..count).step_by(elements) {
        let bytes = (count - offset).min(elements) * width;
        reader.read_exact(&mut block[..bytes])?;
        data.extend(
            block[..bytes]
                .chunks_exact(width)
                .map(|b| header.datatype.decode(b)),
        );
    }
    Ok(Volume {
        dims: header.geometry.dims,
        affine: header.geometry.vox_to_scanner,
        data,
    })
}
