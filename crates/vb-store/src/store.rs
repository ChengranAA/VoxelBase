//! Reading a brick store.

use std::fs;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lru::LruCache;
use serde_json::Value;
use vb_core::{Affine, BRICK_SIZE, BRICK_VOXELS, BrickCoord, BrickGrid, Dims, Voxel};

use crate::{Result, StoreError};

type BrickCache = LruCache<(u32, BrickCoord), Arc<[f32]>>;

/// One resolution level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelInfo {
    pub dims: Dims,
    pub affine: Affine,
    pub grid: BrickGrid,
}

/// A converted volume on disk.
pub struct BrickStore {
    root: PathBuf,
    levels: Vec<LevelInfo>,
    window: (f32, f32),
    cache: Mutex<BrickCache>,
    /// Stored in shards of `SHARD_BRICKS`² bricks (stores converted
    /// before shards hold one file per brick).
    sharded: bool,
    shards: Mutex<std::collections::HashMap<(u32, BrickCoord), ShardIndex>>,
    /// Shard files kept open (read at an offset, never reopened per brick).
    files: Mutex<LruCache<(u32, BrickCoord), Arc<fs::File>>>,
}

/// Shard files kept open at once (well under the usual 256 descriptors).
const OPEN_SHARDS: usize = 64;

/// One all-zero brick, shared by every brick not stored.
fn zero_brick() -> Arc<[f32]> {
    static ZERO: std::sync::OnceLock<Arc<[f32]>> = std::sync::OnceLock::new();
    ZERO.get_or_init(|| vec![0.0; BRICK_VOXELS].into()).clone()
}

/// `buf.len()` bytes of `f` from `offset`, without moving a shared cursor.
fn read_at(f: &fs::File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_exact_at(f, buf, offset)
    }
    #[cfg(windows)]
    {
        let (mut done, mut buf) = (0u64, buf);
        while !buf.is_empty() {
            match std::os::windows::fs::FileExt::seek_read(f, buf, offset + done)? {
                0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                n => {
                    buf = &mut buf[n..];
                    done += n as u64;
                }
            }
        }
        Ok(())
    }
}

/// Bricks kept decompressed in memory (128 KiB each): 128 MiB. The GPU
/// pool holds what is on screen, so this only needs to cover the CPU's
/// working set (brushes, readouts, the CPU renderer). Override with
/// `VOXELBASE_BRICK_CACHE_MB`.
const DEFAULT_CACHE_BRICKS: usize = 1024;

fn cache_bricks() -> usize {
    std::env::var("VOXELBASE_BRICK_CACHE_MB")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .map_or(DEFAULT_CACHE_BRICKS, |mb| (mb * 8).max(16))
}

fn invalid(path: &Path, reason: impl Into<String>) -> StoreError {
    StoreError::Invalid {
        path: path.display().to_string(),
        reason: reason.into(),
    }
}

/// Bricks along x and y in one shard file (one brick deep in z).
pub(crate) const SHARD_BRICKS: u32 = 8;

/// Where a shard's bricks start and how long each is; `None` for a
/// shard not stored (all zero).
type ShardIndex = Option<Arc<[[u64; 2]]>>;

/// Path of chunk `c` of level `level` (a shard's coordinates in a sharded
/// store).
pub(crate) fn chunk_path(root: &Path, level: u32, c: BrickCoord) -> PathBuf {
    // Zarr default chunk key encoding, C order (z, y, x).
    root.join(level.to_string())
        .join("c")
        .join(c.0[2].to_string())
        .join(c.0[1].to_string())
        .join(c.0[0].to_string())
}

/// A compressed brick, decompressed straight into its final buffer.
pub(crate) fn decode_brick(bytes: &[u8]) -> std::io::Result<Arc<[f32]>> {
    thread_local! {
        static DECODER: std::cell::RefCell<Option<zstd::bulk::Decompressor<'static>>> =
            const { std::cell::RefCell::new(None) };
    }
    let out = Arc::<[f32]>::new_zeroed_slice(BRICK_VOXELS);
    // SAFETY: zeroed f32s are valid floats.
    let mut out = unsafe { out.assume_init() };
    let dst: &mut [f32] = Arc::get_mut(&mut out).expect("just made");
    let n = DECODER.with(|d| {
        let mut d = d.borrow_mut();
        if d.is_none() {
            *d = Some(zstd::bulk::Decompressor::new()?);
        }
        d.as_mut().unwrap().decompress_to_buffer(bytes, bytemuck_bytes(dst))
    })?;
    if n != BRICK_VOXELS * 4 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "chunk has wrong size",
        ));
    }
    if cfg!(target_endian = "big") {
        for x in dst.iter_mut() {
            *x = f32::from_bits(u32::from_le(x.to_bits()));
        }
    }
    Ok(out)
}

