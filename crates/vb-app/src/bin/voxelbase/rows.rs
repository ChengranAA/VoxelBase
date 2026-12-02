//! A card's rows coming closer under the pointer (board Views 01 A, card
//! `card.rows`): the row under the pointer grows from its left edge, its
//! neighbours a little, and a line of detail fades in at its end.
//!
//! Each row follows its target as a critically damped spring: pointing
//! somewhere else part-way bends every row round from where it is and as
//! fast as it was going, with no jump in speed and no hard stop at the end
//! (the stepped curve it replaced turned round in one frame and arrived at
//! full speed on the way back, which read as a stutter). A run from rest
//! settles within its card's length.

use super::clock::Instant;

/// How much larger the row under the pointer is drawn.
pub(super) const LIFT: f32 = 0.28;
/// How much larger its neighbours are drawn.
const NEAR: f32 = 0.08;

/// `ω·t` at which a run from rest is within 1/1000 of its target:
/// (1 + K)·e^(−K) = 0.001.
const SETTLED: f64 = 9.24;

/// One value following its target: x(t) = to + (c1 + c2·t)·e^(−ωt).
#[derive(Clone, Copy)]
struct Spring {
    x0: f64,
    v0: f64,
    at: Instant,
    to: f64,
}

impl Spring {
    fn rest(now: Instant) -> Self {
        Self {
            x0: 0.0,
            v0: 0.0,
            at: now,
            to: 0.0,
        }
    }

    /// Position and velocity at `now`, for stiffness `w` (1/s).
    fn state(&self, now: Instant, w: f64) -> (f64, f64) {
        let t = now.duration_since(self.at).as_secs_f64();
        let c1 = self.x0 - self.to;
        let c2 = self.v0 + w * c1;
        let e = (-w * t).exp();
        (self.to + (c1 + c2 * t) * e, (c2 - w * (c1 + c2 * t)) * e)
    }

    /// Head for `to` from wherever it is, keeping its speed.
    fn retarget(&mut self, to: f64, now: Instant, w: f64) {
        let (x, v) = self.state(now, w);
        *self = Self {
            x0: x,
            v0: v,
            at: now,
            to,
        };
    }

    fn value(&self, now: Instant, w: f64) -> f32 {
        let (x, v) = self.state(now, w);
        if (x - self.to).abs() < 1e-3 && v.abs() < 1e-2 {
            self.to as f32
        } else {
            x as f32
        }
    }

    fn moving(&self, now: Instant, w: f64) -> bool {
        let (x, v) = self.state(now, w);
        (x - self.to).abs() >= 1e-3 || v.abs() >= 1e-2
    }
}

/// Stiffness for a spring that settles in `secs`.
fn stiffness(secs: f64) -> f64 {
    SETTLED / secs
}

pub(super) struct RowLens<const N: usize> {
    hover: Option<usize>,
    rows: [Spring; N],
}

impl<const N: usize> Default for RowLens<N> {
    fn default() -> Self {
        Self {
            hover: None,
            rows: [Spring::rest(Instant::now()); N],
        }
    }
}

fn w() -> f64 {
    stiffness(vb_app::motion::CARD_ROWS.secs())
}

impl<const N: usize> RowLens<N> {
    #[cfg(test)]
    fn hovered(&self) -> Option<usize> {
        self.hover
    }

    /// Point at row `index` (or at none). Returns whether anything changed.
    pub(super) fn set(&mut self, index: Option<usize>) -> bool {
        if self.hover == index {
            return false;
        }
        self.hover = index;
        let now = Instant::now();
        let near = f64::from(NEAR / LIFT);
        for (i, row) in self.rows.iter_mut().enumerate() {
            let to = match index {
                Some(h) if h == i => 1.0,
                Some(h) if h.abs_diff(i) == 1 => near,
                _ => 0.0,
            };
            row.retarget(to, now, w());
        }
        true
    }

    /// Leave row `index`: only if it is the one pointed at (moving from row
    /// to row may report the new row before the old one).
    pub(super) fn leave(&mut self, index: usize) -> bool {
        self.hover == Some(index) && self.set(None)
    }

    /// How far row `index` has come (0 at rest, 1 under the pointer).
    pub(super) fn progress(&self, index: usize) -> f32 {
        self.rows[index].value(Instant::now(), w())
    }

