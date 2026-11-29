//! Concurrent overwrites between me and collaborators: listing, review,
//! resolution.
//!
//! The segmentation always converges (last writer wins), so a conflict is
//! not an inconsistency: it is a place where two people painted the same
//! voxels without having seen each other's stroke, and one of them silently
//! lost. The viewer groups those voxels per pair of strokes, hatches them in
//! the slice views, lets the user jump from one group to the next and settle
//! a group (or all of them) by keeping their own labels or accepting the
//! collaborator's. A resolution is an ordinary, undoable, shared edit.

use std::collections::BTreeMap;

use vb_core::Voxel;
use vb_render::{Image, Plane, View};
use vb_seg::{OpId, Resolution};

use crate::viewer::{Viewer, dot};

/// Hatching drawn over conflicting voxels.
pub const CONFLICT_COLOR: [u8; 3] = [255, 64, 200];

/// The voxels where one stroke beat a concurrent one.
#[derive(Debug, Clone, PartialEq)]
pub struct ConflictGroup {
    /// The stroke whose labels are shown now.
    pub winner: OpId,
    pub loser: OpId,
    /// Whether the label shown is mine.
    pub mine_won: bool,
    pub voxels: Vec<Voxel>,
    /// A member voxel near the middle of the group, to jump to.
    pub center: Voxel,
}

impl Viewer {
    /// Current conflicts involving me, grouped per pair of strokes, in a
    /// stable order.
    pub fn conflict_groups(&self) -> Vec<ConflictGroup> {
        let me = self.seg.author();
        let mut by: BTreeMap<(OpId, OpId), Vec<Voxel>> = BTreeMap::new();
        for c in self.seg.conflicts() {
            by.entry((c.winner, c.loser)).or_default().push(c.voxel);
        }
        by.into_iter()
            .map(|((winner, loser), mut voxels)| {
                voxels.sort_by_key(|v| (v[2], v[1], v[0]));
                let n = voxels.len() as f64;
                let mean = [0, 1, 2].map(|a| voxels.iter().map(|v| v[a] as f64).sum::<f64>() / n);
                let d2 = |v: &Voxel| (0..3).map(|a| (v[a] as f64 - mean[a]).powi(2)).sum::<f64>();
                let center = *voxels
                    .iter()
                    .min_by(|a, b| d2(a).total_cmp(&d2(b)))
                    .unwrap();
                ConflictGroup {
                    winner,
                    loser,
                    mine_won: winner.author == me,
                    voxels,
                    center,
                }
            })
            .collect()
    }

    /// Number of conflicting voxels.
    pub fn conflict_count(&self) -> usize {
        self.seg.conflicts().len()
    }

    /// The group under review, if it still exists.
    pub fn focused_conflict(&self) -> Option<ConflictGroup> {
        let f = self.conflict_focus?;
        self.conflict_groups()
            .into_iter()
            .find(|g| (g.winner, g.loser) == f)
    }

    /// Move the crosshair to the next conflict group (wrapping around).
    /// Returns false when there is none.
    pub fn next_conflict(&mut self) -> bool {
        let groups = self.conflict_groups();
        if groups.is_empty() {
            self.conflict_focus = None;
            return false;
        }
        let i = match self.conflict_focus {
            Some(f) => groups
                .iter()
                .position(|g| (g.winner, g.loser) > f)
                .unwrap_or(0),
            None => 0,
        };
        let g = &groups[i];
        self.conflict_focus = Some((g.winner, g.loser));
        self.cursor = self.image.affine().apply(g.center.map(|x| x as f64));
        self.pan = self.cursor;
        true
    }

    /// Settle the focused group, or every conflict when none is focused.
    /// The changed labels are broadcast like any edit. Returns whether
    /// anything was settled.
    pub fn resolve_conflicts(&mut self, how: Resolution) -> bool {
        let scope = self.focused_conflict().map(|g| g.voxels);
        if scope.is_none() && self.conflict_count() == 0 {
            return false;
        }
        if let Some(op) = self.seg.resolve(scope.as_deref(), how) {
            self.outbox.push(op);
        }
        // Move on to the next one, if any.
        if self.conflict_focus.is_some() && !self.next_conflict() {
            self.conflict_focus = None;
        }
        true
    }

