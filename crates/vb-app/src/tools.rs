//! Editing tools beyond brushes: lasso fill, interpolation between slices
//! and label merging, plus the intensity window that restricts painting.
//! Each produces one undoable, shared op.

use std::collections::BTreeMap;

use vb_core::{BrickCoord, Voxel};
use vb_render::{Plane, View};
use vb_seg::StrokeOp;
use vb_seg::fill::{FillResult, FillScope, flood};

use crate::layout::{Layout, Rect};
use crate::viewer::{Viewer, dot};

/// A lasso being drawn: its pane, the view at the start, and the outline
/// in pixels relative to the pane.
#[derive(Debug, Clone)]
pub(crate) struct Lasso {
    pub plane: Plane,
    pub rect: Rect,
    pub view: View,
    pub points: Vec<(f64, f64)>,
}

/// Even-odd point-in-polygon.
fn inside(poly: &[(f64, f64)], x: f64, y: f64) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[(i + n - 1) % n];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            c = !c;
        }
    }
    c
}

/// Exact squared Euclidean distance transform in 1D (Felzenszwalb).
fn edt_1d(f: &[f64], out: &mut [f64]) {
    let n = f.len();
    let mut v = vec![0usize; n];
    let mut z = vec![0f64; n + 1];
    let mut k = 0;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    for q in 1..n {
        loop {
            let p = v[k];
            let s =
                ((f[q] + (q * q) as f64) - (f[p] + (p * p) as f64)) / (2.0 * (q as f64 - p as f64));
            if s <= z[k] && k > 0 {
                k -= 1;
                continue;
            }
            if s <= z[k] {
                // k == 0: replace
                v[0] = q;
                z[0] = f64::NEG_INFINITY;
                z[1] = f64::INFINITY;
                break;
            }
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = f64::INFINITY;
            break;
        }
    }
    k = 0;
    for (q, o) in out.iter_mut().enumerate() {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let p = v[k];
        *o = (q as f64 - p as f64).powi(2) + f[p];
    }
}

/// Squared distance (pixels) from every pixel to the nearest `true` one.
fn edt_2d(mask: &[bool], w: usize, h: usize) -> Vec<f64> {
    const BIG: f64 = 1e20;
    let mut d: Vec<f64> = mask.iter().map(|&m| if m { 0.0 } else { BIG }).collect();
    let mut col = vec![0.0; h];
    let mut out = vec![0.0; h.max(w)];
    for x in 0..w {
        for y in 0..h {
            col[y] = d[x + w * y];
        }
        edt_1d(&col, &mut out[..h]);
        for y in 0..h {
            d[x + w * y] = out[y];
        }
    }
    let mut row = vec![0.0; w];
    for y in 0..h {
        row.copy_from_slice(&d[w * y..w * (y + 1)]);
        edt_1d(&row, &mut out[..w]);
        d[w * y..w * (y + 1)].copy_from_slice(&out[..w]);
    }
    d
}

/// Signed distance (pixels): negative inside, positive outside, ±0.5 at the
/// boundary between neighbours.
fn signed_distance(mask: &[bool], w: usize, h: usize) -> Vec<f64> {
    let to_in = edt_2d(mask, w, h);
    let outside: Vec<bool> = mask.iter().map(|m| !m).collect();
    let to_out = edt_2d(&outside, w, h);
    (0..mask.len())
        .map(|i| {
            if mask[i] {
                -(to_out[i].sqrt() - 0.5)
            } else {
                to_in[i].sqrt() - 0.5
            }
        })
        .collect()
}

impl Viewer {
    /// Whether painting `label` over a voxel that has `current` is allowed
    /// by protection, locks and the intensity window.
    pub(crate) fn may_paint(&self, v: Voxel, current: u16, label: u16) -> bool {
        let e = &self.edit;
        if current == label || self.seg.table.is_locked(current) {
            return false;
        }
        let protected = !e.overwrite
            && if label == 0 {
                current != e.label
            } else {
                current != 0 && current != e.label
            };
        if protected {
            return false;
        }
        match e.intensity {
            Some((lo, hi)) if label != 0 => {
                let x = self.image.value(v);
                (lo..=hi).contains(&x)
            }
            _ => true,
        }
    }

