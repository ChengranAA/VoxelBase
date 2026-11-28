//! Segmentation editing: tools, strokes with live preview, undo/redo, saving.
//!
//! A stroke collects writes in `pending` while the button is held; the
//! display shows committed labels overlaid with `pending` ([`Overlay`]). On
//! release the pending writes become one [`StrokeOp`] on the replica — one
//! undo step, one message to collaborators.

use std::collections::HashMap;
use std::path::Path;

use vb_core::{BRICK_SIZE, BrickCoord, Dims, LabelSource, Voxel};
use vb_render::Plane;
use vb_seg::boundary::{BoundaryNudge, Direction};
use vb_seg::brush::{self, AdaptiveBrush, rim};
use vb_seg::geodesic::GeodesicBrush;
use vb_seg::{LabelVolume, StrokeOp};

use crate::layout::Layout;
use crate::viewer::{Viewer, dot, normal};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrushKind {
    Sphere,
    Adaptive,
    Geodesic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Navigate,
    Paint(BrushKind),
    /// Push the active label's border outwards by one voxel.
    Grow,
    /// Pull the active label's border inwards by one voxel.
    Shrink,
}

impl Tool {
    pub const ALL: [Tool; 6] = [
        Tool::Navigate,
        Tool::Paint(BrushKind::Sphere),
        Tool::Paint(BrushKind::Adaptive),
        Tool::Paint(BrushKind::Geodesic),
        Tool::Grow,
        Tool::Shrink,
    ];

    pub fn next(self) -> Tool {
        let i = Tool::ALL.iter().position(|&t| t == self).unwrap_or(0);
        Tool::ALL[(i + 1) % Tool::ALL.len()]
    }

    pub fn name(self) -> &'static str {
        match self {
            Tool::Navigate => "navigate",
            Tool::Paint(BrushKind::Sphere) => "brush",
            Tool::Paint(BrushKind::Adaptive) => "adaptive brush",
            Tool::Paint(BrushKind::Geodesic) => "geodesic brush",
            Tool::Grow => "grow border",
            Tool::Shrink => "shrink border",
        }
    }

    pub fn uses_brush(self) -> bool {
        self != Tool::Navigate
    }
}

#[derive(Debug, Clone)]
pub struct EditSettings {
    pub tool: Tool,
    /// Label painted, or whose border Grow/Shrink moves.
    pub label: u16,
    /// Paint label 0 instead of `label`.
    pub erase: bool,
    pub radius_mm: f64,
    /// Brush acts in 3D; otherwise only on the slice being drawn on.
    pub three_d: bool,
    /// May overwrite other labels. When off, painting only fills
    /// background and erasing only removes `label`.
    pub overwrite: bool,
    /// Adaptive brush tolerance (mean ± k·σ).
    pub adaptive_k: f64,
    /// Label left behind when Shrink pulls a border back.
    pub shrink_fill: u16,
}

impl Default for EditSettings {
    fn default() -> Self {
        Self {
            tool: Tool::Navigate,
            label: rim::GM,
            erase: false,
            radius_mm: 1.5,
            three_d: false,
            overwrite: true,
            adaptive_k: 1.5,
            shrink_fill: rim::GM,
        }
    }
}

impl EditSettings {
    fn paint_label(&self) -> u16 {
        if self.erase { 0 } else { self.label }
    }

    /// Whether a voxel currently labelled `current` must not be changed.
    fn protected(&self, current: u16) -> bool {
        if self.overwrite {
            return false;
        }
        match self.tool {
            Tool::Paint(_) if self.erase => current != self.label,
            Tool::Paint(_) | Tool::Grow => current != 0 && current != self.label,
            _ => false,
        }
    }

    pub fn describe(&self) -> String {
        let action = if self.erase && matches!(self.tool, Tool::Paint(_)) {
            "erase"
        } else {
            "label"
        };
        format!(
            "tool   {}\n{action}  {}   r {:.1} mm   {}{}",
            self.tool.name(),
            self.label,
            self.radius_mm,
            if self.three_d { "3D" } else { "2D" },
            if self.overwrite { "" } else { "   keep others" },
        )
    }
}

/// Committed labels with a stroke's pending writes on top.
pub struct Overlay<'a> {
    pub(crate) base: &'a LabelVolume,
    pub(crate) pending: Option<&'a HashMap<Voxel, u16>>,
}

impl LabelSource for Overlay<'_> {
    fn dims(&self) -> Dims {
        self.base.dims()
    }

    fn label(&self, v: Voxel) -> u16 {
        self.pending
            .and_then(|p| p.get(&v).copied())
            .unwrap_or_else(|| self.base.get(v))
    }

    fn copy_brick(&self, c: BrickCoord, out: &mut [u16]) {
        self.base.copy_brick(c, out);
        if let Some(p) = self.pending {
            for (&v, &l) in p {
                if BrickCoord::of(v) == c {
                    out[BrickCoord::local_index(v)] = l;
                }
            }
        }
    }
}

