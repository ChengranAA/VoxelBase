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
        let mut warnings: Vec<String> = crate::volumes::stopped_early(path).into_iter().collect();
        let mut opened = series_document(run, labels, &mut warnings);
        opened.image = Some(path.to_path_buf());
        return Ok(opened);
    }
    // A DICOM run (Siemens mosaic, or slices repeating at each position) is
    // 4D: it goes to the timeline like a 4D NIfTI.
    if let Some(series) = entry
        .and_then(|e| e.dicom.as_ref())
        .filter(|s| s.is_4d() && s.issue.is_none())
    {
        let run = if series.mosaic {
            crate::series::Series::open_mosaic(series, cache, progress)?
        } else {
            crate::series::Series::open_dicom_volumes(series, cache, progress)?
        };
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
        if entry
            .and_then(|e| e.dicom.as_ref())
            .is_some_and(|s| s.unplaced)
        {
            warnings.push(
                crate::i18n::tr(
                    "这个影像没有空间信息：按 1 mm 方格摆放，和别的影像对不齐。",
                    "This image has no position in space: it is laid on a 1 mm grid and does not line up with other images.",
                )
                .to_owned(),
            );
        }
        let mut used = None;
        let segmentation = labels.and_then(|p| match read_labels(p) {
            Ok(label) => match fits(&label, image.dims, &image.affine) {
                Ok(()) => {
                    used = Some(p.to_path_buf());
                    Some(label)
                }
                Err(e) => {
                    warnings.push(rejected(p, e));
                    None
                }
            },
            Err(e) => {
                warnings.push(e);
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
            // Atlas-like label images go to the ATLAS group (Pointer 05′).
            let candidates: Vec<_> = entry
                .segmentations
                .iter()
                .filter(|s| s.ours || !crate::atlas::is_reference(&s.path))
                .map(|s| s.path.clone())
                .collect();
            first_fitting(path, &candidates)
        });
    open(Some(path), labels.or(matched.as_deref()), cache, progress)
}

/// The document while nothing is open (a folder in Idle, after the open
/// file is unloaded, behind the start screen): one empty brick, no labels.
/// The views never show it (Idle covers them), so it holds no image of its
/// own to name or describe.
pub fn empty() -> Opened {
    let volume = vb_core::Volume::filled(
        vb_core::Dims([2, 2, 2]),
        vb_core::Affine::IDENTITY,
        0f32,
    );
    let source = Arc::new(MemoryPyramid::from_volume(volume));
    let viewer = Viewer::with_source(source.clone(), (0.0, 1.0), None);
    Opened {
        source,
        viewer,
        image: None,
        labels: None,
        warnings: Vec::new(),
        series: None,
    }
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
    let store = vb_store::open_or_convert(path, cache, |p| progress(p.fraction())).map_err(|e| match e {
        vb_store::StoreError::Nifti(e) => unreadable(path, &e),
        vb_store::StoreError::Io(io) => unreadable(path, &vb_core::nifti::NiftiError::Io(io)),
        e => rejected(path, e.to_string()),
    })?;
    progress(1.0);
    let store = Arc::new(store);
    let (dims, affine) = (store.base().dims, store.base().affine);
    let mut warnings = Vec::new();
    let mut used = None;
    let lab = match labels {
        // The same check as picking one in LAYERS (issue #13).
        Some(p) => match read_labels(p) {
            Ok(l) => match fits(&l, dims, &affine) {
                Ok(()) => {
                    used = Some(p.to_path_buf());
                    Some(l)
                }
                Err(e) => {
                    warnings.push(rejected(p, e));
                    None
                }
            },
            Err(e) => {
                warnings.push(e);
                None
            }
        },
        None => None,
    };
    let window = store.window();
    let mut viewer = Viewer::with_source(store.clone(), window, lab);
    // An RGB24 file shows its own colours (board I3DOutIn 08).
    if vb_core::nifti::read_header(path).is_ok_and(|h| h.datatype == vb_core::nifti::DataType::Rgb24) {
        viewer.colormap = vb_render::Colormap::Rgb;
    }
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
        if table.exists() {
            if let Err(e) = viewer.load_initial_label_table(&table) {
                warnings.push(e.to_string());
            }
        } else if let Some(names) = crate::atlas::freesurfer_names(p).or_else(|| crate::atlas::table_names(p)) {
            // aseg / aparc+aseg / wmparc with no table beside them: the
            // names FreeSurfer gives those ids; a BIDS / TemplateFlow dseg:
            // its `_dseg.tsv` (or a LUT) — for the ids in the volume.
            let present = viewer.seg.labels.present();
            // The rim's default names (1 CSF boundary, 2 WM boundary,
            // 3 grey matter) mean nothing here.
            for id in 1..=3u16 {
                viewer.seg.table.clear_initial(id);
            }
            let text: String = names
                .iter()
                .filter(|(id, _)| u16::try_from(**id).is_ok_and(|i| present.contains(&i)))
                .map(|(id, name)| {
                    let [r, g, b] = vb_seg::table::auto_color(*id as u16);
                    // ITK-SNAP's form: a quoted name may have spaces
                    // ("Frontal Pole", "Left-Cerebral-White-Matter").
                    format!("{id} {r} {g} {b} 1 1 1 \"{}\"\n", name.replace('"', "'"))
                })
                .collect();
            if !text.is_empty()
                && let Err(e) = viewer.load_initial_label_text(&text)
            {
                warnings.push(e);
            }
        } else if viewer.seg.labels.present().iter().any(|&id| id > 3) {
            // No table, and more than a rim's three labels (an atlas, a
            // parcellation): "Label N" throughout, not CSF / WM / GM for
            // its first three regions.
            for id in 1..=3u16 {
                viewer.seg.table.clear_initial(id);
            }
        }
    }
}

