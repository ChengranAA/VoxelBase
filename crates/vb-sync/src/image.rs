//! The shared image on a share (board ShareFlow 05, S2d): the sharer's
//! embedded server answers for it, a joiner without the file reads it
//! brick by brick as it is looked at.
//!
//! Only voxels, the grid's geometry, the labels when the share began and
//! the label table travel: no patient details, no paths.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use vb_core::{
    Affine, BRICK_SIZE, BRICK_VOXELS, BrickCoord, BrickGrid, BrickSource, Dims, IntensitySource,
    LabelSource, Voxel, Volume, level_dims,
};

use crate::protocol::{ImageWire, LabelBrick};

/// What a share serves for one room.
pub struct Offer {
    pub image: Arc<dyn BrickSource>,
    pub wire: ImageWire,
}

impl Offer {
    /// The image with its labels and table as they are now. `name` is
    /// what the joiner sees (a file name, no folders).
    pub fn new(
        name: &str,
        image: Arc<dyn BrickSource>,
        window: (f32, f32),
        labels: &dyn LabelSource,
        table: String,
    ) -> Self {
        let wire = ImageWire {
            name: name.to_string(),
            dims: image.base_dims().0,
            affine: image.base_affine().0,
            levels: image.level_count(),
            window,
            labels: label_bricks(labels),
            table,
            look: String::new(),
        };
        Self { image, wire }
    }

    /// Something given beyond the image (a layer, ShareFiles 02): its
    /// voxels only, no labels. `window` is its value range.
    pub fn item(
        name: &str,
        image: Arc<dyn BrickSource>,
        window: (f32, f32),
        look: String,
    ) -> Self {
        let wire = ImageWire {
            name: name.to_string(),
            dims: image.base_dims().0,
            affine: image.base_affine().0,
            levels: image.level_count(),
            window,
            labels: Vec::new(),
            table: String::new(),
            look,
        };
        Self { image, wire }
    }

    /// Whether `coord` is a brick of `level`.
    pub(crate) fn has(&self, level: u32, coord: [u32; 3]) -> bool {
        level < self.wire.levels && {
            let g = BrickGrid::new(level_dims(Dims(self.wire.dims), level));
            (0..3).all(|a| coord[a] < g.bricks[a])
        }
    }
}

/// The non-empty bricks of `labels`, run-length coded.
pub fn label_bricks(labels: &dyn LabelSource) -> Vec<LabelBrick> {
    let g = BrickGrid::new(labels.dims());
    let mut buf = vec![0u16; BRICK_VOXELS];
    let mut out = Vec::new();
    for z in 0..g.bricks[2] {
        for y in 0..g.bricks[1] {
            for x in 0..g.bricks[0] {
                let c = BrickCoord([x, y, z]);
                labels.copy_brick(c, &mut buf);
                if buf.iter().all(|&l| l == 0) {
                    continue;
                }
                let mut runs: Vec<(u16, u32)> = Vec::new();
                for &l in &buf {
                    match runs.last_mut() {
                        Some((v, n)) if *v == l => *n += 1,
                        _ => runs.push((l, 1)),
                    }
                }
                out.push(LabelBrick { coord: c.0, runs });
            }
        }
    }
    out
}

/// The labels a share began with, as a dense volume on the image grid.
pub fn labels_volume(wire: &ImageWire) -> Volume<u16> {
    let dims = Dims(wire.dims);
    let mut vol = Volume::filled(dims, Affine(wire.affine), 0u16);
    let s = BRICK_SIZE;
    for b in &wire.labels {
        let o = BrickCoord(b.coord).origin();
        let mut i = 0u32;
        for &(l, n) in &b.runs {
            if l != 0 {
                for k in i..i + n {
                    let v = [o[0] + k % s, o[1] + (k / s) % s, o[2] + k / (s * s)];
                    if v[0] < dims.0[0] && v[1] < dims.0[1] && v[2] < dims.0[2] {
                        vol.set(v, l);
                    }
                }
            }
            i += n;
        }
    }
    vol
}

type Key = (u32, [u32; 3]);

const BRICK_BYTES: u64 = (BRICK_VOXELS * 4) as u64;