pub(crate) struct Stroke {
    plane: Plane,
    pub(crate) pending: HashMap<Voxel, u16>,
    last: [f64; 3],
}

impl Viewer {
    pub(crate) fn stroke_begin(&mut self, layout: &Layout, x: f64, y: f64) -> bool {
        let Some((plane, w)) = self.world_at(layout, x, y) else {
            return false;
        };
        self.cancel_stroke();
        self.stroke = Some(Stroke {
            plane,
            pending: HashMap::new(),
            last: w,
        });
        self.dab(w);
        true
    }

    pub(crate) fn stroke_extend(&mut self, layout: &Layout, x: f64, y: f64) -> bool {
        let Some(stroke) = &self.stroke else {
            return false;
        };
        let Some((plane, w)) = self.world_at(layout, x, y) else {
            return false;
        };
        if plane != stroke.plane {
            return false;
        }
        // Space dabs so fast drags leave no gaps.
        let last = stroke.last;
        let d = [w[0] - last[0], w[1] - last[1], w[2] - last[2]];
        let dist = dot(d, d).sqrt();
        let spacing = (self.edit.radius_mm * 0.5).max(self.step * 0.5);
        let n = (dist / spacing).ceil().max(1.0) as usize;
        let mut changed = false;
        for i in 1..=n {
            let t = i as f64 / n as f64;
            changed |= self.dab([last[0] + d[0] * t, last[1] + d[1] * t, last[2] + d[2] * t]);
        }
        if let Some(s) = &mut self.stroke {
            s.last = w;
        }
        changed
    }

    pub(crate) fn stroke_end(&mut self) -> Option<StrokeOp> {
        let stroke = self.stroke.take()?;
        if stroke.pending.is_empty() {
            return None;
        }
        let mut writes: Vec<_> = stroke.pending.into_iter().collect();
        writes.sort_unstable_by_key(|(v, _)| (v[2], v[1], v[0]));
        let op = self.seg.commit(writes);
        self.outbox.push(op.clone());
        Some(op)
    }

    /// Drop a stroke in progress without committing it.
    pub fn cancel_stroke(&mut self) -> bool {
        let Some(stroke) = self.stroke.take() else {
            return false;
        };
        self.mark_dirty(stroke.pending.keys().map(|&v| BrickCoord::of(v)));
        true
    }

