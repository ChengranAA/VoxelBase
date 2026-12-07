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
    /// One kind of image out of an enhanced file holding several
    /// (`MAG`, `PHASE`, `REAL`, `IMAG`): the row's word.
    pub part: Option<&'static str>,
    /// Frames to read from a file, when the file holds several volumes
    /// (absent: every frame).
    pub picks: BTreeMap<PathBuf, Vec<u32>>,
    /// The folder this copy is in, when the same series lies in several.
    pub folder: Option<String>,
    /// No orientation or position at all: read on a 1 mm grid that lines
    /// up with nothing else.
    pub unplaced: bool,
    /// Volumes in a stack of single-slice files: every slice position
    /// repeats this many times (an fMRI run exported slice by slice, as GE
    /// and Philips do). 1: one volume.
    pub volumes: usize,
}

impl Series {
    /// A run: a Siemens mosaic, or slices that repeat at every position.
    pub fn is_4d(&self) -> bool {
        self.mosaic || self.volumes > 1
    }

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
        if let Some(part) = self.part {
            stem.push_str(&format!("_part-{}", part.to_ascii_lowercase()));
        }
        stem
    }

    /// What the navigator opens this series by: the first file, plus
    /// `#PHASE` (or `#E2-MAG` …) for one of several volumes in one file.
    pub fn entry_path(&self) -> PathBuf {
        let first = self.files[0].clone();
        if self.picks.is_empty() {
            return first;
        }
        let mut tag = String::new();
        if let Some(e) = self.echo {
            tag.push_str(&format!("E{e}"));
        }
        if let Some(p) = self.part {
            if !tag.is_empty() {
                tag.push('-');
            }
            tag.push_str(p);
        }
        let mut name = first.into_os_string();
        name.push(format!("#{tag}"));
        PathBuf::from(name)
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
    /// SOP instance UID: the same image found twice is a copy.
    instance: String,
    /// Orientation or position anywhere (top level or functional groups).
    placed: bool,
    /// An enhanced file holding several volumes (kinds of image, echoes):
    /// one entry each. Empty: the file is one volume.
    parts: Vec<Part>,
}

/// One volume out of an enhanced multiframe file.
#[derive(Clone)]
struct Part {
    echo: Option<i32>,
    kind: Option<&'static str>,
    frames: Vec<u32>,
    /// Two frames at one position: still several volumes (time points).
    overlapping: bool,
}

/// The fourth value of the frame type: `M` → `MAG`, `P` → `PHASE` …
fn frame_kind(group: &InMemDicomObject) -> Option<&'static str> {
    let item = [
        tags::MR_IMAGE_FRAME_TYPE_SEQUENCE,
        tags::CT_IMAGE_FRAME_TYPE_SEQUENCE,
    ]
    .into_iter()
    .find_map(|seq| items(group, seq)?.first())?;
    let value = string(item, tags::FRAME_TYPE)?;
    match value.split('\\').nth(3)?.trim() {
        "M" | "MAGNITUDE" => Some("MAG"),
        "P" | "PHASE" => Some("PHASE"),
        "R" | "REAL" => Some("REAL"),
        "I" | "IMAGINARY" => Some("IMAG"),
        _ => None,
    }
}

