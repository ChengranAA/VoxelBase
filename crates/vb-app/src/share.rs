//! Sharing from this device (board ShareRoles S2a, Share 01 / 03): an
//! embedded sync server on every network interface, announced on the local
//! network, and the list of shares heard from others.
//!
//! The embedded server is the same one a lab runs (QUIC / TLS with this
//! device's key, signed and chained ops); it keeps the room in memory
//! only: the sharer's own journal is what persists. It is gated: the
//! sharer's own sessions are in, every other device knocks and waits for
//! the sharer's answer and role ([`crate::Session::knocks`],
//! [`crate::Session::admit`]; board ShareRoles 01 A, S2b).

use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use vb_core::BrickSource;
use vb_sync::discovery::{Advertiser, Announce};
use vb_sync::{ClientOptions, Event, ImageWire, PublicKey, RemoteImage, SyncClient};

use crate::Viewer;
use crate::open::Opened;
use crate::session::{Session, SessionOptions, device_key};

pub use vb_sync::discovery::Share;

/// A share this device is running.
pub struct Sharing {
    server: vb_sync::ServerHandle,
    _announce: Advertiser,
    key: PublicKey,
    room: String,
    /// The file shared (the scope, ShareFiles 04: not taken back alone).
    pub subject: String,
    /// Where it is on this device: pinned (ShareScope Z1), the share goes
    /// on while another file is open.
    pub path: Option<std::path::PathBuf>,
    /// When it began (seconds since the epoch).
    pub since: u64,
    /// Layers added during the share, waiting for the sharer's answer
    /// (ShareFiles 02–03′: nothing goes until “share”), oldest first.
    pub asking: Vec<Item>,
    /// Layers given, in the order given.
    pub out: Vec<Given>,
    /// Layers here but not given: open before the share, said no to, or
    /// taken back (04 page: “share” gives them after all).
    pub kept: Vec<Item>,
    /// Every layer met so far (asked once per share).
    seen: std::collections::HashSet<u64>,
    next: u32,
    /// What it gives (ShareScope 02): one file, the workspace's blocks,
    /// a subject or a folder.
    pub scope: Scope,
    /// Its files, in order: the name colleagues see, where it is here,
    /// its size.
    pub files: Vec<ScopeFile>,
    /// What the scope is called (the subject, the folder's name).
    pub title: String,
    /// Each file's room once offered.
    rooms: std::collections::HashMap<std::path::PathBuf, String>,
    /// Blocks kept in the workspace during a workspace share, waiting for
    /// the sharer's answer (ShareFlow 2 B), oldest first.
    pub asking_files: Vec<ScopeFile>,
    /// Blocks met so far (asked once per share).
    seen_files: std::collections::HashSet<std::path::PathBuf>,
    /// The layers of the files not open now, by room: given there they
    /// stay given there (ShareScope, given layers per file).
    elsewhere: std::collections::HashMap<String, Layers>,
    /// The open file's room was just entered: the layers there now were
    /// there before, kept rather than asked about.
    fresh: bool,
}

/// What a share did with one file's layers.
#[derive(Default)]
struct Layers {
    asking: Vec<Item>,
    out: Vec<Given>,
    kept: Vec<Item>,
    seen: std::collections::HashSet<u64>,
}

/// What a share gives (ShareScope 02).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    File,
    Subject,
    Workspace,
    Folder,
}

impl Scope {
    pub fn wire(self) -> &'static str {
        match self {
            Scope::File => "file",
            Scope::Subject => "subject",
            Scope::Workspace => "workspace",
            Scope::Folder => "folder",
        }
    }
}

/// A file a share gives.
#[derive(Debug, Clone, PartialEq)]
pub struct ScopeFile {
    /// A block's name, or the path inside the subject or folder.
    pub name: String,
    pub path: std::path::PathBuf,
    pub bytes: u64,
}

/// A layer the share could give: its `Layer::uid`, its name and size.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub uid: u64,
    /// A file name, no folders.
    pub name: String,
    pub bytes: u64,
}

