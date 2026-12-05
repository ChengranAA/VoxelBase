//! The PLANE knife you can see and take hold of (board Look3D 06 A + B).
//!
//! With the pointer near the crosshair on the cut face, a ring of dots
//! goes round the crosshair in the knife's plane and a needle stands out
//! along its normal. Drag the ring to tilt the knife about the crosshair;
//! drag the needle's head to push the knife (the crosshair) along it, as
//! DEPTH does; a double click on the ring turns the knife to face the
//! camera again. The knife can also lie along one of the slices (ALONG
//! AX / COR / SAG), tilt and all.

use vb_render::Plane;

use crate::layout::{Layout, Rect};
use crate::viewer::Viewer;
use crate::volume3d::Cut;

/// Which handle is under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnifeHit {
    Ring,
    Needle,
}

/// The handles in a frame of the 3D view (its pixels).
#[derive(Debug, Clone)]
pub(crate) struct Handles {
    pub centre: (f64, f64),
    pub head: (f64, f64),
    pub ring: Vec<(f64, f64)>,
    /// The ring's radius on screen.
    pub ring_px: f64,
    /// The needle's length, mm.
    pub needle_mm: f64,
}

/// Points of the ring.
const RING_POINTS: usize = 48;

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt().max(1e-12);
    a.map(|x| x / l)
}

impl Viewer {
    /// The knife's handles can show: PLANE, in the one 3D view.
    pub fn knife_handles_on(&self) -> bool {
        self.surface.shown
            && self.surface.vol.cut == Cut::Plane
            // Not while drawing on the surface (board I3DConflicts 11).
            && !matches!(self.edit.tool, crate::Tool::Paint(_) | crate::Tool::Lasso)
            && self.subjects_shown().is_none()
    }

    /// Screen pixels per mm in a `w`×`h` frame.
    fn px_per_mm(&self, w: u32, h: u32) -> f64 {
        let c = &self.surface.camera;
        let (r, _, _) = c.basis();
        let p = self.cursor;
        let (x0, y0, _) = c.project(p, w, h);
        let q = [0, 1, 2].map(|k| p[k] + r[k] * 10.0);
        let (x1, y1, _) = c.project(q, w, h);
        ((x1 - x0).hypot(y1 - y0) / 10.0).max(1e-6)
    }

