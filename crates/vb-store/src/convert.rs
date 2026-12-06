//! NIfTI → brick store conversion.

use std::fs;
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use serde_json::json;
use vb_core::nifti::SliceReader;
use vb_core::{BRICK_SIZE, BrickCoord, BrickType, Dims, Encoding};

use crate::codec::Filter;
use crate::store::{BrickStore, SHARD_BRICKS, chunk_path};
use crate::{Result, level_dims};

use crate::codec::LEVEL as ZSTD_LEVEL;
/// `voxelbase.version` written: 3 filters bricks before zstd
/// ([`Filter`]) and keeps whole-numbered float images as 16 bits; 2 kept
/// 8- and 16-bit images in their own type; 1 kept everything as `f32`.
/// Older stores still read; [`open_or_convert`] converts them again.
pub(crate) const FORMAT_VERSION: u64 = 3;
/// Values sampled for the display window estimate.
const WINDOW_SAMPLES: usize = 200_000;

/// Conversion progress, `done` of `total` work units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    pub level: u32,
    pub done: u64,
    pub total: u64,
}

impl Progress {
    pub fn fraction(&self) -> f64 {
        self.done as f64 / self.total.max(1) as f64
    }
}

fn levels_for(dims: Dims) -> u32 {
    let mut l = 0;
    while level_dims(dims, l).0.iter().any(|&d| d > BRICK_SIZE) {
        l += 1;
    }
    l + 1
}

/// Slices of one level: level 0 of an 8- or 16-bit image straight from
/// the file (little-endian elements of the store's type, never widened),
/// else raw values as `f32`.
#[derive(Clone, Copy)]
enum Slab<'a> {
    Raw(&'a [u8]),
    Values(&'a [f32]),
}

/// The levels being written: each takes slabs of 32 of its z-slices, and
/// halves them into the next one's buffer until that has 32 too.
struct Pyramid<'a> {
    root: &'a Path,
    ty: BrickType,
    dims: Vec<Dims>,
    /// Next z-slice to write, per level.
    next: Vec<u32>,
    /// Slices made but not yet written, per level (empty on level 0).
    pending: Vec<Vec<f32>>,
}

impl<'a> Pyramid<'a> {
    fn new(root: &'a Path, ty: BrickType, base: Dims, levels: u32) -> Self {
        let n = levels as usize;
        Self {
            root,
            ty,
            dims: (0..levels).map(|l| level_dims(base, l)).collect(),
            next: vec![0; n],
            pending: vec![Vec::new(); n],
        }
    }

    /// Write `slab` (the next z-slices of level `l`, 32 of them except at
    /// the end) and carry it down the levels.
    fn push(&mut self, l: usize, slab: Slab) -> Result<()> {
        let d = self.dims[l];
        let plane = d.0[0] as usize * d.0[1] as usize;
        let len = match slab {
            Slab::Raw(b) => b.len() / self.ty.size(),
            Slab::Values(v) => v.len(),
        };
        let depth = (len / plane) as u32;
        write_slab(self.root, self.ty, l as u32, d, self.next[l], slab)?;
        self.next[l] += depth;
        if l + 1 < self.dims.len() {
            let d1 = self.dims[l + 1];
            let mut below = std::mem::take(&mut self.pending[l + 1]);
            macro_rules! raw {
                ($b:expr, $t:ty, $n:expr) => {{
                    let e = $b.as_chunks::<$n>().0;
                    halve(|i| <$t>::from_le_bytes(e[i]) as f32, d, depth, d1, &mut below)
                }};
            }
            match slab {
                Slab::Values(v) => halve(|i| v[i], d, depth, d1, &mut below),
                Slab::Raw(b) => match self.ty {
                    BrickType::U8 => raw!(b, u8, 1),
                    BrickType::I8 => raw!(b, i8, 1),
                    BrickType::U16 => raw!(b, u16, 2),
                    BrickType::I16 => raw!(b, i16, 2),
                    BrickType::F32 => raw!(b, f32, 4),
                },
            }
            let have = below.len() / (d1.0[0] as usize * d1.0[1] as usize);
            if have >= BRICK_SIZE as usize || self.next[l] == d.0[2] {
                self.push(l + 1, Slab::Values(&below))?;
                below.clear();
            }
            self.pending[l + 1] = below;
        }
        Ok(())
    }
}