    /// How large row `index` is drawn: 1 at rest, 1 + LIFT under the
    /// pointer. With motion reduced, rows keep their size.
    pub(super) fn scale(&self, index: usize, reduced: bool) -> f32 {
        if reduced {
            return 1.0;
        }
        1.0 + LIFT * self.progress(index).max(0.0)
    }

    /// Opacity of row `index`'s detail: only the row under the pointer
    /// shows one; with motion reduced it is there at once.
    pub(super) fn detail(&self, index: usize, reduced: bool) -> f32 {
        if reduced {
            return if self.hover == Some(index) { 1.0 } else { 0.0 };
        }
        // Neighbours stop part-way; their detail stays hidden.
        let near = NEAR / LIFT;
        ((self.progress(index) - near) / (1.0 - near)).clamp(0.0, 1.0)
    }

    /// Whether any row is still on its way.
    pub(super) fn moving(&self) -> bool {
        let now = Instant::now();
        self.rows.iter().any(|r| r.moving(now, w()))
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

/// One thing opening and closing (0 shut, 1 open) on the same spring, so a
/// pointer that leaves part-way bends it round from where it is; how long
/// a run from rest takes comes from its motion card.
pub(super) struct Fold {
    spring: Spring,
    w: f64,
    /// Stiffness on the way shut (the same as `w` unless set).
    close_w: f64,
}

impl Fold {
    pub(super) fn new(spec: &vb_app::motion::Spec) -> Self {
        let w = stiffness(spec.secs());
        Self {
            spring: Spring::rest(Instant::now()),
            w,
            close_w: w,
        }
    }

    /// Shut faster than it opens: a run from open settles in `fraction`
    /// of the card's length. Turning round keeps position and speed.
    pub(super) fn closing_faster(mut self, fraction: f64) -> Self {
        self.close_w = self.w / fraction;
        self
    }

    /// The stiffness of the run under way.
    fn w(&self) -> f64 {
        if self.spring.to == 0.0 {
            self.close_w
        } else {
            self.w
        }
    }

    /// Open or shut. Returns whether anything changed.
    pub(super) fn set(&mut self, open: bool) -> bool {
        let to = if open { 1.0 } else { 0.0 };
        if self.spring.to == to {
            return false;
        }
        // Where it is and how fast, on the spring it was on.
        self.spring.retarget(to, Instant::now(), self.w());
        true
    }

    /// Where it is going: open or shut.
    pub(super) fn target(&self) -> bool {
        self.spring.to == 1.0
    }

    /// Open or shut at once, with no run (nothing on screen to move).
    pub(super) fn snap(&mut self, open: bool) {
        let to = if open { 1.0 } else { 0.0 };
        self.spring = Spring {
            x0: to,
            v0: 0.0,
            at: Instant::now(),
            to,
        };
    }

    /// How open it is drawn; with motion reduced it is there at once.
    pub(super) fn eased(&self, reduced: bool) -> f32 {
        if reduced {
            return self.spring.to as f32;
        }
        self.spring.value(Instant::now(), self.w()).clamp(0.0, 1.0)
    }

    pub(super) fn moving(&self) -> bool {
        self.spring.moving(Instant::now(), self.w())
    }

    /// Progress while moving (for traces).
    pub(super) fn trace(&self) -> Option<f32> {
        self.moving()
            .then(|| self.spring.value(Instant::now(), self.w()))
    }
}

/// Something pushed open in place on a curve with a little give (the
/// label list, board SegLayer 03′ A2): it opens on SPRING_OUT, slightly
/// past 1 and back, and closes on LEAVE in half the time. Turned round
/// part-way, the new run starts where it is.
pub(super) struct Reveal {
    open: bool,
    from: f32,
    at: Instant,
}

impl Default for Reveal {
    fn default() -> Self {
        Self {
            open: false,
            from: 0.0,
            at: Instant::now(),
        }
    }
}

impl Reveal {
    fn secs(&self) -> f64 {
        let c = vb_app::ease::SPRING_OUT.secs();
        if self.open { c } else { c * 0.5 }
    }

    /// Seconds into the run under way.
    pub(super) fn elapsed(&self) -> f64 {
        self.at.elapsed().as_secs_f64()
    }

    /// How open (0 shut, 1 open, a little over 1 while springing out).
    pub(super) fn value(&self, reduced: bool) -> f32 {
        self.value_at(Instant::now(), reduced)
    }

    fn value_at(&self, now: Instant, reduced: bool) -> f32 {
        let target = if self.open { 1.0 } else { 0.0 };
        if reduced {
            return target;
        }
        let x = now.duration_since(self.at).as_secs_f64() / self.secs();
        let from = self.from;
        if self.open {
            from + (1.0 - from) * vb_app::ease::SPRING_OUT.at(x) as f32
        } else {
            from * (1.0 - vb_app::ease::LEAVE.at(x) as f32)
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    /// Open or shut; returns whether that changed anything.
    pub(super) fn set(&mut self, open: bool) -> bool {
        if self.open == open {
            return false;
        }
        self.from = self.value(false).clamp(0.0, 1.0);
        self.open = open;
        self.at = Instant::now();
        true
    }

    pub(super) fn moving(&self) -> bool {
        self.elapsed() < self.secs()
    }
}

/// A list stepping sideways (folder.step): an offset in steps that springs
/// back to 0. A new step adds to wherever it is, keeping its speed, so a
/// step back part-way turns round where it is.
pub(super) struct Step {
    spring: Spring,
    w: f64,
}

impl Step {
    pub(super) fn new(spec: &vb_app::motion::Spec) -> Self {
        Self {
            spring: Spring::rest(Instant::now()),
            w: stiffness(spec.secs()),
        }
    }

    /// One step in (+1: the new list comes from the right) or out (−1).
    pub(super) fn push(&mut self, dir: f64) {
        let now = Instant::now();
        let (x, v) = self.spring.state(now, self.w);
        self.spring = Spring {
            x0: (x + dir).clamp(-1.0, 1.0),
            v0: v,
            at: now,
            to: 0.0,
        };
    }

    /// The offset now, in steps (0 at rest).
    pub(super) fn offset(&self) -> f32 {
        self.spring.value(Instant::now(), self.w)
    }

    pub(super) fn moving(&self) -> bool {
        self.spring.moving(Instant::now(), self.w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_round_keeps_the_speed() {
        // Position and speed carry over a retarget: no jump, no kink.
        let now = Instant::now();
        let w = 30.0;
        let mut s = Spring::rest(now);
        s.retarget(1.0, now, w);
        let later = now + std::time::Duration::from_millis(60);
        let before = s.state(later, w);
        s.retarget(0.0, later, w);
        let after = s.state(later, w);
        assert!((before.0 - after.0).abs() < 1e-9 && (before.1 - after.1).abs() < 1e-9);
    }

    #[test]
    fn a_run_settles_within_its_card() {
        let now = Instant::now();
        let w = stiffness(0.3);
        let mut s = Spring::rest(now);
        s.retarget(1.0, now, w);
        let end = now + std::time::Duration::from_millis(300);
        assert!((s.state(end, w).0 - 1.0).abs() <= 1e-3);
        // Never overshoots.
        for ms in 0..300 {
            let x = s.state(now + std::time::Duration::from_millis(ms), w).0;
            assert!(x <= 1.0 + 1e-9, "{x}");
        }
    }

    #[test]
    fn a_fold_closing_faster_shuts_in_its_share_of_the_card() {
        let spec = vb_app::motion::D3_FOLD;
        let mut f = Fold::new(&spec).closing_faster(0.6);
        f.snap(true);
        f.set(false);
        let at = f.spring.at;
        let shut = at + std::time::Duration::from_secs_f64(spec.secs() * 0.6);
        assert!(f.spring.state(shut, f.w()).0.abs() <= 1e-3);
        // Opened again, it takes the whole card.
        f.snap(false);
        f.set(true);
        let at = f.spring.at;
        let early = at + std::time::Duration::from_secs_f64(spec.secs() * 0.6);
        assert!(f.spring.state(early, f.w()).0 < 0.999);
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
    fn a_reveal_springs_past_and_settles() {
        let mut r = Reveal::default();
        assert!(r.set(true));
        let mid = r.at + std::time::Duration::from_secs_f64(vb_app::ease::SPRING_OUT.secs() * 0.6);
        assert!(r.value_at(mid, false) > 1.0, "{}", r.value_at(mid, false));
        let end = r.at + std::time::Duration::from_secs(1);
        assert!((r.value_at(end, false) - 1.0).abs() < 1e-6);
        // Shut part-way: it starts from where it is.
        let before = r.value(false);
        r.set(false);
        assert!((r.value(false) - before).abs() < 0.05);
        assert_eq!(r.value(true), 0.0);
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
