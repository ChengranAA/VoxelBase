//! Read scalar DICOM series with DICOM-rs. The viewer consumes the decoded
//! pixels and their RAS voxel geometry directly, just like other brick sources.

pub mod mosaic;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use dicom_dictionary_std::tags;
use dicom_object::{InMemDicomObject, OpenFileOptions, Tag, open_file};
use dicom_pixeldata::{PhotometricInterpretation, PixelDecoder};
use sha2::{Digest, Sha256};
use vb_core::{Affine, Dims, Volume};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
    uid: String,
    pub title: String,
    pub files: Vec<PathBuf>,
    pub bytes: u64,
}

impl Series {
    /// Stable and independent of the input directory, instance filenames,
    /// and series description. DICOM UIDs identify a series globally.
    pub(crate) fn save_path(&self) -> PathBuf {
        let key = Sha256::digest(self.uid.as_bytes());
        crate::recent::default_path()
            .with_file_name("dicom-labels")
            .join(format!("{key:x}_voxelbase_dseg.nii.gz"))
    }
}

/// Cheap discovery hint. DICOM-rs decides whether the file really is DICOM.
pub(crate) fn looks_like_dicom(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["dcm", "dicom", "ima"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
    {
        return true;
    }
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut magic = [0; 4];
    file.seek(SeekFrom::Start(128)).is_ok()
        && file.read_exact(&mut magic).is_ok()
        && magic == *b"DICM"
}

fn string(obj: &InMemDicomObject, tag: Tag) -> Option<String> {
    let value = obj.element(tag).ok()?.to_str().ok()?;
    let text = value.trim_matches([' ', '\0']);
    (!text.is_empty()).then(|| text.to_owned())
}

pub(crate) fn group_files(files: Vec<(PathBuf, u64)>) -> Vec<Series> {
    let mut groups = BTreeMap::new();
    for (path, bytes) in files {
        let Ok(obj) = OpenFileOptions::new()
            .read_until(tags::PIXEL_DATA)
            .open_file(&path)
        else {
            continue;
        };
        if obj.element(tags::ROWS).is_err() || obj.element(tags::COLUMNS).is_err() {
            continue;
        }
        let Some(uid) = string(&obj, tags::SERIES_INSTANCE_UID) else {
            continue;
        };
        let series = groups.entry(uid.clone()).or_insert_with(|| Series {
            uid,
            title: string(&obj, tags::SERIES_DESCRIPTION)
                .or_else(|| string(&obj, tags::SERIES_NUMBER).map(|n| format!("SERIES {n}")))
                .unwrap_or_else(|| "DICOM".into()),
            files: Vec::new(),
            bytes: 0,
        });
        series.files.push(path);
        series.bytes = series.bytes.saturating_add(bytes);
    }
    groups.into_values().collect()
}

type Vec3 = [f64; 3];

fn dot(a: Vec3, b: Vec3) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] - b[i])
}

fn norm(a: Vec3) -> f64 {
    dot(a, a).sqrt()
}

fn numbers<const N: usize>(obj: &InMemDicomObject, tag: Tag) -> Option<[f64; N]> {
    let values: [f64; N] = obj
        .element(tag)
        .ok()?
        .to_multi_float64()
        .ok()?
        .try_into()
        .ok()?;
    values.iter().all(|v| v.is_finite()).then_some(values)
}

fn items(obj: &InMemDicomObject, tag: Tag) -> Option<&[InMemDicomObject]> {
    obj.element(tag).ok()?.items()
}

fn spatial<const N: usize>(
    obj: &InMemDicomObject,
    frame: usize,
    sequence: Tag,
    tag: Tag,
) -> Option<[f64; N]> {
    let per_frame =
        items(obj, tags::PER_FRAME_FUNCTIONAL_GROUPS_SEQUENCE).and_then(|items| items.get(frame));
    let shared =
        items(obj, tags::SHARED_FUNCTIONAL_GROUPS_SEQUENCE).and_then(|items| items.first());
    [per_frame, shared]
        .into_iter()
        .flatten()
        .find_map(|group| numbers(items(group, sequence)?.first()?, tag))
        .or_else(|| numbers(obj, tag))
}

