//! 3D QC on the surface view: colouring by label, cortical thickness or
//! curvature, and the topology check (handles, islands, non-manifold
//! edges) with jumps to each problem.

use vb_core::LabelSource;
use vb_layers::LayerField;
use vb_mesh::{Camera, Chunk, Frame, IssueKind, Topology};
use vb_render::Image;

use crate::viewer::Viewer;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Coloring {
    #[default]
    Labels,
    /// Cortical thickness (mm) from the rim, via [`vb_layers`].
    Thickness,
    /// Mean curvature of the surface.
    Curvature,
}

impl Coloring {
    pub const ALL: [Coloring; 3] = [Coloring::Labels, Coloring::Thickness, Coloring::Curvature];

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|&c| c == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    /// Value range of the colour scale and its unit, for a legend.
    pub fn range(self) -> Option<(f32, f32, &'static str)> {
        match self {
            Coloring::Labels => None,
            Coloring::Thickness => Some((THICKNESS_MM.0, THICKNESS_MM.1, "mm")),
            Coloring::Curvature => Some((-CURVATURE, CURVATURE, "1/mm")),
        }
    }

    /// Colour at `t` ∈ [0, 1] along the scale.
    pub fn scale(self, t: f32) -> [u8; 3] {
        let stops: &[[f32; 3]] = match self {
            Coloring::Labels => return [200, 200, 200],
            // Thin (dark purple) → thick (yellow), viridis-like.
            Coloring::Thickness => &[
                [68., 1., 84.],
                [59., 82., 139.],
                [33., 145., 140.],
                [94., 201., 98.],
                [253., 231., 37.],
            ],
            // Concave folds (blue) → flat (grey) → convex crowns (orange).
            Coloring::Curvature => &[
                [47., 92., 204.],
                [120., 140., 180.],
                [175., 175., 175.],
                [215., 150., 95.],
                [232., 120., 40.],
            ],
        };
        let x = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
        let i = (x.floor() as usize).min(stops.len() - 2);
        let f = x - i as f32;
        [0, 1, 2].map(|k| (stops[i][k] + (stops[i + 1][k] - stops[i][k]) * f).round() as u8)
    }
}

/// Thickness colour scale (mm): 7T cortex is roughly 1.5–4.5 mm.
pub const THICKNESS_MM: (f32, f32) = (1.0, 5.0);
/// Curvature colour scale: ±this (1/mm).
pub const CURVATURE: f32 = 0.5;
/// Surface points with no thickness (no GM nearby).
pub const NO_VALUE: [u8; 3] = [72, 74, 78];
const ISSUE: [u8; 3] = [255, 64, 64];

impl Viewer {
    pub fn surface_coloring(&self) -> Coloring {
        self.surface.coloring
    }

    /// Colour the surface by labels, thickness or curvature. Thickness
    /// needs the rim's distance field, computed now and kept up to date.
    pub fn set_surface_coloring(&mut self, c: Coloring) {
        self.surface.coloring = c;
        if c != Coloring::Thickness {
            self.surface.field = None;
            self.surface.field_building = None;
            self.surface.field_pending.clear();
        }
        self.update_thickness();
    }

