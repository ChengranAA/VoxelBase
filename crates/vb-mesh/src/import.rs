//! Triangle mesh readers independent of label-volume meshing and rendering.

use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek},
    path::Path,
};
use vb_core::{Dims, mgh::Geometry};

/// An indexed mesh in its source coordinate system. OBJ and STL coordinates
/// carry no implied mapping to a scanner. FreeSurfer triangle surfaces retain
/// their file vertex order for per-vertex overlays.
#[derive(Debug, Clone, PartialEq)]
pub struct TriangleMesh {
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

impl TriangleMesh {
    fn checked(self) -> io::Result<Self> {
        if self.positions.is_empty() || self.triangles.is_empty() {
            return Err(invalid("mesh contains no triangle geometry"));
        }
        if self.positions.iter().flatten().any(|v| !v.is_finite()) {
            return Err(invalid("mesh contains non-finite vertex coordinates"));
        }
        if self
            .triangles
            .iter()
            .flatten()
            .any(|&i| i as usize >= self.positions.len())
        {
            return Err(invalid("mesh contains an out-of-range vertex index"));
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FreeSurferSurface {
    pub mesh: TriangleMesh,
    /// Valid reconstruction geometry from the surface's volume-info footer.
    pub reference: Option<Geometry>,
}

/// A FreeSurfer surface's vertex and face counts, from its header alone
/// (whether two files are shapes of one surface, board FsShapes 02).
pub fn freesurfer_counts(path: impl AsRef<Path>) -> io::Result<(usize, usize)> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut magic = [0; 3];
    reader.read_exact(&mut magic)?;
    if magic != [0xff, 0xff, 0xfe] {
        return Err(invalid("expected a FreeSurfer binary triangle surface"));
    }
    let mut line = Vec::new();
    for _ in 0..2 {
        read_line(&mut reader, &mut line)?;
    }
    let mut counts = [0; 8];
    reader.read_exact(&mut counts)?;
    Ok((count(&counts[..4])?, count(&counts[4..])?))
}

/// Read a FreeSurfer binary triangle surface, such as `lh.white` or `rh.pial`.
/// Positions and winding are kept exactly as stored. Ordinary recon-all
/// surfaces are in tkReg RAS. Use the embedded reference geometry when
/// present, or supply the geometry of the reconstruction volume.
pub fn read_freesurfer(path: impl AsRef<Path>) -> io::Result<FreeSurferSurface> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut reader = BufReader::new(file);
    let mut magic = [0; 3];
    reader.read_exact(&mut magic)?;
    if magic != [0xff, 0xff, 0xfe] {
        return Err(invalid("expected a FreeSurfer binary triangle surface"));
    }
    let mut line = Vec::new();
    for _ in 0..2 {
        read_line(&mut reader, &mut line)?;
    }
    let mut counts = [0; 8];
    reader.read_exact(&mut counts)?;
    let vertices = count(&counts[..4])?;
    let faces = count(&counts[4..])?;
    let required = 12 * (vertices as u64 + faces as u64);
    if required > len.saturating_sub(reader.stream_position()?) {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    let mut positions = Vec::with_capacity(vertices);
    let mut triangles = Vec::with_capacity(faces);
    let mut triple = [0u8; 12];
    for _ in 0..vertices {
        reader.read_exact(&mut triple)?;
        positions.push(std::array::from_fn(|i| {
            f32::from_be_bytes(component(&triple, i))
        }));
    }
    for _ in 0..faces {
        reader.read_exact(&mut triple)?;
        triangles.push(std::array::from_fn(|i| {
            u32::from_be_bytes(component(&triple, i))
        }));
    }
    let mesh = TriangleMesh {
        positions,
        triangles,
    }
    .checked()?;
    let reference = read_reference(&mut reader)?;
    Ok(FreeSurferSurface { mesh, reference })
}

fn read_reference(reader: &mut impl BufRead) -> io::Result<Option<Geometry>> {
    let mut tag = [0; 4];
    if reader.fill_buf()?.is_empty() {
        return Ok(None);
    }
    reader.read_exact(&mut tag)?;
    match i32::from_be_bytes(tag) {
        20 => {}
        2 => {
            let mut marker = [0; 8];
            reader.read_exact(&mut marker)?;
            if marker != [0, 0, 0, 0, 0, 0, 0, 20] {
                return Ok(None);
            }
        }
        _ => return Ok(None),
    }
    let mut line = Vec::new();
    read_line(reader, &mut line)?;
    let valid = field(&line, "valid")?;
    if valid.split_whitespace().next() != Some("1") {
        return Ok(None);
    }
    read_line(reader, &mut line)?; // Reference filename is informational.
    read_line(reader, &mut line)?;
    let dims = Dims(triplet(field(&line, "volume")?)?);
    let mut values = [[0.0; 3]; 5];
    for (name, value) in ["voxelsize", "xras", "yras", "zras", "cras"]
        .into_iter()
        .zip(&mut values)
    {
        read_line(reader, &mut line)?;
        *value = triplet(field(&line, name)?)?;
    }
    let [spacing, x, y, z, center] = values;
    Geometry::from_ras(dims, spacing, [x, y, z], center).map(Some)
}

fn read_line(reader: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<()> {
    line.clear();
    reader.take(4096).read_until(b'\n', line)?;
    if !line.ends_with(b"\n") {
        return Err(invalid("invalid FreeSurfer surface metadata line"));
    }
    Ok(())
}

fn field<'a>(line: &'a [u8], name: &str) -> io::Result<&'a str> {
    std::str::from_utf8(line)
        .ok()
        .and_then(|line| line.split_once('='))
        .filter(|(key, _)| key.trim() == name)
        .map(|(_, val)| val.trim())
        .ok_or_else(|| invalid(format!("missing FreeSurfer volume info field {name}")))
}

fn triplet<T: std::str::FromStr>(field: &str) -> io::Result<[T; 3]> {
    let mut values = field.split_whitespace();
    let mut next = || {
        values
            .next()
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| invalid("invalid FreeSurfer volume info triple"))
    };
    Ok([next()?, next()?, next()?])
}

fn count(bytes: &[u8]) -> io::Result<usize> {
    let n = i32::from_be_bytes(bytes.try_into().unwrap());
    if n <= 0 {
        return Err(invalid("invalid FreeSurfer surface element count"));
    }
    Ok(n as usize)
}

fn component(triple: &[u8; 12], index: usize) -> [u8; 4] {
    triple[index * 4..index * 4 + 4].try_into().unwrap()
}

/// Read OBJ geometry from all object groups. The importer keeps triangle
/// geometry, triangulating convex polygon faces. It skips materials and
/// textures and preserves coordinates in the file's units.
pub fn read_obj(path: impl AsRef<Path>) -> io::Result<TriangleMesh> {
    let mut reader = BufReader::new(File::open(path)?);
    let options = tobj::LoadOptions {
        triangulate: true,
        ignore_points: true,
        ignore_lines: true,
        ..Default::default()
    };
    let (models, _) = tobj::load_obj_buf(&mut reader, &options, |_| Ok(Default::default()))
        .map_err(|error| invalid(format!("invalid OBJ: {error}")))?;
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for model in models {
        let mesh = model.mesh;
        let (vertices, leftover_vertices) = mesh.positions.as_chunks::<3>();
        let (faces, leftover_indices) = mesh.indices.as_chunks::<3>();
        if !leftover_vertices.is_empty() || !leftover_indices.is_empty() {
            return Err(invalid("OBJ contains an incomplete vertex or triangle"));
        }
        let offset = positions.len();
        let limit = offset
            .checked_add(vertices.len())
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| invalid("OBJ vertex count exceeds 32-bit indices"))?;
        let offset = offset as u32;
        positions.extend_from_slice(vertices);
        for &tri in faces {
            if tri.iter().any(|&i| i >= limit - offset) {
                return Err(invalid("OBJ contains an out-of-range vertex index"));
            }
            triangles.push(tri.map(|index| index + offset));
        }
    }
    TriangleMesh {
        positions,
        triangles,
    }
    .checked()
}

/// Read an ASCII or binary STL. STL coordinates retain their source units.
pub fn read_stl(path: impl AsRef<Path>) -> io::Result<TriangleMesh> {
    let mesh = stl_io::read_stl(&mut BufReader::new(File::open(path)?))?;
    if mesh.vertices.len() > u32::MAX as usize {
        return Err(invalid("STL vertex count exceeds 32-bit indices"));
    }
    TriangleMesh {
        positions: mesh.vertices.into_iter().map(|p| p.into()).collect(),
        triangles: mesh
            .faces
            .into_iter()
            .map(|f| f.vertices.map(|i| i as u32))
            .collect(),
    }
    .checked()
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
