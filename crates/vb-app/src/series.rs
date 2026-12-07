//! 4D series (BOLD fMRI) for the sample mode.
//!
//! A 4D NIfTI is converted once into a cache of packed bricks
//! (`<cache>/series/<key>/frames.*`, [`vb_store::frames`]: each frame in
//! the narrowest type that holds it, a 16-bit run about a third of its
//! old raw `f32` size), computing on the way the mean image, temporal
//! SNR, and DVARS (RMS of frame-to-frame change, % of the mean signal)
//! with its spikes. Frames and time courses are then read from it on
//! demand, so a run larger than memory is fine.
//!
//! Laminar sampling: given cortical layers on the series' grid (from a rim
//! segmentation drawn on it, e.g. on the mean EPI), [`laminar_profile`]
//! averages the signal of a set of frames per layer within a region and
//! reports it as % change from the run mean; [`layer_timeseries`] gives the
//! per-layer time courses for export.

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use vb_store::frames::{FrameStore, FrameWriter};

use vb_core::{Affine, Dims, Volume, Voxel};
use vb_layers::LayerField;

pub struct Series {
    pub source: PathBuf,
    pub dims: Dims,
    pub affine: Affine,
    pub frames: usize,
    /// Repetition time, s.
    pub tr: f64,
    pub mean: Volume<f32>,
    /// Temporal SNR: mean / standard deviation over time.
    pub tsnr: Volume<f32>,
    /// DVARS per frame (frame 0: 0): the RMS frame-to-frame change inside
    /// the brain ([`brain_mask`]), % of the brain's mean signal.
    pub dvars: Vec<f32>,
    /// Frames whose DVARS is an outlier (> median + 3 × 1.4826 MAD).
    pub spikes: Vec<usize>,
    data: FrameStore,
}

