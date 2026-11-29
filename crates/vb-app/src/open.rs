//! Opening an image (and its segmentation) into a ready [`Viewer`].
//!
//! Runs anywhere, including a worker thread: the shell opens files in the
//! background and swaps the result in, so the window never freezes while a
//! large NIfTI is converted into the brick cache.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use vb_core::BrickSource;
use vb_store::MemoryPyramid;

use crate::Viewer;

/// A loaded image with its viewer.
pub struct Opened {
    /// The volume for the renderer.
    pub source: Arc<dyn BrickSource>,
    pub viewer: Viewer,
    pub image: Option<PathBuf>,
    /// The segmentation actually loaded (None if none, or not usable).
    pub labels: Option<PathBuf>,
    /// Something the user should know (labels skipped, table unreadable).
    pub warnings: Vec<String>,
}

/// Open `image` (None: the synthetic phantom) with `labels`, converting it
/// into the brick cache the first time; `progress` gets 0..1 while that
/// happens. A segmentation on another grid is skipped with a warning
/// rather than failing the open.
pub fn open(
    image: Option<&Path>,
    labels: Option<&Path>,
    cache: Option<&Path>,
    mut progress: impl FnMut(f64),
) -> Result<Opened, String> {
    let Some(path) = image else {
        let (img, lab) = vb_core::synthetic::mp2rage_phantom();
        let window = crate::auto_window(&img);
        let pyramid = Arc::new(MemoryPyramid::from_volume(img));
        let viewer = Viewer::with_source(pyramid.clone(), window, Some(lab));
        return Ok(Opened {
            source: pyramid,
            viewer,
            image: None,
            labels: None,
            warnings: Vec::new(),
        });
    };
    let store = vb_store::open_or_convert(path, cache, |p| progress(p.fraction()))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    progress(1.0);
    let store = Arc::new(store);
    let dims = store.base().dims;
    let mut warnings = Vec::new();
    let mut used = None;
    let lab = match labels {
        Some(p) => match vb_core::nifti::read_labels(p) {
            Ok(l) if l.dims == dims => {
                used = Some(p.to_path_buf());
                Some(l)
            }
            Ok(l) => {
                warnings.push(format!(
                    "分割 {:?} 与图像 {:?} 网格不一致，只打开了图像",
                    l.dims.0, dims.0
                ));
                None
            }
            Err(e) => {
                warnings.push(format!("{}: {e}", p.display()));
                None
            }
        },
        None => None,
    };
    let window = store.window();
    let mut viewer = Viewer::with_source(store.clone(), window, lab);
    if let Some(p) = &used {
        let table = crate::label_table_path(p);
        if table.exists()
            && let Err(e) = viewer.load_initial_label_table(&table)
        {
            warnings.push(e.to_string());
        }
    }
    Ok(Opened {
        source: store,
        viewer,
        image: Some(path.to_path_buf()),
        labels: used,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send<T: Send>() {}

    #[test]
    fn opened_can_cross_threads() {
        assert_send::<Opened>();
    }

    #[test]
    fn mismatched_labels_open_the_image_alone() {
        let dir = std::env::temp_dir().join(format!("vb-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (img, lab) = vb_core::synthetic::mp2rage_phantom();
        let ip = dir.join("img.nii.gz");
        vb_core::nifti::write_volume(&ip, &img).unwrap();
        let small = vb_core::Volume::filled(vb_core::Dims([4, 4, 4]), img.affine, 0u16);
        let bad = dir.join("bad_dseg.nii.gz");
        vb_core::nifti::write_volume(&bad, &small).unwrap();
        let good = dir.join("img_dseg.nii.gz");
        vb_core::nifti::write_volume(&good, &lab).unwrap();
        let cache = dir.join("cache");
        let mut last = 0.0;
        let o = open(Some(&ip), Some(&bad), Some(&cache), |p| last = p).unwrap();
        assert_eq!(last, 1.0);
        assert!(o.labels.is_none());
        assert_eq!(o.warnings.len(), 1);
        let o = open(Some(&ip), Some(&good), Some(&cache), |_| {}).unwrap();
        assert_eq!(o.labels.as_deref(), Some(good.as_path()));
        assert!(o.warnings.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
}
