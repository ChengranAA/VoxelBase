//! Varied real data from one real BIDS folder, nothing downloaded: the
//! same anatomy flipped, permuted, tilted, thick-sliced and cut to a slab,
//! integer-typed, in several sessions, with two runs whose fields of view
//! differ, long BIDS names, and derivatives (a statistic map on the run's
//! grid, the rim segmentation).
//!
//! `cargo run --release -p vb-core --example real_variants -- target/real-bids target/real-variants`
//!
//! The variants come from `sub-01_ses-1_T1w` at half resolution (to stay
//! small) and the first frames of its resting run, so every anatomical
//! variant shows the same head at the same place in the world: a reader
//! that gets an orientation wrong puts it somewhere else.

// Matrix rows and columns by index read clearer than iterators here.
#![allow(clippy::needless_range_loop)]

use std::path::{Path, PathBuf};

use vb_core::{Affine, Dims, Volume, nifti};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn main() -> Res<()> {
    let mut args = std::env::args().skip(1);
    let src = PathBuf::from(args.next().unwrap_or_else(|| "target/real-bids".into()));
    let out = PathBuf::from(args.next().unwrap_or_else(|| "target/real-variants".into()));
    let t1_path = src.join("sub-01/ses-1/anat/sub-01_ses-1_T1w.nii.gz");
    let bold_path = src.join("sub-01/ses-1/func/sub-01_ses-1_task-rest_acq-prefrontal_bold.nii.gz");
    let rim_path =
        src.join("derivatives/autorim/sub-01/ses-1/anat/sub-01_ses-1_desc-rim_dseg.nii.gz");
    std::fs::create_dir_all(&out)?;
    std::fs::write(
        out.join("dataset_description.json"),
        "{\"Name\": \"VoxelBase real variants\", \"BIDSVersion\": \"1.9.0\"}\n",
    )?;

    let t1 = nifti::read_volume(&t1_path)?;
    let half = halve(&t1);
    let put = |rel: &str, v: &Volume<f32>| -> Res<()> {
        let p = out.join(rel);
        std::fs::create_dir_all(p.parent().unwrap())?;
        nifti::write_volume(&p, v)?;
        println!("{rel}  {:?}", v.dims.0);
        Ok(())
    };

    // sub-01: the source session as it is (full size), a second session
    // stored the other way round (LPS) with two runs.
    link(
        &t1_path,
        &out.join("sub-01/ses-1/anat/sub-01_ses-1_T1w.nii.gz"),
    )?;
    put(
        "sub-01/ses-2/anat/sub-01_ses-2_acq-lps_T1w.nii.gz",
        &flip(&half, [true, true, false]),
    )?;

    // sub-02: tilted 14° about x around the head's centre; thick slices
    // (4× in z) stored as int16.
    put(
        "sub-02/ses-1/anat/sub-02_ses-1_acq-oblique_T1w.nii.gz",
        &tilt(&half, 14.0),
    )?;
    let thick = thicken(&half, 4);
    let p = out.join("sub-02/ses-1/anat/sub-02_ses-1_acq-thick_T1w.nii.gz");
    std::fs::create_dir_all(p.parent().unwrap())?;
    nifti::write_volume(&p, &to_i16(&thick))?;
    println!("sub-02 thick int16  {:?}", thick.dims.0);

    // sub-03: axes in another order (PIR-like) and a 24-slice slab.
    put(
        "sub-03/ses-1/anat/sub-03_ses-1_acq-pir_T1w.nii.gz",
        &permute(&half, [1, 2, 0]),
    )?;
    put(
        "sub-03/ses-1/anat/sub-03_ses-1_acq-slab_T1w.nii.gz",
        &slab(&half, 24),
    )?;

    // Runs: the first 24 frames; ses-2 has two runs 18 mm apart, so
    // COVERAGE has something to say.
    let header = nifti::read_header(&bold_path)?;
    let frames: Vec<Volume<f32>> = (0..header.frames.min(24))
        .map(|f| nifti::read_frame(&bold_path, f).map(|(_, v)| v))
        .collect::<Result<_, _>>()?;
    let tr = header.pixdim[3].max(0.1);
    let series = |rel: &str, shift: f64| -> Res<()> {
        let p = out.join(rel);
        std::fs::create_dir_all(p.parent().unwrap())?;
        let moved: Vec<Volume<f32>> = frames
            .iter()
            .map(|v| {
                let mut v = v.clone();
                v.affine.0[2][3] += shift;
                v
            })
            .collect();
        nifti::write_series(&p, &moved, tr)?;
        println!("{rel}  {:?} × {}", frames[0].dims.0, moved.len());
        Ok(())
    };
    series(
        "sub-01/ses-1/func/sub-01_ses-1_task-rest_acq-prefrontal_bold.nii.gz",
        0.0,
    )?;
    series(
        "sub-01/ses-2/func/sub-01_ses-2_task-rest_acq-prefrontal_run-1_bold.nii.gz",
        0.0,
    )?;
    series(
        "sub-01/ses-2/func/sub-01_ses-2_task-rest_acq-prefrontal_run-2_bold.nii.gz",
        18.0,
    )?;

    // Derivatives: a z map on the run's grid with a long contrast name,
    // and the rim segmentation beside the full-size T1w.
    put(
        "derivatives/glm/sub-01/ses-1/func/sub-01_ses-1_task-rest_acq-prefrontal_space-bold_desc-anteriorVersusPosteriorPrefrontalSignalAfterHighPassFiltering_zstat1.nii.gz",
        &zmap(&frames),
    )?;
    if rim_path.exists() {
        link(
            &rim_path,
            &out.join("derivatives/autorim/sub-01/ses-1/anat/sub-01_ses-1_desc-rim_dseg.nii.gz"),
        )?;
    }
    println!("wrote {}", out.display());
    Ok(())
}

