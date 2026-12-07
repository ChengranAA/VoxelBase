//! What the time drawer shows (HANDOFF §7.21 P2, board TimeDrawer),
//! UI-free: the time courses of the voxels around the crosshair (GRID),
//! one voxel against a model of the task with β and R² (TRACE), a carpet of
//! voxels sorted by tissue (CARPET), and InstaCorr (a correlation map from
//! a seed, shown as a layer).

use vb_core::{Volume, Voxel};

use crate::series::Series;

/// The voxels of an `n`×`n` square around `center` in a plane, row by row
/// (`axes` are the two voxel axes of the plane). Outside the grid: None.
pub fn grid_voxels(
    center: Voxel,
    axes: GridAxes,
    n: usize,
    dims: [u32; 3],
) -> Vec<Option<Voxel>> {
    let half = (n as i64 - 1) / 2;
    let mut out = Vec::with_capacity(n * n);
    let ((a, sa), (b, sb)) = axes;
    for j in -half..=half {
        for i in -half..=half {
            let mut v = center.map(|x| x as i64);
            v[a] += i * sa;
            v[b] += j * sb;
            out.push(
                (0..3)
                    .all(|a| v[a] >= 0 && v[a] < dims[a] as i64)
                    .then(|| v.map(|x| x as u32)),
            );
        }
    }
    out
}

/// The voxel axes, each with its sign, that step one cell right and one
/// cell down on screen.
pub type GridAxes = ((usize, i64), (usize, i64));

/// Which voxel axes run along the screen's right (`u`) and down (`v`)
/// directions (world mm) for an image with `affine`, whatever order its
/// axes are stored in (issue #30): for each, the axis whose direction is
/// nearest, the second never the first.
pub fn grid_axes(affine: &vb_core::Affine, u: [f64; 3], v: [f64; 3]) -> GridAxes {
    let m = &affine.0;
    let along = |a: usize, d: [f64; 3]| {
        let col = [m[0][a], m[1][a], m[2][a]];
        let l = (col[0] * col[0] + col[1] * col[1] + col[2] * col[2]).sqrt().max(f64::MIN_POSITIVE);
        (col[0] * d[0] + col[1] * d[1] + col[2] * d[2]) / l
    };
    let best = |d: [f64; 3], not: Option<usize>| {
        (0..3)
            .filter(|a| Some(*a) != not)
            .map(|a| (a, along(a, d)))
            .max_by(|x, y| x.1.abs().total_cmp(&y.1.abs()))
            .map(|(a, c)| (a, if c < 0.0 { -1 } else { 1 }))
            .unwrap_or((0, 1))
    };
    let first = best(u, None);
    (first, best(v, Some(first.0)))
}

/// SPM's canonical double-gamma haemodynamic response sampled every `tr`
/// seconds for 32 s, summing to 1.
pub fn hrf(tr: f64) -> Vec<f64> {
    fn gamma_pdf(t: f64, k: f64) -> f64 {
        if t <= 0.0 {
            return 0.0;
        }
        // Γ(6) = 120, Γ(16) = 15!.
        let g = if k == 6.0 { 120.0 } else { 1_307_674_368_000.0 };
        t.powf(k - 1.0) * (-t).exp() / g
    }
    let n = (32.0 / tr).ceil() as usize + 1;
    let h: Vec<f64> = (0..n)
        .map(|i| {
            let t = i as f64 * tr;
            gamma_pdf(t, 6.0) - gamma_pdf(t, 16.0) / 6.0
        })
        .collect();
    let s: f64 = h.iter().sum();
    h.iter().map(|v| v / s.max(1e-12)).collect()
}

