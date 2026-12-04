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

use crate::protocol::{LabelWire, NoteWire, NoteWireV9, StrokeWire, encode};
use crate::server::read_records;

#[derive(Debug, Clone, Serialize, Deserialize)]
enum Entry {
    Identity { author: u32 },
    Op { op: StrokeWire, seq: Option<u64> },
    Ack { lamport: u64, seq: u64 },
    Label(LabelWire),
    /// A note from before frames (protocol 9): read, never written.
    Note(NoteWireV9),
    /// A note with the frame it was made on (issue #22).
    NoteFramed(NoteWire),
}

/// What a journal held.
#[derive(Debug, Clone, Default)]
pub struct Restored {
    pub author: u32,
    /// Every op in the order it was applied, with its sequence if known.
    pub ops: Vec<(StrokeOp, Option<u64>)>,
    /// Label table changes (own and others'), latest per label.
    pub labels: Vec<vb_seg::LabelDef>,
    /// Notes-board changes, latest per note.
    pub notes: Vec<vb_seg::NoteDef>,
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

    /// Own label changes (resent on connect; the server keeps the newest).
    pub fn own_labels(&self) -> Vec<vb_seg::LabelDef> {
        self.labels
            .iter()
            .filter(|d| d.stamp.author == self.author)
            .cloned()
            .collect()
    }

