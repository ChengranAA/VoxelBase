//! Sparse, bricked label volume with per-voxel last-writer-wins merge.

use std::collections::{BTreeSet, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

use vb_core::{Affine, BRICK_SIZE, BRICK_VOXELS, BrickCoord, BrickGrid, Dims, LabelSource, Volume, Voxel};

use crate::op::{AuthorId, OpId, StrokeOp};

struct Brick {
    labels: Box<[u16]>,
    /// Index into `LabelVolume::ops` of the op that last wrote each voxel.
    owner: Box<[u32]>,
}

impl Brick {
    fn empty() -> Self {
        Self {
            labels: vec![0; BRICK_VOXELS].into_boxed_slice(),
            owner: vec![0; BRICK_VOXELS].into_boxed_slice(),
        }
    }
}

/// Writes that revert an op, and per voxel the op whose value they restore.
pub type RevertWrites = (Vec<(Voxel, u16)>, VoxelLog<OpId>);

/// A map keyed by voxel with a fast multiplicative hash: a 3D stroke at
/// 100 µm logs tens of millions of voxels for undo, and the default
/// SipHash made lifting the pen stall for seconds.
pub type VoxelMap<V> = HashMap<Voxel, V, BuildHasherDefault<VoxelHasher>>;

/// The hasher of [`VoxelMap`] (FxHash's mixing; not for untrusted keys).
#[derive(Default, Clone, Copy)]
pub struct VoxelHasher(u64);

impl VoxelHasher {
    fn add(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0xf135_7aea_2e62_a9c5);
    }
}

impl Hasher for VoxelHasher {
    fn finish(&self) -> u64 {
        self.0.rotate_left(26)
    }
    fn write(&mut self, bytes: &[u8]) {
        // A voxel's three u32 arrive as one 12-byte slice.
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            self.add(u64::from_le_bytes(*w));
        }
        for &b in rest {
            self.add(u64::from(b));
        }
    }
    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
}

/// What a tracked op overwrote at one voxel, for undo.
#[derive(Debug, Clone, Copy)]
struct Prev {
    label: u16,
    owner: u32,
}

/// Values at voxels, kept brick by brick (a bit and a slot a voxel): what
/// a tracked op overwrote, or whom an undo gave voxels back to. A 3D
/// stroke at 100 µm writes tens of millions of voxels, and a map entry
/// per voxel made lifting the pen take seconds (and gigabytes).
#[derive(Clone)]
pub struct VoxelLog<T> {
    bricks: Vec<(BrickCoord, LogBrick<T>)>,
    index: HashMap<BrickCoord, usize, BuildHasherDefault<VoxelHasher>>,
    /// The brick the last voxel fell in (writes come brick by brick).
    last: Option<(BrickCoord, usize)>,
}

#[derive(Clone)]
struct LogBrick<T> {
    /// One bit a voxel: logged.
    set: Box<[u64]>,
    vals: Box<[T]>,
}

impl<T> Default for VoxelLog<T> {
    fn default() -> Self {
        Self { bricks: Vec::new(), index: HashMap::default(), last: None }
    }
}

