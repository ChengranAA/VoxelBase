//! Wire protocol. Messages are postcard-encoded in binary WebSocket frames.
//!
//! Strokes travel as runs along x (`StrokeWire`): a brush stroke is a few
//! hundred to a few thousand voxels that are mostly contiguous, so runs plus
//! postcard's varints make an op a few hundred bytes.

use serde::{Deserialize, Serialize};
use vb_seg::{OpId, StrokeOp};

/// Bump when messages change incompatibly.
pub const PROTOCOL: u32 = 4;

/// `len` voxels starting at `(x, y, z)` along +x, all set to `label`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub len: u32,
    pub label: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrokeWire {
    pub lamport: u64,
    pub author: u32,
    /// Authoritative sequence the author had seen (see `StrokeOp::base`).
    pub base: u64,
    pub runs: Vec<Run>,
}

/// An op with the authoritative sequence number the server gave it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeqOp {
    pub seq: u64,
    pub op: StrokeWire,
}

impl StrokeWire {
    pub fn encode(op: &StrokeOp) -> Self {
        let mut w = op.writes.clone();
        // Within one op the first write to a voxel wins (LabelVolume::apply
        // only overwrites with a strictly newer id): a stable sort keeps
        // duplicates in order and dedup keeps the first.
        w.sort_by_key(|(v, _)| (v[2], v[1], v[0]));
        w.dedup_by_key(|(v, _)| *v);
        let mut runs: Vec<Run> = Vec::new();
        for ([x, y, z], label) in w {
            match runs.last_mut() {
                Some(r) if r.y == y && r.z == z && r.label == label && r.x + r.len == x => {
                    r.len += 1
                }
                _ => runs.push(Run {
                    x,
                    y,
                    z,
                    len: 1,
                    label,
                }),
            }
        }
        Self {
            lamport: op.id.lamport,
            author: op.id.author,
            base: op.base,
            runs,
        }
    }

    pub fn decode(&self) -> StrokeOp {
        let mut writes = Vec::with_capacity(self.runs.iter().map(|r| r.len as usize).sum());
        for r in &self.runs {
            for i in 0..r.len {
                writes.push(([r.x + i, r.y, r.z], r.label));
            }
        }
        StrokeOp {
            id: OpId {
                lamport: self.lamport,
                author: self.author,
            },
            base: self.base,
            writes,
        }
    }
}

/// A label table change (see `vb_seg::LabelDef`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelWire {
    pub id: u16,
    pub lamport: u64,
    pub author: u32,
    /// (name, rgb, opacity, visible, locked); `None` removes the entry.
    pub info: Option<(String, [u8; 3], u8, bool, bool)>,
}

impl LabelWire {
    pub fn encode(d: &vb_seg::LabelDef) -> Self {
        Self {
            id: d.id,
            lamport: d.stamp.lamport,
            author: d.stamp.author,
            info: d
                .info
                .as_ref()
                .map(|i| (i.name.clone(), i.color, i.opacity, i.visible, i.locked)),
        }
    }

    pub fn decode(&self) -> vb_seg::LabelDef {
        vb_seg::LabelDef {
            id: self.id,
            stamp: OpId {
                lamport: self.lamport,
                author: self.author,
            },
            info: self
                .info
                .as_ref()
                .map(
                    |(name, color, opacity, visible, locked)| vb_seg::LabelInfo {
                        name: name.clone(),
                        color: *color,
                        opacity: *opacity,
                        visible: *visible,
                        locked: *locked,
                    },
                ),
        }
    }

    /// Last writer wins per label id.
    pub fn newer_than(&self, other: &LabelWire) -> bool {
        (self.lamport, self.author) > (other.lamport, other.author)
    }
}

/// A notes-board change (see `vb_seg::NoteDef`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteWire {
    /// The note's identity (its creation stamp).
    pub id: (u32, u64),
    pub author: u32,
    pub lamport: u64,
    /// (at, text, author name, created, to, resolved, resolved by).
    #[allow(clippy::type_complexity)]
    pub note: Option<(
        [f64; 3],
        String,
        String,
        u64,
        Option<String>,
        bool,
        Option<String>,
    )>,
}

