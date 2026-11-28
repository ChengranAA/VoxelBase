//! Glue between a [`Viewer`] and a sync server connection.

use std::time::Duration;

use vb_core::BrickSource;
use vb_sync::{Event, SyncClient, SyncError};

use crate::viewer::{Peer, Viewer};

/// A live collaboration session for one viewer.
pub struct Session {
    client: SyncClient,
    last_cursor: Option<[f64; 3]>,
    /// Set when the server connection ends.
    pub disconnected: Option<String>,
    /// Last error the server reported.
    pub error: Option<String>,
}

impl Session {
    /// Join the room for the viewer's data (image + initial labels) on the
    /// server at `url`, and replay the room's history into the viewer.
    /// Must be called before any local edit.
    pub fn join(
        url: &str,
        name: &str,
        image: &dyn BrickSource,
        viewer: &mut Viewer,
    ) -> Result<Self, SyncError> {
        let room = vb_sync::room_id(image, &viewer.seg.labels);
        let (client, welcome) = SyncClient::connect(url, &room, name, Duration::from_secs(10))?;
        let peers = welcome.peers.into_iter().map(|p| {
            (
                p.author,
                Peer {
                    name: p.name,
                    cursor: p.cursor,
                },
            )
        });
        if !viewer.join_session(welcome.author, &welcome.history, peers) {
            return Err(SyncError::Server("join before editing".into()));
        }
        let mut s = Self {
            client,
            last_cursor: None,
            disconnected: None,
            error: None,
        };
        s.pump(viewer);
        Ok(s)
    }

    pub fn author(&self) -> u32 {
        self.client.author
    }

    /// Send local ops and cursor moves, apply what arrived. Returns whether
    /// the viewer changed (needs a redraw).
    pub fn pump(&mut self, viewer: &mut Viewer) -> bool {
        for op in viewer.take_outbox() {
            self.client.send_op(&op);
        }
        if self.last_cursor != Some(viewer.cursor) {
            self.last_cursor = Some(viewer.cursor);
            self.client.send_cursor(viewer.cursor);
        }
        let mut changed = false;
        for ev in self.client.poll() {
            changed = true;
            match ev {
                Event::Op(op) => viewer.apply_remote(&op),
                Event::Cursor { author, world } => viewer.peer_cursor(author, world),
                Event::PeerJoined { author, name } => viewer.peer_joined(author, name),
                Event::PeerLeft { author } => viewer.peer_left(author),
                Event::Error(e) => self.error = Some(e),
                Event::Disconnected(why) => {
                    self.disconnected = Some(why);
                    viewer.peers.clear();
                }
            }
        }
        changed
    }
}