    /// Bring the thickness field up to date (no-op unless thickness
    /// colouring is on).
    pub(crate) fn update_thickness(&mut self) {
        let s = &mut self.surface;
        if s.coloring != Coloring::Thickness || !s.shown {
            return;
        }
        let overlay = crate::edit::Overlay {
            base: &self.seg.labels,
            pending: self.stroke.as_ref().map(|st| &st.pending),
            ink: &self.ink,
        };
        if let Some(rx) = &s.field_building {
            match rx.try_recv() {
                // Edits made meanwhile are in `field_pending`: applied below.
                Ok(f) => {
                    s.field = Some(f);
                    s.field_building = None;
                    s.field_gen += 1;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => s.field_building = None,
            }
        }
        // Thickness needs only distances: equidistant has half the reach
        // (and cost) of equivolume.
        let params = vb_layers::LayerParams {
            method: vb_layers::Method::Equidistant,
            ..self.layer_params
        };
        // LayNii's layering is global: an edit means a full recompute. In
        // the background that waits for the stroke to end, and the old
        // field stays on screen until the new one arrives.
        let restart = s.background
            && s.field.is_some()
            && !s.field_pending.is_empty()
            && self.stroke.is_none();
        match &mut s.field {
            None if s.background => {
                let snapshot = vb_mesh::LabelSnapshot::of(&overlay);
                let (dims, affine) = (overlay.dims(), self.seg.labels.affine);
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let mut f = LayerField::new(dims, affine, params);
                    f.compute_all(&snapshot);
                    let _ = tx.send(f);
                });
                s.field_pending.clear();
                s.field_building = Some(rx);
            }
            None => {
                let mut f = LayerField::new(overlay.dims(), self.seg.labels.affine, params);
                f.compute_all(&overlay);
                s.field = Some(f);
                s.field_pending.clear();
                s.field_gen += 1;
            }
            Some(_) if restart => {
                let snapshot = vb_mesh::LabelSnapshot::of(&overlay);
                let (dims, affine) = (overlay.dims(), self.seg.labels.affine);
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let mut f = LayerField::new(dims, affine, params);
                    f.compute_all(&snapshot);
                    let _ = tx.send(f);
                });
                s.field_pending.clear();
                s.field_building = Some(rx);
            }
            Some(f) if !s.background && !s.field_pending.is_empty() => {
                let dirty = std::mem::take(&mut s.field_pending);
                f.update(&overlay, &dirty);
                s.field_gen += 1;
            }
            Some(_) => {}
        }
    }

    /// Per-vertex colouring for the current mode (shareable across the
    /// renderer's threads).
    pub(crate) fn vertex_colors(&self) -> VertexColors<'_> {
        VertexColors {
            coloring: self.surface.coloring,
            palette: &self.palette,
            field: self.surface.field.as_ref(),
            inv: self.image.affine().inverse(),
            dims: self.image.dims(),
        }
    }

    /// Block until a background thickness computation is done and applied.
    pub fn wait_thickness(&mut self) {
        // Edits made while one build ran start another when it lands.
        while let Some(rx) = self.surface.field_building.take() {
            if let Ok(f) = rx.recv() {
                self.surface.field = Some(f);
                self.surface.field_gen += 1;
            }
            self.update_thickness();
        }
    }

    /// The thickness field is being computed in the background.
    pub fn thickness_building(&self) -> bool {
        self.surface.field_building.is_some()
    }

    /// Thickness (mm) at the crosshair, when thickness colouring is on.
    pub fn thickness_at_cursor(&self) -> Option<f32> {
        let f = self.surface.field.as_ref()?;
        f.thickness_near(self.cursor_voxel()?)
    }

    // --- Topology ----------------------------------------------------------

    /// Check the surface's topology now (bring it up to date first).
    pub fn check_topology(&mut self) -> &Topology {
        self.wait_surface();
        let t = self.surface.mesher().topology();
        self.surface.topology = Some((self.surface.generation(), t));
        self.surface.issue_focus = None;
        &self.surface.topology.as_ref().unwrap().1
    }

    /// The last check, and whether the surface changed since.
    pub fn topology(&self) -> Option<(&Topology, bool)> {
        let (g, t) = self.surface.topology.as_ref()?;
        Some((t, *g != self.surface.generation()))
    }

    /// Dismiss the current report and its markers without moving the crosshair.
    pub fn clear_topology(&mut self) {
        self.surface.topology = None;
        self.surface.issue_focus = None;
    }

    pub fn focused_issue(&self) -> Option<usize> {
        self.surface.issue_focus
    }

    /// Move the crosshair to issue `i` of the last check.
    pub fn go_to_issue(&mut self, i: usize) -> bool {
        let Some(at) = self
            .surface
            .topology
            .as_ref()
            .and_then(|(_, t)| t.issues.get(i))
            .map(|x| x.at)
        else {
            return false;
        };
        self.surface.issue_focus = Some(i);
        self.cursor = at;
        self.pan = at;
        true
    }

    /// Check if there is no current result, else jump to the next issue.
    /// Returns whether anything changed.
    pub fn next_topology_issue(&mut self) -> bool {
        match self.topology() {
            None | Some((_, true)) => {
                self.check_topology();
                if self.topology().is_some_and(|(t, _)| !t.issues.is_empty()) {
                    self.go_to_issue(0);
                }
                true
            }
            Some((t, false)) if t.issues.is_empty() => false,
            Some((t, false)) => {
                let n = t.issues.len();
                let i = self.surface.issue_focus.map_or(0, |i| (i + 1) % n);
                self.go_to_issue(i)
            }
        }
    }

    /// Rings around the last check's issues (red, the focused one larger).
    pub(crate) fn draw_issue_markers(&self, cam: &Camera, frame: &Frame, img: &mut Image) {
        let Some((_, t)) = &self.surface.topology else {
            return;
        };
        // The most important ones (handles, then the largest islands, then
        // the biggest non-manifold clusters) and the one under review.
        let focus = self.surface.issue_focus;
        for (k, issue) in t
            .issues
            .iter()
            .enumerate()
            .filter(|(k, _)| *k < 30 || Some(*k) == focus)
        {
            let (x, y, _) = cam.project(issue.at, frame.width, frame.height);
            let r = if self.surface.issue_focus == Some(k) {
                9.0
            } else {
                6.0
            };
            let n = 48;
            for s in 0..n {
                let a = s as f64 / n as f64 * std::f64::consts::TAU;
                let (px, py) = (x + r * a.cos(), y + r * a.sin());
                if px >= 0.0 && py >= 0.0 && px < frame.width as f64 && py < frame.height as f64 {
                    let i = 4 * (py as u32 * frame.width + px as u32) as usize;
                    img.rgba[i..i + 3].copy_from_slice(&ISSUE);
                }
            }
        }
    }
}