fn fnv(bytes: &[u8], mut h: u64) -> u64 {
    for &b in bytes {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    h
}

fn write_f32s(path: &Path, v: &[f32]) -> std::io::Result<()> {
    let mut w = BufWriter::new(File::create(path)?);
    for x in v {
        w.write_all(&x.to_le_bytes())?;
    }
    w.flush()
}

fn read_f32s(path: &Path) -> std::io::Result<Vec<f32>> {
    let mut b = Vec::new();
    File::open(path)?.read_to_end(&mut b)?;
    Ok(b.as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(f32::from_le_bytes)
        .collect())
}

/// Whether the run in `dir` was converted (into packed frames: a cache
/// of raw `f32` frames from before is converted again).
fn is_done(dir: &Path) -> bool {
    dir.join("done").exists() && dir.join("frames.json").exists()
}

/// Frames whose value is above median + 3 × 1.4826 × MAD (robust outliers).
/// The brain in a run's mean: voxels above a quarter of its 98th
/// percentile (air and the outside of the head fall below).
pub fn brain_mask(mean: &[f32]) -> Vec<bool> {
    let mut v: Vec<f32> = mean.iter().copied().filter(|x| x.is_finite() && *x > 0.0).collect();
    if v.is_empty() {
        return vec![false; mean.len()];
    }
    let k = ((v.len() as f64 * 0.98) as usize).min(v.len() - 1);
    let (_, &mut p98, _) = v.select_nth_unstable_by(k, f32::total_cmp);
    mean.iter().map(|&x| x.is_finite() && x > 0.25 * p98).collect()
}

/// DVARS of `n` frames read by `frame`, inside [`brain_mask`] of `mean`:
/// per frame the RMS change from the frame before, as % of the earlier
/// frame's mean in the brain (frame 0: 0).
pub fn brain_dvars(
    mean: &[f32],
    n: usize,
    mut frame: impl FnMut(usize) -> std::io::Result<Vec<f32>>,
) -> std::io::Result<Vec<f32>> {
    let mask = brain_mask(mean);
    let mut out = Vec::with_capacity(n);
    let mut prev: Vec<f32> = Vec::new();
    for f in 0..n {
        let cur = frame(f)?;
        out.push(if prev.is_empty() {
            0.0
        } else {
            let (mut d2, mut m, mut k) = (0f64, 0f64, 0usize);
            for ((a, b), &inside) in cur.iter().zip(&prev).zip(&mask) {
                if inside && a.is_finite() && b.is_finite() {
                    d2 += ((a - b) as f64).powi(2);
                    m += *b as f64;
                    k += 1;
                }
            }
            if k == 0 {
                0.0
            } else {
                let m = (m / k as f64).abs().max(1e-6);
                ((d2 / k as f64).sqrt() / m * 100.0) as f32
            }
        });
        prev = cur;
    }
    Ok(out)
}

pub fn robust_outliers(v: &[f32]) -> Vec<usize> {
    if v.len() < 4 {
        return Vec::new();
    }
    let mut s: Vec<f32> = v[1..].to_vec();
    s.sort_by(f32::total_cmp);
    let med = s[s.len() / 2];
    let mut dev: Vec<f32> = s.iter().map(|x| (x - med).abs()).collect();
    dev.sort_by(f32::total_cmp);
    let mad = dev[dev.len() / 2].max(1e-6);
    let cut = med + 3.0 * 1.4826 * mad;
    (1..v.len()).filter(|&i| v[i] > cut).collect()
}

impl Series {
    /// Frames for the baseline of a sample: not sampled, not a spike.
    pub fn baseline_frames(&self, sampled: &[bool]) -> Vec<usize> {
        (0..self.frames)
            .filter(|t| !sampled.get(*t).copied().unwrap_or(false) && !self.spikes.contains(t))
            .collect()
    }

    /// Whether `path` is a NIfTI with more than one frame.
    pub fn is_4d(path: &Path) -> bool {
        vb_core::nifti::read_header(path).is_ok_and(|h| h.frames > 1)
    }

    /// Open (converting the first time) with `progress` 0..1.
    pub fn open(
        path: &Path,
        cache_root: Option<&Path>,
        mut progress: impl FnMut(f64),
    ) -> Result<Series, String> {
        let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        let h = vb_core::nifti::read_header(path).map_err(|e| err(&e))?;
        let n = h.frames as usize;
        let meta = std::fs::metadata(path).map_err(|e| err(&e))?;
        let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as u64);
        let mut key = fnv(canon.to_string_lossy().as_bytes(), 0xcbf2_9ce4_8422_2325);
        key = fnv(&meta.len().to_le_bytes(), key);
        key = fnv(&mtime.to_le_bytes(), key);
        let root = cache_root
            .map(Path::to_path_buf)
            .unwrap_or_else(vb_store::default_cache_dir);
        let dir = root.join("series").join(format!("{key:016x}"));
        let tr = h.tr_seconds().unwrap_or(1.0);
        let done = dir.join("done");
        if !is_done(&dir) {
            std::fs::create_dir_all(&dir).map_err(|e| err(&e))?;
            let io = |e: vb_core::nifti::NiftiError| std::io::Error::other(e.to_string());
            let mut r = vb_core::nifti::SliceReader::open(path, 0)
                .map_err(io)
                .map_err(|e| err(&e))?;
            let nz = h.dims.0[2];
            Self::convert(&dir, n, h.dims, &mut progress, |_| {
                let mut frame = Vec::with_capacity(h.dims.len());
                while r.next_z() < nz {
                    frame.extend(r.read_slices(8).map_err(io)?);
                }
                r.next_frame();
                Ok(frame)
            })
            .map_err(|e| err(&e))?;
            // Every frame read: a compressed file checks itself (CRC32,
            // length) before the cache counts as done.
            r.finish().map_err(io).map_err(|e| err(&e))?;
            std::fs::write(&done, b"").map_err(|e| err(&e))?;
        }
        progress(1.0);
        Self::load(&dir, path, h.dims, h.affine, n, tr).map_err(|e| err(&e))
    }

    /// A Siemens mosaic run (one volume per DICOM file) as a series:
    /// decoded and converted once into the cache, like a 4D NIfTI.
    pub fn open_mosaic(
        series: &crate::dicom::Series,
        cache_root: Option<&Path>,
        mut progress: impl FnMut(f64),
    ) -> Result<Series, String> {
        let m = crate::dicom::mosaic::MosaicSeries::open(&series.files)?;
        let first = &series.files[0];
        let err = |e: &dyn std::fmt::Display| format!("{}: {e}", first.display());
        let mut key = 0xcbf2_9ce4_8422_2325u64;
        for f in &series.files {
            let canon = std::fs::canonicalize(f).unwrap_or_else(|_| f.clone());
            key = fnv(canon.to_string_lossy().as_bytes(), key);
            let len = std::fs::metadata(f).map_or(0, |m| m.len());
            key = fnv(&len.to_le_bytes(), key);
        }
        let root = cache_root
            .map(Path::to_path_buf)
            .unwrap_or_else(vb_store::default_cache_dir);
        let dir = root.join("series").join(format!("{key:016x}"));
        let (dims, affine, n) = (m.dims(), m.affine(), m.frame_count());
        let tr = m.tr_seconds().filter(|t| *t > 0.0).unwrap_or(1.0);
        let done = dir.join("done");
        if !is_done(&dir) {
            std::fs::create_dir_all(&dir).map_err(|e| err(&e))?;
            Self::convert(&dir, n, dims, &mut progress, |i| {
                m.frame(i).map(|v| v.data).map_err(std::io::Error::other)
            })
            .map_err(|e| err(&e))?;
            std::fs::write(&done, b"").map_err(|e| err(&e))?;
        }
        progress(1.0);
        Self::load(&dir, first, dims, affine, n, tr).map_err(|e| err(&e))
    }

    /// A run stored as one DICOM file per slice per volume (GE, Philips):
    /// each volume read as a stack, converted once into the cache.
    pub fn open_dicom_volumes(
        series: &crate::dicom::Series,
        cache_root: Option<&Path>,
        mut progress: impl FnMut(f64),
    ) -> Result<Series, String> {
        let vols = crate::dicom::split_volumes(series)?;
        let first = &series.files[0];
        let err = |e: &dyn std::fmt::Display| format!("{}: {e}", first.display());
        let mut key = 0xcbf2_9ce4_8422_2325u64;
        for f in &series.files {
            let canon = std::fs::canonicalize(f).unwrap_or_else(|_| f.clone());
            key = fnv(canon.to_string_lossy().as_bytes(), key);
            let len = std::fs::metadata(f).map_or(0, |m| m.len());
            key = fnv(&len.to_le_bytes(), key);
        }
        let root = cache_root
            .map(Path::to_path_buf)
            .unwrap_or_else(vb_store::default_cache_dir);
        let dir = root.join("series").join(format!("{key:016x}"));
        let head = crate::dicom::read(&vols[0], |_| {})?;
        let (dims, affine, n) = (head.dims, head.affine, vols.len());
        let tr = series.tr_ms.map(|t| t as f64 / 1e3).filter(|t| *t > 0.0).unwrap_or(1.0);
        if !is_done(&dir) {
            std::fs::create_dir_all(&dir).map_err(|e| err(&e))?;
            let mut head = Some(head);
            Self::convert(&dir, n, dims, &mut progress, |i| {
                let v = match head.take() {
                    Some(v) if i == 0 => v,
                    _ => crate::dicom::read(&vols[i], |_| {}).map_err(std::io::Error::other)?,
                };
                if v.dims != dims {
                    return Err(std::io::Error::other("volumes of different sizes"));
                }
                Ok(v.data)
            })
            .map_err(|e| err(&e))?;
            std::fs::write(dir.join("done"), b"").map_err(|e| err(&e))?;
        }
        progress(1.0);
        Self::load(&dir, first, dims, affine, n, tr).map_err(|e| err(&e))
    }

    /// A 4D run in another format (MGH, NRRD, AFNI, MRtrix…), converted
    /// once into the cache.
    pub fn open_volumes(
        path: &Path,
        cache_root: Option<&Path>,
        mut progress: impl FnMut(f64),
    ) -> Result<Series, String> {
        let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        let n = crate::volumes::frames(path).unwrap_or(1);
        let first = crate::volumes::read_frame(path, 0)?;
        let meta = std::fs::metadata(path).map_err(|e| err(&e))?;
        let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as u64);
        let mut key = fnv(canon.to_string_lossy().as_bytes(), 0xcbf2_9ce4_8422_2325);
        key = fnv(&meta.len().to_le_bytes(), key);
        key = fnv(&mtime.to_le_bytes(), key);
        let root = cache_root
            .map(Path::to_path_buf)
            .unwrap_or_else(vb_store::default_cache_dir);
        let dir = root.join("series").join(format!("{key:016x}"));
        let done = dir.join("done");
        if !is_done(&dir) {
            std::fs::create_dir_all(&dir).map_err(|e| err(&e))?;
            let first_data = first.data.clone();
            Self::convert(&dir, n, first.dims, &mut progress, |i| {
                if i == 0 {
                    Ok(first_data.clone())
                } else {
                    crate::volumes::read_frame(path, i)
                        .map(|v| v.data)
                        .map_err(std::io::Error::other)
                }
            })
            .map_err(|e| err(&e))?;
            std::fs::write(&done, b"").map_err(|e| err(&e))?;
        }
        progress(1.0);
        Self::load(&dir, path, first.dims, first.affine, n, 1.0).map_err(|e| err(&e))
    }

    fn load(
        dir: &Path,
        source: &Path,
        dims: vb_core::Dims,
        affine: Affine,
        n: usize,
        tr: f64,
    ) -> std::io::Result<Series> {
        let vol = |name: &str| -> std::io::Result<Volume<f32>> {
            Ok(Volume {
                dims,
                affine,
                data: read_f32s(&dir.join(name))?,
            })
        };
        let mean = vol("mean.f32")?;
        let data = FrameStore::open(dir)?.ok_or_else(|| std::io::Error::other("no frames in the cache"))?;
        // In the brain only (a whole-FOV DVARS was mostly air: ~3.6× the
        // usual number, and it moved with the field of view). Computed
        // once from the cached frames; older caches get it here too.
        let file = dir.join("dvars-brain.f32");
        let dvars = match read_f32s(&file) {
            Ok(v) if v.len() == n => v,
            _ => {
                let v = brain_dvars(&mean.data, n, |f| data.frame(f))?;
                write_f32s(&file, &v)?;
                v
            }
        };
        let spikes = robust_outliers(&dvars);
        Ok(Series {
            source: source.to_path_buf(),
            dims,
            affine,
            frames: n,
            tr,
            mean,
            tsnr: vol("tsnr.f32")?,
            dvars,
            spikes,
            data,
        })
    }

    /// Write the frames, mean, tSNR and DVARS of `n` frames of `len`
    /// voxels, one frame at a time from `next`.
    fn convert(
        dir: &Path,
        n: usize,
        dims: Dims,
        progress: &mut impl FnMut(f64),
        mut next: impl FnMut(usize) -> std::io::Result<Vec<f32>>,
    ) -> std::io::Result<()> {
        let len = dims.len();
        // A cache of raw f32 frames from before: its space back.
        let _ = std::fs::remove_file(dir.join("frames.f32"));
        let _ = std::fs::remove_file(dir.join("frames.json"));
        let mut out = FrameWriter::create(dir, dims)?;
        let mut sum = vec![0f64; len];
        let mut sq = vec![0f64; len];
        for f in 0..n {
            let frame = next(f)?;
            if frame.len() != len {
                return Err(std::io::Error::other("frame size differs"));
            }
            for (i, &x) in frame.iter().enumerate() {
                sum[i] += x as f64;
                sq[i] += (x as f64) * (x as f64);
            }
            out.push(&frame)?;
            progress((f + 1) as f64 / n as f64 * 0.99);
        }
        let nf = n as f64;
        let mean: Vec<f32> = sum.iter().map(|s| (s / nf) as f32).collect();
        let tsnr: Vec<f32> = sum
            .iter()
            .zip(&sq)
            .map(|(s, q)| {
                let m = s / nf;
                let var = (q / nf - m * m).max(0.0);
                if var > 0.0 {
                    (m / var.sqrt()) as f32
                } else {
                    0.0
                }
            })
            .collect();
        write_f32s(&dir.join("mean.f32"), &mean)?;
        write_f32s(&dir.join("tsnr.f32"), &tsnr)?;
        // Last: the frames count as there once this is.
        out.finish()
    }

    /// Frame `i` as a volume.
    pub fn frame(&self, i: usize) -> std::io::Result<Volume<f32>> {
        Ok(Volume {
            dims: self.dims,
            affine: self.affine,
            data: self.data.frame(i)?,
        })
    }

    /// The signal of voxel `v` over time.
    pub fn time_course(&self, v: Voxel) -> std::io::Result<Vec<f32>> {
        Ok(self.data.time_courses(&[v])?.pop().unwrap_or_default())
    }

    /// The signals of `voxels` over time, `[voxel][frame]`: each frame's
    /// bricks read once for all of them.
    pub fn time_courses(&self, voxels: &[Voxel]) -> std::io::Result<Vec<Vec<f32>>> {
        self.data.time_courses(voxels)
    }

    /// Mean of the given frames (empty: the run mean).
    pub fn mean_of(&self, frames: &[usize]) -> std::io::Result<Volume<f32>> {
        if frames.is_empty() {
            return Ok(self.mean.clone());
        }
        let mut acc = vec![0f64; self.dims.len()];
        for &i in frames {
            for (a, x) in acc.iter_mut().zip(self.frame(i)?.data) {
                *a += x as f64;
            }
        }
        Ok(Volume {
            dims: self.dims,
            affine: self.affine,
            data: acc
                .iter()
                .map(|a| (a / frames.len() as f64) as f32)
                .collect(),
        })
    }
}

