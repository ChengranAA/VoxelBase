//! Drafts of unsaved segmentations (board SaveKeep R5): while a file has
//! unsaved edits a copy is written to the cache every minute, so a crash
//! or a forced quit loses at most a minute. Opening the folder again finds
//! the drafts newer than their files and offers them once.
//!
//! A draft is three files under `<cache>/drafts/`, named for the image:
//! the labels (`.nii.gz`), their table (`.labels.txt`) and what they
//! belong to (`.json`).

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What a draft belongs to.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Meta {
    /// The image the segmentation is drawn on.
    pub image: PathBuf,
    /// Where SAVE would write it.
    pub save_path: PathBuf,
    /// The segmentation file it was loaded from, if any.
    pub labels_path: Option<PathBuf>,
}

/// A draft found on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub meta: Meta,
    /// The labels and their table in the cache.
    pub labels: PathBuf,
    pub table: PathBuf,
}

/// Where drafts live.
pub fn dir(cache: &Path) -> PathBuf {
    cache.join("drafts")
}

/// A draft's file name stem, from its image's path.
fn key(image: &Path) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in image.to_string_lossy().as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn paths(cache: &Path, image: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let d = dir(cache);
    let k = key(image);
    (
        d.join(format!("{k}.nii.gz")),
        d.join(format!("{k}.labels.txt")),
        d.join(format!("{k}.json")),
    )
}

/// Write `image`'s draft (replacing an earlier one): the labels first,
/// the note of what they belong to last, each through a temporary file.
/// The labels go out slice by slice from their painted bricks: a draft of
/// a 100 µm template never becomes a 17 GB volume in memory.
pub fn write(cache: &Path, meta: &Meta, labels: &vb_seg::LabelSnapshot, table: &str) -> std::io::Result<()> {
    let (vol, tab, note) = paths(cache, &meta.image);
    std::fs::create_dir_all(dir(cache))?;
    let tmp = |p: &Path| p.with_extension("tmp");
    // `x.nii.gz.tmp` would not be read as gzip: the temporary keeps the
    // ending and the rename gives the name.
    let vol_tmp = vol.with_file_name(format!("{}.tmp.nii.gz", key(&meta.image)));
    vb_core::nifti::write_volume_slices(&vol_tmp, labels.dims, labels.affine, Default::default(), |z, buf| {
        labels.slice(z, buf)
    })
    .map_err(std::io::Error::other)?;
    std::fs::rename(&vol_tmp, &vol)?;
    std::fs::write(tmp(&tab), table)?;
    std::fs::rename(tmp(&tab), &tab)?;
    let json = serde_json::to_string_pretty(meta).map_err(std::io::Error::other)?;
    std::fs::write(tmp(&note), json)?;
    std::fs::rename(tmp(&note), &note)
}

/// Forget `image`'s draft (it was saved or dropped).
pub fn remove(cache: &Path, image: &Path) {
    let (vol, tab, note) = paths(cache, image);
    for p in [note, vol, tab] {
        let _ = std::fs::remove_file(p);
    }
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Drafts of images under `root` that are newer than what was saved of
/// them (the file they were loaded from, else where SAVE writes, else
/// nothing), oldest image path first. Drafts that are older are removed.
pub fn pending(cache: &Path, root: &Path) -> Vec<Draft> {
    let Ok(entries) = std::fs::read_dir(dir(cache)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let Some(meta) = std::fs::read_to_string(&p)
            .ok()
            .and_then(|t| serde_json::from_str::<Meta>(&t).ok())
        else {
            continue;
        };
        if !meta.image.starts_with(root) {
            continue;
        }
        let (vol, tab, _) = paths(cache, &meta.image);
        let Some(written) = modified(&p) else {
            continue;
        };
        if !vol.exists() {
            continue;
        }
        let saved = meta
            .labels_path
            .as_deref()
            .and_then(modified)
            .or_else(|| modified(&meta.save_path));
        if saved.is_some_and(|s| s >= written) {
            remove(cache, &meta.image);
            continue;
        }
        out.push(Draft {
            meta,
            labels: vol,
            table: tab,
        });
    }
    out.sort_by(|a, b| a.meta.image.cmp(&b.meta.image));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use vb_core::{Affine, Dims, Volume};

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vb-drafts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn write_find_remove() {
        let base = tmpdir("wfr");
        let cache = base.join("cache");
        let root = base.join("data");
        let image = root.join("sub-01_T1w.nii.gz");
        let meta = Meta {
            image: image.clone(),
            save_path: root.join("derivatives/sub-01_dseg.nii.gz"),
            labels_path: None,
        };
        let mut vol = Volume::filled(Dims([40, 5, 35]), Affine::IDENTITY, 0u16);
        vol.data[5] = 3;
        // Past the first brick in x and z, in a brick cut by the edge.
        let far = 33 + 40 * (4 + 5 * 34);
        vol.data[far] = 7;
        let labels = vb_seg::LabelVolume::from_dense(&vol).snapshot();
        write(&cache, &meta, &labels, "3 255 0 0 1 1 1 \"rim\"\n").unwrap();
        // Another folder's drafts are not offered.
        assert!(pending(&cache, &base.join("other")).is_empty());
        let found = pending(&cache, &root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].meta, meta);
        let back = vb_core::nifti::read_labels(&found[0].labels).unwrap();
        assert_eq!(back.data[5], 3);
        assert_eq!(back.data[far], 7);
        assert_eq!(back.data.iter().filter(|&&l| l != 0).count(), 2);
        assert!(
            std::fs::read_to_string(&found[0].table)
                .unwrap()
                .contains("rim")
        );
        remove(&cache, &image);
        assert!(pending(&cache, &root).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn older_than_the_saved_file_is_dropped() {
        let base = tmpdir("old");
        let cache = base.join("cache");
        let root = base.join("data");
        std::fs::create_dir_all(&root).unwrap();
        let saved = root.join("seg.nii.gz");
        let meta = Meta {
            image: root.join("t1.nii.gz"),
            save_path: saved.clone(),
            labels_path: Some(saved.clone()),
        };
        let vol = vb_seg::LabelVolume::new(Dims([2, 2, 2]), Affine::IDENTITY).snapshot();
        write(&cache, &meta, &vol, "").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&saved, b"newer").unwrap();
        assert!(pending(&cache, &root).is_empty());
        assert!(!paths(&cache, &meta.image).2.exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
