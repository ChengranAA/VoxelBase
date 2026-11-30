//! Rhythm: generated dot motion that pads the seams of the workflow.
//!
//! No interface is seamless: files load, results compute, panels open and
//! close, the user stops to think. Instead of hiding the seams we play a
//! short generated phrase over them, all on one tempo, so the work keeps a
//! pulse (`docs/HANDOFF.md` §2.4, design board "Rhythm").
//!
//! - One clock: [`TEMPO`], 96 BPM, a beat is 625 ms. Every motif lasts a
//!   whole number of beats.
//! - Never blocking: a phrase is a pure function of its phase; the shell
//!   jumps it to the end ([`Phrase::finish`]) on any input.
//! - Generated, not repeated: dot order comes from a seed (the file, the
//!   action), so the same file always plays the same melody.
//! - Not over image data, and still when the system asks for reduced motion
//!   ([`Phrase::at`] with `reduced = true` returns the end state).

use crate::dots::{DotField, Ink, rand};

/// The tempo every motif is played at.
pub const TEMPO: Conductor = Conductor { bpm: 96.0 };

/// The clock: converts seconds to beats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conductor {
    pub bpm: f64,
}

impl Conductor {
    pub const fn new(bpm: f64) -> Self {
        Conductor { bpm }
    }

    /// Length of one beat in seconds.
    pub fn beat(&self) -> f64 {
        60.0 / self.bpm
    }

    /// Beats elapsed after `secs`.
    pub fn beats(&self, secs: f64) -> f64 {
        secs / self.beat()
    }

    /// Progress 0..1 through a motif of `len` beats, `secs` after it began
    /// (clamped; looping motifs wrap instead).
    pub fn phase(&self, secs: f64, len: f64, looping: bool) -> f64 {
        let p = self.beats(secs.max(0.0)) / len.max(1e-9);
        if looping {
            p.rem_euclid(1.0)
        } else {
            p.min(1.0)
        }
    }

    /// Seconds from `secs` to the next beat (0 on a beat): transitions that
    /// follow each other start on the beat, so they sound like one piece.
    pub fn to_next_beat(&self, secs: f64) -> f64 {
        let b = self.beat();
        let r = secs.rem_euclid(b);
        if r < 1e-9 { 0.0 } else { b - r }
    }
}

/// The six motifs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Motif {
    /// A new state appears: dots settle from the centre outwards.
    Arrive,
    /// The old state leaves: dots go out in a random order.
    Leave,
    /// Waiting: a slow wave sweeps across (loops).
    Breath,
    /// Something finished: one ripple outward, then quiet.
    Cadence,
    /// Needs attention: the red dots swell once and settle.
    Notice,
    /// Nobody is typing: the background drifts very faintly (loops).
    Drift,
}

impl Motif {
    pub const ALL: [Motif; 6] = [
        Motif::Arrive,
        Motif::Leave,
        Motif::Breath,
        Motif::Cadence,
        Motif::Notice,
        Motif::Drift,
    ];

    /// Length in beats.
    pub fn beats(self) -> f64 {
        match self {
            Motif::Arrive => 2.0,
            Motif::Leave => 1.0,
            Motif::Breath => 4.0,
            Motif::Cadence => 3.0,
            Motif::Notice => 2.0,
            Motif::Drift => 8.0,
        }
    }

    /// Whether the motif repeats until stopped.
    pub fn looping(self) -> bool {
        matches!(self, Motif::Breath | Motif::Drift)
    }

    pub fn name(self) -> &'static str {
        match self {
            Motif::Arrive => "ARRIVE",
            Motif::Leave => "LEAVE",
            Motif::Breath => "BREATH",
            Motif::Cadence => "CADENCE",
            Motif::Notice => "NOTICE",
            Motif::Drift => "DRIFT",
        }
    }

    /// This motif with its melody fixed by `seed`.
    pub fn seeded(self, seed: u64) -> Phrase {
        Phrase {
            motif: self,
            seed,
            origin: None,
        }
    }
}

/// A motif with a seed: a pure function from phase to dots.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Phrase {
    pub motif: Motif,
    pub seed: u64,
    /// Where a cadence starts (col, row); default: the left middle.
    pub origin: Option<(f32, f32)>,
}

/// Fade length of one dot, as a fraction of the phrase.
const FADE: f64 = 0.2;

fn ramp(p: f64, at: f64) -> f32 {
    ((p - at) / FADE).clamp(0.0, 1.0) as f32
}

impl Phrase {
    pub fn from(mut self, col: f32, row: f32) -> Self {
        self.origin = Some((col, row));
        self
    }

    /// Phase 0..1 of this phrase `secs` after it began.
    pub fn phase(&self, secs: f64) -> f64 {
        TEMPO.phase(secs, self.motif.beats(), self.motif.looping())
    }