/// The bricks kept, with when each was last read (board ShareFiles 01):
/// within `limit` bytes; the bricks read longest ago go first, never
/// those of `keep` (the coarsest level, every pixel's fallback).
struct Cache {
    map: HashMap<Key, (Arc<[f32]>, u64)>,
    tick: u64,
    limit: u64,
    keep: Option<u32>,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            tick: 0,
            limit: u64::MAX,
            keep: None,
        }
    }
}

impl Cache {
    fn bytes(&self) -> u64 {
        self.map.len() as u64 * BRICK_BYTES
    }

    fn contains(&self, k: &Key) -> bool {
        self.map.contains_key(k)
    }

    fn get(&mut self, k: &Key) -> Option<Arc<[f32]>> {
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(k).map(|(b, used)| {
            *used = t;
            b.clone()
        })
    }

    /// Down to nine tenths of the limit, the longest unread first.
    fn trim(&mut self) {
        if self.bytes() <= self.limit {
            return;
        }
        let target = self.limit / 10 * 9;
        let keep = self.keep;
        let mut old: Vec<(u64, Key)> = self
            .map
            .iter()
            .filter(|(k, _)| Some(k.0) != keep)
            .map(|(k, (_, t))| (*t, *k))
            .collect();
        old.sort_unstable();
        for (_, k) in old {
            if self.bytes() <= target {
                break;
            }
            self.map.remove(&k);
        }
    }
}

/// Bricks that came in on a client's connection.
#[derive(Default)]
pub(crate) struct Inbox {
    cache: Mutex<Cache>,
    arrived: Condvar,
}

impl Inbox {
    pub(crate) fn put(&self, level: u32, coord: [u32; 3], data: Vec<f32>) {
        if data.len() != BRICK_VOXELS {
            return;
        }
        let mut c = self.cache.lock().unwrap();
        c.tick += 1;
        let t = c.tick;
        c.map.insert((level, coord), (data.into(), t));
        c.trim();
        drop(c);
        self.arrived.notify_all();
    }
}

/// Asks the connection for bricks.
pub(crate) type Ask = Box<dyn Fn(u32, Vec<[u32; 3]>) + Send + Sync>;

/// A share's image read over the network: each brick is asked for the
/// first time it is needed and kept. A read waits for its brick (the
/// renderer reads on worker threads); one that never comes reads as zeros
/// and is asked for again next time.
pub struct RemoteImage {
    dims: Dims,
    affine: Affine,
    levels: u32,
    inbox: Arc<Inbox>,
    ask: Ask,
    asked: Mutex<HashMap<Key, Instant>>,
    /// How long one read waits.
    pub wait: Duration,
}

/// Ask again for a brick not here after this long (a lost connection
/// drops what was asked).
const ASK_AGAIN: Duration = Duration::from_secs(3);

impl RemoteImage {
    pub(crate) fn new(wire: &ImageWire, inbox: Arc<Inbox>, ask: Ask) -> Self {
        inbox.cache.lock().unwrap().keep = Some(wire.levels.max(1) - 1);
        Self {
            dims: Dims(wire.dims),
            affine: Affine(wire.affine),
            levels: wire.levels.max(1),
            inbox,
            ask,
            asked: Mutex::new(HashMap::new()),
            wait: Duration::from_secs(10),
        }
    }

    fn cached(&self, key: Key) -> Option<Arc<[f32]>> {
        self.inbox.cache.lock().unwrap().get(&key)
    }

    /// Keep at most `bytes` of bricks here (the coarsest level always).
    pub fn set_limit(&self, bytes: u64) {
        let mut c = self.inbox.cache.lock().unwrap();
        c.limit = bytes.max(BRICK_BYTES * 64);
        c.trim();
    }

    pub fn limit(&self) -> u64 {
        self.inbox.cache.lock().unwrap().limit
    }

    /// Bytes of bricks kept now.
    pub fn used(&self) -> u64 {
        self.inbox.cache.lock().unwrap().bytes()
    }

    /// Let go of every brick but the coarsest level's; they are asked for
    /// again when looked at.
    pub fn clear(&self) {
        let mut c = self.inbox.cache.lock().unwrap();
        let keep = c.keep;
        c.map.retain(|k, _| Some(k.0) == keep);
        drop(c);
        self.asked.lock().unwrap().clear();
    }