/// Put the segmentation at `path` under an open image in place (Flows A:
/// opening shows the image only; picking up a brush brings the labels in
/// without moving the view). Its label table comes along when there is one.
pub fn load_labels_into(viewer: &mut Viewer, path: &Path) -> Result<Vec<String>, String> {
    let labels =
        read_labels(path)?;
    fits(&labels, viewer.image.dims(), &viewer.image.affine())?;
    viewer.replace_labels(Some(labels))?;
    let mut warnings = Vec::new();
    load_label_table(viewer, Some(path), &mut warnings);
    Ok(warnings)
}

/// The same in a session (board ShareFiles 5 A): the segmentation at
/// `path` replaces the one shown as one shared op, with its table.
pub fn swap_labels_shared(viewer: &mut Viewer, path: &Path) -> Result<usize, String> {
    let labels =
        read_labels(path)?;
    fits(&labels, viewer.image.dims(), &viewer.image.affine())?;
    let table = std::fs::read_to_string(crate::label_table_path(path)).ok();
    viewer.swap_labels_shared(&labels, table.as_deref())
}

/// Meshes opened on their own (board MeshAlone 01 A, 03 A): an empty
/// grid around them stands in for the image, so the slices show only where
/// they cut and the crosshair has somewhere to be. A mesh without
/// geometry is taken as millimetres. The first path names the document.
pub fn open_meshes(paths: &[PathBuf]) -> Result<Opened, String> {
    let mut meshes = Vec::new();
    for p in paths {
        let mut m = crate::meshes::MeshLayer::open(p)?;
        if !m.placed() {
            m.set_align(crate::meshes::Align::File, &vb_core::Affine::IDENTITY);
        }
        m.color = crate::meshes::color_for(meshes.len());
        meshes.push(m);
    }
    let first = paths
        .first()
        .ok_or_else(|| crate::i18n::tr("没有网格。", "No mesh.").to_owned())?;
    Ok(mesh_document(meshes, first.clone()))
}

/// A document of `meshes` alone (also when the image under them is taken
/// away, or a mesh beyond the grid joins), named after `name`.
pub fn mesh_document(meshes: Vec<crate::meshes::MeshLayer>, name: PathBuf) -> Opened {
    let volume = mesh_grid(&meshes);
    let source = Arc::new(MemoryPyramid::from_volume(volume));
    let mut viewer = Viewer::with_source(source.clone(), (0.0, 1.0), None);
    viewer.mesh_only = true;
    viewer.meshes = meshes;
    viewer.meshes_generation = 1;
    // The crosshair starts at the middle of the meshes.
    if let Some(c) = mesh_centre(&viewer.meshes) {
        viewer.cursor = c;
        viewer.pan = c;
    }
    Opened {
        source,
        viewer,
        image: Some(name),
        labels: None,
        warnings: Vec::new(),
        series: None,
    }
}

