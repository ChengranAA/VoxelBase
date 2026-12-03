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

use vb_sync::PublicKey;
use vb_sync::discovery::{Advertiser, Announce};

use crate::session::{SessionOptions, device_key};

pub use vb_sync::discovery::Share;

/// A share this device is running.
pub struct Sharing {
    server: vb_sync::ServerHandle,
    _announce: Advertiser,
    key: PublicKey,
}

impl Sharing {
    /// Start serving and announce `subject` as shared by `name`.
    pub fn start(name: &str, subject: &str) -> Result<Self, String> {
        let key = device_key()?;
        let server = vb_sync::ServerHandle::spawn_share("0.0.0.0:0", (*key).clone())
            .map_err(|e| format!("share: {e}"))?;
        let announce = Advertiser::start(&Announce {
            name: name.to_string(),
            subject: subject.to_string(),
            author: key.author(),
            key: key.public(),
            port: server.addr.port(),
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
