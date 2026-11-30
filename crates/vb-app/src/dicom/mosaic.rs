//! Standalone reader for Siemens classic MR mosaics with a CSA2 image header.
//! Each DICOM instance contains one tiled 3D volume.

use std::path::{Path, PathBuf};

use dicom_dictionary_std::tags;
use dicom_object::{InMemDicomObject, OpenFileOptions, Tag, open_file};
use dicom_pixeldata::{PhotometricInterpretation, PixelDecoder};
use vb_core::{Affine, Dims, Volume};

use super::{Plane, Vec3, dot, norm, numbers, string};

/// One Siemens mosaic acquisition with a shared voxel grid. Header discovery
/// leaves the pixels on disk. Call [`Self::frame`] to decode one volume.
#[derive(Debug)]
pub struct MosaicSeries {
    frames: Vec<PathBuf>,
    layout: Layout,
    tr_seconds: Option<f64>,
}

impl MosaicSeries {
    /// Inspect the files of one acquisition, in any input order.
    ///
    /// Uses unique Temporal Position Identifiers when present on every
    /// instance. With no temporal identifiers, sorts by unique Instance
    /// Numbers. Frames with a different echo or grid belong in a separate
    /// acquisition.
    pub fn open(paths: impl IntoIterator<Item = impl AsRef<Path>>) -> Result<Self, String> {
        let mut frames = Vec::new();
        let mut first = None::<Header>;
        for path in paths {
            let path = path.as_ref();
            let obj = OpenFileOptions::new()
                .read_until(tags::PIXEL_DATA)
                .open_file(path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let header = Header::read(&obj).map_err(|e| format!("{}: {e}", path.display()))?;
            let base = first.get_or_insert_with(|| header.clone());
            if !base.matches(&header) {
                return Err(format!(
                    "{}: {}",
                    path.display(),
                    crate::i18n::tr(
                        "mosaic 的采集或体素网格不同",
                        "mosaic acquisition or voxel grid differs"
                    )
                ));
            }
            frames.push((header.temporal, header.instance, path.to_path_buf()));
        }
        let first = first.ok_or(crate::i18n::tr(
            "没有提供 mosaic 文件",
            "no Siemens mosaic files supplied",
        ))?;
        let temporal = frames.iter().any(|frame| frame.0.is_some());
        let mut ordered: Vec<_> = frames
            .into_iter()
            .map(|(t, i, path)| {
                let key = if temporal { t } else { i };
                let tag = if temporal {
                    "Temporal Position Identifier"
                } else {
                    "Instance Number"
                };
                let key = key.ok_or_else(|| format!("{}: missing {tag}", path.display()))?;
                Ok::<_, String>((key, path))
            })
            .collect::<Result<_, _>>()?;
        ordered.sort_unstable_by_key(|(key, _)| *key);
        if ordered.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(crate::i18n::tr(
                "mosaic 帧序号重复",
                "duplicate Siemens mosaic frame order keys",
            )
            .to_owned());
        }
        Ok(Self {
            frames: ordered.into_iter().map(|(_, path)| path).collect(),
            layout: first.layout,
            tr_seconds: first.tr_seconds,
        })
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    pub fn dims(&self) -> Dims {
        self.layout.dims
    }

    /// Voxel-to-RAS transformation in millimeters.
    pub fn affine(&self) -> Affine {
        self.layout.affine
    }

    /// The nominal repetition time from the DICOM header, when available.
    pub fn tr_seconds(&self) -> Option<f64> {
        self.tr_seconds
    }

    /// Decode one zero-based volume into x-fastest voxel order. The pixel
    /// decoder applies the DICOM modality transform.
    pub fn frame(&self, index: usize) -> Result<Volume<f32>, String> {
        let path = self.frames.get(index).ok_or_else(|| {
            if crate::i18n::english() {
                format!("mosaic frame {index} out of range")
            } else {
                format!("mosaic 第 {index} 帧超出范围")
            }
        })?;
        let error = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        let obj = open_file(path).map_err(|e| error(&e))?;
        let pixels = obj.decode_pixel_data().map_err(|e| error(&e))?;
        let [columns, rows] = self.layout.slab;
        if pixels.number_of_frames() != 1
            || pixels.samples_per_pixel() != 1
            || pixels.photometric_interpretation() != &PhotometricInterpretation::Monochrome2
            || [pixels.columns(), pixels.rows()] != self.layout.slab
        {
            return Err(error(&crate::i18n::tr(
                "mosaic 像素排列不符合预期",
                "unexpected Siemens mosaic pixel layout",
            )));
        }
        let mosaic = pixels.to_vec_frame::<f32>(0).map_err(|e| error(&e))?;
        let slab_len = (columns as usize).checked_mul(rows as usize);
        if slab_len != Some(mosaic.len()) {
            return Err(error(&crate::i18n::tr(
                "像素数与 mosaic 排列不符",
                "pixel count does not match the Siemens mosaic layout",
            )));
        }
        let [width, height, depth] = self.dims().0.map(|d| d as usize);
        let tiles = self.layout.tiles as usize;
        let stride = columns as usize;
        let mut data = Vec::with_capacity(width * height * depth);
        for slice in 0..depth {
            let x = (slice % tiles) * width;
            let y = (slice / tiles) * height;
            for row in y..y + height {
                let start = row * stride + x;
                data.extend_from_slice(&mosaic[start..start + width]);
            }
        }
        Ok(Volume {
            dims: self.dims(),
            affine: self.affine(),
            data,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Layout {
    slab: [u32; 2],
    tiles: u32,
    dims: Dims,
    affine: Affine,
}

#[derive(Clone)]
struct Header {
    layout: Layout,
    uid: String,
    reference: Option<String>,
    image_type: String,
    echo: Option<String>,
    echo_ms: Option<f64>,
    tr_seconds: Option<f64>,
    temporal: Option<i32>,
    instance: Option<i32>,
}

impl Header {
    fn read(obj: &InMemDicomObject) -> Result<Self, &'static str> {
        let image_type = string(obj, tags::IMAGE_TYPE)
            .filter(|v| v.split('\\').any(|part| part.trim() == "MOSAIC"))
            .ok_or(crate::i18n::tr(
                "缺少 MOSAIC 图像类型",
                "missing MOSAIC Image Type",
            ))?;
        if integer(obj, tags::NUMBER_OF_FRAMES).unwrap_or(1) != 1
            || integer(obj, tags::SAMPLES_PER_PIXEL) != Some(1)
            || string(obj, tags::PHOTOMETRIC_INTERPRETATION).as_deref() != Some("MONOCHROME2")
        {
            return Err(crate::i18n::tr(
                "每个 DICOM 实例应是一个 MONOCHROME2 mosaic",
                "expected one MONOCHROME2 mosaic per DICOM instance",
            ));
        }
        let uid = string(obj, tags::SERIES_INSTANCE_UID).ok_or(crate::i18n::tr(
            "缺少序列 UID",
            "missing Series Instance UID",
        ))?;
        let csa = obj
            .private_element(0x0029, "SIEMENS CSA HEADER", 0x10)
            .map_err(|_| "missing Siemens CSA image header")?;
        let csa = csa
            .to_bytes()
            .map_err(|_| "invalid Siemens CSA image header")?;
        let (depth, slice_normal) = csa_layout(&csa)?;
        let private_count = obj
            .private_element(0x0019, "SIEMENS MR HEADER", 0x0a)
            .ok()
            .and_then(|value| value.to_int::<u32>().ok());
        if private_count.is_some_and(|count| count != depth) {
            return Err(crate::i18n::tr(
                "mosaic 切片数互相矛盾",
                "conflicting Siemens mosaic slice counts",
            ));
        }
        let slab = [tags::COLUMNS, tags::ROWS].map(|tag| {
            integer(obj, tag)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(0)
        });
        let tiles = (depth as f64).sqrt().ceil() as u32;
        if slab.into_iter().any(|n| n < tiles || n % tiles != 0) {
            return Err(crate::i18n::tr(
                "mosaic 尺寸与拼图网格不符",
                "Siemens mosaic dimensions do not fit its tile grid",
            ));
        }
        let [width, height] = slab.map(|n| n / tiles);
        let mut plane = Plane::read(obj, 0)?;
        let spacing = numbers::<1>(obj, tags::SPACING_BETWEEN_SLICES)
            .or_else(|| numbers(obj, tags::SLICE_THICKNESS))
            .map(|[v]| v.abs())
            .filter(|&v| v > 0.0)
            .ok_or(crate::i18n::tr(
                "缺少或无效的 mosaic 层间距",
                "missing or invalid Siemens mosaic slice spacing",
            ))?;
        let normal = plane.normal();
        let signed = dot(normal, slice_normal);
        if (norm(slice_normal) - 1.0).abs() > 1e-3 || (signed.abs() - 1.0).abs() > 1e-3 {
            return Err(crate::i18n::tr(
                "CSA 切片法向与图像方向不一致",
                "Siemens CSA slice normal disagrees with Image Orientation (Patient)",
            ));
        }
        // Siemens stores the mosaic's corner rather than the first tile's
        // corner. Shift by half the difference along the in-plane axes.
        let dx = (slab[0] - width) as f64 * plane.spacing[1] / 2.0;
        let dy = (slab[1] - height) as f64 * plane.spacing[0] / 2.0;
        for axis in 0..3 {
            plane.origin[axis] += dx * plane.row[axis] + dy * plane.col[axis];
        }
        let affine = plane.affine(normal.map(|v| v * signed.signum() * spacing));
        Ok(Self {
            layout: Layout {
                slab,
                tiles,
                dims: Dims([width, height, depth]),
                affine,
            },
            uid,
            reference: string(obj, tags::FRAME_OF_REFERENCE_UID),
            image_type,
            echo: string(obj, tags::ECHO_NUMBERS),
            echo_ms: numbers(obj, tags::ECHO_TIME).map(|[v]| v),
            tr_seconds: numbers(obj, tags::REPETITION_TIME)
                .map(|[v]| v / 1000.0)
                .filter(|&v| v > 0.0),
            temporal: integer(obj, tags::TEMPORAL_POSITION_IDENTIFIER),
            instance: integer(obj, tags::INSTANCE_NUMBER),
        })
    }

    fn matches(&self, other: &Self) -> bool {
        self.uid == other.uid
            && self.reference == other.reference
            && self.image_type == other.image_type
            && self.echo == other.echo
            && self.echo_ms == other.echo_ms
            && self.tr_seconds == other.tr_seconds
            && self.layout.slab == other.layout.slab
            && self.layout.dims == other.layout.dims
            && self
                .layout
                .affine
                .0
                .iter()
                .flatten()
                .zip(other.layout.affine.0.iter().flatten())
                .all(|(a, b)| (a - b).abs() < 1e-3)
    }
}

fn integer(obj: &InMemDicomObject, tag: Tag) -> Option<i32> {
    obj.element(tag).ok()?.to_int().ok()
}

/// Read only the CSA2 fields needed to unpack and orient a mosaic. DICOM-rs
/// resolves the private creator and reads the surrounding DICOM structure.
fn csa_layout(bytes: &[u8]) -> Result<(u32, Vec3), &'static str> {
    if !bytes.starts_with(b"SV10") {
        return Err(crate::i18n::tr(
            "mosaic 需要 CSA2 头",
            "Siemens mosaic requires a CSA2 image header",
        ));
    }
    parse_csa2(bytes).ok_or(crate::i18n::tr(
        "CSA2 的切片数或法向无效",
        "invalid CSA2 mosaic slice count or slice normal",
    ))
}

fn parse_csa2(bytes: &[u8]) -> Option<(u32, Vec3)> {
    let count = csa_u32(bytes, 8)?;
    if !(1..=128).contains(&count) {
        return None;
    }
    let mut rest = bytes.get(16..)?;
    let mut depth = None;
    let mut normal = None;
    for _ in 0..count {
        let name = rest.get(..64)?.split(|&v| v == 0).next()?;
        let items = csa_u32(rest, 76)?;
        if items > 128 {
            return None;
        }
        rest = rest.get(84..)?;
        let wanted = matches!(name, b"NumberOfImagesInMosaic" | b"SliceNormalVector");
        let mut values = Vec::new();
        for _ in 0..items {
            let len = csa_u32(rest, 4)? as usize;
            rest = rest.get(16..)?;
            let bytes = rest.get(..len)?;
            if wanted && len != 0 {
                let text = std::str::from_utf8(bytes.split(|&v| v == 0).next()?).ok()?;
                values.push(text.trim());
            }
            rest = rest.get(len.checked_add(3)? & !3..)?;
        }
        match name {
            b"NumberOfImagesInMosaic" => {
                let [value] = values.as_slice() else {
                    return None;
                };
                depth = value.parse::<u32>().ok().filter(|&n| n > 0);
            }
            b"SliceNormalVector" => {
                let [x, y, z] = values.as_slice() else {
                    return None;
                };
                normal = Some([x.parse().ok()?, y.parse().ok()?, z.parse().ok()?]);
            }
            _ => {}
        }
    }
    let normal: Vec3 = normal?;
    normal
        .iter()
        .all(|v| v.is_finite())
        .then_some((depth?, normal))
}

fn csa_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}