/// A hard link where the file system allows it, else a copy.
fn link(from: &Path, to: &Path) -> Res<()> {
    std::fs::create_dir_all(to.parent().unwrap())?;
    let _ = std::fs::remove_file(to);
    // A symlink in the source would point outside the folder (and break
    // inside the lint container): link its target.
    let from = &std::fs::canonicalize(from)?;
    if std::fs::hard_link(from, to).is_err() {
        std::fs::copy(from, to)?;
    }
    Ok(())
}

fn column(a: &Affine, k: usize) -> [f64; 3] {
    [a.0[0][k], a.0[1][k], a.0[2][k]]
}

/// Half resolution (2×2×2 means): voxel (i) covers source 2i, 2i+1, so its
/// centre sits half a source voxel past source voxel 2i.
fn halve(v: &Volume<f32>) -> Volume<f32> {
    let [nx, ny, nz] = v.dims.0.map(|n| n / 2);
    let dims = Dims([nx, ny, nz]);
    let mut affine = v.affine;
    for k in 0..3 {
        let c = column(&v.affine, k);
        for r in 0..3 {
            affine.0[r][3] += 0.5 * c[r];
            affine.0[r][k] = 2.0 * c[r];
        }
    }
    let mut out = Volume::filled(dims, affine, 0.0f32);
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let mut s = 0.0;
                for d in 0..8u32 {
                    s += v.get([2 * x + (d & 1), 2 * y + (d >> 1 & 1), 2 * z + (d >> 2)]);
                }
                out.set([x, y, z], s / 8.0);
            }
        }
    }
    out
}

/// Reverse the stored order along some axes; the world stays put.
fn flip(v: &Volume<f32>, axes: [bool; 3]) -> Volume<f32> {
    let n = v.dims.0;
    let mut affine = v.affine;
    for k in 0..3 {
        if axes[k] {
            let c = column(&v.affine, k);
            for r in 0..3 {
                affine.0[r][3] += (n[k] - 1) as f64 * c[r];
                affine.0[r][k] = -c[r];
            }
        }
    }
    let mut out = Volume::filled(v.dims, affine, 0.0f32);
    for z in 0..n[2] {
        for y in 0..n[1] {
            for x in 0..n[0] {
                let src = [x, y, z];
                let dst: [u32; 3] =
                    std::array::from_fn(|k| if axes[k] { n[k] - 1 - src[k] } else { src[k] });
                out.set(dst, v.get(src));
            }
        }
    }
    out
}