/// 2×2×2 mean of the in-bounds children (the rule of [`crate::downsample`])
/// of a slab of `depth` slices on a grid `d`, starting on an even slice,
/// added to the end of `out`.
fn halve(
    get: impl Fn(usize) -> f32 + Sync,
    d: Dims,
    depth: u32,
    d1: Dims,
    out: &mut Vec<f32>,
) {
    let [nx, ny, _] = d.0.map(|v| v as usize);
    let [mx, my, _] = d1.0.map(|v| v as usize);
    let depth = depth as usize;
    let start = out.len();
    out.resize(start + mx * my * depth.div_ceil(2), 0.0);
    // Row by row (many more pieces of work than planes): inside the
    // grid all eight children, summed in a fixed order; at the far edges
    // only those in bounds.
    out[start..].par_chunks_mut(mx).enumerate().for_each(|(r, row)| {
        let (y, z) = (r % my, r / my);
        let (y0, z0) = (2 * y, 2 * z);
        let full_yz = y0 + 1 < ny && z0 + 1 < depth;
        let at = |x: usize, y: usize, z: usize| get(x + nx * (y + ny * z));
        // Whole pairs along x.
        let inner = if full_yz { nx / 2 } else { 0 };
        for (x, o) in row.iter_mut().enumerate().take(inner) {
            let x0 = 2 * x;
            let s = at(x0, y0, z0)
                + at(x0 + 1, y0, z0)
                + at(x0, y0 + 1, z0)
                + at(x0 + 1, y0 + 1, z0)
                + at(x0, y0, z0 + 1)
                + at(x0 + 1, y0, z0 + 1)
                + at(x0, y0 + 1, z0 + 1)
                + at(x0 + 1, y0 + 1, z0 + 1);
            *o = s / 8.0;
        }
        for (x, o) in row.iter_mut().enumerate().skip(inner) {
            let (mut sum, mut n) = (0f32, 0u32);
            for c in 0..8usize {
                let q = [2 * x + (c & 1), y0 + ((c >> 1) & 1), z0 + (c >> 2)];
                if q[0] < nx && q[1] < ny && q[2] < depth {
                    sum += at(q[0], q[1], q[2]);
                    n += 1;
                }
            }
            *o = sum / n.max(1) as f32;
        }
    });
}

/// What each worker keeps between shards: a zstd context, one brick's
/// bytes and the shard file being put together (nothing allocated per
/// brick).
struct Packer {
    zstd: zstd::bulk::Compressor<'static>,
    raw: Vec<u8>,
    /// `raw` through the store's [`Filter`].
    filtered: Vec<u8>,
    file: Vec<u8>,
}

thread_local! {
    static PACKER: std::cell::RefCell<Option<Packer>> = const { std::cell::RefCell::new(None) };
}