/// A layer given.
#[derive(Clone)]
pub struct Given {
    pub item: Item,
    /// When (seconds since the epoch).
    pub at: u64,
    id: u32,
    /// The voxels given (another frame shown: given again).
    volume: usize,
    image: Arc<dyn BrickSource>,
    range: (f32, f32),
    /// The look given (changed: sent again, the voxels stay).
    look: String,
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn item_of(l: &crate::overlays::Layer) -> Item {
    let name = l
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map_or_else(|| l.name.clone(), |n| n.to_string_lossy().to_string());
    Item {
        uid: l.uid,
        name,
        bytes: l.volume.data.len() as u64 * 4,
    }
}

impl Sharing {
    /// Start serving `viewer`'s image (`subject`, a file name) and
    /// announce it as shared by `name`. Its voxels, its labels and label
    /// table as they are now go to those let in who lack the file (S2d).
    pub fn start(
        name: &str,
        subject: &str,
        image: Arc<dyn BrickSource>,
        viewer: &Viewer,
    ) -> Result<Self, String> {
        let key = device_key()?;
        let server = vb_sync::ServerHandle::spawn_share("0.0.0.0:0", (*key).clone())
            .map_err(|e| format!("share: {e}"))?;
        let room = vb_sync::room_id(&*image, &viewer.seg.labels);
        server.offer(
            &room,
            vb_sync::Offer::new(
                subject,
                image,
                viewer.window,
                &viewer.seg.labels,
                viewer.seg.table.to_itksnap(),
            ),
        );
        let announce = Advertiser::start(&Announce {
            name: name.to_string(),
            subject: subject.to_string(),
            author: key.author(),
            key: key.public(),
            port: server.addr.port(),
            room: room.clone(),
        })?;
        // Layers open now are outside the scope too, but were there when
        // the scope was chosen: not asked about, kept (04 page).
        let kept: Vec<Item> = viewer
            .overlays
            .iter()
            .filter(|l| !l.missing && l.given.is_none())
            .map(item_of)
            .collect();
        Ok(Self {
            server,
            _announce: announce,
            key: key.public(),
            room,
            subject: subject.to_string(),
            path: None,
            since: now(),
            asking: Vec::new(),
            out: Vec::new(),
            seen: kept.iter().map(|i| i.uid).collect(),
            kept,
            next: 1,
            scope: Scope::File,
            files: Vec::new(),
            title: String::new(),
            rooms: std::collections::HashMap::new(),
            asking_files: Vec::new(),
            seen_files: std::collections::HashSet::new(),
            elsewhere: std::collections::HashMap::new(),
            fresh: false,
        })
    }

    /// The file at `path` is open here (the share's first, or one of its
    /// scope): it is the room shared from now on (ShareScope Z1).
    pub fn pin(&mut self, path: &std::path::Path) {
        self.path = Some(path.to_path_buf());
        if self.files.is_empty() {
            let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
            self.files.push(ScopeFile {
                name: self.subject.clone(),
                path: path.to_path_buf(),
                bytes,
            });
        }
        let first = self.room.clone();
        let room = self.rooms.entry(path.to_path_buf()).or_insert(first).clone();
        // Layers given belong to the file they were laid on: they stay
        // given in its room while another file is open, and the asking
        // goes on where it was when that file comes back.
        if room != self.room {
            let here = Layers {
                asking: std::mem::take(&mut self.asking),
                out: std::mem::take(&mut self.out),
                kept: std::mem::take(&mut self.kept),
                seen: std::mem::take(&mut self.seen),
            };
            self.elsewhere.insert(std::mem::replace(&mut self.room, room.clone()), here);
            match self.elsewhere.remove(&room) {
                Some(l) => {
                    self.asking = l.asking;
                    self.out = l.out;
                    self.kept = l.kept;
                    self.seen = l.seen;
                }
                None => self.fresh = true,
            }
        }
        self.publish();
    }

    /// Whether `path` is one of the files the share gives.
    pub fn covers(&self, path: &std::path::Path) -> bool {
        self.files.iter().any(|f| f.path == path)
    }

    /// The room `path` was offered in.
    pub fn room_of(&self, path: &std::path::Path) -> Option<&str> {
        self.rooms.get(path).map(String::as_str)
    }