impl NoteWire {
    pub fn encode(d: &vb_seg::NoteDef) -> Self {
        Self {
            id: (d.id.author, d.id.lamport),
            author: d.stamp.author,
            lamport: d.stamp.lamport,
            note: d.note.as_ref().map(|n| {
                (
                    n.at,
                    n.text.clone(),
                    n.author_name.clone(),
                    n.created,
                    n.to.clone(),
                    n.resolved,
                    n.resolved_by.clone(),
                )
            }),
        }
    }

    pub fn decode(&self) -> vb_seg::NoteDef {
        vb_seg::NoteDef {
            id: OpId {
                lamport: self.id.1,
                author: self.id.0,
            },
            stamp: OpId {
                lamport: self.lamport,
                author: self.author,
            },
            note: self.note.as_ref().map(
                |(at, text, author_name, created, to, resolved, resolved_by)| vb_seg::Note {
                    at: *at,
                    text: text.clone(),
                    author_name: author_name.clone(),
                    created: *created,
                    to: to.clone(),
                    resolved: *resolved,
                    resolved_by: resolved_by.clone(),
                },
            ),
        }
    }

    pub fn newer_than(&self, other: &NoteWire) -> bool {
        (self.lamport, self.author) > (other.lamport, other.author)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg {
    /// First message on a connection. `author` is the client's own,
    /// persistent identity (so it can edit offline and keep its id across
    /// reconnects); `have` is its version vector: per author, the highest
    /// lamport of that author's ops it already has *with* their sequence.
    Join {
        room: String,
        name: String,
        protocol: u32,
        author: u32,
        have: Vec<(u32, u64)>,
    },
    Op(StrokeWire),
    /// A change to the label table.
    Label(LabelWire),
    /// A change to the notes board.
    Note(NoteWire),
    /// The sender's crosshair, world mm. Not stored.
    Cursor {
        world: [f64; 3],
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeerInfo {
    pub author: u32,
    pub name: String,
    pub cursor: Option<[f64; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMsg {
    /// Reply to `Join`: the authoritative head and every op the client
    /// lacks (its own stored-but-unacknowledged ops included, which serve
    /// as late acknowledgements), in sequence order.
    Welcome {
        author: u32,
        head: u64,
        missing: Vec<SeqOp>,
        peers: Vec<PeerInfo>,
        /// The room's label table (every entry's latest def).
        labels: Vec<LabelWire>,
        /// The notes board (every note's latest state).
        notes: Vec<NoteWire>,
    },
    /// A notes-board change, to everyone (the sender included).
    Note(NoteWire),
    /// A label table change, to everyone (the sender included, as its
    /// acknowledgement).
    Label(LabelWire),
    /// A collaborator's op, numbered.
    Op(SeqOp),
    /// The sender's op `lamport` is stored as `seq` (also for resends).
    Ack {
        lamport: u64,
        seq: u64,
    },
    Cursor {
        author: u32,
        world: [f64; 3],
    },
    PeerJoined {
        author: u32,
        name: String,
    },
    PeerLeft {
        author: u32,
    },
    Error(String),
}

pub fn encode<T: Serialize>(msg: &T) -> Vec<u8> {
    postcard::to_stdvec(msg).expect("postcard encoding cannot fail for these types")
}

pub fn decode<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, postcard::Error> {
    postcard::from_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_roundtrip_and_compress() {
        let mut writes = Vec::new();
        for y in 10..20 {
            for x in 5..40 {
                writes.push(([x, y, 7], 3u16));
            }
        }
        writes.push(([100, 1, 1], 0)); // erase
        writes.push(([6, 10, 7], 9)); // duplicate: the first write (3) wins
        let op = StrokeOp {
            base: 4,
            id: OpId {
                lamport: 42,
                author: 7,
            },
            writes,
        };
        let wire = StrokeWire::encode(&op);
        assert_eq!(wire.runs.len(), 10 + 1);
        let back = wire.decode();
        let mut got = back.writes.clone();
        got.sort();
        let mut want: std::collections::BTreeMap<_, _> = Default::default();
        for (v, l) in &op.writes {
            want.entry(*v).or_insert(*l);
        }
        assert_eq!(got, want.into_iter().collect::<Vec<_>>());
        let bytes = encode(&ClientMsg::Op(wire));
        assert!(bytes.len() < 120, "{} bytes for 352 voxels", bytes.len());
        assert_eq!(
            decode::<ClientMsg>(&bytes).unwrap(),
            ClientMsg::Op(StrokeWire::encode(&op))
        );
    }
}