    /// Whether a one-shot phrase has finished `secs` after it began.
    pub fn done(&self, secs: f64) -> bool {
        !self.motif.looping() && self.phase(secs) >= 1.0
    }

    /// The end state: what any input jumps to.
    pub fn finish(&self, from: &DotField, to: &DotField) -> DotField {
        match self.motif {
            Motif::Leave => DotField::new(from.cols, from.rows),
            _ => to.clone(),
        }
        .with_ring(to.ring)
        .with_knob(to.knob)
    }

    /// The dots at phase `p` (0..1), going from `from` to `to` (same size;
    /// motifs that only animate one state ignore `from`). With `reduced`
    /// motion the end state is returned at once.
    pub fn at(&self, from: &DotField, to: &DotField, p: f64, reduced: bool) -> DotField {
        if reduced || (!self.motif.looping() && p >= 1.0) {
            return self.finish(from, to);
        }
        let (cols, rows) = (to.cols, to.rows);
        let p = p.clamp(0.0, 1.0);
        let s = self.seed;
        let cx = (cols as f64 - 1.0) / 2.0;
        let cy = (rows as f64 - 1.0) / 2.0;
        let rmax = (cx * cx + cy * cy).sqrt().max(1.0);
        let pick = |k: usize, f: &DotField| f.ink.get(k).copied().unwrap_or(Ink::Clear);
        let mut out = DotField::from_fn(cols, rows, |c, r| {
            let k = r * cols + c;
            let (x, y) = (c as f64, r as f64);
            match self.motif {
                Motif::Arrive => {
                    // Centre first, with a little seeded jitter: a chord
                    // settling. Every dot is done by p = 1.
                    let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() / rmax;
                    let at = (d * 0.6 + rand(s, k, 11) * 0.2).min(1.0 - FADE);
                    let a = ramp(p, at);
                    if a <= 0.0 {
                        pick(k, from)
                    } else {
                        pick(k, to).scaled(a)
                    }
                }
                Motif::Leave => {
                    let at = rand(s, k, 12) * (1.0 - FADE);
                    pick(k, from).scaled(1.0 - ramp(p, at))
                }
                Motif::Breath => {
                    // A soft wave front moving left to right, slightly
                    // shifted per row by the seed.
                    let front = p * (1.0 + 0.6) - 0.3;
                    let pos = x / cols.max(1) as f64 + (rand(s, r, 13) - 0.5) * 0.08;
                    let w = (-((pos - front) / 0.18).powi(2)).exp();
                    pick(k, to).scaled(0.14 + 0.71 * w as f32)
                }
                Motif::Cadence => {
                    let (ox, oy) = self.origin.map_or((0.0, cy), |(a, b)| (a as f64, b as f64));
                    let far = ((cols as f64 - ox).abs().max(ox) + (rows as f64)).max(1.0);
                    let d = ((x - ox).powi(2) + (y - oy).powi(2)).sqrt() / far;
                    // The ring passes each dot once: bright, then rest.
                    let w = (-((d - p * 1.1) / 0.08).powi(2)).exp() as f32;
                    let base = pick(k, to);
                    if base.lit() {
                        base.scaled(0.45 + 0.55 * w.max(p as f32 * 1.2).min(1.0))
                    } else {
                        Ink::Paper(0.85 * w).scaled(if w > 0.05 { 1.0 } else { 0.0 })
                    }
                }
                Motif::Notice => pick(k, to),
                Motif::Drift => {
                    let base = pick(k, to);
                    let off = rand(s, k, 14);
                    let w = 0.5 - 0.5 * (std::f64::consts::TAU * (p + off)).cos();
                    if base.visible() {
                        base.scaled((0.8 + 0.2 * w) as f32)
                    } else {
                        Ink::Paper((0.05 + 0.15 * w) as f32)
                    }
                }
            }
        });
        out.ring = to.ring;
        out.knob = to.knob;
        out
    }

