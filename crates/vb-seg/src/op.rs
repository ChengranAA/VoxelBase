//! Operation identity and the stroke operation.

use vb_core::Voxel;

/// Identifies a collaborator (assigned per session).
pub type AuthorId = u32;

/// Globally unique, totally ordered operation id.
///
/// Ordered by `(lamport, author)`, which gives every replica the same
/// "last writer" for each voxel regardless of arrival order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OpId {
    pub lamport: u64,
    pub author: AuthorId,
}

impl OpId {
    /// The pseudo-op that owns the initial (loaded) state. Every real op beats it.
    pub const ORIGIN: OpId = OpId {
        lamport: 0,
        author: 0,
    };
}

/// A set of voxel writes produced by one gesture (brush stroke, fill,
/// AI suggestion, undo...). Writes are rasterised by the sender, so every
/// replica applies exactly the same voxels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrokeOp {
    pub id: OpId,
    /// The authoritative (server) sequence number the author had seen when
    /// making this op: everything with `seq <= base` happened before it.
    /// Used to tell concurrent edits (conflicts) from deliberate overwrites.
    pub base: u64,
    pub writes: Vec<(Voxel, u16)>,
}

impl StrokeOp {
    /// All voxels set to the same label (0 = erase).
    pub fn uniform(id: OpId, voxels: impl IntoIterator<Item = Voxel>, label: u16) -> Self {
        Self {
            id,
            base: 0,
            writes: voxels.into_iter().map(|v| (v, label)).collect(),
        }
    }
}

/// Lamport clock for one collaborator.
#[derive(Debug, Clone)]
pub struct Clock {
    pub author: AuthorId,
    lamport: u64,
}

impl Clock {
    pub fn new(author: AuthorId) -> Self {
        Self { author, lamport: 0 }
    }

    /// Id for a new local operation.
    pub fn tick(&mut self) -> OpId {
        self.lamport += 1;
        OpId {
            lamport: self.lamport,
            author: self.author,
        }
    }

    /// Advance past an id seen from another replica.
    pub fn observe(&mut self, id: OpId) {
        self.lamport = self.lamport.max(id.lamport);
    }
}
