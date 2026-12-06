//! Sync server: the authority of a room.
//!
//! Rooms are keyed by the content hash of the image and initial labels
//! (see [`crate::room_id`]), so only people looking at the same data share
//! edits. A lab server never sees image data (a share serves the image
//! its owner offers, S2d). It numbers every op in arrival
//! order — that sequence *is* the authoritative version of the room —,
//! deduplicates resent ops, acknowledges them, and on (re)join sends each
//! client exactly the ops its version vector lacks.
//!
//! Since protocol 5 (board ServerSecure, S1):
//! * every client connects over TLS 1.3 with its device key
//!   ([`crate::transport`]); the connection may only write as the author
//!   id of that key;
//! * every op, label and note change must carry its author's signature
//!   for this room, or it is refused;
//! * ops are linked into a hash chain (`SeqOp::chain`), and every author's
//!   key is kept with the room so later joiners can check signatures too.
//!
//! Since protocol 6 (board ShareRoles, S2b): a server a person runs to
//! share from their own device has a *gate*. Its owner (the device whose
//! key the server uses) is always in; any other device knocks, waits
//! (`Waiting`), and comes in with the role the owner gives it, or is
//! refused. Roles are enforced here: only `Edit` may paint or change the
//! label table, `Note` and up may leave notes. A lab server has no gate
//! and lets every device edit.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, oneshot};

use crate::identity::{self, DeviceKey, PublicKey};
use crate::protocol::{
    ClientMsg, LabelWire, NoteWire, PROTOCOL, PeerInfo, Role, SeqOp, ServerMsg, Signed,
    StrokeWire, chain_next, decode, encode,
};

/// The version in room log file names: the records have not changed since
/// protocol 5, so logs written then still load.
const LOG_VERSION: u32 = 6;
use crate::transport::{self, Link, Listener};

struct Peer {
    name: String,
    key: PublicKey,
    cursor: Option<[f64; 3]>,
    role: Role,
    tx: mpsc::UnboundedSender<ServerMsg>,
}

/// Who may come in to a share.
struct Gate {
    /// The sharer's device key: always in, the only one who admits.
    owner: PublicKey,
    /// Devices let in, with their roles.
    members: HashMap<PublicKey, Role>,
    /// Devices told no (or sent away): refused at once while this lasts.
    refused: HashSet<PublicKey>,
    /// Devices knocking: their name and every connection waiting for the
    /// answer (one per room they asked for).
    waiting: HashMap<PublicKey, Waiter>,
}

struct Waiter {
    name: String,
    answer: Vec<oneshot::Sender<Option<Role>>>,
}

struct Room {
    /// Op `seq` is `log[seq - 1]`.
    log: Vec<Signed<StrokeWire>>,
    /// The history hash after each op (`chain[seq - 1]`).
    chain: Vec<[u8; 32]>,
    /// (author, lamport) → seq, for deduplication.
    index: HashMap<(u32, u64), u64>,
    /// The label table: latest def per label id.
    table: BTreeMap<u16, Signed<LabelWire>>,
    /// The notes board: latest state per note.
    notes: BTreeMap<(u32, u64), Signed<NoteWire>>,
    /// Every author's device key, as proved when they connected.
    keys: BTreeMap<u32, PublicKey>,
    peers: HashMap<u32, Peer>,
    file: Option<File>,
}

/// What a room's log file holds.
#[derive(serde::Serialize, serde::Deserialize)]
enum Record {
    Op(Signed<StrokeWire>),
    Label(Signed<LabelWire>),
    Note(Signed<NoteWire>),
    Key(u32, PublicKey),
}

impl Room {
    fn broadcast(&self, from: u32, msg: &ServerMsg) {
        for (a, p) in &self.peers {
            if *a != from {
                let _ = p.tx.send(msg.clone());
            }
        }
    }

