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

/// The study a series belongs to: the navigator groups series by it.
/// Holds no patient information.
#[derive(Debug, Clone, PartialEq, Eq, Default, PartialOrd, Ord)]
pub struct Study {
    pub uid: String,
    /// `YYYY-MM-DD`, or empty.
    pub date: String,
    pub description: String,
}

impl Study {
    /// Group title: `STUDY · 2024-03-18 · Brain`.
    pub fn label(&self) -> String {
        let mut parts = vec!["STUDY".to_string()];
        parts.extend(
            [&self.date, &self.description]
                .into_iter()
                .filter(|v| !v.is_empty())
                .cloned(),
        );
        parts.join(" · ")
    }
}

/// One DICOM series (one echo of it, when it has several), as read from
/// the file headers alone: what the navigator lists before any pixel is
/// decoded. Never carries patient information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
    uid: String,
    /// `3 t1_mprage_sag`: series number and description.
    pub title: String,
    pub number: Option<i32>,
    pub description: String,
    /// Echo number, when the series has more than one echo.
    pub echo: Option<i32>,
    pub study: Study,
    pub modality: String,
    pub files: Vec<PathBuf>,
    pub bytes: u64,
    /// Image frames across all files (slices of a stack).
    pub frames: usize,
    /// Slice thickness or spacing in micrometres.
    pub thickness_um: Option<u32>,
    /// Repetition time in milliseconds.
    pub tr_ms: Option<u32>,
    /// Siemens mosaic: each file is one volume of a 4D run.
    pub mosaic: bool,
    /// Why the series cannot be read as one volume, if known from headers.
    pub issue: Option<crate::files::Issue>,
    /// Where edits of this series are saved (set by the workspace scan).
    pub save: PathBuf,
}

impl Series {
    /// Former save location (by series UID in the config directory). Edits
    /// saved there before DICOM edits moved beside the folder still load.
    pub(crate) fn legacy_save_path(&self) -> PathBuf {
        let key = Sha256::digest(self.uid.as_bytes());
        crate::recent::default_path()
            .with_file_name("dicom-labels")
            .join(format!("{key:x}_voxelbase_dseg.nii.gz"))
    }

    /// A short hash of the series UID: tells apart series that share a
    /// number and description.
    pub(crate) fn uid_tag(&self) -> String {
        let key = Sha256::digest(self.uid.as_bytes());
        format!("{key:x}")[..8].to_string()
    }

    /// File name stem for saves and exports: `003_t1_mprage_sag` (plus
    /// `_echo-2`). Only letters, digits, `-` and `_`.
    pub fn file_stem(&self) -> String {
        let clean: String = self
            .description
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let clean = clean.trim_matches('_');
        let mut stem = match (self.number, clean.is_empty()) {
            (Some(n), false) => format!("{n:03}_{clean}"),
            (Some(n), true) => format!("{n:03}"),
            (None, false) => clean.to_string(),
            (None, true) => format!("series_{}", self.uid_tag()),
        };
        if let Some(e) = self.echo {
            stem.push_str(&format!("_echo-{e}"));
        }
        stem
    }

    /// Geometry for the row: `176 SL · 1.0` (slices, thickness in mm), or
    /// `240 VOL · TR 2.0` for a mosaic run.
    pub fn geometry(&self) -> String {
        if self.mosaic {
            match self.tr_ms {
                Some(tr) => format!("{} VOL · TR {:.1}", self.files.len(), tr as f64 / 1000.0),
                None => format!("{} VOL", self.files.len()),
            }
        } else {
            match self.thickness_um {
                Some(t) => format!("{} SL · {:.1}", self.frames, t as f64 / 1000.0),
                None => format!("{} SL", self.frames),
            }
        }
    }
}

/// Headers of one file, as much as the navigator needs.
#[derive(Clone)]
struct Header {
    uid: String,
    number: Option<i32>,
    description: String,
    echo: Option<i32>,
    study: Study,
    modality: String,
    frames: usize,
    thickness: Option<f64>,
    tr: Option<f64>,
    mosaic: bool,
    scalar: bool,
    orientation: Option<[i64; 6]>,
    position: Option<[i64; 3]>,
}

