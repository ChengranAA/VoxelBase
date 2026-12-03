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
            room,
        })?;
        Ok(Self {
            server,
            _announce: announce,
            key: key.public(),
        })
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
        let labels = vb_sync::image::labels_volume(&wire);
        let mut viewer = Viewer::with_source(remote.clone(), wire.window, Some(labels));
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
