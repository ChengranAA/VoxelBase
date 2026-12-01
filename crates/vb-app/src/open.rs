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
use crate::files::Entry;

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
    /// A 4D series (BOLD): the viewer shows its mean.
    pub series: Option<Arc<crate::series::Series>>,
}

/// Open the selected workspace entry with an explicit or automatically matched
/// segmentation. The same entry point serves the viewer and screenshot CLI.
pub fn open_entry(
    path: &Path,
    entry: Option<&Entry>,
    labels: Option<&Path>,
    auto_labels: bool,
    cache: Option<&Path>,
    mut progress: impl FnMut(f64),
) -> Result<Opened, String> {
    // Formats read into memory (no brick cache): DICOM series and
    // FreeSurfer MGH / MGZ volumes.
    let mgh = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|n| n.ends_with(".mgz") || n.ends_with(".mgh"));
    if let Some(issue) = entry.and_then(|e| e.unreadable.as_ref()) {
        return Err(issue.sentence().to_owned());
    }
    // Other formats with several volumes are 4D runs too.
    if crate::volumes::is_other_volume(path) && crate::volumes::frames(path).is_some_and(|n| n > 1)
    {
        let run = crate::series::Series::open_volumes(path, cache, progress)?;
        let mut opened = series_document(run, labels, &mut Vec::new());
        opened.image = Some(path.to_path_buf());
        return Ok(opened);
    }
    // A Siemens mosaic run is 4D: it goes to the timeline like a 4D NIfTI.
    if let Some(series) = entry
        .and_then(|e| e.dicom.as_ref())
        .filter(|s| s.mosaic && s.issue.is_none())
    {
        let run = crate::series::Series::open_mosaic(series, cache, progress)?;
        let mut opened = series_document(run, labels, &mut Vec::new());
        opened.image = entry.map(|e| e.path.clone());
        return Ok(opened);
    }
    let memory = match entry.and_then(|e| e.dicom.as_ref()) {
        Some(series) => {
            if let Some(issue) = &series.issue {
                return Err(issue.sentence().to_owned());
            }
            Some(crate::dicom::read(series, |p| progress(0.9 * p))?)
        }
        None if mgh || crate::volumes::is_other_volume(path) => {
            progress(0.1);
            Some(crate::volumes::read_frame(path, 0)?)
        }
        None => None,
    };
    if let Some(image) = memory {
        let default = entry
            .and_then(|e| e.default_segmentation())
            .map(|s| s.path.as_path());
        let labels = labels.or(default.filter(|_| auto_labels));
        let mut warnings = Vec::new();
        let mut used = None;
        let segmentation = labels.and_then(|p| match vb_core::nifti::read_labels(p) {
            Ok(label)
                if label.dims == image.dims
                    && label
                        .affine
                        .0
                        .iter()
                        .flatten()
                        .zip(image.affine.0.iter().flatten())
                        .all(|(a, b)| (a - b).abs() < 1e-3) =>
            {
                used = Some(p.to_path_buf());
                Some(label)
            }
            Ok(_) => {
                warnings.push(
                    crate::i18n::tr(
                        "分割在另一个网格上，已跳过。",
                        "Segmentation skipped because it is on another grid.",
                    )
                    .to_owned(),
                );
                None
            }
            Err(e) => {
                warnings.push(format!("{}: {e}", p.display()));
                None
            }
        });
        let window = crate::auto_window(&image);
        let source = Arc::new(MemoryPyramid::from_volume(image));
        let mut viewer = Viewer::with_source(source.clone(), window, segmentation);
        load_label_table(&mut viewer, used.as_deref(), &mut warnings);
        progress(1.0);
        return Ok(Opened {
            source,
            viewer,
            image: Some(entry.map_or_else(|| path.to_path_buf(), |e| e.path.clone())),
            labels: used,
            warnings,
            series: None,
        });
    }
    let matched = entry
        .filter(|_| labels.is_none() && auto_labels)
        .and_then(|entry| {
            let candidates: Vec<_> = entry.segmentations.iter().map(|s| s.path.clone()).collect();
            first_fitting(path, &candidates)
        });
    open(Some(path), labels.or(matched.as_deref()), cache, progress)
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
            series: None,
        });
    };
    if crate::series::Series::is_4d(path) {
        return open_series(path, labels, cache, progress);
    }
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
                warnings.push(grid_mismatch(l.dims.0, dims.0));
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
    load_label_table(&mut viewer, used.as_deref(), &mut warnings);
    Ok(Opened {
        source: store,
        viewer,
        image: Some(path.to_path_buf()),
        labels: used,
        warnings,
        series: None,
    })
}

