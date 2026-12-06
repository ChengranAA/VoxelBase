//! Wire protocol. Messages are postcard-encoded frames on an encrypted
//! connection (see [`crate::transport`]).
//!
//! Every op, label change and note change travels signed by its author's
//! device key ([`Signed`]), bound to the room, so neither the server nor
//! anyone on the way can forge or move one. The server numbers ops and
//! links them into a hash chain ([`chain_next`]): a history that was
//! rewritten afterwards no longer adds up.
//!
//! Strokes travel as runs along x (`StrokeWire`): a brush stroke is a few
//! hundred to a few thousand voxels that are mostly contiguous, so runs plus
//! postcard's varints make an op a few hundred bytes.

use serde::{Deserialize, Serialize};
use vb_seg::{OpId, StrokeOp};

use crate::identity::{DeviceKey, PublicKey};

/// Bump when messages change incompatibly.
pub const PROTOCOL: u32 = 11;

/// What a person in a room may do (board ShareRoles 03). On a server
/// without a gate everyone may edit; on a share the sharer gives each
/// device its role when it knocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Role {
    /// Sees what the sharer sees, follows them.
    Follow,
    /// Looks around on their own.
    View,
    /// May also leave notes.
    Note,
    /// May also paint and change the label table.
    Edit,
}

impl Role {
    pub fn can_note(self) -> bool {
        self >= Role::Note
    }

    pub fn can_edit(self) -> bool {
        self == Role::Edit
    }
}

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

/// An op with the authoritative sequence number the server gave it, its
/// author's signature and the room's history hash up to and including it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeqOp {
    pub seq: u64,
    pub op: StrokeWire,
    pub sig: Vec<u8>,
    pub chain: [u8; 32],
}

/// What a signature covers, per kind of message (so a signed label change
/// can never be passed off as a stroke).
pub trait Kind: Serialize {
    const TAG: &'static str;
}

impl Kind for StrokeWire {
    const TAG: &'static str = "voxelbase stroke v5";
}
impl Kind for LabelWire {
    const TAG: &'static str = "voxelbase label v5";
}
impl Kind for NoteWire {
    const TAG: &'static str = "voxelbase note v6";
}

/// `body` with its author's signature over (kind, room, body).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signed<T> {
    pub body: T,
    pub sig: Vec<u8>,
}

fn signing_bytes<T: Kind>(room: &str, body: &T) -> Vec<u8> {
    encode(&(T::TAG, room, body))
}

impl<T: Kind> Signed<T> {
    pub fn sign(body: T, room: &str, key: &DeviceKey) -> Self {
        let sig = key.sign(&signing_bytes(room, &body));
        Self { body, sig }
    }

    /// Whether `key` signed this for `room`.
    pub fn verify(&self, room: &str, key: &PublicKey) -> bool {
        crate::identity::verify(key, &signing_bytes(room, &self.body), &self.sig)
    }
}

/// The history hash after `op` (signature included) follows `prev`
/// (all zeros before the first op).
pub fn chain_next(prev: &[u8; 32], op: &StrokeWire, sig: &[u8]) -> [u8; 32] {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    ctx.update(prev);
    ctx.update(&encode(&(op, sig)));
    ctx.finish().as_ref().try_into().unwrap()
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
    /// The 4D frame it was made on, when it belongs to one (issue #22).
    pub frame: Option<u32>,
}

/// A note as protocol 9 and earlier journals wrote it: no frame. Read
/// only, so a journal from before keeps its notes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteWireV9 {
    pub id: (u32, u64),
    pub author: u32,
    pub lamport: u64,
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

