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
use vb_seg::fill::{FillResult, FillScope, flood};
use vb_seg::geodesic::GeodesicBrush;
use vb_seg::{LabelVolume, StrokeOp};

use crate::layout::Layout;
use crate::viewer::{Viewer, dot};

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
    /// Flood the clicked label's connected region (on the slice, or in 3D).
    Fill,
    /// Draw an outline; its inside is filled on the voxel slice.
    Lasso,
}

/// Largest region a 3D fill may change (larger ones almost always leak).
pub const FILL_LIMIT_3D: usize = 1 << 24;

/// Modifier keys held when the pointer was pressed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    /// Brush: straight line from where the last stroke ended.
    pub shift: bool,
    /// Pick the label under the pointer.
    pub alt: bool,
}

impl Tool {
    pub const ALL: [Tool; 8] = [
        Tool::Navigate,
        Tool::Paint(BrushKind::Sphere),
        Tool::Paint(BrushKind::Adaptive),
        Tool::Paint(BrushKind::Geodesic),
        Tool::Grow,
        Tool::Shrink,
        Tool::Fill,
        Tool::Lasso,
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
            Tool::Fill => "fill",
            Tool::Lasso => "lasso",
        }
    }

    /// Whether the tool has a radius (and shows a brush outline).
    pub fn uses_brush(self) -> bool {
        !matches!(self, Tool::Navigate | Tool::Fill | Tool::Lasso)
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
    /// Largest region a 3D fill may change.
    pub fill_limit_3d: usize,
    /// Only paint voxels whose intensity lies in this range (erasing is
    /// not restricted).
    pub intensity: Option<(f32, f32)>,
    /// In 3D the brush paints only a skin under the surface (DEPTH SKIN,
    /// board I3DDraw3D 09 A), else the whole ball.
    pub skin_3d: bool,
    /// The lasso in 3D reaches through everything inside it (THROUGH ALL,
    /// board I3DDraw3D 09 B), else only the first structure seen.
    pub through_all: bool,
}

/// How deep SKIN reaches under the surface, mm.
pub const SKIN_MM: f64 = 2.0;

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
            fill_limit_3d: FILL_LIMIT_3D,
            intensity: None,
            skin_3d: true,
            through_all: false,
        }
    }
}

impl EditSettings {
    /// The label tools write: `label`, or 0 when erasing.
    pub fn paint_label_value(&self) -> u16 {
        self.paint_label()
    }

    fn paint_label(&self) -> u16 {
        if self.erase { 0 } else { self.label }
    }

    /// Whether a voxel currently labelled `current` must not be changed.
    fn protected(&self, current: u16) -> bool {
        if self.overwrite {
            return false;
        }
        match self.tool {
            Tool::Paint(_) | Tool::Fill | Tool::Lasso if self.erase => current != self.label,
            Tool::Paint(_) | Tool::Fill | Tool::Lasso | Tool::Grow => {
                current != 0 && current != self.label
            }
            _ => false,
        }
    }