/// One cortical layer's average.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerValue {
    pub layer: u16,
    pub voxels: usize,
    /// % change of the sampled frames from the baseline frames.
    pub psc: f64,
}

/// GM voxels of `field` within `radius_mm` of `center` (world), by layer
/// (index 0 = layer 1).
pub fn region_by_layer(
    field: &LayerField,
    affine: &Affine,
    center: [f64; 3],
    radius_mm: f64,
) -> Vec<Vec<Voxel>> {
    let n = field.params().layers as usize;
    let mut out = vec![Vec::new(); n];
    let Some(inv) = affine.inverse() else {
        return out;
    };
    let c = inv.apply(center);
    let sp = affine.spacing();
    let r = [0, 1, 2].map(|a| (radius_mm / sp[a]).ceil() as i64);
    let d = field.dims().0;
    for z in (c[2].round() as i64 - r[2]).max(0)..=(c[2].round() as i64 + r[2]).min(d[2] as i64 - 1)
    {
        for y in
            (c[1].round() as i64 - r[1]).max(0)..=(c[1].round() as i64 + r[1]).min(d[1] as i64 - 1)
        {
            for x in (c[0].round() as i64 - r[0]).max(0)
                ..=(c[0].round() as i64 + r[0]).min(d[0] as i64 - 1)
            {
                let w = affine.apply([x as f64, y as f64, z as f64]);
                if (0..3).map(|a| (w[a] - center[a]).powi(2)).sum::<f64>() > radius_mm * radius_mm {
                    continue;
                }
                let v = [x as u32, y as u32, z as u32];
                let l = field.layer(v);
                if l > 0 && (l as usize) <= n {
                    out[l as usize - 1].push(v);
                }
            }
        }
    }
    out
}