/// A frame's kind of image, echo time (µs) and position (0.01 mm).
type FrameKey = (Option<&'static str>, Option<i64>, Option<[i64; 3]>);
/// A volume's echo number and kind of image.
type PartKey = (Option<i32>, Option<&'static str>);

/// Split an enhanced multiframe file into its volumes: by kind of image
/// (magnitude, phase …) and by echo time, each only when it varies.
fn parts(obj: &InMemDicomObject) -> Vec<Part> {
    let Some(per_frame) = items(obj, tags::PER_FRAME_FUNCTIONAL_GROUPS_SEQUENCE) else {
        return Vec::new();
    };
    let shared = items(obj, tags::SHARED_FUNCTIONAL_GROUPS_SEQUENCE).and_then(|i| i.first());
    let echo_time = |g: &InMemDicomObject| {
        numbers::<1>(
            items(g, tags::MR_ECHO_SEQUENCE)?.first()?,
            tags::EFFECTIVE_ECHO_TIME,
        )
        .map(|[te]| (te * 1e3).round() as i64)
    };
    let frames: Vec<FrameKey> = per_frame
        .iter()
        .map(|g| {
            let kind = frame_kind(g).or_else(|| shared.and_then(frame_kind));
            let te = echo_time(g).or_else(|| shared.and_then(echo_time));
            let pos = numbers::<3>(
                items(g, tags::PLANE_POSITION_SEQUENCE)
                    .and_then(|i| i.first())
                    .unwrap_or(g),
                tags::IMAGE_POSITION_PATIENT,
            )
            .map(|p| p.map(|v| (v * 1e2).round() as i64));
            (kind, te, pos)
        })
        .collect();
    let kinds: std::collections::BTreeSet<_> = frames.iter().map(|f| f.0).collect();
    let times: std::collections::BTreeSet<_> = frames.iter().filter_map(|f| f.1).collect();
    if kinds.len() < 2 && times.len() < 2 {
        return Vec::new();
    }
    let mut out: BTreeMap<PartKey, Part> = BTreeMap::new();
    let mut seen: BTreeMap<PartKey, std::collections::BTreeSet<[i64; 3]>> = BTreeMap::new();
    for (i, (kind, te, pos)) in frames.into_iter().enumerate() {
        let echo = te
            .filter(|_| times.len() > 1)
            .and_then(|te| times.iter().position(|&t| t == te))
            .map(|n| n as i32 + 1);
        let kind = kind.filter(|_| kinds.len() > 1);
        let part = out.entry((echo, kind)).or_insert_with(|| Part {
            echo,
            kind,
            frames: Vec::new(),
            overlapping: false,
        });
        part.frames.push(i as u32);
        if let Some(p) = pos
            && !seen.entry((echo, kind)).or_default().insert(p)
        {
            part.overlapping = true;
        }
    }
    out.into_values().collect()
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
        instance: string(obj, tags::SOP_INSTANCE_UID).unwrap_or_default(),
        placed: spatial::<6>(
            obj,
            0,
            tags::PLANE_ORIENTATION_SEQUENCE,
            tags::IMAGE_ORIENTATION_PATIENT,
        )
        .is_some()
            || spatial::<3>(
                obj,
                0,
                tags::PLANE_POSITION_SEQUENCE,
                tags::IMAGE_POSITION_PATIENT,
            )
            .is_some(),
        parts: if frames > 1 { parts(obj) } else { Vec::new() },
    })
}

/// Headers read so far, by path, with the size and modification time they
/// were read at: a rescan re-reads only files that changed.
type HeaderCache =
    std::collections::HashMap<PathBuf, (u64, Option<std::time::SystemTime>, Option<Header>)>;
static HEADERS: std::sync::LazyLock<std::sync::Mutex<HeaderCache>> =
    std::sync::LazyLock::new(Default::default);
