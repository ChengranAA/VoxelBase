//! Offline-first sync client.
//!
//! [`SyncClient::start`] never blocks: a background thread connects,
//! reconnects with backoff when the link drops, and on every (re)join sends
//! the version vector so the server returns only what is missing. Own ops
//! stay *pending* until the server acknowledges them and are resent after
//! each reconnect (the server deduplicates), so edits made offline reach
//! everyone once the network is back.
//!
//! The link is encrypted and both ends prove their device keys
//! ([`crate::transport`]). Own changes go out signed; collaborators'
//! changes are only applied when their author's signature checks out, and
//! the room's history hash is checked as ops arrive in sequence.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use std::collections::HashMap;

use vb_seg::{OpId, StrokeOp};

use crate::identity::{self, DeviceKey, PublicKey};
use crate::protocol::{
    ClientMsg, InkWire, LabelWire, NoteWire, PROTOCOL, PeerInfo, Role, SeqOp, ServerMsg, Signed,
    StrokeWire, ViewWire, chain_next, decode, encode,
};
use crate::transport::{self, Reader, Writer};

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
    /// `server` is the key the server proved (pinned from the first
    /// connection on; a device that did not know it yet can show
    /// [`identity::short_code`] to compare).
    Online {
        head: u64,
        peers: Vec<PeerInfo>,
        server: PublicKey,
        /// What this device may do in the room.
        role: Role,
    },
    /// The server is a share and this device is not let in yet: the
    /// sharer is asked. `code` is what both screens show (ShareRoles 01 A).
    Knocking {
        code: String,
    },
    /// The sharer said no or sent this device away: nothing more is
    /// tried until the client is dropped.
    Refused,
    /// To the sharer: a device knocks; `code` is what its screen shows.
    Knock {
        key: PublicKey,
        name: String,
        code: String,
    },
    /// To the sharer: a knocking device gave up.
    KnockGone {
        key: PublicKey,
    },
    /// Where a collaborator is looking.
    View {
        author: u32,
        view: ViewWire,
    },
    /// On a share: its image (None: it shares none). Answer to
    /// [`SyncClient::ask_image`].
    Image(Option<Box<crate::protocol::ImageWire>>),
    /// On a share: what the sharer also gives beyond its image, by item
    /// id (the whole list; an id gone was taken back). Read one with
    /// [`SyncClient::remote_item`].
    Items(Vec<(u32, crate::protocol::ImageWire)>),
    /// On a share: what it gives (ShareScope Z2–Z3).
    Scope(crate::protocol::ScopeWire),
    /// Someone's role changed (ours included).
    Role {
        author: u32,
        role: Role,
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
    /// A collaborator's stroke in progress (see [`InkWire`]).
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
    /// The server proved another key than the pinned one: nothing is
    /// sent or retried until [`SyncClient::trust_server`] accepts `shown`
    /// (after a person compared [`identity::server_code`] with the
    /// server's), or the client is dropped.
    ServerKeyChanged {
        shown: PublicKey,
    },
}

#[derive(Debug, Clone)]
pub struct ClientOptions {
    /// `host:port` (or `vb://host:port`).
    pub url: String,
    pub room: String,
    pub name: String,
    /// This device's key: its author id is the client's identity.
    pub key: Arc<DeviceKey>,
    /// The server's key, when this device already knows it; otherwise the
    /// first one seen is pinned (and reported as [`Event::ServerKey`]).
    pub server_key: Option<PublicKey>,
    /// Slowest reconnect attempt interval.
    pub max_backoff: Duration,
    /// How long to wait for QUIC before trying TLS on TCP.
    pub quic_wait: Duration,
}

impl ClientOptions {
    pub fn new(url: &str, room: &str, name: &str, key: Arc<DeviceKey>) -> Self {
        Self {
            url: url.into(),
            room: room.into(),
            name: name.into(),
            key,
            server_key: None,
            max_backoff: Duration::from_secs(5),
            quic_wait: Duration::from_secs(2),
        }
    }

