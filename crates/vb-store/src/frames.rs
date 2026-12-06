//! The frames of a 4D run, brick by brick: each frame is cut into the
//! same 32³ bricks as a 3D store and each brick packed on its own
//! ([`codec::pack`]), so a frame and a voxel's time course both read only
//! what they need. Each frame takes the narrowest type its values fit
//! (16-bit runs saved as float become 16 bits again); bricks of zeros are
//! not stored.
//!
//! Files in the run's directory: `frames.bin` (the packed bricks, frame
//! after frame), `frames.idx` (offset and length of every brick, `u64`
//! little-endian; length 0: not stored) and `frames.json` (grid, frame
//! count, type of each frame).

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::{Arc, Mutex};

use lru::LruCache;
use rayon::prelude::*;
use serde_json::json;
use vb_core::{BRICK_SIZE, BRICK_VOXELS, BrickCoord, BrickGrid, BrickType, Dims, Encoding, Voxel};

use crate::codec::{self, Filter};

/// The narrowest type that holds every value of `v` exactly.
fn narrowest(v: &[f32]) -> BrickType {
    let (whole, lo, hi) = v
        .par_iter()
        .fold(
            || (true, f32::INFINITY, f32::NEG_INFINITY),
            |(w, lo, hi), &x| (w && x.fract() == 0.0, lo.min(x), hi.max(x)),
        )
        .reduce(
            || (true, f32::INFINITY, f32::NEG_INFINITY),
            |a, b| (a.0 && b.0, a.1.min(b.1), a.2.max(b.2)),
        );
    if !whole {
        BrickType::F32
    } else if lo >= 0.0 && hi <= 255.0 {
        BrickType::U8
    } else if lo >= 0.0 && hi <= 65535.0 {
        BrickType::U16
    } else if lo >= -32768.0 && hi <= 32767.0 {
        BrickType::I16
    } else {
        BrickType::F32
    }
}

/// Elements of brick `c` of a frame on grid `dims`, little-endian `ty`.
fn cut(frame: &[f32], dims: Dims, c: BrickCoord, ty: BrickType, out: &mut Vec<u8>) {
    let s = BRICK_SIZE as usize;
    let [nx, ny, nz] = dims.0.map(|d| d as usize);
    let o = c.origin().map(|v| v as usize);
    out.clear();
    out.resize(ty.brick_bytes(), 0);
    let size = ty.size();
    let w = s.min(nx - o[0]);
    for z in 0..s.min(nz - o[2]) {
        for y in 0..s.min(ny - o[1]) {
            let at = o[0] + nx * (o[1] + y + ny * (o[2] + z));
            ty.encode_le(&frame[at..][..w], &mut out[size * s * (y + s * z)..][..size * w]);
        }
    }
}

/// Writes the frames of a run in order.
pub struct FrameWriter {
    dir: std::path::PathBuf,
    dims: Dims,
    grid: BrickGrid,
    out: BufWriter<File>,
    at: u64,
    index: Vec<[u64; 2]>,
    types: Vec<BrickType>,
}

impl FrameWriter {
    pub fn create(dir: &Path, dims: Dims) -> std::io::Result<Self> {
        Ok(Self {
            dir: dir.to_path_buf(),
            dims,
            grid: BrickGrid::new(dims),
            out: BufWriter::with_capacity(4 << 20, File::create(dir.join("frames.bin"))?),
            at: 0,
            index: Vec::new(),
            types: Vec::new(),
        })
    }

    /// Add the next frame (`dims.len()` values).
    pub fn push(&mut self, frame: &[f32]) -> std::io::Result<()> {
        if frame.len() != self.dims.len() {
            return Err(std::io::Error::other("frame size differs"));
        }
        let ty = narrowest(frame);
        let [gx, gy, gz] = self.grid.bricks;
        let packed: Vec<Option<Vec<u8>>> = (0..gx * gy * gz)
            .into_par_iter()
            .map_init(Vec::new, |raw, i| {
                let c = BrickCoord([i % gx, (i / gx) % gy, i / (gx * gy)]);
                cut(frame, self.dims, c, ty, raw);
                codec::pack(ty, raw)
            })
            .collect::<std::io::Result<_>>()?;
        for p in packed {
            match p {
                Some(b) => {
                    self.out.write_all(&b)?;
                    self.index.push([self.at, b.len() as u64]);
                    self.at += b.len() as u64;
                }
                None => self.index.push([0, 0]),
            }
        }
        self.types.push(ty);
        Ok(())
    }

