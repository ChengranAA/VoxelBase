//! Keeping the navigator current (formats.md §4G, F6): the workspace is
//! looked at every half beat; after a change, once the folder has been
//! quiet for two beats (1.25 s at 96 BPM), it is rescanned. A rescan only
//! re-reads headers of files whose size or modification time changed
//! (`dicom` keeps a header cache). Dropped files are sorted first, like
//! ffs_viewer's `sort_dropped`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::files::Class;

/// How long a changed folder must stay quiet before a rescan, seconds
/// (two beats).
pub const QUIET: f64 = 2.0 * 60.0 / 96.0;
/// How often the folder is looked at, seconds (half a beat).
pub const POLL: f64 = 0.5 * 60.0 / 96.0;

/// File → (size, modification time).
pub type Snapshot = BTreeMap<PathBuf, (u64, Option<SystemTime>)>;

/// Every file under `root` (hidden folders and caches skipped), with its
/// size and modification time. Only directory listings and metadata.
pub fn snapshot(root: &Path) -> Snapshot {
    fn go(dir: &Path, depth: usize, out: &mut Snapshot, budget: &mut usize) {
        if depth > 8 || *budget == 0 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name.ends_with(".zarr") {
                continue;
            }
            let Ok(m) = std::fs::metadata(e.path()) else {
                continue;
            };
            if m.is_dir() {
                go(&e.path(), depth + 1, out, budget);
            } else {
                out.insert(e.path(), (m.len(), m.modified().ok()));
            }
        }
    }
    let mut out = Snapshot::new();
    go(root, 0, &mut out, &mut 50_000);
    out
}

/// Decides when to rescan from successive snapshots.
#[derive(Default)]
pub struct Watch {
    last: Option<Snapshot>,
    /// When the last change was seen (seconds, caller's clock).
    changed: Option<f64>,
}

impl Watch {
    /// Look at a new snapshot taken at `now`; true when a rescan is due
    /// (something changed and nothing has changed for [`QUIET`]).
    pub fn observe(&mut self, snap: Snapshot, now: f64) -> bool {
        match &self.last {
            None => {
                self.last = Some(snap);
                false
            }
            Some(last) if *last != snap => {
                self.last = Some(snap);
                self.changed = Some(now);
                false
            }
            Some(_) => match self.changed {
                Some(t) if now - t >= QUIET => {
                    self.changed = None;
                    true
                }
                _ => false,
            },
        }
    }
}

/// What a drop holds, sorted.
#[derive(Debug, Default, PartialEq)]
pub struct Dropped {
    /// FreeSurfer subject directories.
    pub subjects: Vec<PathBuf>,
    /// Other directories (datasets, DICOM folders, folders).
    pub dirs: Vec<PathBuf>,
    /// Images: NIfTI, MGZ, DICOM files.
    pub images: Vec<PathBuf>,
    /// Meshes, surfaces, per-vertex maps and labels (added as layers).
    pub layers: Vec<(PathBuf, Class)>,
    pub skipped: Vec<PathBuf>,
}

/// A FreeSurfer triangle surface (no extension; magic FF FF FE) or
/// curvature file (FF FF FF).
fn freesurfer_magic(path: &Path) -> Option<Class> {
    use std::io::Read;
    let mut b = [0u8; 3];
    std::fs::File::open(path).ok()?.read_exact(&mut b).ok()?;
    match b {
        [0xFF, 0xFF, 0xFE] => Some(Class::Surface),
        [0xFF, 0xFF, 0xFF] => Some(Class::SurfaceMap),
        _ => None,
    }
}

/// A mesh or surface that can be opened on its own (board MeshAlone):
/// OBJ, STL, `.surf.gii`, BrainVoyager `.srf`, a FreeSurfer surface.
pub fn is_mesh_file(path: &Path) -> bool {
    path.is_file()
        && match crate::files::mesh_class(path) {
            Some(c) => c == Class::Mesh,
            None => freesurfer_magic(path) == Some(Class::Surface),
        }
}