    fn to_all(&self, msg: &ServerMsg) {
        for p in self.peers.values() {
            let _ = p.tx.send(msg.clone());
        }
    }

    fn head(&self) -> u64 {
        self.log.len() as u64
    }

    fn head_chain(&self) -> [u8; 32] {
        self.chain.last().copied().unwrap_or([0; 32])
    }

    fn seq_op(&self, seq: u64) -> SeqOp {
        let s = &self.log[seq as usize - 1];
        SeqOp {
            seq,
            op: s.body.clone(),
            sig: s.sig.clone(),
            chain: self.chain[seq as usize - 1],
        }
    }

    /// Store `op` unless already stored. Returns its seq and whether it is new.
    fn store(&mut self, op: Signed<StrokeWire>) -> (u64, bool) {
        if let Some(&seq) = self.index.get(&(op.body.author, op.body.lamport)) {
            return (seq, false);
        }
        let Record::Op(op) = self.persist(Record::Op(op)) else {
            unreachable!()
        };
        let next = chain_next(&self.head_chain(), &op.body, &op.sig);
        self.index.insert((op.body.author, op.body.lamport), self.head() + 1);
        self.log.push(op);
        self.chain.push(next);
        (self.head(), true)
    }

    fn persist(&mut self, r: Record) -> Record {
        if let Some(f) = &mut self.file {
            let b = encode(&r);
            let ok = f
                .write_all(&(b.len() as u32).to_le_bytes())
                .and_then(|_| f.write_all(&b))
                .and_then(|_| f.flush());
            if let Err(e) = ok {
                eprintln!("voxelbase-server: writing room log: {e}");
            }
        }
        r
    }

    /// Remember an author's key (once).
    fn store_key(&mut self, author: u32, key: PublicKey) {
        if self.keys.get(&author) != Some(&key) {
            self.persist(Record::Key(author, key));
            self.keys.insert(author, key);
        }
    }

    /// Store a label def if it is newer than the table's. Returns whether it was.
    fn store_label(&mut self, l: Signed<LabelWire>) -> bool {
        if self
            .table
            .get(&l.body.id)
            .is_some_and(|cur| !l.body.newer_than(&cur.body))
        {
            return false;
        }
        let Record::Label(l) = self.persist(Record::Label(l)) else {
            unreachable!()
        };
        self.table.insert(l.body.id, l);
        true
    }

    /// Store a note change if newer than what the board has.
    fn store_note(&mut self, n: Signed<NoteWire>) -> bool {
        if self
            .notes
            .get(&n.body.id)
            .is_some_and(|cur| !n.body.newer_than(&cur.body))
        {
            return false;
        }
        let Record::Note(n) = self.persist(Record::Note(n)) else {
            unreachable!()
        };
        self.notes.insert(n.body.id, n);
        true
    }

    /// Ops a client with version vector `have` lacks, in sequence order.
    fn missing(&self, have: &HashMap<u32, u64>) -> Vec<SeqOp> {
        (1..=self.head())
            .filter(|&seq| {
                let op = &self.log[seq as usize - 1].body;
                op.lamport > have.get(&op.author).copied().unwrap_or(0)
            })
            .map(|seq| self.seq_op(seq))
            .collect()
    }
}

#[derive(Default)]
struct Rooms {
    rooms: HashMap<String, Room>,
    data_dir: Option<PathBuf>,
    gate: Option<Gate>,
    /// On a share: the image each room shares (S2d).
    offers: HashMap<String, Arc<crate::image::Offer>>,
    /// On a share: what each room gives beyond its image, by item id
    /// (layers the sharer said yes to, ShareFiles 02–04).
    items: HashMap<String, std::collections::BTreeMap<u32, Arc<crate::image::Offer>>>,
    /// On a share: what it gives, for every room.
    scope: Option<crate::protocol::ScopeWire>,
    /// Files asked for (`ClientMsg::Open`), for the sharer to open.
    opens: Vec<String>,
}

