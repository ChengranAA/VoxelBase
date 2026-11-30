//! Transitions between the start screen and the workspace, and between
//! inspector pages (design board "Transitions"; curves in `vb_app::ease`).
//!
//! - ENTER (start → workspace): the start screen's content leaves
//!   (LEAVE); the workspace then appears with the images at once and its
//!   chrome arriving piece by piece from the side it docks to (SETTLE,
//!   a sixteenth of a beat apart). The wordmark glides from its place on
//!   the start screen to the header (GLIDE).
//! - LEAVE (workspace → start): the chrome leaves (inspector, rail,
//!   header); the images vanish; the start screen's content arrives; the
//!   wordmark glides back.
//! - TAB: the page tab's highlight glides to the new tab; the new page's
//!   content rises into place.
//!
//! Images are never animated. Motion "off" switches at once; "reduced"
//! keeps only the tab highlight's glide.

use super::clock::Instant;

use gpui::{Div, Styled, px};
use vb_app::ease::{GLIDE, LEAVE, SETTLE, STAGGER};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scene {
    Enter,
    Leave,
}

/// How far (px) and how visible a piece of the interface is right now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Look {
    pub o: f32,
    pub dx: f32,
    pub dy: f32,
}

impl Look {
    pub const REST: Look = Look {
        o: 1.0,
        dx: 0.0,
        dy: 0.0,
    };

    /// Arriving from (`dx`, `dy`) away, `delay` s into the transition.
    pub fn arrive(t: f64, delay: f64, dx: f32, dy: f32) -> Look {
        let k = SETTLE.after(t, delay) as f32;
        Look {
            o: k,
            dx: (1.0 - k) * dx,
            dy: (1.0 - k) * dy,
        }
    }

    /// Leaving towards (`dx`, `dy`).
    pub fn depart(t: f64, delay: f64, dx: f32, dy: f32) -> Look {
        let k = LEAVE.after(t, delay) as f32;
        Look {
            o: 1.0 - k,
            dx: k * dx,
            dy: k * dy,
        }
    }

    /// `el` moved and faded accordingly (nothing added at rest). A look
    /// that moves makes `el` relatively placed: give it an element in the
    /// flow (wrap an absolutely placed box's content, not the box). A look
    /// that only fades leaves the position alone.
    pub fn on(self, el: Div) -> Div {
        if self == Look::REST {
            return el;
        }
        let el = if self.dx == 0.0 && self.dy == 0.0 {
            el
        } else {
            el.relative().left(px(self.dx)).top(px(self.dy))
        };
        el.opacity(self.o.clamp(0.0, 1.0))
    }
}

/// Seconds the start screen's content takes to leave on ENTER.
pub(crate) fn enter_leave() -> f64 {
    LEAVE.secs()
}

/// When the workspace hands over to the start screen on LEAVE (the chrome
/// has left by then).
pub(crate) fn leave_swap() -> f64 {
    LEAVE.secs() + 2.0 * STAGGER
}

/// How long the wordmark glides (it travels furthest: 5/8 beat).
pub(crate) fn glide_secs() -> f64 {
    vb_app::rhythm::TEMPO.beat() * 5.0 / 8.0
}

pub(crate) fn total(scene: Scene) -> f64 {
    match scene {
        Scene::Enter => (enter_leave() + 3.0 * STAGGER + SETTLE.secs()).max(glide_secs()),
        Scene::Leave => (leave_swap() + 2.0 * STAGGER + SETTLE.secs()).max(glide_secs()),
    }
}

/// The pieces of the screen during a scene change, `t` s in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Stage {
    /// Show the start screen (else the workspace).
    pub start: bool,
    /// Draw the images (only ever on or off).
    pub images: bool,
    /// The views' frames and title strips (they leave with the images).
    pub frames: Look,
    pub header: Look,
    pub rail: Look,
    pub inspector: Look,
    pub footer: Look,
    /// The start screen's left column, recent list and footer.
    pub start_left: Look,
    pub start_recent: Look,
    pub start_footer: Look,
    /// The wordmark's way from the start screen or the compact screen (0)
    /// to the header (1).
    pub mark: f32,
    /// Show the compact screen (else the workspace or the start screen).
    pub compact: bool,
    /// How far the workspace has folded into the compact screen (0: the
    /// workspace, 1: the compact screen).
    pub fold: f32,
}

impl Stage {
    pub const WORKSPACE: Stage = Stage {
        start: false,
        images: true,
        frames: Look::REST,
        header: Look::REST,
        rail: Look::REST,
        inspector: Look::REST,
        footer: Look::REST,
        start_left: Look::REST,
        start_recent: Look::REST,
        start_footer: Look::REST,
        mark: 1.0,
        compact: false,
        fold: 0.0,
    };