    /// Hatch conflicting voxels on this view's slice.
    pub(crate) fn draw_conflicts(
        &self,
        plane: Plane,
        view: &View,
        img: &mut Image,
        groups: &[ConflictGroup],
    ) {
        let affine = self.image.affine();
        let sp = self.image.spacing();
        let half =
            (sp.iter().cloned().fold(f64::INFINITY, f64::min) / view.mm_per_pixel / 2.0).max(0.5);
        let focus = self.conflict_focus;
        for g in groups {
            let strong = focus.is_none() || focus == Some((g.winner, g.loser));
            for v in &g.voxels {
                let p = affine.apply(v.map(|x| x as f64));
                let depth = dot(
                    [0, 1, 2].map(|a| p[a] - view.center[a]),
                    self.plane_normal(plane),
                )
                .abs();
                if depth > self.step * 0.5 {
                    continue;
                }
                let (x, y) = view.world_to_pixel(p);
                let r = half.floor() as i64;
                for py in (y - r).max(0)..=(y + r).min(img.height as i64 - 1) {
                    for px in (x - r).max(0)..=(x + r).min(img.width as i64 - 1) {
                        // Diagonal hatching keeps the label underneath visible.
                        if (px + py).rem_euclid(if strong { 2 } else { 4 }) != 0 {
                            continue;
                        }
                        let i = 4 * (py as u32 * img.width + px as u32) as usize;
                        img.rgba[i..i + 3].copy_from_slice(&CONFLICT_COLOR);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrushKind, Button, Layout, Tool};
    use vb_seg::StrokeOp;

    fn pair() -> (Viewer, Viewer) {
        let mk = |author| {
            let mut v = crate::viewer::tests::viewer();
            assert!(v.join_session(author, &[], []));
            v.edit.tool = Tool::Paint(BrushKind::Sphere);
            v
        };
        (mk(1), mk(2))
    }

    fn paint(v: &mut Viewer, label: u16, at: (f64, f64)) -> StrokeOp {
        let l = Layout::new(1200, 900);
        v.edit.label = label;
        v.pointer_down(&l, at.0, at.1, Button::Primary);
        v.pointer_up().unwrap()
    }

    /// The server's role: number ops, ack the author, deliver to the other.
    fn exchange(a: &mut Viewer, oa: &StrokeOp, b: &mut Viewer, ob: &StrokeOp, first: u64) {
        a.acknowledge(oa.id, first);
        b.apply_remote(oa, first);
        b.acknowledge(ob.id, first + 1);
        a.apply_remote(ob, first + 1);
    }

    /// Both paint the same spot without having seen each other.
    fn concurrent() -> (Viewer, Viewer) {
        let (mut a, mut b) = pair();
        let oa = paint(&mut a, 3, (300.0, 280.0));
        let ob = paint(&mut b, 5, (300.0, 280.0));
        exchange(&mut a, &oa, &mut b, &ob, 1);
        a.take_outbox();
        b.take_outbox();
        (a, b)
    }

    fn pane_has(v: &Viewer, color: [u8; 3]) -> usize {
        let l = Layout::new(1200, 900);
        let display = v.display();
        v.compose_panes(&l, |view| {
            vb_render::render_cpu(&*v.image, Some(&*display), view)
        })
        .iter()
        .map(|(_, _, img)| img.rgba.chunks(4).filter(|p| p[..3] == color).count())
        .sum()
    }

    #[test]
    fn concurrent_strokes_conflict_on_both_sides() {
        let (a, b) = concurrent();
        assert_eq!(
            a.seg.labels.to_dense().data,
            b.seg.labels.to_dense().data,
            "still converged"
        );
        let (ga, gb) = (a.conflict_groups(), b.conflict_groups());
        assert_eq!((ga.len(), gb.len()), (1, 1));
        assert_eq!(ga[0].voxels, gb[0].voxels);
        assert!(!ga[0].voxels.is_empty());
        // Equal lamports: the higher author wins.
        assert!(!ga[0].mine_won && gb[0].mine_won);
        assert!(pane_has(&a, CONFLICT_COLOR) > 0, "conflicts are hatched");
    }

    #[test]
    fn a_stroke_made_after_seeing_the_other_is_not_a_conflict() {
        let (mut a, mut b) = pair();
        let oa = paint(&mut a, 3, (300.0, 280.0));
        a.acknowledge(oa.id, 1);
        b.apply_remote(&oa, 1);
        let ob = paint(&mut b, 5, (300.0, 280.0));
        assert_eq!(ob.base, 1, "b had seen a's stroke");
        b.acknowledge(ob.id, 2);
        a.apply_remote(&ob, 2);
        assert_eq!(a.conflict_count() + b.conflict_count(), 0);
        assert_eq!(pane_has(&a, CONFLICT_COLOR), 0);
    }

    #[test]
    fn strokes_that_do_not_overlap_do_not_conflict() {
        let (mut a, mut b) = pair();
        let oa = paint(&mut a, 3, (260.0, 250.0));
        let ob = paint(&mut b, 5, (360.0, 330.0));
        exchange(&mut a, &oa, &mut b, &ob, 1);
        assert_eq!(a.conflict_count() + b.conflict_count(), 0);
    }

    #[test]
    fn keep_mine_from_the_losing_side_is_shared_and_ends_the_conflict() {
        let (mut a, mut b) = concurrent();
        let n = a.conflict_count();
        assert!(a.resolve_conflicts(Resolution::KeepMine));
        let out = a.take_outbox();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].writes.len(), n);
        assert!(out[0].writes.iter().all(|&(_, l)| l == 3));
        a.acknowledge(out[0].id, 3);
        b.apply_remote(&out[0], 3);
        assert_eq!(
            a.conflict_count() + b.conflict_count(),
            0,
            "the resolution saw both sides"
        );
        assert_eq!(a.seg.labels.to_dense().data, b.seg.labels.to_dense().data);
        assert!(b.seg.labels.to_dense().data.contains(&3));
        assert!(
            !b.seg.labels.to_dense().data.contains(&5),
            "b's overlapping voxels were all in the conflict"
        );
    }

    #[test]
    fn accept_theirs_from_the_losing_side_changes_nothing_but_clears() {
        let (mut a, _b) = concurrent();
        let before = a.seg.labels.to_dense().data;
        assert!(a.resolve_conflicts(Resolution::AcceptTheirs));
        assert!(a.take_outbox().is_empty(), "their labels are already shown");
        assert_eq!(a.seg.labels.to_dense().data, before);
        assert_eq!(a.conflict_count(), 0);
        assert!(
            !a.resolve_conflicts(Resolution::AcceptTheirs),
            "nothing left"
        );
    }

    #[test]
    fn accept_theirs_from_the_winning_side_restores_their_labels() {
        let (mut a, mut b) = concurrent();
        assert!(b.resolve_conflicts(Resolution::AcceptTheirs));
        let out = b.take_outbox();
        assert_eq!(out.len(), 1);
        b.acknowledge(out[0].id, 3);
        a.apply_remote(&out[0], 3);
        assert!(a.seg.labels.to_dense().data.contains(&3));
        assert!(!a.seg.labels.to_dense().data.contains(&5));
        assert_eq!(a.conflict_count() + b.conflict_count(), 0);
    }

    #[test]
    fn resolution_is_undoable() {
        let (mut a, _b) = concurrent();
        let before = a.seg.labels.to_dense().data;
        a.resolve_conflicts(Resolution::KeepMine);
        assert_ne!(a.seg.labels.to_dense().data, before);
        assert!(a.undo());
        assert_eq!(a.seg.labels.to_dense().data, before);
    }

    #[test]
    fn next_conflict_cycles_through_groups_and_moves_the_crosshair() {
        let (mut a, mut b) = pair();
        // Two places far enough apart to be separate groups.
        let (p, q) = ((140.0, 220.0), (300.0, 340.0));
        let oa1 = paint(&mut a, 3, p);
        let oa2 = paint(&mut a, 3, q);
        let ob1 = paint(&mut b, 5, p);
        let ob2 = paint(&mut b, 5, q);
        for (o, s) in [(&oa1, 1), (&oa2, 2)] {
            a.acknowledge(o.id, s);
            b.apply_remote(o, s);
        }
        for (o, s) in [(&ob1, 3), (&ob2, 4)] {
            b.acknowledge(o.id, s);
            a.apply_remote(o, s);
        }
        let groups = a.conflict_groups();
        assert_eq!(groups.len(), 2);
        assert!(a.focused_conflict().is_none());
        let mut seen = Vec::new();
        for _ in 0..3 {
            assert!(a.next_conflict());
            let g = a.focused_conflict().unwrap();
            assert_eq!(a.cursor_voxel(), Some(g.center), "crosshair on the group");
            assert!(g.voxels.contains(&g.center));
            seen.push((g.winner, g.loser));
        }
        assert_ne!(seen[0], seen[1]);
        assert_eq!(seen[0], seen[2], "wraps around");

        // Resolving the focused group leaves the other and focuses it.
        let focused = a.focused_conflict().unwrap();
        assert!(a.resolve_conflicts(Resolution::KeepMine));
        let rest = a.conflict_groups();
        assert_eq!(rest.len(), 1);
        assert_ne!(
            (rest[0].winner, rest[0].loser),
            (focused.winner, focused.loser)
        );
        assert_eq!(a.focused_conflict().as_ref(), Some(&rest[0]));
        assert!(a.resolve_conflicts(Resolution::KeepMine));
        assert_eq!(a.conflict_count(), 0);
        assert!(a.focused_conflict().is_none());
        assert!(!a.next_conflict());
    }

    #[test]
    fn a_collaborators_undo_ends_the_conflict() {
        let (mut a, mut b) = concurrent();
        assert!(b.undo());
        let out = b.take_outbox();
        b.acknowledge(out[0].id, 3);
        a.apply_remote(&out[0], 3);
        assert_eq!(a.conflict_count(), 0);
        assert!(
            a.seg.labels.to_dense().data.contains(&3),
            "a's stroke shows again"
        );
    }
}