    /// Commit `label` on `voxels` where allowed, as one op.
    pub(crate) fn commit_label(
        &mut self,
        voxels: impl IntoIterator<Item = Voxel>,
        label: u16,
    ) -> Option<StrokeOp> {
        let voxels: Vec<Voxel> = voxels.into_iter().collect();
        // The intensity window reads every voxel: all their bricks at once.
        if self.edit.intensity.is_some() && label != 0 {
            vb_core::prefetch_around(&*self.image, voxels.iter().copied());
        }
        let mut writes: Vec<(Voxel, u16)> = voxels
            .into_iter()
            .filter(|&v| self.may_paint(v, self.seg.labels.get(v), label))
            .map(|v| (v, label))
            .collect();
        if writes.is_empty() {
            return None;
        }
        writes.sort_unstable_by_key(|(v, _)| (v[2], v[1], v[0]));
        writes.dedup_by_key(|(v, _)| *v);
        self.mark_dirty(writes.iter().map(|&(v, _)| BrickCoord::of(v)));
        let op = self.seg.commit(writes);
        self.surface_rois.seg_painted = Some(std::time::Instant::now());
        self.outbox.push(op.clone());
        Some(op)
    }

    // --- Lasso -------------------------------------------------------------

    pub(crate) fn lasso_begin(&mut self, layout: &Layout, x: f64, y: f64) -> bool {
        let Some((plane, rect)) = layout.pane_at(x, y) else {
            return false;
        };
        self.cancel_stroke();
        let view = self.view(plane, rect);
        self.lasso = Some(Lasso {
            plane,
            rect,
            view,
            points: vec![(x - rect.x as f64, y - rect.y as f64)],
        });
        true
    }

    pub(crate) fn lasso_extend(&mut self, x: f64, y: f64) -> bool {
        let Some(l) = &mut self.lasso else {
            return false;
        };
        let p = (x - l.rect.x as f64, y - l.rect.y as f64);
        let last = *l.points.last().unwrap();
        if (p.0 - last.0).hypot(p.1 - last.1) < 1.5 {
            return false;
        }
        l.points.push(p);
        true
    }

