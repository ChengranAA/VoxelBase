//! A card's rows coming closer under the pointer (board Views 01 A, card
//! `card.rows`): the row under the pointer grows from its left edge, its
//! neighbours a little, and a line of detail fades in at its end.
//!
//! Each row's progress runs at a steady pace towards its target, so a
//! pointer that moves on part-way turns every row round from where it is
//! (the standard form of a reversible animation); the drawn size is that
//! progress through SETTLE.

use super::clock::Instant;
use vb_app::ease::SETTLE;

/// How much larger the row under the pointer is drawn.
pub(super) const LIFT: f32 = 0.28;
/// How much larger its neighbours are drawn.
const NEAR: f32 = 0.08;

#[derive(Clone, Copy)]
struct Row {
    /// Progress (0 at rest, 1 under the pointer) at `at`.
    from: f32,
    at: Instant,
    to: f32,
}

pub(super) struct RowLens<const N: usize> {
    hover: Option<usize>,
    rows: [Row; N],
}

impl<const N: usize> Default for RowLens<N> {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            hover: None,
            rows: [Row {
                from: 0.0,
                at: now,
                to: 0.0,
            }; N],
        }
    }
}

fn secs() -> f64 {
    vb_app::motion::CARD_ROWS.secs()
}

/// The progress at which SETTLE reaches `share` of the way.
fn settle_inverse(share: f32) -> f32 {
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..32 {
        let mid = (lo + hi) / 2.0;
        if (SETTLE.at(mid) as f32) < share {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi as f32
}

impl<const N: usize> RowLens<N> {
    #[cfg(test)]
    fn hovered(&self) -> Option<usize> {
        self.hover
    }

    fn progress_at(row: &Row, now: Instant) -> f32 {
        let step = (now.duration_since(row.at).as_secs_f64() / secs()) as f32;
        if row.to >= row.from {
            (row.from + step).min(row.to)
        } else {
            (row.from - step).max(row.to)
        }
    }

    /// Point at row `index` (or at none). Returns whether anything changed.
    pub(super) fn set(&mut self, index: Option<usize>) -> bool {
        if self.hover == index {
            return false;
        }
        self.hover = index;
        let now = Instant::now();
        let near = settle_inverse(NEAR / LIFT);
        for (i, row) in self.rows.iter_mut().enumerate() {
            let from = Self::progress_at(row, now);
            let to = match index {
                Some(h) if h == i => 1.0,
                Some(h) if h.abs_diff(i) == 1 => near,
                _ => 0.0,
            };
            *row = Row { from, at: now, to };
        }
        true
    }

    /// Leave row `index`: only if it is the one pointed at (moving from row
    /// to row may report the new row before the old one).
    pub(super) fn leave(&mut self, index: usize) -> bool {
        self.hover == Some(index) && self.set(None)
    }

    /// Row `index`'s progress, 0..1 (linear in time).
    pub(super) fn progress(&self, index: usize) -> f32 {
        Self::progress_at(&self.rows[index], Instant::now())
    }

    /// How large row `index` is drawn: 1 at rest, 1 + LIFT under the
    /// pointer. With motion reduced, rows keep their size.
    pub(super) fn scale(&self, index: usize, reduced: bool) -> f32 {
        if reduced {
            return 1.0;
        }
        1.0 + LIFT * SETTLE.at(self.progress(index) as f64) as f32
    }

    /// Opacity of row `index`'s detail: only the row under the pointer
    /// shows one; with motion reduced it is there at once.
    pub(super) fn detail(&self, index: usize, reduced: bool) -> f32 {
        if reduced {
            return if self.hover == Some(index) { 1.0 } else { 0.0 };
        }
        let p = self.progress(index);
        // Neighbours stop part-way; their detail stays hidden.
        let near = settle_inverse(NEAR / LIFT);
        let q = ((p - near) / (1.0 - near)).clamp(0.0, 1.0);
        SETTLE.at(q as f64) as f32
    }

    /// Whether any row is still on its way.
    pub(super) fn moving(&self) -> bool {
        let now = Instant::now();
        self.rows
            .iter()
            .any(|r| (Self::progress_at(r, now) - r.to).abs() > 1e-4)
    }

    /// The furthest-from-rest progress of a row still moving (for traces).
    pub(super) fn trace(&self) -> Option<f32> {
        if !self.moving() {
            return None;
        }
        self.hover.map(|h| self.progress(h)).or_else(|| {
            (0..N)
                .map(|i| self.progress(i))
                .fold(None, |a: Option<f32>, p| Some(a.map_or(p, |a| a.max(p))))
        })
    }
}

/// One thing opening and closing at a steady pace (0 shut, 1 open), so
/// a pointer that leaves part-way turns it round from where it is; how long
/// a full run takes comes from its motion card.
pub(super) struct Fold {
    row: Row,
    secs: f64,
}

impl Fold {
    pub(super) fn new(spec: &vb_app::motion::Spec) -> Self {
        Self {
            row: Row {
                from: 0.0,
                at: Instant::now(),
                to: 0.0,
            },
            secs: spec.secs(),
        }
    }

    fn at(&self, now: Instant) -> f32 {
        let step = (now.duration_since(self.row.at).as_secs_f64() / self.secs) as f32;
        let r = &self.row;
        if r.to >= r.from {
            (r.from + step).min(r.to)
        } else {
            (r.from - step).max(r.to)
        }
    }

    /// Open or shut. Returns whether anything changed.
    pub(super) fn set(&mut self, open: bool) -> bool {
        let to = if open { 1.0 } else { 0.0 };
        if self.row.to == to {
            return false;
        }
        let now = Instant::now();
        self.row = Row {
            from: self.at(now),
            at: now,
            to,
        };
        true
    }

    /// Progress drawn through SETTLE; with motion reduced it is there at once.
    pub(super) fn eased(&self, reduced: bool) -> f32 {
        if reduced {
            return self.row.to;
        }
        SETTLE.at(self.at(Instant::now()) as f64) as f32
    }

    pub(super) fn moving(&self) -> bool {
        (self.at(Instant::now()) - self.row.to).abs() > 1e-4
    }

    /// Linear progress while moving (for traces).
    pub(super) fn trace(&self) -> Option<f32> {
        self.moving().then(|| self.at(Instant::now()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbours_stop_at_their_share() {
        let near = settle_inverse(NEAR / LIFT);
        let drawn = 1.0 + LIFT * SETTLE.at(near as f64) as f32;
        assert!((drawn - (1.0 + NEAR)).abs() < 1e-4, "{drawn}");
    }

    #[test]
    fn turning_round_keeps_the_size() {
        let mut lens = RowLens::<4>::default();
        lens.set(Some(1));
        let before = lens.scale(1, false);
        lens.set(Some(2));
        let after = lens.scale(1, false);
        assert!((before - after).abs() < 0.01, "{before} → {after}");
    }

    #[test]
    fn leaving_another_row_does_nothing() {
        let mut lens = RowLens::<4>::default();
        lens.set(Some(2));
        assert!(!lens.leave(1));
        assert_eq!(lens.hovered(), Some(2));
        assert!(lens.leave(2));
        assert_eq!(lens.hovered(), None);
    }

    #[test]
    fn a_fold_turns_round_where_it_is() {
        let mut f = Fold::new(&vb_app::motion::LAYOUT_BAR);
        assert!(f.set(true));
        assert!(!f.set(true));
        let before = f.eased(false);
        f.set(false);
        assert!((f.eased(false) - before).abs() < 0.01);
        assert_eq!(f.eased(true), 0.0);
    }

    #[test]
    fn reduced_motion_keeps_rows_still() {
        let mut lens = RowLens::<4>::default();
        lens.set(Some(0));
        assert_eq!(lens.scale(0, true), 1.0);
        assert_eq!(lens.detail(0, true), 1.0);
        assert_eq!(lens.detail(1, true), 0.0);
    }
}
