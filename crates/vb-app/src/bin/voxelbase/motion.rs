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
//! - LEAVE: when another file replaces it, the old file name in the
//!   header goes out letter by letter in a seeded order within one beat;
//!   the new name's ARRIVE starts as it ends (no silent beat).
//! - Undo / redo: the title strip of each view whose slice changed
//!   flashes one row of dots, within a beat: going out in a seeded order
//!   on undo (LEAVE), coming in and fading on redo (ARRIVE).
//! - CADENCE: after saving, one ripple runs along the header from Save.
//! - NOTICE: a note addressed to me swells the Glyph's red dots once.
//! - DRIFT: after 30 s without input the background grid drifts faintly.
//!   Now and then while drifting (first after four beats, then every 96)
//!   the header's wordmark rearranges itself once, as on hover.
//! - Waiting (BREATH) is the dot wave of pane strips and the job chip,
//!   on the same tempo.
//!
//! Any key or click jumps every phrase to its end; nothing waits for
//! motion. `VOXELBASE_REDUCED_MOTION=1` turns phrases off entirely.

use super::clock::Instant;
use std::time::Duration;

use vb_app::dots::{DotField, Ink};
use vb_app::rhythm::{Motif, Phrase, TEMPO};

/// Seconds without input before the background starts to drift.
pub(crate) const IDLE_DRIFT: f64 = 30.0;
/// Beats into the drift before the wordmark first rearranges itself, and
/// between later times.
const IDLE_MARK_FIRST: f64 = 4.0;
const IDLE_MARK_EVERY: f64 = 96.0;

/// Redraw interval while drifting (slow motion needs few frames).
pub(crate) const DRIFT_FRAME: Duration = Duration::from_millis(160);

pub(crate) struct Motion {
    pub arrive: Option<(Instant, Phrase)>,
    /// An ARRIVE waiting for the image's first frame (its seed).
    pub arrive_queued: Option<u64>,
    /// The old file name leaving the header.
    pub leave: Option<(Instant, Phrase, String)>,
    /// An undo or redo flashing the title strips of the panes it changed.
    pub revert: Option<(Instant, Phrase, [bool; 3], bool)>,
    /// The last undo or redo seen (`Viewer::reverted`'s count).
    pub revert_seen: u64,
    /// The wordmark rearranging itself while idle: when, and its seed.
    pub idle_mark: Option<(Instant, u64)>,
    /// How many times it has during this idle spell.
    idle_marks: u64,
    pub cadence: Option<(Instant, Phrase)>,
    pub notice: Option<(Instant, Phrase)>,
    pub last_input: Instant,
    pub reduced: bool,
    pub ambient: bool,
    /// A drift redraw is already scheduled.
    pub drift_scheduled: bool,
}

impl Motion {
    pub fn new() -> Self {
        Motion {
            arrive: None,
            arrive_queued: None,
            leave: None,
            revert: None,
            revert_seen: 0,
            idle_mark: None,
            idle_marks: 0,
            cadence: None,
            notice: None,
            last_input: Instant::now(),
            reduced: std::env::var("VOXELBASE_REDUCED_MOTION").is_ok_and(|v| v != "0"),
            ambient: true,
            drift_scheduled: false,
        }
    }

    pub fn set_level(&mut self, level: super::workspace_menu::MotionLevel) {
        use super::workspace_menu::MotionLevel;
        let constrained =
            std::env::var("VOXELBASE_REDUCED_MOTION").is_ok_and(|v| v != "0") || system_reduced();
        self.reduced = constrained || level == MotionLevel::Off;
        self.ambient = !constrained && level == MotionLevel::Full;
        self.input();
    }