/// One regressor per condition: its boxcar (from the per-frame condition
/// index, 1-based; 0 = none) convolved with the HRF.
pub fn regressors(events: &[u8], conditions: usize, tr: f64) -> Vec<Vec<f64>> {
    let h = hrf(tr);
    (1..=conditions)
        .map(|c| {
            let boxcar: Vec<f64> = events
                .iter()
                .map(|&e| (e as usize == c) as u8 as f64)
                .collect();
            (0..boxcar.len())
                .map(|t| (0..h.len().min(t + 1)).map(|k| h[k] * boxcar[t - k]).sum())
                .collect()
        })
        .collect()
}

/// A least-squares fit of `y` on a baseline (an intercept and slow drift)
/// and `xs`.
#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    /// One β per regressor (the intercept left out).
    pub betas: Vec<f64>,
    /// The share of what the baseline leaves that the conditions explain
    /// (AFNI's R² of the full model against the baseline alone).
    pub r2: f64,
    pub fitted: Vec<f64>,
}

/// Each condition's modelled peak as percent signal change: β times its
/// regressor's peak, over the course's mean. β alone is the response to a
/// sustained block (the HRF sums to 1); a brief event's regressor peaks far
/// below 1, so β over the mean would overstate it many times. `None` where
/// the mean is 0 or the condition never occurs.
pub fn percent_change(y: &[f32], fit: &Fit, xs: &[Vec<f64>]) -> Vec<Option<f64>> {
    let mean = y.iter().map(|&v| v as f64).sum::<f64>() / y.len().max(1) as f64;
    fit.betas
        .iter()
        .zip(xs)
        .map(|(b, x)| {
            let peak = x.iter().cloned().fold(0.0f64, f64::max);
            (mean.abs() > 1e-9 && peak > 1e-9).then(|| b * peak / mean * 100.0)
        })
        .collect()
}

/// The degree of the drift polynomial for a run of `n` frames at `tr` s:
/// AFNI's rule, one more per 150 s (3dDeconvolve -polort A).
pub fn drift_degree(n: usize, tr: f64) -> usize {
    (n as f64 * tr.max(0.0) / 150.0).floor() as usize
}

/// Legendre polynomials 1..=`degree` over the run (time scaled to −1…1):
/// the slow drift that scanners and physiology add to every voxel.
pub fn drift(n: usize, degree: usize) -> Vec<Vec<f64>> {
    let x = |t: usize| if n > 1 { 2.0 * t as f64 / (n - 1) as f64 - 1.0 } else { 0.0 };
    (1..=degree)
        .map(|d| {
            (0..n)
                .map(|t| {
                    // Bonnet's recursion.
                    let (mut p0, mut p1) = (1.0, x(t));
                    for k in 1..d {
                        let k = k as f64;
                        let p2 = ((2.0 * k + 1.0) * x(t) * p1 - k * p0) / (k + 1.0);
                        p0 = p1;
                        p1 = p2;
                    }
                    p1
                })
                .collect()
        })
        .collect()
}

/// Ordinary least squares of `y` on `cols` by the normal equations (a
/// handful of columns): the coefficients and the fitted values.
fn ols(y: &[f32], cols: &[&[f64]]) -> Option<(Vec<f64>, Vec<f64>)> {
    let n = y.len();
    let p = cols.len();
    let mut a = vec![vec![0.0; p + 1]; p];
    for (r, row) in a.iter_mut().enumerate() {
        for (c, cell) in row.iter_mut().enumerate().take(p) {
            *cell = (0..n).map(|t| cols[r][t] * cols[c][t]).sum();
        }
        row[p] = (0..n).map(|t| cols[r][t] * y[t] as f64).sum();
    }
    // Gaussian elimination with partial pivoting.
    for k in 0..p {
        let piv = (k..p).max_by(|&i, &j| a[i][k].abs().total_cmp(&a[j][k].abs()))?;
        if a[piv][k].abs() < 1e-12 {
            return None;
        }
        a.swap(k, piv);
        for i in 0..p {
            if i != k {
                let f = a[i][k] / a[k][k];
                let pivot = a[k].clone();
                for (cell, pv) in a[i].iter_mut().zip(&pivot).skip(k) {
                    *cell -= f * pv;
                }
            }
        }
    }
    let b: Vec<f64> = (0..p).map(|k| a[k][p] / a[k][k]).collect();
    let fitted = (0..n).map(|t| (0..p).map(|j| b[j] * cols[j][t]).sum()).collect();
    Some((b, fitted))
}