/// Whether the meshes all lie inside the grid of `viewer` (else a grid
/// around them is built again).
pub fn meshes_fit(viewer: &Viewer) -> bool {
    let (lo, hi) = viewer.world_bounds();
    mesh_box(&viewer.meshes)
        .is_none_or(|(a, b)| (0..3).all(|k| a[k] >= lo[k] - 1e-3 && b[k] <= hi[k] + 1e-3))
}

/// The meshes' box, mm (None: no vertices).
fn mesh_box(meshes: &[crate::meshes::MeshLayer]) -> Option<([f64; 3], [f64; 3])> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for m in meshes.iter().filter(|m| !m.chunk.positions.is_empty()) {
        let (a, b) = m.bounds();
        for k in 0..3 {
            lo[k] = lo[k].min(f64::from(a[k]));
            hi[k] = hi[k].max(f64::from(b[k]));
        }
    }
    lo[0].is_finite().then_some((lo, hi))
}

fn mesh_centre(meshes: &[crate::meshes::MeshLayer]) -> Option<[f64; 3]> {
    mesh_box(meshes).map(|(lo, hi)| [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0))
}

/// An empty grid around the meshes with a margin, at most 192 voxels
/// along the longest side and no finer than 1 mm.
pub fn mesh_grid(meshes: &[crate::meshes::MeshLayer]) -> vb_core::Volume<f32> {
    let (lo, hi) = mesh_box(meshes).unwrap_or(([-50.0; 3], [50.0; 3]));
    let extent = (0..3).map(|k| hi[k] - lo[k]).fold(1.0, f64::max);
    let margin = 0.08 * extent + 2.0;
    let spacing = ((extent + 2.0 * margin) / 191.0).max(1.0);
    let dims = [0, 1, 2]
        .map(|k| (((hi[k] - lo[k] + 2.0 * margin) / spacing).ceil() as u32 + 1).clamp(2, 256));
    let mut affine = vb_core::Affine::IDENTITY;
    for (k, low) in lo.iter().enumerate() {
        affine.0[k][k] = spacing;
        affine.0[k][3] = low - margin;
    }
    vb_core::Volume::filled(vb_core::Dims(dims), affine, 0f32)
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
    affine: &vb_core::Affine,
    warnings: &mut Vec<String>,
) -> (Option<vb_core::Volume<u16>>, Option<PathBuf>) {
    let Some(p) = labels else { return (None, None) };
    match read_labels(p) {
        Ok(l) => match fits(&l, dims, affine) {
            Ok(()) => (Some(l), Some(p.to_path_buf())),
            Err(e) => {
                warnings.push(rejected(p, e));
                (None, None)
            }
        },
        Err(e) => {
            warnings.push(e);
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
    let (lab, used) = labels_for(labels, series.dims, &series.affine, warnings);
    let window = crate::auto_window(&series.mean);
    let pyramid = Arc::new(MemoryPyramid::from_volume(series.mean.clone()));
    let mut viewer = Viewer::with_source(pyramid.clone(), window, lab);
    load_label_table(&mut viewer, used.as_deref(), warnings);
    Opened {
        source: pyramid,
        viewer,
        image: None,
        labels: used,
        warnings: std::mem::take(warnings),
        series: Some(Arc::new(series)),
    }
}

/// A segmentation asked for and turned down, named (issue #23: the
/// warning says which file, and the app says what is shown instead).
/// A file that could not be read, in a short sentence with its name only
/// (never the whole path or the system's own words, §7.58).
/// A segmentation from any format an image opens from (NIfTI, and
/// FreeSurfer MGH / MGZ, MINC, …: aparc+aseg.mgz as it comes), rounded to
/// label ids.
pub fn read_labels(p: &Path) -> Result<vb_core::Volume<u16>, String> {
    if !crate::volumes::is_other_volume(p) {
        return vb_core::nifti::read_labels(p).map_err(|e| unreadable(p, &e));
    }
    let v = crate::volumes::read_frame(p, 0)?;
    let data = v.data.iter().map(|&x| x.round().clamp(0.0, u16::MAX as f32) as u16).collect();
    Ok(vb_core::Volume { dims: v.dims, affine: v.affine, data })
}

pub fn unreadable(p: &Path, e: &vb_core::nifti::NiftiError) -> String {
    use crate::i18n::tr;
    use vb_core::nifti::NiftiError as E;
    use std::io::ErrorKind as K;
    let why = match e {
        E::Io(io) if io.kind() == K::NotFound => tr("文件不存在", "the file is missing"),
        E::Io(io) if io.kind() == K::PermissionDenied => tr("没有读取权限", "no permission to read it"),
        E::Io(_) => tr("文件不完整或已损坏", "the file is incomplete or damaged"),
        E::BadMagic(_) => tr("不是 NIfTI 文件", "not a NIfTI file"),
        E::UnsupportedDatatype(_) => tr("数据类型不支持", "its data type is not supported"),
        E::BadDims(_) => tr("维度不对", "its dimensions are invalid"),
        E::FrameOutOfRange { .. } => tr("没有这一帧", "no such frame"),
    };
    rejected(p, why.to_owned())
}

fn rejected(p: &Path, why: String) -> String {
    let name = p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
    format!("{name}: {why}")
}

/// Whether a segmentation sits on the image's grid: the same dimensions
/// and the same voxel-to-world matrix (to 1e-3), at every way in (issue
/// #13). The message says which differs, and by how much where it is the
/// position.
pub fn fits(labels: &vb_core::Volume<u16>, dims: vb_core::Dims, affine: &vb_core::Affine) -> Result<(), String> {
    let (seg, image) = (labels.dims.0, dims.0);
    if labels.dims != dims {
        return Err(if crate::i18n::english() {
            format!("Segmentation grid {seg:?} does not match the image {image:?}; not loaded")
        } else {
            format!("分割 {seg:?} 与图像 {image:?} 网格不一致，没有载入")
        });
    }
    let worst = labels
        .affine
        .0
        .iter()
        .flatten()
        .zip(affine.0.iter().flatten())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f64, f64::max);
    if worst >= 1e-3 {
        let shift: Vec<f64> = (0..3).map(|r| labels.affine.0[r][3] - affine.0[r][3]).collect();
        let at = format!("{:+.1}, {:+.1}, {:+.1} mm", shift[0], shift[1], shift[2]);
        return Err(if crate::i18n::english() {
            format!(
                "The segmentation has the image's grid {seg:?} but sits elsewhere in space (origin {at}, or turned); not loaded. Resample or register it onto the image first."
            )
        } else {
            format!("分割与图像网格 {seg:?} 相同，但在空间里的位置不同（原点 {at}，或有旋转），没有载入。先把它重采样或配准到这张图像上。")
        });
    }
    Ok(())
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
        // Issue #13: the same grid 12 mm to the side is refused at start
        // too, and the message says it is the position.
        let mut shifted = lab.clone();
        shifted.affine.0[0][3] += 12.0;
        let moved = dir.join("moved_dseg.nii.gz");
        vb_core::nifti::write_volume(&moved, &shifted).unwrap();
        let o = open(Some(&ip), Some(&moved), Some(&cache), |_| {}).unwrap();
        assert!(o.labels.is_none());
        assert_eq!(o.warnings.len(), 1);
        assert!(o.warnings[0].contains("+12.0") && !o.warnings[0].contains("does not match"), "{}", o.warnings[0]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_rgb24_file_opens_in_its_own_colours() {
        let dir = std::env::temp_dir().join(format!("vb-open-rgb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("c.nii");
        let rgb: Vec<u8> = (0..4 * 4 * 4).flat_map(|i| [i as u8 * 4, 255 - i as u8, 7]).collect();
        let vol = vb_core::Volume {
            dims: vb_core::Dims([12, 4, 4]),
            affine: vb_core::Affine::IDENTITY,
            data: rgb,
        };
        vb_core::nifti::write_volume(&p, &vol).unwrap();
        let mut b = std::fs::read(&p).unwrap();
        b[42..44].copy_from_slice(&4i16.to_le_bytes());
        b[70..72].copy_from_slice(&128i16.to_le_bytes());
        b[72..74].copy_from_slice(&24i16.to_le_bytes());
        std::fs::write(&p, b).unwrap();
        let o = open(Some(&p), None, Some(&dir.join("cache")), |_| {}).unwrap();
        assert_eq!(o.viewer.colormap, vb_render::Colormap::Rgb);
        std::fs::remove_dir_all(&dir).ok();
    }

    fn write_box(path: &Path, lo: [f32; 3], hi: [f32; 3]) {
        let mut s = String::new();
        for c in 0..8 {
            let v: Vec<f32> = (0..3)
                .map(|k| if c >> k & 1 == 1 { hi[k] } else { lo[k] })
                .collect();
            s.push_str(&format!("v {} {} {}\n", v[0], v[1], v[2]));
        }
        for f in [
            [1, 3, 4],
            [1, 4, 2],
            [5, 6, 8],
            [5, 8, 7],
            [1, 2, 6],
            [1, 6, 5],
            [3, 7, 8],
            [3, 8, 4],
            [1, 5, 7],
            [1, 7, 3],
            [2, 4, 8],
            [2, 8, 6],
        ] {
            s.push_str(&format!("f {} {} {}\n", f[0], f[1], f[2]));
        }
        std::fs::write(path, s).unwrap();
    }

    #[test]
    fn meshes_open_alone_on_a_grid_around_them() {
        let dir = std::env::temp_dir().join(format!("vb-mesh-alone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.obj"), dir.join("b.obj"));
        write_box(&a, [-60.0, -20.0, 0.0], [-10.0, 30.0, 40.0]);
        write_box(&b, [10.0, -20.0, 0.0], [70.0, 30.0, 40.0]);
        let o = open_meshes(&[a.clone(), b.clone()]).unwrap();
        let v = &o.viewer;
        assert!(v.mesh_only);
        assert_eq!(v.meshes.len(), 2);
        assert_eq!(o.image.as_deref(), Some(a.as_path()));
        // Both meshes inside the grid, the crosshair at their middle.
        assert!(meshes_fit(v));
        assert!((v.cursor[0] - 5.0).abs() < 1e-6);
        assert!((v.cursor[1] - 5.0).abs() < 1e-6);
        assert!((v.cursor[2] - 20.0).abs() < 1e-6);
        // Different contour colours.
        assert_ne!(v.meshes[0].color, v.meshes[1].color);
        // At most 256 voxels a side, no finer than 1 mm.
        let dims = v.image.dims().0;
        assert!(dims.iter().all(|&n| (2..=256).contains(&n)));
        assert!(v.image.spacing().iter().all(|&s| s >= 1.0 - 1e-9));
        assert_eq!(v.draw_3d(), crate::volume3d::Draw::Seg);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_mesh_beyond_the_grid_does_not_fit() {
        let dir = std::env::temp_dir().join(format!("vb-mesh-grow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, far) = (dir.join("a.obj"), dir.join("far.obj"));
        write_box(&a, [0.0; 3], [20.0; 3]);
        write_box(&far, [300.0; 3], [320.0; 3]);
        let mut o = open_meshes(std::slice::from_ref(&a)).unwrap();
        assert!(meshes_fit(&o.viewer));
        o.viewer
            .meshes
            .push(crate::meshes::MeshLayer::open(&far).unwrap());
        assert!(!meshes_fit(&o.viewer));
        let meshes = std::mem::take(&mut o.viewer.meshes);
        let grown = mesh_document(meshes, a.clone());
        assert!(meshes_fit(&grown.viewer));
        assert_eq!(grown.viewer.meshes.len(), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_nearest_vertex_is_found() {
        let dir = std::env::temp_dir().join(format!("vb-mesh-vertex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.obj");
        write_box(&a, [0.0; 3], [10.0; 3]);
        let m = crate::meshes::MeshLayer::open(&a).unwrap();
        let (i, d) = m.nearest_vertex([9.0, 0.5, 0.0]).unwrap();
        assert_eq!(m.chunk.positions[i], [10.0, 0.0, 0.0]);
        assert!((d - (1.0f64 + 0.25).sqrt()).abs() < 1e-6);
        std::fs::remove_dir_all(&dir).ok();
    }
}
