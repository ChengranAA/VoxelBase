//! InstaCorr (board InstaCorr, HANDOFF §7.31): the correlation of every
//! voxel's time course with a seed's, after optional cleaning. UI-free.
//!
//! Cleaning is a projection `P` of every time course: the mean always
//! comes out; the global signal, six motion parameters and the frequencies
//! outside 0.01–0.1 Hz can come out too. `r = yᵀPs / (‖Py‖ ‖Ps‖)`, so the
//! seed side needs only `s' = Ps`, and `‖Py‖` (which does not depend on the
//! seed) is computed once per cleaning in [`prepare`]. A new seed is then a
//! single pass over the frames.

use rayon::prelude::*;
use vb_core::{Volume, Voxel};

use crate::series::Series;

/// What comes out of every time course besides its mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Clean {
    pub global: bool,
    pub bandpass: bool,
    pub motion: bool,
}

impl Clean {
    /// The words saved per folder.
    pub fn words(self) -> Vec<&'static str> {
        let mut w = Vec::new();
        if self.global {
            w.push("gs");
        }
        if self.bandpass {
            w.push("band");
        }
        if self.motion {
            w.push("motion");
        }
        w
    }
}

/// The band kept by `bandpass`, Hz.
pub const BAND: (f64, f64) = (0.01, 0.1);

/// Orthonormal columns (each of length `n`).
#[derive(Debug, Clone)]
enum Basis {
    /// `P = I − QQᵀ`.
    Remove(Vec<Vec<f64>>),
    /// `P = ZZᵀ`.
    Keep(Vec<Vec<f64>>),
}

impl Basis {
    fn cols(&self) -> &[Vec<f64>] {
        match self {
            Basis::Remove(c) | Basis::Keep(c) => c,
        }
    }

    /// `P s`.
    fn project(&self, s: &[f64]) -> Vec<f64> {
        let dot = |c: &Vec<f64>| c.iter().zip(s).map(|(a, b)| a * b).sum::<f64>();
        match self {
            Basis::Remove(q) => {
                let mut out = s.to_vec();
                for c in q {
                    let d = dot(c);
                    for (o, x) in out.iter_mut().zip(c) {
                        *o -= d * x;
                    }
                }
                out
            }
            Basis::Keep(z) => {
                let mut out = vec![0.0; s.len()];
                for c in z {
                    let d = dot(c);
                    for (o, x) in out.iter_mut().zip(c) {
                        *o += d * x;
                    }
                }
                out
            }
        }
    }
}

/// A run made ready for seeds under one cleaning.
pub struct Prepared {
    pub clean: Clean,
    basis: Basis,
    /// `‖Py‖` per voxel.
    norms: Vec<f32>,
}

/// Orthonormal DCT-II vector `k` of length `n`.
fn dct(n: usize, k: usize) -> Vec<f64> {
    let a = if k == 0 {
        (1.0 / n as f64).sqrt()
    } else {
        (2.0 / n as f64).sqrt()
    };
    (0..n)
        .map(|t| a * (std::f64::consts::PI * k as f64 * (2 * t + 1) as f64 / (2 * n) as f64).cos())
        .collect()
}

/// Add `v` to the orthonormal set `set` if it is not (nearly) inside it.
fn gram_schmidt(set: &mut Vec<Vec<f64>>, mut v: Vec<f64>) -> bool {
    let n0 = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    if n0 < 1e-12 {
        return false;
    }
    for _ in 0..2 {
        for c in set.iter() {
            let d: f64 = c.iter().zip(&v).map(|(a, b)| a * b).sum();
            for (x, y) in v.iter_mut().zip(c) {
                *x -= d * y;
            }
        }
    }
    let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    if n < 1e-6 * n0.max(1.0) {
        return false;
    }
    v.iter_mut().for_each(|x| *x /= n);
    set.push(v);
    true
}

/// The cleaning's basis for `n` frames of repetition time `tr`.
fn basis(n: usize, tr: f64, clean: Clean, global: Option<&[f64]>, motion: &[Vec<f64>]) -> Basis {
    let mut q: Vec<Vec<f64>> = Vec::new();
    gram_schmidt(&mut q, vec![1.0; n]);
    if clean.bandpass {
        for k in 1..n {
            let f = k as f64 / (2.0 * n as f64 * tr);
            if f < BAND.0 || f > BAND.1 {
                gram_schmidt(&mut q, dct(n, k));
            }
        }
    }
    if let Some(g) = global.filter(|_| clean.global) {
        gram_schmidt(&mut q, g.to_vec());
    }
    if clean.motion {
        for m in motion {
            gram_schmidt(&mut q, m.clone());
        }
    }
    if q.len() * 2 <= n {
        return Basis::Remove(q);
    }
    // Most of the space comes out: keep its complement instead.
    let removed = q.len();
    let mut all = q;
    for k in 0..n {
        gram_schmidt(&mut all, dct(n, k));
    }
    Basis::Keep(all.split_off(removed))
}