/// Sort dropped paths (ffs_viewer's `sort_dropped`).
pub fn sort_dropped(paths: &[PathBuf]) -> Dropped {
    let mut d = Dropped::default();
    for p in paths {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if p.is_dir() {
            if crate::files::is_freesurfer_subject(p) {
                d.subjects.push(p.clone());
            } else {
                d.dirs.push(p.clone());
            }
        } else if let Some(c) = crate::files::mesh_class(p) {
            d.layers.push((p.clone(), c));
        } else if name.ends_with(".annot") || name.ends_with(".label") {
            d.layers.push((p.clone(), Class::Label));
        } else if (name.ends_with(".mgz") || name.ends_with(".mgh"))
            && vb_core::mgh::is_per_vertex(p)
        {
            // lh.sig.mgh: values per vertex, not a volume (SurfaceData 04).
            d.layers.push((p.clone(), Class::SurfaceMap));
        } else if name.ends_with(".mgz") || name.ends_with(".mgh") || crate::files::is_image_file(p)
        {
            d.images.push(p.clone());
        } else if let Some(c) = freesurfer_magic(p) {
            d.layers.push((p.clone(), c));
        } else {
            d.skipped.push(p.clone());
        }
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_file_rescans_after_two_quiet_beats() {
        let dir = std::env::temp_dir().join(format!("vb-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut w = Watch::default();
        assert!(!w.observe(snapshot(&dir), 0.0));
        std::fs::write(dir.join("new.nii"), b"x").unwrap();
        assert!(!w.observe(snapshot(&dir), POLL));
        // Still being written: the quiet time starts again.
        std::fs::write(dir.join("new.nii"), b"xy").unwrap();
        assert!(!w.observe(snapshot(&dir), 2.0 * POLL));
        assert!(!w.observe(snapshot(&dir), 2.0 * POLL + QUIET - 0.01));
        assert!(w.observe(snapshot(&dir), 2.0 * POLL + QUIET));
        assert!(!w.observe(snapshot(&dir), 3.0 * POLL + QUIET));
        assert!((QUIET - 1.25).abs() < 1e-9);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unchanged_dicom_headers_are_not_read_again() {
        let root = std::env::temp_dir().join(format!("vb-watch-dicom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::dicom::testdata::stack(&root, "1.2.3.2", 2, "t1");
        let ws = crate::files::Workspace::scan_dicom(&root);
        assert_eq!(ws.images.len(), 1);
        let before = crate::dicom::HEADER_READS.with(|n| n.get());
        crate::dicom::testdata::stack(&root.join("more"), "1.2.3.3", 3, "t2");
        let again = ws.rescan();
        assert_eq!(again.images.len(), 2);
        // Only the three new files were read.
        let read = crate::dicom::HEADER_READS.with(|n| n.get()) - before;
        assert_eq!(read, 3);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn drops_are_sorted_by_what_they_are() {
        let dir = std::env::temp_dir().join(format!("vb-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("subj/surf")).unwrap();
        std::fs::write(dir.join("subj/surf/lh.white"), [0xFF, 0xFF, 0xFE, 0]).unwrap();
        std::fs::create_dir_all(dir.join("bids")).unwrap();
        std::fs::write(dir.join("lh.pial"), [0xFF, 0xFF, 0xFE, 0]).unwrap();
        std::fs::write(dir.join("lh.thickness"), [0xFF, 0xFF, 0xFF, 0]).unwrap();
        std::fs::write(dir.join("T1w.nii.gz"), b"x").unwrap();
        std::fs::write(dir.join("brain.obj"), b"v 0 0 0").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        let p = |n: &str| dir.join(n);
        let d = sort_dropped(&[
            p("subj"),
            p("bids"),
            p("lh.pial"),
            p("lh.thickness"),
            p("T1w.nii.gz"),
            p("brain.obj"),
            p("notes.txt"),
        ]);
        assert_eq!(d.subjects, [p("subj")]);
        assert_eq!(d.dirs, [p("bids")]);
        assert_eq!(d.images, [p("T1w.nii.gz")]);
        assert_eq!(
            d.layers,
            [
                (p("lh.pial"), Class::Surface),
                (p("lh.thickness"), Class::SurfaceMap),
                (p("brain.obj"), Class::Mesh)
            ]
        );
        assert_eq!(d.skipped, [p("notes.txt")]);
        std::fs::remove_dir_all(&dir).ok();
    }
}
