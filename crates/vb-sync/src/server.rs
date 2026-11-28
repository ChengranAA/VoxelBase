//! WebSocket sync server: the authority of a room.
//!
//! Rooms are keyed by the content hash of the image and initial labels
//! (see [`crate::room_id`]), so only people looking at the same data share
//! edits. The server never sees image data. It numbers every op in arrival
//! order — that sequence *is* the authoritative version of the room —,
//! deduplicates resent ops, acknowledges them, and on (re)join sends each
//! client exactly the ops its version vector lacks.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};

use crate::protocol::{
    ClientMsg, LabelWire, NoteWire, PROTOCOL, PeerInfo, SeqOp, ServerMsg, StrokeWire, decode,
    encode,
};

struct Peer {
    name: String,
    cursor: Option<[f64; 3]>,
    tx: mpsc::UnboundedSender<ServerMsg>,
}

struct Room {
    /// Op `seq` is `log[seq - 1]`.
    log: Vec<StrokeWire>,
    /// (author, lamport) → seq, for deduplication.
    index: HashMap<(u32, u64), u64>,
    /// The label table: latest def per label id.
    table: std::collections::BTreeMap<u16, LabelWire>,
    /// The notes board: latest state per note.
    notes: std::collections::BTreeMap<(u32, u64), NoteWire>,
    peers: HashMap<u32, Peer>,
    file: Option<File>,
}

/// What a room's log file holds.
#[derive(serde::Serialize, serde::Deserialize)]
enum Record {
    Op(StrokeWire),
    Label(LabelWire),
    Note(NoteWire),
}

impl Room {
    fn broadcast(&self, from: u32, msg: &ServerMsg) {
        for (a, p) in &self.peers {
            if *a != from {
                let _ = p.tx.send(msg.clone());
            }
        }
    }

    fn head(&self) -> u64 {
        self.log.len() as u64
    }

    /// Store `op` unless already stored. Returns its seq and whether it is new.
    fn store(&mut self, op: StrokeWire) -> (u64, bool) {
        if let Some(&seq) = self.index.get(&(op.author, op.lamport)) {
            return (seq, false);
        }
        let op = self.persist(Record::Op(op));
        let Record::Op(op) = op else { unreachable!() };
        self.log.push(op);
        let seq = self.head();
        let op = &self.log[seq as usize - 1];
        self.index.insert((op.author, op.lamport), seq);
        (seq, true)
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

    /// Store a label def if it is newer than the table's. Returns whether it was.
    fn store_label(&mut self, l: LabelWire) -> bool {
        if self.table.get(&l.id).is_some_and(|cur| !l.newer_than(cur)) {
            return false;
        }
        let r = self.persist(Record::Label(l));
        let Record::Label(l) = r else { unreachable!() };
        self.table.insert(l.id, l);
        true
    }

    /// Store a note change if newer than what the board has.
    fn store_note(&mut self, n: NoteWire) -> bool {
        if self.notes.get(&n.id).is_some_and(|cur| !n.newer_than(cur)) {
            return false;
        }
        let r = self.persist(Record::Note(n));
        let Record::Note(n) = r else { unreachable!() };
        self.notes.insert(n.id, n);
        true
    }

    /// Ops a client with version vector `have` lacks, in sequence order.
    fn missing(&self, have: &HashMap<u32, u64>) -> Vec<SeqOp> {
        self.log
            .iter()
            .enumerate()
            .filter(|(_, op)| op.lamport > have.get(&op.author).copied().unwrap_or(0))
            .map(|(i, op)| SeqOp {
                seq: i as u64 + 1,
                op: op.clone(),
            })
            .collect()
    }
}

#[derive(Default)]
struct Rooms {
    rooms: HashMap<String, Room>,
    data_dir: Option<PathBuf>,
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
                index: HashMap::new(),
                table: Default::default(),
                notes: Default::default(),
                peers: HashMap::new(),
                file: None,
            };
            if let Some(dir) = &self.data_dir {
                std::fs::create_dir_all(dir)?;
                let path = dir.join(format!("{name}.v{PROTOCOL}.log"));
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
                    }
                }
                // Rewrite cleanly so a truncated tail or duplicates do not linger.
                let mut f = File::create(&path)?;
                let records = room
                    .log
                    .iter()
                    .cloned()
                    .map(Record::Op)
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
}