/// A fit of `y` (frames `tr` s apart) on the conditions `xs` over a
/// baseline of an intercept and Legendre drift (degree by
/// [`drift_degree`]). Without the drift a slow trend lands in the betas
/// and the R²: on ds000114 one voxel's Lips β went 5.9 → 12.1 with it.
pub fn fit(y: &[f32], xs: &[Vec<f64>], tr: f64) -> Option<Fit> {
    let n = y.len();
    if n < 3 || xs.iter().any(|x| x.len() != n) {
        return None;
    }
    let one = vec![1.0; n];
    // Never so much drift that the conditions have no frames left.
    let degree = drift_degree(n, tr).min(n.saturating_sub(xs.len() + 2));
    let slow = drift(n, degree);
    let mut base: Vec<&[f64]> = vec![&one];
    base.extend(slow.iter().map(Vec::as_slice));
    let mut cols = base.clone();
    cols.extend(xs.iter().map(Vec::as_slice));
    let (b, fitted) = ols(y, &cols)?;
    let ss = |f: &[f64]| -> f64 { y.iter().zip(f).map(|(&v, f)| (v as f64 - f).powi(2)).sum() };
    let ssr = ss(&fitted);
    let ss0 = ols(y, &base).map_or(0.0, |(_, f0)| ss(&f0));
    Some(Fit {
        betas: b[base.len()..].to_vec(),
        r2: if ss0 > 0.0 { (1.0 - ssr / ss0).max(0.0) } else { 0.0 },
        fitted,
    })
}

/// A carpet: rows of z-scored time courses, grouped.
#[derive(Debug, Clone, PartialEq)]
pub struct Carpet {
    /// Group name and its number of rows, top to bottom.
    pub groups: Vec<(String, usize)>,
    pub rows: Vec<Vec<f32>>,
}

/// Up to `rows` voxels of the run, sampled evenly from each group.
/// `groups` pairs a name with its voxels (by tissue from a segmentation,
/// or by mean intensity when there is none).
pub fn carpet(series: &Series, groups: &[(String, Vec<Voxel>)], rows: usize) -> Carpet {
    let total: usize = groups.iter().map(|(_, v)| v.len()).sum::<usize>().max(1);
    // The voxels of every group, then all their courses in one read (each
    // brick of each frame once).
    let picked: Vec<(&String, Vec<Voxel>)> = groups
        .iter()
        .filter_map(|(name, voxels)| {
            let k = ((voxels.len() * rows) as f64 / total as f64).round().max(1.0) as usize;
            let k = k.min(voxels.len());
            let step = voxels.len() as f64 / k.max(1) as f64;
            (k > 0).then(|| (name, (0..k).map(|i| voxels[(i as f64 * step) as usize]).collect()))
        })
        .collect();
    let all: Vec<Voxel> = picked.iter().flat_map(|(_, v)| v.iter().copied()).collect();
    let mut courses = series.time_courses(&all).unwrap_or_default().into_iter();
    let mut out = Carpet {
        groups: Vec::new(),
        rows: Vec::new(),
    };
    for (name, voxels) in picked {
        let mut n = 0;
        for tc in courses.by_ref().take(voxels.len()) {
            let m = tc.iter().sum::<f32>() / tc.len().max(1) as f32;
            let sd = (tc.iter().map(|x| (x - m).powi(2)).sum::<f32>() / tc.len().max(1) as f32)
                .sqrt()
                .max(1e-6);
            out.rows.push(tc.iter().map(|x| (x - m) / sd).collect());
            n += 1;
        }
        out.groups.push((name.clone(), n));
    }
    out
}