    /// Write the index and description; the frames can be read after this.
    pub fn finish(mut self) -> std::io::Result<()> {
        self.out.flush()?;
        let mut idx = Vec::with_capacity(16 * self.index.len());
        for e in &self.index {
            idx.extend_from_slice(&e[0].to_le_bytes());
            idx.extend_from_slice(&e[1].to_le_bytes());
        }
        fs::write(self.dir.join("frames.idx"), idx)?;
        let meta = json!({
            "dims": self.dims.0,
            "frames": self.types.len(),
            "types": self.types.iter().map(|t| t.zarr_name()).collect::<Vec<_>>(),
            "filters": self.types.iter().map(|&t| Filter::for_type(t).name()).collect::<Vec<_>>(),
        });
        fs::write(self.dir.join("frames.json"), serde_json::to_vec(&meta)?)?;
        Ok(())
    }
}

/// Decoded bricks kept for time courses (f32, 128 KiB each): 64 MiB, a
/// course of 512 frames.
const COURSE_BRICKS: usize = 512;

/// Reads the frames written by [`FrameWriter`].
pub struct FrameStore {
    file: File,
    dims: Dims,
    grid: BrickGrid,
    index: Vec<[u64; 2]>,
    types: Vec<BrickType>,
    /// How each frame's bricks were filtered.
    filters: Vec<Filter>,
    cache: Mutex<Courses>,
}

/// Decoded bricks by frame and brick.
type Courses = LruCache<(usize, BrickCoord), Arc<[f32]>>;

impl FrameStore {
    /// `None` when `dir` holds no finished frames.
    pub fn open(dir: &Path) -> std::io::Result<Option<Self>> {
        let Ok(meta) = fs::read(dir.join("frames.json")) else {
            return Ok(None);
        };
        let bad = |w: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("frames.json: {w}"));
        let meta: serde_json::Value = serde_json::from_slice(&meta)?;
        let d: Vec<u32> = meta["dims"]
            .as_array()
            .and_then(|a| a.iter().map(|v| v.as_u64().map(|v| v as u32)).collect())
            .ok_or_else(|| bad("dims"))?;
        let dims = Dims([d[0], d[1], d[2]]);
        let types: Vec<BrickType> = meta["types"]
            .as_array()
            .and_then(|a| a.iter().map(|v| v.as_str().and_then(BrickType::from_zarr_name)).collect())
            .ok_or_else(|| bad("types"))?;
        let filters: Vec<Filter> = match meta["filters"].as_array() {
            Some(a) => a
                .iter()
                .map(|v| v.as_str().and_then(Filter::from_name))
                .collect::<Option<_>>()
                .ok_or_else(|| bad("filters"))?,
            None => types.iter().map(|&t| Filter::for_type(t)).collect(),
        };
        if filters.len() != types.len() {
            return Err(bad("filters"));
        }
        let idx = fs::read(dir.join("frames.idx"))?;
        let words: Vec<u64> = idx.as_chunks::<8>().0.iter().map(|w| u64::from_le_bytes(*w)).collect();
        let index: Vec<[u64; 2]> = words.as_chunks::<2>().0.to_vec();
        let grid = BrickGrid::new(dims);
        let [gx, gy, gz] = grid.bricks;
        if index.len() != types.len() * (gx * gy * gz) as usize {
            return Err(bad("index does not match"));
        }
        Ok(Some(Self {
            file: File::open(dir.join("frames.bin"))?,
            dims,
            grid,
            index,
            types,
            filters,
            cache: Mutex::new(LruCache::new(NonZeroUsize::new(COURSE_BRICKS).unwrap())),
        }))
    }

    pub fn frames(&self) -> usize {
        self.types.len()
    }

    pub fn dims(&self) -> Dims {
        self.dims
    }

    fn brick_index(&self, c: BrickCoord) -> usize {
        let [gx, gy, _] = self.grid.bricks;
        (c.0[0] + gx * (c.0[1] + gy * c.0[2])) as usize
    }

    /// Brick `c` of frame `t` as values (zeros when not stored).
    fn brick(&self, t: usize, c: BrickCoord) -> std::io::Result<Arc<[f32]>> {
        let [gx, gy, gz] = self.grid.bricks;
        let [at, len] = self.index[t * (gx * gy * gz) as usize + self.brick_index(c)];
        if len == 0 {
            return Ok(vec![0f32; BRICK_VOXELS].into());
        }
        let mut b = vec![0u8; len as usize];
        read_at(&self.file, &mut b, at)?;
        let ty = self.types[t];
        let raw = codec::unpack(&b, ty, self.filters[t])?;
        let mut v = vec![0f32; BRICK_VOXELS];
        Encoding { ty, slope: 1.0, inter: 0.0 }.decode(&raw, &mut v);
        Ok(v.into())
    }

    /// Frame `t`, `dims.len()` values (x fastest).
    pub fn frame(&self, t: usize) -> std::io::Result<Vec<f32>> {
        let t = t.min(self.frames().saturating_sub(1));
        let [nx, ny, nz] = self.dims.0.map(|d| d as usize);
        let [gx, gy, gz] = self.grid.bricks;
        let s = BRICK_SIZE as usize;
        let bricks: Vec<(BrickCoord, Arc<[f32]>)> = (0..gx * gy * gz)
            .into_par_iter()
            .map(|i| {
                let c = BrickCoord([i % gx, (i / gx) % gy, i / (gx * gy)]);
                self.brick(t, c).map(|b| (c, b))
            })
            .collect::<std::io::Result<_>>()?;
        let mut out = vec![0f32; nx * ny * nz];
        for (c, b) in bricks {
            let o = c.origin().map(|v| v as usize);
            let w = s.min(nx - o[0]);
            for z in 0..s.min(nz - o[2]) {
                for y in 0..s.min(ny - o[1]) {
                    let at = o[0] + nx * (o[1] + y + ny * (o[2] + z));
                    out[at..][..w].copy_from_slice(&b[s * (y + s * z)..][..w]);
                }
            }
        }
        Ok(out)
    }

    /// The values of `voxels` over time: `[voxel][frame]`. Each brick of
    /// each frame is read once however many of the voxels are in it.
    pub fn time_courses(&self, voxels: &[Voxel]) -> std::io::Result<Vec<Vec<f32>>> {
        let mut bricks: Vec<BrickCoord> = voxels.iter().map(|&v| BrickCoord::of(v)).collect();
        bricks.sort_by_key(|c| self.brick_index(*c));
        bricks.dedup();
        let n = self.frames();
        // [frame][brick] → values, frames in parallel.
        let per_frame: Vec<Vec<Arc<[f32]>>> = (0..n)
            .into_par_iter()
            .map(|t| {
                bricks
                    .iter()
                    .map(|&c| {
                        if let Some(b) = self.cache.lock().unwrap().get(&(t, c)) {
                            return Ok(b.clone());
                        }
                        let b = self.brick(t, c)?;
                        // A few voxels (a crosshair, a seed): keep their
                        // bricks for the next look nearby.
                        if bricks.len() * n <= COURSE_BRICKS {
                            self.cache.lock().unwrap().put((t, c), b.clone());
                        }
                        Ok(b)
                    })
                    .collect::<std::io::Result<Vec<_>>>()
            })
            .collect::<std::io::Result<_>>()?;
        Ok(voxels
            .iter()
            .map(|&v| {
                let k = bricks.binary_search_by_key(&self.brick_index(BrickCoord::of(v)), |c| self.brick_index(*c)).unwrap();
                let i = BrickCoord::local_index(v);
                per_frame.iter().map(|f| f[k][i]).collect()
            })
            .collect())
    }
}

