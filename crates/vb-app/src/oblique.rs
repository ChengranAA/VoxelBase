//! Oblique slices: each pane's plane can be tilted around the crosshair.
//!
//! Untilted, a pane cuts along the voxel grid, not the world axes: each
//! world axis of the pane's standard orientation is replaced by the voxel
//! axis closest to it. Scanner volumes are usually a little rotated; cut
//! along world axes, a slice would run across voxel layers and show
//! staircase edges and half pixels. Along the grid every voxel shows as a
//! clean square. (Without rotation the two are the same.)
//!
//! A pane keeps a rotation applied to its standard orientation (axial,
//! coronal, sagittal). Tilting rotates about the pane's own screen axes, so
//! dragging right turns the plane like a page around its vertical line.
//! Everything that works in a pane (navigation, brushes, lasso, overlays)
//! uses the tilted plane; the crosshair stays where it is.

use vb_render::Plane;

use crate::layout::Layout;
use crate::viewer::{Viewer, dot};

pub type Mat3 = [[f64; 3]; 3];

pub const IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

pub(crate) fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

pub(crate) fn apply(m: &Mat3, v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

/// Rotation by `angle` (radians) about unit `axis` (Rodrigues).
pub(crate) fn rotation(axis: [f64; 3], angle: f64) -> Mat3 {
    let (s, c) = angle.sin_cos();
    let [x, y, z] = axis;
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}

/// Screen axes (right, down) and normal of a pane's standard orientation.
pub(crate) fn base_frame(plane: Plane) -> ([f64; 3], [f64; 3], [f64; 3]) {
    match plane {
        Plane::Axial => ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
        Plane::Coronal => ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
        Plane::Sagittal => ([0.0, -1.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
    }
}

/// The voxel axes of `a`: world direction (unit) and length (mm) of each.
pub(crate) fn voxel_axes(a: &vb_core::Affine) -> [([f64; 3], f64); 3] {
    std::array::from_fn(|i| {
        let c = [a.0[0][i], a.0[1][i], a.0[2][i]];
        let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt().max(1e-12);
        (c.map(|x| x / l), l)
    })
}

/// A pane's standard frame on the voxel grid: right, down and normal, each
/// the voxel axis closest to the world axis it replaces (pointing the same
/// way), and which voxel axis each one is.
pub(crate) fn aligned_frame(a: &vb_core::Affine, plane: Plane) -> ([[f64; 3]; 3], [usize; 3]) {
    let (u0, v0, n0) = base_frame(plane);
    let axes = voxel_axes(a);
    let mut used = [false; 3];
    let mut pick = |w: [f64; 3]| {
        let (i, d) = (0..3)
            .filter(|&i| !used[i])
            .map(|i| (i, dot(axes[i].0, w)))
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .expect("three axes");
        used[i] = true;
        let s = if d < 0.0 { -1.0 } else { 1.0 };
        (axes[i].0.map(|x| x * s), i)
    };
    // The normal first: the slice direction matters most.
    let (n, kn) = pick(n0);
    let (u, ku) = pick(u0);
    let (v, kv) = pick(v0);
    ([u, v, n], [ku, kv, kn])
}

fn index(plane: Plane) -> usize {
    match plane {
        Plane::Axial => 0,
        Plane::Coronal => 1,
        Plane::Sagittal => 2,
    }
}

/// Radians per logical pixel of tilting drag.
const DRAG_RATE: f64 = 0.005;

impl Viewer {
    /// The pane's current screen axes (right, down) and normal, world.
    pub fn pane_frame(&self, plane: Plane) -> ([f64; 3], [f64; 3], [f64; 3]) {
        let ([u, v, n], _) = aligned_frame(&self.image.affine(), plane);
        let r = &self.tilt[index(plane)];
        (apply(r, u), apply(r, v), apply(r, n))
    }

    /// Normal of the pane's (possibly tilted) plane.
    pub fn plane_normal(&self, plane: Plane) -> [f64; 3] {
        self.pane_frame(plane).2
    }

    /// Angle between the pane's plane and its standard orientation, degrees.
    pub fn tilt_degrees(&self, plane: Plane) -> f64 {
        let n0 = aligned_frame(&self.image.affine(), plane).0[2];
        dot(n0, self.plane_normal(plane))
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees()
    }

    pub fn is_oblique(&self, plane: Plane) -> bool {
        self.tilt_degrees(plane) > 0.05
    }

    /// Turn the pane's plane about its own vertical screen axis by `yaw`
    /// and its horizontal one by `pitch` (radians), around the crosshair.
    pub fn tilt_pane(&mut self, plane: Plane, yaw: f64, pitch: f64) {
        let (u, v, _) = self.pane_frame(plane);
        let r = mul(
            &rotation(u, pitch),
            &mul(&rotation(v, yaw), &self.tilt[index(plane)]),
        );
        // Re-orthonormalise (Gram–Schmidt on the columns) against drift.
        let col = |c: usize| [r[0][c], r[1][c], r[2][c]];
        let norm = |a: [f64; 3]| {
            let l = dot(a, a).sqrt();
            a.map(|x| x / l)
        };
        let c0 = norm(col(0));
        let c1 = col(1);
        let c1 = norm([0, 1, 2].map(|k| c1[k] - dot(c1, c0) * c0[k]));
        let c2 = [
            c0[1] * c1[2] - c0[2] * c1[1],
            c0[2] * c1[0] - c0[0] * c1[2],
            c0[0] * c1[1] - c0[1] * c1[0],
        ];
        self.tilt[index(plane)] = std::array::from_fn(|row| [c0[row], c1[row], c2[row]]);
    }

    /// A tilting drag ended (right button released).
    pub fn end_tilt(&mut self) {
        self.tilting = None;
    }

    pub fn reset_tilt(&mut self, plane: Plane) {
        self.tilt[index(plane)] = IDENTITY;
    }

    pub fn reset_all_tilts(&mut self) {
        self.tilt = [IDENTITY; 3];
    }

    /// Start a tilting drag in the pane under `(x, y)`.
    pub(crate) fn tilt_begin(&mut self, layout: &Layout, x: f64, y: f64) -> bool {
        let Some((plane, _)) = layout.pane_at(x, y) else {
            return false;
        };
        self.active_plane = plane;
        self.tilting = Some((plane, (x, y)));
        self.drag_scale = layout.scale.max(1e-6);
        true
    }

    pub(crate) fn tilt_drag(&mut self, x: f64, y: f64) -> Option<bool> {
        let (plane, (lx, ly)) = self.tilting?;
        self.tilting = Some((plane, (x, y)));
        let (dx, dy) = (x - lx, y - ly);
        if dx == 0.0 && dy == 0.0 {
            return Some(false);
        }
        let k = DRAG_RATE / self.drag_scale;
        self.tilt_pane(plane, dx * k, dy * k);
        Some(true)
    }

    /// Whether a voxel shows in a pane whose plane has normal `n` and
    /// passes through `w`: its centre, projected onto the plane, samples
    /// back to itself (the shader's nearest-neighbour rule).
    pub(crate) fn on_plane(&self, n: [f64; 3], w: [f64; 3], v: vb_core::Voxel) -> bool {
        let p = self.image.affine().apply(v.map(|x| x as f64));
        let d = dot([p[0] - w[0], p[1] - w[1], p[2] - w[2]], n);
        self.voxel_at([p[0] - d * n[0], p[1] - d * n[1], p[2] - d * n[2]]) == Some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrushKind, Button, Tool};

    fn setup() -> (Viewer, Layout) {
        (crate::viewer::tests::viewer(), Layout::new(1200, 900))
    }

    #[test]
    fn tilting_rotates_the_plane_and_keeps_the_crosshair() {
        let (mut v, l) = setup();
        let (_, ax) = l.panes[0];
        assert!(!v.is_oblique(Plane::Axial));
        v.tilt_pane(Plane::Axial, 30f64.to_radians(), 0.0);
        assert!((v.tilt_degrees(Plane::Axial) - 30.0).abs() < 1e-6);
        let view = v.view(Plane::Axial, ax);
        // The view's plane contains the crosshair and has the tilted normal.
        let n = v.plane_normal(Plane::Axial);
        let c = view.crosshair.unwrap();
        assert!(dot([0, 1, 2].map(|a| c[a] - view.center[a]), n).abs() < 1e-9);
        assert!(dot(view.u, n).abs() < 1e-9 && dot(view.v, n).abs() < 1e-9);
        // Frames stay orthonormal over many small drags.
        for _ in 0..500 {
            v.tilt_pane(Plane::Axial, 0.01, -0.007);
        }
        let (a, b, c) = v.pane_frame(Plane::Axial);
        for (x, y, want) in [
            (a, a, 1.0),
            (b, b, 1.0),
            (c, c, 1.0),
            (a, b, 0.0),
            (a, c, 0.0),
            (b, c, 0.0),
        ] {
            assert!((dot(x, y) - want).abs() < 1e-9);
        }
        // Other panes are untouched; reset restores.
        assert!(!v.is_oblique(Plane::Coronal));
        v.reset_tilt(Plane::Axial);
        assert!(!v.is_oblique(Plane::Axial));
    }

    #[test]
    fn scrolling_moves_along_the_tilted_normal() {
        let (mut v, l) = setup();
        v.tilt_pane(Plane::Axial, 0.0, 40f64.to_radians());
        let before = v.cursor;
        let (_, ax) = l.panes[0];
        v.scroll(&l, (ax.x + 10) as f64, (ax.y + 10) as f64, 3);
        let d = [0, 1, 2].map(|a| v.cursor[a] - before[a]);
        let n = v.plane_normal(Plane::Axial);
        let along = dot(d, n);
        assert!((along - 3.0 * v.step).abs() < 1e-9);
        assert!(
            (dot(d, d) - along * along).abs() < 1e-9,
            "only along the normal"
        );
    }

    #[test]
    fn brushes_paint_the_voxels_of_the_tilted_plane() {
        let (mut v, l) = setup();
        v.tilt_pane(Plane::Axial, 25f64.to_radians(), 15f64.to_radians());
        let (_, ax) = l.panes[0];
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v.edit.radius_mm = 4.0;
        v.edit.label = 9;
        let (x, y) = ((ax.x + ax.w / 2) as f64, (ax.y + ax.h / 2) as f64);
        v.pointer_down(&l, x, y, Button::Primary);
        let op = v.pointer_up().unwrap();
        let n = v.plane_normal(Plane::Axial);
        let w = v.cursor;
        assert!(op.writes.len() > 30);
        for (vox, _) in &op.writes {
            assert!(v.on_plane(n, w, *vox), "{vox:?} is not on the tilted slice");
        }
        // Several voxel z-levels: the plane really is oblique to the grid.
        let ks: std::collections::BTreeSet<u32> = op.writes.iter().map(|(p, _)| p[2]).collect();
        assert!(ks.len() >= 3, "{ks:?}");
        // What was painted shows in the pane under the pointer.
        let img = v.compose_cpu(1200, 900);
        let i = 4 * (y as usize * 1200 + x as usize + 3);
        let pal = v.palette.get(9).0;
        assert!(
            img.rgba[i..i + 3]
                .iter()
                .zip(pal)
                .any(|(a, b)| a.abs_diff(b) < 120)
        );
    }

    #[test]
    fn lasso_fills_the_tilted_plane() {
        let (mut v, l) = setup();
        v.tilt_pane(Plane::Coronal, 0.0, 35f64.to_radians());
        let (_, co) = l.panes[1];
        let (cx, cy) = ((co.x + co.w / 2) as f64, (co.y + co.h / 2) as f64);
        v.edit.tool = Tool::Lasso;
        v.edit.label = 9;
        v.pointer_down(&l, cx - 30.0, cy - 30.0, Button::Primary);
        for (dx, dy) in [(30.0, -30.0), (30.0, 30.0), (-30.0, 30.0)] {
            v.pointer_move(&l, cx + dx, cy + dy, Some(Button::Primary));
        }
        let op = v.pointer_up().unwrap();
        let n = v.plane_normal(Plane::Coronal);
        assert!(op.writes.iter().all(|(p, _)| v.on_plane(n, v.cursor, *p)));
        let js: std::collections::BTreeSet<u32> = op.writes.iter().map(|(p, _)| p[1]).collect();
        assert!(js.len() >= 3, "spans several voxel rows: {js:?}");
    }

    #[test]
    fn shift_right_drag_tilts_and_does_not_move_the_crosshair() {
        let (mut v, l) = setup();
        let (_, sa) = l.panes[2];
        let (x, y) = ((sa.x + sa.w / 2) as f64, (sa.y + sa.h / 2) as f64);
        let c = v.cursor;
        let shift = crate::Mods {
            shift: true,
            alt: false,
        };
        v.pointer_down_with(&l, x, y, Button::Secondary, shift);
        assert!(v.pointer_move(&l, x + 60.0, y, Some(Button::Secondary)));
        v.pointer_up();
        assert_eq!(v.cursor, c);
        assert!((v.tilt_degrees(Plane::Sagittal) - (60.0 * DRAG_RATE).to_degrees()).abs() < 1e-6);
        assert_eq!(v.active_plane, Plane::Sagittal);
    }

    /// The same hand movement tilts as far on a 2× screen: 60 logical
    /// pixels are 120 device pixels there.
    #[test]
    fn tilting_goes_by_logical_pixels() {
        let mut v = crate::viewer::tests::viewer();
        let l = Layout::scaled(2400, 1800, 2.0);
        let (_, sa) = l.panes[2];
        let (x, y) = ((sa.x + sa.w / 2) as f64, (sa.y + sa.h / 2) as f64);
        let shift = crate::Mods {
            shift: true,
            alt: false,
        };
        v.pointer_down_with(&l, x, y, Button::Secondary, shift);
        v.pointer_move(&l, x + 120.0, y, Some(Button::Secondary));
        v.pointer_up();
        assert!((v.tilt_degrees(Plane::Sagittal) - (60.0 * DRAG_RATE).to_degrees()).abs() < 1e-6);
    }
}