/// Voxels of the run in four groups by mean intensity (a stand-in for
/// tissue when no segmentation is open): HIGH, MID-HIGH, MID-LOW, LOW
/// (inside the brain: above a tenth of the brightest).
pub fn groups_by_mean(series: &Series) -> Vec<(String, Vec<Voxel>)> {
    let m = &series.mean;
    let [w, h, d] = m.dims.0;
    let hi = m.data.iter().cloned().fold(0.0f32, f32::max);
    let mut inside: Vec<(f32, Voxel)> = Vec::new();
    for z in 0..d {
        for y in 0..h {
            for x in 0..w {
                let v = m.get([x, y, z]);
                if v > 0.1 * hi {
                    inside.push((v, [x, y, z]));
                }
            }
        }
    }
    inside.sort_by(|a, b| b.0.total_cmp(&a.0));
    let q = inside.len().div_ceil(4).max(1);
    ["HIGH", "MID-HIGH", "MID-LOW", "LOW"]
        .iter()
        .enumerate()
        .map(|(k, name)| {
            (
                name.to_string(),
                inside.iter().skip(k * q).take(q).map(|(_, v)| *v).collect(),
            )
        })
        .collect()
}

/// InstaCorr: the correlation of every voxel's time course with the
/// seed's, one pass over the frames.
pub fn instacorr(
    series: &Series,
    seed: Voxel,
    mut progress: impl FnMut(f64),
) -> std::io::Result<Volume<f32>> {
    let s = series.time_course(seed)?;
    let n = series.frames;
    let sm = s.iter().map(|&v| v as f64).sum::<f64>() / n as f64;
    let sc: Vec<f64> = s.iter().map(|&v| v as f64 - sm).collect();
    let ss = sc.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-12);
    let len = series.dims.len();
    let (mut sx, mut sxx, mut sxs) = (vec![0f64; len], vec![0f64; len], vec![0f64; len]);
    for (t, &st) in sc.iter().enumerate() {
        let f = series.frame(t)?;
        for (i, &x) in f.data.iter().enumerate() {
            let x = x as f64;
            sx[i] += x;
            sxx[i] += x * x;
            sxs[i] += x * st;
        }
        progress((t + 1) as f64 / n as f64);
    }
    let nf = n as f64;
    let data = (0..len)
        .map(|i| {
            let var = sxx[i] - sx[i] * sx[i] / nf;
            if var <= 1e-12 {
                0.0
            } else {
                (sxs[i] / (var.sqrt() * ss)) as f32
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

    #[test]
    fn percent_change_is_the_modelled_peak() {
        // A brief event: its regressor peaks at 0.5, β 10, mean 100 → 5 %.
        let fit = Fit { betas: vec![10.0, 3.0], r2: 0.5, fitted: Vec::new() };
        let xs = vec![vec![0.0, 0.5, 0.1], vec![0.0, 0.0, 0.0]];
        let p = percent_change(&[90.0, 100.0, 110.0], &fit, &xs);
        assert!((p[0].unwrap() - 5.0).abs() < 1e-9, "{p:?}");
        // A condition that never occurs has no peak: nothing to say.
        assert_eq!(p[1], None);
        assert_eq!(percent_change(&[0.0, 0.0], &fit, &xs), vec![None, None]);
    }

    #[test]
    fn the_hrf_peaks_near_five_seconds_and_sums_to_one() {
        let h = hrf(1.0);
        let peak = (0..h.len()).max_by(|&a, &b| h[a].total_cmp(&h[b])).unwrap();
        assert!((4..=6).contains(&peak), "{peak}");
        assert!((h.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        // The undershoot.
        assert!(h[15] < 0.0);
    }

    #[test]
    fn a_fit_recovers_a_known_effect() {
        let events: Vec<u8> = (0..120).map(|t| ((t / 10) % 2) as u8).collect();
        let x = regressors(&events, 1, 2.0);
        let y: Vec<f32> = x[0]
            .iter()
            .enumerate()
            .map(|(t, v)| (100.0 + 3.0 * v + 0.01 * ((t * 7919) % 13) as f64) as f32)
            .collect();
        let f = fit(&y, &x, 2.0).unwrap();
        assert!((f.betas[0] - 3.0).abs() < 0.05, "{:?}", f.betas);
        assert!(f.r2 > 0.95);
    }

    #[test]
    fn grid_voxels_stay_inside() {
        let g = grid_voxels([0, 5, 5], ((0, 1), (1, 1)), 3, [10, 10, 10]);
        assert_eq!(g.len(), 9);
        assert_eq!(g[0], None); // x = −1
        assert_eq!(g[4], Some([0, 5, 5]));
        assert_eq!(g[8], Some([1, 6, 5]));
    }

    #[test]
    fn instacorr_finds_the_voxels_that_move_with_the_seed() {
        use vb_core::{Affine, Dims};
        let dir = std::env::temp_dir().join(format!("vb-insta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dims = Dims([4, 1, 1]);
        let frames: Vec<Volume<f32>> = (0..40)
            .map(|t| {
                let s = ((t as f32) * 0.7).sin();
                Volume {
                    dims,
                    affine: Affine::IDENTITY,
                    // Same as the seed, its opposite, unrelated, the seed.
                    data: vec![
                        100.0 + s,
                        100.0 - s,
                        100.0 + ((t * 31 % 7) as f32),
                        100.0 + 2.0 * s,
                    ],
                }
            })
            .collect();
        let p = dir.join("bold.nii");
        vb_core::nifti::write_series(&p, &frames, 2.0).unwrap();
        let series = Series::open(&p, Some(&dir.join("cache")), |_| {}).unwrap();
        let r = instacorr(&series, [3, 0, 0], |_| {}).unwrap();
        assert!((r.data[0] - 1.0).abs() < 1e-4);
        assert!((r.data[1] + 1.0).abs() < 1e-4);
        assert!(r.data[2].abs() < 0.5);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn grid_axes_follow_the_image_not_its_storage_order() {
        // Issue #30: the same image stored (x, y, z) and (x, z, y).
        let plain = vb_core::Affine::from_spacing([3.0, 3.0, 4.0]);
        let mut swapped = plain;
        for row in &mut swapped.0 {
            row.swap(1, 2);
        }
        // Axial: right is +x, down is −y.
        let (u, v) = ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
        assert_eq!(grid_axes(&plain, u, v), ((0, 1), (1, -1)));
        assert_eq!(grid_axes(&swapped, u, v), ((0, 1), (2, -1)));
        // Coronal: down is −z.
        assert_eq!(grid_axes(&plain, u, [0.0, 0.0, -1.0]), ((0, 1), (2, -1)));
    }

    #[test]
    fn the_fit_takes_slow_drift_out_of_the_betas() {
        // 200 frames at TR 2: a block design, a β of 2 and a strong
        // linear drift; the drift must not leak into β.
        let (n, tr) = (200, 2.0);
        let ev: Vec<u8> = (0..n).map(|t| ((t / 10) % 2) as u8).collect();
        let xs = regressors(&ev, 1, tr);
        let y: Vec<f32> = (0..n).map(|t| (100.0 + 2.0 * xs[0][t] + 0.05 * t as f64) as f32).collect();
        let f = fit(&y, &xs, tr).unwrap();
        assert!((f.betas[0] - 2.0).abs() < 1e-6, "{:?}", f.betas);
        assert!(f.r2 > 0.999, "{}", f.r2);
        assert_eq!(drift_degree(184, 2.5), 3);
        // P2 is (3x² − 1) / 2.
        let d = drift(5, 2);
        assert!((d[1][0] - 1.0).abs() < 1e-12 && (d[1][2] + 0.5).abs() < 1e-12);
    }
}
