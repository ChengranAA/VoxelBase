//! Notes made outside a shared session, kept per image (issue #20): in
//! the settings directory, `notes/<digest of the image path>.json`, so
//! switching images or reopening the file brings them back. A shared
//! session keeps its own (its journal), so these are only for the image
//! alone.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use vb_seg::{Note, NoteDef, OpId};

use crate::viewer::Viewer;

#[derive(Serialize, Deserialize)]
struct Saved {
    /// The image, so the file can be read by a person.
    image: String,
    notes: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    id: (u32, u64),
    at: [f64; 3],
    text: String,
    author_name: String,
    created: u64,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    resolved: bool,
    #[serde(default)]
    resolved_by: Option<String>,
    #[serde(default)]
    frame: Option<u32>,
}

/// Where `image`'s notes are kept, in `dir`.
fn file_in(dir: &Path, image: &Path) -> PathBuf {
    let key = std::fs::canonicalize(image).unwrap_or_else(|_| image.to_path_buf());
    let digest = Sha256::digest(key.to_string_lossy().as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    dir.join("notes").join(format!("{hex}.json"))
}

/// What the notes are now: changes when one is added, edited or removed.
pub fn signature(viewer: &Viewer) -> (usize, Option<OpId>) {
    let notes = &viewer.seg.notes;
    (notes.defs().count(), notes.defs().map(|d| d.stamp).max())
}

/// Keep `viewer`'s notes for `image` (none: the file goes).
pub fn save(image: &Path, viewer: &Viewer) -> std::io::Result<()> {
    save_in(&crate::config::dir(), image, viewer)
}

fn save_in(dir: &Path, image: &Path, viewer: &Viewer) -> std::io::Result<()> {
    let file = file_in(dir, image);
    let notes: Vec<Entry> = viewer
        .notes()
        .into_iter()
        .map(|(id, n)| Entry {
            id: (id.author, id.lamport),
            at: n.at,
            text: n.text.clone(),
            author_name: n.author_name.clone(),
            created: n.created,
            to: n.to.clone(),
            resolved: n.resolved,
            resolved_by: n.resolved_by.clone(),
            frame: n.frame,
        })
        .collect();
    if notes.is_empty() {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let saved = Saved {
        image: image.to_string_lossy().into_owned(),
        notes,
    };
    crate::config::save(&file, &saved)
}

/// Bring back the notes kept for `image`; how many.
pub fn load(image: &Path, viewer: &mut Viewer) -> usize {
    load_in(&crate::config::dir(), image, viewer)
}

fn load_in(dir: &Path, image: &Path, viewer: &mut Viewer) -> usize {
    let Ok(text) = std::fs::read_to_string(file_in(dir, image)) else {
        return 0;
    };
    let Ok(saved) = serde_json::from_str::<Saved>(&text) else {
        return 0;
    };
    let mut n = 0;
    for e in saved.notes {
        let id = OpId {
            author: e.id.0,
            lamport: e.id.1,
        };
        let def = NoteDef {
            id,
            stamp: id,
            note: Some(Note {
                at: e.at,
                text: e.text,
                author_name: e.author_name,
                created: e.created,
                to: e.to,
                resolved: e.resolved,
                resolved_by: e.resolved_by,
                frame: e.frame,
            }),
        };
        if viewer.apply_note_def(&def, true) {
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_come_back_with_their_image() {
        let dir = std::env::temp_dir().join(format!("vb-local-notes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (a, b) = (Path::new("/d/sub-01_T1w.nii.gz"), Path::new("/d/sub-02_T1w.nii.gz"));
        let mut v = crate::viewer::tests::viewer();
        v.cursor = [1.0, 2.0, 3.0];
        let id = v.add_note_on("look here", Some(31)).unwrap();
        v.resolve_note(id, true);
        save_in(&dir, a, &v).unwrap();
        // Another image: nothing of a's.
        let mut other = crate::viewer::tests::viewer();
        assert_eq!(load_in(&dir, b, &mut other), 0);
        // a again, in a new viewer: the note, resolved, on its frame.
        let mut back = crate::viewer::tests::viewer();
        assert_eq!(load_in(&dir, a, &mut back), 1);
        let (old, note) = back.notes()[0];
        let note = note.clone();
        assert_eq!(note.text, "look here");
        assert!(note.resolved);
        assert_eq!(back.note_frame(old), Some(31));
        // A note made after does not take an earlier one's id.
        let new = back.add_note("and here").unwrap();
        assert_ne!(new, old);
        // All gone: the file goes.
        let mut empty = crate::viewer::tests::viewer();
        save_in(&dir, a, &empty).unwrap();
        assert_eq!(load_in(&dir, a, &mut empty), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
