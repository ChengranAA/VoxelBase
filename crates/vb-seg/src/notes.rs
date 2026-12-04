//! The notes board: pins at a world location asking colleagues to look at
//! something ("check the WM border here"). Notes merge like the label
//! table: per note (keyed by the id it was created with) the change with
//! the greatest stamp wins, so editing, resolving and reopening converge.

use std::collections::BTreeMap;

use crate::op::OpId;

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    /// World mm.
    pub at: [f64; 3],
    pub text: String,
    /// Who wrote it (display name).
    pub author_name: String,
    /// Unix seconds.
    pub created: u64,
    /// Who should look (display name), if anyone in particular.
    pub to: Option<String>,
    pub resolved: bool,
    /// Who resolved it, when resolved.
    pub resolved_by: Option<String>,
    /// The 4D frame (0-based) it was made on; `None` for the whole
    /// series or a 3D image (issue #22).
    pub frame: Option<u32>,
}

/// One change to the board.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteDef {
    /// The note's identity: the stamp of its creation.
    pub id: OpId,
    pub stamp: OpId,
    /// `None` deletes it.
    pub note: Option<Note>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NoteBoard {
    notes: BTreeMap<OpId, (OpId, Option<Note>)>,
}

impl NoteBoard {
    /// Apply a change; returns whether it took effect.
    pub fn apply(&mut self, d: &NoteDef) -> bool {
        match self.notes.get(&d.id) {
            Some((stamp, _)) if *stamp >= d.stamp => false,
            _ => {
                self.notes.insert(d.id, (d.stamp, d.note.clone()));
                true
            }
        }
    }

    pub fn get(&self, id: OpId) -> Option<&Note> {
        self.notes.get(&id).and_then(|(_, n)| n.as_ref())
    }

    /// Open notes first, newest first within each group.
    pub fn list(&self) -> Vec<(OpId, &Note)> {
        let mut v: Vec<(OpId, &Note)> = self
            .notes
            .iter()
            .filter_map(|(id, (_, n))| n.as_ref().map(|n| (*id, n)))
            .collect();
        v.sort_by(|a, b| {
            a.1.resolved
                .cmp(&b.1.resolved)
                .then(b.1.created.cmp(&a.1.created))
                .then(b.0.cmp(&a.0))
        });
        v
    }

    pub fn open_count(&self) -> usize {
        self.list().iter().filter(|(_, n)| !n.resolved).count()
    }

    pub fn defs(&self) -> impl Iterator<Item = NoteDef> + '_ {
        self.notes.iter().map(|(id, (stamp, note))| NoteDef {
            id: *id,
            stamp: *stamp,
            note: note.clone(),
        })
    }
}

/// `"@ben check the border"` → (`Some("ben")`, `"check the border"`).
pub fn parse_addressee(text: &str) -> (Option<String>, String) {
    let t = text.trim();
    if let Some(rest) = t.strip_prefix('@') {
        let (name, body) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        if !name.is_empty() {
            return (Some(name.to_string()), body.trim().to_string());
        }
    }
    (None, t.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(text: &str, created: u64) -> Note {
        Note {
            at: [1.0, 2.0, 3.0],
            text: text.into(),
            author_name: "ana".into(),
            created,
            to: None,
            resolved: false,
            resolved_by: None,
            frame: None,
        }
    }

    fn id(l: u64, a: u32) -> OpId {
        OpId {
            lamport: l,
            author: a,
        }
    }

    #[test]
    fn edits_converge_in_any_order() {
        let created = NoteDef {
            id: id(1, 1),
            stamp: id(1, 1),
            note: Some(note("look here", 10)),
        };
        let mut resolved = note("look here", 10);
        resolved.resolved = true;
        resolved.resolved_by = Some("ben".into());
        let resolve = NoteDef {
            id: id(1, 1),
            stamp: id(5, 2),
            note: Some(resolved.clone()),
        };
        let edit = NoteDef {
            id: id(1, 1),
            stamp: id(3, 1),
            note: Some(note("look here!", 10)),
        };
        let other = NoteDef {
            id: id(2, 2),
            stamp: id(2, 2),
            note: Some(note("second", 20)),
        };
        let all = [created, resolve, edit, other];
        let mut boards = Vec::new();
        for order in [[0, 1, 2, 3], [3, 2, 1, 0], [1, 3, 0, 2]] {
            let mut b = NoteBoard::default();
            for i in order {
                b.apply(&all[i]);
            }
            boards.push(b);
        }
        assert!(boards.iter().all(|b| *b == boards[0]));
        assert_eq!(
            boards[0].get(id(1, 1)),
            Some(&resolved),
            "the newest change (resolve) wins"
        );
        assert_eq!(boards[0].open_count(), 1);
        // Open first, then newest.
        let order: Vec<&str> = boards[0]
            .list()
            .iter()
            .map(|(_, n)| n.text.as_str())
            .collect();
        assert_eq!(order, ["second", "look here"]);
        // Deletion.
        let mut b = boards[0].clone();
        assert!(b.apply(&NoteDef {
            id: id(2, 2),
            stamp: id(9, 1),
            note: None
        }));
        assert_eq!(b.list().len(), 1);
    }

    #[test]
    fn addressees() {
        assert_eq!(
            parse_addressee("@ben 看一下这里"),
            (Some("ben".into()), "看一下这里".into())
        );
        assert_eq!(
            parse_addressee("  plain text "),
            (None, "plain text".into())
        );
        assert_eq!(parse_addressee("@ "), (None, "@".into()));
        assert_eq!(parse_addressee("@cai"), (Some("cai".into()), String::new()));
    }
}