    /// Offer the file at `path` (its image, its labels and table as
    /// `viewer` holds them) in a room of its own; its room. Offered once.
    pub fn offer_file(
        &mut self,
        path: &std::path::Path,
        image: Arc<dyn BrickSource>,
        viewer: &Viewer,
    ) -> String {
        if let Some(r) = self.rooms.get(path) {
            return r.clone();
        }
        let room = vb_sync::room_id(&*image, &viewer.seg.labels);
        let name = self
            .files
            .iter()
            .find(|f| f.path == path)
            .map_or_else(|| self.subject.clone(), |f| f.name.clone());
        self.server.offer(
            &room,
            vb_sync::Offer::new(
                &name,
                image,
                viewer.window,
                &viewer.seg.labels,
                viewer.seg.table.to_itksnap(),
            ),
        );
        self.rooms.insert(path.to_path_buf(), room.clone());
        self.publish();
        room
    }

    /// Give `files` instead (ShareScope Z4): those added go out at once;
    /// those gone are no longer given, and whoever is in them leaves.
    pub fn set_scope(&mut self, scope: Scope, title: String, files: Vec<ScopeFile>) {
        let keep: std::collections::HashSet<_> = files.iter().map(|f| f.path.clone()).collect();
        let gone: Vec<_> = self.rooms.keys().filter(|p| !keep.contains(*p)).cloned().collect();
        for p in gone {
            if let Some(r) = self.rooms.remove(&p) {
                self.server.withdraw(&r);
                self.elsewhere.remove(&r);
            }
        }
        self.asking_files.retain(|f| keep.contains(&f.path));
        self.seen_files = keep;
        self.scope = scope;
        self.title = title;
        self.files = files;
        self.publish();
    }

    /// A workspace share follows the blocks kept (ShareFlow 2 B): one
    /// newly kept is asked about; one no longer kept stops being given at
    /// once. `kept`: the workspace's blocks now. Whether anything changed.
    pub fn notice_blocks(&mut self, kept: Vec<ScopeFile>) -> bool {
        let mut changed = false;
        for f in &kept {
            if self.seen_files.insert(f.path.clone()) {
                self.asking_files.push(f.clone());
                changed = true;
            }
        }
        let n = self.asking_files.len();
        self.asking_files.retain(|f| kept.iter().any(|k| k.path == f.path));
        changed |= n != self.asking_files.len();
        let pinned = self.path.clone();
        let files: Vec<ScopeFile> = self
            .files
            .iter()
            .filter(|f| Some(&f.path) == pinned.as_ref() || kept.iter().any(|k| k.path == f.path))
            .cloned()
            .collect();
        if files.len() != self.files.len() {
            self.seen_files = self.seen_files.iter().filter(|p| kept.iter().any(|k| &k.path == *p)).cloned().collect();
            let (scope, title) = (self.scope, self.title.clone());
            let asking = std::mem::take(&mut self.asking_files);
            self.set_scope(scope, title, files);
            self.asking_files = asking;
            for f in &kept {
                self.seen_files.insert(f.path.clone());
            }
            changed = true;
        }
        changed
    }

    /// The sharer's answer about block `path` (asked when kept): yes, it
    /// joins the scope; no, it stays the sharer's own this share.
    pub fn answer_file(&mut self, path: &std::path::Path, give: bool) {
        let Some(i) = self.asking_files.iter().position(|f| f.path == path) else {
            return;
        };
        let f = self.asking_files.remove(i);
        if give && !self.covers(&f.path) {
            self.files.push(f);
            self.publish();
        }
    }

    /// Files of the scope that would stop being given by `files`, and are
    /// open to colleagues (asked before, Z4).
    pub fn losing(&self, files: &[ScopeFile]) -> usize {
        self.rooms
            .keys()
            .filter(|p| !files.iter().any(|f| &f.path == *p))
            .count()
    }

    /// Files colleagues asked to see (a subject or folder: opened on
    /// demand, Z3), not offered yet.
    pub fn take_requests(&mut self) -> Vec<std::path::PathBuf> {
        let names = self.server.take_opens();
        names
            .iter()
            .filter_map(|n| self.files.iter().find(|f| &f.name == n))
            .filter(|f| !self.rooms.contains_key(&f.path))
            .map(|f| f.path.clone())
            .collect()
    }