    /// Close the lasso and fill its inside: the voxels the pane shows
    /// inside the outline (same rule as brushes, so tilted planes work).
    pub(crate) fn lasso_end(&mut self) -> Option<StrokeOp> {
        let l = self.lasso.take()?;
        if l.points.len() < 3 {
            return None;
        }
        let n = self.plane_normal(l.plane);
        let o = l.view.pixel_to_world(-0.5, -0.5);
        let s = l.view.mm_per_pixel;
        let to_px = |p: [f64; 3]| {
            let d = [p[0] - o[0], p[1] - o[1], p[2] - o[2]];
            (dot(d, l.view.u) / s, dot(d, l.view.v) / s)
        };
        let on = l
            .view
            .pixel_to_world(l.points[0].0 - 0.5, l.points[0].1 - 0.5);
        // Voxel box covering the outline's bounding box on the plane.
        let (mut lo, mut hi) = ([u32::MAX; 3], [0u32; 3]);
        let (x0, x1) = l
            .points
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.0), b.max(p.0)));
        let (y0, y1) = l
            .points
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
        let inv = self.image.affine().inverse()?;
        let dims = self.image.dims().0;
        for (px, py) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
            let v = inv.apply(l.view.pixel_to_world(px - 0.5, py - 0.5));
            for a in 0..3 {
                let c = v[a].round().clamp(0.0, dims[a] as f64 - 1.0) as u32;
                lo[a] = lo[a].min(c.saturating_sub(1));
                hi[a] = hi[a].max((c + 1).min(dims[a] - 1));
            }
        }
        let label = self.edit.paint_label_value();
        let mut voxels = Vec::new();
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    let v = [x, y, z];
                    let (px, py) = to_px(self.image.affine().apply(v.map(f64::from)));
                    if inside(&l.points, px, py) && self.on_plane(n, on, v) {
                        voxels.push(v);
                    }
                }
            }
        }
        self.commit_label(voxels, label)
    }

    /// A lasso through world points on the `plane` pane of `layout`, closed
    /// and filled as one drawn by hand.
    pub fn lasso_world(&mut self, layout: &Layout, plane: Plane, points: &[[f64; 3]]) -> Option<StrokeOp> {
        let (_, rect) = layout.panes.iter().copied().find(|(p, _)| *p == plane)?;
        // The lasso fills the slice its points lie on (their mean, along
        // the pane's normal), not whichever slice the crosshair is on.
        if !points.is_empty() {
            let n = self.plane_normal(plane);
            let k = points.len() as f64;
            let mean = [0, 1, 2].map(|a| points.iter().map(|p| p[a]).sum::<f64>() / k);
            let c = self.cursor;
            let off = dot([mean[0] - c[0], mean[1] - c[1], mean[2] - c[2]], n);
            self.cursor = [c[0] + n[0] * off, c[1] + n[1] * off, c[2] + n[2] * off];
        }
        let view = self.view(plane, rect);
        let o = view.pixel_to_world(-0.5, -0.5);
        let s = view.mm_per_pixel;
        let points = points
            .iter()
            .map(|w| {
                let d = [w[0] - o[0], w[1] - o[1], w[2] - o[2]];
                (dot(d, view.u) / s, dot(d, view.v) / s)
            })
            .collect();
        self.cancel_stroke();
        self.lasso = Some(Lasso { plane, rect, view, points });
        self.lasso_end()
    }

    /// Outline of the lasso being drawn, for the pane overlay.
    pub(crate) fn draw_lasso(&self, plane: Plane, img: &mut vb_render::Image) {
        let Some(l) = &self.lasso else { return };
        if l.plane != plane || l.points.len() < 2 {
            return;
        }
        let n = l.points.len();
        for i in 0..n {
            let (a, b) = (l.points[i], l.points[(i + 1) % n]);
            let steps = ((b.0 - a.0).hypot(b.1 - a.1).ceil() as usize).max(1);
            for t in 0..=steps {
                let f = t as f64 / steps as f64;
                let (x, y) = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
                if x >= 0.0 && y >= 0.0 && (x as u32) < img.width && (y as u32) < img.height {
                    let i = 4 * (y as u32 * img.width + x as u32) as usize;
                    img.rgba[i..i + 3].copy_from_slice(&LASSO);
                }
            }
        }
    }

    // --- Interpolation -----------------------------------------------------

    /// Fill the gaps between slices that contain the active label, along
    /// the voxel axis facing the active pane, by blending the signed
    /// distance maps of the drawn slices on either side of each gap.
    pub fn interpolate_label(&mut self) -> Option<StrokeOp> {
        let label = self.edit.label;
        if label == 0 || self.edit.erase {
            return None;
        }
        let axis = self.slice_axis(self.active_plane);
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        let dims = self.seg.labels.dims().0;
        // Per slice: the label's bounding box in the two in-plane axes.
        let mut slices: BTreeMap<u32, [u32; 4]> = BTreeMap::new();
        for z in 0..dims[2] {
            for y in 0..dims[1] {
                for x in 0..dims[0] {
                    let v = [x, y, z];
                    if self.seg.labels.get(v) == label {
                        let e = slices.entry(v[axis]).or_insert([u32::MAX, u32::MAX, 0, 0]);
                        e[0] = e[0].min(v[a]);
                        e[1] = e[1].min(v[b]);
                        e[2] = e[2].max(v[a]);
                        e[3] = e[3].max(v[b]);
                    }
                }
            }
        }
        let keys: Vec<u32> = slices.keys().copied().collect();
        let mut voxels = Vec::new();
        for pair in keys.windows(2) {
            let (k0, k1) = (pair[0], pair[1]);
            if k1 - k0 < 2 {
                continue;
            }
            let (b0, b1) = (slices[&k0], slices[&k1]);
            let lo = [
                b0[0].min(b1[0]).saturating_sub(2),
                b0[1].min(b1[1]).saturating_sub(2),
            ];
            let hi = [
                (b0[2].max(b1[2]) + 2).min(dims[a] - 1),
                (b0[3].max(b1[3]) + 2).min(dims[b] - 1),
            ];
            let (w, h) = ((hi[0] - lo[0] + 1) as usize, (hi[1] - lo[1] + 1) as usize);
            let at = |k: u32, i: usize, j: usize| {
                let mut v = [0u32; 3];
                v[axis] = k;
                v[a] = lo[0] + i as u32;
                v[b] = lo[1] + j as u32;
                v
            };
            let mask = |k: u32| -> Vec<bool> {
                (0..w * h)
                    .map(|p| self.seg.labels.get(at(k, p % w, p / w)) == label)
                    .collect()
            };
            let (s0, s1) = (
                signed_distance(&mask(k0), w, h),
                signed_distance(&mask(k1), w, h),
            );
            for k in k0 + 1..k1 {
                let t = (k - k0) as f64 / (k1 - k0) as f64;
                for p in 0..w * h {
                    if (1.0 - t) * s0[p] + t * s1[p] <= 0.0 {
                        voxels.push(at(k, p % w, p / w));
                    }
                }
            }
        }
        let op = self.commit_label(voxels, label);
        let english = crate::i18n::english();
        self.notice = Some(match &op {
            Some(op) if english => format!(
                "Interpolated {} voxels ({} slices drawn)",
                op.writes.len(),
                keys.len()
            ),
            Some(op) => format!("插值：{} 个体素（{} 层已画）", op.writes.len(), keys.len()),
            None if english => format!("Interpolation: label {label} has no gaps between slices"),
            None => format!("插值：标签 {label} 没有可填的层间空隙"),
        });
        op
    }

    // --- Merge -------------------------------------------------------------

    /// Turn the label under the crosshair into the active label (or erase
    /// it): just its connected piece, or everywhere.
    pub fn merge_label_at_cursor(&mut self, connected: bool) -> Option<StrokeOp> {
        let v = self.cursor_voxel()?;
        let source = self.seg.labels.get(v);
        let target = self.edit.paint_label_value();
        if source == 0 || source == target || self.seg.table.is_locked(source) {
            return None;
        }
        let voxels: Vec<Voxel> = if connected {
            match flood(
                &self.seg.labels,
                v,
                FillScope::Volume,
                self.edit.fill_limit_3d,
            ) {
                FillResult::Region(r) => r,
                _ => return None,
            }
        } else {
            let d = self.seg.labels.dims().0;
            let mut out = Vec::new();
            for z in 0..d[2] {
                for y in 0..d[1] {
                    for x in 0..d[0] {
                        if self.seg.labels.get([x, y, z]) == source {
                            out.push([x, y, z]);
                        }
                    }
                }
            }
            out
        };
        // Merging deliberately changes `source`: only locks stop it.
        let writes: Vec<(Voxel, u16)> = voxels.into_iter().map(|v| (v, target)).collect();
        let n = writes.len();
        self.mark_dirty(writes.iter().map(|&(v, _)| BrickCoord::of(v)));
        let op = self.seg.commit(writes);
        self.surface_rois.seg_painted = Some(std::time::Instant::now());
        self.outbox.push(op.clone());
        let (a, b) = (self.label_name(source), self.label_name(target));
        self.notice = Some(if crate::i18n::english() {
            format!("{a} → {b}: {n} voxels")
        } else {
            format!("{a} → {b}：{n} 个体素")
        });
        Some(op)
    }
}

