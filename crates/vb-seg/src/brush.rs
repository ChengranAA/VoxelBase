//! Brushes. All sizes are in mm so a brush feels the same on 0.8 mm data
//! and on a 0.2 mm upsampled grid.
//!
//! Brushes only compute *which voxels* to write; turning that into a
//! [`StrokeOp`](crate::StrokeOp) happens in [`Replica::commit`](crate::Replica::commit).

use std::collections::VecDeque;

use vb_core::{Dims, IntensitySource, Voxel};

use crate::labels::LabelVolume;

/// Half-extent in voxels and squared-distance test for an ellipsoid of
/// `radius_mm` on an anisotropic grid.
fn sphere_iter(
    center: Voxel,
    radius_mm: f64,
    spacing: [f64; 3],
    dims: Dims,
) -> impl Iterator<Item = Voxel> {
    let half = [0, 1, 2].map(|a| (radius_mm / spacing[a]).floor() as i64);
    let c = center.map(|x| x as i64);
    let r2 = radius_mm * radius_mm;
    (-half[2]..=half[2]).flat_map(move |dz| {
        (-half[1]..=half[1]).flat_map(move |dy| {
            (-half[0]..=half[0]).filter_map(move |dx| {
                let d2 = (dx as f64 * spacing[0]).powi(2)
                    + (dy as f64 * spacing[1]).powi(2)
                    + (dz as f64 * spacing[2]).powi(2);
                let p = [c[0] + dx, c[1] + dy, c[2] + dz];
                (d2 <= r2 && dims.contains(p)).then(|| p.map(|x| x as u32))
            })
        })
    })
}

/// Mean and standard deviation of finite voxels within `radius_mm` of
/// `center` (at least one voxel radius). Sigma is floored so a perfectly
/// flat neighbourhood still admits tiny noise.
pub fn local_stats(
    image: &dyn IntensitySource,
    center: Voxel,
    radius_mm: f64,
) -> Option<(f64, f64)> {
    let spacing = image.spacing();
    let min_sp = spacing.iter().cloned().fold(f64::INFINITY, f64::min);
    let (mut n, mut sum, mut sum2) = (0usize, 0f64, 0f64);
    for v in sphere_iter(center, radius_mm.max(min_sp), spacing, image.dims()) {
        let x = image.value(v) as f64;
        if x.is_finite() {
            n += 1;
            sum += x;
            sum2 += x * x;
        }
    }
    if n == 0 {
        return None;
    }
    let mean = sum / n as f64;
    let var = (sum2 / n as f64 - mean * mean).max(0.0);
    Some((mean, var.sqrt().max(mean.abs() * 1e-3).max(1e-6)))
}

/// Plain spherical brush.
pub fn sphere(center: Voxel, radius_mm: f64, spacing: [f64; 3], dims: Dims) -> Vec<Voxel> {
    sphere_iter(center, radius_mm, spacing, dims).collect()
}

/// Intensity-adaptive brush.
///
/// Samples mean and standard deviation of the image around the click,
/// then grows a 6-connected region from the click inside the brush sphere,
/// accepting voxels within `mean ± k·σ`. On MP2RAGE UNI the GM/WM
/// histogram is bimodal, so a small `k` stops cleanly at the boundary.
#[derive(Debug, Clone, Copy)]
pub struct AdaptiveBrush {
    pub radius_mm: f64,
    /// Radius of the neighbourhood used for statistics.
    pub sample_radius_mm: f64,
    pub k: f64,
}

impl Default for AdaptiveBrush {
    fn default() -> Self {
        Self {
            radius_mm: 2.0,
            sample_radius_mm: 0.8,
            k: 1.5,
        }
    }
}

impl AdaptiveBrush {
    pub fn voxels(&self, image: &dyn IntensitySource, center: Voxel) -> Vec<Voxel> {
        self.voxels_within(image, center, None)
    }

    /// As [`voxels`](Self::voxels), grown only through voxels `allowed`
    /// takes (a slice: the region spreads in that slice alone, its
    /// neighbours the 26 about a voxel, since an oblique slice's voxels
    /// step diagonally).
    pub fn voxels_within(
        &self,
        image: &dyn IntensitySource,
        center: Voxel,
        allowed: Option<&dyn Fn(Voxel) -> bool>,
    ) -> Vec<Voxel> {
        vb_core::prefetch_near(image, center, self.radius_mm.max(self.sample_radius_mm));
        let Some((mean, sigma)) = local_stats(image, center, self.sample_radius_mm) else {
            return Vec::new();
        };
        let (lo, hi) = (mean - self.k * sigma, mean + self.k * sigma);
        self.grow(image, center, image.spacing(), |x| x >= lo && x <= hi, allowed)
    }

    fn grow(
        &self,
        image: &dyn IntensitySource,
        center: Voxel,
        spacing: [f64; 3],
        accept: impl Fn(f64) -> bool,
        allowed: Option<&dyn Fn(Voxel) -> bool>,
    ) -> Vec<Voxel> {
        let dims = image.dims();
        let half = [0, 1, 2].map(|a| (self.radius_mm / spacing[a]).floor() as i64);
        let side = half.map(|h| (2 * h + 1) as usize);
        let local = |p: [i64; 3]| {
            let q = [0, 1, 2].map(|a| (p[a] - center[a] as i64 + half[a]) as usize);
            q[0] + side[0] * (q[1] + side[1] * q[2])
        };
        let r2 = self.radius_mm * self.radius_mm;
        let inside = |p: [i64; 3]| {
            let d2: f64 = (0..3)
                .map(|a| ((p[a] - center[a] as i64) as f64 * spacing[a]).powi(2))
                .sum();
            d2 <= r2 && dims.contains(p) && allowed.is_none_or(|f| f(p.map(|x| x as u32)))
        };

        let mut seen = vec![false; side[0] * side[1] * side[2]];
        let mut out = vec![center];
        let mut queue = VecDeque::from([center.map(|x| x as i64)]);
        seen[local(center.map(|x| x as i64))] = true;
        const N6: [[i64; 3]; 6] = [
            [1, 0, 0],
            [-1, 0, 0],
            [0, 1, 0],
            [0, -1, 0],
            [0, 0, 1],
            [0, 0, -1],
        ];
        let n26: Vec<[i64; 3]> = (0..27)
            .map(|i| [i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1])
            .filter(|d| *d != [0, 0, 0])
            .collect();
        let steps: &[[i64; 3]] = if allowed.is_some() { &n26 } else { &N6 };
        while let Some(p) = queue.pop_front() {
            for &d in steps {
                let q = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
                if !inside(q) {
                    continue;
                }
                let li = local(q);
                if seen[li] {
                    continue;
                }
                seen[li] = true;
                let v = q.map(|x| x as u32);
                if accept(image.value(v) as f64) {
                    out.push(v);
                    queue.push_back(q);
                }
            }
        }
        out
    }
}

/// Drop voxels whose current label is protected (e.g. keep WM intact while painting GM).
pub fn without_protected(labels: &LabelVolume, voxels: Vec<Voxel>, protect: &[u16]) -> Vec<Voxel> {
    if protect.is_empty() {
        return voxels;
    }
    voxels
        .into_iter()
        .filter(|&v| !protect.contains(&labels.get(v)))
        .collect()
}

/// LAYNII rim labels.
pub mod rim {
    pub const CSF_BORDER: u16 = 1;
    pub const WM_BORDER: u16 = 2;
    pub const GM: u16 = 3;
}