    pub fn author(&self) -> u32 {
        self.key.author()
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
    /// Device keys of the authors in this room.
    keys: HashMap<u32, PublicKey>,
    /// The last op whose place in the history hash we know.
    chain: Option<(u64, [u8; 32])>,
    /// Image bricks that came in, per item (0: a share's image, S2d).
    inboxes: HashMap<u32, Arc<crate::image::Inbox>>,
}

enum Cmd {
    Op,
    Label,
    Note,
    Cursor([f64; 3]),
    Ink(InkWire),
    Trust(PublicKey),
    Admit(PublicKey, Option<Role>),
    View(ViewWire),
    Image,
    Bricks(u32, u32, Vec<[u32; 3]>),
    Open(String),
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
            keys: HashMap::new(),
            chain: None,
            inboxes: HashMap::new(),
        }));
        let (event_tx, events) = mpsc::channel::<Event>();
        let (cmd, cmd_rx) = tokio::sync::mpsc::unbounded_channel::<Cmd>();
        let author = opts.author();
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

    /// Pin `key` for this server from now on (after a key change was
    /// checked) and connect again.
    pub fn trust_server(&self, key: PublicKey) {
        let _ = self.cmd.send(Cmd::Trust(key));
    }

    /// As the sharer: let a knocking device in with `role`, change the
    /// role of one already in, or (`None`) refuse / send it away.
    pub fn admit(&self, key: PublicKey, role: Option<Role>) {
        let _ = self.cmd.send(Cmd::Admit(key, role));
    }

    /// Share where we look, for followers (dropped while offline).
    /// On a share of a subject or folder: ask the sharer to open `path`
    /// (the scope lists its room once open).
    pub fn ask_open(&self, path: &str) {
        let _ = self.cmd.send(Cmd::Open(path.to_string()));
    }

    /// On a share: ask for its image ([`Event::Image`] answers).
    pub fn ask_image(&self) {
        let _ = self.cmd.send(Cmd::Image);
    }

    /// The image `wire` describes, read brick by brick over this
    /// connection as it is needed (S2d).
    pub fn remote_image(&self, wire: &crate::protocol::ImageWire) -> crate::image::RemoteImage {
        self.remote_item(0, wire)
    }

    /// Item `item` of [`Event::Items`] (0: the shared image), read brick
    /// by brick over this connection.
    pub fn remote_item(
        &self,
        item: u32,
        wire: &crate::protocol::ImageWire,
    ) -> crate::image::RemoteImage {
        // A new inbox each time: an item given again starts empty.
        let inbox: Arc<crate::image::Inbox> = Default::default();
        self.shared
            .lock()
            .unwrap()
            .inboxes
            .insert(item, inbox.clone());
        // Weak: the image may outlive the connection (the client's thread
        // ends when the client is dropped; reads then come back empty).
        let cmd = self.cmd.downgrade();
        crate::image::RemoteImage::new(
            wire,
            inbox,
            Box::new(move |level, coords| {
                if let Some(cmd) = cmd.upgrade() {
                    let _ = cmd.send(Cmd::Bricks(item, level, coords));
                }
            }),
        )
    }

    pub fn send_view(&self, view: ViewWire) {
        let _ = self.cmd.send(Cmd::View(view));
    }

    /// Share our crosshair (dropped while offline).
    pub fn send_cursor(&self, world: [f64; 3]) {
        let _ = self.cmd.send(Cmd::Cursor(world));
    }

    /// Our stroke in progress, for others to see (dropped while offline).
    pub fn send_ink(&self, ink: InkWire) {
        let _ = self.cmd.send(Cmd::Ink(ink));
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

async fn run(
    mut opts: ClientOptions,
    shared: Arc<Mutex<Shared>>,
    events: mpsc::Sender<Event>,
    mut cmds: tokio::sync::mpsc::UnboundedReceiver<Cmd>,
) {
    let mut backoff = Duration::from_millis(100);
    let mut announced_offline = false;
    loop {
        let link = tokio::time::timeout(
            Duration::from_secs(8),
            transport::connect(&opts.url, &opts.key, opts.server_key, opts.quic_wait),
        )
        .await;
        let reason = match link {
            Ok(Ok(link)) => {
                backoff = Duration::from_millis(100);
                announced_offline = false;
                // First meeting: pin it for every reconnect after.
                opts.server_key.get_or_insert(link.peer);
                let transport::Link {
                    reader,
                    writer,
                    hold,
                    peer,
                    ..
                } = link;
                let mut hold = hold;
                match connected(&opts, peer, reader, writer, &shared, &events, &mut cmds).await {
                    Ok(Stop::Shutdown) => {
                        // Tell the server now: the runtime stops right after.
                        hold.close().await;
                        return;
                    }
                    Ok(Stop::Refused) => {
                        shared.lock().unwrap().online = false;
                        let _ = events.send(Event::Refused);
                        hold.close().await;
                        // Knocking again would only ask the same person.
                        while cmds.recv().await.is_some() {}
                        return;
                    }
                    Ok(Stop::Lost(r)) | Err(r) => r,
                }
            }
            Ok(Err(transport::ConnectError::ServerKey(shown))) => {
                shared.lock().unwrap().online = false;
                if events.send(Event::ServerKeyChanged { shown }).is_err() {
                    return;
                }
                // Retrying cannot help: wait for a person's decision.
                loop {
                    match cmds.recv().await {
                        None => return,
                        Some(Cmd::Trust(k)) => {
                            opts.server_key = Some(k);
                            break;
                        }
                        Some(_) => {}
                    }
                }
                announced_offline = false;
                backoff = Duration::from_millis(100);
                continue;
            }
            Ok(Err(transport::ConnectError::Failed(e))) => e,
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
    Refused,
    Lost(String),
}

async fn put(w: &mut Writer, msg: &ClientMsg) -> Result<(), String> {
    transport::write_frame(w, &encode(msg))
        .await
        .map_err(|e| e.to_string())
}

/// Frames from the server, read on their own task (reading is not
/// cancel-safe, so it must not race the commands in a `select!`).
fn reading(mut reader: Reader) -> tokio::sync::mpsc::Receiver<Result<Vec<u8>, String>> {
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    tokio::spawn(async move {
        loop {
            let r = match transport::read_frame(&mut reader).await {
                Ok(Some(b)) => Ok(b),
                Ok(None) => Err("server closed the connection".to_string()),
                Err(e) => Err(e.to_string()),
            };
            let end = r.is_err();
            if tx.send(r).await.is_err() || end {
                return;
            }
        }
    });
    rx
}

async fn connected(
    opts: &ClientOptions,
    server: PublicKey,
    reader: Reader,
    mut sink: Writer,
    shared: &Arc<Mutex<Shared>>,
    events: &mpsc::Sender<Event>,
    cmds: &mut tokio::sync::mpsc::UnboundedReceiver<Cmd>,
) -> Result<Stop, String> {
    let me = opts.author();
    let room = opts.room.as_str();
    let key = &*opts.key;
    let mut stream = reading(reader);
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
        author: me,
        have,
    };
    put(&mut sink, &join).await?;

    // Welcome (after knocking, on a share): catch up, then resend what the
    // server still lacks. While knocking there is no time limit; commands
    // only mark queued work, which goes out after the welcome.
    let mut knocking = false;
    let welcome = loop {
        let next = if knocking {
            tokio::select! {
                m = stream.recv() => m,
                c = cmds.recv() => match c {
                    None => return Ok(Stop::Shutdown),
                    Some(_) => continue,
                },
            }
        } else {
            tokio::time::timeout(Duration::from_secs(10), stream.recv())
                .await
                .map_err(|_| "join timed out".to_string())?
        };
        match next {
            Some(Ok(b)) => match decode::<ServerMsg>(&b) {
                Ok(m @ (ServerMsg::Welcome { .. } | ServerMsg::Error(_))) => break m,
                Ok(ServerMsg::Waiting) if !knocking => {
                    knocking = true;
                    let code = identity::knock_code(&server, &key.public());
                    if events.send(Event::Knocking { code }).is_err() {
                        return Ok(Stop::Shutdown);
                    }
                }
                Ok(ServerMsg::Refused) => return Ok(Stop::Refused),
                _ => continue,
            },
            Some(Err(e)) => return Err(e),
            None => return Err("closed during join".to_string()),
        }
    };
    let (head, missing, peers, labels, notes, keys, chain, role) = match welcome {
        ServerMsg::Welcome {
            head,
            missing,
            peers,
            labels,
            notes,
            keys,
            chain,
            role,
            ..
        } => (head, missing, peers, labels, notes, keys, chain, role),
        ServerMsg::Error(e) => {
            let _ = events.send(Event::Error(e.clone()));
            return Err(e);
        }
        _ => unreachable!(),
    };
    {
        let mut sh = shared.lock().unwrap();
        sh.keys.extend(keys);
        sh.keys.extend(peers.iter().map(|p| (p.author, p.key)));
        sh.keys.insert(me, key.public());
    }
    // Missing ops come in sequence order: each one's hash follows the one
    // before when they are consecutive.
    for s in missing {
        deliver(me, room, s, shared, events);
    }
    {
        let mut sh = shared.lock().unwrap();
        if sh.chain.is_some_and(|(seq, h)| seq == head && h != chain) {
            let _ = events.send(Event::Error("the room's history does not add up".into()));
        }
        sh.chain = Some((head, chain));
    }
    for l in labels {
        deliver_label(l, room, shared, events);
    }
    for n in notes {
        deliver_note(n, room, shared, events);
    }
    let resend: Vec<StrokeOp> = {
        let mut sh = shared.lock().unwrap();
        sh.online = true;
        sh.head = head;
        let mine = sh.have.get(&me).copied().unwrap_or(0);
        sh.pending
            .iter()
            .filter(|o| o.id.lamport > mine)
            .cloned()
            .collect()
    };
    let _ = events.send(Event::Online {
        head,
        peers,
        server,
        role,
    });
    let label = |d: &vb_seg::LabelDef| ClientMsg::Label(Signed::sign(LabelWire::encode(d), room, key));
    let note = |d: &vb_seg::NoteDef| ClientMsg::Note(Signed::sign(NoteWire::encode(d), room, key));
    let op = |o: &StrokeOp| ClientMsg::Op(Signed::sign(StrokeWire::encode(o), room, key));
    // Queued label changes: (re)send them all; the server keeps the newest.
    let queued: Vec<vb_seg::LabelDef> = shared.lock().unwrap().pending_labels.clone();
    let mut labels_sent: std::collections::HashSet<(u16, OpId)> = Default::default();
    for d in &queued {
        put(&mut sink, &label(d)).await?;
        labels_sent.insert((d.id, d.stamp));
    }
    let queued_notes: Vec<vb_seg::NoteDef> = shared.lock().unwrap().pending_notes.clone();
    let mut notes_sent: std::collections::HashSet<(OpId, OpId)> = Default::default();
    for d in &queued_notes {
        put(&mut sink, &note(d)).await?;
        notes_sent.insert((d.id, d.stamp));
    }
    let mut sent_up_to = 0u64;
    for o in &resend {
        put(&mut sink, &op(o)).await?;
        sent_up_to = sent_up_to.max(o.id.lamport);
    }

    loop {
        tokio::select! {
            c = cmds.recv() => match c {
                None => {
                    let _ = tokio::io::AsyncWriteExt::shutdown(&mut sink).await;
                    return Ok(Stop::Shutdown);
                }
                Some(Cmd::Op) => {
                    let new: Vec<StrokeOp> = shared.lock().unwrap().pending.iter().filter(|o| o.id.lamport > sent_up_to).cloned().collect();
                    for o in new {
                        put(&mut sink, &op(&o)).await?;
                        sent_up_to = sent_up_to.max(o.id.lamport);
                    }
                }
                Some(Cmd::Label) => {
                    let all: Vec<vb_seg::LabelDef> = shared.lock().unwrap().pending_labels.clone();
                    let new: Vec<&vb_seg::LabelDef> = all.iter().filter(|d| !labels_sent.contains(&(d.id, d.stamp))).collect();
                    for d in new {
                        put(&mut sink, &label(d)).await?;
                        labels_sent.insert((d.id, d.stamp));
                    }
                }
                Some(Cmd::Note) => {
                    let all: Vec<vb_seg::NoteDef> = shared.lock().unwrap().pending_notes.clone();
                    let new: Vec<&vb_seg::NoteDef> = all.iter().filter(|d| !notes_sent.contains(&(d.id, d.stamp))).collect();
                    for d in new {
                        put(&mut sink, &note(d)).await?;
                        notes_sent.insert((d.id, d.stamp));
                    }
                }
                Some(Cmd::Cursor(world)) => {
                    put(&mut sink, &ClientMsg::Cursor { world }).await?;
                }
                Some(Cmd::Ink(ink)) => {
                    put(&mut sink, &ClientMsg::Ink(ink)).await?;
                }
                // Already connected with a key that was accepted.
                Some(Cmd::Trust(_)) => {}
                Some(Cmd::View(view)) => {
                    put(&mut sink, &ClientMsg::View(view)).await?;
                }
                Some(Cmd::Admit(key, role)) => {
                    put(&mut sink, &ClientMsg::Admit { key, role }).await?;
                }
                Some(Cmd::Image) => {
                    put(&mut sink, &ClientMsg::Image).await?;
                }
                Some(Cmd::Open(path)) => {
                    put(&mut sink, &ClientMsg::Open { path }).await?;
                }
                Some(Cmd::Bricks(item, level, coords)) => {
                    put(&mut sink, &ClientMsg::Bricks { item, level, coords }).await?;
                }
            },
            m = stream.recv() => match m {
                Some(Ok(b)) => {
                    let ev = match decode::<ServerMsg>(&b) {
                        Ok(ServerMsg::Op(s)) => { deliver(me, room, s, shared, events); continue }
                        Ok(ServerMsg::Label(l)) => { deliver_label(l, room, shared, events); continue }
                        Ok(ServerMsg::Note(n)) => { deliver_note(n, room, shared, events); continue }
                        Ok(ServerMsg::Ack { lamport, seq }) => {
                            // The event goes out under the same lock as the
                            // state change: whoever sees the op acknowledged
                            // can already poll its Ack.
                            let mut sh = shared.lock().unwrap();
                            sh.pending.retain(|o| o.id.lamport != lamport);
                            let e = sh.have.entry(me).or_default();
                            *e = (*e).max(lamport);
                            let ack = Event::Ack { id: OpId { lamport, author: me }, seq };
                            if events.send(ack).is_err() {
                                return Ok(Stop::Shutdown);
                            }
                            continue;
                        }
                        Ok(ServerMsg::Cursor { author, world }) => Event::Cursor { author, world },
                        Ok(ServerMsg::Ink { author, ink }) => Event::Ink { author, ink },
                        Ok(ServerMsg::PeerJoined { author, key, name, role }) => {
                            shared.lock().unwrap().keys.insert(author, key);
                            Event::PeerJoined { author, key, name, role }
                        }
                        Ok(ServerMsg::Knock { key: who, name }) => Event::Knock {
                            code: identity::knock_code(&server, &who),
                            key: who,
                            name,
                        },
                        Ok(ServerMsg::KnockGone { key }) => Event::KnockGone { key },
                        Ok(ServerMsg::Role { author, role }) => Event::Role { author, role },
                        Ok(ServerMsg::View { author, view }) => Event::View { author, view },
                        Ok(ServerMsg::Image(w)) => Event::Image(w),
                        Ok(ServerMsg::Brick { item, level, coord, data }) => {
                            let inbox = shared.lock().unwrap().inboxes.get(&item).cloned();
                            if let Some(inbox) = inbox {
                                inbox.put(level, coord, data);
                            }
                            continue;
                        }
                        Ok(ServerMsg::Scope(s)) => Event::Scope(s),
                        Ok(ServerMsg::Items(list)) => {
                            // Taken back: its bricks are let go here (the
                            // image itself goes when its last reader does).
                            shared.lock().unwrap().inboxes.retain(|id, _| {
                                *id == 0 || list.iter().any(|(i, _)| i == id)
                            });
                            Event::Items(list)
                        }
                        Ok(ServerMsg::Refused) => return Ok(Stop::Refused),
                        Ok(ServerMsg::Waiting) => continue,
                        Ok(ServerMsg::PeerLeft { author }) => Event::PeerLeft { author },
                        Ok(ServerMsg::Error(e)) => Event::Error(e),
                        Ok(ServerMsg::Welcome { .. }) => continue,
                        Err(e) => Event::Error(format!("bad message: {e}")),
                    };
                    if events.send(ev).is_err() {
                        return Ok(Stop::Shutdown);
                    }
                }
                Some(Err(e)) => return Ok(Stop::Lost(e)),
                None => return Ok(Stop::Lost("server closed the connection".into())),
            },
        }
    }
}

/// Whether `author`'s key signed this (unknown authors never do).
fn signed_by<T: crate::protocol::Kind>(
    s: &Signed<T>,
    author: u32,
    room: &str,
    shared: &Arc<Mutex<Shared>>,
) -> bool {
    let key = shared.lock().unwrap().keys.get(&author).copied();
    key.is_some_and(|k| identity::author_of(&k) == author && s.verify(room, &k))
}

/// A label table change from the server: clears our queued changes to the
/// same label that it acknowledges or supersedes.
fn deliver_label(
    l: Signed<LabelWire>,
    room: &str,
    shared: &Arc<Mutex<Shared>>,
    events: &mpsc::Sender<Event>,
) {
    if !signed_by(&l, l.body.author, room, shared) {
        let _ = events.send(Event::Error("a label change without a valid signature was dropped".into()));
        return;
    }
    let def = l.body.decode();
    shared
        .lock()
        .unwrap()
        .pending_labels
        .retain(|p| !(p.id == def.id && p.stamp <= def.stamp));
    let _ = events.send(Event::Label(def));
}

/// A notes-board change from the server (clears what it acknowledges).
fn deliver_note(
    n: Signed<NoteWire>,
    room: &str,
    shared: &Arc<Mutex<Shared>>,
    events: &mpsc::Sender<Event>,
) {
    if !signed_by(&n, n.body.author, room, shared) {
        let _ = events.send(Event::Error("a note change without a valid signature was dropped".into()));
        return;
    }
    let def = n.body.decode();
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
    room: &str,
    s: SeqOp,
    shared: &Arc<Mutex<Shared>>,
    events: &mpsc::Sender<Event>,
) {
    let SeqOp { seq, op: wire, sig, chain } = s;
    let signed = Signed { body: wire, sig };
    if !signed_by(&signed, signed.body.author, room, shared) {
        let _ = events.send(Event::Error(format!(
            "op {seq} has no valid signature of its author; dropped"
        )));
        return;
    }
    let wire = signed.body;
    let id = OpId {
        lamport: wire.lamport,
        author: wire.author,
    };
    // State and event change together (see the Ack above).
    let mut sh = shared.lock().unwrap();
    if let Some((last, h)) = sh.chain
        && last + 1 == seq
        && chain_next(&h, &wire, &signed.sig) != chain
    {
        let _ = events.send(Event::Error("the room's history does not add up".into()));
    }
    sh.chain = Some((seq, chain));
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
