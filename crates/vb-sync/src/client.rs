//! Offline-first sync client.
//!
//! [`SyncClient::start`] never blocks: a background thread connects,
//! reconnects with backoff when the link drops, and on every (re)join sends
//! the version vector so the server returns only what is missing. Own ops
//! stay *pending* until the server acknowledges them and are resent after
//! each reconnect (the server deduplicates), so edits made offline reach
//! everyone once the network is back.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;
use vb_seg::{OpId, StrokeOp};

use crate::protocol::{ClientMsg, PROTOCOL, PeerInfo, ServerMsg, StrokeWire, decode, encode};

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("connect: {0}")]
    Connect(String),
    #[error("server: {0}")]
    Server(String),
    #[error("timed out waiting for the server")]
    Timeout,
}

/// Something that happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Connected and caught up: `head` is the room's authoritative version.
    Online {
        head: u64,
        peers: Vec<PeerInfo>,
    },
    /// The link is down (or could not be made); edits keep queueing.
    Offline {
        reason: String,
    },
    /// A collaborator's op with its authoritative sequence number.
    Op {
        op: StrokeOp,
        seq: u64,
    },
    /// The server stored one of our ops as `seq`.
    Ack {
        id: OpId,
        seq: u64,
    },
    /// A label table change (a collaborator's, or ours acknowledged).
    Label(vb_seg::LabelDef),
    /// A notes-board change (a collaborator's, or ours acknowledged).
    Note(vb_seg::NoteDef),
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

#[derive(Debug, Clone)]
pub struct ClientOptions {
    pub url: String,
    pub room: String,
    pub name: String,
    /// Persistent identity of this client (never 0).
    pub author: u32,
    /// Slowest reconnect attempt interval.
    pub max_backoff: Duration,
}

impl ClientOptions {
    pub fn new(url: &str, room: &str, name: &str, author: u32) -> Self {
        Self {
            url: url.into(),
            room: room.into(),
            name: name.into(),
            author,
            max_backoff: Duration::from_secs(5),
        }
    }
}

#[derive(Default)]
struct Shared {
    /// Per author, highest lamport we hold *with* its sequence number.
    have: BTreeMap<u32, u64>,
    /// Own ops not yet acknowledged, in creation order.
    pending: Vec<StrokeOp>,
    /// Own label table changes not yet acknowledged (or superseded).
    pending_labels: Vec<vb_seg::LabelDef>,
    /// Own note changes not yet acknowledged (or superseded).
    pending_notes: Vec<vb_seg::NoteDef>,
    online: bool,
    head: u64,
}

enum Cmd {
    Op,
    Label,
    Note,
    Cursor([f64; 3]),
}