    /// Own note changes (resent on connect; the server keeps the newest).
    pub fn own_notes(&self) -> Vec<vb_seg::NoteDef> {
        self.notes
            .iter()
            .filter(|d| d.stamp.author == self.author)
            .cloned()
            .collect()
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
        let mut labels: BTreeMap<u16, vb_seg::LabelDef> = BTreeMap::new();
        let mut notes: BTreeMap<OpId, vb_seg::NoteDef> = BTreeMap::new();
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
                Entry::Note(_) | Entry::NoteFramed(_) => {
                    let d = match e {
                        Entry::Note(n) => n.clone().upgrade().decode(),
                        Entry::NoteFramed(n) => n.decode(),
                        _ => unreachable!(),
                    };
                    match notes.get(&d.id) {
                        Some(cur) if cur.stamp >= d.stamp => {}
                        _ => {
                            notes.insert(d.id, d);
                        }
                    }
                }
                Entry::Label(l) => {
                    let d = l.decode();
                    match labels.get(&d.id) {
                        Some(cur) if cur.stamp >= d.stamp => {}
                        _ => {
                            labels.insert(d.id, d);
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
        restored.labels = labels.into_values().collect();
        restored.notes = notes.into_values().collect();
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
        for d in &restored.labels {
            write(&Entry::Label(LabelWire::encode(d)))?;
        }
        for d in &restored.notes {
            write(&Entry::NoteFramed(NoteWire::encode(d)))?;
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

    pub fn record_note(&mut self, def: &vb_seg::NoteDef) {
        self.append(&Entry::NoteFramed(NoteWire::encode(def)));
    }

    pub fn record_label(&mut self, def: &vb_seg::LabelDef) {
        self.append(&Entry::Label(LabelWire::encode(def)));
    }

    pub fn record_ack(&mut self, id: OpId, seq: u64) {
        self.append(&Entry::Ack {
            lamport: id.lamport,
            seq,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(author: u32, lamport: u64, x: u32) -> StrokeOp {
        StrokeOp {
            id: OpId { lamport, author },
            base: 0,
            writes: vec![([x, 1, 2], 3)],
        }
    }

    fn path(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vb-journal-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("sub").join("room.journal")
    }

    #[test]
    fn a_new_journal_gets_a_random_identity_that_persists() {
        let p = path("identity");
        let (_, r) = Journal::open(&p, None).unwrap();
        assert_ne!(r.author, 0);
        assert!(r.ops.is_empty() && r.have().is_empty() && r.pending().is_empty());
        let (_, again) = Journal::open(&p, None).unwrap();
        assert_eq!(again.author, r.author);
        // An explicit identity overrides it.
        let (_, forced) = Journal::open(&p, Some(42)).unwrap();
        assert_eq!(forced.author, 42);
        assert_eq!(Journal::open(&p, None).unwrap().1.author, 42);
    }

    #[test]
    fn ops_acks_and_sequences_are_restored() {
        let p = path("restore");
        {
            let (mut j, _) = Journal::open(&p, Some(7)).unwrap();
            j.record_op(&op(7, 1, 0), None);
            j.record_op(&op(9, 1, 1), Some(1));
            j.record_op(&op(7, 2, 2), None);
            j.record_ack(
                OpId {
                    lamport: 1,
                    author: 7,
                },
                2,
            );
            j.record_op(&op(9, 2, 3), Some(4));
        }
        let (_, r) = Journal::open(&p, None).unwrap();
        assert_eq!(r.author, 7);
        let seqs: Vec<_> = r
            .ops
            .iter()
            .map(|(o, s)| (o.id.author, o.id.lamport, *s))
            .collect();
        assert_eq!(
            seqs,
            vec![
                (7, 1, Some(2)),
                (9, 1, Some(1)),
                (7, 2, None),
                (9, 2, Some(4))
            ]
        );
        assert_eq!(r.have(), vec![(7, 1), (9, 2)]);
        assert_eq!(r.pending(), vec![op(7, 2, 2)]);
    }

    #[test]
    fn duplicates_fold_and_a_later_seq_fills_in() {
        let p = path("dupes");
        {
            let (mut j, _) = Journal::open(&p, Some(1)).unwrap();
            j.record_op(&op(5, 1, 0), None);
            j.record_op(&op(5, 1, 0), Some(3));
            j.record_op(&op(5, 1, 0), None);
        }
        let (_, r) = Journal::open(&p, None).unwrap();
        assert_eq!(r.ops, vec![(op(5, 1, 0), Some(3))]);
    }

    #[test]
    fn a_torn_last_record_is_dropped_and_the_file_compacted() {
        let p = path("torn");
        {
            let (mut j, _) = Journal::open(&p, Some(1)).unwrap();
            j.record_op(&op(1, 1, 0), None);
            j.record_op(&op(1, 2, 1), None);
        }
        let len = std::fs::metadata(&p).unwrap().len();
        let f = OpenOptions::new().write(true).open(&p).unwrap();
        f.set_len(len - 3).unwrap();
        drop(f);
        let (mut j, r) = Journal::open(&p, None).unwrap();
        assert_eq!(r.ops.len(), 1, "only the intact op");
        // Appending after recovery works.
        j.record_op(&op(1, 3, 2), None);
        drop(j);
        let (_, r) = Journal::open(&p, None).unwrap();
        assert_eq!(
            r.ops.iter().map(|(o, _)| o.id.lamport).collect::<Vec<_>>(),
            vec![1, 3]
        );
    }

    #[test]
    fn random_authors_differ() {
        let a: std::collections::HashSet<u32> = (0..50).map(|_| random_author()).collect();
        assert!(a.len() > 45);
        assert!(!a.contains(&0));
    }
}

#[cfg(test)]
mod label_tests {
    use super::*;

    #[test]
    fn label_changes_are_restored_latest_first_and_own_ones_resent() {
        let p = std::env::temp_dir().join(format!("vb-journal-labels-{}/j", std::process::id()));
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
        let def = |id, l, a, name: &str| vb_seg::LabelDef {
            id,
            stamp: OpId {
                lamport: l,
                author: a,
            },
            info: Some(vb_seg::LabelInfo::new(name, [1, 2, 3])),
        };
        {
            let (mut j, _) = Journal::open(&p, Some(7)).unwrap();
            j.record_label(&def(4, 1, 7, "mine"));
            j.record_label(&def(4, 3, 9, "theirs, newer"));
            j.record_label(&def(5, 2, 7, "other"));
            j.record_label(&def(4, 2, 7, "mine, older than theirs"));
        }
        let (_, r) = Journal::open(&p, None).unwrap();
        assert_eq!(r.labels.len(), 2);
        assert_eq!(r.labels[0].info.as_ref().unwrap().name, "theirs, newer");
        let own: Vec<u16> = r.own_labels().iter().map(|d| d.id).collect();
        assert_eq!(own, vec![5]);
        // Compaction keeps them.
        assert_eq!(Journal::open(&p, None).unwrap().1.labels, r.labels);
    }
}