    /// Size factor for red dots (only [`Motif::Notice`] swells them):
    /// 1 → 1.9 in the first third, back to 1 by the end.
    pub fn live_scale(&self, p: f64) -> f32 {
        if self.motif != Motif::Notice || !(0.0..1.0).contains(&p) {
            return 1.0;
        }
        let w = if p < 0.3 {
            p / 0.3
        } else {
            1.0 - (p - 0.3) / 0.7
        };
        1.0 + 0.9 * w as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dots::{OFF, ON};

    fn text() -> DotField {
        DotField::text("VOX")
    }

    #[test]
    fn one_tempo() {
        assert!((TEMPO.beat() - 0.625).abs() < 1e-12);
        assert!((TEMPO.beats(1.25) - 2.0).abs() < 1e-12);
        assert_eq!(TEMPO.phase(0.625, 2.0, false), 0.5);
        assert_eq!(TEMPO.phase(9.0, 2.0, false), 1.0);
        assert!((TEMPO.phase(0.625 * 5.0, 4.0, true) - 0.25).abs() < 1e-12);
        assert_eq!(TEMPO.phase(-1.0, 2.0, false), 0.0);
        assert_eq!(TEMPO.to_next_beat(1.25), 0.0);
        assert!((TEMPO.to_next_beat(0.125) - 0.5).abs() < 1e-12);
        for m in Motif::ALL {
            assert_eq!(m.beats().fract(), 0.0, "{} is whole beats", m.name());
        }
    }

    #[test]
    fn one_shots_start_at_from_and_end_at_to() {
        let from = DotField::filled(17, 7, OFF);
        let to = text();
        for m in [Motif::Arrive, Motif::Cadence, Motif::Notice] {
            let ph = m.seeded(3);
            assert_eq!(ph.at(&from, &to, 1.0, false), to, "{}", m.name());
            assert!(ph.done(m.beats() * TEMPO.beat()));
            assert!(!ph.done(0.0));
        }
        let arrive = Motif::Arrive.seeded(3);
        assert_eq!(arrive.at(&from, &to, 0.0, false), from);
        // Halfway some dots have arrived and some have not.
        let mid = arrive.at(&from, &to, 0.5, false);
        assert_ne!(mid, from);
        assert_ne!(mid, to);
        let leave = Motif::Leave.seeded(3);
        assert_eq!(leave.at(&to, &to, 0.0, false), to);
        assert_eq!(leave.at(&to, &to, 1.0, false).lit(), 0);
    }

    #[test]
    fn arrive_starts_in_the_centre() {
        let from = DotField::new(21, 7);
        let to = DotField::filled(21, 7, ON);
        let f = Motif::Arrive.seeded(9).at(&from, &to, 0.3, false);
        let centre = (8..13).filter(|&c| f.get(c, 3).visible()).count();
        let edge = [0, 1, 19, 20]
            .iter()
            .filter(|&&c| f.get(c, 0).visible())
            .count();
        assert!(centre >= 3, "centre {centre}");
        assert_eq!(edge, 0);
    }

    #[test]
    fn seeds_are_stable_and_distinct() {
        let from = DotField::new(30, 7);
        let to = DotField::filled(30, 7, ON);
        let a = Motif::Leave.seeded(1).at(&to, &from, 0.4, false);
        assert_eq!(a, Motif::Leave.seeded(1).at(&to, &from, 0.4, false));
        assert_ne!(a, Motif::Leave.seeded(2).at(&to, &from, 0.4, false));
    }

    #[test]
    fn loops_wrap_and_stay_faint() {
        let to = DotField::filled(16, 1, ON);
        for m in [Motif::Breath, Motif::Drift] {
            let ph = m.seeded(5);
            assert!(m.looping() && !ph.done(1e6));
            let a = ph.at(&to, &to, 0.0, false);
            let b = ph.at(&to, &to, ph.phase(m.beats() * TEMPO.beat()), false);
            assert_eq!(a, b, "{} loops", m.name());
        }
        // Drift over an empty field never rises above 20 %.
        let empty = DotField::new(8, 8);
        for k in 0..20 {
            let f = Motif::Drift
                .seeded(1)
                .at(&empty, &empty, k as f64 / 20.0, false);
            assert!(
                f.ink
                    .iter()
                    .all(|i| matches!(i, Ink::Paper(a) if *a <= 0.2 + 1e-6))
            );
        }
    }

    #[test]
    fn reduced_motion_and_finish_jump_to_the_end() {
        let from = DotField::new(17, 7);
        let to = text().with_ring(Some(3));
        for m in Motif::ALL {
            let ph = m.seeded(4);
            let end = ph.finish(&from, &to);
            assert_eq!(ph.at(&from, &to, 0.2, true), end, "{}", m.name());
        }
        assert_eq!(Motif::Arrive.seeded(4).finish(&from, &to).ring, Some(3));
    }

    #[test]
    fn notice_swells_once() {
        let n = Motif::Notice.seeded(0);
        assert_eq!(n.live_scale(0.0), 1.0);
        assert!((n.live_scale(0.3) - 1.9).abs() < 1e-6);
        assert_eq!(n.live_scale(1.0), 1.0);
        assert_eq!(Motif::Arrive.seeded(0).live_scale(0.3), 1.0);
    }

    #[test]
    fn cadence_passes_every_dot() {
        let to = DotField::filled(20, 3, OFF);
        let ph = Motif::Cadence.seeded(0);
        let mut touched = vec![false; to.len()];
        for k in 0..60 {
            let f = ph.at(&to, &to, k as f64 / 60.0, false);
            for (i, ink) in f.ink.iter().enumerate() {
                if matches!(ink, Ink::Paper(a) if *a > 0.4) {
                    touched[i] = true;
                }
            }
        }
        assert!(touched.iter().all(|&t| t));
    }
}
