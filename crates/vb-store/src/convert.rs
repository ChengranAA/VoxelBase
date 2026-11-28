//! NIfTI → brick store conversion.

use std::fs;
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use serde_json::json;
use vb_core::nifti::SliceReader;
use vb_core::{BRICK_SIZE, BRICK_VOXELS, BrickCoord, BrickGrid, Dims};

use crate::store::{BrickStore, chunk_path, decode_chunk};
use crate::{Result, level_dims};

const ZSTD_LEVEL: i32 = 3;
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

fn write_chunk(root: &Path, level: u32, c: BrickCoord, brick: &[f32]) -> Result<()> {
    if brick.iter().all(|&v| v == 0.0) {
        return Ok(()); // fill value: not stored
    }
    let mut raw = Vec::with_capacity(BRICK_VOXELS * 4);
    for v in brick {
        raw.extend_from_slice(&v.to_le_bytes());
    }
    let path = chunk_path(root, level, c);
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, zstd::encode_all(&raw[..], ZSTD_LEVEL)?)?;
    Ok(())
}

fn read_chunk(root: &Path, level: u32, c: BrickCoord) -> Result<Option<Vec<f32>>> {
    match fs::read(chunk_path(root, level, c)) {
        Ok(b) => Ok(Some(decode_chunk(&b)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn array_meta(dims: Dims) -> serde_json::Value {
    let [nx, ny, nz] = dims.0;
    json!({
        "zarr_format": 3,
        "node_type": "array",
        "shape": [nz, ny, nx],
        "data_type": "float32",
        "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": [BRICK_SIZE, BRICK_SIZE, BRICK_SIZE]}},
        "chunk_key_encoding": {"name": "default", "configuration": {"separator": "/"}},
        "fill_value": 0.0,
        "codecs": [
            {"name": "bytes", "configuration": {"endian": "little"}},
            {"name": "zstd", "configuration": {"level": ZSTD_LEVEL, "checksum": false}}
        ],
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
    let tmp = PathBuf::from(format!("{}.partial", dst.display()));
    if tmp.exists() {
        fs::remove_dir_all(&tmp)?;
    }
    fs::create_dir_all(&tmp)?;

    let mut reader = SliceReader::open(src, 0)?;
    let header = reader.header().clone();
    let dims = header.dims;
    let affine = header.affine;
    let n_levels = levels_for(dims);
    let [nx, ny, nz] = dims.0;

    let grids: Vec<BrickGrid> = (0..n_levels)
        .map(|l| BrickGrid::new(level_dims(dims, l)))
        .collect();
    let total: u64 = nz.div_ceil(BRICK_SIZE) as u64
        + grids[1..]
            .iter()
            .map(|g| g.brick_count() as u64)
            .sum::<u64>();
    let mut done = 0u64;

    for l in 0..n_levels {
        let dir = tmp.join(l.to_string());
        fs::create_dir_all(&dir)?;
        fs::write(
            dir.join("zarr.json"),
            serde_json::to_vec_pretty(&array_meta(level_dims(dims, l)))?,
        )?;
    }

    // Level 0: one slab of 32 z-slices at a time.
    let stride = (dims.len() / WINDOW_SAMPLES).max(1);
    let mut samples = Vec::with_capacity(WINDOW_SAMPLES + 1);
    let [gx, gy, _] = grids[0].bricks;
    let s = BRICK_SIZE as usize;
    let mut seen = 0usize;
    loop {
        let bz = reader.next_z() / BRICK_SIZE;
        let slab = reader.read_slices(BRICK_SIZE)?;
        if slab.is_empty() {
            break;
        }
        let depth = slab.len() / (nx as usize * ny as usize);
        for (i, v) in slab.iter().enumerate() {
            if (seen + i) % stride == 0 && v.is_finite() {
                samples.push(*v);
            }
        }
        seen += slab.len();
        let coords: Vec<(u32, u32)> = (0..gy)
            .flat_map(|by| (0..gx).map(move |bx| (bx, by)))
            .collect();
        coords.par_iter().try_for_each(|&(bx, by)| -> Result<()> {
            let mut brick = vec![0f32; BRICK_VOXELS];
            let (x0, y0) = (bx as usize * s, by as usize * s);
            for z in 0..depth {
                for y in 0..s.min(ny as usize - y0) {
                    let src_row = (x0 + nx as usize * (y0 + y + ny as usize * z)) as usize;
                    let w = s.min(nx as usize - x0);
                    let dst_row = s * (y + s * z);
                    brick[dst_row..dst_row + w].copy_from_slice(&slab[src_row..src_row + w]);
                }
            }
            write_chunk(&tmp, 0, BrickCoord([bx, by, bz]), &brick)
        })?;
        done += 1;
        progress(Progress {
            level: 0,
            done,
            total,
        });
    }

    // Coarser levels: 2×2×2 mean of the previous level.
    for l in 1..n_levels {
        let prev = level_dims(dims, l - 1);
        let cur = level_dims(dims, l);
        let g = grids[l as usize];
        let coords: Vec<BrickCoord> = (0..g.bricks[2])
            .flat_map(|z| {
                (0..g.bricks[1])
                    .flat_map(move |y| (0..g.bricks[0]).map(move |x| BrickCoord([x, y, z])))
            })
            .collect();
        coords.par_iter().try_for_each(|&c| -> Result<()> {
            let mut children: Vec<(BrickCoord, Option<Vec<f32>>)> = Vec::with_capacity(8);
            for d in 0..8u32 {
                let cc = BrickCoord([
                    2 * c.0[0] + (d & 1),
                    2 * c.0[1] + ((d >> 1) & 1),
                    2 * c.0[2] + (d >> 2),
                ]);
                children.push((cc, read_chunk(&tmp, l - 1, cc)?));
            }
            if children.iter().all(|(_, b)| b.is_none()) {
                return Ok(());
            }
            let get = |v: [u32; 3]| -> f32 {
                let bc = BrickCoord::of(v);
                children
                    .iter()
                    .find(|(k, _)| *k == bc)
                    .and_then(|(_, b)| b.as_ref())
                    .map_or(0.0, |b| b[BrickCoord::local_index(v)])
            };
            let mut out = vec![0f32; BRICK_VOXELS];
            let o = c.origin();
            for z in 0..BRICK_SIZE {
                for y in 0..BRICK_SIZE {
                    for x in 0..BRICK_SIZE {
                        let p = [o[0] + x, o[1] + y, o[2] + z];
                        if p[0] >= cur.0[0] || p[1] >= cur.0[1] || p[2] >= cur.0[2] {
                            continue;
                        }
                        let (mut sum, mut n) = (0f32, 0u32);
                        for d in 0..8u32 {
                            let q = [
                                2 * p[0] + (d & 1),
                                2 * p[1] + ((d >> 1) & 1),
                                2 * p[2] + (d >> 2),
                            ];
                            if q[0] < prev.0[0] && q[1] < prev.0[1] && q[2] < prev.0[2] {
                                sum += get(q);
                                n += 1;
                            }
                        }
                        out[(x + BRICK_SIZE * (y + BRICK_SIZE * z)) as usize] =
                            sum / n.max(1) as f32;
                    }
                }
            }
            write_chunk(&tmp, l, c, &out)
        })?;
        done += coords.len() as u64;
        progress(Progress {
            level: l,
            done,
            total,
        });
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
                "version": 1,
                "complete": true,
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
    BrickStore::open(dst)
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
    let stem = name.trim_end_matches(".gz").trim_end_matches(".nii");
    let root = cache_root
        .map(Path::to_path_buf)
        .unwrap_or_else(default_cache_dir);
    fs::create_dir_all(&root)?;
    let dst = root.join(format!("{stem}-{h:016x}.zarr"));
    if let Ok(store) = BrickStore::open(&dst) {
        return Ok(store);
    }
    convert_nifti(src, &dst, progress)
}
