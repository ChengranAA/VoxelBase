//! Glue between a [`Viewer`] and a sync server: offline-first.
//!
//! Starting never waits for the network. Every op is written to a local
//! journal first, so edits made offline (or before a crash) survive a
//! restart and are sent once the server is reachable; the server's sequence
//! numbers — the room's authoritative version — are journalled as they arrive.
//!
//! Identity (board ServerSecure S1): this device's key lives in the
//! keychain (or `device.key` in the settings directory, readable by the
//! user alone) and its author id is who we are in every room. The key of
//! each server met is remembered (`servers.json`, by address) and pinned
//! from then on; a server that shows another key is not connected to until
//! the user checks its code and accepts it (board ShareRoles 01′).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use vb_core::BrickSource;
use vb_sync::{
    ClientOptions, DeviceKey, Event, Journal, KeyPlace, PublicKey, Role, SyncClient, ViewWire,
};

use crate::viewer::{Peer, Viewer};

#[derive(Debug, Clone)]
pub struct SessionOptions {
    pub url: String,
    pub name: String,
    /// A fixed device key (tests); otherwise this device's own. Only this
    /// device's own key remembers the servers it met (`servers.json`).
    pub key: Option<Arc<DeviceKey>>,
    /// Journal directory (default: `<cache>/sessions`).
    pub journal_dir: Option<PathBuf>,
    /// The server's key when it is already known another way (our own
    /// share, a share heard on the network): pinned, not remembered.
    pub server_key: Option<PublicKey>,
}

/// Connection state shown in the UI.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    Connecting,
    Online,
    Offline(String),
}

/// A layer given by the sharer, coming in whole (None: it did not).
type Arriving = std::sync::mpsc::Receiver<Option<vb_core::Volume<f32>>>;

/// A layer given by the sharer, on its way.
struct Incoming {
    id: u32,
    /// Its file name.
    name: String,
    /// Its look as the sharer last set it.
    look: String,
    rx: Arriving,
}

/// A collaboration session for one viewer.
pub struct Session {
    client: SyncClient,
    journal: Journal,
    last_cursor: Option<[f64; 3]>,
    /// When our stroke in progress last went out, and whether one is out
    /// (others show it until it ends).
    ink_sent: Option<std::time::Instant>,
    inking: bool,
    pub link: Link,
    /// Last error the server reported.
    pub error: Option<String>,
    url: String,
    /// Whether the server's key was pinned before this session.
    known_server: bool,
    /// Whether this is the device's own key (it remembers servers).
    own_device: bool,
    /// The server showed another key than the pinned one: what it showed,
    /// waiting for the user.
    changed_key: Option<PublicKey>,
    /// What this device may do in the room (known once in).
    pub role: Option<Role>,
    /// Knocking on a share: the code both screens show, until let in.
    pub knocking: Option<String>,
    /// The sharer said no (or sent this device away).
    pub refused: bool,
    /// As the sharer: devices knocking, oldest first.
    pub knocks: Vec<Knock>,
    /// Just let in after knocking (the app remembers the sharer's device,
    /// ShareRoles 01′); taken by the app.
    pub let_in: bool,
    /// Everyone else's role, by author.
    pub roles: BTreeMap<u32, Role>,
    /// Everyone else's device key, by author (to change their role).
    keys: BTreeMap<u32, PublicKey>,
    /// Where each collaborator last said they look.
    views: BTreeMap<u32, ViewWire>,
    /// Who this device follows (board Share 05): their crosshair, centre
    /// and zoom are copied here as they move.
    pub following: Option<u32>,
    /// Moved on our own while following: copying waits for `come_back`.
    pub detached: bool,
    /// The view last copied in (to notice our own moves).
    applied: Option<ViewWire>,
    /// The view last sent.
    last_view: Option<ViewWire>,
    /// On a share: the sharer's author id (the server's key is theirs).
    sharer: Option<u32>,
    /// Events that came before this session existed (a joiner without
    /// the file, while its image was fetched).
    backlog: Vec<Event>,
    /// On a joined share: layers the sharer gave, coming in (item id,
    /// name, the whole volume when here).
    incoming: Vec<Incoming>,
    /// What the sharer gave or took back since the UI last looked: (file
    /// name, given), for a toast (ShareFiles 03, 04).
    pub given_news: Vec<(String, bool)>,
    /// What we look at is outside the share (the sharer on another file):
    /// followers hear only that (ShareFlow 05).
    pub away: bool,
    /// The rest of our view as the app writes it (layout, main view,
    /// frame, window…), sent to followers with the crosshair.
    pub view_look: String,
    /// Following: the followed one's view text, new since the app last
    /// took it (ShareScope 04 A).
    pub followed_look: Option<String>,
    /// The look last handed to the app.
    applied_look: String,
    /// The 3D camera (target, yaw, pitch, radius) last taken from the one
    /// followed: ours moving away from it is our own move.
    pub applied_camera: Option<[f64; 6]>,
    /// Glide to where the followed one looks (ShareScope 05 A); off:
    /// jump (reduced motion).
    pub glide: bool,
    /// A glide under way: from, to, started.
    gliding: Option<(ViewWire, ViewWire, std::time::Instant)>,
    /// The room this session is in.
    room: String,
    /// On a share: what it gives, as the sharer last said (ShareScope
    /// Z2–Z3).
    pub scope: Option<vb_sync::ScopeWire>,
    /// The one followed looks at another room of the share: the app
    /// goes there (taken by it).
    pub followed_block: Option<String>,
    /// The room last handed to the app that way.
    asked_block: String,
    /// As the sharer, in the background: the share's room actually
    /// looked at (followers here go there, ShareScope Z2).
    pub looking_at: Option<String>,
}