    /// Ask for the bricks of `keys` not here and not asked for lately.
    fn request(&self, level: u32, coords: impl IntoIterator<Item = [u32; 3]>) {
        let now = Instant::now();
        let have = self.inbox.cache.lock().unwrap();
        let mut asked = self.asked.lock().unwrap();
        let want: Vec<[u32; 3]> = coords
            .into_iter()
            .filter(|c| !have.contains(&(level, *c)))
            .filter(|c| {
                asked
                    .get(&(level, *c))
                    .is_none_or(|t| now.duration_since(*t) > ASK_AGAIN)
            })
            .collect();
        drop(have);
        for c in &want {
            asked.insert((level, *c), now);
        }
        drop(asked);
        for chunk in want.chunks(64) {
            (self.ask)(level, chunk.to_vec());
        }
    }

    fn grid(&self, level: u32) -> BrickGrid {
        BrickGrid::new(level_dims(self.dims, level))
    }

    fn all(&self, level: u32) -> Vec<[u32; 3]> {
        let g = self.grid(level);
        let mut v = Vec::with_capacity(g.brick_count());
        for z in 0..g.bricks[2] {
            for y in 0..g.bricks[1] {
                for x in 0..g.bricks[0] {
                    v.push([x, y, z]);
                }
            }
        }
        v
    }

    /// Fetch a whole level now (the coarsest, before the image is shown:
    /// it is every pixel's fallback). Whether it all arrived in `timeout`.
    pub fn fetch_level(&self, level: u32, timeout: Duration) -> bool {
        let all = self.all(level);
        let deadline = Instant::now() + timeout;
        loop {
            if self.wait_for(level, &all) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
        }
    }