pub struct SyncClient {
    cmd: tokio::sync::mpsc::UnboundedSender<Cmd>,
    events: mpsc::Receiver<Event>,
    shared: Arc<Mutex<Shared>>,
    author: u32,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl SyncClient {
    /// Start syncing in the background. `have` is what this client already
    /// holds (e.g. restored from its journal), `pending` its own ops the
    /// server has not acknowledged yet.
    pub fn start(
        opts: ClientOptions,
        have: impl IntoIterator<Item = (u32, u64)>,
        pending: Vec<StrokeOp>,
    ) -> Self {
        let shared = Arc::new(Mutex::new(Shared {
            have: have.into_iter().collect(),
            pending,
            pending_labels: Vec::new(),
            pending_notes: Vec::new(),
            online: false,
            head: 0,
        }));
        let (event_tx, events) = mpsc::channel::<Event>();
        let (cmd, cmd_rx) = tokio::sync::mpsc::unbounded_channel::<Cmd>();
        let author = opts.author;
        let sh = shared.clone();
        let thread = std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(run(opts, sh, event_tx, cmd_rx));
        });
        Self {
            cmd,
            events,
            shared,
            author,
            thread: Some(thread),
        }
    }

    pub fn author(&self) -> u32 {
        self.author
    }

    /// Queue an own op: sent now if online, after reconnect otherwise.
    pub fn send_op(&self, op: &StrokeOp) {
        self.shared.lock().unwrap().pending.push(op.clone());
        let _ = self.cmd.send(Cmd::Op);
    }

    /// Queue a label table change: sent now if online, after reconnect
    /// otherwise, until the server has it (or something newer).
    pub fn send_label(&self, def: &vb_seg::LabelDef) {
        self.shared.lock().unwrap().pending_labels.push(def.clone());
        let _ = self.cmd.send(Cmd::Label);
    }

    /// Queue a notes-board change (resent after reconnects until stored).
    pub fn send_note(&self, def: &vb_seg::NoteDef) {
        self.shared.lock().unwrap().pending_notes.push(def.clone());
        let _ = self.cmd.send(Cmd::Note);
    }

    pub fn pending_notes(&self) -> usize {
        self.shared.lock().unwrap().pending_notes.len()
    }

    /// Own label changes waiting for the server.
    pub fn pending_labels(&self) -> usize {
        self.shared.lock().unwrap().pending_labels.len()
    }

    /// Share our crosshair (dropped while offline).
    pub fn send_cursor(&self, world: [f64; 3]) {
        let _ = self.cmd.send(Cmd::Cursor(world));
    }

    pub fn online(&self) -> bool {
        self.shared.lock().unwrap().online
    }

    /// Own ops waiting for the server.
    pub fn pending(&self) -> usize {
        self.shared.lock().unwrap().pending.len()
    }

    /// The room's authoritative version as of the last join.
    pub fn server_head(&self) -> u64 {
        self.shared.lock().unwrap().head
    }

    /// Events received so far, without waiting.
    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Wait up to `timeout` for the next event.
    pub fn wait(&self, timeout: Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }
}

impl Drop for SyncClient {
    fn drop(&mut self) {
        // Closing the command channel ends the background task.
        let (dead, _) = tokio::sync::mpsc::unbounded_channel();
        self.cmd = dead;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn run(
    opts: ClientOptions,
    shared: Arc<Mutex<Shared>>,
    events: mpsc::Sender<Event>,
    mut cmds: tokio::sync::mpsc::UnboundedReceiver<Cmd>,
) {
    let mut backoff = Duration::from_millis(100);
    let mut announced_offline = false;
    loop {
        let reason = match tokio::time::timeout(
            Duration::from_secs(5),
            tokio_tungstenite::connect_async(&opts.url),
        )
        .await
        {
            Ok(Ok((ws, _))) => {
                backoff = Duration::from_millis(100);
                announced_offline = false;
                match connected(&opts, ws, &shared, &events, &mut cmds).await {
                    Ok(Stop::Shutdown) => return,
                    Ok(Stop::Lost(r)) | Err(r) => r,
                }
            }
            Ok(Err(e)) => e.to_string(),
            Err(_) => "connection timed out".to_string(),
        };
        shared.lock().unwrap().online = false;
        if !announced_offline {
            announced_offline = true;
            if events.send(Event::Offline { reason }).is_err() {
                return;
            }
        }
        // Wait before retrying; keep draining commands (ops stay pending).
        let sleep = tokio::time::sleep(backoff);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep => break,
                c = cmds.recv() => if c.is_none() { return },
            }
        }
        backoff = (backoff * 2).min(opts.max_backoff);
    }
}

enum Stop {
    Shutdown,
    Lost(String),
}