/// How long a follower glides to a new place.
const GLIDE: std::time::Duration = std::time::Duration::from_millis(240);

fn view_of(v: &Viewer) -> ViewWire {
    ViewWire {
        cursor: v.cursor,
        pan: v.pan,
        zoom: v.zoom,
        away: false,
        block: String::new(),
        look: String::new(),
    }
}

/// `from` moved `k` (0…1) of the way to `to`, onto `viewer`. The zoom
/// moves in proportion (a doubling takes as long as a halving).
fn put_view(viewer: &mut Viewer, from: &ViewWire, k: f64, to: &ViewWire) {
    let mix = |a: f64, b: f64| a + (b - a) * k;
    for i in 0..3 {
        viewer.cursor[i] = mix(from.cursor[i], to.cursor[i]);
        viewer.pan[i] = mix(from.pan[i], to.pan[i]);
    }
    viewer.zoom = if from.zoom > 0.0 && to.zoom > 0.0 {
        (from.zoom.ln() + (to.zoom.ln() - from.zoom.ln()) * k).exp()
    } else {
        to.zoom
    };
}

fn near(a: &ViewWire, b: &ViewWire) -> bool {
    let close = |x: f64, y: f64| (x - y).abs() < 1e-6;
    (0..3).all(|i| close(a.cursor[i], b.cursor[i]) && close(a.pan[i], b.pan[i]))
        && close(a.zoom, b.zoom)
}

/// A device knocking on this device's share (board ShareRoles 01 A).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Knock {
    pub key: PublicKey,
    pub name: String,
    /// Six digits its screen shows too.
    pub code: String,
    /// Whether this device knows it (ShareRoles 01′).
    pub met: crate::known::Met,
}

/// A server whose key differs from the one this device knew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedServer {
    /// `host:port`.
    pub address: String,
    /// Six digits from the key it showed (the server prints the same at start).
    pub code: String,
}

/// A server this device has met and pinned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownServer {
    pub address: String,
    pub code: String,
    pub fingerprint: String,
}

/// This device as other devices see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThisDevice {
    /// Short printable form of its public key, for people to compare.
    pub fingerprint: String,
    /// Whether the private key is in the keychain (else in a file).
    pub in_keychain: bool,
}

/// This device's key, made on first use: in the system keychain (macOS); a settings directory set by
/// `$VOXELBASE_CONFIG` (tests, a second profile) keeps its key in its own
/// `device.key` and never touches the keychain.
pub fn device_key() -> Result<Arc<DeviceKey>, String> {
    device_key_and_place().map(|(k, _)| k)
}

fn device_key_and_place() -> Result<(Arc<DeviceKey>, KeyPlace), String> {
    let file = crate::config::path("device.key");
    let key = if crate::config::overridden() {
        DeviceKey::load_or_create(&file).map(|k| (k, KeyPlace::File))
    } else {
        DeviceKey::load_or_create_secure(&file)
    };
    key.map(|(k, p)| (Arc::new(k), p))
        .map_err(|e| format!("device key {}: {e}", file.display()))
}