    /// Ask for `coords` of `level` at once and wait (up to `wait`) until
    /// they are all here.
    fn wait_for(&self, level: u32, coords: &[[u32; 3]]) -> bool {
        let deadline = Instant::now() + self.wait;
        loop {
            self.request(level, coords.iter().copied());
            let have = self.inbox.cache.lock().unwrap();
            if coords.iter().all(|c| have.contains(&(level, *c))) {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let step = (deadline - now).min(Duration::from_millis(500));
            drop(self.inbox.arrived.wait_timeout(have, step).unwrap());
        }
    }

    /// The whole full-resolution image, fetched now (an item given whole,
    /// e.g. a layer); the bricks are let go once it is put together. None
    /// if it did not all arrive in `timeout`.
    pub fn whole(&self, timeout: Duration) -> Option<Volume<f32>> {
        // Room for every brick while it comes in.
        self.inbox.cache.lock().unwrap().limit = u64::MAX;
        if !self.fetch_level(0, timeout) {
            return None;
        }
        let mut vol = Volume::filled(self.dims, self.affine, 0f32);
        let s = BRICK_SIZE;
        let [nx, ny, nz] = self.dims.0;
        for c in self.all(0) {
            let b = self.cached((0, c))?;
            let o = BrickCoord(c).origin();
            for z in 0..s.min(nz.saturating_sub(o[2])) {
                for y in 0..s.min(ny.saturating_sub(o[1])) {
                    for x in 0..s.min(nx.saturating_sub(o[0])) {
                        let v = [o[0] + x, o[1] + y, o[2] + z];
                        vol.set(v, b[BrickCoord::local_index(v)]);
                    }
                }
            }
        }
        self.inbox.cache.lock().unwrap().map.clear();
        Some(vol)
    }

    /// Bricks here so far.
    pub fn bricks_here(&self) -> usize {
        self.inbox.cache.lock().unwrap().map.len()
    }

    fn read(&self, level: u32, c: [u32; 3]) -> Option<Arc<[f32]>> {
        let key = (level, c);
        if let Some(b) = self.cached(key) {
            return Some(b);
        }
        let deadline = Instant::now() + self.wait;
        loop {
            self.request(level, [c]);
            let mut have = self.inbox.cache.lock().unwrap();
            if let Some(b) = have.get(&key) {
                return Some(b);
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let step = (deadline - now).min(Duration::from_millis(500));
            drop(self.inbox.arrived.wait_timeout(have, step).unwrap());
        }
    }
}

impl BrickSource for RemoteImage {
    fn level_count(&self) -> u32 {
        self.levels
    }

    fn base_dims(&self) -> Dims {
        self.dims
    }

    fn base_affine(&self) -> Affine {
        self.affine
    }

    fn brick(&self, level: u32, c: BrickCoord) -> Arc<[f32]> {
        self.read(level, c.0)
            .unwrap_or_else(|| vec![0.0; BRICK_VOXELS].into())
    }
}

impl IntensitySource for RemoteImage {
    fn dims(&self) -> Dims {
        self.dims
    }

    fn affine(&self) -> Affine {
        self.affine
    }

    fn value(&self, v: Voxel) -> f32 {
        self.read(0, BrickCoord::of(v).0)
            .map_or(0.0, |b| b[BrickCoord::local_index(v)])
    }

    fn levels(&self) -> u32 {
        self.levels
    }

    fn level_value(&self, level: u32, v: Voxel) -> f32 {
        self.read(level, BrickCoord::of(v).0)
            .map_or(0.0, |b| b[BrickCoord::local_index(v)])
    }

    fn level_brick(&self, level: u32, c: BrickCoord) -> Option<Arc<[f32]>> {
        Some(BrickSource::brick(self, level, c))
    }

    fn prefetch(&self, lo: Voxel, hi: Voxel) {
        let (a, b) = (BrickCoord::of(lo).0, BrickCoord::of(hi).0);
        let mut want = Vec::new();
        for z in a[2]..=b[2] {
            for y in a[1]..=b[1] {
                for x in a[0]..=b[0] {
                    want.push([x, y, z]);
                }
            }
        }
        // More than half the limit would push out what it needs itself.
        if want.len() as u64 * BRICK_BYTES <= self.limit() / 2 {
            self.wait_for(0, &want);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_keeps_the_coarsest_level_and_what_was_read_last() {
        let wire = ImageWire {
            name: String::new(),
            dims: [64 * 32, 32, 32],
            affine: Affine::from_spacing([1.0; 3]).0,
            levels: 2,
            window: (0.0, 1.0),
            labels: Vec::new(),
            table: String::new(),
            look: String::new(),
        };
        let inbox = Arc::new(Inbox::default());
        let img = RemoteImage::new(&wire, inbox.clone(), Box::new(|_, _| {}));
        inbox.put(1, [0, 0, 0], vec![1.0; BRICK_VOXELS]);
        for x in 0..80 {
            inbox.put(0, [x % 64, 0, x / 64], vec![0.0; BRICK_VOXELS]);
        }
        // Read the oldest one again: it is the newest now.
        assert!(img.cached((0, [0, 0, 0])).is_some());
        img.set_limit(64 * BRICK_BYTES);
        assert!(img.used() <= 64 * BRICK_BYTES);
        assert!(img.cached((1, [0, 0, 0])).is_some(), "the coarsest level stays");
        assert!(img.cached((0, [0, 0, 0])).is_some(), "read last, kept");
        assert!(img.cached((0, [1, 0, 0])).is_none(), "read longest ago, let go");
        img.clear();
        assert_eq!(img.bricks_here(), 1);
    }

    #[test]
    fn labels_survive_the_trip() {
        let dims = Dims([40, 33, 5]);
        let mut vol = Volume::filled(dims, Affine::from_spacing([1.0; 3]), 0u16);
        vol.set([0, 0, 0], 3);
        vol.set([39, 32, 4], 7);
        for x in 5..20 {
            vol.set([x, 10, 2], 2);
        }
        let bricks = label_bricks(&vol);
        assert_eq!(bricks.len(), 2, "only non-empty bricks travel");
        let wire = ImageWire {
            name: "t1.nii.gz".into(),
            dims: dims.0,
            affine: Affine::from_spacing([1.0; 3]).0,
            levels: 1,
            window: (0.0, 1.0),
            labels: bricks,
            table: String::new(),
            look: String::new(),
        };
        assert_eq!(labels_volume(&wire).data, vol.data);
    }
}
