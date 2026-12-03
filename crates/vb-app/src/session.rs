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
use vb_sync::{ClientOptions, DeviceKey, Event, Journal, KeyPlace, PublicKey, SyncClient};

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

/// A collaboration session for one viewer.
pub struct Session {
    client: SyncClient,
    journal: Journal,
    last_cursor: Option<[f64; 3]>,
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
        let room = vb_sync::room_id(image, &viewer.seg.labels);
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
            link: Link::Connecting,
            error: None,
            url: opts.url.clone(),
            known_server,
            own_device,
            changed_key: None,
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

    /// Own edits (strokes and label changes) the server has not acknowledged yet.
    pub fn pending(&self) -> usize {
        self.client.pending() + self.client.pending_labels() + self.client.pending_notes()
    }

    pub fn online(&self) -> bool {
        self.link == Link::Online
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
        if self.last_cursor != Some(viewer.cursor) {
            self.last_cursor = Some(viewer.cursor);
            self.client.send_cursor(viewer.cursor);
        }
        for ev in self.client.poll() {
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
                Event::Online { peers, server, .. } => {
                    self.link = Link::Online;
                    self.error = None;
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
                }
                Event::Offline { reason } => {
                    self.link = Link::Offline(reason);
                    viewer.peers.clear();
                }
                Event::Cursor { author, world } => viewer.peer_cursor(author, world),
                Event::PeerJoined { author, name } => viewer.peer_joined(author, name),
                Event::PeerLeft { author } => viewer.peer_left(author),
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
