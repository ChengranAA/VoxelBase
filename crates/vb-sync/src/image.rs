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
    Affine, BRICK_SIZE, BRICK_VOXELS, BrickCoord, BrickGrid, BrickSource, BrickType, Dims,
    Encoding, IntensitySource, LabelSource, Voxel, Volume, level_dims,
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
            encoding: wire_encoding(&*image),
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
            encoding: wire_encoding(&*image),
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
                if labels.known_empty(c) {
                    continue;
                }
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

/// The labels a share began with, brick by brick (for
/// [`LabelVolume::from_bricks`](vb_seg::LabelVolume::from_bricks)).
pub fn wire_bricks(wire: &ImageWire) -> impl Iterator<Item = (BrickCoord, Vec<u16>)> + '_ {
    wire.labels.iter().map(|b| {
        let mut out = Vec::with_capacity(BRICK_VOXELS);
        for &(l, n) in &b.runs {
            let n = (n as usize).min(BRICK_VOXELS - out.len());
            out.extend(std::iter::repeat_n(l, n));
        }
        out.resize(BRICK_VOXELS, 0);
        (BrickCoord(b.coord), out)
    })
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

/// A brick as kept: raw elements of the image's type (native order), or
/// None when all zero.
type Raw = Option<Arc<[u8]>>;

/// The element type `ImageWire::encoding` names.
fn brick_type(code: u8) -> BrickType {
    match code {
        0 => BrickType::U8,
        1 => BrickType::I8,
        2 => BrickType::U16,
        3 => BrickType::I16,
        _ => BrickType::F32,
    }
}

fn type_code(ty: BrickType) -> u8 {
    match ty {
        BrickType::U8 => 0,
        BrickType::I8 => 1,
        BrickType::U16 => 2,
        BrickType::I16 => 3,
        BrickType::F32 => 4,
    }
}

/// `image`'s encoding for the wire.
fn wire_encoding(image: &dyn BrickSource) -> (u8, f32, f32) {
    let e = image.encoding();
    (type_code(e.ty), e.slope, e.inter)
}

/// The bricks kept, with when each was last read (board ShareFiles 01):
/// within `limit` bytes; the bricks read longest ago go first, never
/// those of `keep` (the coarsest level, every pixel's fallback).
struct Cache {
    map: HashMap<Key, (Raw, u64)>,
    tick: u64,
    limit: u64,
    keep: Option<u32>,
    /// The bricks' element type (set when the image is known).
    ty: BrickType,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            tick: 0,
            limit: u64::MAX,
            keep: None,
            ty: BrickType::F32,
        }
    }
}

impl Cache {
    fn brick_bytes(&self) -> u64 {
        self.ty.brick_bytes() as u64
    }

    fn bytes(&self) -> u64 {
        self.map.len() as u64 * self.brick_bytes()
    }

    fn contains(&self, k: &Key) -> bool {
        self.map.contains_key(k)
    }

    fn get(&mut self, k: &Key) -> Option<Raw> {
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
    /// A brick as it came: packed (`vb_store::codec::pack`), empty when
    /// all zero. One that does not unpack is dropped (asked again later).
    pub(crate) fn put(&self, level: u32, coord: [u32; 3], data: Vec<u8>) {
        let ty = self.cache.lock().unwrap().ty;
        let raw = if data.is_empty() {
            None
        } else {
            let filter = vb_store::codec::Filter::for_type(ty);
            match vb_store::codec::unpack(&data, ty, filter) {
                Ok(r) => Some(r),
                Err(_) => return,
            }
        };
        self.put_raw(level, coord, raw);
    }

    fn put_raw(&self, level: u32, coord: [u32; 3], raw: Raw) {
        let mut c = self.cache.lock().unwrap();
        if raw.as_ref().is_some_and(|r| r.len() != c.ty.brick_bytes()) {
            return;
        }
        c.tick += 1;
        let t = c.tick;
        c.map.insert((level, coord), (raw, t));
        c.trim();
        drop(c);
        self.arrived.notify_all();
    }
}

/// Asks the connection for bricks.
pub(crate) type Ask = Box<dyn Fn(u32, Vec<[u32; 3]>) + Send + Sync>;

/// A share's image read over the network: each brick is asked for the
/// first time it is needed and kept, in the image's own element type. A
/// read waits for its brick (the renderer reads on worker threads, and
/// says beforehand what it will read, so a screenful is asked for at
/// once); one that never comes reads as zeros and is asked for again next
/// time.
pub struct RemoteImage {
    dims: Dims,
    affine: Affine,
    levels: u32,
    encoding: Encoding,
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
        let (ty, slope, inter) = wire.encoding;
        let encoding = Encoding {
            ty: brick_type(ty),
            slope,
            inter,
        };
        {
            let mut c = inbox.cache.lock().unwrap();
            c.keep = Some(wire.levels.max(1) - 1);
            c.ty = encoding.ty;
        }
        Self {
            dims: Dims(wire.dims),
            affine: Affine(wire.affine),
            levels: wire.levels.max(1),
            encoding,
            inbox,
            ask,
            asked: Mutex::new(HashMap::new()),
            wait: Duration::from_secs(10),
        }
    }