    fn publish(&self) {
        self.server.set_scope(vb_sync::ScopeWire {
            kind: self.scope.wire().into(),
            title: self.title.clone(),
            entries: self
                .files
                .iter()
                .map(|f| vb_sync::EntryWire {
                    name: f.name.clone(),
                    bytes: f.bytes,
                    room: self.rooms.get(&f.path).cloned().unwrap_or_default(),
                })
                .collect(),
        });
    }

    /// Follow the viewer's layers: a new one is asked about (ShareFiles
    /// 02 A); one gone is forgotten, and taken back if given; one given
    /// that shows another frame now is given again. Whether anything
    /// changed.
    pub fn notice(&mut self, viewer: &Viewer) -> bool {
        let layers = &viewer.overlays;
        let here = |uid: u64| layers.iter().any(|l| l.uid == uid);
        let mut changed = false;
        // A file just come to: what is on it was there before.
        if std::mem::take(&mut self.fresh) {
            for l in layers.iter().filter(|l| !l.missing && l.given.is_none()) {
                if self.seen.insert(l.uid) {
                    self.kept.push(item_of(l));
                    changed = true;
                }
            }
        }
        for l in layers {
            if l.missing || l.given.is_some() || !self.seen.insert(l.uid) {
                continue;
            }
            self.asking.push(item_of(l));
            changed = true;
        }
        let (a, k) = (self.asking.len(), self.kept.len());
        self.asking.retain(|i| here(i.uid));
        self.kept.retain(|i| here(i.uid));
        changed |= a != self.asking.len() || k != self.kept.len();
        for mut g in std::mem::take(&mut self.out) {
            match layers.iter().find(|l| l.uid == g.item.uid) {
                None => {
                    self.server.set_item(&self.room, g.id, None);
                    changed = true;
                }
                Some(l) if Arc::as_ptr(&l.volume) as usize != g.volume => {
                    self.server.set_item(&self.room, g.id, None);
                    self.give_layer(l);
                    changed = true;
                }
                Some(l) => {
                    let look = l.shared_look();
                    if look != g.look {
                        let offer =
                            vb_sync::Offer::item(&g.item.name, g.image.clone(), g.range, look.clone());
                        self.server.set_item(&self.room, g.id, Some(offer));
                        g.look = look;
                    }
                    self.out.push(g);
                }
            }
        }
        changed
    }

    /// The sharer's answer about layer `uid` (asked, or kept: “share” on
    /// the 04 page). No: kept here, not asked again this share.
    pub fn answer(&mut self, uid: u64, give: bool, viewer: &Viewer) {
        let item = self
            .asking
            .iter()
            .chain(&self.kept)
            .find(|i| i.uid == uid)
            .cloned();
        self.asking.retain(|i| i.uid != uid);
        self.kept.retain(|i| i.uid != uid);
        let Some(item) = item else {
            return;
        };
        match viewer.overlays.iter().find(|l| l.uid == uid) {
            Some(l) if give => self.give_layer(l),
            Some(_) => self.kept.push(item),
            None => {}
        }
    }

    /// The item id layer `uid` went out as, if it did.
    pub fn given_id(&self, uid: u64) -> Option<u32> {
        self.out.iter().find(|g| g.item.uid == uid).map(|g| g.id)
    }

    /// Give every layer asked about (“share all”).
    pub fn answer_all(&mut self, viewer: &Viewer) {
        for uid in self.asking.iter().map(|i| i.uid).collect::<Vec<_>>() {
            self.answer(uid, true, viewer);
        }
    }

    /// Take layer `uid` back (ShareFiles 04 A): it fades on the others'
    /// side and their copy is let go; kept here.
    pub fn take_back(&mut self, uid: u64) {
        if let Some(k) = self.out.iter().position(|g| g.item.uid == uid) {
            let g = self.out.remove(k);
            self.server.set_item(&self.room, g.id, None);
            self.kept.push(g.item);
        }
    }

    fn give_layer(&mut self, l: &crate::overlays::Layer) {
        let id = self.next;
        self.next += 1;
        let item = item_of(l);
        let image: Arc<dyn BrickSource> =
            Arc::new(vb_store::MemoryPyramid::from_volume((*l.volume).clone()));
        let look = l.shared_look();
        self.server.set_item(
            &self.room,
            id,
            Some(vb_sync::Offer::item(&item.name, image.clone(), l.range, look.clone())),
        );
        self.out.push(Given {
            item,
            at: now(),
            id,
            volume: Arc::as_ptr(&l.volume) as usize,
            image,
            range: l.range,
            look,
        });
    }