impl Rooms {
    fn items_msg(&self, room: &str) -> ServerMsg {
        ServerMsg::Items(
            self.items
                .get(room)
                .into_iter()
                .flatten()
                .map(|(id, o)| (*id, o.wire.clone()))
                .collect(),
        )
    }
}

/// Room names are hex digests; anything else could escape the data directory.
fn valid_room(room: &str) -> bool {
    !room.is_empty() && room.len() <= 64 && room.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Read length-prefixed postcard records; a truncated last record (crash
/// mid-write) is dropped.
pub(crate) fn read_records<T: for<'de> serde::Deserialize<'de>>(path: &Path) -> io::Result<Vec<T>> {
    let mut bytes = Vec::new();
    match File::open(path) {
        Ok(mut f) => f.read_to_end(&mut bytes)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let n = u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        if i + 4 + n > bytes.len() {
            break;
        }
        match decode::<T>(&bytes[i + 4..i + 4 + n]) {
            Ok(r) => out.push(r),
            Err(_) => break,
        }
        i += 4 + n;
    }
    Ok(out)
}

impl Rooms {
    fn room(&mut self, name: &str) -> io::Result<&mut Room> {
        if !self.rooms.contains_key(name) {
            let mut room = Room {
                log: Vec::new(),
                chain: Vec::new(),
                index: HashMap::new(),
                table: BTreeMap::new(),
                notes: BTreeMap::new(),
                keys: BTreeMap::new(),
                peers: HashMap::new(),
                file: None,
            };
            if let Some(dir) = &self.data_dir {
                std::fs::create_dir_all(dir)?;
                let path = dir.join(format!("{name}.v{LOG_VERSION}.log"));
                for r in read_records::<Record>(&path)? {
                    match r {
                        Record::Op(op) => {
                            room.store(op);
                        }
                        Record::Label(l) => {
                            room.store_label(l);
                        }
                        Record::Note(n) => {
                            room.store_note(n);
                        }
                        Record::Key(a, k) => {
                            room.keys.insert(a, k);
                        }
                    }
                }
                // Rewrite cleanly so a truncated tail or duplicates do not linger.
                let mut f = File::create(&path)?;
                let records = room
                    .keys
                    .iter()
                    .map(|(a, k)| Record::Key(*a, *k))
                    .chain(room.log.iter().cloned().map(Record::Op))
                    .chain(room.table.values().cloned().map(Record::Label))
                    .chain(room.notes.values().cloned().map(Record::Note));
                for r in records {
                    let b = encode(&r);
                    f.write_all(&(b.len() as u32).to_le_bytes())?;
                    f.write_all(&b)?;
                }
                f.sync_data()?;
                room.file = Some(OpenOptions::new().append(true).open(&path)?);
            }
            self.rooms.insert(name.to_string(), room);
        }
        Ok(self.rooms.get_mut(name).unwrap())
    }

    /// To every connection of the share's owner.
    fn to_owner(&self, msg: &ServerMsg) {
        let Some(g) = &self.gate else { return };
        for r in self.rooms.values() {
            for p in r.peers.values() {
                if p.key == g.owner {
                    let _ = p.tx.send(msg.clone());
                }
            }
        }
    }

    /// The owner's answer about `who`: let in, change its role, or (None)
    /// refuse / send away.
    fn admit(&mut self, who: PublicKey, role: Option<Role>) {
        let Some(g) = &mut self.gate else { return };
        if who == g.owner {
            return;
        }
        if let Some(w) = g.waiting.remove(&who) {
            match role {
                Some(r) => {
                    g.members.insert(who, r);
                }
                None => {
                    g.refused.insert(who);
                }
            }
            for a in w.answer {
                let _ = a.send(role);
            }
            return;
        }
        let author = identity::author_of(&who);
        match role {
            Some(r) if g.members.contains_key(&who) => {
                g.members.insert(who, r);
                for room in self.rooms.values_mut() {
                    if let Some(p) = room.peers.get_mut(&author) {
                        p.role = r;
                        room.to_all(&ServerMsg::Role { author, role: r });
                    }
                }
            }
            None if g.members.remove(&who).is_some() => {
                g.refused.insert(who);
                for room in self.rooms.values_mut() {
                    // Dropping its sender ends that connection's writer
                    // once `Refused` is out; its reader stops next frame.
                    if let Some(p) = room.peers.remove(&author) {
                        let _ = p.tx.send(ServerMsg::Refused);
                        room.broadcast(author, &ServerMsg::PeerLeft { author });
                    }
                }
            }
            _ => {}
        }
    }

    /// A knocking connection went away: drop its wait; when it was the
    /// device's last, tell the owner.
    fn forget_knock(&mut self, who: PublicKey) {
        let Some(g) = &mut self.gate else { return };
        let gone = match g.waiting.get_mut(&who) {
            Some(w) => {
                w.answer.retain(|a| !a.is_closed());
                w.answer.is_empty()
            }
            None => false,
        };
        if gone {
            g.waiting.remove(&who);
            self.to_owner(&ServerMsg::KnockGone { key: who });
        }
    }
}

/// How a connection gets in.
enum Entry {
    In(Role),
    Wait(oneshot::Receiver<Option<Role>>),
    Out,
}

type Shared = Arc<Mutex<Rooms>>;

/// Serve on `listener` until `shutdown` resolves. With `data_dir`, op logs
/// persist across restarts.
/// With `owner`, the server is a share: only that device is let in freely
/// and decides about everyone else.
pub async fn serve(
    listener: Listener,
    data_dir: Option<PathBuf>,
    owner: Option<PublicKey>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    serve_state(listener, new_state(data_dir, owner), shutdown).await
}

fn new_state(data_dir: Option<PathBuf>, owner: Option<PublicKey>) -> Shared {
    Arc::new(Mutex::new(Rooms {
        rooms: HashMap::new(),
        data_dir,
        gate: owner.map(|owner| Gate {
            owner,
            members: HashMap::new(),
            refused: HashSet::new(),
            waiting: HashMap::new(),
        }),
        offers: HashMap::new(),
        items: HashMap::new(),
        scope: None,
        opens: Vec::new(),
    }))
}

async fn serve_state(
    mut listener: Listener,
    state: Shared,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    let mut sessions = tokio::task::JoinSet::new();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            link = listener.accept() => match link {
                Some(link) => {
                    sessions.spawn(session(link, state.clone()));
                }
                None => break,
            },
            _ = &mut shutdown => break,
        }
    }
    sessions.abort_all();
    while sessions.join_next().await.is_some() {}
    listener.close().await;
    Ok(())
}