    pub fn describe(&self) -> String {
        let action = if self.erase && matches!(self.tool, Tool::Paint(_) | Tool::Fill | Tool::Lasso)
        {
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

/// A stroke's writes while the button is held, kept by brick: a voxel's
/// look-up and a brick's copy for the GPU cost the same however long the
/// stroke is.
#[derive(Default)]
pub(crate) struct Pending {
    bricks: HashMap<BrickCoord, PendingBrick, std::hash::BuildHasherDefault<vb_seg::labels::VoxelHasher>>,
    len: usize,
}

struct PendingBrick {
    /// One bit a voxel: written in this stroke.
    set: Box<[u64; BRICK_VOXELS / 64]>,
    labels: Box<[u16; BRICK_VOXELS]>,
    /// Written since the last [`Pending::take_fresh`] (ink for others).
    fresh: bool,
}

/// Collaborators' strokes in progress, by author: per brick, `label + 1`
/// where the stroke wrote, 0 elsewhere (see `vb_sync::InkWire`).
pub type Ink = std::collections::BTreeMap<u32, HashMap<BrickCoord, Box<[u16]>>>;

const BRICK_VOXELS: usize = vb_core::BRICK_VOXELS;

impl Pending {
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn get(&self, v: &Voxel) -> Option<u16> {
        let b = self.bricks.get(&BrickCoord::of(*v))?;
        let i = BrickCoord::local_index(*v);
        (b.set[i / 64] >> (i % 64) & 1 == 1).then(|| b.labels[i])
    }

    pub(crate) fn insert(&mut self, v: Voxel, l: u16) {
        let b = self.bricks.entry(BrickCoord::of(v)).or_insert_with(|| PendingBrick {
            set: Box::new([0; BRICK_VOXELS / 64]),
            labels: Box::new([0; BRICK_VOXELS]),
            fresh: true,
        });
        b.fresh = true;
        let i = BrickCoord::local_index(v);
        let bit = 1u64 << (i % 64);
        if b.set[i / 64] & bit == 0 {
            b.set[i / 64] |= bit;
            self.len += 1;
        }
        b.labels[i] = l;
    }

    pub(crate) fn extend(&mut self, writes: impl IntoIterator<Item = (Voxel, u16)>) {
        for (v, l) in writes {
            self.insert(v, l);
        }
    }

    /// The bricks written to.
    pub(crate) fn bricks(&self) -> impl Iterator<Item = BrickCoord> + '_ {
        self.bricks.keys().copied()
    }

    /// The bricks written to since the last call, each whole: `label + 1`
    /// where this stroke wrote, 0 elsewhere.
    pub(crate) fn take_fresh(&mut self) -> Vec<(BrickCoord, Vec<u16>)> {
        let mut out = Vec::new();
        for (c, b) in &mut self.bricks {
            if !std::mem::take(&mut b.fresh) {
                continue;
            }
            let mut ink = vec![0u16; BRICK_VOXELS];
            for (w, &word) in b.set.iter().enumerate() {
                let mut m = word;
                while m != 0 {
                    let i = w * 64 + m.trailing_zeros() as usize;
                    ink[i] = b.labels[i].saturating_add(1);
                    m &= m - 1;
                }
            }
            out.push((*c, ink));
        }
        out
    }

    /// Lay this stroke over a copy of brick `c`.
    fn overlay(&self, c: BrickCoord, out: &mut [u16]) {
        let Some(b) = self.bricks.get(&c) else {
            return;
        };
        for (w, &word) in b.set.iter().enumerate() {
            let mut m = word;
            while m != 0 {
                let i = w * 64 + m.trailing_zeros() as usize;
                out[i] = b.labels[i];
                m &= m - 1;
            }
        }
    }

    /// Every write, in z, y, x order.
    pub(crate) fn into_writes(self) -> Vec<(Voxel, u16)> {
        let mut out = Vec::with_capacity(self.len);
        // Brick by brick in a fixed order, x fastest inside: sorting tens
        // of millions of voxels of a big 3D stroke took half a second.
        let mut bricks: Vec<_> = self.bricks.into_iter().collect();
        bricks.sort_unstable_by_key(|(c, _)| (c.0[2], c.0[1], c.0[0]));
        for (c, b) in bricks {
            let o = c.origin();
            for (w, &word) in b.set.iter().enumerate() {
                let mut m = word;
                while m != 0 {
                    let i = w * 64 + m.trailing_zeros() as usize;
                    let s = BRICK_SIZE as usize;
                    let v = [o[0] + (i % s) as u32, o[1] + (i / s % s) as u32, o[2] + (i / (s * s)) as u32];
                    out.push((v, b.labels[i]));
                    m &= m - 1;
                }
            }
        }
        out
    }
}

/// Committed labels with a stroke's pending writes on top.
/// Collaborators' strokes in progress lie between the two.
pub struct Overlay<'a> {
    pub(crate) base: &'a LabelVolume,
    pub(crate) pending: Option<&'a Pending>,
    pub(crate) ink: &'a Ink,
}

impl Overlay<'_> {
    fn ink_at(&self, v: Voxel) -> Option<u16> {
        let (c, i) = (BrickCoord::of(v), BrickCoord::local_index(v));
        self.ink
            .values()
            .filter_map(|m| m.get(&c))
            .map(|b| b[i])
            .find(|&x| x != 0)
            .map(|x| x - 1)
    }
}

impl LabelSource for Overlay<'_> {
    fn dims(&self) -> Dims {
        self.base.dims()
    }

    fn label(&self, v: Voxel) -> u16 {
        self.pending
            .and_then(|p| p.get(&v))
            .or_else(|| self.ink_at(v))
            .unwrap_or_else(|| self.base.get(v))
    }

    fn copy_brick(&self, c: BrickCoord, out: &mut [u16]) {
        self.base.copy_brick(c, out);
        for b in self.ink.values().filter_map(|m| m.get(&c)) {
            for (o, &x) in out.iter_mut().zip(b.iter()) {
                if x != 0 {
                    *o = x - 1;
                }
            }
        }
        if let Some(p) = self.pending {
            p.overlay(c, out);
        }
    }

    fn known_empty(&self, c: BrickCoord) -> bool {
        self.base.known_empty(c)
            && self.pending.is_none_or(|p| !p.bricks.contains_key(&c))
            && self.ink.values().all(|m| !m.contains_key(&c))
    }
}