/// Store axis `order[k]` of the source as axis `k`.
fn permute(v: &Volume<f32>, order: [usize; 3]) -> Volume<f32> {
    let n = v.dims.0;
    let dims = Dims(order.map(|k| n[k]));
    let mut affine = v.affine;
    for k in 0..3 {
        let c = column(&v.affine, order[k]);
        for r in 0..3 {
            affine.0[r][k] = c[r];
        }
    }
    let mut out = Volume::filled(dims, affine, 0.0f32);
    for z in 0..dims.0[2] {
        for y in 0..dims.0[1] {
            for x in 0..dims.0[0] {
                let dst = [x, y, z];
                let mut src = [0u32; 3];
                for k in 0..3 {
                    src[order[k]] = dst[k];
                }
                out.set(dst, v.get(src));
            }
        }
    }
    out
}

/// The same voxels, the grid turned `deg` about the world x axis through
/// the volume's centre: the head is stored tilted (an oblique scan).
fn tilt(v: &Volume<f32>, deg: f64) -> Volume<f32> {
    let n = v.dims.0;
    let centre = v.affine.apply(n.map(|d| (d as f64 - 1.0) / 2.0));
    let (s, c) = deg.to_radians().sin_cos();
    let mut r = Affine::IDENTITY;
    r.0[1][1] = c;
    r.0[1][2] = -s;
    r.0[2][1] = s;
    r.0[2][2] = c;
    for i in 0..3 {
        let rc: f64 = (0..3).map(|j| r.0[i][j] * centre[j]).sum();
        r.0[i][3] = centre[i] - rc;
    }
    let mut out = v.clone();
    out.affine = r.compose(v.affine);
    out
}

/// Every `k`-th slice's mean of `k` (thick slices along z).
fn thicken(v: &Volume<f32>, k: u32) -> Volume<f32> {
    let [nx, ny, nz] = v.dims.0;
    let dims = Dims([nx, ny, nz / k]);
    let mut affine = v.affine;
    let cz = column(&v.affine, 2);
    for r in 0..3 {
        affine.0[r][3] += (k as f64 - 1.0) / 2.0 * cz[r];
        affine.0[r][2] = k as f64 * cz[r];
    }
    let mut out = Volume::filled(dims, affine, 0.0f32);
    for z in 0..dims.0[2] {
        for y in 0..ny {
            for x in 0..nx {
                let s: f32 = (0..k).map(|d| v.get([x, y, z * k + d])).sum();
                out.set([x, y, z], s / k as f32);
            }
        }
    }
    out
}

/// `n` slices from the middle in z.
fn slab(v: &Volume<f32>, n: u32) -> Volume<f32> {
    let [nx, ny, nz] = v.dims.0;
    let z0 = nz.saturating_sub(n) / 2;
    let n = n.min(nz);
    let mut affine = v.affine;
    let cz = column(&v.affine, 2);
    for r in 0..3 {
        affine.0[r][3] += z0 as f64 * cz[r];
    }
    let mut out = Volume::filled(Dims([nx, ny, n]), affine, 0.0f32);
    for z in 0..n {
        for y in 0..ny {
            for x in 0..nx {
                out.set([x, y, z], v.get([x, y, z0 + z]));
            }
        }
    }
    out
}

fn to_i16(v: &Volume<f32>) -> Volume<i16> {
    let (_, hi) = v.range();
    let k = if hi > 32000.0 { 32000.0 / hi } else { 1.0 };
    Volume {
        dims: v.dims,
        affine: v.affine,
        data: v.data.iter().map(|x| (x * k).round() as i16).collect(),
    }
}

/// A z map from the run: the first half against the second, per voxel.
fn zmap(frames: &[Volume<f32>]) -> Volume<f32> {
    let n = frames.len();
    let h = n / 2;
    let mut out = Volume::filled(frames[0].dims, frames[0].affine, 0.0f32);
    for i in 0..out.data.len() {
        let a: Vec<f32> = frames[..h].iter().map(|f| f.data[i]).collect();
        let b: Vec<f32> = frames[h..].iter().map(|f| f.data[i]).collect();
        let mean = |x: &[f32]| x.iter().sum::<f32>() / x.len() as f32;
        let var =
            |x: &[f32], m: f32| x.iter().map(|v| (v - m).powi(2)).sum::<f32>() / x.len() as f32;
        let (ma, mb) = (mean(&a), mean(&b));
        let se = ((var(&a, ma) + var(&b, mb)) / h.max(1) as f32).sqrt();
        out.data[i] = if se > 1e-6 && (ma + mb) > 1.0 {
            (ma - mb) / se
        } else {
            0.0
        };
    }
    out
}