/// Brain voxels for the global signal: the run mean above a fifth of its
/// 98th percentile.
fn brain_mask(series: &Series) -> Vec<bool> {
    let mut v: Vec<f32> = series
        .mean
        .data
        .iter()
        .copied()
        .filter(|x| x.is_finite() && *x > 0.0)
        .collect();
    if v.is_empty() {
        return vec![false; series.dims.len()];
    }
    let k = (v.len() * 98 / 100).min(v.len() - 1);
    let (_, p98, _) = v.select_nth_unstable_by(k, f32::total_cmp);
    let cut = *p98 * 0.2;
    series.mean.data.iter().map(|x| *x > cut).collect()
}

/// Make `series` ready for seeds: the basis of `clean` and `‖Py‖` of every
/// voxel. `motion` holds the six motion parameters per frame (or nothing).
/// Progress 0..1.
pub fn prepare(
    series: &Series,
    clean: Clean,
    motion: &[Vec<f32>],
    mut progress: impl FnMut(f64),
) -> std::io::Result<Prepared> {
    let n = series.frames;
    let len = series.dims.len();
    let global = if clean.global {
        let mask = brain_mask(series);
        let count = mask.iter().filter(|m| **m).count().max(1) as f64;
        let mut g = Vec::with_capacity(n);
        for t in 0..n {
            let f = series.frame(t)?;
            let s: f64 = f
                .data
                .iter()
                .zip(&mask)
                .filter(|(_, m)| **m)
                .map(|(x, _)| *x as f64)
                .sum();
            g.push(s / count);
            progress(0.3 * (t + 1) as f64 / n as f64);
        }
        Some(g)
    } else {
        None
    };
    let motion: Vec<Vec<f64>> = motion
        .iter()
        .filter(|m| m.len() == n)
        .map(|m| {
            m.iter()
                .map(|x| if x.is_finite() { *x as f64 } else { 0.0 })
                .collect()
        })
        .collect();
    let basis = basis(n, series.tr, clean, global.as_deref(), &motion);
    let cols = basis.cols();
    let k = cols.len();
    let base = if global.is_some() { 0.3 } else { 0.0 };
    // ‖Py‖² = Σy² − Σ_j (q_j·y)²  (Remove) or Σ_j (z_j·y)²  (Keep).
    // The per-voxel projections are kept for a chunk of voxels at a time.
    let chunk = (64 << 20) / (8 * k.max(1)).max(1);
    let chunk = chunk.clamp(4096, len.max(4096));
    let mut norms = vec![0f32; len];
    let chunks = len.div_ceil(chunk);
    for (ci, start) in (0..len).step_by(chunk).enumerate() {
        let end = (start + chunk).min(len);
        let m = end - start;
        let mut sq = vec![0f64; m];
        let mut proj = vec![0f64; m * k];
        for t in 0..n {
            let f = series.frame(t)?;
            let y = &f.data[start..end];
            let w: Vec<f64> = cols.iter().map(|c| c[t]).collect();
            sq.par_iter_mut()
                .zip(proj.par_chunks_mut(k.max(1)))
                .zip(y.par_iter())
                .for_each(|((s, p), &x)| {
                    let x = x as f64;
                    *s += x * x;
                    for (pj, wj) in p.iter_mut().zip(&w) {
                        *pj += x * wj;
                    }
                });
            progress(base + (1.0 - base) * (ci * n + t + 1) as f64 / (chunks * n) as f64);
        }
        for i in 0..m {
            let p2: f64 = proj[i * k..(i + 1) * k].iter().map(|v| v * v).sum();
            let v = match basis {
                Basis::Remove(_) => sq[i] - p2,
                Basis::Keep(_) => p2,
            };
            // Rounding leaves a flat voxel a tiny remainder: no signal.
            let v = if v <= 1e-9 * sq[i] { 0.0 } else { v };
            norms[start + i] = v.max(0.0).sqrt() as f32;
        }
    }
    Ok(Prepared {
        clean,
        basis,
        norms,
    })
}