    /// The workspace folded `p` of the way into the compact screen. Every
    /// piece is a function of `p` alone, so a fold reversed half-way runs
    /// back through the same states without a jump.
    pub fn folding(p: f32) -> Stage {
        let gone = |start: f32| fold_window(p, start, 0.38);
        let away = |start: f32, dx: f32, dy: f32| {
            let k = gone(start);
            Look {
                o: 1.0 - k,
                dx: k * dx,
                dy: k * dy,
            }
        };
        Stage {
            images: p < IMAGES_CUT,
            frames: away(0.0, 0.0, 0.0),
            inspector: away(0.0, 14.0, 0.0),
            rail: away(0.05, -10.0, 0.0),
            header: away(0.1, 0.0, -10.0),
            footer: away(0.1, 0.0, 6.0),
            compact: p >= COMPACT_FROM,
            fold: p,
            mark: 1.0 - GLIDE.at(p as f64) as f32,
            ..Stage::WORKSPACE
        }
    }

    pub fn at(scene: Scene, t: f64) -> Stage {
        let s = STAGGER;
        let glide = GLIDE.at(t / glide_secs()) as f32;
        match scene {
            Scene::Enter => {
                let l = enter_leave();
                if t < l {
                    Stage {
                        start: true,
                        images: false,
                        start_left: Look::depart(t, 0.0, 0.0, -8.0),
                        start_recent: Look::depart(t, s / 2.0, 16.0, 0.0),
                        start_footer: Look::depart(t, s / 2.0, 0.0, 6.0),
                        mark: glide,
                        ..Stage::WORKSPACE
                    }
                } else {
                    Stage {
                        header: Look::arrive(t, l, 0.0, -10.0),
                        rail: Look::arrive(t, l + s, -10.0, 0.0),
                        inspector: Look::arrive(t, l + 2.0 * s, 14.0, 0.0),
                        footer: Look::arrive(t, l + 3.0 * s, 0.0, 6.0),
                        mark: glide,
                        ..Stage::WORKSPACE
                    }
                }
            }
            Scene::Leave => {
                let w = leave_swap();
                if t < w {
                    Stage {
                        images: t < LEAVE.secs(),
                        frames: Look::depart(t, 0.0, 0.0, 0.0),
                        inspector: Look::depart(t, 0.0, 14.0, 0.0),
                        rail: Look::depart(t, s / 2.0, -10.0, 0.0),
                        header: Look::depart(t, s, 0.0, -10.0),
                        footer: Look::depart(t, s, 0.0, 6.0),
                        mark: 1.0 - glide,
                        ..Stage::WORKSPACE
                    }
                } else {
                    Stage {
                        start: true,
                        images: false,
                        start_left: Look::arrive(t, w, 0.0, 8.0),
                        start_recent: Look::arrive(t, w + s, 16.0, 0.0),
                        start_footer: Look::arrive(t, w + 2.0 * s, 0.0, 6.0),
                        mark: 1.0 - glide,
                        ..Stage::WORKSPACE
                    }
                }
            }
        }
    }
}

/// `VOXELBASE_FREEZE_TRANSITION=<secs>` holds every transition at that
/// moment (for screenshots and the UI lint).
pub(crate) fn frozen() -> Option<f64> {
    static AT: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    *AT.get_or_init(|| {
        std::env::var("VOXELBASE_FREEZE_TRANSITION")
            .ok()
            .and_then(|v| v.parse().ok())
    })
}

/// Below this fold the views' images are drawn (they are only ever on or
/// off).
pub(crate) const IMAGES_CUT: f32 = 0.35;
/// From this fold on the compact screen is drawn instead of the workspace.
pub(crate) const COMPACT_FROM: f32 = 0.5;
/// Seconds for a whole fold (either way).
pub(crate) const FOLD_SECS: f64 = 0.3;

/// Progress (GLIDE) of a part that runs from fold `start` over `len`.
pub(crate) fn fold_window(p: f32, start: f32, len: f32) -> f32 {
    GLIDE.at(((p - start) / len).clamp(0.0, 1.0) as f64) as f32
}

/// The workspace ⇄ compact screen fold: a value that moves at a steady
/// pace towards its target. Changing the target mid-way turns it round
/// from where it is (the window crossed the limit back).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fold {
    value: f32,
    target: f32,
    at: Instant,
    /// Aimed at least once (the window's first size is taken as it is).
    primed: bool,
}

impl Default for Fold {
    fn default() -> Self {
        Fold {
            value: 0.0,
            target: 0.0,
            at: Instant::now(),
            primed: false,
        }
    }
}

impl Fold {
    /// Head for `target` (animated), or jump there.
    pub fn aim(&mut self, target: f32, animated: bool) {
        self.advance();
        self.target = target;
        let first = !std::mem::replace(&mut self.primed, true);
        if !animated || first {
            self.value = target;
        }
    }