    pub fn undo(&mut self) -> bool {
        self.cancel_stroke();
        match self.seg.undo() {
            Some(op) => {
                self.outbox.push(op);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        self.cancel_stroke();
        match self.seg.redo() {
            Some(op) => {
                self.outbox.push(op);
                true
            }
            None => false,
        }
    }

    pub fn save_labels(&self, path: impl AsRef<Path>) -> Result<(), vb_core::nifti::NiftiError> {
        vb_core::nifti::write_volume(path, &self.seg.labels.to_dense())
    }

    /// Apply the active tool once at world point `w`. Returns whether the
    /// displayed labels changed.
    fn dab(&mut self, w: [f64; 3]) -> bool {
        let Some(stroke) = &self.stroke else {
            return false;
        };
        let Some(center) = self.voxel_at(w) else {
            return false;
        };
        let e = &self.edit;
        let spacing = self.image.spacing();
        let dims = self.image.dims();
        let r = e.radius_mm;

        let writes: Vec<(Voxel, u16)> = match e.tool {
            Tool::Navigate => return false,
            Tool::Paint(kind) => {
                let voxels = match kind {
                    BrushKind::Sphere => brush::sphere(center, r, spacing, dims),
                    BrushKind::Adaptive => AdaptiveBrush {
                        radius_mm: r,
                        sample_radius_mm: r.min(0.8),
                        k: e.adaptive_k,
                    }
                    .voxels(&*self.image, center),
                    BrushKind::Geodesic => GeodesicBrush {
                        radius_mm: r,
                        ..Default::default()
                    }
                    .voxels(&*self.image, center),
                };
                let l = e.paint_label();
                voxels.into_iter().map(|v| (v, l)).collect()
            }
            Tool::Grow | Tool::Shrink => {
                // Computed on committed labels, so sweeping the same spot
                // within one stroke moves the border exactly one voxel.
                let fill = if e.shrink_fill == e.label {
                    0
                } else {
                    e.shrink_fill
                };
                BoundaryNudge {
                    radius_mm: r,
                    label: e.label,
                    replace_with: fill,
                    direction: if e.tool == Tool::Grow {
                        Direction::Grow
                    } else {
                        Direction::Shrink
                    },
                    steps: 1,
                    protect: Vec::new(),
                }
                .writes(&self.seg.labels, spacing, center)
            }
        };

        // A voxel is on the slice if the renderer would show it there: its
        // centre, projected onto the slice plane, samples back to itself
        // (same nearest-neighbour rule as the shader). On oblique grids this
        // paints exactly the voxels visible in the pane.
        let n = normal(stroke.plane);
        let on_slice = |v: Voxel| {
            let p = self.image.affine().apply(v.map(|x| x as f64));
            let d = dot([p[0] - w[0], p[1] - w[1], p[2] - w[2]], n);
            self.voxel_at([p[0] - d * n[0], p[1] - d * n[1], p[2] - d * n[2]]) == Some(v)
        };
        let overlay = self.labels();
        let changes: Vec<(Voxel, u16)> = writes
            .into_iter()
            .filter(|&(v, l)| {
                let cur = overlay.label(v);
                cur != l && !e.protected(cur) && (e.three_d || on_slice(v))
            })
            .collect();

        if changes.is_empty() {
            return false;
        }
        self.mark_dirty(changes.iter().map(|&(v, _)| BrickCoord::of(v)));
        let stroke = self.stroke.as_mut().expect("checked above");
        stroke.pending.extend(changes);
        true
    }
}

const _: () = assert!(BRICK_SIZE == 32);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Button;
    use vb_core::synthetic::mp2rage_phantom;

    const W: u32 = 600;
    const H: u32 = 600;

    fn setup(tool: Tool) -> (Viewer, Layout, f64, f64) {
        let (img, lab) = mp2rage_phantom();
        let mut v = Viewer::new(img, Some(lab));
        v.edit.tool = tool;
        let l = Layout::new(W, H);
        let (_, r) = l.panes[0]; // axial
        (v, l, (r.x + r.w / 2) as f64, (r.y + r.h / 2) as f64)
    }

    fn painted(v: &Viewer, label: u16) -> Vec<Voxel> {
        let d = v.seg.labels.to_dense();
        let mut out = Vec::new();
        let [nx, ny, nz] = d.dims.0;
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    if d.get([i, j, k]) == label {
                        out.push([i, j, k]);
                    }
                }
            }
        }
        out
    }

    #[test]
    fn stroke_previews_then_commits_one_undoable_op() {
        let (mut v, l, x, y) = setup(Tool::Paint(BrushKind::Sphere));
        v.edit.label = 7;
        assert!(v.pointer_down(&l, x, y, Button::Primary));
        assert!(v.pointer_move(&l, x + 30.0, y, Some(Button::Primary)));
        let c = v.voxel_at(v.world_at(&l, x + 15.0, y).unwrap().1).unwrap();
        assert_eq!(v.labels().label(c), 7, "preview shows the stroke");
        assert_ne!(v.seg.labels.get(c), 7, "not committed yet");
        assert!(
            !v.take_label_updates().is_empty(),
            "preview bricks need upload"
        );

        let op = v.pointer_up().expect("committed");
        assert_eq!(v.seg.labels.get(c), 7);
        assert_eq!(v.take_outbox(), vec![op]);
        assert_eq!(v.seg.undo_depth(), 1);

        // 2D: every painted voxel is on the clicked axial slice. The phantom
        // grid is only rotated about z, so that means a single k.
        let ks: std::collections::BTreeSet<u32> = painted(&v, 7).iter().map(|p| p[2]).collect();
        assert_eq!(ks.len(), 1, "{ks:?}");

        assert!(v.undo());
        assert!(painted(&v, 7).is_empty());
        assert!(v.redo());
        assert_eq!(v.seg.labels.get(c), 7);
        assert_eq!(v.take_outbox().len(), 2, "undo and redo are broadcast too");
    }

    #[test]
    fn three_d_brush_spans_slices() {
        let (mut v, l, x, y) = setup(Tool::Paint(BrushKind::Sphere));
        v.edit.label = 7;
        v.edit.three_d = true;
        v.pointer_down(&l, x, y, Button::Primary);
        v.pointer_up();
        let ks: std::collections::BTreeSet<u32> = painted(&v, 7).iter().map(|p| p[2]).collect();
        assert!(ks.len() >= 3, "{ks:?}");
    }

    #[test]
    fn keep_others_leaves_existing_labels() {
        let (mut v, l, _, _) = setup(Tool::Paint(BrushKind::Sphere));
        // Click on a GM (label 3) voxel with a big brush.
        let (_, r) = l.panes[0];
        let view = v.view(Plane::Axial, r);
        // Just outside the GM shell, so the brush covers labelled and background voxels.
        let gm = v.image.affine().apply([48.0 + 0.88 * 40.0, 48.0, 40.0]);
        let (px, py) = view.world_to_pixel(gm);
        let (px, py) = (px + r.x as i64, py + r.y as i64);
        v.edit.label = 7;
        v.edit.radius_mm = 4.0;
        v.edit.overwrite = false;
        v.pointer_down(&l, px as f64, py as f64, Button::Primary);
        v.pointer_up();
        let (_, orig) = mp2rage_phantom();
        let p7 = painted(&v, 7);
        assert!(!p7.is_empty());
        assert!(
            p7.iter().all(|&p| orig.get(p) == 0),
            "only background was painted"
        );
        // ...although the brush did cover labelled voxels.
        let c = v.voxel_at(gm).unwrap();
        let covered = brush::sphere(c, 4.0, v.image.spacing(), v.image.dims());
        assert!(covered.iter().any(|&p| orig.get(p) != 0 && p[2] == c[2]));
    }

    #[test]
    fn adaptive_brush_in_the_ui_stays_in_tissue() {
        let (mut v, l, x, y) = setup(Tool::Paint(BrushKind::Adaptive));
        v.edit.label = 7;
        v.edit.radius_mm = 6.0;
        v.pointer_down(&l, x, y, Button::Primary); // centre of the WM core
        v.pointer_up();
        let p = painted(&v, 7);
        assert!(p.len() > 50);
        assert!(
            p.iter().all(|&q| v.image.value(q) > 2500.0),
            "no GM/CSF voxels"
        );
    }

    #[test]
    fn grow_moves_border_once_per_stroke() {
        let (mut v, l, _, _) = setup(Tool::Grow);
        v.edit.label = rim::WM_BORDER;
        v.edit.radius_mm = 3.0;
        // A point just outside the WM border (in GM), on the axial pane.
        let (_, r) = l.panes[0];
        let view = v.view(Plane::Axial, r);
        let p = v.image.affine().apply([48.0 + 0.62 * 40.0, 48.0, 40.0]);
        let (px, py) = view.world_to_pixel(p);
        let (px, py) = (px + r.x as i64, py + r.y as i64);
        let before = painted(&v, rim::WM_BORDER).len();
        v.pointer_down(&l, px as f64, py as f64, Button::Primary);
        for _ in 0..5 {
            v.pointer_move(&l, px as f64 + 1.0, py as f64, Some(Button::Primary));
            v.pointer_move(&l, px as f64, py as f64, Some(Button::Primary));
        }
        let op = v.pointer_up().expect("border moved");
        let grown = painted(&v, rim::WM_BORDER).len() - before;
        assert_eq!(grown, op.writes.len());
        // Every new border voxel touches the old border: moved one voxel only.
        let (_, orig) = mp2rage_phantom();
        for (q, _) in &op.writes {
            let touches = [
                [1i64, 0, 0],
                [-1, 0, 0],
                [0, 1, 0],
                [0, -1, 0],
                [0, 0, 1],
                [0, 0, -1],
            ]
            .iter()
            .any(|d| {
                let n = [q[0] as i64 + d[0], q[1] as i64 + d[1], q[2] as i64 + d[2]];
                orig.get(n.map(|x| x as u32)) == rim::WM_BORDER
            });
            assert!(touches, "{q:?} is more than one voxel from the old border");
        }
    }

    #[test]
    fn cancel_and_navigate() {
        let (mut v, l, x, y) = setup(Tool::Paint(BrushKind::Sphere));
        v.edit.label = 9;
        v.pointer_down(&l, x, y, Button::Primary);
        assert!(v.cancel_stroke());
        assert!(v.pointer_up().is_none());
        assert!(painted(&v, 9).is_empty());
        // Secondary button moves the crosshair even while painting.
        let before = v.cursor;
        v.pointer_down(&l, x + 20.0, y, Button::Secondary);
        assert_ne!(v.cursor, before);
        assert!(v.pointer_up().is_none());
    }

    #[test]
    fn preview_and_brush_outline_are_rendered() {
        let (mut v, l, x, y) = setup(Tool::Paint(BrushKind::Sphere));
        v.edit.label = 7;
        v.label_opacity = 1.0;
        let before = v.compose_cpu(W, H);
        v.pointer_down(&l, x, y, Button::Primary);
        let during = v.compose_cpu(W, H);
        let px = during.pixel(x as u32, y as u32);
        assert_ne!(px, before.pixel(x as u32, y as u32));
        // The outline ring is drawn radius pixels from the pointer.
        let (_, r) = l.panes[0];
        let rad = v.edit.radius_mm / v.view(Plane::Axial, r).mm_per_pixel;
        let ring = during.pixel((x + rad).round() as u32, y as u32);
        assert_eq!(&ring[..3], &BRUSH_RING_FOR_TEST);
    }

    const BRUSH_RING_FOR_TEST: [u8; 3] = [120, 220, 255];
}