async fn send(w: &mut transport::Writer, msg: &ServerMsg) -> io::Result<()> {
    transport::write_frame(w, &encode(msg)).await
}

async fn session(link: Link, state: Shared) {
    let Link {
        mut reader,
        mut writer,
        peer: key,
        hold,
        ..
    } = link;
    let _hold = hold;
    // The only author this connection may write as.
    let me = identity::author_of(&key);

    // Join handshake.
    let (room, name, have) = match transport::read_frame(&mut reader).await {
        Ok(Some(b)) => match decode::<ClientMsg>(&b) {
            Ok(ClientMsg::Join {
                room,
                name,
                protocol,
                author,
                have,
            }) => {
                let err = if protocol != PROTOCOL {
                    Some(format!("protocol {protocol}, server speaks {PROTOCOL}"))
                } else if !valid_room(&room) {
                    Some("invalid room".to_string())
                } else if author != me {
                    Some(format!(
                        "author {author} is not the one this device key signs for"
                    ))
                } else {
                    None
                };
                if let Some(e) = err {
                    let _ = send(&mut writer, &ServerMsg::Error(e)).await;
                    return;
                }
                (room, name, have.into_iter().collect::<HashMap<u32, u64>>())
            }
            _ => {
                let _ = send(&mut writer, &ServerMsg::Error("expected Join".into())).await;
                return;
            }
        },
        _ => return,
    };

    // The gate: in, wait for the owner, or refused.
    let entry = {
        let mut rooms = state.lock().unwrap();
        let (entry, knock) = match &mut rooms.gate {
            None => (Entry::In(Role::Edit), false),
            Some(g) if g.owner == key => (Entry::In(Role::Edit), false),
            Some(g) if g.refused.contains(&key) => (Entry::Out, false),
            Some(g) => match g.members.get(&key) {
                Some(r) => (Entry::In(*r), false),
                None => {
                    let (tx, rx) = oneshot::channel();
                    let first = !g.waiting.contains_key(&key);
                    g.waiting
                        .entry(key)
                        .or_insert_with(|| Waiter {
                            name: name.clone(),
                            answer: Vec::new(),
                        })
                        .answer
                        .push(tx);
                    (Entry::Wait(rx), first)
                }
            },
        };
        if knock {
            rooms.to_owner(&ServerMsg::Knock {
                key,
                name: name.clone(),
            });
        }
        entry
    };
    let role = match entry {
        Entry::In(r) => r,
        Entry::Out => {
            let _ = send(&mut writer, &ServerMsg::Refused).await;
            return;
        }
        Entry::Wait(mut rx) => {
            if send(&mut writer, &ServerMsg::Waiting).await.is_err() {
                drop(rx);
                state.lock().unwrap().forget_knock(key);
                return;
            }
            // A knocking client sends nothing until it is let in, so the
            // read cancelled by the answer never holds half a frame.
            let answer = tokio::select! {
                a = &mut rx => a.ok().flatten(),
                _ = transport::read_frame(&mut reader) => None,
            };
            match answer {
                Some(r) => r,
                None => {
                    drop(rx);
                    let refused = {
                        let mut rooms = state.lock().unwrap();
                        rooms.forget_knock(key);
                        rooms.gate.as_ref().is_some_and(|g| g.refused.contains(&key))
                    };
                    if refused {
                        let _ = send(&mut writer, &ServerMsg::Refused).await;
                    }
                    return;
                }
            }
        }
    };

    let (tx, mut rx) = mpsc::unbounded_channel::<ServerMsg>();
    let welcome: Result<ServerMsg, String> = (|| {
        let mut rooms = state.lock().unwrap();
        // Knocks the owner has not answered yet, for its new connection.
        let knocks: Vec<ServerMsg> = rooms
            .gate
            .iter()
            .filter(|g| g.owner == key)
            .flat_map(|g| {
                g.waiting.iter().map(|(k, w)| ServerMsg::Knock {
                    key: *k,
                    name: w.name.clone(),
                })
            })
            .collect();
        for k in knocks {
            let _ = tx.send(k);
        }
        let r = rooms
            .room(&room)
            .map_err(|e| format!("room unavailable: {e}"))?;
        if r.peers.contains_key(&me) {
            return Err(format!("identity {me} is already connected to this room"));
        }
        r.store_key(me, key);
        let peers = r
            .peers
            .iter()
            .map(|(a, p)| PeerInfo {
                author: *a,
                key: p.key,
                name: p.name.clone(),
                cursor: p.cursor,
                role: p.role,
            })
            .collect();
        r.broadcast(
            me,
            &ServerMsg::PeerJoined {
                author: me,
                key,
                name: name.clone(),
                role,
            },
        );
        r.peers.insert(
            me,
            Peer {
                name: name.clone(),
                key,
                cursor: None,
                role,
                tx,
            },
        );
        let welcome = ServerMsg::Welcome {
            author: me,
            head: r.head(),
            missing: r.missing(&have),
            peers,
            labels: r.table.values().cloned().collect(),
            notes: r.notes.values().cloned().collect(),
            keys: r.keys.iter().map(|(a, k)| (*a, *k)).collect(),
            chain: r.head_chain(),
            role,
        };
        // Sent after the welcome (the writer drains the queue after it).
        if let Some(sc) = rooms.scope.clone()
            && let Some(p) = rooms.rooms.get(&room).and_then(|r| r.peers.get(&me))
        {
            let _ = p.tx.send(ServerMsg::Scope(sc));
        }
        if rooms.items.get(&room).is_some_and(|m| !m.is_empty()) {
            let msg = rooms.items_msg(&room);
            if let Some(p) = rooms.rooms.get(&room).and_then(|r| r.peers.get(&me)) {
                let _ = p.tx.send(msg);
            }
        }
        Ok(welcome)
    })();
    let welcome = match welcome {
        Ok(w) => w,
        Err(e) => {
            let _ = send(&mut writer, &ServerMsg::Error(e)).await;
            return;
        }
    };
    if send(&mut writer, &welcome).await.is_err() {
        leave(&state, &room, me);
        return;
    }

    // Writer: everything queued for this peer, in order.
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let writer_task = tokio::spawn(async move {
        let mut stop_rx = stop_rx;
        loop {
            tokio::select! {
                msg = rx.recv() => match msg {
                    Some(m) => if send(&mut writer, &m).await.is_err() { break },
                    None => break,
                },
                _ = &mut stop_rx => break,
            }
        }
        let _ = tokio::io::AsyncWriteExt::shutdown(&mut writer).await;
    });

    // Reader: ops and cursors from this peer.
    while let Ok(Some(b)) = transport::read_frame(&mut reader).await {
        let Ok(msg) = decode::<ClientMsg>(&b) else {
            break;
        };
        let mut rooms = state.lock().unwrap();
        if let ClientMsg::Admit { key: who, role } = &msg {
            if rooms.gate.as_ref().is_some_and(|g| g.owner == key) {
                rooms.admit(*who, *role);
            } else if let Some(p) = rooms.rooms.get(&room).and_then(|r| r.peers.get(&me)) {
                let _ = p.tx.send(ServerMsg::Error("only the sharer lets people in".into()));
            }
            continue;
        }
        // A file of the shared subject / folder: the sharer opens it.
        if let ClientMsg::Open { path } = &msg {
            let listed = rooms
                .scope
                .as_ref()
                .is_some_and(|s| s.entries.iter().any(|e| e.name == *path));
            if listed && !rooms.opens.contains(path) {
                rooms.opens.push(path.clone());
            }
            continue;
        }
        // The shared image: anyone let in may look at it.
        if matches!(msg, ClientMsg::Image | ClientMsg::Bricks { .. }) {
            let Some(tx) = rooms
                .rooms
                .get(&room)
                .and_then(|r| r.peers.get(&me))
                .map(|p| p.tx.clone())
            else {
                break;
            };
            let offer = match &msg {
                ClientMsg::Bricks { item, .. } if *item != 0 => {
                    rooms.items.get(&room).and_then(|m| m.get(item)).cloned()
                }
                _ => rooms.offers.get(&room).cloned(),
            };
            drop(rooms);
            match (msg, offer) {
                (ClientMsg::Image, offer) => {
                    let _ = tx.send(ServerMsg::Image(offer.map(|o| Box::new(o.wire.clone()))));
                }
                (ClientMsg::Bricks { item, level, coords }, Some(offer)) => {
                    // Reading may touch the disk: off the async threads.
                    tokio::task::spawn_blocking(move || {
                        for c in coords {
                            if !offer.has(level, c) {
                                continue;
                            }
                            // Typed and packed as a store keeps it: a
                            // 16-bit brick is a few kB, not 128 kB of f32.
                            let raw = offer.image.raw_brick(level, vb_core::BrickCoord(c));
                            let ty = offer.image.encoding().ty;
                            let data = raw
                                .and_then(|r| vb_store::codec::pack(ty, &r).ok().flatten())
                                .unwrap_or_default();
                            let msg = ServerMsg::Brick {
                                item,
                                level,
                                coord: c,
                                data,
                            };
                            if tx.send(msg).is_err() {
                                break;
                            }
                        }
                    });
                }
                _ => {}
            }
            continue;
        }
        let Some(r) = rooms.rooms.get_mut(&room) else {
            break;
        };
        // Sent away: nothing more from this connection counts.
        let Some(role) = r.peers.get(&me).map(|p| p.role) else {
            break;
        };
        let refuse = |r: &Room, why: &str| {
            if let Some(p) = r.peers.get(&me) {
                let _ = p.tx.send(ServerMsg::Error(why.into()));
            }
        };
        match msg {
            ClientMsg::Op(op) => {
                if !role.can_edit() {
                    refuse(r, "your role does not allow painting");
                    continue;
                }
                if op.body.author != me {
                    refuse(r, "op author does not match connection");
                    continue;
                }
                if !op.verify(&room, &key) {
                    refuse(r, "op signature does not verify");
                    continue;
                }
                let lamport = op.body.lamport;
                let (seq, new) = r.store(op);
                if new {
                    let stored = r.seq_op(seq);
                    r.broadcast(me, &ServerMsg::Op(stored));
                }
                if let Some(p) = r.peers.get(&me) {
                    let _ = p.tx.send(ServerMsg::Ack { lamport, seq });
                }
            }
            ClientMsg::Label(l) => {
                if !role.can_edit() {
                    refuse(r, "your role does not allow changing labels");
                    continue;
                }
                if l.body.author != me {
                    refuse(r, "label author does not match connection");
                    continue;
                }
                if !l.verify(&room, &key) {
                    refuse(r, "label signature does not verify");
                    continue;
                }
                let id = l.body.id;
                if r.store_label(l) {
                    // To everyone, the sender included (its acknowledgement).
                    r.to_all(&ServerMsg::Label(r.table[&id].clone()));
                } else if let (Some(p), Some(cur)) = (r.peers.get(&me), r.table.get(&id)) {
                    // Superseded: tell the sender what won.
                    let _ = p.tx.send(ServerMsg::Label(cur.clone()));
                }
            }
            ClientMsg::Note(n) => {
                if !role.can_note() {
                    refuse(r, "your role does not allow notes");
                    continue;
                }
                if n.body.author != me {
                    refuse(r, "note author does not match connection");
                    continue;
                }
                if !n.verify(&room, &key) {
                    refuse(r, "note signature does not verify");
                    continue;
                }
                let id = n.body.id;
                if r.store_note(n) {
                    r.to_all(&ServerMsg::Note(r.notes[&id].clone()));
                } else if let (Some(p), Some(cur)) = (r.peers.get(&me), r.notes.get(&id)) {
                    let _ = p.tx.send(ServerMsg::Note(cur.clone()));
                }
            }
            ClientMsg::Cursor { world } => {
                if let Some(p) = r.peers.get_mut(&me) {
                    p.cursor = Some(world);
                }
                r.broadcast(me, &ServerMsg::Cursor { author: me, world });
            }
            ClientMsg::View(view) => {
                r.broadcast(me, &ServerMsg::View { author: me, view });
            }
            ClientMsg::Ink(ink) => {
                if role.can_edit() {
                    r.broadcast(me, &ServerMsg::Ink { author: me, ink });
                }
            }
            ClientMsg::Image | ClientMsg::Bricks { .. } | ClientMsg::Open { .. } => {}
            ClientMsg::Join { .. } | ClientMsg::Admit { .. } => {}
        }
    }
    leave(&state, &room, me);
    let _ = stop_tx.send(());
    let _ = writer_task.await;
}

