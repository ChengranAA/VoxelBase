//! Local append-only journal of a room, so offline edits survive restarts.
//!
//! Records (length-prefixed postcard): the client's identity, every op it
//! applied (with its authoritative sequence when known) and every
//! acknowledgement. Replaying it restores the labels, the version vector
//! to send on join, and the own ops still waiting for the server.

use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vb_seg::{OpId, StrokeOp};

use crate::protocol::{StrokeWire, encode};
use crate::server::read_records;

#[derive(Debug, Clone, Serialize, Deserialize)]
enum Entry {
    Identity { author: u32 },
    Op { op: StrokeWire, seq: Option<u64> },
    Ack { lamport: u64, seq: u64 },
}

/// What a journal held.
#[derive(Debug, Clone, Default)]
pub struct Restored {
    pub author: u32,
    /// Every op in the order it was applied, with its sequence if known.
    pub ops: Vec<(StrokeOp, Option<u64>)>,
}

impl Restored {
    /// Version vector: per author, highest lamport held with a sequence.
    pub fn have(&self) -> Vec<(u32, u64)> {
        let mut v: BTreeMap<u32, u64> = BTreeMap::new();
        for (op, seq) in &self.ops {
            if seq.is_some() {
                let e = v.entry(op.id.author).or_default();
                *e = (*e).max(op.id.lamport);
            }
        }
        v.into_iter().collect()
    }

    /// Own ops the server has not acknowledged.
    pub fn pending(&self) -> Vec<StrokeOp> {
        self.ops
            .iter()
            .filter(|(op, seq)| op.id.author == self.author && seq.is_none())
            .map(|(op, _)| op.clone())
            .collect()
    }
}

pub struct Journal {
    file: File,
    path: PathBuf,
}

/// A fresh, random, non-zero identity.
pub fn random_author() -> u32 {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    h.write_u32(std::process::id());
    (h.finish() as u32).max(1)
}

impl Journal {
    /// Open (or create, with `author` or a random identity) the journal at `path`.
    pub fn open(path: &Path, author: Option<u32>) -> io::Result<(Self, Restored)> {
        let entries: Vec<Entry> = read_records(path)?;
        let mut restored = Restored::default();
        let mut index: HashMap<OpId, usize> = HashMap::new();
        for e in &entries {
            match e {
                Entry::Identity { author } => restored.author = *author,
                Entry::Op { op, seq } => {
                    let op = op.decode();
                    match index.get(&op.id) {
                        Some(&i) => {
                            if seq.is_some() {
                                restored.ops[i].1 = *seq;
                            }
                        }
                        None => {
                            index.insert(op.id, restored.ops.len());
                            restored.ops.push((op, *seq));
                        }
                    }
                }
                Entry::Ack { lamport, seq } => {
                    let id = OpId {
                        lamport: *lamport,
                        author: restored.author,
                    };
                    if let Some(&i) = index.get(&id) {
                        restored.ops[i].1 = Some(*seq);
                    }
                }
            }
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Rewrite compactly (drops a truncated tail and folded acks).
        let mut file = File::create(path)?;
        // An explicit identity wins; ops of an earlier one then count as a peer's.
        restored.author = author.unwrap_or(if restored.author != 0 {
            restored.author
        } else {
            random_author()
        });
        let mut write = |e: &Entry| -> io::Result<()> {
            let b = encode(e);
            file.write_all(&(b.len() as u32).to_le_bytes())?;
            file.write_all(&b)
        };
        write(&Entry::Identity {
            author: restored.author,
        })?;
        for (op, seq) in &restored.ops {
            write(&Entry::Op {
                op: StrokeWire::encode(op),
                seq: *seq,
            })?;
        }
        file.sync_data()?;
        let file = OpenOptions::new().append(true).open(path)?;
        Ok((
            Self {
                file,
                path: path.to_path_buf(),
            },
            restored,
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn append(&mut self, e: &Entry) {
        let b = encode(e);
        let ok = self
            .file
            .write_all(&(b.len() as u32).to_le_bytes())
            .and_then(|_| self.file.write_all(&b))
            .and_then(|_| self.file.flush());
        if let Err(err) = ok {
            eprintln!("voxelbase: journal {}: {err}", self.path.display());
        }
    }

    pub fn record_op(&mut self, op: &StrokeOp, seq: Option<u64>) {
        self.append(&Entry::Op {
            op: StrokeWire::encode(op),
            seq,
        });
    }

    pub fn record_ack(&mut self, id: OpId, seq: u64) {
        self.append(&Entry::Ack {
            lamport: id.lamport,
            seq,
        });
    }
}