fn load_label_table(viewer: &mut Viewer, used: Option<&Path>, warnings: &mut Vec<String>) {
    if let Some(p) = used {
        let table = crate::label_table_path(p);
        if table.exists()
            && let Err(e) = viewer.load_initial_label_table(&table)
        {
            warnings.push(e.to_string());
        }
    }
}

/// Put the segmentation at `path` under an open image in place (Flows A:
/// opening shows the image only; picking up a brush brings the labels in
/// without moving the view). Its label table comes along when there is one.
pub fn load_labels_into(viewer: &mut Viewer, path: &Path) -> Result<Vec<String>, String> {
    let labels =
        vb_core::nifti::read_labels(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (dims, affine) = (viewer.image.dims(), viewer.image.affine());
    let same = labels
        .affine
        .0
        .iter()
        .flatten()
        .zip(affine.0.iter().flatten())
        .all(|(a, b)| (a - b).abs() < 1e-3);
    if labels.dims != dims || !same {
        return Err(grid_mismatch(labels.dims.0, dims.0));
    }
    viewer.replace_labels(Some(labels))?;
    let mut warnings = Vec::new();
    load_label_table(viewer, Some(path), &mut warnings);
    Ok(warnings)
}

/// The first of `candidates` on `image`'s grid (headers only), so a
/// segmentation of another acquisition of the session is skipped.
pub fn first_fitting(image: &Path, candidates: &[PathBuf]) -> Option<PathBuf> {
    let dims = vb_core::nifti::read_header(image).ok()?.dims;
    candidates
        .iter()
        .find(|c| vb_core::nifti::read_header(c).is_ok_and(|h| h.dims == dims))
        .cloned()
}

/// Read a segmentation for an image grid: Some if it fits, else a warning.
fn labels_for(
    labels: Option<&Path>,
    dims: vb_core::Dims,
    warnings: &mut Vec<String>,
) -> (Option<vb_core::Volume<u16>>, Option<PathBuf>) {
    let Some(p) = labels else { return (None, None) };
    match vb_core::nifti::read_labels(p) {
        Ok(l) if l.dims == dims => (Some(l), Some(p.to_path_buf())),
        Ok(l) => {
            warnings.push(grid_mismatch(l.dims.0, dims.0));
            (None, None)
        }
        Err(e) => {
            warnings.push(format!("{}: {e}", p.display()));
            (None, None)
        }
    }
}

/// A 4D series: convert once, show its mean (frames on demand later).
fn open_series(
    path: &Path,
    labels: Option<&Path>,
    cache: Option<&Path>,
    progress: impl FnMut(f64),
) -> Result<Opened, String> {
    let series = crate::series::Series::open(path, cache, progress)?;
    let mut opened = series_document(series, labels, &mut Vec::new());
    opened.image = Some(path.to_path_buf());
    Ok(opened)
}

/// The document of a converted series: its mean as the image.
fn series_document(
    series: crate::series::Series,
    labels: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Opened {
    let (lab, used) = labels_for(labels, series.dims, warnings);
    let window = crate::auto_window(&series.mean);
    let pyramid = Arc::new(MemoryPyramid::from_volume(series.mean.clone()));
    let mut viewer = Viewer::with_source(pyramid.clone(), window, lab);
    if let Some(p) = &used {
        let table = crate::label_table_path(p);
        if table.exists()
            && let Err(e) = viewer.load_initial_label_table(&table)
        {
            warnings.push(e.to_string());
        }
    }
    Opened {
        source: pyramid,
        viewer,
        image: None,
        labels: used,
        warnings: std::mem::take(warnings),
        series: Some(Arc::new(series)),
    }
}

/// The warning when a segmentation does not fit its image.
fn grid_mismatch(seg: [u32; 3], image: [u32; 3]) -> String {
    if crate::i18n::english() {
        format!(
            "Segmentation grid {seg:?} does not match the image {image:?}; opened the image only"
        )
    } else {
        format!("分割 {seg:?} 与图像 {image:?} 网格不一致，只打开了图像")
    }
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
