//! Sparse, bricked label volume with per-voxel last-writer-wins merge.

use std::collections::{BTreeSet, HashMap};

use vb_core::{Affine, BRICK_VOXELS, BrickCoord, BrickGrid, Dims, LabelSource, Volume, Voxel};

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

/// What a tracked op overwrote at one voxel, for undo.
#[derive(Debug, Clone, Copy)]
struct Prev {
    label: u16,
    owner: u32,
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
    op_index: HashMap<OpId, u32>,
    /// Undo information for ops by `tracked` authors (normally just the local user).
    undo_logs: HashMap<OpId, HashMap<Voxel, Prev>>,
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
            op_index: HashMap::from([(OpId::ORIGIN, 0)]),
            undo_logs: HashMap::new(),
            tracked: None,
            dirty: BTreeSet::new(),
        }
    }

    /// Build from a dense label image (e.g. an existing rim file). Owned by [`OpId::ORIGIN`].
    pub fn from_dense(vol: &Volume<u16>) -> Self {
        let mut lv = Self::new(vol.dims, vol.affine);
        let [nx, ny, nz] = vol.dims.0;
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

    fn intern(&mut self, id: OpId) -> u32 {
        if let Some(&i) = self.op_index.get(&id) {
            return i;
        }
        let i = self.ops.len() as u32;
        self.ops.push(id);
        self.op_index.insert(id, i);
        i
    }

    /// Apply an op (local or remote). Returns the number of voxels changed.
    pub fn apply(&mut self, op: &StrokeOp) -> usize {
        let dims = self.grid.dims;
        let idx = self.intern(op.id);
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
            } else if op.id < cur_id {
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
        let log = self.undo_logs.remove(&id)?;
        let mut writes: Vec<_> = log
            .into_iter()
            .filter(|(v, _)| self.owner(*v) == id)
            .map(|(v, p)| (v, p.label))
            .collect();
        writes.sort_unstable_by_key(|(v, _)| (v[2], v[1], v[0]));
        Some(writes)
    }

    /// Dense copy, for saving or handing to external tools.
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
}