/// Collaboration turned off (board CollabSwitch 03 B): no trace left.
/// This device's key (the keychain's item and `device.key`), the servers
/// and devices it knew, and what shares left in the cache. Turned on
/// again, it is a new device to everyone.
pub fn forget_collaboration() -> Result<(), String> {
    let file = crate::config::path("device.key");
    DeviceKey::forget(&file, !crate::config::overridden())
        .map_err(|e| format!("device key {}: {e}", file.display()))?;
    for name in ["servers.json", "devices.json", "share-cache.json"] {
        let p = crate::config::path(name);
        match std::fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("{}: {e}", p.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// This device's fingerprint and where its key is kept (reads the
/// keychain: call when the user asks, not every frame).
pub fn this_device() -> Result<ThisDevice, String> {
    let (key, place) = device_key_and_place()?;
    Ok(ThisDevice {
        fingerprint: grouped(&vb_sync::identity::fingerprint(&key.public())),
        in_keychain: place == KeyPlace::Keychain,
    })
}

/// `7f3a91c2…` as `7F3A 91C2`: the first eight hex digits in two groups.
fn grouped(hex: &str) -> String {
    let h = hex.to_uppercase();
    format!("{} {}", &h[..4.min(h.len())], &h[4.min(h.len())..8.min(h.len())])
}

/// The servers this device has met, by address.
pub fn known_server_list() -> Vec<KnownServer> {
    known_servers()
        .into_iter()
        .filter_map(|(address, k)| {
            let key = unhex(&k)?;
            Some(KnownServer {
                address,
                code: vb_sync::identity::server_code(&key),
                fingerprint: grouped(&k),
            })
        })
        .collect()
}

/// Forget a server's key: the next connection meets it as new.
pub fn forget_server(address: &str) -> Result<(), String> {
    let mut known = known_servers();
    if known.remove(address).is_some() {
        crate::config::save(&servers_file(), &known).map_err(|e| format!("servers.json: {e}"))?;
    }
    Ok(())
}

fn servers_file() -> PathBuf {
    crate::config::path("servers.json")
}

/// Server keys this device has met, by address (hex).
fn known_servers() -> BTreeMap<String, String> {
    crate::config::load(&servers_file(), |_| BTreeMap::new()).unwrap_or_default()
}

fn hex(k: &PublicKey) -> String {
    k.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<PublicKey> {
    let v: Option<Vec<u8>> = (0..s.len())
        .step_by(2)
        .map(|i| s.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok()))
        .collect();
    v?.try_into().ok()
}

fn server_address(url: &str) -> String {
    vb_sync::transport::parse_addr(url).to_string()
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    })
}

impl Session {
    /// Open the journal for the viewer's data on `url`, restore what it
    /// holds into the viewer, and start syncing in the background. Must be
    /// called before any local edit.
    pub fn start(
        opts: &SessionOptions,
        image: &dyn BrickSource,
        viewer: &mut Viewer,
    ) -> Result<Self, String> {
        Self::start_in(opts, None, image, viewer)
    }

    /// The same in `room` (None: the one the image and labels name). A
    /// share's file keeps the room it was offered in while its labels
    /// change (ShareScope Z2).
    pub fn start_in(
        opts: &SessionOptions,
        room: Option<&str>,
        image: &dyn BrickSource,
        viewer: &mut Viewer,
    ) -> Result<Self, String> {
        let room = room.map_or_else(|| vb_sync::room_id(image, &viewer.seg.labels), str::to_string);
        let dir = opts
            .journal_dir
            .clone()
            .unwrap_or_else(|| vb_store::default_cache_dir().join("sessions"));
        let path = dir.join(format!("{room}-{:08x}.journal", fnv(&opts.url) as u32));
        let key = match &opts.key {
            Some(k) => k.clone(),
            None => device_key()?,
        };
        // The journal's identity is the key's: edits an earlier identity
        // left unsent there now count as someone else's.
        let (journal, restored) = Journal::open(&path, Some(key.author()))
            .map_err(|e| format!("journal {}: {e}", path.display()))?;
        if !viewer.join_session(restored.author, &restored.ops, std::iter::empty()) {
            return Err("join before editing".into());
        }
        for d in &restored.labels {
            viewer.apply_label_def(d);
        }
        for d in &restored.notes {
            viewer.apply_note_def(d, true);
        }
        viewer.user_name = opts.name.clone();
        let own_device = opts.key.is_none();
        let mut client_opts = ClientOptions::new(&opts.url, &room, &opts.name, key);
        if let Some(k) = opts.server_key {
            client_opts.server_key = Some(k);
        } else if own_device {
            client_opts.server_key = known_servers()
                .get(&server_address(&opts.url))
                .and_then(|k| unhex(k));
        }
        // A test key, or a key given with the options, pins the server for
        // this session only.
        let known_server =
            !own_device || opts.server_key.is_some() || client_opts.server_key.is_some();
        let client = SyncClient::start(client_opts, restored.have(), restored.pending());
        // Own table changes: the server keeps whichever is newest.
        for d in restored.own_labels() {
            client.send_label(&d);
        }
        for d in restored.own_notes() {
            client.send_note(&d);
        }
        Ok(Self {
            client,
            journal,
            last_cursor: None,
            ink_sent: None,
            inking: false,
            link: Link::Connecting,
            error: None,
            url: opts.url.clone(),
            known_server,
            own_device,
            changed_key: None,
            role: None,
            knocking: None,
            refused: false,
            knocks: Vec::new(),
            let_in: false,
            roles: BTreeMap::new(),
            keys: BTreeMap::new(),
            views: BTreeMap::new(),
            following: None,
            detached: false,
            applied: None,
            last_view: None,
            sharer: opts.server_key.map(|k| vb_sync::identity::author_of(&k)),
            backlog: Vec::new(),
            incoming: Vec::new(),
            given_news: Vec::new(),
            away: false,
            view_look: String::new(),
            followed_look: None,
            applied_look: String::new(),
            applied_camera: None,
            glide: true,
            gliding: None,
            room: room.to_string(),
            scope: None,
            followed_block: None,
            asked_block: String::new(),
            looking_at: None,
        })
    }

    /// The room this session is in.
    pub fn room(image: &dyn BrickSource, viewer: &Viewer) -> String {
        vb_sync::room_id(image, &viewer.seg.labels)
    }

    /// A joiner without the file (S2d): take over the connection that
    /// fetched the image, with what it heard meanwhile. The journal is
    /// fresh (a share is temporary, ShareFlow 10).
    pub fn with_client(
        opts: &SessionOptions,
        room: &str,
        client: SyncClient,
        backlog: Vec<Event>,
        viewer: &mut Viewer,
    ) -> Result<Self, String> {
        let dir = opts
            .journal_dir
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join("voxelbase-joined"));
        let path = dir.join(format!("{room}-{:08x}.journal", fnv(&opts.url) as u32));
        let _ = std::fs::remove_file(&path);
        let (journal, _) = Journal::open(&path, Some(client.author()))
            .map_err(|e| format!("journal {}: {e}", path.display()))?;
        if !viewer.join_session(client.author(), &[], std::iter::empty()) {
            return Err("join before editing".into());
        }
        viewer.user_name = opts.name.clone();
        Ok(Self {
            client,
            journal,
            last_cursor: None,
            ink_sent: None,
            inking: false,
            link: Link::Connecting,
            error: None,
            url: opts.url.clone(),
            known_server: true,
            own_device: false,
            changed_key: None,
            role: None,
            knocking: None,
            refused: false,
            knocks: Vec::new(),
            let_in: false,
            roles: BTreeMap::new(),
            keys: BTreeMap::new(),
            views: BTreeMap::new(),
            following: None,
            detached: false,
            applied: None,
            last_view: None,
            sharer: opts.server_key.map(|k| vb_sync::identity::author_of(&k)),
            backlog,
            incoming: Vec::new(),
            given_news: Vec::new(),
            away: false,
            view_look: String::new(),
            followed_look: None,
            applied_look: String::new(),
            applied_camera: None,
            glide: true,
            gliding: None,
            room: room.to_string(),
            scope: None,
            followed_block: None,
            asked_block: String::new(),
            looking_at: None,
        })
    }

    /// The server showed another key and waits for the user's decision.
    pub fn changed_server(&self) -> Option<ChangedServer> {
        self.changed_key.map(|k| ChangedServer {
            address: server_address(&self.url),
            code: vb_sync::identity::server_code(&k),
        })
    }

    /// The codes matched: pin the key the server showed and connect.
    pub fn accept_changed_server(&mut self) {
        let Some(k) = self.changed_key.take() else {
            return;
        };
        if self.own_device {
            let mut known = known_servers();
            known.insert(server_address(&self.url), hex(&k));
            if let Err(e) = crate::config::save(&servers_file(), &known) {
                self.error = Some(format!("servers.json: {e}"));
            }
        }
        self.known_server = true;
        self.link = Link::Connecting;
        self.client.trust_server(k);
    }

    /// Do not connect: edits stay in the journal, the old key stays pinned.
    pub fn refuse_changed_server(&mut self) {
        if self.changed_key.take().is_some() {
            self.link = Link::Offline(
                crate::i18n::tr(
                    "服务器的钥匙和上次不同，没有连",
                    "the server's key changed; not connected",
                )
                .to_string(),
            );
        }
    }

    pub fn author(&self) -> u32 {
        self.client.author()
    }

    /// As the sharer: let `key` in with `role`, change its role, or (None)
    /// refuse it / send it away.
    pub fn admit(&mut self, key: PublicKey, role: Option<Role>) {
        // Let in: known from now on, with this role (ShareRoles 01′).
        if let (Some(r), Some(k)) = (role, self.knocks.iter().find(|k| k.key == key)) {
            let _ = crate::known::remember(&key, &k.name, Some(r));
        }
        self.knocks.retain(|k| k.key != key);
        if role.is_none() {
            self.roles.remove(&vb_sync::identity::author_of(&key));
        }
        self.client.admit(key, role);
    }

    /// On a share: who shares it.
    pub fn sharer(&self) -> Option<u32> {
        self.sharer.filter(|&a| a != self.client.author())
    }

    /// Follow `author` (or stop following).
    pub fn follow(&mut self, author: Option<u32>) {
        self.following = author;
        self.detached = false;
        self.applied = None;
        self.applied_look.clear();
        self.applied_camera = None;
        self.gliding = None;
    }

    /// Back to where the person followed looks (F after moving away).
    pub fn come_back(&mut self) {
        self.detached = false;
        self.applied = None;
        self.applied_look.clear();
        self.applied_camera = None;
    }

    /// Our 3D camera now: turned, moved or zoomed by us while following,
    /// we stop copying until F, as in the slices. Whether that happened.
    pub fn own_3d(&mut self, camera: [f64; 6]) -> bool {
        let moved = self.applied_camera.is_some_and(|a| {
            let scale = a[5].abs().max(1.0);
            (0..3).any(|k| (a[k] - camera[k]).abs() > 1e-6 * scale)
                || (3..5).any(|k| (a[k] - camera[k]).abs() > 1e-6)
                || (a[5] - camera[5]).abs() > 1e-6 * scale
        });
        if self.following.is_some() && !self.detached && moved {
            self.detached = true;
            self.gliding = None;
            self.applied_camera = None;
            return true;
        }
        false
    }

    /// `v` is in another room of the share: the app is asked to go
    /// there, once per room.
    fn elsewhere(&mut self, v: &ViewWire) -> bool {
        if v.block.is_empty() || v.block == self.room {
            self.asked_block.clear();
            return false;
        }
        if self.asked_block != v.block {
            self.asked_block = v.block.clone();
            self.followed_block = Some(v.block.clone());
        }
        true
    }

    /// The room this session is in.
    pub fn room_name(&self) -> &str {
        &self.room
    }

    /// On a share of a subject or folder: ask the sharer to open `path`.
    pub fn ask_open(&self, path: &str) {
        self.client.ask_open(path);
    }

    /// Whether the one followed looks at something outside the share.
    pub fn followed_away(&self) -> bool {
        self.following
            .and_then(|a| self.views.get(&a))
            .is_some_and(|v| v.away)
    }

    /// As the sharer: send the person `author` away (they cannot knock
    /// again while this share lasts).
    pub fn send_away(&mut self, author: u32) {
        if let Some(k) = self.keys.remove(&author) {
            self.roles.remove(&author);
            self.client.admit(k, None);
        }
    }

    /// As the sharer: give the person `author` another role (remembered
    /// for their device's next knock).
    pub fn set_role(&mut self, author: u32, role: Role) {
        if let Some(k) = self.keys.get(&author).copied() {
            self.roles.insert(author, role);
            self.client.admit(k, Some(role));
            let _ = crate::known::set_role(&k, role);
        }
    }

    /// Own edits (strokes and label changes) the server has not acknowledged yet.
    pub fn pending(&self) -> usize {
        self.client.pending() + self.client.pending_labels() + self.client.pending_notes()
    }

    pub fn online(&self) -> bool {
        self.link == Link::Online
    }

    /// Our stroke as it is drawn, twenty times a second: the bricks it
    /// wrote to meanwhile. When it ends, word that it did (its op, sent
    /// before, replaces it for the others).
    fn send_ink(&mut self, viewer: &mut Viewer) {
        if self.ink_sent.is_some_and(|t| t.elapsed() < INK_EVERY) {
            return;
        }
        match viewer.take_ink() {
            Some(bricks) if !bricks.is_empty() => {
                let bricks = bricks
                    .into_iter()
                    .filter_map(|(c, b)| {
                        let raw: Vec<u8> = b.iter().flat_map(|v| v.to_le_bytes()).collect();
                        let packed = vb_store::codec::pack(vb_core::BrickType::U16, &raw).ok()??;
                        Some((c.0, packed))
                    })
                    .collect();
                self.client.send_ink(vb_sync::InkWire { bricks });
                self.ink_sent = Some(std::time::Instant::now());
                self.inking = true;
            }
            Some(_) => {}
            None if self.inking => {
                self.client.send_ink(vb_sync::InkWire::default());
                self.inking = false;
            }
            None => {}
        }
    }

    /// Journal and send local ops and cursor moves, apply what arrived.
    /// Returns whether anything changed (needs a redraw).
    pub fn pump(&mut self, viewer: &mut Viewer) -> bool {
        let mut changed = false;
        for op in viewer.take_outbox() {
            self.journal.record_op(&op, None);
            self.client.send_op(&op);
            changed = true;
        }
        for d in viewer.take_note_outbox() {
            self.journal.record_note(&d);
            self.client.send_note(&d);
            changed = true;
        }
        for d in viewer.take_label_outbox() {
            self.journal.record_label(&d);
            self.client.send_label(&d);
            changed = true;
        }
        self.send_ink(viewer);
        if self.last_cursor != Some(viewer.cursor) {
            self.last_cursor = Some(viewer.cursor);
            self.client.send_cursor(viewer.cursor);
        }
        // Our own move while following: stop copying until F.
        let mut now = view_of(viewer);
        if self.following.is_some()
            && !self.detached
            && self.applied.as_ref().is_some_and(|a| !near(a, &now))
        {
            self.detached = true;
            self.gliding = None;
            changed = true;
        }
        now.away = self.away;
        now.look = self.view_look.clone();
        if !self.away {
            now.block = self.looking_at.clone().unwrap_or_else(|| self.room.clone());
        }
        if self.last_view.as_ref().is_none_or(|l| {
            !near(l, &now) || l.away != now.away || l.look != now.look || l.block != now.block
        })
        {
            self.last_view = Some(now.clone());
            self.client.send_view(now);
        }
        let changed_role = self.pump_events(viewer);
        changed |= self.take_arrived(viewer);
        // Copy where the person followed looks; nothing while they look
        // outside the share (stay where we are).
        if let Some(a) = self.following
            && !self.detached
            && let Some(v) = self.views.get(&a).cloned()
            && !v.away
            && !self.elsewhere(&v)
        {
            if !v.look.is_empty() && v.look != self.applied_look {
                self.applied_look = v.look.clone();
                self.followed_look = Some(v.look.clone());
                changed = true;
            }
            let target_moved = self
                .gliding
                .as_ref()
                .map_or_else(|| self.applied.as_ref().is_none_or(|p| !near(p, &v)), |g| !near(&g.1, &v));
            if target_moved {
                let from = view_of(viewer);
                self.gliding = (self.glide && self.applied.is_some())
                    .then(|| (from, v.clone(), std::time::Instant::now()));
                if self.gliding.is_none() {
                    put_view(viewer, &v, 1.0, &v);
                    self.applied = Some(view_of(viewer));
                }
                changed = true;
            }
            if let Some((from, to, t0)) = self.gliding.clone() {
                let k = (t0.elapsed().as_secs_f64() / GLIDE.as_secs_f64()).min(1.0);
                // Quick, then slow.
                let e = 1.0 - (1.0 - k).powi(3);
                put_view(viewer, &from, e, &to);
                self.applied = Some(view_of(viewer));
                if k >= 1.0 {
                    self.gliding = None;
                }
                changed = true;
            }
        }
        // A role that may not paint makes every tool only point (04 B).
        let read_only = self.role.is_some_and(|r| !r.can_edit());
        let no_notes = self.role.is_some_and(|r| !r.can_note());
        if viewer.read_only != read_only || viewer.no_notes != no_notes {
            viewer.read_only = read_only;
            viewer.no_notes = no_notes;
            changed = true;
        }
        changed || changed_role
    }

    /// The sharer's list of what it gives beyond the image: fetch what is
    /// new (whole, in the background), drop what was taken back.
    fn take_items(&mut self, list: Vec<(u32, vb_sync::ImageWire)>, viewer: &mut Viewer) {
        if self.sharer.is_none() || self.sharer == Some(self.client.author()) {
            return;
        }
        let listed = |id: u32| list.iter().any(|(i, _)| *i == id);
        // Taken back: fades from here, and its voxels are let go.
        let before = viewer.overlays.len();
        let mut gone = Vec::new();
        viewer.overlays.retain(|l| match l.given {
            Some(id) if !listed(id) => {
                gone.push(l.name.clone());
                false
            }
            _ => true,
        });
        if viewer.overlays.len() != before {
            viewer.current_overlay = viewer
                .current_overlay
                .min(viewer.overlays.len().saturating_sub(1));
        }
        self.incoming.retain(|i| listed(i.id));
        self.given_news.extend(gone.into_iter().map(|n| (n, false)));
        for (id, wire) in list {
            // Already here or coming: the sharer may have changed its look.
            if let Some(l) = viewer.overlays.iter_mut().find(|l| l.given == Some(id)) {
                if !wire.look.is_empty() && l.shared_look() != wire.look {
                    l.set_shared_look(&wire.look);
                }
                continue;
            }
            if let Some(i) = self.incoming.iter_mut().find(|i| i.id == id) {
                i.look = wire.look;
                continue;
            }
            let remote = self.client.remote_item(id, &wire);
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(remote.whole(std::time::Duration::from_secs(120)));
            });
            self.incoming.push(Incoming {
                id,
                name: wire.name,
                look: wire.look,
                rx,
            });
        }
    }

    /// Layers that came in whole: on as layers.
    fn take_arrived(&mut self, viewer: &mut Viewer) -> bool {
        let mut changed = false;
        let mut i = 0;
        while i < self.incoming.len() {
            let got = match self.incoming[i].rx.try_recv() {
                Ok(v) => Some(v),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
            };
            let Some(got) = got else {
                i += 1;
                continue;
            };
            let Incoming { id, name, look, .. } = self.incoming.remove(i);
            if let Some(vol) = got {
                let stem = vb_core::nifti::file_stem(&name)
                    .map(str::to_string)
                    .unwrap_or_else(|| name.clone());
                let mut l = crate::overlays::Layer::new(stem, None, vol);
                l.given = Some(id);
                if !look.is_empty() {
                    l.set_shared_look(&look);
                }
                viewer.overlays.push(l);
                viewer.current_overlay = viewer.overlays.len() - 1;
                self.given_news.push((name, true));
                changed = true;
            }
        }
        changed
    }

    fn pump_events(&mut self, viewer: &mut Viewer) -> bool {
        let mut changed = false;
        let mut events = std::mem::take(&mut self.backlog);
        events.extend(self.client.poll());
        for ev in events {
            changed = true;
            match ev {
                Event::Op { op, seq } => {
                    self.journal.record_op(&op, Some(seq));
                    viewer.apply_remote(&op, seq);
                }
                Event::Ack { id, seq } => {
                    self.journal.record_ack(id, seq);
                    viewer.acknowledge(id, seq);
                }
                Event::Online {
                    peers,
                    server,
                    role,
                    ..
                } => {
                    self.link = Link::Online;
                    self.error = None;
                    self.role = Some(role);
                    self.let_in |= self.knocking.take().is_some();
                    self.roles = peers.iter().map(|p| (p.author, p.role)).collect();
                    self.keys = peers.iter().map(|p| (p.author, p.key)).collect();
                    if !self.known_server {
                        // First meeting: remember it (pinned from now on).
                        self.known_server = true;
                        let mut known = known_servers();
                        known.insert(server_address(&self.url), hex(&server));
                        if let Err(e) = crate::config::save(&servers_file(), &known) {
                            self.error = Some(format!("servers.json: {e}"));
                        }
                    }
                    viewer.peers = peers
                        .into_iter()
                        .map(|p| {
                            (
                                p.author,
                                Peer {
                                    name: p.name,
                                    cursor: p.cursor,
                                },
                            )
                        })
                        .collect();
                    // Re-announce where we are.
                    self.client.send_cursor(viewer.cursor);
                    self.last_view = None;
                    // Following is the role's point (ShareRoles 03).
                    if role == Role::Follow && self.following.is_none() {
                        self.follow(self.sharer());
                    }
                }
                Event::Offline { reason } => {
                    self.link = Link::Offline(reason);
                    viewer.peers.clear();
                    viewer.drop_ink();
                }
                Event::Cursor { author, world } => viewer.peer_cursor(author, world),
                Event::Ink { author, ink } => viewer.peer_ink(author, unpack_ink(ink)),
                Event::PeerJoined {
                    author,
                    key,
                    name,
                    role,
                } => {
                    self.roles.insert(author, role);
                    self.keys.insert(author, key);
                    viewer.peer_joined(author, name)
                }
                Event::PeerLeft { author } => {
                    self.roles.remove(&author);
                    viewer.peer_left(author)
                }
                Event::Knocking { code } => {
                    self.knocking = Some(code);
                    self.link = Link::Connecting;
                }
                Event::Refused => {
                    self.refused = true;
                    self.knocking = None;
                    self.role = None;
                    self.link = Link::Offline(
                        crate::i18n::tr("分享的人没有让你进", "the sharer did not let you in")
                            .to_string(),
                    );
                    viewer.peers.clear();
                }
                Event::Knock { key, name, code } => {
                    if !self.knocks.iter().any(|k| k.key == key) {
                        let met = crate::known::met(&key, &name);
                        self.knocks.push(Knock {
                            key,
                            name,
                            code,
                            met,
                        });
                    }
                }
                Event::KnockGone { key } => self.knocks.retain(|k| k.key != key),
                Event::View { author, view } => {
                    self.views.insert(author, view);
                }
                // Asked for only while a joiner fetches (share::Fetch).
                Event::Image(_) => {}
                Event::Scope(s) => self.scope = Some(s),
                Event::Items(list) => self.take_items(list, viewer),
                Event::Role { author, role } => {
                    if author == self.client.author() {
                        self.role = Some(role);
                        if role == Role::Follow && self.following.is_none() {
                            self.follow(self.sharer());
                        }
                    } else {
                        self.roles.insert(author, role);
                    }
                }
                Event::Note(d) => {
                    self.journal.record_note(&d);
                    viewer.apply_note_def(&d, false);
                }
                Event::Label(d) => {
                    self.journal.record_label(&d);
                    viewer.apply_label_def(&d);
                }
                Event::Error(e) => self.error = Some(e),
                Event::ServerKeyChanged { shown } => {
                    self.changed_key = Some(shown);
                    self.link = Link::Offline(
                        crate::i18n::tr("服务器的钥匙和上次不同", "the server's key changed")
                            .to_string(),
                    );
                    viewer.peers.clear();
                }
            }
        }
        changed
    }
}

/// How often our stroke in progress goes out.
const INK_EVERY: std::time::Duration = std::time::Duration::from_millis(50);

/// A collaborator's stroke in progress as it came (see `vb_sync::InkWire`);
/// a brick that does not unpack is left out.
fn unpack_ink(ink: vb_sync::InkWire) -> Vec<(vb_core::BrickCoord, Vec<u16>)> {
    let ty = vb_core::BrickType::U16;
    let filter = vb_store::codec::Filter::for_type(ty);
    ink.bricks
        .into_iter()
        .filter_map(|(c, data)| {
            let raw = vb_store::codec::unpack(&data, ty, filter).ok()?;
            let b = raw.as_chunks::<2>().0.iter().map(|e| u16::from_ne_bytes(*e)).collect();
            Some((vb_core::BrickCoord(c), b))
        })
        .collect()
}