fn bytemuck_bytes(x: &mut [f32]) -> &mut [u8] {
    // SAFETY: any bytes are a valid f32 and the length is exact.
    unsafe { std::slice::from_raw_parts_mut(x.as_mut_ptr().cast::<u8>(), x.len() * 4) }
}

impl BrickStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        let meta: Value = serde_json::from_slice(&fs::read(root.join("zarr.json"))?)?;
        let vb = &meta["attributes"]["voxelbase"];
        if vb["complete"] != Value::Bool(true) {
            return Err(invalid(&root, "conversion did not complete"));
        }
        let affine = parse_affine(&vb["affine"]).ok_or_else(|| invalid(&root, "bad affine"))?;
        let n_levels = vb["levels"]
            .as_u64()
            .ok_or_else(|| invalid(&root, "missing levels"))? as u32;
        let mut levels = Vec::new();
        let mut sharded = false;
        for l in 0..n_levels {
            let arr: Value =
                serde_json::from_slice(&fs::read(root.join(l.to_string()).join("zarr.json"))?)?;
            if arr["codecs"][0]["name"] == "sharding_indexed" {
                let shard = &arr["chunk_grid"]["configuration"]["chunk_shape"];
                let k = (BRICK_SIZE * SHARD_BRICKS) as u64;
                if shard[0].as_u64() != Some(BRICK_SIZE as u64)
                    || shard[1].as_u64() != Some(k)
                    || shard[2].as_u64() != Some(k)
                {
                    return Err(invalid(&root, "unexpected shard shape"));
                }
                sharded = true;
            }
            let shape: Vec<u32> = arr["shape"]
                .as_array()
                .and_then(|s| s.iter().map(|x| x.as_u64().map(|v| v as u32)).collect())
                .ok_or_else(|| invalid(&root, "bad shape"))?;
            if shape.len() != 3 {
                return Err(invalid(&root, "expected a 3D array"));
            }
            let dims = Dims([shape[2], shape[1], shape[0]]);
            levels.push(LevelInfo {
                dims,
                affine: crate::level_affine(&affine, l),
                grid: BrickGrid::new(dims),
            });
        }
        let w = &vb["window"];
        let window = (
            w[0].as_f64().unwrap_or(0.0) as f32,
            w[1].as_f64().unwrap_or(1.0) as f32,
        );
        Ok(Self {
            root,
            levels,
            window,
            cache: Mutex::new(LruCache::new(NonZeroUsize::new(cache_bricks()).unwrap())),
            sharded,
            shards: Mutex::new(std::collections::HashMap::new()),
            files: Mutex::new(LruCache::new(NonZeroUsize::new(OPEN_SHARDS).unwrap())),
        })
    }

    /// The index of the shard holding brick `c` (read once, then kept:
    /// 1 KiB a shard).
    fn shard_index(&self, level: u32, shard: BrickCoord) -> Result<ShardIndex> {
        if let Some(i) = self.shards.lock().unwrap().get(&(level, shard)) {
            return Ok(i.clone());
        }
        let n = (SHARD_BRICKS * SHARD_BRICKS) as usize;
        let index = match fs::File::open(chunk_path(&self.root, level, shard)) {
            Ok(mut f) => {
                use std::io::{Read, Seek, SeekFrom};
                f.seek(SeekFrom::End(-(16 * n as i64)))?;
                let mut b = vec![0u8; 16 * n];
                f.read_exact(&mut b)?;
                let words: Vec<u64> = b
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|w| u64::from_le_bytes(*w))
                    .collect();
                Some(words.as_chunks::<2>().0.to_vec().into())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        self.shards.lock().unwrap().insert((level, shard), index.clone());
        Ok(index)
    }

    /// The compressed bytes of brick `c`, `None` when it is all zero.
    fn chunk_bytes(&self, level: u32, c: BrickCoord) -> Result<Option<Vec<u8>>> {
        if !self.sharded {
            return match fs::read(chunk_path(&self.root, level, c)) {
                Ok(b) => Ok(Some(b)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            };
        }
        let k = SHARD_BRICKS;
        let shard = BrickCoord([c.0[0] / k, c.0[1] / k, c.0[2]]);
        let Some(index) = self.shard_index(level, shard)? else {
            return Ok(None);
        };
        let [offset, len] = index[((c.0[0] % k) + k * (c.0[1] % k)) as usize];
        if offset == u64::MAX {
            return Ok(None);
        }
        let key = (level, shard);
        let cached = self.files.lock().unwrap().get(&key).cloned();
        let f = match cached {
            Some(f) => f,
            None => {
                let f = Arc::new(fs::File::open(chunk_path(&self.root, level, shard))?);
                self.files.lock().unwrap().put(key, f.clone());
                f
            }
        };
        let mut b = vec![0u8; len as usize];
        read_at(&f, &mut b, offset)?;
        Ok(Some(b))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn levels(&self) -> &[LevelInfo] {
        &self.levels
    }

    /// Full-resolution level.
    pub fn base(&self) -> &LevelInfo {
        &self.levels[0]
    }

    /// 0.5–99.5 percentile window estimated during conversion.
    pub fn window(&self) -> (f32, f32) {
        self.window
    }

    /// Read one brick (decompressed, cached). Missing chunks are all zero.
    pub fn read_brick(&self, level: u32, c: BrickCoord) -> Result<Arc<[f32]>> {
        if let Some(b) = self.cache.lock().unwrap().get(&(level, c)) {
            return Ok(b.clone());
        }
        let data = self.stored_brick(level, c)?.unwrap_or_else(zero_brick);
        self.cache.lock().unwrap().put((level, c), data.clone());
        Ok(data)
    }

    /// Brick `c` as stored: `None` when it is all zero (not kept on disk).
    /// Not cached: for a reader that keeps bricks itself (the GPU).
    pub fn stored_brick(&self, level: u32, c: BrickCoord) -> Result<Option<Arc<[f32]>>> {
        if let Some(b) = self.cache.lock().unwrap().get(&(level, c)) {
            return Ok(Some(b.clone()));
        }
        match self.chunk_bytes(level, c)? {
            Some(bytes) => Ok(Some(decode_brick(&bytes)?)),
            None => Ok(None),
        }
    }

    /// Single voxel. Reads (and caches) its brick; prefer [`BrickStore::read_brick`] in loops.
    pub fn value(&self, level: u32, v: Voxel) -> f32 {
        match self.read_brick(level, BrickCoord::of(v)) {
            Ok(b) => b[BrickCoord::local_index(v)],
            Err(_) => f32::NAN,
        }
    }

    /// Whole level as a dense array (for small levels, tests, export).
    pub fn read_level(&self, level: u32) -> Result<vb_core::Volume<f32>> {
        let info = self.levels[level as usize];
        let mut out = vb_core::Volume::filled(info.dims, info.affine, 0f32);
        let [gx, gy, gz] = info.grid.bricks;
        let s = BRICK_SIZE;
        for bz in 0..gz {
            for by in 0..gy {
                for bx in 0..gx {
                    let c = BrickCoord([bx, by, bz]);
                    let b = self.read_brick(level, c)?;
                    let o = c.origin();
                    for z in 0..s.min(info.dims.0[2] - o[2]) {
                        for y in 0..s.min(info.dims.0[1] - o[1]) {
                            for x in 0..s.min(info.dims.0[0] - o[0]) {
                                out.set(
                                    [o[0] + x, o[1] + y, o[2] + z],
                                    b[(x + s * (y + s * z)) as usize],
                                );
                            }
                        }
                    }
                }
            }
        }
        Ok(out)
    }
}

impl vb_core::BrickSource for BrickStore {
    fn level_count(&self) -> u32 {
        self.levels.len() as u32
    }

    fn base_dims(&self) -> Dims {
        self.levels[0].dims
    }

    fn base_affine(&self) -> Affine {
        self.levels[0].affine
    }

    /// I/O errors read as zeros (logged): a damaged chunk must not crash rendering.
    fn brick(&self, level: u32, c: BrickCoord) -> Arc<[f32]> {
        self.read_brick(level, c).unwrap_or_else(|e| {
            eprintln!("vb-store: brick {level}/{:?}: {e}", c.0);
            zero_brick()
        })
    }

    fn stored_brick(&self, level: u32, c: BrickCoord) -> Option<Arc<[f32]>> {
        BrickStore::stored_brick(self, level, c).unwrap_or_else(|e| {
            eprintln!("vb-store: brick {level}/{:?}: {e}", c.0);
            None
        })
    }
}

impl vb_core::IntensitySource for BrickStore {
    fn dims(&self) -> Dims {
        self.levels[0].dims
    }

    fn affine(&self) -> Affine {
        self.levels[0].affine
    }

    fn value(&self, v: Voxel) -> f32 {
        BrickStore::value(self, 0, v)
    }

    fn levels(&self) -> u32 {
        self.levels.len() as u32
    }

    fn level_value(&self, level: u32, v: Voxel) -> f32 {
        BrickStore::value(self, level, v)
    }

    fn level_brick(&self, level: u32, c: BrickCoord) -> Option<Arc<[f32]>> {
        Some(vb_core::BrickSource::brick(self, level, c))
    }
}

fn parse_affine(v: &Value) -> Option<Affine> {
    let rows = v.as_array()?;
    let mut a = Affine::IDENTITY;
    for (r, row) in rows.iter().take(4).enumerate() {
        for (c, x) in row.as_array()?.iter().take(4).enumerate() {
            a.0[r][c] = x.as_f64()?;
        }
    }
    Some(a)
}
