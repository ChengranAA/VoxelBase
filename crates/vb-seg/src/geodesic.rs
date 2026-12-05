//! Geodesic ("boundary-stopping") brush.
//!
//! Runs Dijkstra on the 26-neighbourhood inside the brush sphere. Each step
//! costs its length in mm, inflated when the intensity jump between the two
//! voxels exceeds the local noise level. Inside one tissue the geodesic
//! distance ≈ Euclidean distance, so the brush fills a sphere; across a
//! GM/WM edge the cost explodes and the brush stops there, even when the
//! tissue on the other side of a thin sulcus has similar intensity (which
//! the adaptive brush alone cannot tell apart).

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use vb_core::{IntensitySource, Voxel};

use crate::brush::local_stats;

#[derive(Debug, Clone, Copy)]
pub struct GeodesicBrush {
    pub radius_mm: f64,
    /// Neighbourhood used to estimate local noise σ.
    pub sample_radius_mm: f64,
    /// Intensity steps below `noise_k · σ` are free.
    pub noise_k: f64,
    /// How hard edges stop the brush.
    pub edge_weight: f64,
}

impl Default for GeodesicBrush {
    fn default() -> Self {
        Self {
            radius_mm: 2.0,
            sample_radius_mm: 0.8,
            noise_k: 2.0,
            edge_weight: 10.0,
        }
    }
}

impl GeodesicBrush {
    pub fn voxels(&self, image: &dyn IntensitySource, center: Voxel) -> Vec<Voxel> {
        self.voxels_within(image, center, &|_| true)
    }

    /// As [`voxels`](Self::voxels), the paths only through voxels `allowed`
    /// takes (a slice: the brush spreads in that slice alone, and costs
    /// its area, not the ball's volume).
    pub fn voxels_within(
        &self,
        image: &dyn IntensitySource,
        center: Voxel,
        allowed: &dyn Fn(Voxel) -> bool,
    ) -> Vec<Voxel> {
        vb_core::prefetch_near(image, center, self.radius_mm.max(self.sample_radius_mm));
        let Some((_, sigma)) = local_stats(image, center, self.sample_radius_mm) else {
            return Vec::new();
        };
        let tol = self.noise_k * sigma;
        let spacing = image.spacing();
        let dims = image.dims();
        let half = [0, 1, 2].map(|a| (self.radius_mm / spacing[a]).floor() as i64);
        let side = half.map(|h| (2 * h + 1) as usize);
        let c = center.map(|x| x as i64);
        let local = |p: [i64; 3]| {
            let q = [0, 1, 2].map(|a| (p[a] - c[a] + half[a]) as usize);
            q[0] + side[0] * (q[1] + side[1] * q[2])
        };
        let in_box = |p: [i64; 3]| {
            (0..3).all(|a| (p[a] - c[a]).abs() <= half[a])
                && dims.contains(p)
                && allowed(p.map(|x| x as u32))
        };

        let mut neighbours = Vec::with_capacity(26);
        for dz in -1i64..=1 {
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    if (dx, dy, dz) != (0, 0, 0) {
                        let len = ((dx as f64 * spacing[0]).powi(2)
                            + (dy as f64 * spacing[1]).powi(2)
                            + (dz as f64 * spacing[2]).powi(2))
                        .sqrt();
                        neighbours.push(([dx, dy, dz], len));
                    }
                }
            }
        }

        let mut dist = vec![f64::INFINITY; side[0] * side[1] * side[2]];
        // Non-negative f64 order matches the order of their bit patterns.
        let mut heap = BinaryHeap::from([Reverse((0f64.to_bits(), c))]);
        dist[local(c)] = 0.0;
        let mut out = Vec::new();
        while let Some(Reverse((bits, p))) = heap.pop() {
            let d = f64::from_bits(bits);
            if d > dist[local(p)] {
                continue;
            }
            out.push(p.map(|x| x as u32));
            let ip = image.value(p.map(|x| x as u32)) as f64;
            for &(o, len) in &neighbours {
                let q = [p[0] + o[0], p[1] + o[1], p[2] + o[2]];
                if !in_box(q) {
                    continue;
                }
                let jump = (image.value(q.map(|x| x as u32)) as f64 - ip).abs();
                let excess = ((jump - tol) / tol).max(0.0);
                let nd = d + len * (1.0 + self.edge_weight * excess);
                let li = local(q);
                if nd <= self.radius_mm && nd < dist[li] {
                    dist[li] = nd;
                    heap.push(Reverse((nd.to_bits(), q)));
                }
            }
        }
        out
    }
}