impl<T: Copy> VoxelLog<T> {
    fn slot(&self, c: BrickCoord) -> Option<usize> {
        match self.last {
            Some((l, i)) if l == c => Some(i),
            _ => self.index.get(&c).copied(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bricks.is_empty()
    }

    /// Keep `val` at `v` unless something is kept there already (the
    /// first write of an op is what undo goes back to).
    pub fn keep(&mut self, v: Voxel, val: T) {
        let c = BrickCoord::of(v);
        let i = match self.slot(c) {
            Some(i) => i,
            None => {
                self.bricks.push((
                    c,
                    LogBrick {
                        set: vec![0; BRICK_VOXELS / 64].into_boxed_slice(),
                        vals: vec![val; BRICK_VOXELS].into_boxed_slice(),
                    },
                ));
                self.index.insert(c, self.bricks.len() - 1);
                self.bricks.len() - 1
            }
        };
        self.last = Some((c, i));
        let b = &mut self.bricks[i].1;
        let li = BrickCoord::local_index(v);
        if b.set[li / 64] >> (li % 64) & 1 == 0 {
            b.set[li / 64] |= 1 << (li % 64);
            b.vals[li] = val;
        }
    }

    pub fn get(&self, v: Voxel) -> Option<&T> {
        let b = &self.bricks[self.slot(BrickCoord::of(v))?].1;
        let li = BrickCoord::local_index(v);
        (b.set[li / 64] >> (li % 64) & 1 == 1).then(|| &b.vals[li])
    }

    pub fn get_mut(&mut self, v: Voxel) -> Option<&mut T> {
        let i = self.slot(BrickCoord::of(v))?;
        let b = &mut self.bricks[i].1;
        let li = BrickCoord::local_index(v);
        (b.set[li / 64] >> (li % 64) & 1 == 1).then(move || &mut b.vals[li])
    }

    /// Every kept voxel, bricks in (z, y, x) order, x fastest inside.
    pub fn for_each(mut self, mut f: impl FnMut(Voxel, T)) {
        self.bricks.sort_unstable_by_key(|(c, _)| (c.0[2], c.0[1], c.0[0]));
        let s = BRICK_SIZE as usize;
        for (c, b) in self.bricks {
            let o = c.origin();
            for (w, &word) in b.set.iter().enumerate() {
                let mut m = word;
                while m != 0 {
                    let i = w * 64 + m.trailing_zeros() as usize;
                    m &= m - 1;
                    f([o[0] + (i % s) as u32, o[1] + (i / s % s) as u32, o[2] + (i / (s * s)) as u32], b.vals[i]);
                }
            }
        }
    }
}

/// Causal metadata of an op.
#[derive(Debug, Clone, Copy, Default)]
struct OpMeta {
    /// Authoritative sequence the author had seen.
    base: u64,
    /// Authoritative sequence the server gave this op (once known).
    seq: Option<u64>,
}

/// A voxel where two collaborators' edits were concurrent (neither had seen
/// the other) and wrote different labels. Last-writer-wins already decided
/// what everyone sees; the conflict is kept so a person can review it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conflict {
    pub voxel: Voxel,
    /// The op that currently owns the voxel, and what it wrote.
    pub winner: OpId,
    pub winner_label: u16,
    /// The concurrent op it beat, and what that one wrote.
    pub loser: OpId,
    pub loser_label: u16,
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    winner: u32,
    loser: u32,
    winner_label: u16,
    loser_label: u16,
}

/// Bricked label volume. Unallocated bricks are all label 0.
///
/// Applying [`StrokeOp`]s is commutative and idempotent: a voxel is only
/// overwritten by an op with a greater [`OpId`] than its current owner, so
/// replicas that receive the same set of ops in any order end up identical.
/// The painted bricks of a [`LabelVolume`] at one moment
/// ([`LabelVolume::snapshot`]).
pub struct LabelSnapshot {
    pub dims: Dims,
    pub affine: Affine,
    bricks: Vec<(BrickCoord, Box<[u16]>)>,
}

impl LabelSnapshot {
    /// Fill `buf` (zeroed, x fastest) with slice `z`.
    pub fn slice(&self, z: u32, buf: &mut [u16]) {
        let s = BRICK_SIZE;
        let [nx, ny, _] = self.dims.0;
        for (bc, labels) in &self.bricks {
            let o = bc.origin();
            if z < o[2] || z >= o[2] + s {
                continue;
            }
            let lz = (z - o[2]) as usize;
            for ly in 0..s.min(ny.saturating_sub(o[1])) {
                let w = s.min(nx.saturating_sub(o[0])) as usize;
                let src = &labels[(lz * s as usize + ly as usize) * s as usize..][..w];
                let at = (o[1] + ly) as usize * nx as usize + o[0] as usize;
                buf[at..at + w].copy_from_slice(src);
            }
        }
    }
}

pub struct LabelVolume {
    grid: BrickGrid,
    pub affine: Affine,
    bricks: Vec<Option<Brick>>,
    /// Interned op ids; index 0 is [`OpId::ORIGIN`].
    ops: Vec<OpId>,
    meta: Vec<OpMeta>,
    op_index: HashMap<OpId, u32>,
    /// Voxels where a tracked author's op met a different author's op.
    candidates: VoxelMap<Candidate>,
    /// Undo information for ops by `tracked` authors (normally just the local user).
    undo_logs: HashMap<OpId, VoxelLog<Prev>>,
    /// For ops that revert another op (undo / redo): at each voxel they
    /// restored, the op the voxel logically belongs to again. Undoing that
    /// op later must reach these voxels too.
    restored: HashMap<OpId, VoxelLog<OpId>>,
    tracked: Option<AuthorId>,
    dirty: BTreeSet<BrickCoord>,
}

impl LabelVolume {
    pub fn new(dims: Dims, affine: Affine) -> Self {
        let grid = BrickGrid::new(dims);
        let mut bricks = Vec::new();
        bricks.resize_with(grid.brick_count(), || None);
        Self {
            grid,
            affine,
            bricks,
            ops: vec![OpId::ORIGIN],
            meta: vec![OpMeta::default()],
            op_index: HashMap::from([(OpId::ORIGIN, 0)]),
            candidates: VoxelMap::default(),
            undo_logs: HashMap::new(),
            restored: HashMap::new(),
            tracked: None,
            dirty: BTreeSet::new(),
        }
    }

