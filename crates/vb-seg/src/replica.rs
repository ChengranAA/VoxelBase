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
    clock: Clock,
    undo: Vec<OpId>,
    redo: Vec<OpId>,
}

impl Replica {
    pub fn new(author: AuthorId, mut labels: LabelVolume) -> Self {
        labels.track_author(author);
        Self {
            labels,
            clock: Clock::new(author),
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// Number of own edits that can be undone / redone.
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_depth(&self) -> usize {
        self.redo.len()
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
            writes,
        };
        self.labels.apply(&op);
        self.undo.push(op.id);
        self.redo.clear();
        op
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
        let writes = self.labels.revert_writes(target)?;
        let op = StrokeOp {
            id: self.clock.tick(),
            writes,
        };
        self.labels.apply(&op);
        Some(op)
    }
}