pub(crate) struct VertexColors<'a> {
    coloring: Coloring,
    palette: &'a vb_render::Palette,
    field: Option<&'a LayerField>,
    inv: Option<vb_core::Affine>,
    dims: vb_core::Dims,
}

impl VertexColors<'_> {
    pub(crate) fn color(&self, ch: &Chunk, i: usize) -> [u8; 3] {
        let c = self.coloring;
        match c {
            Coloring::Labels => {
                let l = ch.labels[i];
                if l >= vb_core::SEQUENTIAL_LABEL_BASE {
                    vb_render::label_rgb(l)
                } else {
                    self.palette.get(l).0
                }
            }
            Coloring::Curvature => c.scale((ch.curvature[i] / CURVATURE + 1.0) / 2.0),
            Coloring::Thickness => {
                let p = ch.positions[i].map(f64::from);
                let v = self
                    .inv
                    .map(|inv| inv.apply(p).map(|x| (x + 0.5).floor() as i64));
                let t = self
                    .field
                    .zip(v.filter(|v| self.dims.contains(*v)))
                    .and_then(|(f, v)| f.thickness_near(v.map(|x| x as u32)));
                match t {
                    Some(t) => c.scale((t - THICKNESS_MM.0) / (THICKNESS_MM.1 - THICKNESS_MM.0)),
                    None => NO_VALUE,
                }
            }
        }
    }
}