fn header(obj: &InMemDicomObject) -> Option<Header> {
    let uid = string(obj, tags::SERIES_INSTANCE_UID)?;
    let int = |tag| string(obj, tag).and_then(|v| v.split('\\').next()?.trim().parse::<i32>().ok());
    let float = |tag| numbers::<1>(obj, tag).map(|[v]| v);
    let date = string(obj, tags::STUDY_DATE)
        .filter(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()))
        .map(|d| format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]))
        .unwrap_or_default();
    let frames = int(tags::NUMBER_OF_FRAMES).map_or(1, |n| n.max(1) as usize);
    let round = |v: f64, scale: f64| (v * scale).round() as i64;
    Some(Header {
        uid,
        number: int(tags::SERIES_NUMBER),
        description: string(obj, tags::SERIES_DESCRIPTION).unwrap_or_default(),
        echo: int(tags::ECHO_NUMBERS),
        study: Study {
            uid: string(obj, tags::STUDY_INSTANCE_UID).unwrap_or_default(),
            date,
            description: string(obj, tags::STUDY_DESCRIPTION).unwrap_or_default(),
        },
        modality: string(obj, tags::MODALITY).unwrap_or_default(),
        frames,
        thickness: float(tags::SPACING_BETWEEN_SLICES)
            .or_else(|| float(tags::SLICE_THICKNESS))
            .map(f64::abs)
            .filter(|&v| v > 0.0),
        tr: float(tags::REPETITION_TIME).filter(|&v| v > 0.0),
        mosaic: string(obj, tags::IMAGE_TYPE)
            .is_some_and(|v| v.split('\\').any(|part| part.trim() == "MOSAIC")),
        scalar: string(obj, tags::PHOTOMETRIC_INTERPRETATION)
            .is_none_or(|p| p == "MONOCHROME2" || p == "MONOCHROME1")
            && int(tags::SAMPLES_PER_PIXEL).is_none_or(|n| n == 1),
        orientation: numbers::<6>(obj, tags::IMAGE_ORIENTATION_PATIENT)
            .map(|o| o.map(|v| round(v, 1e3))),
        position: numbers::<3>(obj, tags::IMAGE_POSITION_PATIENT).map(|p| p.map(|v| round(v, 1e2))),
    })
}

/// Headers read so far, by path, with the size and modification time they
/// were read at: a rescan re-reads only files that changed.
type HeaderCache =
    std::collections::HashMap<PathBuf, (u64, Option<std::time::SystemTime>, Option<Header>)>;
static HEADERS: std::sync::LazyLock<std::sync::Mutex<HeaderCache>> =
    std::sync::LazyLock::new(Default::default);
/// Files whose headers were actually read (for tests).
pub static HEADER_READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The header of an image file (None: not an image), from the cache when
/// the file has not changed.
fn cached_header(path: &Path, bytes: u64) -> Option<Header> {
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Some((len, time, h)) = HEADERS.lock().unwrap().get(path)
        && *len == bytes
        && *time == mtime
    {
        return h.clone();
    }
    HEADER_READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let h = OpenFileOptions::new()
        .read_until(tags::PIXEL_DATA)
        .open_file(path)
        .ok()
        .filter(|obj| obj.element(tags::ROWS).is_ok() && obj.element(tags::COLUMNS).is_ok())
        .and_then(|obj| header(&obj));
    HEADERS
        .lock()
        .unwrap()
        .insert(path.to_path_buf(), (bytes, mtime, h.clone()));
    h
}