    fn cached(&self, key: Key) -> Option<Raw> {
        self.inbox.cache.lock().unwrap().get(&key)
    }

    fn brick_bytes(&self) -> u64 {
        self.encoding.ty.brick_bytes() as u64
    }

    /// Keep at most `bytes` of bricks here (the coarsest level always).
    pub fn set_limit(&self, bytes: u64) {
        let mut c = self.inbox.cache.lock().unwrap();
        c.limit = bytes.max(c.brick_bytes() * 64);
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

    /// Values of a kept brick.
    fn values(&self, raw: &Raw) -> Arc<[f32]> {
        match raw {
            Some(r) => {
                let mut out = vec![0f32; BRICK_VOXELS];
                self.encoding.decode(r, &mut out);
                out.into()
            }
            None => vec![self.encoding.blank(); BRICK_VOXELS].into(),
        }
    }

    /// The value of element `i` of a kept brick.
    fn value_at(&self, raw: &Raw, i: usize) -> f32 {
        let Some(r) = raw else {
            return self.encoding.blank();
        };
        let n = self.encoding.ty.size();
        let mut one = [0f32; 1];
        self.encoding.decode(&r[i * n..(i + 1) * n], &mut one);
        one[0]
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
            let b = self.values(&self.cached((0, c))?);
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

    fn read(&self, level: u32, c: [u32; 3]) -> Option<Raw> {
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
        self.values(&self.read(level, c.0).flatten())
    }

    fn encoding(&self) -> Encoding {
        self.encoding
    }

    fn raw_brick(&self, level: u32, c: BrickCoord) -> Option<Arc<[u8]>> {
        // One that never came reads as zeros (and is asked for again).
        self.read(level, c.0).flatten()
    }

    fn want(&self, keys: &[(u32, BrickCoord)]) {
        // A screenful in one go (per level, in the order given), not one
        // round trip per brick as the workers get to each.
        let mut levels: Vec<u32> = keys.iter().map(|k| k.0).collect();
        levels.dedup();
        levels.sort_unstable();
        levels.dedup();
        for l in levels {
            self.request(l, keys.iter().filter(|k| k.0 == l).map(|k| k.1.0));
        }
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
        self.level_value(0, v)
    }

    fn levels(&self) -> u32 {
        self.levels
    }

    fn level_value(&self, level: u32, v: Voxel) -> f32 {
        self.read(level, BrickCoord::of(v).0)
            .map_or(0.0, |b| self.value_at(&b, BrickCoord::local_index(v)))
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
        if want.len() as u64 * self.brick_bytes() <= self.limit() / 2 {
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
            encoding: (4, 1.0, 0.0),
        };
        let inbox = Arc::new(Inbox::default());
        let img = RemoteImage::new(&wire, inbox.clone(), Box::new(|_, _| {}));
        let ones: Vec<u8> = [1f32; BRICK_VOXELS].iter().flat_map(|v| v.to_ne_bytes()).collect();
        inbox.put_raw(1, [0, 0, 0], Some(ones.into()));
        for x in 0..80 {
            inbox.put(0, [x % 64, 0, x / 64], Vec::new());
        }
        // Read the oldest one again: it is the newest now.
        assert!(img.cached((0, [0, 0, 0])).is_some());
        let brick = (BRICK_VOXELS * 4) as u64;
        img.set_limit(64 * brick);
        assert!(img.used() <= 64 * brick);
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
            encoding: (4, 1.0, 0.0),
        };
        assert_eq!(labels_volume(&wire).data, vol.data);
    }
}