/// Per-layer % signal change of `sample` (mean of the sampled frames)
/// from `baseline` (mean of the other frames, spikes left out), over the
/// region's voxels.
pub fn laminar_profile(
    sample: &Volume<f32>,
    baseline: &Volume<f32>,
    region: &[Vec<Voxel>],
) -> Vec<LayerValue> {
    region
        .iter()
        .enumerate()
        .map(|(k, vs)| {
            let (mut s, mut m) = (0f64, 0f64);
            for &v in vs {
                s += sample.get(v) as f64;
                m += baseline.get(v) as f64;
            }
            LayerValue {
                layer: k as u16 + 1,
                voxels: vs.len(),
                psc: if m.abs() > 1e-9 {
                    (s - m) / m * 100.0
                } else {
                    0.0
                },
            }
        })
        .collect()
}

/// Mean signal per layer for every frame: `[frame][layer]`.
pub fn layer_timeseries(series: &Series, region: &[Vec<Voxel>]) -> std::io::Result<Vec<Vec<f64>>> {
    (0..series.frames)
        .map(|t| {
            let f = series.frame(t)?;
            Ok(region
                .iter()
                .map(|vs| {
                    if vs.is_empty() {
                        f64::NAN
                    } else {
                        vs.iter().map(|&v| f.get(v) as f64).sum::<f64>() / vs.len() as f64
                    }
                })
                .collect())
        })
        .collect()
}