/// Write the bricks of a slab of level `level` starting at slice `z0`
/// (a multiple of 32) as elements of `ty` (raw values, rounded for
/// integer types), one shard file per `SHARD_BRICKS`² bricks, the shards
/// at once (a file per brick costs more in the file system than all the
/// compressing).
fn write_slab(
    root: &Path,
    ty: BrickType,
    level: u32,
    d: Dims,
    z0: u32,
    slab: Slab,
) -> Result<()> {
    let size = ty.size();
    let [nx, ny, _] = d.0;
    let s = BRICK_SIZE as usize;
    let k = SHARD_BRICKS as usize;
    let (nx, ny) = (nx as usize, ny as usize);
    let depth = match slab {
        Slab::Raw(b) => b.len() / size,
        Slab::Values(v) => v.len(),
    } / (nx * ny);
    let (gx, gy) = (nx.div_ceil(s), ny.div_ceil(s));
    let (sx, sy) = (gx.div_ceil(k), gy.div_ceil(k));
    let bz = z0 / BRICK_SIZE;
    for y in 0..sy {
        let c = BrickCoord([0, y as u32, bz]);
        fs::create_dir_all(chunk_path(root, level, c).parent().unwrap())?;
    }
    (0..sx * sy).into_par_iter().try_for_each(|i| -> Result<()> {
        let (shx, shy) = (i % sx, i / sx);
        PACKER.with(|p| -> Result<()> {
            let mut p = p.borrow_mut();
            if p.is_none() {
                *p = Some(Packer {
                    zstd: zstd::bulk::Compressor::new(ZSTD_LEVEL)?,
                    raw: Vec::new(),
                    filtered: Vec::new(),
                    file: Vec::new(),
                });
            }
            let p = p.as_mut().unwrap();
            p.raw.resize(ty.brick_bytes(), 0);
            p.filtered.resize(ty.brick_bytes(), 0);
            p.file.clear();
            // Index: (offset, length) per brick, x fastest; empty: all ones.
            let mut index = [[u64::MAX; 2]; (SHARD_BRICKS * SHARD_BRICKS) as usize];
            for ly in 0..k {
                for lx in 0..k {
                    let (bx, by) = (shx * k + lx, shy * k + ly);
                    if bx >= gx || by >= gy {
                        continue;
                    }
                    let (x0, y0) = (bx * s, by * s);
                    let (w, h) = (s.min(nx - x0), s.min(ny - y0));
                    // Past the volume's edge the brick is zero.
                    if w < s || h < s || depth < s {
                        p.raw.fill(0);
                    }
                    let mut any = false;
                    for z in 0..depth {
                        for y in 0..h {
                            let at = x0 + nx * (y0 + y + ny * z);
                            let dst = &mut p.raw[size * s * (y + s * z)..][..size * w];
                            match slab {
                                Slab::Raw(b) => dst.copy_from_slice(&b[size * at..][..size * w]),
                                Slab::Values(v) => ty.encode_le(&v[at..][..w], dst),
                            }
                            any |= dst.iter().any(|&b| b != 0);
                        }
                    }
                    if !any {
                        continue; // fill value: not stored
                    }
                    let at = p.file.len();
                    p.file.resize(at + zstd::zstd_safe::compress_bound(p.raw.len()), 0);
                    Filter::for_type(ty).encode(ty, &p.raw, &mut p.filtered);
                    let n = p.zstd.compress_to_buffer(&p.filtered, &mut p.file[at..])?;
                    p.file.truncate(at + n);
                    index[lx + k * ly] = [at as u64, n as u64];
                }
            }
            if p.file.is_empty() {
                return Ok(()); // fill value: not stored
            }
            for e in &index {
                p.file.extend_from_slice(&e[0].to_le_bytes());
                p.file.extend_from_slice(&e[1].to_le_bytes());
            }
            let c = BrickCoord([shx as u32, shy as u32, bz]);
            fs::write(chunk_path(root, level, c), &p.file)?;
            Ok(())
        })
    })
}

fn array_meta(dims: Dims, ty: BrickType) -> serde_json::Value {
    let [nx, ny, nz] = dims.0;
    json!({
        "zarr_format": 3,
        "node_type": "array",
        "shape": [nz, ny, nx],
        "data_type": ty.zarr_name(),
        "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": [
            BRICK_SIZE, BRICK_SIZE * SHARD_BRICKS, BRICK_SIZE * SHARD_BRICKS
        ]}},
        "chunk_key_encoding": {"name": "default", "configuration": {"separator": "/"}},
        "fill_value": if ty == BrickType::F32 { json!(0.0) } else { json!(0) },
        "codecs": [{"name": "sharding_indexed", "configuration": {
            "chunk_shape": [BRICK_SIZE, BRICK_SIZE, BRICK_SIZE],
            "codecs": [
                {"name": "bytes", "configuration": {"endian": "little"}},
                {"name": "voxelbase.filter", "configuration": {"filter": Filter::for_type(ty).name()}},
                {"name": "zstd", "configuration": {"level": ZSTD_LEVEL, "checksum": false}}
            ],
            "index_codecs": [{"name": "bytes", "configuration": {"endian": "little"}}],
            "index_location": "end"
        }}],
        "dimension_names": ["z", "y", "x"]
    })
}

