//! One collaborator's view of a shared segmentation.

use crate::labels::LabelVolume;
use crate::op::{AuthorId, Clock, OpId, StrokeOp};
use vb_core::Voxel;

/// Local replica: a label volume, a Lamport clock and the user's own undo/redo stacks.
///
/// Local edits return the op that must be broadcast to other replicas;
/// remote ops go through [`Replica::receive`].
pub struct Replica {
    pub labels: LabelVolume,
    /// Names, colours and flags of the labels (shared like the voxels).
    pub table: crate::table::LabelTable,
    /// Notes for collaborators (shared like the table).
    pub notes: crate::notes::NoteBoard,
    clock: Clock,
    undo: Vec<OpId>,
    redo: Vec<OpId>,
    /// Highest authoritative sequence `n` such that every op `1..=n` has
    /// been applied here. New ops record it as their `base`.
    head: u64,
    /// Sequence numbers received above `head` (gaps still open).
    ahead: std::collections::BTreeSet<u64>,
}

/// How to settle conflicts (see [`LabelVolume::conflicts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// Make my label win where theirs won.
    KeepMine,
    /// Make their label win where mine won.
    AcceptTheirs,
}

impl Replica {
    pub fn new(author: AuthorId, mut labels: LabelVolume) -> Self {
        labels.track_author(author);
        Self {
            labels,
            table: crate::table::LabelTable::default(),
            notes: Default::default(),
            clock: Clock::new(author),
            undo: Vec::new(),
            redo: Vec::new(),
            head: 0,
            ahead: Default::default(),
        }
    }

    /// Authoritative version this replica has fully caught up with.
    pub fn head(&self) -> u64 {
        self.head
    }

    fn see_seq(&mut self, seq: u64) {
        if seq <= self.head {
            return;
        }
        self.ahead.insert(seq);
        while self.ahead.remove(&(self.head + 1)) {
            self.head += 1;
        }
    }

    /// Apply a collaborator's op together with its authoritative sequence.
    pub fn receive_seq(&mut self, op: &StrokeOp, seq: u64) {
        self.clock.observe(op.id);
        self.labels.apply_with_seq(op, Some(seq));
        self.see_seq(seq);
    }

    /// The server stored our op `id` as sequence `seq`.
    pub fn ack(&mut self, id: OpId, seq: u64) {
        self.labels.set_seq(id, seq);
        self.see_seq(seq);
    }

    /// Concurrent edits between me and others, still in effect.
    pub fn conflicts(&self) -> Vec<crate::labels::Conflict> {
        let me = self.clock.author;
        self.labels
            .conflicts()
            .into_iter()
            .filter(|c| c.winner.author == me || c.loser.author == me)
            .collect()
    }

    /// Settle the given conflicts (all current ones if `voxels` is `None`).
    /// Returns the op to broadcast if any label had to change; it is an
    /// ordinary, undoable edit that has seen both sides.
    pub fn resolve(&mut self, voxels: Option<&[Voxel]>, how: Resolution) -> Option<StrokeOp> {
        let me = self.clock.author;
        let pick: Vec<_> = self
            .conflicts()
            .into_iter()
            .filter(|c| voxels.is_none_or(|vs| vs.contains(&c.voxel)))
            .collect();
        let writes: Vec<(Voxel, u16)> = pick
            .iter()
            .filter(|c| match how {
                Resolution::KeepMine => c.winner.author != me,
                Resolution::AcceptTheirs => c.winner.author == me,
            })
            .map(|c| (c.voxel, c.loser_label))
            .collect();
        let op = (!writes.is_empty()).then(|| self.commit(writes));
        self.labels.dismiss_conflicts(pick.iter().map(|c| c.voxel));
        op
    }

    /// Number of own edits that can be undone / redone.
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_depth(&self) -> usize {
        self.redo.len()
    }

    /// Identity of the latest applied local edit, including after a branch in undo history.
    pub fn undo_tip(&self) -> Option<OpId> {
        self.undo.last().copied()
    }

    /// Adopt an author id assigned by a sync server. Only possible before
    /// this replica made any edit of its own (ids must stay unique).
    pub fn set_author(&mut self, author: AuthorId) -> bool {
        if !self.undo.is_empty() || !self.redo.is_empty() {
            return false;
        }
        self.clock.author = author;
        self.labels.track_author(author);
        true
    }

    pub fn author(&self) -> AuthorId {
        self.clock.author
    }

    /// Commit a local edit. Returns the op to broadcast.
    pub fn commit(&mut self, writes: Vec<(Voxel, u16)>) -> StrokeOp {
        let op = StrokeOp {
            id: self.clock.tick(),
            base: self.head,
            writes,
        };
        self.labels.apply(&op);
        self.undo.push(op.id);
        self.redo.clear();
        op
    }

    /// Define, change (`Some`) or remove (`None`) label `id` in the table.
    /// Returns the change to broadcast. Not part of undo.
    pub fn define_label(
        &mut self,
        id: u16,
        info: Option<crate::table::LabelInfo>,
    ) -> crate::table::LabelDef {
        let def = crate::table::LabelDef {
            id,
            stamp: self.clock.tick(),
            info,
        };
        self.table.apply(&def);
        def
    }

    /// A table change from another replica (or our own, restored).
    pub fn receive_label(&mut self, def: &crate::table::LabelDef) -> bool {
        self.clock.observe(def.stamp);
        self.table.apply(def)
    }

    /// Post a new note. Returns the change to broadcast.
    pub fn add_note(&mut self, note: crate::notes::Note) -> crate::notes::NoteDef {
        let id = self.clock.tick();
        let def = crate::notes::NoteDef {
            id,
            stamp: id,
            note: Some(note),
        };
        self.notes.apply(&def);
        def
    }

    /// Change (or delete, `None`) note `id`. Returns the change to broadcast.
    pub fn update_note(
        &mut self,
        id: OpId,
        note: Option<crate::notes::Note>,
    ) -> crate::notes::NoteDef {
        let def = crate::notes::NoteDef {
            id,
            stamp: self.clock.tick(),
            note,
        };
        self.notes.apply(&def);
        def
    }

    /// A note change from another replica (or restored).
    pub fn receive_note(&mut self, def: &crate::notes::NoteDef) -> bool {
        self.clock.observe(def.stamp);
        self.notes.apply(def)
    }

    /// Apply an op from another replica.
    pub fn receive(&mut self, op: &StrokeOp) {
        self.clock.observe(op.id);
        self.labels.apply(op);
    }

    /// Undo the user's most recent own edit. Returns the op to broadcast.
    pub fn undo(&mut self) -> Option<StrokeOp> {
        let target = self.undo.pop()?;
        let op = self.revert(target)?;
        self.redo.push(op.id);
        Some(op)
    }

    /// Redo by reverting the last undo. Returns the op to broadcast.
    pub fn redo(&mut self) -> Option<StrokeOp> {
        let target = self.redo.pop()?;
        let op = self.revert(target)?;
        self.undo.push(op.id);
        Some(op)
    }

    fn revert(&mut self, target: OpId) -> Option<StrokeOp> {
        let (writes, owners) = self.labels.revert_writes_attributed(target)?;
        let op = StrokeOp {
            id: self.clock.tick(),
            base: self.head,
            writes,
        };
        self.labels.apply(&op);
        // Voxels this undo gave back to earlier ops stay theirs for a later
        // undo of those ops.
        self.labels.note_restored(op.id, owners);
        Some(op)
    }
}