async fn connected(
    opts: &ClientOptions,
    ws: Ws,
    shared: &Arc<Mutex<Shared>>,
    events: &mpsc::Sender<Event>,
    cmds: &mut tokio::sync::mpsc::UnboundedReceiver<Cmd>,
) -> Result<Stop, String> {
    let (mut sink, mut stream) = ws.split();
    let have: Vec<(u32, u64)> = shared
        .lock()
        .unwrap()
        .have
        .iter()
        .map(|(a, l)| (*a, *l))
        .collect();
    let join = ClientMsg::Join {
        room: opts.room.clone(),
        name: opts.name.clone(),
        protocol: PROTOCOL,
        author: opts.author,
        have,
    };
    sink.send(Message::Binary(encode(&join).into()))
        .await
        .map_err(|e| e.to_string())?;

    // Welcome: catch up, then resend what the server still lacks.
    let welcome = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match stream.next().await {
                Some(Ok(Message::Binary(b))) => match decode::<ServerMsg>(&b) {
                    Ok(m @ (ServerMsg::Welcome { .. } | ServerMsg::Error(_))) => return Ok(m),
                    _ => continue,
                },
                Some(Ok(_)) => continue,
                Some(Err(e)) => return Err(e.to_string()),
                None => return Err("closed during join".to_string()),
            }
        }
    })
    .await
    .map_err(|_| "join timed out".to_string())??;
    let (head, missing, peers, labels, notes) = match welcome {
        ServerMsg::Welcome {
            head,
            missing,
            peers,
            labels,
            notes,
            ..
        } => (head, missing, peers, labels, notes),
        ServerMsg::Error(e) => {
            let _ = events.send(Event::Error(e.clone()));
            return Err(e);
        }
        _ => unreachable!(),
    };
    for s in missing {
        deliver(opts.author, s.op, s.seq, shared, events);
    }
    for l in labels {
        deliver_label(l, shared, events);
    }
    for n in notes {
        deliver_note(n, shared, events);
    }
    let resend: Vec<StrokeOp> = {
        let mut sh = shared.lock().unwrap();
        sh.online = true;
        sh.head = head;
        let mine = sh.have.get(&opts.author).copied().unwrap_or(0);
        sh.pending
            .iter()
            .filter(|o| o.id.lamport > mine)
            .cloned()
            .collect()
    };
    let _ = events.send(Event::Online { head, peers });
    // Queued label changes: (re)send them all; the server keeps the newest.
    let queued: Vec<vb_seg::LabelDef> = shared.lock().unwrap().pending_labels.clone();
    let mut labels_sent: std::collections::HashSet<(u16, OpId)> = Default::default();
    for d in &queued {
        sink.send(Message::Binary(
            encode(&ClientMsg::Label(crate::protocol::LabelWire::encode(d))).into(),
        ))
        .await
        .map_err(|e| e.to_string())?;
        labels_sent.insert((d.id, d.stamp));
    }
    let queued_notes: Vec<vb_seg::NoteDef> = shared.lock().unwrap().pending_notes.clone();
    let mut notes_sent: std::collections::HashSet<(OpId, OpId)> = Default::default();
    for d in &queued_notes {
        sink.send(Message::Binary(
            encode(&ClientMsg::Note(crate::protocol::NoteWire::encode(d))).into(),
        ))
        .await
        .map_err(|e| e.to_string())?;
        notes_sent.insert((d.id, d.stamp));
    }
    let mut sent_up_to = 0u64;
    for op in &resend {
        sink.send(Message::Binary(
            encode(&ClientMsg::Op(StrokeWire::encode(op))).into(),
        ))
        .await
        .map_err(|e| e.to_string())?;
        sent_up_to = sent_up_to.max(op.id.lamport);
    }

    loop {
        tokio::select! {
            c = cmds.recv() => match c {
                None => {
                    let _ = sink.close().await;
                    return Ok(Stop::Shutdown);
                }
                Some(Cmd::Op) => {
                    let new: Vec<StrokeOp> = shared.lock().unwrap().pending.iter().filter(|o| o.id.lamport > sent_up_to).cloned().collect();
                    for op in new {
                        sink.send(Message::Binary(encode(&ClientMsg::Op(StrokeWire::encode(&op))).into())).await.map_err(|e| e.to_string())?;
                        sent_up_to = sent_up_to.max(op.id.lamport);
                    }
                }
                Some(Cmd::Label) => {
                    let all: Vec<vb_seg::LabelDef> = shared.lock().unwrap().pending_labels.clone();
                    let new: Vec<&vb_seg::LabelDef> = all.iter().filter(|d| !labels_sent.contains(&(d.id, d.stamp))).collect();
                    for d in new {
                        sink.send(Message::Binary(encode(&ClientMsg::Label(crate::protocol::LabelWire::encode(d))).into())).await.map_err(|e| e.to_string())?;
                        labels_sent.insert((d.id, d.stamp));
                    }
                }
                Some(Cmd::Note) => {
                    let all: Vec<vb_seg::NoteDef> = shared.lock().unwrap().pending_notes.clone();
                    let new: Vec<&vb_seg::NoteDef> = all.iter().filter(|d| !notes_sent.contains(&(d.id, d.stamp))).collect();
                    for d in new {
                        sink.send(Message::Binary(encode(&ClientMsg::Note(crate::protocol::NoteWire::encode(d))).into())).await.map_err(|e| e.to_string())?;
                        notes_sent.insert((d.id, d.stamp));
                    }
                }
                Some(Cmd::Cursor(world)) => {
                    sink.send(Message::Binary(encode(&ClientMsg::Cursor { world }).into())).await.map_err(|e| e.to_string())?;
                }
            },
            m = stream.next() => match m {
                Some(Ok(Message::Binary(b))) => {
                    let ev = match decode::<ServerMsg>(&b) {
                        Ok(ServerMsg::Op(s)) => { deliver(opts.author, s.op, s.seq, shared, events); continue }
                        Ok(ServerMsg::Label(l)) => { deliver_label(l, shared, events); continue }
                        Ok(ServerMsg::Note(n)) => { deliver_note(n, shared, events); continue }
                        Ok(ServerMsg::Ack { lamport, seq }) => {
                            // The event goes out under the same lock as the
                            // state change: whoever sees the op acknowledged
                            // can already poll its Ack.
                            let mut sh = shared.lock().unwrap();
                            sh.pending.retain(|o| o.id.lamport != lamport);
                            let e = sh.have.entry(opts.author).or_default();
                            *e = (*e).max(lamport);
                            let ack = Event::Ack { id: OpId { lamport, author: opts.author }, seq };
                            if events.send(ack).is_err() {
                                return Ok(Stop::Shutdown);
                            }
                            continue;
                        }
                        Ok(ServerMsg::Cursor { author, world }) => Event::Cursor { author, world },
                        Ok(ServerMsg::PeerJoined { author, name }) => Event::PeerJoined { author, name },
                        Ok(ServerMsg::PeerLeft { author }) => Event::PeerLeft { author },
                        Ok(ServerMsg::Error(e)) => Event::Error(e),
                        Ok(ServerMsg::Welcome { .. }) => continue,
                        Err(e) => Event::Error(format!("bad message: {e}")),
                    };
                    if events.send(ev).is_err() {
                        return Ok(Stop::Shutdown);
                    }
                }
                Some(Ok(Message::Close(_))) | None => return Ok(Stop::Lost("server closed the connection".into())),
                Some(Ok(_)) => {}
                Some(Err(e)) => return Ok(Stop::Lost(e.to_string())),
            },
        }
    }
}

