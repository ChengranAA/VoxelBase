//! Sparse, bricked label volume with per-voxel last-writer-wins merge.

use std::collections::{BTreeSet, HashMap};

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
pub type RevertWrites = (Vec<(Voxel, u16)>, HashMap<Voxel, OpId>);

/// What a tracked op overwrote at one voxel, for undo.
#[derive(Debug, Clone, Copy)]
struct Prev {
    label: u16,
    owner: u32,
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
pub struct LabelVolume {
    grid: BrickGrid,
    pub affine: Affine,
    bricks: Vec<Option<Brick>>,
    /// Interned op ids; index 0 is [`OpId::ORIGIN`].
    ops: Vec<OpId>,
    meta: Vec<OpMeta>,
    op_index: HashMap<OpId, u32>,
    /// Voxels where a tracked author's op met a different author's op.
    candidates: HashMap<Voxel, Candidate>,
    /// Undo information for ops by `tracked` authors (normally just the local user).
    undo_logs: HashMap<OpId, HashMap<Voxel, Prev>>,
    /// For ops that revert another op (undo / redo): at each voxel they
    /// restored, the op the voxel logically belongs to again. Undoing that
    /// op later must reach these voxels too.
    restored: HashMap<OpId, HashMap<Voxel, OpId>>,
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
            candidates: HashMap::new(),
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
            HashMap::new()
        };
        let mut changed = 0;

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
                    log.entry(v).or_insert(prev);
                }
                changed += 1;
                self.dirty.insert(BrickCoord::of(v));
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
                if let Some(entry) = self.undo_logs.get_mut(&cur_id).and_then(|l| l.get_mut(&v))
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
            match self.restored.get(&o).and_then(|m| m.get(&v)) {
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
        let mut owners = HashMap::new();
        for (v, p) in log {
            if !self.owns(id, v) {
                continue;
            }
            writes.push((v, p.label));
            // The direct previous owner: chains (undo of a redo of an
            // undo…) stay walkable by `owns`.
            owners.insert(v, self.ops[p.owner as usize]);
        }
        writes.sort_unstable_by_key(|(v, _)| (v[2], v[1], v[0]));
        Some((writes, owners))
    }

    /// Record that op `by` restored voxels to the given logical owners.
    pub fn note_restored(&mut self, by: OpId, owners: HashMap<Voxel, OpId>) {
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