    /// The port it answers on (every interface).
    pub fn port(&self) -> u16 {
        self.server.addr.port()
    }

    /// How the sharer joins its own room.
    pub fn own_session(&self, name: &str) -> SessionOptions {
        SessionOptions {
            url: format!("vb://127.0.0.1:{}", self.port()),
            name: name.to_string(),
            key: None,
            journal_dir: None,
            server_key: Some(self.key),
        }
    }
}

/// How to join a share heard on the network (its key is pinned from the
/// announcement, so a copycat with another key is refused).
pub fn join_options(share: &Share, name: &str) -> Option<SessionOptions> {
    Some(SessionOptions {
        url: share.url()?,
        name: name.to_string(),
        key: None,
        journal_dir: None,
        server_key: Some(share.key),
    })
}

/// How much of a share's image a joiner keeps in memory (board ShareFiles
/// 01, decision 1 B): automatic (a quarter of this machine's memory) unless
/// the user picked a size on the 04 page.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct CacheSetting {
    /// GB; None = automatic.
    limit_gb: Option<u32>,
}

fn cache_file() -> std::path::PathBuf {
    crate::config::path("share-cache.json")
}

/// The size picked, in GB (None: automatic).
pub fn cache_limit_setting() -> Option<u32> {
    crate::config::load(&cache_file(), |_| CacheSetting::default()).and_then(|s| s.limit_gb)
}

pub fn set_cache_limit(gb: Option<u32>) -> std::io::Result<()> {
    crate::config::save(&cache_file(), &CacheSetting { limit_gb: gb })
}

/// The limit in bytes.
pub fn cache_limit_bytes() -> u64 {
    cache_limit_setting().map_or_else(|| memory() / 4, |gb| u64::from(gb) << 30)
}

/// This machine's memory (16 GB when it cannot be read).
fn memory() -> u64 {
    const FALLBACK: u64 = 16 << 30;
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(FALLBACK)
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|m| {
                m.lines()
                    .find(|l| l.starts_with("MemTotal:"))
                    .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
            })
            .map_or(FALLBACK, |kb| kb * 1024)
    }
}

/// Joining a share whose file is not on this device (board ShareFlow 05,
/// S2d): knock on the room the share announced; once let in, take its
/// image (read brick by brick as it is looked at), its labels and its
/// label table, and hand the connection to a [`Session`].
pub struct Fetch {
    client: Option<SyncClient>,
    opts: SessionOptions,
    room: String,
    backlog: Vec<Event>,
    asked: bool,
    /// The code to compare with the sharer's while knocking.
    pub knocking: Option<String>,
    image: Option<(Box<ImageWire>, Arc<RemoteImage>, mpsc::Receiver<bool>)>,
}

/// Where a [`Fetch`] is.
pub enum Fetched {
    Waiting,
    /// In, with the image: open it.
    Ready(Box<Joined>),
    Failed(String),
}

/// A share opened from the network.
pub struct Joined {
    pub opened: Opened,
    /// The image, for its cache row on the 04 page.
    pub remote: Arc<RemoteImage>,
    pub session: Session,
    /// The file's name on the sharer's device.
    pub name: String,
}

impl Fetch {
    pub fn start(share: &Share, name: &str) -> Result<Self, String> {
        Self::with_key(share, name, None)
    }

    /// The same as `key` (tests: another device in the same process).
    pub fn with_key(
        share: &Share,
        name: &str,
        key: Option<Arc<vb_sync::DeviceKey>>,
    ) -> Result<Self, String> {
        let mut opts = join_options(share, name).ok_or("no address")?;
        opts.key = key.clone();
        // A share is temporary (ShareFlow 10): nothing next to the user's own.
        opts.journal_dir = Some(std::env::temp_dir().join("voxelbase-joined"));
        if share.room.is_empty() {
            return Err(crate::i18n::tr("对方的版本太旧", "The sharer's version is too old").into());
        }
        let key = match key {
            Some(k) => k,
            None => device_key()?,
        };
        let mut copts = ClientOptions::new(&opts.url, &share.room, name, key);
        copts.server_key = Some(share.key);
        Ok(Self {
            client: Some(SyncClient::start(copts, [], Vec::new())),
            opts,
            room: share.room.clone(),
            backlog: Vec::new(),
            asked: false,
            knocking: None,
            image: None,
        })
    }

