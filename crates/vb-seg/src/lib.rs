//! Collaborative segmentation editing.
//!
//! * [`LabelVolume`]: sparse 32³-bricked labels with per-voxel last-writer-wins
//! * [`StrokeOp`]: one gesture's voxel writes, identified by a Lamport [`OpId`]
//! * [`Replica`]: a collaborator's local copy with per-user undo/redo
//! * [`brush`]: plain and intensity-adaptive brushes (sizes in mm)
//! * [`geodesic`]: edge-stopping geodesic brush
//! * [`boundary`]: local boundary push/pull
//! * [`fill`]: flood fill of a connected label region
//!
//! See `docs/DESIGN.md` §5–6.

pub mod boundary;
pub mod brush;
pub mod fill;
pub mod geodesic;
pub mod labels;
pub mod notes;
pub mod op;
pub mod replica;
pub mod table;

pub use labels::{Conflict, LabelSnapshot, LabelVolume, VoxelLog, VoxelMap};
pub use notes::{Note, NoteBoard, NoteDef};
pub use op::{AuthorId, Clock, OpId, StrokeOp};
pub use replica::{Replica, Resolution};
pub use table::{LabelDef, LabelInfo, LabelTable, MAX_LABEL, TableError};

#[cfg(test)]
mod tests;
