//! WebSocket sync server.
//!
//! Rooms are keyed by the content hash of the image and initial labels
//! (see [`crate::room_id`]), so only people looking at the same data share
//! edits. The server never sees image data: it relays and stores ops, hands
//! out author ids, and replays history to anyone who joins.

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

use crate::protocol::{ClientMsg, PROTOCOL, PeerInfo, ServerMsg, StrokeWire, decode, encode};

struct Peer {
    name: String,
    cursor: Option<[f64; 3]>,
    tx: mpsc::UnboundedSender<ServerMsg>,
}

struct Room {
    next_author: u32,
    log: Vec<StrokeWire>,
    peers: HashMap<u32, Peer>,
    file: Option<File>,
}

impl Room {
    fn broadcast(&self, from: u32, msg: &ServerMsg) {
        for (a, p) in &self.peers {
            if *a != from {
                let _ = p.tx.send(msg.clone());
            }
        }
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

/// Read a room's op log: records of `u32` little-endian length + postcard op.
/// A truncated last record (crash mid-write) is dropped.
fn load_log(path: &Path) -> io::Result<Vec<StrokeWire>> {
    let mut bytes = Vec::new();
    match File::open(path) {
        Ok(mut f) => f.read_to_end(&mut bytes)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut ops = Vec::new();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let n = u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        if i + 4 + n > bytes.len() {
            break;
        }
        match decode::<StrokeWire>(&bytes[i + 4..i + 4 + n]) {
            Ok(op) => ops.push(op),
            Err(_) => break,
        }
        i += 4 + n;
    }
    Ok(ops)
}

impl Rooms {
    fn room(&mut self, name: &str) -> io::Result<&mut Room> {
        if !self.rooms.contains_key(name) {
            let (log, file) = match &self.data_dir {
                Some(dir) => {
                    std::fs::create_dir_all(dir)?;
                    let path = dir.join(format!("{name}.ops"));
                    let log = load_log(&path)?;
                    // Rewrite cleanly so a truncated tail does not linger.
                    let mut f = File::create(&path)?;
                    for op in &log {
                        let b = encode(op);
                        f.write_all(&(b.len() as u32).to_le_bytes())?;
                        f.write_all(&b)?;
                    }
                    f.sync_data()?;
                    drop(f);
                    (log, Some(OpenOptions::new().append(true).open(&path)?))
                }
                None => (Vec::new(), None),
            };
            let next_author = log.iter().map(|o| o.author).max().unwrap_or(0) + 1;
            self.rooms.insert(
                name.to_string(),
                Room {
                    next_author,
                    log,
                    peers: HashMap::new(),
                    file,
                },
            );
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
    let (room, name) = loop {
        match stream.next().await {
            Some(Ok(Message::Binary(b))) => match decode::<ClientMsg>(&b) {
                Ok(ClientMsg::Join {
                    room,
                    name,
                    protocol,
                }) => {
                    if protocol != PROTOCOL {
                        let _ = sink
                            .send(send(&ServerMsg::Error(format!(
                                "protocol {protocol}, server speaks {PROTOCOL}"
                            ))))
                            .await;
                        return;
                    }
                    if !valid_room(&room) {
                        let _ = sink
                            .send(send(&ServerMsg::Error("invalid room".into())))
                            .await;
                        return;
                    }
                    break (room, name);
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
        let author = r.next_author;
        r.next_author += 1;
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
            history: r.log.clone(),
            peers,
        })
    })();
    let welcome = match welcome {
        Ok(w) => w,
        Err(e) => {
            let _ = sink.send(send(&ServerMsg::Error(e))).await;
            return;
        }
    };
    let ServerMsg::Welcome { author, .. } = &welcome else {
        unreachable!()
    };
    let author = *author;
    if sink.send(send(&welcome)).await.is_err() {
        leave(&state, &room, author);
        return;
    }

    // Writer: everything queued for this peer.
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
                    // Ops must carry the author id this connection was given.
                    if let Some(p) = r.peers.get(&author) {
                        let _ = p.tx.send(ServerMsg::Error(
                            "op author does not match connection".into(),
                        ));
                    }
                    continue;
                }
                if let Some(f) = &mut r.file {
                    let b = encode(&op);
                    let ok = f
                        .write_all(&(b.len() as u32).to_le_bytes())
                        .and_then(|_| f.write_all(&b))
                        .and_then(|_| f.flush());
                    if let Err(e) = ok {
                        eprintln!("voxelbase-server: writing op log for room {room}: {e}");
                    }
                }
                r.broadcast(author, &ServerMsg::Op(op.clone()));
                r.log.push(op);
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