    /// Move on by the time since the last call; the current value.
    pub fn advance(&mut self) -> f32 {
        let now = Instant::now();
        let dt = now.duration_since(self.at).as_secs_f64();
        self.at = now;
        // Held for a screenshot: `t` seconds into a fold towards the target.
        if let Some(t) = frozen().filter(|_| self.value != self.target) {
            let k = (t / FOLD_SECS).clamp(0.0, 1.0) as f32;
            return if self.target > 0.5 { k } else { 1.0 - k };
        }
        let step = (dt / FOLD_SECS) as f32;
        self.value = if self.value < self.target {
            (self.value + step).min(self.target)
        } else {
            (self.value - step).max(self.target)
        };
        self.value
    }

    pub fn moving(&self) -> bool {
        self.value != self.target
    }
}

/// A running scene change.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SceneRun {
    pub scene: Scene,
    pub since: Instant,
}

impl SceneRun {
    pub fn secs(&self) -> f64 {
        frozen().unwrap_or_else(|| self.since.elapsed().as_secs_f64())
    }

    pub fn done(&self) -> bool {
        frozen().is_none() && self.secs() >= total(self.scene)
    }

    pub fn stage(&self) -> Stage {
        Stage::at(self.scene, self.secs())
    }
}

/// The page tab's highlight moving from tab `from` to tab `to` (indices
/// into the pager's tiles).
#[derive(Debug, Clone, Copy)]
pub(crate) struct TabRun {
    pub from: usize,
    pub to: usize,
    pub since: Instant,
}

impl TabRun {
    /// 0 at the old tab, 1 at the new one.
    pub fn progress(&self) -> f32 {
        GLIDE.at(self.secs() / GLIDE.secs()) as f32
    }

    fn secs(&self) -> f64 {
        frozen().unwrap_or_else(|| self.since.elapsed().as_secs_f64())
    }

    pub fn done(&self) -> bool {
        frozen().is_none() && self.secs() >= GLIDE.secs()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_shows_start_then_workspace_and_ends_at_rest() {
        let s = Stage::at(Scene::Enter, 0.0);
        assert!(s.start && !s.images);
        assert_eq!(s.start_left.o, 1.0);
        assert_eq!(s.mark, 0.0);
        let half = Stage::at(Scene::Enter, enter_leave() * 0.9);
        assert!(half.start && half.start_left.o < 0.5);
        let after = Stage::at(Scene::Enter, enter_leave() + 0.001);
        assert!(!after.start && after.images, "images appear at once");
        assert!(after.header.o < 0.2 && after.inspector.o == 0.0);
        let end = Stage::at(Scene::Enter, total(Scene::Enter));
        assert_eq!(end, Stage::WORKSPACE);
    }

    #[test]
    fn leave_clears_the_chrome_cuts_the_images_and_arrives_at_start() {
        let s = Stage::at(Scene::Leave, 0.0);
        assert!(!s.start && s.images);
        assert_eq!(s.header, Look::REST);
        let cut = Stage::at(Scene::Leave, LEAVE.secs() + 0.001);
        assert!(!cut.images && !cut.start);
        assert!(cut.inspector.o < 0.01);
        let swapped = Stage::at(Scene::Leave, leave_swap() + 0.001);
        assert!(swapped.start && swapped.start_left.o < 0.2);
        let end = Stage::at(Scene::Leave, total(Scene::Leave));
        assert!(end.start && end.start_left == Look::REST && end.start_footer == Look::REST);
        assert_eq!(end.mark, 0.0);
    }

    #[test]
    fn folding_runs_both_ways_through_the_same_states() {
        assert_eq!(Stage::folding(0.0).header, Look::REST);
        assert!(Stage::folding(0.0).images && !Stage::folding(0.0).compact);
        let mid = Stage::folding(0.3);
        assert!(mid.images && !mid.compact && mid.inspector.o < 1.0);
        assert!(!Stage::folding(0.4).images, "images cut");
        assert!(Stage::folding(0.5).compact);
        assert!(Stage::folding(0.5).inspector.o < 0.01);
        // Continuous: neighbouring folds look alike.
        for k in 0..100 {
            let (a, b) = (
                Stage::folding(k as f32 / 100.0),
                Stage::folding((k + 1) as f32 / 100.0),
            );
            assert!((a.header.o - b.header.o).abs() < 0.08);
            assert!((a.mark - b.mark).abs() < 0.08);
        }
    }

    #[test]
    fn a_fold_turns_round_where_it_is() {
        let mut f = Fold::default();
        f.aim(0.0, true); // the window's first size
        f.aim(1.0, true);
        f.value = 0.4; // part way
        f.aim(0.0, true);
        assert!((f.value - 0.4).abs() < 0.05 && f.moving());
        f.aim(1.0, false);
        assert_eq!(f.value, 1.0);
        assert!(!f.moving());
    }

    #[test]
    fn pieces_arrive_in_order() {
        // A sixteenth of a beat apart: header, rail, inspector, footer.
        let t = enter_leave() + 0.13;
        let s = Stage::at(Scene::Enter, t);
        assert!(s.header.o > s.rail.o && s.rail.o > s.inspector.o && s.inspector.o > s.footer.o);
    }
}
