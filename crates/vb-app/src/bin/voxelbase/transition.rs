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
    vb_app::motion::MARK_GLIDE.secs()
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
                        // All three leave together: the swap comes when
                        // LEAVE ends, so a late starter would be cut
                        // half-way (motion.md §5).
                        start_recent: Look::depart(t, 0.0, 16.0, 0.0),
                        start_footer: Look::depart(t, 0.0, 0.0, 6.0),
                        mark: glide,
                        ..Stage::WORKSPACE
                    }
                } else {
                    Stage {
                        // The views' frames fade in with the header, as
                        // they fade out on LEAVE (the images cut in).
                        frames: Look::arrive(t, l, 0.0, 0.0),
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
pub(crate) const FOLD_SECS: f64 = vb_app::motion::FOLD.beats * 0.625;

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

    /// Where the fold is (0 workspace, 1 compact screen).
    pub fn value(&self) -> f32 {
        self.value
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
        GLIDE.at(self.secs() / vb_app::motion::TAB_GLIDE.secs()) as f32
    }

    fn secs(&self) -> f64 {
        frozen().unwrap_or_else(|| self.since.elapsed().as_secs_f64())
    }

    pub fn done(&self) -> bool {
        frozen().is_none() && self.secs() >= vb_app::motion::TAB_GLIDE.secs()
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

    /// What the screen shows of a stage, as numbers: each piece's
    /// opacity (zero while its screen is not the one shown) and its
    /// offset weighted by that opacity (where an invisible piece sits does
    /// not show), and the wordmark's way. Images and the screen swap are cuts by
    /// design and are left out.
    const CHANNELS: [&str; 25] = [
        "frames.o",
        "frames.dx",
        "frames.dy",
        "header.o",
        "header.dx",
        "header.dy",
        "rail.o",
        "rail.dx",
        "rail.dy",
        "inspector.o",
        "inspector.dx",
        "inspector.dy",
        "footer.o",
        "footer.dx",
        "footer.dy",
        "start_left.o",
        "start_left.dx",
        "start_left.dy",
        "start_recent.o",
        "start_recent.dx",
        "start_recent.dy",
        "start_footer.o",
        "start_footer.dx",
        "start_footer.dy",
        "mark",
    ];

    fn visible(s: Stage) -> Vec<f32> {
        let on = |l: Look, shown: bool| {
            let o = if shown { l.o.clamp(0.0, 1.0) } else { 0.0 };
            [o, o * l.dx, o * l.dy]
        };
        let work = !s.start && !s.compact;
        let mut v = Vec::new();
        for l in [s.frames, s.header, s.rail, s.inspector, s.footer] {
            v.extend(on(l, work));
        }
        for l in [s.start_left, s.start_recent, s.start_footer] {
            v.extend(on(l, s.start));
        }
        v.push(s.mark);
        v
    }

    /// Jumps (rule M5) in a stage over time, by channel name.
    fn jumps_in(f: impl Fn(f64) -> Stage, secs: f64) -> Vec<String> {
        let mut seen = std::collections::BTreeSet::new();
        for (t, ch) in vb_app::motion::jumps(|t| visible(f(t)), 0.0, secs + 0.05, 0.02) {
            let _ = t;
            seen.insert(ch);
        }
        // By piece: a cut shows in its opacity and its offset alike.
        let mut pieces: Vec<String> = seen
            .into_iter()
            .map(|ch| CHANNELS[ch].split('.').next().unwrap().to_string())
            .collect();
        pieces.dedup();
        pieces
    }

    /// Jumps the standard does not allow but that are still in the shell,
    /// waiting for the user's decision (docs/design/motion.md §5). Fixing
    /// one fails this test until it is taken off the list.
    const KNOWN_JUMPS: [(&str, &str); 0] = [];

    #[test]
    fn nothing_is_left_at_the_enter_cut() {
        let s = Stage::at(Scene::Enter, enter_leave() - 1e-9);
        for l in [s.start_left, s.start_recent, s.start_footer] {
            assert!(l.o < 1e-3, "{s:?}");
        }
    }

    #[test]
    fn scenes_are_as_long_as_their_cards() {
        use vb_app::motion::{FOLD, MARK_GLIDE, SCENE_ENTER, SCENE_LEAVE};
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(close(total(Scene::Enter), SCENE_ENTER.secs()));
        assert!(close(total(Scene::Leave), SCENE_LEAVE.secs()));
        assert!(close(glide_secs(), MARK_GLIDE.secs()));
        assert!(close(FOLD_SECS, FOLD.secs()));
        // Measured: the last change on screen (rule M2), within a frame.
        for (scene, card) in [(Scene::Enter, SCENE_ENTER), (Scene::Leave, SCENE_LEAVE)] {
            let end = vb_app::motion::last_change(|t| visible(Stage::at(scene, t)), 0.0, 2.0, 1e-6);
            assert!(
                (end - card.secs()).abs() <= 1.0 / 60.0,
                "{}: {end} s",
                card.id
            );
        }
    }

    #[test]
    fn scenes_start_and_end_at_rest() {
        let start = Stage::at(Scene::Enter, 0.0);
        assert!(start.start);
        assert_eq!(
            (
                start.start_left,
                start.start_recent,
                start.start_footer,
                start.mark
            ),
            (Look::REST, Look::REST, Look::REST, 0.0)
        );
        assert_eq!(
            Stage::at(Scene::Enter, total(Scene::Enter)),
            Stage::WORKSPACE
        );
        assert_eq!(Stage::at(Scene::Leave, 0.0), Stage::WORKSPACE);
        let end = Stage::at(Scene::Leave, total(Scene::Leave));
        assert!(end.start && end.mark == 0.0);
        assert_eq!(
            (end.start_left, end.start_recent, end.start_footer),
            (Look::REST, Look::REST, Look::REST)
        );
        assert_eq!(Stage::folding(0.0), Stage::WORKSPACE);
        assert!(Stage::folding(1.0).compact && Stage::folding(1.0).mark == 0.0);
    }

    #[test]
    fn scenes_move_without_jumps() {
        let mut found = Vec::new();
        for (id, scene) in [("scene.enter", Scene::Enter), ("scene.leave", Scene::Leave)] {
            for ch in jumps_in(|t| Stage::at(scene, t), total(scene)) {
                found.push((id, ch));
            }
        }
        // A fold, either way, at its steady pace.
        let out = |t: f64| Stage::folding((t / FOLD_SECS).clamp(0.0, 1.0) as f32);
        let back = |t: f64| Stage::folding(1.0 - (t / FOLD_SECS).clamp(0.0, 1.0) as f32);
        for ch in jumps_in(out, FOLD_SECS)
            .into_iter()
            .chain(jumps_in(back, FOLD_SECS))
        {
            found.push(("fold.compact", ch));
        }
        found.sort();
        found.dedup();
        let mut known: Vec<_> = KNOWN_JUMPS
            .iter()
            .map(|(a, b)| (*a, b.to_string()))
            .collect();
        known.sort();
        assert_eq!(found, known, "jumps found vs. the known list");
    }

    #[test]
    fn pieces_arrive_in_order() {
        // A sixteenth of a beat apart: header, rail, inspector, footer.
        let t = enter_leave() + 0.13;
        let s = Stage::at(Scene::Enter, t);
        assert!(s.header.o > s.rail.o && s.rail.o > s.inspector.o && s.inspector.o > s.footer.o);
    }
}