    /// Build from a dense label image (e.g. an existing rim file). Owned by [`OpId::ORIGIN`].
    pub fn from_dense(vol: &Volume<u16>) -> Self {
        let mut lv = Self::new(vol.dims, vol.affine);
        let [nx, ny, nz] = vol.dims.0;
        debug_assert!(lv.candidates.is_empty());
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let l = vol.get([i, j, k]);
                    if l != 0 {
                        let (b, li) = lv.brick_mut([i, j, k]);
                        b.labels[li] = l;
                    }
                }
            }
        }
        lv
    }

    /// Build from whole bricks (`BRICK_VOXELS` each, x fastest), as a share
    /// sends them: no dense copy of the volume on the way. Voxels past the
    /// edge stay 0; all-zero bricks are not kept. Owned by [`OpId::ORIGIN`].
    pub fn from_bricks(
        dims: Dims,
        affine: Affine,
        bricks: impl IntoIterator<Item = (BrickCoord, Vec<u16>)>,
    ) -> Self {
        let mut lv = Self::new(dims, affine);
        let s = BRICK_SIZE;
        for (c, mut labels) in bricks {
            if labels.len() != BRICK_VOXELS || (0..3).any(|a| c.0[a] >= lv.grid.bricks[a]) {
                continue;
            }
            let o = c.origin();
            if (0..3).any(|a| o[a] + s > dims.0[a]) {
                for (k, l) in labels.iter_mut().enumerate() {
                    let k = k as u32;
                    let v = [o[0] + k % s, o[1] + (k / s) % s, o[2] + k / (s * s)];
                    if (0..3).any(|a| v[a] >= dims.0[a]) {
                        *l = 0;
                    }
                }
            }
            if labels.iter().all(|&l| l == 0) {
                continue;
            }
            let bi = lv.grid.brick_index(c);
            lv.bricks[bi] = Some(Brick {
                labels: labels.into_boxed_slice(),
                owner: vec![0; BRICK_VOXELS].into_boxed_slice(),
            });
        }
        lv
    }

    /// Every label value in the volume but 0, read from the kept bricks only.
    pub fn present(&self) -> BTreeSet<u16> {
        let mut seen = vec![false; u16::MAX as usize + 1];
        for b in self.bricks.iter().flatten() {
            for &l in b.labels.iter() {
                seen[l as usize] = true;
            }
        }
        (1..=u16::MAX).filter(|&l| seen[l as usize]).collect()
    }

    /// Record undo information for ops authored by `author`.
    pub fn track_author(&mut self, author: AuthorId) {
        self.tracked = Some(author);
    }

    pub fn dims(&self) -> Dims {
        self.grid.dims
    }

    pub fn grid(&self) -> &BrickGrid {
        &self.grid
    }

    pub fn allocated_bricks(&self) -> usize {
        self.bricks.iter().filter(|b| b.is_some()).count()
    }

    /// A copy of the painted bricks only (64 KB each), cheap enough to
    /// take on the UI thread and write elsewhere without a dense volume.
    pub fn snapshot(&self) -> LabelSnapshot {
        let [gx, gy, _] = self.grid.bricks;
        let bricks = self
            .bricks
            .iter()
            .enumerate()
            .filter_map(|(bi, b)| {
                let b = b.as_ref()?;
                if !b.labels.iter().any(|&l| l != 0) {
                    return None;
                }
                let bi = bi as u32;
                Some((BrickCoord([bi % gx, (bi / gx) % gy, bi / (gx * gy)]), b.labels.clone()))
            })
            .collect();
        LabelSnapshot { dims: self.grid.dims, affine: self.affine, bricks }
    }

    pub fn get(&self, v: Voxel) -> u16 {
        let bi = self.grid.brick_index(BrickCoord::of(v));
        match &self.bricks[bi] {
            Some(b) => b.labels[BrickCoord::local_index(v)],
            None => 0,
        }
    }

    /// Op that last wrote `v`.
    pub fn owner(&self, v: Voxel) -> OpId {
        let bi = self.grid.brick_index(BrickCoord::of(v));
        match &self.bricks[bi] {
            Some(b) => self.ops[b.owner[BrickCoord::local_index(v)] as usize],
            None => OpId::ORIGIN,
        }
    }

    /// Bricks changed since the last call (for mesh rebuild, GPU upload, saving).
    pub fn take_dirty(&mut self) -> BTreeSet<BrickCoord> {
        std::mem::take(&mut self.dirty)
    }

    fn brick_mut(&mut self, v: Voxel) -> (&mut Brick, usize) {
        let bi = self.grid.brick_index(BrickCoord::of(v));
        let b = self.bricks[bi].get_or_insert_with(Brick::empty);
        (b, BrickCoord::local_index(v))
    }

    fn intern(&mut self, id: OpId, base: u64) -> u32 {
        if let Some(&i) = self.op_index.get(&id) {
            return i;
        }
        let i = self.ops.len() as u32;
        self.ops.push(id);
        self.meta.push(OpMeta { base, seq: None });
        self.op_index.insert(id, i);
        i
    }

    /// Record the authoritative sequence number of an op (on receipt from
    /// the server, or when the server acknowledges our own op).
    pub fn set_seq(&mut self, id: OpId, seq: u64) {
        if let Some(&i) = self.op_index.get(&id) {
            self.meta[i as usize].seq = Some(seq);
        }
    }

    /// Whether op `x` had seen op `y` when it was made.
    fn saw(&self, x: u32, y: u32) -> bool {
        let (a, b) = (self.ops[x as usize], self.ops[y as usize]);
        if y == 0 || a.author == b.author {
            return b.lamport <= a.lamport;
        }
        matches!(self.meta[y as usize].seq, Some(s) if s <= self.meta[x as usize].base)
    }

    /// Concurrent edits involving the tracked author that still decide what
    /// a voxel shows. Re-evaluated on every call, so acknowledgements that
    /// arrive later (revealing that one side had in fact seen the other)
    /// remove false positives.
    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut out: Vec<Conflict> = self
            .candidates
            .iter()
            .filter(|(v, c)| {
                self.owner_index(**v) == c.winner
                    && !self.saw(c.winner, c.loser)
                    && !self.saw(c.loser, c.winner)
            })
            .map(|(v, c)| Conflict {
                voxel: *v,
                winner: self.ops[c.winner as usize],
                winner_label: c.winner_label,
                loser: self.ops[c.loser as usize],
                loser_label: c.loser_label,
            })
            .collect();
        out.sort_unstable_by_key(|c| (c.voxel[2], c.voxel[1], c.voxel[0]));
        out
    }

    /// Forget conflicts at these voxels (after a person resolved them).
    pub fn dismiss_conflicts(&mut self, voxels: impl IntoIterator<Item = Voxel>) {
        for v in voxels {
            self.candidates.remove(&v);
        }
    }

    fn owner_index(&self, v: Voxel) -> u32 {
        let bi = self.grid.brick_index(BrickCoord::of(v));
        match &self.bricks[bi] {
            Some(b) => b.owner[BrickCoord::local_index(v)],
            None => 0,
        }
    }

    /// Apply an op (local or remote). Returns the number of voxels changed.
    pub fn apply(&mut self, op: &StrokeOp) -> usize {
        self.apply_with_seq(op, None)
    }

    /// Apply an op whose authoritative sequence number is known.
    pub fn apply_with_seq(&mut self, op: &StrokeOp, seq: Option<u64>) -> usize {
        let dims = self.grid.dims;
        let idx = self.intern(op.id, op.base);
        if seq.is_some() {
            self.meta[idx as usize].seq = seq;
        }
        let track = self.tracked == Some(op.id.author);
        let mut log = if track {
            self.undo_logs.remove(&op.id).unwrap_or_default()
        } else {
            VoxelLog::default()
        };
        let mut changed = 0;
        // Writes come dab by dab, x fastest: most share the last brick.
        let mut last_dirty = None;

        for &(v, label) in &op.writes {
            if !dims.contains([v[0] as i64, v[1] as i64, v[2] as i64]) {
                continue;
            }
            let bi = self.grid.brick_index(BrickCoord::of(v));
            let li = BrickCoord::local_index(v);
            let b = self.bricks[bi].get_or_insert_with(Brick::empty);
            let cur_owner = b.owner[li];
            let cur_id = self.ops[cur_owner as usize];
            let involved = |a: OpId, b: OpId| {
                a.author != b.author
                    && b != OpId::ORIGIN
                    && (self.tracked == Some(a.author) || self.tracked == Some(b.author))
            };
            if op.id > cur_id {
                let prev = Prev {
                    label: b.labels[li],
                    owner: cur_owner,
                };
                b.labels[li] = label;
                b.owner[li] = idx;
                if track {
                    log.keep(v, prev);
                }
                changed += 1;
                if last_dirty != Some(bi) {
                    last_dirty = Some(bi);
                    self.dirty.insert(BrickCoord::of(v));
                }
                if involved(op.id, cur_id) && prev.label != label {
                    self.candidates.insert(
                        v,
                        Candidate {
                            winner: idx,
                            loser: cur_owner,
                            winner_label: label,
                            loser_label: prev.label,
                        },
                    );
                }
            } else if op.id < cur_id {
                if involved(cur_id, op.id) && b.labels[li] != label {
                    let winner_label = b.labels[li];
                    self.candidates.insert(
                        v,
                        Candidate {
                            winner: cur_owner,
                            loser: idx,
                            winner_label,
                            loser_label: label,
                        },
                    );
                }
                // This op arrived late and lost. If the winner is a tracked op,
                // this op may be what the winner should fall back to on undo.
                if let Some(entry) = self.undo_logs.get_mut(&cur_id).and_then(|l| l.get_mut(v))
                    && self.ops[entry.owner as usize] < op.id
                {
                    *entry = Prev { label, owner: idx };
                }
            }
        }
        if track {
            self.undo_logs.insert(op.id, log);
        }
        changed
    }

    /// Writes that revert `id` where it still owns the voxel. Voxels that a
    /// later op (anyone's) has overwritten are left alone.
    ///
    /// Returns `None` if `id` is not a tracked op or was already reverted.
    pub fn revert_writes(&mut self, id: OpId) -> Option<Vec<(Voxel, u16)>> {
        self.revert_writes_attributed(id).map(|(w, _)| w)
    }

    /// Whether `id` is in `v`'s ownership chain: its owner, or an op whose
    /// value an undo chain restored there (every op in the chain wrote the
    /// value the voxel holds now).
    fn owns(&self, id: OpId, v: Voxel) -> bool {
        let mut o = self.owner(v);
        for _ in 0..64 {
            if o == id {
                return true;
            }
            match self.restored.get(&o).and_then(|m| m.get(v)) {
                Some(&p) => o = p,
                None => return false,
            }
        }
        false
    }

    /// [`LabelVolume::revert_writes`], counting voxels that an undo gave
    /// back to `id` as still `id`'s, and returning, per written voxel, the
    /// op whose value it restores (pass to
    /// [`LabelVolume::note_restored`] with the reverting op's id).
    pub fn revert_writes_attributed(&mut self, id: OpId) -> Option<RevertWrites> {
        let log = self.undo_logs.remove(&id)?;
        let mut writes = Vec::new();
        let mut owners = VoxelLog::default();
        log.for_each(|v, p| {
            if !self.owns(id, v) {
                return;
            }
            writes.push((v, p.label));
            // The direct previous owner: chains (undo of a redo of an
            // undo…) stay walkable by `owns`.
            owners.keep(v, self.ops[p.owner as usize]);
        });
        Some((writes, owners))
    }

    /// Record that op `by` restored voxels to the given logical owners.
    pub fn note_restored(&mut self, by: OpId, owners: VoxelLog<OpId>) {
        if !owners.is_empty() {
            self.restored.insert(by, owners);
        }
    }

    /// Dense copy, for saving or handing to external tools.
    /// Every labelled voxel, brick by brick (empty bricks skipped).
    pub fn for_each_labelled(&self, mut f: impl FnMut(Voxel, u16)) {
        let [nx, ny, nz] = self.grid.dims.0;
        let [gx, gy, _] = self.grid.bricks;
        let s = vb_core::BRICK_SIZE as usize;
        for (bi, b) in self.bricks.iter().enumerate() {
            let Some(b) = b else { continue };
            let bc = BrickCoord([bi as u32 % gx, (bi as u32 / gx) % gy, bi as u32 / (gx * gy)]);
            let o = bc.origin();
            for (li, &l) in b.labels.iter().enumerate() {
                if l == 0 {
                    continue;
                }
                let v = [
                    o[0] + (li % s) as u32,
                    o[1] + ((li / s) % s) as u32,
                    o[2] + (li / (s * s)) as u32,
                ];
                if v[0] < nx && v[1] < ny && v[2] < nz {
                    f(v, l);
                }
            }
        }
    }

    pub fn to_dense(&self) -> Volume<u16> {
        let mut out = Volume::filled(self.grid.dims, self.affine, 0u16);
        let [nx, ny, nz] = self.grid.dims.0;
        for (bi, b) in self.bricks.iter().enumerate() {
            let Some(b) = b else { continue };
            let [gx, gy, _] = self.grid.bricks;
            let bc = BrickCoord([bi as u32 % gx, (bi as u32 / gx) % gy, bi as u32 / (gx * gy)]);
            let o = bc.origin();
            for (li, &l) in b.labels.iter().enumerate() {
                if l == 0 {
                    continue;
                }
                let s = vb_core::BRICK_SIZE as usize;
                let v = [
                    o[0] + (li % s) as u32,
                    o[1] + ((li / s) % s) as u32,
                    o[2] + (li / (s * s)) as u32,
                ];
                if v[0] < nx && v[1] < ny && v[2] < nz {
                    out.set(v, l);
                }
            }
        }
        out
    }
}

impl LabelSource for LabelVolume {
    fn dims(&self) -> Dims {
        self.grid.dims
    }

    fn label(&self, v: Voxel) -> u16 {
        self.get(v)
    }

    fn copy_brick(&self, c: BrickCoord, out: &mut [u16]) {
        match &self.bricks[self.grid.brick_index(c)] {
            Some(b) => out.copy_from_slice(&b.labels),
            None => out.fill(0),
        }
    }

    fn known_empty(&self, c: BrickCoord) -> bool {
        self.bricks[self.grid.brick_index(c)].is_none()
    }
}