impl NoteWireV9 {
    pub fn upgrade(self) -> NoteWire {
        NoteWire {
            id: self.id,
            author: self.author,
            lamport: self.lamport,
            note: self.note,
            frame: None,
        }
    }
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
            frame: d.note.as_ref().and_then(|n| n.frame),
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
                    frame: self.frame,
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
    /// persistent identity: the author id of the device key the connection
    /// proved (so it can edit offline and keep its id across reconnects);
    /// `have` is its version vector: per author, the highest
    /// lamport of that author's ops it already has *with* their sequence.
    Join {
        room: String,
        name: String,
        protocol: u32,
        author: u32,
        have: Vec<(u32, u64)>,
    },
    Op(Signed<StrokeWire>),
    /// A change to the label table.
    Label(Signed<LabelWire>),
    /// A change to the notes board.
    Note(Signed<NoteWire>),
    /// The sender's crosshair, world mm. Not stored.
    Cursor {
        world: [f64; 3],
    },
    /// Where the sender is looking (for those who follow it). Not stored.
    View(ViewWire),
    /// The sender's stroke in progress (others see it as it is drawn).
    /// Not stored: the op on release replaces it.
    Ink(InkWire),
    /// The sharer only: let a knocking device in with `role`, change the
    /// role of one already in, or (`None`) refuse it / send it away.
    Admit {
        key: PublicKey,
        role: Option<Role>,
    },
    /// On a share: ask for the shared image (its geometry, the labels and
    /// label table at share start), so a device without the file can
    /// open it. Answered with `ServerMsg::Image`.
    Image,
    /// On a share: ask for bricks of one pyramid level of `item` (0: the
    /// shared image; otherwise one of `ServerMsg::Items`); each comes back
    /// as its own `ServerMsg::Brick`.
    Bricks {
        item: u32,
        level: u32,
        coords: Vec<[u32; 3]>,
    },
    /// On a share of a subject or a folder: open the file at `path`
    /// (relative, as `ScopeWire` lists it). The sharer opens a room for it
    /// and the scope list says which (ShareScope 03).
    Open { path: String },
}

/// What a share gives (board ShareScope Z2–Z3): its blocks, each its own
/// room, or the files of a subject or folder, opened on demand.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ScopeWire {
    /// "file", "workspace", "subject" or "folder".
    pub kind: String,
    /// What it is called (a subject, a folder's name; no folders above).
    pub title: String,
    pub entries: Vec<EntryWire>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EntryWire {
    /// A block's short name, or a path inside the subject / folder.
    pub name: String,
    pub bytes: u64,
    /// Its room once open; empty: not opened yet.
    pub room: String,
}

/// What a share tells a joiner about its image (board ShareFlow 05:
/// voxels travel on demand, labels as they were when the share began;
/// no patient details and no paths).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageWire {
    /// The file's name, for the joiner's title (no folders).
    pub name: String,
    pub dims: [u32; 3],
    pub affine: [[f64; 4]; 4],
    /// Pyramid levels (level 0 is full resolution).
    pub levels: u32,
    /// The sharer's display window.
    pub window: (f32, f32),
    /// The labels when the share began: non-empty bricks.
    pub labels: Vec<LabelBrick>,
    /// The label table, ITK-SNAP text.
    pub table: String,
    /// An item's look as its owner set it (the app's own text; empty: as
    /// it opens).
    pub look: String,
    /// How the bricks' elements are kept and map to values: the element
    /// type (`BrickType` as u8: u8, i8, u16, i16, f32), slope, intercept.
    pub encoding: (u8, f32, f32),
}

/// A stroke in progress: the bricks it wrote to since the last ink, each
/// whole (x fastest) as `u16` elements packed as a store packs them
/// (`vb_store::codec::pack`), an element `label + 1` where the stroke
/// wrote and 0 where it did not. No bricks: the stroke is over (cancelled,
/// or its op is on the way).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InkWire {
    pub bricks: Vec<([u32; 3], Vec<u8>)>,
}

/// One label brick (x fastest), run-length coded as (label, run).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelBrick {
    pub coord: [u32; 3],
    pub runs: Vec<(u16, u32)>,
}