#[derive(Clone, Copy)]
struct Plane {
    origin: Vec3,
    row: Vec3,
    col: Vec3,
    spacing: [f64; 2],
    thickness: f64,
}

impl Plane {
    fn read(obj: &InMemDicomObject, frame: usize) -> Result<Self, &'static str> {
        let Some([rx, ry, rz, cx, cy, cz]) = spatial(
            obj,
            frame,
            tags::PLANE_ORIENTATION_SEQUENCE,
            tags::IMAGE_ORIENTATION_PATIENT,
        ) else {
            return Err(crate::i18n::tr(
                "缺少图像方向（Image Orientation）",
                "missing Image Orientation (Patient)",
            ));
        };
        let row = [rx, ry, rz];
        let col = [cx, cy, cz];
        if (norm(row) - 1.0).abs() > 1e-3
            || (norm(col) - 1.0).abs() > 1e-3
            || dot(row, col).abs() > 1e-3
        {
            return Err(crate::i18n::tr("图像方向无效", "invalid image orientation"));
        }
        let origin = spatial(
            obj,
            frame,
            tags::PLANE_POSITION_SEQUENCE,
            tags::IMAGE_POSITION_PATIENT,
        )
        .ok_or(crate::i18n::tr(
            "缺少图像位置（Image Position）",
            "missing Image Position (Patient)",
        ))?;
        let spacing = spatial(
            obj,
            frame,
            tags::PIXEL_MEASURES_SEQUENCE,
            tags::PIXEL_SPACING,
        )
        .filter(|spacing: &[f64; 2]| spacing.iter().all(|&v| v > 0.0))
        .ok_or(crate::i18n::tr(
            "缺少或无效的像素间距（Pixel Spacing）",
            "missing or invalid Pixel Spacing",
        ))?;
        let thickness = spatial::<1>(
            obj,
            frame,
            tags::PIXEL_MEASURES_SEQUENCE,
            tags::SPACING_BETWEEN_SLICES,
        )
        .or_else(|| {
            spatial(
                obj,
                frame,
                tags::PIXEL_MEASURES_SEQUENCE,
                tags::SLICE_THICKNESS,
            )
        })
        .map(|[v]| v.abs())
        .filter(|&v| v > 0.0)
        .unwrap_or(1.0);
        Ok(Self {
            origin,
            row,
            col,
            spacing,
            thickness,
        })
    }

    fn normal(self) -> Vec3 {
        let (a, b) = (self.row, self.col);
        std::array::from_fn(|i| a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3])
    }

    fn aligned(self, other: Self) -> bool {
        norm(sub(self.row, other.row)) <= 1e-4
            && norm(sub(self.col, other.col)) <= 1e-4
            && (0..2).all(|i| (self.spacing[i] - other.spacing[i]).abs() <= 1e-4)
    }

    fn affine(self, step: Vec3) -> Affine {
        let mut a = Affine::IDENTITY;
        for (axis, sign) in [-1.0, -1.0, 1.0].into_iter().enumerate() {
            a.0[axis] = [
                sign * self.row[axis] * self.spacing[1],
                sign * self.col[axis] * self.spacing[0],
                sign * step[axis],
                sign * self.origin[axis],
            ];
        }
        a
    }
}

struct Frame {
    plane: Plane,
    pixels: Vec<f32>,
}