thread_local! {
    /// Files whose headers were actually read on this thread (for tests:
    /// per thread, so tests running side by side do not count each other).
    pub static HEADER_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The header of an image file (None: not an image), from the cache when
/// the file has not changed; `true` when the file had to be read.
fn cached_header(path: &Path, bytes: u64) -> (Option<Header>, bool) {
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Some((len, time, h)) = HEADERS.lock().unwrap().get(path)
        && *len == bytes
        && *time == mtime
    {
        return (h.clone(), false);
    }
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
    (h, true)
}

/// Group DICOM files into series from their headers alone. Returns the
/// series (one per echo, and per kind of image when an enhanced file holds
/// several) and how many files were skipped because they hold no image
/// (reports, raw data, unreadable files). The same series copied into
/// several folders (the same images twice) is one series per folder.
pub(crate) fn group_files(files: Vec<(PathBuf, u64)>) -> (Vec<Series>, usize) {
    struct Group {
        first: Header,
        echo: Option<i32>,
        part: Option<&'static str>,
        folder: Option<String>,
        files: Vec<PathBuf>,
        picks: BTreeMap<PathBuf, Vec<u32>>,
        bytes: u64,
        frames: usize,
        scalar: bool,
        overlapping: bool,
        placed: usize,
        orientations: std::collections::BTreeSet<[i64; 6]>,
        positions: std::collections::BTreeSet<[i64; 3]>,
        located: usize,
        per_position: BTreeMap<[i64; 3], usize>,
    }
    // Headers side by side: a run of a few hundred files is read in a
    // fraction of the time one at a time takes.
    use rayon::prelude::*;
    let headers: Vec<_> = files
        .into_par_iter()
        .map(|(path, bytes)| {
            let (h, fresh) = cached_header(&path, bytes);
            (path, bytes, h, fresh)
        })
        .collect();
    let fresh = headers.iter().filter(|h| h.3).count();
    HEADER_READS.with(|n| n.set(n.get() + fresh));
    let mut read = Vec::new();
    let mut skipped = 0;
    for (path, bytes, h, _) in headers {
        match h {
            Some(h) => read.push((path, bytes, h)),
            None => skipped += 1,
        }
    }
    // A series whose images turn up twice, in more than one folder, is
    // split by folder: each copy opens on its own.
    let mut copies: BTreeMap<
        &str,
        (
            std::collections::BTreeSet<&str>,
            std::collections::BTreeSet<&Path>,
            bool,
        ),
    > = BTreeMap::new();
    for (path, _, h) in &read {
        let c = copies.entry(h.uid.as_str()).or_default();
        if !h.instance.is_empty() && !c.0.insert(h.instance.as_str()) {
            c.2 = true;
        }
        if let Some(dir) = path.parent() {
            c.1.insert(dir);
        }
    }
    let split: std::collections::BTreeSet<String> = copies
        .into_iter()
        .filter(|(_, (_, dirs, twice))| *twice && dirs.len() > 1)
        .map(|(uid, _)| uid.to_string())
        .collect();
    type Key = (String, Option<i32>, Option<&'static str>, Option<String>);
    let mut groups: BTreeMap<Key, Group> = BTreeMap::new();
    for (path, bytes, h) in read {
        let folder = split.contains(&h.uid).then(|| {
            path.parent()
                .and_then(|d| d.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
        });
        let parts = if h.parts.is_empty() {
            vec![Part {
                echo: h.echo,
                kind: None,
                frames: Vec::new(),
                overlapping: false,
            }]
        } else {
            h.parts.clone()
        };
        for part in parts {
            let key = (h.uid.clone(), part.echo, part.kind, folder.clone());
            let g = groups.entry(key).or_insert_with(|| Group {
                first: Header {
                    orientation: None,
                    position: None,
                    parts: Vec::new(),
                    ..h.clone()
                },
                echo: part.echo,
                part: part.kind,
                folder: folder.clone(),
                files: Vec::new(),
                picks: BTreeMap::new(),
                bytes: 0,
                frames: 0,
                scalar: true,
                overlapping: false,
                placed: 0,
                orientations: Default::default(),
                positions: Default::default(),
                located: 0,
                per_position: BTreeMap::new(),
            });
            g.files.push(path.clone());
            g.scalar &= h.scalar;
            g.overlapping |= part.overlapping;
            g.placed += usize::from(h.placed);
            if part.frames.is_empty() {
                g.bytes = g.bytes.saturating_add(bytes);
                g.frames += h.frames;
            } else {
                g.bytes = g
                    .bytes
                    .saturating_add(bytes * part.frames.len() as u64 / h.frames.max(1) as u64);
                g.frames += part.frames.len();
                g.picks.insert(path.clone(), part.frames);
            }
            if h.frames == 1 {
                if let Some(o) = h.orientation {
                    g.orientations.insert(o);
                }
                if let Some(p) = h.position {
                    g.positions.insert(p);
                    g.located += 1;
                    *g.per_position.entry(p).or_default() += 1;
                }
            }
        }
    }
    // Echoes are named (E1, E2) only when a series has several.
    let mut echoes: BTreeMap<String, std::collections::BTreeSet<Option<i32>>> = BTreeMap::new();
    for (uid, echo, _, _) in groups.keys() {
        echoes.entry(uid.clone()).or_default().insert(*echo);
    }
    let series = groups
        .into_values()
        // A series without a single frame is not an image (board I3DOutIn
        // 08: nothing listed that cannot open).
        .filter(|g| g.frames > 0)
        .map(|g| {
            let h = g.first;
            let multi = echoes.get(&h.uid).is_some_and(|e| e.len() > 1);
            let echo = g.echo.filter(|_| multi);
            let single = g.frames == g.files.len();
            let unplaced = g.placed == 0 && !h.mosaic;
            // Every position the same number of times, more than once, in
            // one plane: volumes of a run, not overlapping slices.
            let first_count = g.per_position.values().next().copied().unwrap_or(1);
            let volumes = if single
                && g.positions.len() > 1
                && first_count > 1
                && g.located == g.files.len()
                && g.orientations.len() <= 1
                && !g.overlapping
                && g.per_position.values().all(|&n| n == first_count)
            {
                first_count
            } else {
                1
            };
            let issue = if !g.scalar {
                Some(crate::files::Issue::unsupported_color())
            } else if h.mosaic || unplaced {
                None
            } else if g.orientations.len() > 1 {
                Some(crate::files::Issue::mixed_planes())
            } else if g.overlapping {
                Some(crate::files::Issue::overlapping())
            } else if single && g.located < g.files.len() {
                Some(crate::files::Issue::no_geometry())
            } else if single && g.positions.len() < g.located && volumes == 1 {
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
                part: g.part,
                picks: g.picks,
                folder: g.folder,
                unplaced,
                volumes,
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

    /// A plane for an image that says nothing about where it is: axial,
    /// at the origin, its pixel spacing if it has one (else 1 mm). `order`
    /// only sorts the frames (kept in `origin[2]` until the stack is built).
    fn unplaced(obj: &InMemDicomObject, order: f64) -> Self {
        let spacing = spatial(obj, 0, tags::PIXEL_MEASURES_SEQUENCE, tags::PIXEL_SPACING)
            .filter(|s: &[f64; 2]| s.iter().all(|&v| v > 0.0))
            .unwrap_or([1.0, 1.0]);
        let thickness = spatial::<1>(obj, 0, tags::PIXEL_MEASURES_SEQUENCE, tags::SLICE_THICKNESS)
            .map(|[v]| v.abs())
            .filter(|&v| v > 0.0)
            .unwrap_or(1.0);
        Self {
            origin: [0.0, 0.0, order],
            row: [1.0, 0.0, 0.0],
            col: [0.0, 1.0, 0.0],
            spacing,
            thickness,
        }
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

/// Files at one slice position, each with its acquisition order.
type AtPosition = Vec<((i64, i64, i64), PathBuf)>;

/// A run stored slice by slice ([`Series::volumes`] > 1) as one series per
/// volume: at every position the files in acquisition order (temporal
/// position, then acquisition number, then instance number), the k-th of
/// each forming volume k.
pub fn split_volumes(series: &Series) -> Result<Vec<Series>, String> {
    let mut at: BTreeMap<[i64; 3], AtPosition> = BTreeMap::new();
    for path in &series.files {
        let obj = OpenFileOptions::new()
            .read_until(tags::PIXEL_DATA)
            .open_file(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let Some(p) = numbers::<3>(&obj, tags::IMAGE_POSITION_PATIENT) else {
            return Err(format!("{}: no slice position", path.display()));
        };
        let int = |t: Tag| {
            string(&obj, t)
                .and_then(|v| v.trim().parse::<f64>().ok())
                .map_or(i64::MAX, |v| v as i64)
        };
        let key = (
            int(tags::TEMPORAL_POSITION_IDENTIFIER),
            int(tags::ACQUISITION_NUMBER),
            int(tags::INSTANCE_NUMBER),
        );
        at.entry(p.map(|v| (v * 1e2).round() as i64))
            .or_default()
            .push((key, path.clone()));
    }
    let n = series.volumes;
    if at.values().any(|v| v.len() != n) {
        return Err("slice positions repeat unevenly".into());
    }
    let mut out: Vec<Series> = (0..n)
        .map(|_| Series {
            files: Vec::new(),
            volumes: 1,
            issue: None,
            mosaic: false,
            ..series.clone()
        })
        .collect();
    for files in at.values_mut() {
        files.sort();
        for (k, (_, f)) in files.iter().enumerate() {
            out[k].files.push(f.clone());
        }
    }
    for v in &mut out {
        v.frames = v.files.len();
    }
    Ok(out)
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
        let all: Vec<u32> = (0..pixels.number_of_frames()).collect();
        let picked = series.picks.get(path).unwrap_or(&all);
        let instance = string(&obj, tags::INSTANCE_NUMBER)
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(i as f64);
        for &index in picked {
            if index >= pixels.number_of_frames() {
                return Err(error(&crate::i18n::tr(
                    "帧数和文件头不符",
                    "fewer frames than the header lists",
                )));
            }
            // Nothing says where the image is: a 1 mm grid in reading
            // order (instance number, then frame).
            let plane = if series.unplaced {
                Plane::unplaced(&obj, instance * 1e5 + index as f64)
            } else {
                Plane::read(&obj, index as usize).map_err(|e| error(&e))?
            };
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
    let affine = if series.unplaced {
        frames.sort_by(|a, b| a.plane.origin[2].total_cmp(&b.plane.origin[2]));
        let first = frames[0].plane;
        Plane {
            origin: [0.0; 3],
            ..first
        }
        .affine([0.0, 0.0, first.thickness])
    } else {
        sort_stack(&mut frames)?
    };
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
        /// Orientation and position written (false: nothing says where).
        pub placed: bool,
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
                placed: true,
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
        if s.placed {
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
        }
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