    /// Take in what came; call until it is not `Waiting`.
    pub fn poll(&mut self) -> Fetched {
        let Some(client) = &self.client else {
            return Fetched::Failed(String::new());
        };
        for ev in client.poll() {
            match ev {
                Event::Knocking { ref code } => {
                    self.knocking = Some(code.clone());
                    self.backlog.push(ev);
                }
                Event::Online { .. } => {
                    self.knocking = None;
                    if !std::mem::replace(&mut self.asked, true) {
                        client.ask_image();
                    }
                    self.backlog.push(ev);
                }
                Event::Refused => {
                    return Fetched::Failed(
                        crate::i18n::tr("分享的人没有让你进", "The sharer did not let you in")
                            .into(),
                    );
                }
                Event::Image(None) => {
                    return Fetched::Failed(
                        crate::i18n::tr("这次分享没有影像", "This share has no image").into(),
                    );
                }
                Event::Image(Some(wire)) => {
                    // The coarsest level first: every pixel's fallback.
                    let remote = Arc::new(client.remote_image(&wire));
                    remote.set_limit(cache_limit_bytes());
                    let (tx, rx) = mpsc::channel();
                    let r = remote.clone();
                    std::thread::spawn(move || {
                        let top = r.level_count() - 1;
                        let _ = tx.send(r.fetch_level(top, Duration::from_secs(20)));
                    });
                    self.image = Some((wire, remote, rx));
                }
                ev => self.backlog.push(ev),
            }
        }
        let Some((_, _, rx)) = &self.image else {
            return Fetched::Waiting;
        };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => Fetched::Waiting,
            Ok(false) | Err(mpsc::TryRecvError::Disconnected) => Fetched::Failed(
                crate::i18n::tr("影像没有传过来", "The image did not come through").into(),
            ),
            Ok(true) => match self.open() {
                Ok(j) => Fetched::Ready(Box::new(j)),
                Err(e) => Fetched::Failed(e),
            },
        }
    }

    fn open(&mut self) -> Result<Joined, String> {
        let (wire, remote, _) = self.image.take().ok_or("no image")?;
        let client = self.client.take().ok_or("no connection")?;
        // Bricked as they came: a dense copy of a large image's labels is
        // gigabytes, and scanning it was most of a large share's start.
        let labels = vb_seg::LabelVolume::from_bricks(
            vb_core::Dims(wire.dims),
            vb_core::Affine(wire.affine),
            vb_sync::image::wire_bricks(&wire),
        );
        let mut viewer = Viewer::with_label_volume(remote.clone(), wire.window, labels);
        let image = remote.clone();
        if !wire.table.is_empty() {
            let _ = viewer.load_initial_label_text(&wire.table);
        }
        let session = Session::with_client(
            &self.opts,
            &self.room,
            client,
            std::mem::take(&mut self.backlog),
            &mut viewer,
        )?;
        Ok(Joined {
            remote: image,
            opened: Opened {
                source: remote,
                viewer,
                image: None,
                labels: None,
                warnings: Vec::new(),
                series: None,
            },
            session,
            name: wire.name.clone(),
        })
    }
}

/// Listens for shares on the local network, leaving out this device's own.
pub struct Nearby {
    inner: vb_sync::discovery::Nearby,
    me: Option<PublicKey>,
}

impl Nearby {
    pub fn start() -> Result<Self, String> {
        Ok(Self {
            inner: vb_sync::discovery::Nearby::start()?,
            me: device_key().ok().map(|k| k.public()),
        })
    }

    /// Take in what was heard; whether the list changed.
    pub fn poll(&mut self) -> bool {
        self.inner.poll()
    }

    pub fn shares(&self) -> Vec<Share> {
        self.inner
            .shares()
            .into_iter()
            .filter(|s| Some(s.key) != self.me)
            .collect()
    }
}
