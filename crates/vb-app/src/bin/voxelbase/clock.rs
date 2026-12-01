//! The one clock every animation in the shell reads (docs/design/motion.md,
//! rule M1).
//!
//! Nothing else in the shell may read the wall clock: `tests/motion_clock.rs`
//! fails on `std::time::Instant` / `SystemTime` outside this file unless the
//! line is marked `// clock: real` (GPU image release, performance timing:
//! things that must follow real time even when animations do not).
//!
//! `VOXELBASE_CLOCK=manual` starts the clock at zero and moves it only
//! through `advance`, so a test can step animations frame by frame and get
//! the same frames every run. Seeds come from `seed()`, which is fixed in
//! manual mode for the same reason.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

enum Mode {
    Real,
    /// Virtual nanoseconds since `t0`, moved only by `advance`.
    Manual {
        t0: std::time::Instant,
        nanos: AtomicU64,
    },
}

fn mode() -> &'static Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    MODE.get_or_init(|| {
        if std::env::var("VOXELBASE_CLOCK").is_ok_and(|v| v == "manual") {
            Mode::Manual {
                t0: std::time::Instant::now(),
                nanos: AtomicU64::new(0),
            }
        } else {
            Mode::Real
        }
    })
}

/// A moment on the animation clock (a drop-in for `std::time::Instant`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instant(std::time::Instant);

impl Instant {
    pub fn now() -> Self {
        match mode() {
            Mode::Real => Instant(std::time::Instant::now()),
            Mode::Manual { t0, nanos } => {
                Instant(*t0 + Duration::from_nanos(nanos.load(Ordering::SeqCst)))
            }
        }
    }

    pub fn elapsed(&self) -> Duration {
        Instant::now().duration_since(*self)
    }

    /// Time from `earlier` to this moment (zero if `earlier` is later).
    pub fn duration_since(&self, earlier: Instant) -> Duration {
        self.0.saturating_duration_since(earlier.0)
    }
}

impl std::ops::Sub<Duration> for Instant {
    type Output = Instant;
    fn sub(self, d: Duration) -> Instant {
        Instant(self.0 - d)
    }
}

impl std::ops::Add<Duration> for Instant {
    type Output = Instant;
    fn add(self, d: Duration) -> Instant {
        Instant(self.0 + d)
    }
}

impl std::ops::Sub<Instant> for Instant {
    type Output = Duration;
    fn sub(self, earlier: Instant) -> Duration {
        self.duration_since(earlier)
    }
}

/// Whether the clock only moves through `advance`.
pub fn manual() -> bool {
    matches!(mode(), Mode::Manual { .. })
}

/// Move a manual clock on by `d` (no effect on the real clock).
pub fn advance(d: Duration) {
    if let Mode::Manual { nanos, .. } = mode() {
        nanos.fetch_add(d.as_nanos() as u64, Ordering::SeqCst);
    }
}

/// Time on the clock since it started (manual clock: the virtual time).
pub fn since_start() -> Duration {
    match mode() {
        Mode::Real => Duration::ZERO,
        Mode::Manual { nanos, .. } => Duration::from_nanos(nanos.load(Ordering::SeqCst)),
    }
}

/// The step file of a trace test (`VOXELBASE_CLOCK_STEP`): lines of
/// `<n> <seconds>`; the shell advances the manual clock by the seconds of
/// each new `n` and reports `n` with the next frame's probes.
pub fn step_file() -> Option<std::path::PathBuf> {
    manual()
        .then(|| std::env::var_os("VOXELBASE_CLOCK_STEP").map(Into::into))
        .flatten()
}

/// A fresh seed for a seeded motion: the wall clock's nanoseconds, or a
/// fixed sequence on a manual clock (same run, same frames: rule M10).
pub fn seed() -> u64 {
    match mode() {
        Mode::Real => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64),
        Mode::Manual { .. } => {
            static NEXT: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
            NEXT.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::SeqCst)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_subtract_and_saturate() {
        let a = Instant::now();
        let b = a + Duration::from_millis(40);
        assert_eq!(b - a, Duration::from_millis(40));
        assert_eq!(a - b, Duration::ZERO);
        assert_eq!((b - Duration::from_millis(40)), a);
    }
}