pub(crate) struct Stroke {
    plane: Plane,
    pub(crate) pending: Pending,
    last: [f64; 3],
    /// Drawn in 3D on a surface (board I3DDraw3D 09 A): the unit
    /// direction towards the eye. The brush is a ball there; SKIN keeps
    /// the layer just under the surface.
    toward: Option<[f64; 3]>,
}

impl Viewer {
    pub(crate) fn stroke_begin(&mut self, layout: &Layout, x: f64, y: f64) -> bool {
        let Some((plane, w)) = self.world_at(layout, x, y) else {
            return false;
        };
        self.cancel_stroke();
        self.stroke = Some(Stroke {
            plane,
            pending: Pending::default(),
            last: w,
            toward: None,
        });
        self.dab(w);
        true
    }

    /// Begin a brush stroke on a 3D surface at world `w`, `toward` the eye
    /// (board I3DDraw3D 09 A): into the current segmentation and label,
    /// one undo with the slices'.
    pub fn stroke_begin_3d(&mut self, w: [f64; 3], toward: [f64; 3]) -> bool {
        if !matches!(self.edit.tool, Tool::Paint(_)) {
            return false;
        }
        self.cancel_stroke();
        self.stroke = Some(Stroke {
            plane: Plane::Axial,
            pending: Pending::default(),
            last: w,
            toward: Some(toward),
        });
        // The crosshair follows the brush; the slices turn there.
        self.cursor = w;
        self.dab(w)
    }

    /// One stroke through world points on `plane`'s slices, with the
    /// current tool, label and radius, as the pen draws it from one press
    /// to its release (`voxelbase ctl stroke`, `line`, `fill`, `grow`).
    /// Returns the op when anything changed.
    pub fn stroke_world(&mut self, plane: Plane, points: &[[f64; 3]]) -> Option<StrokeOp> {
        let (&first, rest) = points.split_first()?;
        self.cancel_stroke();
        self.stroke = Some(Stroke {
            plane,
            pending: Pending::default(),
            last: first,
            toward: None,
        });
        self.dab(first);
        for &w in rest {
            self.sweep(w);
        }
        self.stroke_end()
    }

    /// The segmentation's label at world `w`, if inside the image.
    pub fn label_at(&self, w: [f64; 3]) -> Option<u16> {
        self.voxel_at(w).map(|v| self.seg.labels.get(v))
    }

    /// Carry a 3D stroke on to `w`.
    pub fn stroke_extend_3d(&mut self, w: [f64; 3], toward: [f64; 3]) -> bool {
        match &mut self.stroke {
            Some(s) if s.toward.is_some() => s.toward = Some(toward),
            _ => return false,
        }
        self.cursor = w;
        self.sweep(w)
    }

    pub(crate) fn stroke_extend(&mut self, layout: &Layout, x: f64, y: f64) -> bool {
        let Some(stroke) = &self.stroke else {
            return false;
        };
        let Some((plane, w)) = self.world_at(layout, x, y) else {
            return false;
        };
        if plane != stroke.plane || self.edit.tool == Tool::Fill {
            return false;
        }
        self.sweep(w)
    }

    /// Dab along the segment from the stroke's last point to `w`.
    fn sweep(&mut self, w: [f64; 3]) -> bool {
        let Some(stroke) = &self.stroke else {
            return false;
        };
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
        if matches!(self.edit.tool, Tool::Paint(_)) {
            self.line_from = Some((stroke.plane, stroke.last));
        }
        if stroke.pending.is_empty() {
            return None;
        }
        let writes = stroke.pending.into_writes();
        let op = self.seg.commit(writes);
        self.surface_rois.seg_painted = Some(std::time::Instant::now());
        self.outbox.push(op.clone());
        Some(op)
    }

    /// Set `voxels` to `label` as one undoable edit (board Pointer 05′:
    /// a region copied from an atlas into the user's segmentation). The
    /// pen's rules hold: locked labels, and with KEEP OTHERS other labels,
    /// are left. Returns the op and how many voxels were left.
    pub fn write_region(&mut self, voxels: Vec<Voxel>, label: u16) -> (Option<StrokeOp>, usize) {
        self.cancel_stroke();
        let mut left = 0;
        let mut writes: Vec<(Voxel, u16)> = Vec::with_capacity(voxels.len());
        for v in voxels {
            let current = self.seg.labels.get(v);
            if current == label {
                continue;
            }
            if (!self.edit.overwrite && current != 0) || self.seg.table.is_locked(current) {
                left += 1;
                continue;
            }
            writes.push((v, label));
        }
        writes.sort_unstable_by_key(|(v, _)| (v[2], v[1], v[0]));
        writes.dedup();
        if writes.is_empty() {
            return (None, left);
        }
        let bricks: Vec<BrickCoord> = writes.iter().map(|(v, _)| BrickCoord::of(*v)).collect();
        let op = self.seg.commit(writes);
        self.surface_rois.seg_painted = Some(std::time::Instant::now());
        self.mark_dirty(bricks);
        self.outbox.push(op.clone());
        (Some(op), left)
    }