/// Group DICOM files into series from their headers alone. Returns the
/// series (one per echo) and how many files were skipped because they hold
/// no image (reports, raw data, unreadable files).
pub(crate) fn group_files(files: Vec<(PathBuf, u64)>) -> (Vec<Series>, usize) {
    struct Group {
        first: Header,
        files: Vec<PathBuf>,
        bytes: u64,
        frames: usize,
        scalar: bool,
        orientations: std::collections::BTreeSet<[i64; 6]>,
        positions: std::collections::BTreeSet<[i64; 3]>,
        located: usize,
    }
    let mut groups: BTreeMap<(String, Option<i32>), Group> = BTreeMap::new();
    let mut skipped = 0;
    for (path, bytes) in files {
        let Some(h) = cached_header(&path, bytes) else {
            skipped += 1;
            continue;
        };
        let key = (h.uid.clone(), h.echo);
        let g = groups.entry(key).or_insert_with(|| Group {
            first: Header {
                orientation: None,
                position: None,
                ..h.clone()
            },
            files: Vec::new(),
            bytes: 0,
            frames: 0,
            scalar: true,
            orientations: Default::default(),
            positions: Default::default(),
            located: 0,
        });
        g.files.push(path);
        g.bytes = g.bytes.saturating_add(bytes);
        g.frames += h.frames;
        g.scalar &= h.scalar;
        if h.frames == 1 {
            if let Some(o) = h.orientation {
                g.orientations.insert(o);
            }
            if let Some(p) = h.position {
                g.positions.insert(p);
                g.located += 1;
            }
        }
    }
    // Echoes become separate rows only when a series has several.
    let mut echoes: BTreeMap<String, usize> = BTreeMap::new();
    for (uid, _) in groups.keys() {
        *echoes.entry(uid.clone()).or_default() += 1;
    }
    let series = groups
        .into_values()
        .map(|g| {
            let h = g.first;
            let multi = echoes.get(&h.uid).copied().unwrap_or(1) > 1;
            let echo = h.echo.filter(|_| multi);
            let single = g.frames == g.files.len();
            let issue = if !g.scalar {
                Some(crate::files::Issue::unsupported_color())
            } else if h.mosaic {
                None
            } else if g.orientations.len() > 1 {
                Some(crate::files::Issue::mixed_planes())
            } else if single && g.located < g.files.len() {
                Some(crate::files::Issue::no_geometry())
            } else if single && g.positions.len() < g.located {
                Some(crate::files::Issue::overlapping())
            } else {
                None
            };
            let mut title = match (h.number, h.description.is_empty()) {
                (Some(n), false) => format!("{n} {}", h.description),
                (Some(n), true) => format!("SERIES {n}"),
                (None, false) => h.description.clone(),
                (None, true) => "DICOM".into(),
            };
            if let Some(e) = echo {
                title.push_str(&format!(" · E{e}"));
            }
            Series {
                uid: h.uid,
                title,
                number: h.number,
                description: h.description,
                echo,
                study: h.study,
                modality: h.modality,
                files: g.files,
                bytes: g.bytes,
                frames: g.frames,
                thickness_um: h.thickness.map(|t| (t * 1000.0).round() as u32),
                tr_ms: h.tr.map(|t| t.round() as u32),
                mosaic: h.mosaic,
                issue,
                save: PathBuf::new(),
            }
        })
        .collect();
    (series, skipped)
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

/// Small synthetic DICOM files for tests (unit tests and the UI lint): one
/// 4×4 MONOCHROME2 slice each. The patient name is set on purpose so tests
/// can check it never reaches the interface.
#[doc(hidden)]
pub mod testdata {
    use std::path::Path;

    use dicom_core::{DataElement, PrimitiveValue, VR};
    use dicom_dictionary_std::tags;
    use dicom_object::{FileMetaTableBuilder, InMemDicomObject};

    pub struct Slice<'a> {
        pub series: &'a str,
        pub number: i32,
        pub description: &'a str,
        pub echo: Option<i32>,
        pub orientation: &'a str,
        pub z: f64,
        pub instance: i32,
        pub color: bool,
        pub image: bool,
    }

    impl Default for Slice<'_> {
        fn default() -> Self {
            Slice {
                series: "1.2.826.0.1.3680043.2.1",
                number: 3,
                description: "t1_mprage_sag",
                echo: None,
                orientation: "1\\0\\0\\0\\1\\0",
                z: 0.0,
                instance: 1,
                color: false,
                image: true,
            }
        }
    }

    pub fn write(path: &Path, s: &Slice) {
        let mut obj = InMemDicomObject::new_empty();
        let mut put = |tag, vr, v: PrimitiveValue| {
            obj.put(DataElement::new(tag, vr, v));
        };
        let sop = format!("{}.{}.{}", s.series, s.echo.unwrap_or(0), s.instance);
        put(
            tags::SOP_CLASS_UID,
            VR::UI,
            "1.2.840.10008.5.1.4.1.1.4".into(),
        );
        put(tags::SOP_INSTANCE_UID, VR::UI, sop.as_str().into());
        put(tags::SERIES_INSTANCE_UID, VR::UI, s.series.into());
        put(
            tags::STUDY_INSTANCE_UID,
            VR::UI,
            "1.2.826.0.1.3680043.2.9".into(),
        );
        put(tags::STUDY_DATE, VR::DA, "20240318".into());
        put(tags::STUDY_DESCRIPTION, VR::LO, "Brain".into());
        put(tags::PATIENT_NAME, VR::PN, "Doe^Jane".into());
        put(tags::MODALITY, VR::CS, "MR".into());
        put(
            tags::SERIES_NUMBER,
            VR::IS,
            s.number.to_string().as_str().into(),
        );
        put(tags::SERIES_DESCRIPTION, VR::LO, s.description.into());
        put(
            tags::INSTANCE_NUMBER,
            VR::IS,
            s.instance.to_string().as_str().into(),
        );
        if let Some(e) = s.echo {
            put(tags::ECHO_NUMBERS, VR::IS, e.to_string().as_str().into());
        }
        put(tags::SLICE_THICKNESS, VR::DS, "1.0".into());
        put(tags::REPETITION_TIME, VR::DS, "2300".into());
        put(
            tags::IMAGE_ORIENTATION_PATIENT,
            VR::DS,
            s.orientation.into(),
        );
        put(
            tags::IMAGE_POSITION_PATIENT,
            VR::DS,
            format!("0\\0\\{}", s.z).as_str().into(),
        );
        put(tags::PIXEL_SPACING, VR::DS, "1\\1".into());
        if !s.image {
            let file = obj
                .with_meta(FileMetaTableBuilder::new().transfer_syntax("1.2.840.10008.1.2.1"))
                .unwrap();
            file.write_to_file(path).unwrap();
            return;
        }
        put(tags::ROWS, VR::US, PrimitiveValue::from(4u16));
        put(tags::COLUMNS, VR::US, PrimitiveValue::from(4u16));
        put(tags::BITS_ALLOCATED, VR::US, PrimitiveValue::from(16u16));
        put(tags::BITS_STORED, VR::US, PrimitiveValue::from(16u16));
        put(tags::HIGH_BIT, VR::US, PrimitiveValue::from(15u16));
        put(
            tags::PIXEL_REPRESENTATION,
            VR::US,
            PrimitiveValue::from(0u16),
        );
        put(
            tags::SAMPLES_PER_PIXEL,
            VR::US,
            PrimitiveValue::from(if s.color { 3u16 } else { 1u16 }),
        );
        put(
            tags::PHOTOMETRIC_INTERPRETATION,
            VR::CS,
            if s.color { "RGB" } else { "MONOCHROME2" }.into(),
        );
        let n = if s.color { 48 } else { 16 };
        let pixels: Vec<u16> = (0..n).map(|i| i as u16 + s.instance as u16 * 100).collect();
        put(tags::PIXEL_DATA, VR::OW, PrimitiveValue::U16(pixels.into()));
        let file = obj
            .with_meta(FileMetaTableBuilder::new().transfer_syntax("1.2.840.10008.1.2.1"))
            .unwrap();
        file.write_to_file(path).unwrap();
    }

    /// A clean 3-slice stack of `series` under `dir`.
    pub fn stack(dir: &Path, series: &str, number: i32, description: &str) {
        std::fs::create_dir_all(dir).unwrap();
        for i in 0..3 {
            write(
                &dir.join(format!("{number}_{i}.dcm")),
                &Slice {
                    series,
                    number,
                    description,
                    z: i as f64,
                    instance: i + 1,
                    ..Slice::default()
                },
            );
        }
    }
}