/// Decode a conventional slice stack or an enhanced multiframe scalar volume.
pub fn read(series: &Series, mut progress: impl FnMut(f64)) -> Result<Volume<f32>, String> {
    let mut frames = Vec::new();
    let mut grid = None;
    let mut reference = None;
    for (i, path) in series.files.iter().enumerate() {
        let error = |message: &dyn std::fmt::Display| format!("{}: {message}", path.display());
        let obj = open_file(path).map_err(|e| error(&e))?;
        if string(&obj, tags::IMAGE_TYPE)
            .is_some_and(|v| v.split('\\').any(|part| part.trim() == "MOSAIC"))
        {
            return Err(error(&crate::i18n::tr(
                "西门子 mosaic 序列请作为 4D 打开",
                "Siemens mosaic DICOM is unsupported",
            )));
        }
        if let Some(uid) = string(&obj, tags::FRAME_OF_REFERENCE_UID)
            && reference.get_or_insert(uid.clone()) != &uid
        {
            return Err(error(&crate::i18n::tr(
                "一个序列里有多个参考坐标系",
                "multiple frames of reference in one DICOM series",
            )));
        }
        let pixels = obj.decode_pixel_data().map_err(|e| error(&e))?;
        if pixels.samples_per_pixel() != 1
            || pixels.photometric_interpretation() != &PhotometricInterpretation::Monochrome2
        {
            return Err(error(&crate::i18n::tr(
                "只支持 MONOCHROME2 灰度影像",
                "only MONOCHROME2 scalar DICOM volumes are supported",
            )));
        }
        let size = [pixels.columns(), pixels.rows()];
        if size.contains(&0) || pixels.number_of_frames() == 0 || *grid.get_or_insert(size) != size
        {
            return Err(error(&crate::i18n::tr(
                "序列里的图像尺寸不一致",
                "inconsistent DICOM image dimensions",
            )));
        }
        let slice_len = (size[0] as usize)
            .checked_mul(size[1] as usize)
            .ok_or_else(|| {
                error(&crate::i18n::tr(
                    "DICOM 图像太大",
                    "DICOM image is too large",
                ))
            })?;
        for index in 0..pixels.number_of_frames() {
            let plane = Plane::read(&obj, index as usize).map_err(|e| error(&e))?;
            let values: Vec<f32> = pixels.to_vec_frame(index).map_err(|e| error(&e))?;
            if values.len() != slice_len {
                return Err(error(&crate::i18n::tr(
                    "像素数与图像尺寸不符",
                    "DICOM pixel count does not match image dimensions",
                )));
            }
            frames.push(Frame {
                plane,
                pixels: values,
            });
        }
        progress((i + 1) as f64 / series.files.len() as f64);
    }
    let [width, height] = grid.ok_or(crate::i18n::tr(
        "没有找到 DICOM 图像帧",
        "no DICOM image frames found",
    ))?;
    let affine = sort_stack(&mut frames)?;
    let depth = u32::try_from(frames.len()).map_err(|_| "too many DICOM slices")?;
    Ok(Volume {
        dims: Dims([width, height, depth]),
        affine,
        data: frames.into_iter().flat_map(|frame| frame.pixels).collect(),
    })
}

fn sort_stack(frames: &mut [Frame]) -> Result<Affine, String> {
    let plane = frames[0].plane;
    let normal = plane.normal();
    if frames.iter().any(|frame| !plane.aligned(frame.plane)) {
        return Err(crate::i18n::tr(
            "这个序列的切片方向或像素间距不一致，不能拼成一个体积。请打开其他序列",
            "varying orientation or pixel spacing in DICOM series",
        )
        .to_owned());
    }
    frames.sort_by(|a, b| dot(a.plane.origin, normal).total_cmp(&dot(b.plane.origin, normal)));
    let first = frames[0].plane;
    if frames.len() == 1 {
        return Ok(first.affine(normal.map(|v| v * first.thickness)));
    }
    let step = sub(frames.last().unwrap().plane.origin, first.origin)
        .map(|v| v / (frames.len() - 1) as f64);
    let spacing = dot(step, normal);
    if spacing <= 1e-4
        || frames
            .windows(2)
            .any(|pair| dot(sub(pair[1].plane.origin, pair[0].plane.origin), normal) <= 1e-4)
    {
        return Err(crate::i18n::tr(
            "这个序列的切片位置重叠（多个体积、多回波或定位像），不能拼成一个体积",
            "overlapping DICOM slice positions (multiple volumes, echoes or localizers)",
        )
        .to_owned());
    }
    for (i, frame) in frames.iter().enumerate() {
        let expected = std::array::from_fn(|axis| first.origin[axis] + step[axis] * i as f64);
        if norm(sub(frame.plane.origin, expected)) > 0.05f64.min(spacing * 0.1) {
            return Err(crate::i18n::tr(
                "这个序列缺少切片或切片间距不均匀，不能拼成一个体积",
                "non-uniform DICOM slice geometry (missing or irregularly spaced slices)",
            )
            .to_owned());
        }
    }
    Ok(first.affine(step))
}