    /// Where the handles are in a `w`×`h` frame of the 3D view.
    pub(crate) fn knife_handles(&self, w: u32, h: u32) -> Handles {
        let c = &self.surface.camera;
        let n = self.knife();
        let p = self.cursor;
        let s = self.px_per_mm(w, h);
        let ring_px = (w.min(h) as f64 * 0.11).clamp(22.0, 90.0);
        let r_mm = ring_px / s;
        let a = unit(cross(n, if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
        let b = cross(n, a);
        let ring = (0..RING_POINTS)
            .map(|k| {
                let t = k as f64 / RING_POINTS as f64 * std::f64::consts::TAU;
                let q = [0, 1, 2].map(|j| p[j] + (a[j] * t.cos() + b[j] * t.sin()) * r_mm);
                let (x, y, _) = c.project(q, w, h);
                (x, y)
            })
            .collect();
        let needle_mm = ring_px * 1.3 / s;
        let tip = [0, 1, 2].map(|j| p[j] + n[j] * needle_mm);
        let (cx, cy, _) = c.project(p, w, h);
        let (hx, hy, _) = c.project(tip, w, h);
        Handles {
            centre: (cx, cy),
            head: (hx, hy),
            ring,
            ring_px,
            needle_mm,
        }
    }

    /// The handle under (`x`, `y`) of the 3D pane, if any.
    pub fn knife_hit(&self, layout: &Layout, x: f64, y: f64) -> Option<KnifeHit> {
        let r = layout.surface;
        if !self.knife_handles_on() || !r.contains(x, y) {
            return None;
        }
        let hd = self.knife_handles(r.w, r.h);
        let (px, py) = (x - r.x as f64, y - r.y as f64);
        let near = |q: (f64, f64), d: f64| (q.0 - px).hypot(q.1 - py) < d;
        let tol = (r.w.min(r.h) as f64 * 0.012).max(7.0);
        if near(hd.head, tol * 1.5) {
            Some(KnifeHit::Needle)
        } else if hd.ring.iter().any(|q| near(*q, tol)) {
            Some(KnifeHit::Ring)
        } else {
            None
        }
    }

    /// The pointer over the 3D pane with no button held: the handles show
    /// while it is near the crosshair. Returns whether that changed.
    pub fn knife_hover(&mut self, layout: &Layout, x: f64, y: f64) -> bool {
        let r = layout.surface;
        let near = self.knife_handles_on() && r.contains(x, y) && {
            let hd = self.knife_handles(r.w, r.h);
            let (px, py) = (x - r.x as f64, y - r.y as f64);
            (hd.centre.0 - px).hypot(hd.centre.1 - py) < hd.ring_px * 1.6
                || (hd.head.0 - px).hypot(hd.head.1 - py) < 16.0
        };
        let over = if near { self.knife_hit(layout, x, y) } else { None };
        let at = (
            (x - r.x as f64) / r.w.max(1) as f64,
            (y - r.y as f64) / r.h.max(1) as f64,
        );
        let s = &mut self.surface.solo;
        // On the ring the lit dot follows the pointer.
        let changed = s.knife_near != near
            || s.knife_over != over
            || (over == Some(KnifeHit::Ring) && s.knife_pointer != at);
        s.knife_near = near;
        s.knife_over = over;
        s.knife_pointer = at;
        changed
    }

    /// The handle being dragged, if any.
    pub fn knife_held(&self) -> Option<KnifeHit> {
        use crate::solo3d::Grip;
        self.surface.drag.as_ref()?;
        match self.surface.solo.grip {
            Grip::Tilt => Some(KnifeHit::Ring),
            Grip::Push => Some(KnifeHit::Needle),
            _ => None,
        }
    }

    /// Dragging the needle by (`dx`, `dy`) screen pixels of the pane `r`:
    /// the crosshair, and the knife through it, along the knife's normal.
    pub(crate) fn push_knife(&mut self, r: Rect, dx: f64, dy: f64) {
        let hd = self.knife_handles(r.w, r.h);
        let v = (hd.head.0 - hd.centre.0, hd.head.1 - hd.centre.1);
        let l2 = v.0 * v.0 + v.1 * v.1;
        // Seen end on, the needle is a dot: up pushes.
        let t = if l2 < 64.0 {
            -dy / self.px_per_mm(r.w, r.h)
        } else {
            (dx * v.0 + dy * v.1) / l2 * hd.needle_mm
        };
        let n = self.knife();
        let p = [0, 1, 2].map(|k| self.cursor[k] + n[k] * t);
        self.cursor = self.clamp_to_volume(p);
    }

    /// ALONG: the knife in the plane of a slice (its tilt too), or its own
    /// (None: where it is now). Along a slice the side taken away is the
    /// one toward the camera when it was chosen.
    pub fn set_knife_along(&mut self, along: Option<Plane>) {
        match along {
            Some(p) => {
                let n = self.plane_normal(p);
                let e = self.surface.camera.eye();
                let d: f64 = (0..3).map(|k| n[k] * e[k]).sum();
                self.surface.solo.knife_along = Some((p, if d >= 0.0 { 1.0 } else { -1.0 }));
            }
            None => self.own_knife(),
        }
    }

    /// The knife as it lies now becomes its own (no longer along a slice).
    pub(crate) fn own_knife(&mut self) {
        if self.surface.solo.knife_along.is_none() {
            return;
        }
        let k = self.knife();
        let s = &mut self.surface.solo;
        s.knife_along = None;
        s.knife = k;
        s.knife_base = k;
    }

    /// A double click on the ring: the knife faces the camera again.
    pub fn knife_double(&mut self, layout: &Layout, x: f64, y: f64) -> bool {
        if self.knife_hit(layout, x, y) != Some(KnifeHit::Ring) {
            return false;
        }
        self.surface.solo.knife_along = None;
        self.aim_knife();
        true
    }
}
