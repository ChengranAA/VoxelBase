//! Glue between a [`Viewer`] and a sync server: offline-first.
//!
//! Starting never waits for the network. Every op is written to a local
//! journal first, so edits made offline (or before a crash) survive a
//! restart and are sent once the server is reachable; the server's sequence
//! numbers — the room's authoritative version — are journalled as they arrive.

use std::path::PathBuf;

use vb_core::BrickSource;
use vb_sync::{ClientOptions, Event, Journal, SyncClient};

use crate::viewer::{Peer, Viewer};

#[derive(Debug, Clone)]
pub struct SessionOptions {
    pub url: String,
    pub name: String,
    /// Fixed identity (tests); otherwise the journal's, or a new random one.
    pub author: Option<u32>,
    /// Journal directory (default: `<cache>/sessions`).
    pub journal_dir: Option<PathBuf>,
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
        let (journal, restored) = Journal::open(&path, opts.author)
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
        let client = SyncClient::start(
            ClientOptions::new(&opts.url, &room, &opts.name, restored.author),
            restored.have(),
            restored.pending(),
        );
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
        })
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
                Event::Online { peers, .. } => {
                    self.link = Link::Online;
                    self.error = None;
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
            }
        }
        changed
    }
}