/// What a follower copies: the crosshair (which picks the slices), the
/// point the panes are centred on, and the zoom; whether the sender looks
/// at something outside the share; and the rest of its view as the app
/// writes it (layout, main view, frame, window…; board ShareScope 04 A).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewWire {
    pub cursor: [f64; 3],
    pub pan: [f64; 3],
    pub zoom: f64,
    /// Looking at something outside the share (ShareFlow 05: no name).
    pub away: bool,
    /// The share's room the sender looks at (a block of a workspace
    /// share, ShareScope Z2); empty: this connection's own.
    pub block: String,
    /// The app's own text for the rest of the view; empty: none sent.
    pub look: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeerInfo {
    pub author: u32,
    pub key: PublicKey,
    pub name: String,
    pub cursor: Option<[f64; 3]>,
    pub role: Role,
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
        labels: Vec<Signed<LabelWire>>,
        /// The notes board (every note's latest state).
        notes: Vec<Signed<NoteWire>>,
        /// The device key of every author whose signature the client may
        /// meet in this room.
        keys: Vec<(u32, PublicKey)>,
        /// The room's history hash at `head`.
        chain: [u8; 32],
        /// What this device may do here.
        role: Role,
    },
    /// Reply to `Join` on a share this device is not admitted to yet: the
    /// sharer has been asked; `Welcome` or `Refused` follows.
    Waiting,
    /// The sharer said no (or sent this device away): do not knock again
    /// on this connection's share.
    Refused,
    /// To the sharer: a device knocks.
    Knock {
        key: PublicKey,
        name: String,
    },
    /// To the sharer: a knocking device gave up before an answer.
    KnockGone {
        key: PublicKey,
    },
    /// Where a collaborator is looking.
    View {
        author: u32,
        view: ViewWire,
    },
    /// Someone's role changed (this device's own included).
    Role {
        author: u32,
        role: Role,
    },
    /// A notes-board change, to everyone (the sender included).
    Note(Signed<NoteWire>),
    /// A label table change, to everyone (the sender included, as its
    /// acknowledgement).
    Label(Signed<LabelWire>),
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
    Ink {
        author: u32,
        ink: InkWire,
    },
    PeerJoined {
        author: u32,
        key: PublicKey,
        name: String,
        role: Role,
    },
    PeerLeft {
        author: u32,
    },
    Error(String),
    /// On a share: what the sharer also gave beyond its image (layers it
    /// said yes to, board ShareFiles 02–04), by item id; the whole list,
    /// after `Welcome` and whenever it changes (an id gone: taken back).
    Items(Vec<(u32, ImageWire)>),
    /// On a share: what it gives (after `Welcome`, and whenever it
    /// changes), to everyone in any of its rooms.
    Scope(ScopeWire),
    /// Reply to `ClientMsg::Image` (None: this room shares no image).
    Image(Option<Box<ImageWire>>),
    /// One brick of the shared image or of an item (x fastest, zero
    /// outside it): its raw elements of `ImageWire::encoding`'s type as a
    /// store packs them (`vb_store::codec::pack`); empty when all zero.
    Brick {
        item: u32,
        level: u32,
        coord: [u32; 3],
        data: Vec<u8>,
    },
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
        let key = DeviceKey::generate();
        let signed = Signed::sign(wire, "ab", &key);
        let bytes = encode(&ClientMsg::Op(signed.clone()));
        // The runs, plus 64 bytes of signature.
        assert!(bytes.len() < 190, "{} bytes for 352 voxels", bytes.len());
        assert_eq!(decode::<ClientMsg>(&bytes).unwrap(), ClientMsg::Op(signed));
    }

    #[test]
    fn a_signature_holds_for_its_room_key_and_body_only() {
        let key = DeviceKey::generate();
        let op = StrokeOp {
            base: 0,
            id: OpId {
                lamport: 1,
                author: key.author(),
            },
            writes: vec![([1, 2, 3], 4)],
        };
        let s = Signed::sign(StrokeWire::encode(&op), "aa", &key);
        assert!(s.verify("aa", &key.public()));
        assert!(!s.verify("bb", &key.public()), "moved to another room");
        assert!(!s.verify("aa", &DeviceKey::generate().public()), "another key");
        let mut changed = s.clone();
        changed.body.runs[0].label = 5;
        assert!(!changed.verify("aa", &key.public()), "altered stroke");
    }

    #[test]
    fn the_chain_depends_on_every_op_before() {
        let key = DeviceKey::generate();
        let op = |l: u64| {
            let w = StrokeWire {
                lamport: l,
                author: key.author(),
                base: 0,
                runs: vec![],
            };
            Signed::sign(w, "aa", &key)
        };
        let (a, b) = (op(1), op(2));
        let h1 = chain_next(&[0; 32], &a.body, &a.sig);
        let h2 = chain_next(&h1, &b.body, &b.sig);
        let h1x = chain_next(&[0; 32], &b.body, &b.sig);
        assert_ne!(chain_next(&h1x, &a.body, &a.sig), h2);
    }
}