type Shared = Arc<Mutex<Rooms>>;

/// Serve on `listener` until `shutdown` resolves. With `data_dir`, op logs
/// persist across restarts.
pub async fn serve(
    listener: TcpListener,
    data_dir: Option<PathBuf>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    let state: Shared = Arc::new(Mutex::new(Rooms {
        rooms: HashMap::new(),
        data_dir,
    }));
    let app = Router::new().route("/", get(upgrade)).with_state(state);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
}

async fn upgrade(ws: WebSocketUpgrade, State(state): State<Shared>) -> Response {
    ws.max_message_size(256 << 20)
        .on_upgrade(move |socket| session(socket, state))
}

async fn session(socket: WebSocket, state: Shared) {
    let (mut sink, mut stream) = socket.split();
    let send = |msg: &ServerMsg| Message::Binary(encode(msg).into());

    // Join handshake.
    let (room, name, author, have) = loop {
        match stream.next().await {
            Some(Ok(Message::Binary(b))) => match decode::<ClientMsg>(&b) {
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
                    } else if author == 0 {
                        Some("author 0 is reserved".to_string())
                    } else {
                        None
                    };
                    if let Some(e) = err {
                        let _ = sink.send(send(&ServerMsg::Error(e))).await;
                        return;
                    }
                    break (
                        room,
                        name,
                        author,
                        have.into_iter().collect::<HashMap<u32, u64>>(),
                    );
                }
                _ => {
                    let _ = sink
                        .send(send(&ServerMsg::Error("expected Join".into())))
                        .await;
                    return;
                }
            },
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            _ => return,
        }
    };

    let (tx, mut rx) = mpsc::unbounded_channel::<ServerMsg>();
    let welcome: Result<ServerMsg, String> = (|| {
        let mut rooms = state.lock().unwrap();
        let r = rooms
            .room(&room)
            .map_err(|e| format!("room unavailable: {e}"))?;
        if r.peers.contains_key(&author) {
            return Err(format!(
                "identity {author} is already connected to this room"
            ));
        }
        let peers = r
            .peers
            .iter()
            .map(|(a, p)| PeerInfo {
                author: *a,
                name: p.name.clone(),
                cursor: p.cursor,
            })
            .collect();
        r.broadcast(
            author,
            &ServerMsg::PeerJoined {
                author,
                name: name.clone(),
            },
        );
        r.peers.insert(
            author,
            Peer {
                name: name.clone(),
                cursor: None,
                tx,
            },
        );
        Ok(ServerMsg::Welcome {
            author,
            head: r.head(),
            missing: r.missing(&have),
            peers,
            labels: r.table.values().cloned().collect(),
            notes: r.notes.values().cloned().collect(),
        })
    })();
    let welcome = match welcome {
        Ok(w) => w,
        Err(e) => {
            let _ = sink.send(send(&ServerMsg::Error(e))).await;
            return;
        }
    };
    if sink.send(send(&welcome)).await.is_err() {
        leave(&state, &room, author);
        return;
    }

    // Writer: everything queued for this peer, in order.
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let writer = tokio::spawn(async move {
        let mut stop_rx = stop_rx;
        loop {
            tokio::select! {
                msg = rx.recv() => match msg {
                    Some(m) => if sink.send(Message::Binary(encode(&m).into())).await.is_err() { break },
                    None => break,
                },
                _ = &mut stop_rx => break,
            }
        }
        let _ = sink.close().await;
    });

    // Reader: ops and cursors from this peer.
    while let Some(Ok(msg)) = stream.next().await {
        let Message::Binary(b) = msg else {
            if matches!(msg, Message::Close(_)) {
                break;
            }
            continue;
        };
        let Ok(msg) = decode::<ClientMsg>(&b) else {
            break;
        };
        let mut rooms = state.lock().unwrap();
        let Some(r) = rooms.rooms.get_mut(&room) else {
            break;
        };
        match msg {
            ClientMsg::Op(op) => {
                if op.author != author {
                    if let Some(p) = r.peers.get(&author) {
                        let _ = p.tx.send(ServerMsg::Error(
                            "op author does not match connection".into(),
                        ));
                    }
                    continue;
                }
                let lamport = op.lamport;
                let (seq, new) = r.store(op);
                if new {
                    let stored = r.log[seq as usize - 1].clone();
                    r.broadcast(author, &ServerMsg::Op(SeqOp { seq, op: stored }));
                }
                if let Some(p) = r.peers.get(&author) {
                    let _ = p.tx.send(ServerMsg::Ack { lamport, seq });
                }
            }
            ClientMsg::Label(l) => {
                if l.author != author {
                    if let Some(p) = r.peers.get(&author) {
                        let _ = p.tx.send(ServerMsg::Error(
                            "label author does not match connection".into(),
                        ));
                    }
                    continue;
                }
                let id = l.id;
                if r.store_label(l) {
                    // To everyone, the sender included (its acknowledgement).
                    let msg = ServerMsg::Label(r.table[&id].clone());
                    for p in r.peers.values() {
                        let _ = p.tx.send(msg.clone());
                    }
                } else if let (Some(p), Some(cur)) = (r.peers.get(&author), r.table.get(&id)) {
                    // Superseded: tell the sender what won.
                    let _ = p.tx.send(ServerMsg::Label(cur.clone()));
                }
            }
            ClientMsg::Note(n) => {
                if n.author != author {
                    if let Some(p) = r.peers.get(&author) {
                        let _ = p.tx.send(ServerMsg::Error(
                            "note author does not match connection".into(),
                        ));
                    }
                    continue;
                }
                let id = n.id;
                if r.store_note(n) {
                    let msg = ServerMsg::Note(r.notes[&id].clone());
                    for p in r.peers.values() {
                        let _ = p.tx.send(msg.clone());
                    }
                } else if let (Some(p), Some(cur)) = (r.peers.get(&author), r.notes.get(&id)) {
                    let _ = p.tx.send(ServerMsg::Note(cur.clone()));
                }
            }
            ClientMsg::Cursor { world } => {
                if let Some(p) = r.peers.get_mut(&author) {
                    p.cursor = Some(world);
                }
                r.broadcast(author, &ServerMsg::Cursor { author, world });
            }
            ClientMsg::Join { .. } => {}
        }
    }
    leave(&state, &room, author);
    let _ = stop_tx.send(());
    let _ = writer.await;
}

fn leave(state: &Shared, room: &str, author: u32) {
    let mut rooms = state.lock().unwrap();
    if let Some(r) = rooms.rooms.get_mut(room) {
        r.peers.remove(&author);
        r.broadcast(author, &ServerMsg::PeerLeft { author });
    }
}

/// A server running on its own thread (for tests and embedding). Stops when dropped.
pub struct ServerHandle {
    pub addr: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ServerHandle {
    /// Start on `addr` (port 0 picks a free port).
    pub fn spawn(addr: &str, data_dir: Option<PathBuf>) -> io::Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let listener = rt.block_on(TcpListener::bind(addr))?;
        let addr = listener.local_addr()?;
        let (stop, stop_rx) = oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            let _ = rt.block_on(serve(listener, data_dir, async {
                let _ = stop_rx.await;
            }));
        });
        Ok(Self {
            addr,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    pub fn url(&self) -> String {
        format!("ws://{}/", self.addr)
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
