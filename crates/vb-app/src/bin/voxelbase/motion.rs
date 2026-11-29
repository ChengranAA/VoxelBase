//! Rhythm in the shell: the `vb_app::rhythm` motifs played over the seams
//! of the workflow (design board "Rhythm", `docs/HANDOFF.md` §2.4).
//!
//! - ARRIVE: a newly opened image emerges through the dots, centre first,
//!   in an order seeded by its path (each file has its own melody).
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
    pub cadence: Option<(Instant, Phrase)>,
    pub notice: Option<(Instant, Phrase)>,
    pub last_input: Instant,
    pub reduced: bool,
    /// A drift redraw is already scheduled.
    pub drift_scheduled: bool,
    /// An ARRIVE waiting for the image's first frame (its seed).
    pub arrive_queued: Option<u64>,
}

impl Motion {
    pub fn new() -> Self {
        Motion {
            arrive: None,
            cadence: None,
            notice: None,
            last_input: Instant::now(),
            reduced: std::env::var("VOXELBASE_REDUCED_MOTION").is_ok_and(|v| v != "0"),
            drift_scheduled: false,
            arrive_queued: None,
        }
    }

    /// Start `motif` (seeded) now, unless motion is reduced.
    pub fn play(&mut self, motif: Motif, seed: u64) {
        if self.reduced {
            return;
        }
        let slot = Some((Instant::now(), motif.seeded(seed)));
        match motif {
            Motif::Arrive => self.arrive = slot,
            Motif::Cadence => self.cadence = slot,
            Motif::Notice => self.notice = slot,
            // Breath and drift are continuous, not started per event.
            Motif::Leave | Motif::Breath | Motif::Drift => {}
        }
    }

    /// ARRIVE once the image is first on screen (opening can take a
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

/// ARRIVE over a `w × h` (logical px) image: ink dots covering it give
/// way centre first. `pitch` is the cover's grid; dots overlap so the
/// cover starts solid.
pub(crate) fn arrive_cover(ph: Phrase, p: f64, w: f32, h: f32, pitch: f32) -> DotField {
    let cols = (w / pitch).ceil() as usize + 1;
    let rows = (h / pitch).ceil() as usize + 1;
    let from = DotField::filled(cols, rows, Ink::Data(0x040404));
    let to = DotField::new(cols, rows);
    ph.at(&from, &to, p, false)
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
        m.play(Motif::Arrive, 1);
        m.play(Motif::Cadence, 2);
        assert!(Motion::playing(&m.arrive).is_some());
        m.input();
        assert!(Motion::playing(&m.arrive).is_none());
        assert!(Motion::playing(&m.cadence).is_none());
        m.reduced = true;
        m.play(Motif::Notice, 3);
        assert!(m.notice.is_none());
        assert!(m.drifting().is_none());
    }

    #[test]
    fn the_cover_starts_solid_and_clears() {
        let ph = Motif::Arrive.seeded(7);
        let start = arrive_cover(ph, 0.0, 100.0, 60.0, 10.0);
        assert!(start.ink.iter().all(|i| *i == Ink::Data(0x040404)));
        let end = arrive_cover(ph, 1.0, 100.0, 60.0, 10.0);
        assert!(end.ink.iter().all(|i| !i.visible()));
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