/// Convert `src` into a store at `dst` (replaced if present). The work is
/// done in `dst` + `.partial` and renamed at the end, so a crash never
/// leaves a store that looks complete.
pub fn convert_nifti(
    src: &Path,
    dst: &Path,
    mut progress: impl FnMut(Progress),
) -> Result<BrickStore> {
    use vb_core::nifti::DataType as D;
    let header = vb_core::nifti::read_header(src)?;
    // 8- and 16-bit images keep their type (and scaling) all the way to
    // the GPU: half or a quarter of the bytes to read, keep and upload.
    let mut encoding = header.brick_encoding();
    // Float and 32-bit images are often whole numbers in 16-bit range
    // (scanner images saved as float): tried as 16 bits first, widened
    // (and converted again) at the first value that does not fit, which
    // in an image with fractions is in its first slab with signal.
    if matches!(header.datatype, D::F32 | D::F64 | D::I32 | D::U32) {
        encoding = Encoding { ty: BrickType::U16, slope: 1.0, inter: 0.0 };
    }
    loop {
        match convert_as(src, dst, &header, encoding, &mut progress)? {
            Ok(store) => return Ok(store),
            Err(wider) => encoding = wider,
        }
    }
}

/// [`convert_nifti`] with bricks of `encoding`; `Err` with a wider one
/// when a value does not fit a narrowed type.
fn convert_as(
    src: &Path,
    dst: &Path,
    header: &vb_core::nifti::NiftiHeader,
    encoding: Encoding,
    progress: &mut impl FnMut(Progress),
) -> Result<std::result::Result<BrickStore, Encoding>> {
    let tmp = PathBuf::from(format!("{}.partial", dst.display()));
    if tmp.exists() {
        fs::remove_dir_all(&tmp)?;
    }
    fs::create_dir_all(&tmp)?;
    // Narrowed from the file's own type: every value is checked.
    let narrowed = encoding.ty != header.brick_encoding().ty;
    let (mut lo_seen, mut hi_seen) = (f32::INFINITY, f32::NEG_INFINITY);
    let dims = header.dims;
    let affine = header.affine;
    let n_levels = levels_for(dims);
    let [nx, ny, nz] = dims.0;

    for l in 0..n_levels {
        let dir = tmp.join(l.to_string());
        fs::create_dir_all(&dir)?;
        fs::write(
            dir.join("zarr.json"),
            serde_json::to_vec_pretty(&array_meta(level_dims(dims, l), encoding.ty))?,
        )?;
    }

    // One pass over the file, a slab of 32 z-slices at a time: gzip is a
    // single stream, so one thread inflates the next slab while the others
    // decode, brick, compress and write this one and fold it into every
    // coarser level (nothing is read back). In memory: two raw slabs, one
    // decoded slab and up to 32 slices of each coarser level.
    let stride = (dims.len() / WINDOW_SAMPLES).max(1);
    let mut samples = Vec::with_capacity(WINDOW_SAMPLES + 1);
    let mut seen = 0usize;
    let plane = nx as usize * ny as usize;
    let size = header.datatype.size();
    let mut pyramid = Pyramid::new(&tmp, encoding.ty, dims, n_levels);
    let widen = std::thread::scope(|scope| -> Result<Option<Encoding>> {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Result<Vec<u8>>>(0);
        // Raw slabs go back to the reader to be filled again.
        let (back, spare) = std::sync::mpsc::channel::<Vec<u8>>();
        scope.spawn(move || {
            let mut reader = match SliceReader::open(src, 0) {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(Err(e.into()));
                    return;
                }
            };
            loop {
                let mut buf = spare.try_recv().unwrap_or_default();
                let raw = reader.read_raw_into(BRICK_SIZE, &mut buf).map(|()| buf);
                let raw = raw.map_err(Into::into);
                let failed = raw.is_err();
                if raw.as_ref().is_ok_and(Vec::is_empty) {
                    // The whole image read: let a compressed file check
                    // itself (CRC32, length) before the cache is kept. A
                    // series has more frames after the first: not read.
                    if reader.header().frames <= 1
                        && let Err(e) = reader.finish()
                    {
                        let _ = tx.send(Err(e.into()));
                    }
                    return;
                }
                if tx.send(raw).is_err() || failed {
                    return;
                }
            }
        });
        let mut z = 0u64;
        let mut slab = Vec::new();
        // The inflating thread keeps a core of its own: it sets the pace.
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get().max(2) - 1);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .build()
            .map_err(std::io::Error::other)?;
        // 8- and 16-bit images go from the file to the bricks as they
        // are (no f32 slab: a quarter or half the memory, and no decoding).
        let direct = !narrowed && encoding.ty != BrickType::F32;
        for raw in rx {
            let mut raw = raw?;
            let n = raw.len() / size;
            let first = (stride - seen % stride) % stride;
            if direct {
                pool.install(|| {
                    raw.par_chunks_mut(plane * size)
                        .for_each(|c| header.to_little_endian(c))
                });
                let mut one = [0f32; 1];
                samples.extend((first..n).step_by(stride).filter_map(|i| {
                    let mut le = [0u8; 4];
                    le[..size].copy_from_slice(&raw[i * size..][..size]);
                    // Little-endian now; `decode` reads native order.
                    if cfg!(target_endian = "big") {
                        le[..size].reverse();
                    }
                    encoding.decode(&le[..size], &mut one);
                    one[0].is_finite().then_some(one[0])
                }));
                pool.install(|| pyramid.push(0, Slab::Raw(&raw)))?;
            } else {
                slab.resize(n, 0f32);
                pool.install(|| {
                    slab.par_chunks_mut(plane)
                        .zip(raw.par_chunks(plane * size))
                        .for_each(|(out, raw)| header.decode_stored_into(raw, out))
                });
                if narrowed {
                    let (whole, lo, hi) = pool.install(|| {
                        slab.par_iter()
                            .fold(
                                || (true, f32::INFINITY, f32::NEG_INFINITY),
                                |(w, lo, hi), &v| (w && v.fract() == 0.0, lo.min(v), hi.max(v)),
                            )
                            .reduce(
                                || (true, f32::INFINITY, f32::NEG_INFINITY),
                                |a, b| (a.0 && b.0, a.1.min(b.1), a.2.max(b.2)),
                            )
                    });
                    (lo_seen, hi_seen) = (lo_seen.min(lo), hi_seen.max(hi));
                    let fits = |t: BrickType| match t {
                        BrickType::U16 => lo_seen >= 0.0 && hi_seen <= 65535.0,
                        _ => lo_seen >= -32768.0 && hi_seen <= 32767.0,
                    };
                    if !whole || !fits(encoding.ty) {
                        let ty = if whole && encoding.ty == BrickType::U16 && fits(BrickType::I16) {
                            BrickType::I16
                        } else {
                            BrickType::F32
                        };
                        return Ok(Some(Encoding { ty, ..Encoding::F32 }));
                    }
                }
                samples.extend(
                    slab.iter()
                        .skip(first)
                        .step_by(stride)
                        .map(|&v| encoding.value(v))
                        .filter(|v| v.is_finite()),
                );
                pool.install(|| pyramid.push(0, Slab::Values(&slab)))?;
            }
            let _ = back.send(raw);
            seen += n;
            z += (n / plane) as u64;
            progress(Progress {
                level: 0,
                done: z,
                total: nz as u64,
            });
        }
        Ok(None)
    })?;
    if let Some(wider) = widen {
        drop(pyramid);
        fs::remove_dir_all(&tmp)?;
        return Ok(Err(wider));
    }

    samples.sort_unstable_by(f32::total_cmp);
    let window = if samples.is_empty() {
        (0.0, 1.0)
    } else {
        let q = |p: f64| samples[((samples.len() - 1) as f64 * p) as usize];
        let (lo, hi) = (q(0.005), q(0.995));
        if hi > lo { (lo, hi) } else { (lo, lo + 1.0) }
    };

    let sp = affine.spacing();
    let datasets: Vec<_> = (0..n_levels)
        .map(|l| {
            let f = (1u64 << l) as f64;
            json!({"path": l.to_string(), "coordinateTransformations": [
                {"type": "scale", "scale": [sp[2] * f, sp[1] * f, sp[0] * f]}
            ]})
        })
        .collect();
    let group = json!({
        "zarr_format": 3,
        "node_type": "group",
        "attributes": {
            "ome": {"version": "0.5", "multiscales": [{
                "name": src.file_name().map(|n| n.to_string_lossy().to_string()),
                "axes": [
                    {"name": "z", "type": "space", "unit": "millimeter"},
                    {"name": "y", "type": "space", "unit": "millimeter"},
                    {"name": "x", "type": "space", "unit": "millimeter"}
                ],
                "datasets": datasets
            }]},
            "voxelbase": {
                "version": FORMAT_VERSION,
                "filter": Filter::for_type(encoding.ty).name(),
                "complete": true,
                "scale": [encoding.slope, encoding.inter],
                "levels": n_levels,
                "affine": affine.0,
                "window": [window.0, window.1],
                "source": src.display().to_string()
            }
        }
    });
    fs::write(tmp.join("zarr.json"), serde_json::to_vec_pretty(&group)?)?;

    if dst.exists() {
        fs::remove_dir_all(dst)?;
    }
    fs::rename(&tmp, dst)?;
    BrickStore::open(dst).map(Ok)
}