    /// Drop a stroke in progress without committing it.
    pub fn cancel_stroke(&mut self) -> bool {
        if self.lasso.take().is_some() {
            return true;
        }
        let Some(stroke) = self.stroke.take() else {
            return false;
        };
        let bricks: Vec<BrickCoord> = stroke.pending.bricks().collect();
        self.mark_dirty(bricks);
        true
    }

    pub fn undo(&mut self) -> bool {
        self.cancel_stroke();
        // A region drawn on a surface after the last stroke comes back
        // first (board I3DFlatmap 02).
        if self.roi_undo_first() {
            return self.undo_surface_roi();
        }
        match self.seg.undo() {
            Some(op) => {
                self.note_revert(&op, false);
                self.outbox.push(op);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        self.cancel_stroke();
        if self.roi_redo_first() {
            return self.redo_surface_roi();
        }
        match self.seg.redo() {
            Some(op) => {
                self.note_revert(&op, true);
                self.outbox.push(op);
                true
            }
            None => false,
        }
    }

    /// Record which panes an undo or redo changed: those whose current
    /// slice (through the crosshair) holds one of its voxels.
    fn note_revert(&mut self, op: &StrokeOp, redo: bool) {
        let mut panes = [false; 3];
        if let Some(c) = self.cursor_voxel() {
            for (k, plane) in [Plane::Axial, Plane::Coronal, Plane::Sagittal]
                .into_iter()
                .enumerate()
            {
                let a = self.slice_axis(plane);
                panes[k] = op.writes.iter().any(|(v, _)| v[a] == c[a]);
            }
        }
        self.reverted = (self.reverted.0 + 1, panes, redo);
    }

    /// The voxel axis most perpendicular to `plane` (2D fills stay on that
    /// voxel slice; on oblique grids it is the closest one to the view).
    pub(crate) fn slice_axis(&self, plane: Plane) -> usize {
        let m = self.image.affine().0;
        let n = self.plane_normal(plane);
        (0..3)
            .max_by(|&a, &b| {
                let score = |a: usize| {
                    let col = [m[0][a], m[1][a], m[2][a]];
                    dot(col, n).abs() / dot(col, col).sqrt()
                };
                score(a).total_cmp(&score(b))
            })
            .unwrap()
    }

    /// Straight brush line from where the last stroke ended (same pane) to
    /// pointer `(x, y)`; committed on pointer up like any stroke.
    pub fn line_to(&mut self, layout: &Layout, x: f64, y: f64) -> bool {
        let Some((plane, w)) = self.world_at(layout, x, y) else {
            return false;
        };
        let Some((from_plane, from)) = self.line_from else {
            return false;
        };
        if from_plane != plane || !matches!(self.edit.tool, Tool::Paint(_)) {
            return false;
        }
        self.cancel_stroke();
        self.stroke = Some(Stroke {
            plane,
            pending: Pending::default(),
            last: from,
            toward: None,
        });
        self.dab(from);
        self.sweep(w);
        true
    }

    /// Make the label under pointer `(x, y)` the active one.
    pub fn pick_label(&mut self, layout: &Layout, x: f64, y: f64) -> bool {
        let Some(v) = self
            .world_at(layout, x, y)
            .and_then(|(_, w)| self.voxel_at(w))
        else {
            return false;
        };
        let l = self.labels().label(v);
        if l == 0 {
            self.edit.erase = true;
        } else {
            self.edit.label = l;
            self.edit.erase = false;
        }
        true
    }

    /// Save the labels in the space their source said (`forms`, issue #14).
    pub fn save_labels(
        &self,
        path: impl AsRef<Path>,
        forms: vb_core::nifti::Forms,
    ) -> Result<(), vb_core::nifti::NiftiError> {
        vb_core::nifti::write_volume_in(path, &self.seg.labels.to_dense(), forms)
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
            Tool::Navigate | Tool::Lasso => return false,
            Tool::Fill => {
                let l = e.paint_label();
                let current = self.seg.labels.get(center);
                if current == l || e.protected(current) || self.seg.table.is_locked(current) {
                    return false;
                }
                let (scope, limit) = if e.three_d {
                    (FillScope::Volume, e.fill_limit_3d)
                } else {
                    (
                        FillScope::Slice {
                            axis: self.slice_axis(stroke.plane),
                        },
                        usize::MAX,
                    )
                };
                match flood(&self.seg.labels, center, scope, limit) {
                    FillResult::Region(r) => {
                        let window = if l == 0 { None } else { e.intensity };
                        if window.is_some() {
                            vb_core::prefetch_around(&*self.image, r.iter().copied());
                        }
                        let changes: Vec<_> = r
                            .into_iter()
                            .filter(|&v| {
                                window
                                    .is_none_or(|(lo, hi)| (lo..=hi).contains(&self.image.value(v)))
                            })
                            .map(|v| (v, l))
                            .collect();
                        self.notice = None;
                        self.mark_dirty(changes.iter().map(|&(v, _)| BrickCoord::of(v)));
                        self.stroke
                            .as_mut()
                            .expect("checked above")
                            .pending
                            .extend(changes);
                        return true;
                    }
                    FillResult::TooLarge => {
                        self.notice = Some(format!(
                            "fill stopped: region larger than {} voxels (the boundary leaks?)",
                            e.fill_limit_3d
                        ));
                        return false;
                    }
                    FillResult::Outside => return false,
                }
            }
            Tool::Paint(kind) => {
                // On a slice only the disc where the ball meets it can be
                // written: take that, not the whole ball (a 15 mm ball on
                // 0.2 mm voxels is 2 M voxels a dab, its disc 18 k).
                let flat = !e.three_d && stroke.toward.is_none();
                // The adaptive and geodesic brushes spread in the slice
                // only, on a slice (the ball's other voxels were thrown
                // away after; through them a region could reach parts of
                // the slice it does not touch there).
                let n = self.plane_normal(stroke.plane);
                let on_slice = |v: Voxel| self.on_plane(n, w, v);
                let voxels = match kind {
                    BrushKind::Sphere if flat => self.slice_disc(stroke.plane, w, center, r),
                    BrushKind::Sphere => brush::sphere(center, r, spacing, dims),
                    BrushKind::Adaptive => AdaptiveBrush {
                        radius_mm: r,
                        sample_radius_mm: r.min(0.8),
                        k: e.adaptive_k,
                    }
                    .voxels_within(&*self.image, center, flat.then_some(&on_slice as &dyn Fn(Voxel) -> bool)),
                    BrushKind::Geodesic if flat => GeodesicBrush {
                        radius_mm: r,
                        ..Default::default()
                    }
                    .voxels_within(&*self.image, center, &on_slice),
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
        let n = self.plane_normal(stroke.plane);
        let on_slice = |v: Voxel| self.on_plane(n, w, v);
        // In 3D: the whole ball, or (SKIN) the voxels at most SKIN_MM
        // under the surface point, measured towards the eye.
        let toward = stroke.toward;
        let affine = self.image.affine();
        let in_skin = |v: Voxel| {
            let Some(t) = toward else { return true };
            if !e.skin_3d {
                return true;
            }
            let p = affine.apply([f64::from(v[0]), f64::from(v[1]), f64::from(v[2])]);
            let d = dot([p[0] - w[0], p[1] - w[1], p[2] - w[2]], t);
            (-SKIN_MM..=0.5).contains(&d)
        };
        let three_d = e.three_d || toward.is_some();
        if e.intensity.is_some() {
            vb_core::prefetch_around(&*self.image, writes.iter().map(|&(v, _)| v));
        }
        let overlay = self.labels();
        let table = &self.seg.table;
        let changes: Vec<(Voxel, u16)> = writes
            .into_iter()
            .filter(|&(v, l)| {
                let cur = overlay.label(v);
                cur != l
                    && !e.protected(cur)
                    && !table.is_locked(cur)
                    && (l == 0
                        || e.intensity
                            .is_none_or(|(lo, hi)| (lo..=hi).contains(&self.image.value(v))))
                    && (three_d || on_slice(v))
                    && in_skin(v)
            })
            .collect();

        if changes.is_empty() {
            return false;
        }
        // Each brick once (a dab is many voxels in few bricks).
        let mut bricks: Vec<BrickCoord> = changes.iter().map(|&(v, _)| BrickCoord::of(v)).collect();
        bricks.sort_unstable_by_key(|b| b.0);
        bricks.dedup();
        self.mark_dirty(bricks);
        let stroke = self.stroke.as_mut().expect("checked above");
        stroke.pending.extend(changes);
        true
    }

    /// The voxels of the ball of `radius_mm` about `center` that may lie
    /// on the slice through `w` of `plane`: in each column along the
    /// slice axis, the few voxels about where the plane crosses it. The
    /// caller still keeps only those the slice shows.
    fn slice_disc(&self, plane: Plane, w: [f64; 3], center: Voxel, radius_mm: f64) -> Vec<Voxel> {
        let a = self.slice_axis(plane);
        let n = self.plane_normal(plane);
        let affine = self.image.affine();
        let o = affine.apply([0.0; 3]);
        // The plane in voxel space: g · v = s.
        let g: [f64; 3] = std::array::from_fn(|k| {
            let mut e = [0.0; 3];
            e[k] = 1.0;
            let p = affine.apply(e);
            dot([p[0] - o[0], p[1] - o[1], p[2] - o[2]], n)
        });
        let s = dot([w[0] - o[0], w[1] - o[1], w[2] - o[2]], n);
        if g[a].abs() < 1e-9 {
            return brush::sphere(center, radius_mm, self.image.spacing(), self.image.dims());
        }
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        let spacing = self.image.spacing();
        let dims = self.image.dims();
        let half = spacing.map(|sp| (radius_mm / sp).floor() as i64);
        let r2 = radius_mm * radius_mm;
        let cv = center.map(i64::from);
        let mut out = Vec::new();
        for dc in -half[c]..=half[c] {
            for db in -half[b]..=half[b] {
                let mut v = cv;
                v[b] += db;
                v[c] += dc;
                let at = (s - g[b] * v[b] as f64 - g[c] * v[c] as f64) / g[a];
                let k0 = at.round() as i64;
                for k in (k0 - 2).max(cv[a] - half[a])..=(k0 + 2).min(cv[a] + half[a]) {
                    v[a] = k;
                    let d2: f64 = (0..3).map(|x| ((v[x] - cv[x]) as f64 * spacing[x]).powi(2)).sum();
                    if d2 <= r2 && dims.contains(v) {
                        out.push(v.map(|x| x as u32));
                    }
                }
            }
        }
        out
    }
}

const _: () = assert!(BRICK_SIZE == 32);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Button;
    use vb_core::synthetic::mp2rage_phantom;

    const W: u32 = 1200;
    const H: u32 = 900;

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

        // The crosshair on a painted voxel: the axial pane shows the change.
        v.cursor = v.image.affine().apply(c.map(f64::from));
        assert!(v.undo());
        assert!(painted(&v, 7).is_empty());
        assert_eq!(v.reverted.0, 1);
        assert!(v.reverted.1[0] && !v.reverted.2, "{:?}", v.reverted);
        assert!(v.redo());
        assert_eq!(v.reverted.0, 2);
        assert!(v.reverted.2);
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

    /// A pane point right of `(x, y)` on a voxel labelled `label`.
    fn on_label(v: &Viewer, l: &Layout, x: f64, y: f64, label: u16) -> (f64, f64) {
        (0..200)
            .map(|d| (x + d as f64, y))
            .find(|&(px, py)| {
                v.world_at(l, px, py)
                    .and_then(|(_, w)| v.voxel_at(w))
                    .is_some_and(|c| v.seg.labels.get(c) == label)
            })
            .expect("label on the row")
    }

    /// Voxels (dense) where the label differs between two snapshots.
    fn changed(before: &[u16], v: &Viewer) -> Vec<usize> {
        let after = v.seg.labels.to_dense().data;
        (0..after.len())
            .filter(|&i| after[i] != before[i])
            .collect()
    }

    #[test]
    fn fill_floods_the_connected_region_on_the_slice() {
        let (mut v, l, x, y) = setup(Tool::Fill);
        let (x, y) = on_label(&v, &l, x, y, rim::GM);
        let seed = v.voxel_at(v.world_at(&l, x, y).unwrap().1).unwrap();
        let target = v.seg.labels.get(seed);
        v.edit.label = 7;
        assert!(v.pointer_down(&l, x, y, Button::Primary));
        assert!(
            !v.pointer_move(&l, x + 40.0, y, Some(Button::Primary)),
            "dragging does not refill"
        );
        let op = v.pointer_up().expect("filled");
        assert!(op.writes.len() > 20);
        assert!(
            op.writes
                .iter()
                .all(|&(w, lab)| lab == 7 && w[2] == seed[2]),
            "one voxel slice"
        );
        assert_eq!(v.seg.undo_depth(), 1, "one undo step");
        // Region is closed: no in-plane face neighbour still has the old label.
        let filled: std::collections::HashSet<Voxel> = op.writes.iter().map(|w| w.0).collect();
        let dims = v.seg.labels.dims();
        for p in &filled {
            for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let n = [p[0] as i64 + dx, p[1] as i64 + dy, p[2] as i64];
                if dims.contains(n) {
                    assert_ne!(
                        v.seg.labels.get(n.map(|c| c as u32)),
                        target,
                        "leftover next to {p:?}"
                    );
                }
            }
        }
        assert!(v.undo());
        assert_eq!(v.seg.labels.get(seed), target);
    }

    #[test]
    fn three_d_fill_spans_slices() {
        let (mut v, l, x, y) = setup(Tool::Fill);
        let (x, y) = on_label(&v, &l, x, y, rim::GM);
        v.edit.label = 7;
        v.edit.three_d = true;
        v.pointer_down(&l, x, y, Button::Primary);
        let op = v.pointer_up().unwrap();
        let ks: std::collections::BTreeSet<u32> = op.writes.iter().map(|w| w.0[2]).collect();
        assert!(ks.len() > 3, "{ks:?}");
    }

    #[test]
    fn a_leaking_3d_fill_is_refused_with_a_notice() {
        let (mut v, l, x, y) = setup(Tool::Fill);
        v.edit.label = 7;
        v.edit.three_d = true;
        v.edit.fill_limit_3d = 50;
        let before = v.seg.labels.to_dense().data;
        v.pointer_down(&l, x, y, Button::Primary);
        assert!(v.pointer_up().is_none());
        assert!(changed(&before, &v).is_empty());
        assert!(v.notice.as_deref().unwrap().contains("fill stopped"));
        // A fill that fits clears the notice.
        v.edit.three_d = false;
        v.pointer_down(&l, x, y, Button::Primary);
        assert!(v.pointer_up().is_some());
        assert!(v.notice.is_none());
    }

    #[test]
    fn filling_with_the_same_label_does_nothing() {
        let (mut v, l, x, y) = setup(Tool::Fill);
        let seed = v.voxel_at(v.world_at(&l, x, y).unwrap().1).unwrap();
        v.edit.label = v.seg.labels.get(seed);
        v.pointer_down(&l, x, y, Button::Primary);
        assert!(v.pointer_up().is_none());
        assert!(v.take_outbox().is_empty());
    }

    #[test]
    fn fill_respects_keep_others_and_erases() {
        let (mut v, l, x, y) = setup(Tool::Fill);
        let (x, y) = on_label(&v, &l, x, y, rim::GM);
        let seed = v.voxel_at(v.world_at(&l, x, y).unwrap().1).unwrap();
        let target = v.seg.labels.get(seed);
        v.edit.label = 7;
        v.edit.overwrite = false;
        v.pointer_down(&l, x, y, Button::Primary);
        assert!(v.pointer_up().is_none(), "another label is protected");

        // Erasing the seed's own label is allowed even when keeping others.
        v.edit.label = target;
        v.edit.erase = true;
        v.pointer_down(&l, x, y, Button::Primary);
        let op = v.pointer_up().unwrap();
        assert!(op.writes.iter().all(|&(_, lab)| lab == 0));
        assert_eq!(v.seg.labels.get(seed), 0);
    }

    #[test]
    fn shift_click_draws_a_straight_line_from_the_last_stroke() {
        let (mut v, l, x, y) = setup(Tool::Paint(BrushKind::Sphere));
        v.edit.label = 7;
        v.edit.radius_mm = 1.0;
        let shift = crate::Mods {
            shift: true,
            alt: false,
        };
        // No earlier stroke: shift-click is an ordinary dab.
        v.pointer_down_with(&l, x - 60.0, y, Button::Primary, shift);
        let first = v.pointer_up().unwrap();
        let line = {
            v.pointer_down_with(&l, x + 60.0, y, Button::Primary, shift);
            v.pointer_up().unwrap()
        };
        assert!(
            line.writes.len() > 3 * first.writes.len(),
            "{} vs {}",
            line.writes.len(),
            first.writes.len()
        );
        for t in [-30.0, 0.0, 30.0] {
            let c = v.voxel_at(v.world_at(&l, x + t, y).unwrap().1).unwrap();
            assert_eq!(v.seg.labels.get(c), 7, "gap at {t}");
        }
        // A pixel off the line is untouched.
        let off = v.voxel_at(v.world_at(&l, x, y + 30.0).unwrap().1).unwrap();
        assert_ne!(v.seg.labels.get(off), 7);
    }

    #[test]
    fn a_line_needs_the_same_pane_and_a_brush() {
        let (mut v, l, x, y) = setup(Tool::Paint(BrushKind::Sphere));
        v.edit.label = 7;
        v.edit.radius_mm = 0.5;
        v.pointer_down(&l, x, y, Button::Primary);
        v.pointer_up();
        let (_, co) = l.panes[1];
        assert!(
            !v.line_to(&l, (co.x + co.w / 2) as f64, (co.y + co.h / 2) as f64),
            "other pane"
        );
        v.edit.tool = Tool::Grow;
        assert!(!v.line_to(&l, x + 30.0, y), "not a brush");
        // Grow strokes do not move the line's start point.
        v.pointer_down(&l, x + 80.0, y, Button::Primary);
        v.pointer_up();
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        assert!(v.line_to(&l, x + 20.0, y));
        let op = v.pointer_up().unwrap();
        let start = v.voxel_at(v.world_at(&l, x + 10.0, y).unwrap().1).unwrap();
        assert!(op.writes.iter().any(|w| w.0 == start) || v.seg.labels.get(start) == 7);
    }

    #[test]
    fn alt_click_picks_the_label_under_the_pointer() {
        let (mut v, l, x, y) = setup(Tool::Paint(BrushKind::Sphere));
        let (x, y) = on_label(&v, &l, x, y, rim::GM);
        let seed = v.voxel_at(v.world_at(&l, x, y).unwrap().1).unwrap();
        let alt = crate::Mods {
            shift: false,
            alt: true,
        };
        v.edit.label = 9;
        v.edit.erase = true;
        assert!(v.pointer_down_with(&l, x, y, Button::Primary, alt));
        assert_eq!((v.edit.label, v.edit.erase), (rim::GM, false));
        assert_eq!(v.seg.labels.get(seed), rim::GM);
        assert!(v.pointer_up().is_none(), "picking paints nothing");
        // An unlabelled voxel picks the eraser.
        let (bx, by) = on_label(&v, &l, x - 200.0, y, 0);
        assert!(v.pointer_down_with(&l, bx, by, Button::Primary, alt));
        assert!(v.edit.erase);
    }

    #[test]
    fn tools_cycle_through_fill_and_fill_has_no_outline() {
        let mut t = Tool::Navigate;
        let mut seen = Vec::new();
        for _ in 0..Tool::ALL.len() {
            t = t.next();
            seen.push(t);
        }
        assert_eq!(t, Tool::Navigate);
        assert!(seen.contains(&Tool::Fill));
        assert!(!Tool::Fill.uses_brush() && !Tool::Navigate.uses_brush());
        assert!(Tool::Grow.uses_brush());
        let e = EditSettings {
            tool: Tool::Fill,
            erase: true,
            ..Default::default()
        };
        assert!(e.describe().contains("fill") && e.describe().contains("erase"));
    }

    #[test]
    fn two_d_fills_use_the_voxel_slice_facing_the_pane() {
        let (v, ..) = setup(Tool::Fill);
        assert_eq!(v.slice_axis(Plane::Axial), 2);
        let a = v.slice_axis(Plane::Coronal);
        let b = v.slice_axis(Plane::Sagittal);
        assert!(a != 2 && b != 2 && a != b);
    }

    #[test]
    fn erasing_with_keep_others_only_removes_the_active_label() {
        let (mut v, l, x, y) = setup(Tool::Paint(BrushKind::Sphere));
        v.edit.radius_mm = 4.0;
        v.edit.erase = true;
        v.edit.overwrite = false;
        v.edit.label = 2;
        let before = v.seg.labels.to_dense().data;
        v.pointer_down(&l, x, y, Button::Primary);
        v.pointer_move(&l, x + 60.0, y + 40.0, Some(Button::Primary));
        v.pointer_up();
        for i in changed(&before, &v) {
            assert_eq!(before[i], 2, "only label 2 voxels were erased");
        }
    }

    #[test]
    fn fast_drags_leave_no_gaps() {
        let (mut v, l, x, y) = setup(Tool::Paint(BrushKind::Sphere));
        v.edit.label = 7;
        v.edit.radius_mm = 1.0;
        v.pointer_down(&l, x - 60.0, y, Button::Primary);
        v.pointer_move(&l, x + 60.0, y, Some(Button::Primary));
        v.pointer_up();
        for t in (-60..=60).step_by(5) {
            let c = v
                .voxel_at(v.world_at(&l, x + t as f64, y).unwrap().1)
                .unwrap();
            assert_eq!(v.seg.labels.get(c), 7, "gap at {t}");
        }
    }

    #[test]
    fn brush_radius_is_in_millimetres() {
        let (mut v, l, x, y) = setup(Tool::Paint(BrushKind::Sphere));
        v.edit.label = 7;
        v.edit.three_d = true;
        let mut sizes = Vec::new();
        for r in [0.8, 1.6, 3.2] {
            v.edit.radius_mm = r;
            v.pointer_down(&l, x, y, Button::Primary);
            sizes.push(v.pointer_up().map_or(0, |o| o.writes.len()));
            v.undo();
        }
        // Volume grows roughly with r³ (×8 per doubling).
        assert!(
            sizes[1] > 4 * sizes[0] && sizes[2] > 4 * sizes[1],
            "{sizes:?}"
        );
    }
}
