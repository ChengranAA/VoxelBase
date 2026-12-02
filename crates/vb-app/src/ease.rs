//! Speed curves for interface transitions (design board "Transitions").
//!
//! Three curves, their lengths taken from the rhythm's beat (96 BPM):
//!
//! - [`SETTLE`]: what arrives (cards, panels, a page's content). Fast at
//!   once, then comes to rest. Half a beat, 312 ms.
//! - [`LEAVE`]: what goes. Starts slowly and speeds off, twice as quick as
//!   arriving: a quarter beat, 156 ms.
//! - [`GLIDE`]: what moves from one place to another (the page tab's
//!   highlight, the wordmark between the start screen and the header).
//!   Slow at both ends. Three eighths of a beat, 234 ms.
//!
//! Elements that come one after another are a sixteenth of a beat apart
//! ([`STAGGER`], 39 ms). Images are never animated: they appear or vanish.

use crate::rhythm::TEMPO;

/// A CSS-style cubic Bézier speed curve from (0, 0) to (1, 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    /// Length in beats.
    pub beats: f64,
}

pub const SETTLE: Curve = Curve {
    x1: 0.16,
    y1: 1.0,
    x2: 0.3,
    y2: 1.0,
    beats: 0.5,
};

pub const LEAVE: Curve = Curve {
    x1: 0.7,
    y1: 0.0,
    x2: 0.84,
    y2: 0.0,
    beats: 0.25,
};

pub const GLIDE: Curve = Curve {
    x1: 0.65,
    y1: 0.0,
    x2: 0.35,
    y2: 1.0,
    beats: 0.375,
};

/// Opening with a little give: past the end by about 3 % and back
/// (board SegLayer 03′ A2, the label list). Only for something pushed
/// open in place; it closes on LEAVE.
pub const SPRING_OUT: Curve = Curve {
    x1: 0.3,
    y1: 1.4,
    x2: 0.5,
    y2: 1.0,
    beats: 0.5,
};

/// Seconds between elements that arrive one after another: a sixteenth
/// of a beat.
pub const STAGGER: f64 = 0.625 / 16.0;

impl Curve {
    /// Length in seconds.
    pub fn secs(&self) -> f64 {
        self.beats * TEMPO.beat()
    }

    /// Progress (0 → 1) at time fraction `x` (0 → 1).
    pub fn at(&self, x: f64) -> f64 {
        if x <= 0.0 {
            return 0.0;
        }
        if x >= 1.0 {
            return 1.0;
        }
        let bez = |a: f64, b: f64, t: f64| {
            let u = 1.0 - t;
            3.0 * a * t * u * u + 3.0 * b * t * t * u + t * t * t
        };
        let slope = |a: f64, b: f64, t: f64| {
            let u = 1.0 - t;
            3.0 * a * u * u + 6.0 * (b - a) * t * u + 3.0 * (1.0 - b) * t * t
        };
        // Solve x(t) = x: Newton, then bisection if the slope is flat.
        let mut t = x;
        for _ in 0..8 {
            let d = slope(self.x1, self.x2, t);
            if d.abs() < 1e-7 {
                break;
            }
            t = (t - (bez(self.x1, self.x2, t) - x) / d).clamp(0.0, 1.0);
        }
        if (bez(self.x1, self.x2, t) - x).abs() > 1e-6 {
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..40 {
                t = 0.5 * (lo + hi);
                if bez(self.x1, self.x2, t) < x {
                    lo = t;
                } else {
                    hi = t;
                }
            }
        }
        bez(self.y1, self.y2, t)
    }

    /// Progress at `secs` after a transition began, for a part that waits
    /// `delay` seconds and then runs this curve.
    pub fn after(&self, secs: f64, delay: f64) -> f64 {
        self.at((secs - delay) / self.secs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_run_from_zero_to_one_without_going_back() {
        for c in [SETTLE, LEAVE, GLIDE] {
            assert_eq!(c.at(0.0), 0.0);
            assert_eq!(c.at(1.0), 1.0);
            let mut last = 0.0;
            for k in 1..=200 {
                let v = c.at(k as f64 / 200.0);
                assert!(v >= last - 1e-9, "{c:?} at {k}");
                assert!((-1e-9..=1.0 + 1e-9).contains(&v));
                last = v;
            }
        }
    }

    #[test]
    fn each_curve_has_its_character() {
        // Arriving is mostly done early; leaving has barely begun halfway;
        // gliding passes the middle at the middle.
        assert!(SETTLE.at(0.25) > 0.75, "{}", SETTLE.at(0.25));
        assert!(LEAVE.at(0.5) < 0.2, "{}", LEAVE.at(0.5));
        assert!((GLIDE.at(0.5) - 0.5).abs() < 1e-6);
        assert!(GLIDE.at(0.1) < 0.05 && GLIDE.at(0.9) > 0.95);
    }

    #[test]
    fn lengths_follow_the_beat() {
        assert!((SETTLE.secs() - 0.3125).abs() < 1e-12);
        assert!((LEAVE.secs() - 0.15625).abs() < 1e-12);
        assert!((GLIDE.secs() - 0.234375).abs() < 1e-12);
        assert!((TEMPO.beat() / 16.0 - STAGGER).abs() < 1e-12);
        assert_eq!(SETTLE.after(0.1, 0.2), 0.0);
        assert_eq!(SETTLE.after(1.0, 0.2), 1.0);
    }
}