/// Cache directory: `$VOXELBASE_CACHE`, else `$XDG_CACHE_HOME/voxelbase`,
/// else `~/.cache/voxelbase`.
pub fn default_cache_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("VOXELBASE_CACHE") {
        return p.into();
    }
    if let Some(p) = std::env::var_os("XDG_CACHE_HOME") {
        return PathBuf::from(p).join("voxelbase");
    }
    match std::env::var_os("HOME") {
        Some(h) => PathBuf::from(h).join(".cache").join("voxelbase"),
        None => std::env::temp_dir().join("voxelbase-cache"),
    }
}

fn fnv1a(bytes: &[u8], mut h: u64) -> u64 {
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Open the cached store for `src` under `cache_root` (or
/// [`default_cache_dir`]), converting first if there is none or the source
/// file changed (path, size and modification time are the key).
pub fn open_or_convert(
    src: &Path,
    cache_root: Option<&Path>,
    progress: impl FnMut(Progress),
) -> Result<BrickStore> {
    let meta = fs::metadata(src)?;
    let canon = fs::canonicalize(src)?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let mut h = fnv1a(canon.to_string_lossy().as_bytes(), 0xcbf29ce484222325);
    h = fnv1a(&meta.len().to_le_bytes(), h);
    h = fnv1a(&mtime.to_le_bytes(), h);
    let name = canon
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let stem = vb_core::nifti::file_stem(&name).unwrap_or(&name);
    let root = cache_root
        .map(Path::to_path_buf)
        .unwrap_or_else(default_cache_dir);
    fs::create_dir_all(&root)?;
    let dst = root.join(format!("{stem}-{h:016x}.zarr"));
    if let Ok(store) = BrickStore::open(&dst)
        && store.version() >= FORMAT_VERSION
    {
        return Ok(store);
    }
    convert_nifti(src, &dst, progress)
}