/// Voxels of `series` within `radius_mm` of `world` (the nearest voxel
/// when the radius is 0); empty outside the run.
pub fn seed_voxels(series: &Series, world: [f64; 3], radius_mm: f64) -> Vec<Voxel> {
    let Some(inv) = series.affine.inverse() else {
        return Vec::new();
    };
    let c = inv.apply(world);
    let d = series.dims.0;
    let inside = |v: [i64; 3]| (0..3).all(|a| v[a] >= 0 && v[a] < d[a] as i64);
    let near = [
        c[0].round() as i64,
        c[1].round() as i64,
        c[2].round() as i64,
    ];
    if radius_mm <= 0.0 {
        return if inside(near) {
            vec![[near[0] as u32, near[1] as u32, near[2] as u32]]
        } else {
            Vec::new()
        };
    }
    let sp = series.affine.spacing();
    let reach: Vec<i64> = sp
        .iter()
        .map(|s| (radius_mm / s.max(1e-6)).ceil() as i64)
        .collect();
    let mut out = Vec::new();
    for dz in -reach[2]..=reach[2] {
        for dy in -reach[1]..=reach[1] {
            for dx in -reach[0]..=reach[0] {
                let v = [near[0] + dx, near[1] + dy, near[2] + dz];
                if !inside(v) {
                    continue;
                }
                let w = series.affine.apply([v[0] as f64, v[1] as f64, v[2] as f64]);
                let dist2: f64 = (0..3).map(|a| (w[a] - world[a]).powi(2)).sum();
                if dist2 <= radius_mm * radius_mm {
                    out.push([v[0] as u32, v[1] as u32, v[2] as u32]);
                }
            }
        }
    }
    if out.is_empty() && inside(near) {
        out.push([near[0] as u32, near[1] as u32, near[2] as u32]);
    }
    out
}