fn leave(state: &Shared, room: &str, author: u32) {
    let mut rooms = state.lock().unwrap();
    if let Some(r) = rooms.rooms.get_mut(room)
        && r.peers.remove(&author).is_some()
    {
        r.broadcast(author, &ServerMsg::PeerLeft { author });
    }
}

/// A server running on its own thread (for tests and embedding). Stops when dropped.
pub struct ServerHandle {
    pub addr: SocketAddr,
    /// The server's device key (what clients pin).
    pub key: PublicKey,
    state: Shared,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ServerHandle {
    /// Start on `addr` (port 0 picks a free port) with a fresh key.
    pub fn spawn(addr: &str, data_dir: Option<PathBuf>) -> io::Result<Self> {
        Self::spawn_with_key(addr, data_dir, DeviceKey::generate())
    }

    /// Start on `addr` as `key`.
    pub fn spawn_with_key(
        addr: &str,
        data_dir: Option<PathBuf>,
        key: DeviceKey,
    ) -> io::Result<Self> {
        Self::spawn_inner(addr, data_dir, key, false)
    }

    /// A share from this device (`key` is the device's own): rooms in
    /// memory, everyone but this device knocks.
    pub fn spawn_share(addr: &str, key: DeviceKey) -> io::Result<Self> {
        Self::spawn_inner(addr, None, key, true)
    }

    fn spawn_inner(
        addr: &str,
        data_dir: Option<PathBuf>,
        key: DeviceKey,
        gated: bool,
    ) -> io::Result<Self> {
        let owner = gated.then(|| key.public());
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let listener = rt.block_on(Listener::bind(addr, &key))?;
        let addr = listener.addr;
        let (stop, stop_rx) = oneshot::channel::<()>();
        let state = new_state(data_dir, owner);
        let st = state.clone();
        let thread = std::thread::spawn(move || {
            let _ = rt.block_on(serve_state(listener, st, async {
                let _ = stop_rx.await;
            }));
        });
        Ok(Self {
            addr,
            key: key.public(),
            state,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    pub fn url(&self) -> String {
        format!("vb://{}", self.addr)
    }

    /// On a share: serve `offer` as `room`'s image, to those let in.
    pub fn offer(&self, room: &str, offer: crate::image::Offer) {
        self.state
            .lock()
            .unwrap()
            .offers
            .insert(room.to_string(), Arc::new(offer));
    }

    /// On a share: what it gives; everyone in any of its rooms hears it.
    pub fn set_scope(&self, scope: crate::protocol::ScopeWire) {
        let mut rooms = self.state.lock().unwrap();
        let msg = ServerMsg::Scope(scope.clone());
        for r in rooms.rooms.values() {
            r.to_all(&msg);
        }
        rooms.scope = Some(scope);
    }

    /// On a share: no longer give `room` (its file left the scope,
    /// ShareScope Z4). Those in it hear the new scope and leave.
    pub fn withdraw(&self, room: &str) {
        let mut rooms = self.state.lock().unwrap();
        rooms.offers.remove(room);
        rooms.items.remove(room);
    }

    /// Files colleagues asked to open since the last call (paths as the
    /// scope lists them).
    pub fn take_opens(&self) -> Vec<String> {
        std::mem::take(&mut self.state.lock().unwrap().opens)
    }

    /// On a share: also give `offer` to those in `room` as item `id`
    /// (not 0), or (`None`) take item `id` back. Everyone in the room
    /// hears the new list.
    pub fn set_item(&self, room: &str, id: u32, offer: Option<crate::image::Offer>) {
        let mut rooms = self.state.lock().unwrap();
        let items = rooms.items.entry(room.to_string()).or_default();
        match offer {
            Some(o) if id != 0 => {
                items.insert(id, Arc::new(o));
            }
            _ => {
                items.remove(&id);
            }
        }
        let msg = rooms.items_msg(room);
        if let Some(r) = rooms.rooms.get(room) {
            r.to_all(&msg);
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