/// A short description of an issue, for lists.
pub fn describe_issue(kind: &IssueKind) -> String {
    match kind {
        _ if crate::i18n::english() => match kind {
            IssueKind::Handle { genus } => format!("Handle × {genus} (genus {genus})"),
            IssueKind::Island { area_mm2 } => format!("Island {area_mm2:.1} mm²"),
            IssueKind::NonManifold { count } => format!("Non-manifold edges × {count}"),
        },
        IssueKind::Handle { genus } => format!("环柄 × {genus}（亏格 {genus}）"),
        IssueKind::Island { area_mm2 } => format!("孤岛 {area_mm2:.1} mm²"),
        IssueKind::NonManifold { count } => format!("非流形边 × {count}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrushKind, Button, Layout, Tool};

    fn setup() -> (Viewer, Layout) {
        let mut v = crate::viewer::tests::viewer();
        v.update_surface();
        (v, Layout::new(1200, 900))
    }

    fn image(v: &Viewer, l: &Layout) -> Vec<u8> {
        v.surface_image(l.surface).unwrap().rgba
    }

    #[test]
    fn colourings_cycle_and_change_the_picture() {
        let (mut v, l) = setup();
        assert_eq!(v.surface_coloring(), Coloring::Labels);
        let labels = image(&v, &l);
        let mut c = Coloring::Labels;
        for want in [Coloring::Thickness, Coloring::Curvature, Coloring::Labels] {
            c = c.next();
            assert_eq!(c, want);
        }
        v.set_surface_coloring(Coloring::Curvature);
        let curv = image(&v, &l);
        v.set_surface_coloring(Coloring::Thickness);
        let thick = image(&v, &l);
        assert!(labels != curv && curv != thick && labels != thick);
        v.set_surface_coloring(Coloring::Labels);
        assert_eq!(image(&v, &l), labels, "back to the same picture");
        assert!(v.surface.field.is_none(), "thickness field released");
    }

    #[test]
    fn the_outer_surface_is_mostly_convex() {
        let (v, _) = setup();
        // The mask is a shell: its outer wall bulges out, its inner wall
        // (around the unlabelled core) is concave.
        let w = v.surface.mesher().welded();
        let n = w.positions.len() as f64;
        let c = [0, 1, 2].map(|a| w.positions.iter().map(|p| p[a] as f64).sum::<f64>() / n);
        // Inner-wall normals point towards the centre, outer-wall ones away.
        let facing: Vec<f64> = w
            .positions
            .iter()
            .zip(&w.normals)
            .map(|(p, n)| {
                (0..3)
                    .map(|a| (p[a] as f64 - c[a]) * n[a] as f64)
                    .sum::<f64>()
            })
            .collect();
        let mean = |outward: bool| {
            let ks: Vec<f32> = facing
                .iter()
                .zip(&w.curvature)
                .filter(|(f, _)| (**f > 0.0) == outward)
                .map(|(_, k)| *k)
                .collect();
            ks.iter().sum::<f32>() / ks.len() as f32
        };
        // The ellipsoid's radii are 20–35 mm: expect roughly ±1/30 per mm.
        let (o, i) = (mean(true), mean(false));
        assert!(o > 0.02, "outer wall convex ({o})");
        // (the sulcus walls mix into both classes and dilute the means).
        assert!(i < -0.01, "inner wall concave ({i})");
    }

    #[test]
    fn scales_run_from_end_to_end() {
        for c in [Coloring::Thickness, Coloring::Curvature] {
            let (lo, hi) = (c.scale(0.0), c.scale(1.0));
            assert_ne!(lo, hi);
            assert_eq!(c.scale(-1.0), lo, "clamped");
            assert_eq!(c.scale(2.0), hi);
            assert!(c.range().is_some());
        }
        assert!(Coloring::Labels.range().is_none());
    }

    #[test]
    fn thickness_follows_edits_incrementally() {
        let (mut v, l) = setup();
        v.set_surface_coloring(Coloring::Thickness);
        // Crosshair onto grey matter: right of centre on the axial row.
        let (_, ax) = l.panes[0];
        let y = (ax.y + ax.h / 2) as f64;
        let x = (ax.x + ax.w / 2..ax.x + ax.w)
            .map(|x| x as f64)
            .find(|&x| {
                v.world_at_pixel(&l, x, y)
                    .is_some_and(|c| v.seg.labels.get(c) == 3)
            })
            .unwrap();
        v.point(&l, x, y);
        let t = v.thickness_at_cursor().expect("thickness in GM");
        assert!((3.0..=12.0).contains(&t), "{t} mm");
        // Thicken the white matter there (GM → WM border): the cortex gets thinner.
        let generation = v.surface.field_gen;
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v.edit.three_d = true;
        v.edit.radius_mm = 2.5;
        v.edit.label = 2;
        v.pointer_down(&l, x, y, Button::Primary);
        v.pointer_up();
        v.update_surface();
        assert!(v.surface.field_gen > generation);
        // Same as computing from scratch.
        let params = vb_layers::LayerParams {
            method: vb_layers::Method::Equidistant,
            ..v.layer_params
        };
        let mut fresh = LayerField::new(v.seg.labels.dims(), v.seg.labels.affine, params);
        fresh.compute_all(&v.seg.labels);
        let f = v.surface.field.as_ref().unwrap();
        let d = v.seg.labels.dims().0;
        for z in (0..d[2]).step_by(3) {
            for y in (0..d[1]).step_by(3) {
                for x in (0..d[0]).step_by(3) {
                    assert_eq!(
                        f.thickness([x, y, z]).map(f32::to_bits),
                        fresh.thickness([x, y, z]).map(f32::to_bits)
                    );
                }
            }
        }
    }

    #[test]
    fn background_thickness_matches_and_keeps_edits_made_meanwhile() {
        let (mut v, l) = setup();
        v.surface.set_background(true);
        v.set_surface_coloring(Coloring::Thickness);
        assert!(v.thickness_building());
        // Edit while it runs.
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v.edit.three_d = true;
        v.edit.label = 2;
        let (_, ax) = l.panes[0];
        v.pointer_down(
            &l,
            (ax.x + ax.w / 2 + 60) as f64,
            (ax.y + ax.h / 2) as f64,
            Button::Primary,
        );
        v.pointer_up();
        v.update_surface();
        v.wait_thickness();
        assert!(!v.thickness_building());
        let params = vb_layers::LayerParams {
            method: vb_layers::Method::Equidistant,
            ..v.layer_params
        };
        let mut fresh = LayerField::new(v.seg.labels.dims(), v.seg.labels.affine, params);
        fresh.compute_all(&v.seg.labels);
        let f = v.surface.field.as_ref().unwrap();
        let d = v.seg.labels.dims().0;
        for z in (0..d[2]).step_by(2) {
            for y in (0..d[1]).step_by(2) {
                for x in (0..d[0]).step_by(2) {
                    assert_eq!(
                        f.thickness([x, y, z]).map(f32::to_bits),
                        fresh.thickness([x, y, z]).map(f32::to_bits)
                    );
                }
            }
        }
    }

    #[test]
    fn topology_check_finds_a_stray_blob_and_jumps_to_it() {
        let (mut v, l) = setup();
        let base = v.check_topology().clone();
        assert!(!base.components.is_empty());
        let islands = |t: &Topology| {
            t.issues
                .iter()
                .filter(|i| matches!(i.kind, IssueKind::Island { .. }))
                .count()
        };
        let before = islands(&base);
        // A small blob in the background, far from the brain.
        let (_, ax) = l.panes[0];
        let (bx, by) = ((ax.x + ax.w / 2) as f64, (ax.y + ax.h / 2) as f64);
        let far = (0..ax.w / 2)
            .map(|d| (bx - d as f64, by))
            .filter(|&(x, y)| {
                v.world_at_pixel(&l, x, y)
                    .is_some_and(|c| v.seg.labels.get(c) == 0)
            })
            .last()
            .unwrap();
        v.edit.tool = Tool::Paint(BrushKind::Sphere);
        v.edit.three_d = true;
        v.edit.radius_mm = 1.2;
        v.edit.label = 3;
        let blob = v.world_at_pixel(&l, far.0, far.1).unwrap();
        v.pointer_down(&l, far.0, far.1, Button::Primary);
        v.pointer_up().unwrap();
        v.update_surface();
        assert!(v.topology().unwrap().1, "result is stale after the edit");
        // `next` re-checks a stale result, then jumps.
        assert!(v.next_topology_issue());
        let (t, stale) = v.topology().unwrap();
        assert!(!stale);
        assert_eq!(islands(t), before + 1);
        let t = t.clone();
        let k = t.issues.iter().position(|i| {
            matches!(i.kind, IssueKind::Island { .. }) && {
                let c = v.voxel_at(i.at).unwrap();
                (0..3).all(|a| (c[a] as i64 - blob[a] as i64).abs() <= 3)
            }
        });
        let k = k.expect("an island at the blob");
        assert!(v.go_to_issue(k));
        assert_eq!(v.cursor, t.issues[k].at);
        assert_eq!(v.focused_issue(), Some(k));
        // Markers are drawn.
        let img = image(&v, &l);
        assert!(img.chunks(4).any(|p| p[..3] == ISSUE));
        // Cycling wraps.
        for _ in 0..t.issues.len() {
            assert!(v.next_topology_issue());
        }
        assert_eq!(v.focused_issue(), Some(k));
        assert!(!v.go_to_issue(t.issues.len()));
        let cursor = v.cursor;
        v.clear_topology();
        assert!(v.topology().is_none());
        assert_eq!(v.focused_issue(), None);
        assert_eq!(v.cursor, cursor);
        assert!(!image(&v, &l).chunks(4).any(|p| p[..3] == ISSUE));
        assert!(v.next_topology_issue());
        assert!(v.topology().is_some());
    }
}