    /// Scene changes and page arrivals play (motion "full" only).
    pub fn transitions(&self) -> bool {
        !self.reduced && self.ambient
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

    /// The first frame of a new image is being drawn now. Its ARRIVE
    /// follows a LEAVE still playing, on the beat after it.
    pub fn shown(&mut self) {
        if let Some(seed) = self.arrive_queued.take() {
            self.play(Motif::Arrive, seed);
            if let (Some((t0, _)), Some((left, ph, _))) = (&mut self.arrive, &self.leave) {
                let end = *left + Duration::from_secs_f64(TEMPO.beat() * ph.motif.beats());
                *t0 = (*t0).max(end);
            }
        }
    }

    /// Another file replaces `name`: it leaves the header (seeded by the
    /// new file, so each change has its own order).
    pub fn leave(&mut self, name: String, seed: u64) {
        if !self.reduced && !name.is_empty() {
            self.leave = Some((Instant::now(), Motif::Leave.seeded(seed), name));
        }
    }

    /// An undo (`redo` false) or redo changed what `panes` show: flash
    /// their title strips. Called with every count the viewer reports;
    /// a new count starts the flash.
    pub fn reverted(&mut self, count: u64, panes: [bool; 3], redo: bool) {
        if count == self.revert_seen {
            return;
        }
        self.revert_seen = count;
        if !self.reduced && panes.iter().any(|p| *p) {
            let motif = if redo { Motif::Arrive } else { Motif::Leave };
            self.revert = Some((Instant::now(), motif.seeded(count), panes, redo));
        }
    }

    /// The undo/redo flash: phrase, phase, panes, whether a redo.
    pub fn reverting(&self) -> Option<(Phrase, f64, [bool; 3], bool)> {
        let (t0, ph, panes, redo) = self.revert.as_ref()?;
        // One beat either way: a direct response (rule 1).
        let p = t0.elapsed().as_secs_f64() / TEMPO.beat();
        (p < 1.0).then_some((*ph, p, *panes, *redo))
    }

    /// While drifting, now and then start the wordmark rearranging itself.
    pub fn idle_tick(&mut self) {
        let Some(d) = self.drifting() else {
            self.idle_marks = 0;
            return;
        };
        let beats = TEMPO.beats(d);
        if beats < IDLE_MARK_FIRST {
            return;
        }
        let n = ((beats - IDLE_MARK_FIRST) / IDLE_MARK_EVERY) as u64 + 1;
        if n > self.idle_marks {
            self.idle_marks = n;
            self.idle_mark = Some((Instant::now(), 0x1d1e_0000 + n));
        }
    }

    /// The idle wordmark animation: its seed and seconds in, while it plays
    /// (`len` seconds, the hover animation up to its resolve).
    pub fn idle_mark(&self, len: f64) -> Option<(u64, f64)> {
        let (t0, seed) = self.idle_mark?;
        let t = t0.elapsed().as_secs_f64();
        (t < len).then_some((seed, t))
    }

    /// The leaving name and its phase, while it plays.
    pub fn leaving(&self) -> Option<(Phrase, f64, &str)> {
        let (t0, ph, name) = self.leave.as_ref()?;
        let secs = t0.elapsed().as_secs_f64();
        (!ph.done(secs)).then(|| (*ph, ph.phase(secs), name.as_str()))
    }

    /// A key or click: every phrase jumps to its end.
    pub fn input(&mut self) {
        self.arrive = None;
        self.arrive_queued = None;
        self.leave = None;
        self.idle_mark = None;
        self.idle_marks = 0;
        self.cadence = None;
        self.notice = None;
        self.last_input = Instant::now();
    }

    /// The pointer moved: not an interruption, but not idle either.
    pub fn moved(&mut self) {
        self.last_input = Instant::now();
    }

    /// The phrase in `slot` and its phase, while it is still playing.
    /// A phrase set to start later (ARRIVE after a LEAVE) is not yet playing.
    pub fn playing(slot: &Option<(Instant, Phrase)>) -> Option<(Phrase, f64)> {
        let (t0, ph) = slot.as_ref()?;
        if *t0 > Instant::now() {
            return None;
        }
        let secs = t0.elapsed().as_secs_f64();
        (!ph.done(secs)).then(|| (*ph, ph.phase(secs)))
    }

    /// Seconds of drift so far (None while someone is working).
    pub fn drifting(&self) -> Option<f64> {
        if self.reduced || !self.ambient {
            return None;
        }
        let idle = self.last_input.elapsed().as_secs_f64();
        (idle >= IDLE_DRIFT).then_some(idle - IDLE_DRIFT)
    }
}

fn system_reduced() -> bool {
    #[cfg(target_os = "macos")]
    unsafe {
        use objc2::{class, msg_send, runtime::AnyObject};
        let workspace: &AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        msg_send![workspace, accessibilityDisplayShouldReduceMotion]
    }
    #[cfg(not(target_os = "macos"))]
    false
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

/// LEAVE for a line of text: the opacity of character `i`, which goes out
/// at its own seeded moment (dots dissolving in a random order).
pub(crate) fn dissolve(ph: Phrase, p: f64, i: usize) -> f32 {
    let at = vb_app::dots::rand(ph.seed, i, 23) * 0.8;
    (1.0 - (p - at) / 0.2).clamp(0.0, 1.0) as f32
}

/// The undo/redo flash along a title strip of `n` dots: on undo the row
/// is lit and goes out dot by dot; on redo it comes in dot by dot, then
/// fades as one.
pub(crate) fn revert_row(ph: Phrase, p: f64, n: usize, redo: bool) -> DotField {
    DotField::row((0..n).map(|k| {
        let a = if redo {
            let at = vb_app::dots::rand(ph.seed, k, 24) * 0.4;
            ((p - at) / 0.15).clamp(0.0, 1.0) * ((1.0 - p) / 0.35).clamp(0.0, 1.0)
        } else {
            f64::from(dissolve(ph, p, k))
        };
        if a <= 0.0 {
            Ink::Clear
        } else {
            Ink::Paper(a as f32)
        }
    }))
}

/// ARRIVE for a line of text: the opacity of character `i`, which settles
/// at its own seeded moment in the first 80 % of the phrase.
pub(crate) fn settle(ph: Phrase, p: f64, i: usize) -> f32 {
    let at = vb_app::dots::rand(ph.seed, i, 22) * 0.6;
    ((p - at) / 0.2).clamp(0.15, 1.0) as f32
}

/// How long the pointer's touch lingers in the reserve area: one beat.
pub(crate) fn touch_life() -> f64 {
    vb_app::motion::FILL_TOUCH.secs()
}

/// How far the pointer's touch reaches, logical px (gaussian radius).
const TOUCH_REACH: f32 = 40.0;
/// Largest nudge of a dot, logical px.
const TOUCH_PUSH: f32 = 2.4;

/// One dot of the reserve area's field (design board "Quiet fill", A):
/// its brightness and a small offset, for the dot at (`x`, `y`) in an area
/// `h` tall, the `k`-th dot. Denser than the ground grid and fading out
/// towards the top; while idle every dot breathes on its own phase. Where
/// the pointer has just been (`touches`: `(x, y, age)`), dots are nudged a
/// pixel or two away from it with a little seeded trembling and brighten
/// slightly, settling back within a beat. `clock` drives the trembling.
pub(crate) fn fill_dot(
    x: f32,
    y: f32,
    h: f32,
    k: usize,
    drift: Option<f64>,
    touches: &[(f32, f32, f64)],
    clock: f64,
) -> (f32, f32, f32) {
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
    let life = touch_life();
    let (mut dx, mut dy, mut weight) = (0.0f32, 0.0f32, 0.0f32);
    for &(tx, ty, age) in touches {
        if !(0.0..life).contains(&age) {
            continue;
        }
        let fresh = (1.0 - age / life) as f32;
        let (vx, vy) = (x - tx, y - ty);
        let d = (vx * vx + vy * vy).sqrt();
        if d > 3.0 * TOUCH_REACH {
            continue;
        }
        let w = fresh * fresh * (-(d / TOUCH_REACH).powi(2)).exp();
        if d > 0.01 {
            dx += vx / d * w;
            dy += vy / d * w;
        }
        weight = weight.max(w);
    }
    if weight > 0.0 {
        // A little trembling, re-drawn twelve times a second.
        let frame = (clock * 12.0) as u64;
        let jx = vb_app::dots::rand(frame, k, 16) as f32 - 0.5;
        let jy = vb_app::dots::rand(frame, k, 17) as f32 - 0.5;
        dx = (dx * TOUCH_PUSH + jx * 1.2 * weight).clamp(-TOUCH_PUSH, TOUCH_PUSH);
        dy = (dy * TOUCH_PUSH + jy * 1.2 * weight).clamp(-TOUCH_PUSH, TOUCH_PUSH);
        a += 0.1 * weight;
    }
    (a.min(0.9), dx, dy)
}

/// 2D Perlin (gradient) noise, about −0.7..0.7, on a hashed lattice of
/// unit gradients (fixed: the same window always wears the same way).
fn perlin(x: f32, y: f32) -> f32 {
    let grad = |i: i64, j: i64, dx: f32, dy: f32| {
        let a = vb_app::dots::rand(i as u64 ^ 0x9E37_79B9, j as usize, 31) as f32
            * std::f32::consts::TAU;
        a.cos() * dx + a.sin() * dy
    };
    let (xi, yi) = (x.floor() as i64, y.floor() as i64);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    // Quintic fade: smooth to the second derivative.
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v) = (fade(fx), fade(fy));
    let n00 = grad(xi, yi, fx, fy);
    let n10 = grad(xi + 1, yi, fx - 1.0, fy);
    let n01 = grad(xi, yi + 1, fx, fy - 1.0);
    let n11 = grad(xi + 1, yi + 1, fx - 1.0, fy - 1.0);
    let top = n00 + (n10 - n00) * u;
    let bottom = n01 + (n11 - n01) * u;
    top + (bottom - top) * v
}

/// Two octaves of Perlin noise mapped to about 0..1.
fn wear_noise(x: f32, y: f32) -> f32 {
    let n = perlin(x, y) + 0.5 * perlin(2.0 * x + 17.3, 2.0 * y - 5.1);
    (0.5 + n * 0.75).clamp(0.0, 1.0)
}

/// Grid cells over which a worn edge fades out.
const WEAR_BAND: f32 = 0.16;
/// Widest spread (px) of a dot on the worn edge.
const WEAR_SPREAD: f32 = 2.2;

/// The reserve's grid, worn away (design board "Scatter", option B): Perlin
/// noise decides where dots are missing, more of them towards the cards
/// above. Along a worn edge the dots do not stop: they grow dimmer and
/// softer (wider spread), so the edge is blunt. `(gx, gy)` is the dot's
/// cell on the window's ground grid (so the pattern stays put when the
/// area grows or shrinks), `up` is 0 at the area's bottom and 1 at its top.
/// Returns (alpha factor, spread px).
pub(crate) fn wear(gx: i64, gy: i64, up: f32) -> (f32, f32) {
    let v = wear_noise(gx as f32 / 6.0, gy as f32 / 6.0) + (1.0 - up.clamp(0.0, 1.0)) * 0.25;
    let m = ((v - 0.5 + WEAR_BAND) / (2.0 * WEAR_BAND)).clamp(0.0, 1.0);
    let k = m * m * (3.0 - 2.0 * m);
    (k, (1.0 - k) * WEAR_SPREAD)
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
    fn the_old_name_leaves_before_the_new_one_arrives() {
        let ph = Motif::Leave.seeded(9);
        assert!((0..12).all(|i| dissolve(ph, 0.0, i) == 1.0));
        assert!((0..12).all(|i| dissolve(ph, 1.0, i) == 0.0));
        // Letters go out one by one, not all at once.
        let half: Vec<f32> = (0..12).map(|i| dissolve(ph, 0.5, i)).collect();
        assert!(half.contains(&0.0) && half.contains(&1.0));
        let mut m = Motion::new();
        m.reduced = false;
        m.leave("T1W".into(), 9);
        assert!(m.leaving().is_some());
        m.queue_arrive(1);
        m.shown();
        // ARRIVE waits for the beat after LEAVE.
        assert!(m.arrive.is_some() && Motion::playing(&m.arrive).is_none());
        m.input();
        assert!(m.leaving().is_none());
    }

    #[test]
    fn the_wordmark_rearranges_itself_now_and_then_while_idle() {
        let mut m = Motion::new();
        m.reduced = false;
        m.ambient = true;
        m.idle_tick();
        assert!(m.idle_mark.is_none(), "someone is working");
        let idle = |beats: f64| {
            Instant::now() - Duration::from_secs_f64(IDLE_DRIFT + TEMPO.beat() * beats)
        };
        m.last_input = idle(2.0);
        m.idle_tick();
        assert!(m.idle_mark.is_none(), "not in the first beats of the drift");
        m.last_input = idle(5.0);
        m.idle_tick();
        let first = m.idle_mark.expect("once");
        m.idle_tick();
        assert_eq!(m.idle_mark, Some(first), "only once per period");
        m.last_input = idle(IDLE_MARK_FIRST + IDLE_MARK_EVERY + 1.0);
        m.idle_tick();
        assert_ne!(m.idle_mark, Some(first), "and again a period later");
        m.input();
        assert!(m.idle_mark.is_none());
    }

    #[test]
    fn undo_flashes_only_the_panes_it_changed() {
        let mut m = Motion::new();
        m.reduced = false;
        m.reverted(0, [true; 3], false);
        assert!(m.reverting().is_none(), "nothing new");
        m.reverted(1, [false, true, false], false);
        let (ph, _, panes, redo) = m.reverting().unwrap();
        assert_eq!(panes, [false, true, false]);
        assert!(!redo);
        // Undo: lit, then out; redo: in, then out.
        assert_eq!(revert_row(ph, 0.0, 30, false).lit(), 30);
        assert_eq!(revert_row(ph, 1.0, 30, false).lit(), 0);
        assert_eq!(revert_row(ph, 0.0, 30, true).lit(), 0);
        assert!(revert_row(ph, 0.6, 30, true).lit() > 20);
        assert_eq!(revert_row(ph, 1.0, 30, true).lit(), 0);
        // A change on no shown slice: no flash.
        m.revert = None;
        m.reverted(2, [false; 3], true);
        assert!(m.reverting().is_none());
    }

    #[test]
    fn the_fill_fades_up_trembles_and_breathes() {
        let h = 400.0;
        let at =
            |x, y, k, drift, touches: &[(f32, f32, f64)]| fill_dot(x, y, h, k, drift, touches, 1.0);
        let bottom = at(50.0, 398.0, 0, None, &[]).0;
        let middle = at(50.0, 200.0, 0, None, &[]).0;
        let top = at(50.0, 2.0, 0, None, &[]).0;
        assert!(bottom > middle && middle > top, "{bottom} {middle} {top}");
        assert!(top < 0.01);
        // Still: no offset.
        let (_, dx, dy) = at(50.0, 300.0, 1, None, &[]);
        assert_eq!((dx, dy), (0.0, 0.0));
        // Just touched: nudged away from the pointer, a little, and brighter.
        let touch = [(40.0, 300.0, 0.0)];
        let (a1, dx, dy) = at(60.0, 300.0, 1, None, &touch);
        assert!(dx > 0.3, "pushed right, away from the pointer: {dx}");
        assert!(dx.abs() <= TOUCH_PUSH && dy.abs() <= TOUCH_PUSH);
        assert!(a1 > at(60.0, 300.0, 1, None, &[]).0);
        // Far away, or a beat later: untouched.
        assert_eq!(at(260.0, 300.0, 1, None, &touch).1, 0.0);
        let old = [(40.0, 300.0, touch_life() * 1.01)];
        assert_eq!(
            at(60.0, 300.0, 1, None, &old),
            at(60.0, 300.0, 1, None, &[])
        );
        // Idle: dots differ from their still brightness, by at most 40 %.
        let still = at(50.0, 380.0, 7, None, &[]).0;
        let breathing: Vec<f32> = (0..20)
            .map(|i| at(50.0, 380.0, 7, Some(2.0 + i as f64 * 0.3), &[]).0)
            .collect();
        assert!(breathing.iter().any(|a| (a - still).abs() > 0.01));
        assert!(breathing.iter().all(|a| (a - still).abs() <= still * 0.41));
    }

    #[test]
    fn the_reserve_wears_with_blunt_edges() {
        let cells: Vec<(f32, f32)> = (0..40)
            .flat_map(|x| (0..60).map(move |y| (x, y)))
            .map(|(x, y)| wear(x, y, 0.5))
            .collect();
        let gone = cells.iter().filter(|c| c.0 == 0.0).count();
        let whole = cells.iter().filter(|c| c.0 == 1.0).count();
        let edge = cells.iter().filter(|c| c.0 > 0.0 && c.0 < 1.0).count();
        assert!(gone > 100 && whole > 600, "{gone} gone, {whole} whole");
        assert!(edge > 150, "a soft band between: {edge}");
        // Dimmer goes with softer; whole dots are sharp.
        for &(a, s) in &cells {
            assert!((s - (1.0 - a) * WEAR_SPREAD).abs() < 1e-6);
        }
        // Fixed: the same cell always wears the same.
        assert_eq!(wear(7, 11, 0.3), wear(7, 11, 0.3));
        // Sparser towards the cards above.
        let lit = |up: f32| (0..400).map(|i| wear(i % 20, i / 20, up).0).sum::<f32>();
        assert!(lit(1.0) < lit(0.0));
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