/// Lasso path: signal red, like every live marker on the image.
pub(crate) const LASSO: [u8; 3] = [200, 16, 46];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Button, Layout, Tool};

    #[test]
    fn edt_matches_brute_force() {
        let (w, h) = (23, 17);
        let mask: Vec<bool> = (0..w * h).map(|i| (i * 7919) % 31 == 0).collect();
        let d = edt_2d(&mask, w, h);
        for (p, &dp) in d.iter().enumerate() {
            let (x, y) = ((p % w) as f64, (p / w) as f64);
            let best = (0..w * h)
                .filter(|&q| mask[q])
                .map(|q| (x - (q % w) as f64).powi(2) + (y - (q / w) as f64).powi(2))
                .fold(f64::INFINITY, f64::min);
            assert_eq!(dp, best, "pixel {p}");
        }
    }

    #[test]
    fn point_in_polygon() {
        let sq = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        assert!(inside(&sq, 5.0, 5.0));
        assert!(!inside(&sq, 11.0, 5.0));
        let star = [
            (0.0, 0.0),
            (10.0, 0.0),
            (5.0, 5.0),
            (10.0, 10.0),
            (0.0, 10.0),
        ];
        assert!(!inside(&star, 9.0, 5.0), "notch");
        assert!(inside(&star, 2.0, 5.0));
    }

    fn setup() -> (Viewer, Layout) {
        (crate::viewer::tests::viewer(), Layout::new(1200, 900))
    }

    #[test]
    fn lasso_fills_its_outline_on_one_slice_as_one_op() {
        let (mut v, l) = setup();
        v.edit.tool = Tool::Lasso;
        v.edit.label = 9;
        let (_, ax) = l.panes[0];
        let (cx, cy) = ((ax.x + ax.w / 2) as f64, (ax.y + ax.h / 2) as f64);
        let pts = [(-40.0, -30.0), (40.0, -30.0), (40.0, 30.0), (-40.0, 30.0)];
        v.pointer_down(&l, cx + pts[0].0, cy + pts[0].1, Button::Primary);
        for p in &pts[1..] {
            // Several moves per side, like a real drag.
            v.pointer_move(&l, cx + p.0, cy + p.1, Some(Button::Primary));
        }
        assert!(v.lasso.is_some());
        let img = v.compose_cpu(1200, 900);
        assert!(
            img.rgba.chunks(4).any(|p| p[..3] == LASSO),
            "outline is drawn"
        );
        let op = v.pointer_up().expect("filled");
        assert!(v.lasso.is_none());
        let k = op.writes[0].0[2];
        assert!(
            op.writes.iter().all(|(w, l)| w[2] == k && *l == 9),
            "one voxel slice"
        );
        // Inside filled, outside not.
        let at = |v: &Viewer, dx: f64, dy: f64| {
            v.seg
                .labels
                .get(v.world_at_pixel(&l, cx + dx, cy + dy).unwrap())
        };
        assert_eq!(at(&v, 0.0, 0.0), 9);
        assert_eq!(at(&v, 30.0, 20.0), 9);
        assert_ne!(at(&v, 60.0, 0.0), 9);
        // Area ≈ 80×60 px at the pane's mm/px over 0.8 mm voxels (±15 %).
        let mmpp = v.view(Plane::Axial, ax).mm_per_pixel;
        let expect = 80.0 * 60.0 * (mmpp / 0.8).powi(2);
        assert!(
            (op.writes.len() as f64 / expect - 1.0).abs() < 0.15,
            "{} vs {expect}",
            op.writes.len()
        );
        assert!(v.undo());
        assert_ne!(at(&v, 0.0, 0.0), 9);
    }

    #[test]
    fn a_lasso_in_world_points_fills_their_slice_not_the_crosshairs() {
        let (mut v, l) = setup();
        v.edit.tool = Tool::Lasso;
        v.edit.label = 9;
        let aff = v.image.affine();
        let c = v.cursor_voxel().unwrap();
        let k = if c[2] > 10 { c[2] - 8 } else { c[2] + 8 };
        let w = |x: u32, y: u32| aff.apply([f64::from(x), f64::from(y), f64::from(k)]);
        let pts = [w(c[0] - 4, c[1] - 4), w(c[0] + 4, c[1] - 4), w(c[0] + 4, c[1] + 4), w(c[0] - 4, c[1] + 4)];
        let op = v.lasso_world(&l, Plane::Axial, &pts).expect("filled");
        assert!(op.writes.iter().all(|(p, _)| p[2] == k), "on the points' slice");
        assert_eq!(v.seg.labels.get([c[0], c[1], k]), 9);
        assert_ne!(v.seg.labels.get(c), 9);
    }

    #[test]
    fn interpolation_fills_between_drawn_slices() {
        let (mut v, _) = setup();
        // Discs of radius 6 on slices 30 and 40, label 9, axial axis.
        let disc = |k: u32, r: f64| -> Vec<Voxel> {
            let mut out = Vec::new();
            for y in 30..70u32 {
                for x in 30..70u32 {
                    if ((x as f64 - 48.0).powi(2) + (y as f64 - 48.0).powi(2)).sqrt() <= r {
                        out.push([x, y, k]);
                    }
                }
            }
            out
        };
        v.edit.label = 9;
        v.edit.overwrite = true;
        let mut both = disc(30, 6.0);
        both.extend(disc(40, 10.0));
        v.commit_label(both, 9).unwrap();
        v.active_plane = Plane::Axial;
        let op = v.interpolate_label().expect("gap filled");
        let per_slice = |k: u32| op.writes.iter().filter(|(w, _)| w[2] == k).count();
        assert_eq!(per_slice(30) + per_slice(40), 0, "drawn slices untouched");
        // Radius grows linearly from 6 to 10: areas increase monotonically.
        let areas: Vec<usize> = (31..40).map(per_slice).collect();
        assert!(areas.windows(2).all(|w| w[0] <= w[1]), "{areas:?}");
        let mid = std::f64::consts::PI * 8.0f64.powi(2);
        assert!((areas[4] as f64 / mid - 1.0).abs() < 0.15, "{areas:?}");
        assert!(v.undo(), "one undo step");
        // Nothing to do when there is no gap.
        assert!(v.interpolate_label().is_some(), "redo-able again");
        v.edit.label = 77;
        assert!(v.interpolate_label().is_none());
        assert!(v.notice.as_deref().unwrap().contains("没有"));
    }

    #[test]
    fn interpolation_respects_locks_and_protection() {
        let (mut v, _) = setup();
        let sq = |k: u32| -> Vec<Voxel> {
            (40..56u32)
                .flat_map(|y| (40..56u32).map(move |x| [x, y, k]))
                .collect()
        };
        let mut both = sq(20);
        both.extend(sq(26));
        v.edit.label = 9;
        v.commit_label(both, 9);
        // A locked label 5 sits in the middle of the gap.
        v.commit_label(
            (44..48u32).flat_map(|y| (44..48u32).map(move |x| [x, y, 23])),
            5,
        );
        v.edit_label(5, |i| i.locked = true);
        v.active_plane = Plane::Axial;
        let op = v.interpolate_label().unwrap();
        assert!(
            op.writes.iter().all(|(w, _)| !(w[2] == 23
                && (44..48).contains(&w[0])
                && (44..48).contains(&w[1])))
        );
        assert_eq!(v.seg.labels.get([45, 45, 23]), 5);
    }

    #[test]
    fn the_intensity_window_restricts_painting() {
        let (mut v, l) = setup();
        v.edit.tool = Tool::Paint(crate::BrushKind::Sphere);
        v.edit.three_d = true;
        v.edit.radius_mm = 6.0;
        v.edit.label = 9;
        v.edit.intensity = Some((2500.0, 3500.0)); // white matter only
        let (_, ax) = l.panes[0];
        v.pointer_down(
            &l,
            (ax.x + ax.w / 2) as f64,
            (ax.y + ax.h / 2) as f64,
            Button::Primary,
        );
        let op = v.pointer_up().unwrap();
        assert!(
            op.writes
                .iter()
                .all(|(w, _)| (2500.0..=3500.0).contains(&v.image.value(*w)))
        );
        // Erasing ignores the window.
        v.edit.erase = true;
        v.pointer_down(
            &l,
            (ax.x + ax.w / 2) as f64,
            (ax.y + ax.h / 2) as f64,
            Button::Primary,
        );
        assert!(v.pointer_up().is_some());
    }

    #[test]
    fn merging_relabels_a_piece_or_everything() {
        let (mut v, l) = setup();
        let total = |v: &Viewer, lab: u16| {
            v.seg
                .labels
                .to_dense()
                .data
                .iter()
                .filter(|&&x| x == lab)
                .count()
        };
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
        let gm = total(&v, 3);
        v.edit.label = 8;
        // The sulcus splits the GM shell: the connected piece is part of it.
        let op = v.merge_label_at_cursor(true).unwrap();
        assert!(op.writes.len() < gm);
        assert_eq!(total(&v, 8), op.writes.len());
        assert!(v.undo());
        let op = v.merge_label_at_cursor(false).unwrap();
        assert_eq!(op.writes.len(), gm);
        assert_eq!(total(&v, 3), 0);
        // Locked sources and background are refused.
        v.undo();
        v.edit_label(3, |i| i.locked = true);
        assert!(v.merge_label_at_cursor(false).is_none());
    }
}