/// The correlation map (on the run's grid) for the seed voxels' mean time
/// course. Voxels without signal after cleaning are 0.
pub fn correlate(series: &Series, prep: &Prepared, seed: &[Voxel]) -> std::io::Result<Volume<f32>> {
    let n = series.frames;
    let mut s = vec![0f64; n];
    for tc in series.time_courses(seed)? {
        for (a, x) in s.iter_mut().zip(tc) {
            *a += x as f64;
        }
    }
    let sp = prep.basis.project(&s);
    let ss = sp.iter().map(|x| x * x).sum::<f64>().sqrt();
    let len = series.dims.len();
    if seed.is_empty() || ss < 1e-12 {
        return Ok(Volume {
            dims: series.dims,
            affine: series.affine,
            data: vec![0.0; len],
        });
    }
    let mut num = vec![0f64; len];
    for (t, &w) in sp.iter().enumerate() {
        let f = series.frame(t)?;
        num.par_iter_mut()
            .zip(f.data.par_iter())
            .for_each(|(a, &x)| *a += x as f64 * w);
    }
    let data = num
        .iter()
        .zip(&prep.norms)
        .map(|(a, &nv)| {
            if nv <= 1e-6 {
                0.0
            } else {
                (a / (nv as f64 * ss)).clamp(-1.0, 1.0) as f32
            }
        })
        .collect();
    Ok(Volume {
        dims: series.dims,
        affine: series.affine,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vb_core::{Affine, Dims};

    fn run(frames: Vec<Vec<f32>>, tag: &str) -> (Series, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("vb-corr-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dims = Dims([frames[0].len() as u32, 1, 1]);
        let vols: Vec<Volume<f32>> = frames
            .into_iter()
            .map(|data| Volume {
                dims,
                affine: Affine::IDENTITY,
                data,
            })
            .collect();
        let p = dir.join("bold.nii");
        vb_core::nifti::write_series(&p, &vols, 2.0).unwrap();
        (
            Series::open(&p, Some(&dir.join("cache")), |_| {}).unwrap(),
            dir,
        )
    }

    #[test]
    fn plain_correlation_matches_the_definition() {
        let frames = (0..60)
            .map(|t| {
                let s = (t as f32 * 0.7).sin();
                vec![
                    100.0 + s,
                    100.0 - s,
                    100.0 + ((t * 31 % 7) as f32),
                    100.0 + 2.0 * s,
                    5.0,
                ]
            })
            .collect();
        let (series, dir) = run(frames, "plain");
        let prep = prepare(&series, Clean::default(), &[], |_| {}).unwrap();
        let r = correlate(&series, &prep, &[[3, 0, 0]]).unwrap();
        assert!((r.data[0] - 1.0).abs() < 1e-4);
        assert!((r.data[1] + 1.0).abs() < 1e-4);
        assert!(r.data[2].abs() < 0.5);
        assert_eq!(r.data[4], 0.0, "a flat voxel has no correlation");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn bandpass_ignores_a_shared_fast_wobble() {
        // Voxels 0 and 1 share only a fast (0.2 Hz) wobble; their slow parts
        // differ. Voxel 2 shares the seed's slow part.
        let n = 200;
        let frames = (0..n)
            .map(|t| {
                let t = t as f32 * 2.0; // seconds (TR 2 s)
                let fast = (2.0 * std::f32::consts::PI * 0.2 * t).sin();
                let slow_a = (2.0 * std::f32::consts::PI * 0.03 * t).sin();
                let slow_b = (2.0 * std::f32::consts::PI * 0.05 * t + 1.0).sin();
                vec![
                    100.0 + slow_a + 3.0 * fast,
                    100.0 + slow_b + 3.0 * fast,
                    100.0 + slow_a,
                ]
            })
            .collect();
        let (series, dir) = run(frames, "band");
        let plain = prepare(&series, Clean::default(), &[], |_| {}).unwrap();
        let band = prepare(
            &series,
            Clean {
                bandpass: true,
                ..Clean::default()
            },
            &[],
            |_| {},
        )
        .unwrap();
        let r0 = correlate(&series, &plain, &[[0, 0, 0]]).unwrap();
        let r1 = correlate(&series, &band, &[[0, 0, 0]]).unwrap();
        assert!(
            r0.data[1] > 0.7,
            "unfiltered, the wobble dominates: {}",
            r0.data[1]
        );
        assert!(
            r1.data[1].abs() < 0.2,
            "filtered, it is gone: {}",
            r1.data[1]
        );
        assert!(r1.data[2] > 0.95, "the slow part stays: {}", r1.data[2]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn global_signal_regression_removes_what_everyone_shares() {
        let n = 80;
        let frames = (0..n)
            .map(|t| {
                let g = (t as f32 * 0.37).sin() * 5.0;
                let a = ((t * 17 % 11) as f32 - 5.0) * 0.5;
                let b = ((t * 7 % 13) as f32 - 6.0) * 0.5;
                // Many voxels carry the global signal; 0 and 1 differ otherwise.
                let mut v = vec![100.0 + g + a, 100.0 + g + b];
                v.extend((0..20).map(|_| 100.0 + g));
                v
            })
            .collect();
        let (series, dir) = run(frames, "gs");
        let plain = prepare(&series, Clean::default(), &[], |_| {}).unwrap();
        let gs = prepare(
            &series,
            Clean {
                global: true,
                ..Clean::default()
            },
            &[],
            |_| {},
        )
        .unwrap();
        let r0 = correlate(&series, &plain, &[[0, 0, 0]]).unwrap();
        let r1 = correlate(&series, &gs, &[[0, 0, 0]]).unwrap();
        assert!(r0.data[1] > 0.7, "{}", r0.data[1]);
        assert!(
            r1.data[1] < r0.data[1] - 0.5,
            "{} vs {}",
            r1.data[1],
            r0.data[1]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_seed_ball_holds_the_voxels_within_reach() {
        let frames = (0..4).map(|_| vec![1.0; 9]).collect();
        let (series, dir) = run(frames, "ball");
        assert_eq!(seed_voxels(&series, [4.2, 0.0, 0.0], 0.0), vec![[4, 0, 0]]);
        assert_eq!(seed_voxels(&series, [4.0, 0.0, 0.0], 2.0).len(), 5);
        assert!(seed_voxels(&series, [40.0, 0.0, 0.0], 0.0).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_basis_keeps_its_complement_when_most_comes_out() {
        let b = basis(
            100,
            2.0,
            Clean {
                bandpass: true,
                ..Clean::default()
            },
            None,
            &[],
        );
        let Basis::Keep(z) = &b else {
            panic!("expected Keep")
        };
        // 0.01–0.1 Hz at TR 2 s, 100 frames: k/(400 s) in band → k = 4..=40.
        assert_eq!(z.len(), 37);
    }
}
