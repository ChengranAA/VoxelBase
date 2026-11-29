//! Rhythm in the shell: the `vb_app::rhythm` motifs played over the seams
//! of the workflow (design board "Rhythm", `docs/HANDOFF.md` §2.4).
//!
//! Motion lives in the interface only: the images of the three views and
//! the 3D view are never animated, covered or interrupted.
//!
//! - ARRIVE: a newly opened image appears at once; around it a row of dots
//!   runs along every view's title strip and the file name in the header
//!   settles letter by letter, in an order seeded by the path (each file
//!   has its own melody).
//! - CADENCE: after saving, one ripple runs along the header from Save.
//! - NOTICE: a note addressed to me swells the Glyph's red dots once.
//! - DRIFT: after 30 s without input the background grid drifts faintly.
//! - Waiting (BREATH) is the dot wave of pane strips and the job chip,
//!   on the same tempo.
//!
//! Any key or click jumps every phrase to its end; nothing waits for
//! motion. `VOXELBASE_REDUCED_MOTION=1` turns phrases off entirely.

use std::time::{Duration, Instant};

use vb_app::dots::{DotField, Ink};
use vb_app::rhythm::{Motif, Phrase, TEMPO};

/// Seconds without input before the background starts to drift.
pub(crate) const IDLE_DRIFT: f64 = 30.0;
/// Redraw interval while drifting (slow motion needs few frames).
pub(crate) const DRIFT_FRAME: Duration = Duration::from_millis(160);

pub(crate) struct Motion {
    pub arrive: Option<(Instant, Phrase)>,
    /// An ARRIVE waiting for the image's first frame (its seed).
    pub arrive_queued: Option<u64>,
    pub cadence: Option<(Instant, Phrase)>,
    pub notice: Option<(Instant, Phrase)>,
    pub last_input: Instant,
    pub reduced: bool,
    /// A drift redraw is already scheduled.
    pub drift_scheduled: bool,
}

impl Motion {
    pub fn new() -> Self {
        Motion {
            arrive: None,
            arrive_queued: None,
            cadence: None,
            notice: None,
            last_input: Instant::now(),
            reduced: std::env::var("VOXELBASE_REDUCED_MOTION").is_ok_and(|v| v != "0"),
            drift_scheduled: false,
        }
    }

    /// Start `motif` (seeded) now, unless motion is reduced.
    pub fn play(&mut self, motif: Motif, seed: u64) {
        if self.reduced {
            return;
        }
        let slot = Some((Instant::now(), motif.seeded(seed)));
        match motif {
            Motif::Cadence => self.cadence = slot,
            Motif::Notice => self.notice = slot,
            // Breath and drift are continuous, not started per event.
            Motif::Arrive => self.arrive = slot,
            Motif::Leave | Motif::Breath | Motif::Drift => {}
        }
    }

    /// ARRIVE once the new image is first on screen (opening can take a
    /// while; the phrase must not be spent before anything shows).
    pub fn queue_arrive(&mut self, seed: u64) {
        if !self.reduced {
            self.arrive_queued = Some(seed);
        }
    }

    /// The first frame of a new image is being drawn now.
    pub fn shown(&mut self) {
        if let Some(seed) = self.arrive_queued.take() {
            self.play(Motif::Arrive, seed);
        }
    }

    /// A key or click: every phrase jumps to its end.
    pub fn input(&mut self) {
        self.arrive = None;
        self.arrive_queued = None;
        self.cadence = None;
        self.notice = None;
        self.last_input = Instant::now();
    }

    /// The pointer moved: not an interruption, but not idle either.
    pub fn moved(&mut self) {
        self.last_input = Instant::now();
    }

    /// The phrase in `slot` and its phase, while it is still playing.
    pub fn playing(slot: &Option<(Instant, Phrase)>) -> Option<(Phrase, f64)> {
        let (t0, ph) = slot.as_ref()?;
        let secs = t0.elapsed().as_secs_f64();
        (!ph.done(secs)).then(|| (*ph, ph.phase(secs)))
    }

    /// Seconds of drift so far (None while someone is working).
    pub fn drifting(&self) -> Option<f64> {
        if self.reduced {
            return None;
        }
        let idle = self.last_input.elapsed().as_secs_f64();
        (idle >= IDLE_DRIFT).then_some(idle - IDLE_DRIFT)
    }
}

/// Phase of the waiting wave (pane strips, job chip, busy marks): one
/// pass every two beats, so every busy indicator moves on the tempo.
pub(crate) fn breath_phase(clock: f64) -> f64 {
    TEMPO.beats(clock) / 2.0
}

/// ARRIVE along a title strip: a short bright run of `n` dots travelling
/// left to right once, each dot a little early or late by the seed.
pub(crate) fn strip_run(ph: Phrase, p: f64, n: usize) -> DotField {
    let front = p * 1.4;
    DotField::row((0..n).map(|k| {
        let at = k as f64 / n.max(1) as f64 + vb_app::dots::rand(ph.seed, k, 21) * 0.08;
        let behind = front - at;
        if behind < 0.0 {
            Ink::Clear
        } else {
            Ink::Paper((1.0 - behind * 4.0).clamp(0.0, 1.0) as f32)
        }
    }))
}

/// ARRIVE for a line of text: the opacity of character `i`, which settles
/// at its own seeded moment in the first 80 % of the phrase.
pub(crate) fn settle(ph: Phrase, p: f64, i: usize) -> f32 {
    let at = vb_app::dots::rand(ph.seed, i, 22) * 0.6;
    ((p - at) / 0.2).clamp(0.15, 1.0) as f32
}

