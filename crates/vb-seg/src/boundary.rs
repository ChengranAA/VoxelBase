//! Boundary push/pull: locally move the border of one label by whole voxels.
//!
//! Most GM/WM rim fixes are "this bit of WM boundary is one or two voxels
//! off". Erasing and repainting loses the existing smooth border; nudging it
//! keeps the shape and only shifts it, restricted to a sphere around the cursor.

use std::collections::HashMap;

use vb_core::{LabelSource, Voxel};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// `label` expands into its neighbours.
    Grow,
    /// `label` retreats; vacated voxels get `replace_with`.
    Shrink,
}

#[derive(Debug, Clone)]
pub struct BoundaryNudge {
    pub radius_mm: f64,
    /// The label whose boundary moves (e.g. WM).
    pub label: u16,
    /// Label given to voxels the boundary retreats from (e.g. GM).
    pub replace_with: u16,
    pub direction: Direction,
    /// Voxels moved per application.
    pub steps: u32,
    /// Labels that growing must not overwrite (e.g. CSF).
    pub protect: Vec<u16>,
}

const N6: [[i64; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

impl BoundaryNudge {
    /// `spacing` is the voxel size in mm (the brush radius is in mm).
    pub fn writes(
        &self,
        labels: &dyn LabelSource,
        spacing: [f64; 3],
        center: Voxel,
    ) -> Vec<(Voxel, u16)> {
        let dims = labels.dims();
        let region = crate::brush::sphere(center, self.radius_mm, spacing, dims);
        let mut scratch: HashMap<Voxel, u16> = HashMap::new();
        let get = |s: &HashMap<Voxel, u16>, v: Voxel| {
            s.get(&v).copied().unwrap_or_else(|| labels.label(v))
        };

        for _ in 0..self.steps {
            let mut changes = Vec::new();
            for &v in &region {
                let cur = get(&scratch, v);
                let neighbour_is = |want_label: bool| {
                    N6.iter().any(|d| {
                        let q = [v[0] as i64 + d[0], v[1] as i64 + d[1], v[2] as i64 + d[2]];
                        dims.contains(q)
                            && ((get(&scratch, q.map(|x| x as u32)) == self.label) == want_label)
                    })
                };
                match self.direction {
                    Direction::Grow => {
                        if cur != self.label && !self.protect.contains(&cur) && neighbour_is(true) {
                            changes.push((v, self.label));
                        }
                    }
                    Direction::Shrink => {
                        if cur == self.label && neighbour_is(false) {
                            changes.push((v, self.replace_with));
                        }
                    }
                }
            }
            if changes.is_empty() {
                break;
            }
            scratch.extend(changes);
        }

        let mut out: Vec<_> = scratch
            .into_iter()
            .filter(|&(v, l)| labels.label(v) != l)
            .collect();
        out.sort_unstable_by_key(|(v, _)| (v[2], v[1], v[0]));
        out
    }
}