/// TSV: frame, time (s), in-sample flag, then one column per layer.
pub fn timeseries_tsv(series: &Series, table: &[Vec<f64>], sample: &[bool]) -> String {
    let layers = table.first().map_or(0, Vec::len);
    let mut s = String::from("frame\tonset\tsampled");
    for k in 1..=layers {
        s.push_str(&format!("\tlayer_{k}"));
    }
    s.push('\n');
    for (t, row) in table.iter().enumerate() {
        s.push_str(&format!(
            "{t}\t{:.3}\t{}",
            t as f64 * series.tr,
            sample.get(t).copied().unwrap_or(false) as u8
        ));
        for v in row {
            s.push_str(&format!("\t{v:.4}"));
        }
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use vb_core::synthetic::mp2rage_phantom;

    /// A run of the phantom whose deep layers rise by 1 % and superficial
    /// ones by 3 % in "task" frames, with a spike at frame 7.
    fn synthetic_run(dir: &Path) -> (PathBuf, Volume<u16>, Vec<bool>) {
        let (img, lab) = mp2rage_phantom();
        let mut field = LayerField::new(img.dims, img.affine, vb_layers::LayerParams::default());
        field.compute_all(&vb_seg::LabelVolume::from_dense(&lab));
        let task: Vec<bool> = (0..12).map(|t| (t / 3) % 2 == 1).collect();
        let frames: Vec<Volume<f32>> = (0..12)
            .map(|t| {
                let mut f = img.clone();
                for (i, x) in f.data.iter_mut().enumerate() {
                    let [nx, ny, _] = img.dims.0;
                    let v = [
                        (i % nx as usize) as u32,
                        ((i / nx as usize) % ny as usize) as u32,
                        (i / (nx as usize * ny as usize)) as u32,
                    ];
                    let l = field.layer(v);
                    if task[t] && l > 0 {
                        *x *= 1.0 + 0.01 * (1.0 + 2.0 * (l as f32 - 1.0) / 5.0);
                    }
                    if t == 7 {
                        *x *= 1.3;
                    }
                    // Thermal noise (~1 %), deterministic.
                    let h = (i as u64 * 2_654_435_761 + t as u64 * 40_503)
                        .wrapping_mul(0x9E37_79B9_7F4A_7C15);
                    *x *= 1.0 + 0.01 * (((h >> 40) as f32 / (1u64 << 24) as f32) - 0.5);
                }
                f
            })
            .collect();
        let p = dir.join("sub-01_task-x_bold.nii.gz");
        vb_core::nifti::write_series(&p, &frames, 2.5).unwrap();
        (p, lab, task)
    }

    #[test]
    fn converts_once_reads_frames_courses_and_finds_the_spike() {
        let dir = std::env::temp_dir().join(format!("vb-series-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (p, _, task) = synthetic_run(&dir);
        assert!(Series::is_4d(&p));
        let cache = dir.join("cache");
        let mut last = 0.0;
        let s = Series::open(&p, Some(&cache), |f| last = f).unwrap();
        assert_eq!((s.frames, last), (12, 1.0));
        assert!((s.tr - 2.5).abs() < 1e-6);
        // The jumps into and out of frame 7 are flagged and are the largest.
        assert!(
            s.spikes.contains(&7) && s.spikes.contains(&8),
            "{:?}",
            s.spikes
        );
        let top = (0..12)
            .max_by(|&a, &b| s.dvars[a].total_cmp(&s.dvars[b]))
            .unwrap();
        assert!(top == 7 || top == 8);
        // Frames and time courses agree; the mean is their mean.
        let v = [48, 48, 40];
        let tc = s.time_course(v).unwrap();
        let f3 = s.frame(3).unwrap();
        assert_eq!(tc[3], f3.get(v));
        let m: f32 = tc.iter().sum::<f32>() / 12.0;
        assert!((m - s.mean.get(v)).abs() < 1e-3 * m.abs().max(1.0));
        // Second open uses the cache (no progress below 1).
        let mut calls = 0;
        let s2 = Series::open(&p, Some(&cache), |_| calls += 1).unwrap();
        assert_eq!((calls, s2.frames), (1, 12));
        // Sampling the task frames shows the laminar gradient.
        let (img, lab) = mp2rage_phantom();
        let mut field = LayerField::new(img.dims, img.affine, vb_layers::LayerParams::default());
        field.compute_all(&vb_seg::LabelVolume::from_dense(&lab));
        let sampled: Vec<usize> = (0..12).filter(|&t| task[t]).collect();
        let sample = s.mean_of(&sampled).unwrap();
        let baseline = s.mean_of(&s.baseline_frames(&task)).unwrap();
        let center = img.affine.apply([48.0, 48.0, 40.0]);
        let region = region_by_layer(&field, &img.affine, center, 30.0);
        let prof = laminar_profile(&sample, &baseline, &region);
        assert_eq!(prof.len(), 6);
        assert!(prof.iter().all(|p| p.voxels > 0));
        // Superficial (CSF side) change more than deep, monotonically.
        assert!(prof.windows(2).all(|w| w[1].psc > w[0].psc), "{prof:?}");
        // About the simulated 1 % (deep) to 3 % (superficial).
        assert!(
            (prof[0].psc - 1.0).abs() < 0.3 && (prof[5].psc - 3.0).abs() < 0.3,
            "{prof:?}"
        );
        let table = layer_timeseries(&s, &region).unwrap();
        let tsv = timeseries_tsv(&s, &table, &task);
        assert_eq!(tsv.lines().count(), 13);
        assert!(tsv.starts_with("frame\tonset\tsampled\tlayer_1"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn robust_outliers_ignore_ordinary_noise() {
        let v: Vec<f32> = (0..50).map(|i| 1.0 + 0.05 * ((i * 7) % 5) as f32).collect();
        assert!(robust_outliers(&v).is_empty());
        let mut w = v.clone();
        w[20] = 5.0;
        assert_eq!(robust_outliers(&w), vec![20]);
    }

    #[test]
    fn dvars_is_read_in_the_brain_not_the_air() {
        // 10 voxels of brain at 1000, 90 of air at 1; frame 1 changes
        // the brain by 10 and the air by 1 (noise ×100 % of air).
        let mean: Vec<f32> = (0..100).map(|i| if i < 10 { 1000.0 } else { 1.0 }).collect();
        let frames = [mean.clone(), (0..100).map(|i| if i < 10 { 1010.0 } else { 2.0 }).collect::<Vec<f32>>()];
        let d = brain_dvars(&mean, 2, |f| Ok(frames[f].clone())).unwrap();
        assert_eq!(d[0], 0.0);
        // RMS 10 over a mean of 1000: 1 %.
        assert!((d[1] - 1.0).abs() < 1e-4, "{d:?}");
    }
}