/// A label table change from the server: clears our queued changes to the
/// same label that it acknowledges or supersedes.
fn deliver_label(
    l: crate::protocol::LabelWire,
    shared: &Arc<Mutex<Shared>>,
    events: &mpsc::Sender<Event>,
) {
    let def = l.decode();
    shared
        .lock()
        .unwrap()
        .pending_labels
        .retain(|p| !(p.id == def.id && p.stamp <= def.stamp));
    let _ = events.send(Event::Label(def));
}

/// A notes-board change from the server (clears what it acknowledges).
fn deliver_note(
    n: crate::protocol::NoteWire,
    shared: &Arc<Mutex<Shared>>,
    events: &mpsc::Sender<Event>,
) {
    let def = n.decode();
    shared
        .lock()
        .unwrap()
        .pending_notes
        .retain(|p| !(p.id == def.id && p.stamp <= def.stamp));
    let _ = events.send(Event::Note(def));
}

/// An op from the server: ours (a late acknowledgement) or a collaborator's.
fn deliver(
    me: u32,
    wire: StrokeWire,
    seq: u64,
    shared: &Arc<Mutex<Shared>>,
    events: &mpsc::Sender<Event>,
) {
    let id = OpId {
        lamport: wire.lamport,
        author: wire.author,
    };
    // State and event change together (see the Ack above).
    let mut sh = shared.lock().unwrap();
    let e = sh.have.entry(wire.author).or_default();
    *e = (*e).max(wire.lamport);
    if wire.author == me {
        sh.pending.retain(|o| o.id != id);
    }
    let _ = events.send(if wire.author == me {
        Event::Ack { id, seq }
    } else {
        Event::Op {
            op: wire.decode(),
            seq,
        }
    });
    drop(sh);
}