/// `buf.len()` bytes of `f` from `offset`, without a shared cursor.
fn read_at(f: &File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_courses_come_back_exactly() {
        let dir = std::env::temp_dir().join(format!("vb-frames-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let dims = Dims([37, 33, 35]);
        let n = dims.len();
        // A 16-bit frame, a float frame, a negative frame, a zero frame.
        let frames: Vec<Vec<f32>> = vec![
            (0..n).map(|i| (i % 3001) as f32).collect(),
            (0..n).map(|i| i as f32 * 0.37).collect(),
            (0..n).map(|i| (i % 701) as f32 - 350.0).collect(),
            vec![0.0; n],
        ];
        let mut w = FrameWriter::create(&dir, dims).unwrap();
        for f in &frames {
            w.push(f).unwrap();
        }
        w.finish().unwrap();
        let s = FrameStore::open(&dir).unwrap().unwrap();
        assert_eq!(s.types, [BrickType::U16, BrickType::F32, BrickType::I16, BrickType::U8]);
        for (t, f) in frames.iter().enumerate() {
            assert_eq!(&s.frame(t).unwrap(), f);
        }
        let vs = [[0, 0, 0], [36, 32, 34], [5, 32, 17], [33, 1, 2]];
        let tc = s.time_courses(&vs).unwrap();
        for (k, v) in vs.iter().enumerate() {
            let i = v[0] as usize + 37 * (v[1] as usize + 33 * v[2] as usize);
            assert_eq!(tc[k], frames.iter().map(|f| f[i]).collect::<Vec<_>>());
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
