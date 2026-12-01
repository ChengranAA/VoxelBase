//! Recipes (formats.md §4A, F9): the open image and its layers, written
//! without the subject, so switching subjects rebuilds the same view for
//! the next one. A key is the source plus the path with the subject taken
//! out (`derivatives/freesurfer/sub-*/surf/lh.white`); a DICOM series is
//! keyed by its number and description. A layer the next subject lacks is
//! `MISSING` — kept in the list, not drawn, back when switching back.

use std::path::{Path, PathBuf};

use crate::files::{Entry, Source, Workspace};

/// One file of a recipe, independent of the subject.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub source: Source,
    pub path: String,
}

/// The underlay and the layers, bottom first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Recipe {
    pub underlay: Option<Key>,
    pub layers: Vec<Key>,
}

/// `rel` with `sub-<subject>` (as a folder or a name entity) replaced by
/// `sub-*`.
fn generic(rel: &Path, subject: &str) -> String {
    let text = rel.to_string_lossy().replace('\\', "/");
    if subject.is_empty() {
        return text;
    }
    let tag = format!("sub-{subject}");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(&tag) {
        let end = at + tag.len();
        // Only whole entities: followed by `/`, `_`, `.` or the end.
        let whole = rest[end..]
            .chars()
            .next()
            .is_none_or(|c| matches!(c, '/' | '_' | '.'));
        out.push_str(&rest[..at]);
        out.push_str(if whole { "sub-*" } else { &tag });
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// The key of a workspace entry.
pub fn key(e: &Entry) -> Key {
    let path = match &e.dicom {
        Some(s) => format!(
            "{}|{}|{}",
            s.number.map_or(String::new(), |n| n.to_string()),
            s.description,
            s.echo.map_or(String::new(), |n| n.to_string())
        ),
        None => generic(&e.rel, &e.subject),
    };
    Key {
        source: e.source.clone(),
        path,
    }
}

impl Workspace {
    /// The entry of `subject` that `k` names, if it has one.
    pub fn resolve(&self, k: &Key, subject: &str) -> Option<usize> {
        self.images
            .iter()
            .position(|e| e.subject == subject && e.source == k.source && key(e) == *k)
    }

    /// The key of the file at `path`, if it is in the workspace.
    pub fn key_of(&self, path: &Path) -> Option<Key> {
        self.find(path).map(|i| key(&self.images[i]))
    }

    /// The subject `delta` steps from `subject` (wrapping).
    pub fn subject_step(&self, subject: &str, delta: i32) -> Option<String> {
        let subs = self.subjects();
        if subs.is_empty() {
            return None;
        }
        let at = subs.iter().position(|s| s == subject).unwrap_or(0) as i64;
        let n = subs.len() as i64;
        Some(subs[((at + delta as i64) % n + n) as usize % n as usize].clone())
    }
}

/// Where each layer of a recipe is for a subject: `Some(path)`, or `None`
/// (MISSING).
pub fn resolve_layers(ws: &Workspace, recipe: &Recipe, subject: &str) -> Vec<Option<PathBuf>> {
    recipe
        .layers
        .iter()
        .map(|k| ws.resolve(k, subject).map(|i| ws.images[i].path.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipe_follows_the_subject_and_marks_what_is_missing() {
        let root = std::env::temp_dir().join(format!("vb-recipe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let touch = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        };
        touch("dataset_description.json");
        for s in ["01", "02"] {
            touch(&format!("sub-{s}/anat/sub-{s}_T1w.nii.gz"));
            touch(&format!("derivatives/freesurfer/sub-{s}/surf/lh.white"));
        }
        touch("derivatives/freesurfer/sub-01/surf/lh.thickness");
        touch("derivatives/task/sub-01/func/sub-01_task-motor_zstat1.nii.gz");
        let ws = Workspace::scan(&root);
        let at = |rel: &str| ws.find(&root.join(rel)).unwrap();
        let recipe = Recipe {
            underlay: Some(key(&ws.images[at("sub-01/anat/sub-01_T1w.nii.gz")])),
            layers: vec![
                key(&ws.images[at("derivatives/freesurfer/sub-01/surf/lh.white")]),
                key(&ws.images[at("derivatives/freesurfer/sub-01/surf/lh.thickness")]),
                key(&ws.images[at("derivatives/task/sub-01/func/sub-01_task-motor_zstat1.nii.gz")]),
            ],
        };
        assert_eq!(
            recipe.layers[0].path,
            "derivatives/freesurfer/sub-*/surf/lh.white"
        );
        let next = ws.subject_step("01", 1).unwrap();
        assert_eq!(next, "02");
        let u = ws
            .resolve(recipe.underlay.as_ref().unwrap(), &next)
            .unwrap();
        assert_eq!(
            ws.images[u].path,
            root.join("sub-02/anat/sub-02_T1w.nii.gz")
        );
        let layers = resolve_layers(&ws, &recipe, &next);
        assert_eq!(
            layers,
            [
                Some(root.join("derivatives/freesurfer/sub-02/surf/lh.white")),
                None,
                None
            ]
        );
        // Back to sub-01: all there again.
        assert!(
            resolve_layers(&ws, &recipe, "01")
                .iter()
                .all(Option::is_some)
        );
        assert_eq!(generic(Path::new("sub-010/x"), "01"), "sub-010/x");
        std::fs::remove_dir_all(&root).ok();
    }
}