/// How long a ripple in the reserve area lasts: two beats.
pub(crate) fn ripple_life() -> f64 {
    2.0 * TEMPO.beat()
}

/// How far a ripple travels in its life, logical px.
const RIPPLE_REACH: f32 = 150.0;

/// The reserve area's dot field (design board "Quiet fill", option A):
/// brightness of the dot at (`x`, `y`) in an area `h` tall, the `k`-th
/// dot. Denser than the ground grid and fading out towards the top; while
/// idle every dot breathes on its own phase; the pointer leaves ripples
/// (`(x, y, age)`), rings that run out and fade within two beats.
pub(crate) fn fill_alpha(
    x: f32,
    y: f32,
    h: f32,
    k: usize,
    drift: Option<f64>,
    ripples: &[(f32, f32, f64)],
) -> f32 {
    // 0 at the bottom edge, 1 at the top.
    let up = (1.0 - y / h.max(1.0)).clamp(0.0, 1.0);
    let fade = if up < 0.45 {
        1.0 - up / 0.45 * 0.65
    } else {
        0.35 * (1.0 - (up - 0.45) / 0.55)
    };
    let mut a = 0.22 * fade;
    if let Some(t) = drift {
        let fade_in = (TEMPO.beats(t) / 2.0).min(1.0) as f32;
        let ph = TEMPO.beats(t) / 8.0 + vb_app::dots::rand(3, k, 15);
        let w = (0.5 - 0.5 * (std::f64::consts::TAU * ph).cos()) as f32;
        a *= 1.0 + fade_in * (w * 0.8 - 0.4);
    }
    let life = ripple_life();
    for &(rx, ry, age) in ripples {
        if !(0.0..life).contains(&age) {
            continue;
        }
        let p = (age / life) as f32;
        let r = p * RIPPLE_REACH;
        let d = ((x - rx).powi(2) + (y - ry).powi(2)).sqrt();
        let ring = (-((d - r) / 9.0).powi(2)).exp();
        a += 0.5 * (1.0 - p) * ring * (0.4 + 0.6 * fade);
    }
    a.min(0.9)
}

/// CADENCE along a row of `n` dots, rippling from the right end.
pub(crate) fn cadence_row(ph: Phrase, p: f64, n: usize) -> DotField {
    let base = DotField::new(n, 1);
    ph.from(n as f32 - 1.0, 0.0).at(&base, &base, p, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_ends_phrases_and_reduced_motion_plays_none() {
        let mut m = Motion::new();
        m.reduced = false;
        m.play(Motif::Cadence, 2);
        assert!(Motion::playing(&m.cadence).is_some());
        m.input();
        assert!(Motion::playing(&m.cadence).is_none());
        m.reduced = true;
        m.play(Motif::Notice, 3);
        assert!(m.notice.is_none());
        assert!(m.drifting().is_none());
    }

    #[test]
    fn arrival_runs_once_and_settles() {
        let ph = Motif::Arrive.seeded(5);
        assert_eq!(strip_run(ph, 0.0, 40).lit(), 0);
        let mid = strip_run(ph, 0.4, 40);
        // A short bright run near the front; behind and ahead are dark.
        assert!(mid.get(19, 0).visible());
        assert!(!mid.get(2, 0).visible() && !mid.get(39, 0).visible());
        assert_eq!(strip_run(ph, 1.0, 40).lit(), 0, "the run has left");
        assert!(settle(ph, 0.0, 3) < 0.2);
        assert_eq!(settle(ph, 1.0, 3), 1.0);
        let mut m = Motion::new();
        m.reduced = false;
        m.queue_arrive(1);
        assert!(m.arrive.is_none());
        m.shown();
        assert!(Motion::playing(&m.arrive).is_some());
        m.input();
        assert!(m.arrive.is_none());
    }

    #[test]
    fn the_fill_fades_up_ripples_and_breathes() {
        let h = 400.0;
        let bottom = fill_alpha(50.0, 398.0, h, 0, None, &[]);
        let middle = fill_alpha(50.0, 200.0, h, 0, None, &[]);
        let top = fill_alpha(50.0, 2.0, h, 0, None, &[]);
        assert!(bottom > middle && middle > top, "{bottom} {middle} {top}");
        assert!(top < 0.01);
        // A ripple brightens the dots on its ring, then is gone.
        let life = ripple_life();
        let age = life * 0.4;
        let r = (age / life) as f32 * RIPPLE_REACH;
        let on = fill_alpha(100.0 + r, 300.0, h, 1, None, &[(100.0, 300.0, age)]);
        let off = fill_alpha(100.0 + r, 300.0, h, 1, None, &[]);
        assert!(on > off + 0.1, "{on} {off}");
        let old = fill_alpha(100.0 + r, 300.0, h, 1, None, &[(100.0, 300.0, life * 1.1)]);
        assert_eq!(old, off);
        // Idle: dots differ from their still brightness, by at most 40 %.
        let still = fill_alpha(50.0, 380.0, h, 7, None, &[]);
        let breathing: Vec<f32> = (0..20)
            .map(|i| fill_alpha(50.0, 380.0, h, 7, Some(2.0 + i as f64 * 0.3), &[]))
            .collect();
        assert!(breathing.iter().any(|a| (a - still).abs() > 0.01));
        assert!(breathing.iter().all(|a| (a - still).abs() <= still * 0.41));
    }

    #[test]
    fn cadence_ripples_from_the_right() {
        let ph = Motif::Cadence.seeded(0);
        let early = cadence_row(ph, 0.05, 40);
        let right = (30..40).filter(|&c| early.get(c, 0).visible()).count();
        let left = (0..10).filter(|&c| early.get(c, 0).visible()).count();
        assert!(right > left, "right {right} left {left}");
    }
}
