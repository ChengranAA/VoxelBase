//! Where a 3D frame's time goes: named parts, collected while timing is
//! on (the app turns it on with `VOXELBASE_FRAMES`) and taken by whoever
//! writes the frame's line. Off, a mark costs one atomic load.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant; // clock: real (frame timing)

static ON: AtomicBool = AtomicBool::new(false);
static MARKS: Mutex<Vec<(&'static str, f64)>> = Mutex::new(Vec::new());

/// Turns collecting on or off.
pub fn collect(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// A start time to mark from, when collecting.
pub fn start() -> Option<Instant> {
    ON.load(Ordering::Relaxed).then(Instant::now) // clock: real
}

/// Notes `name` as the time since `since`; nothing when not collecting.
pub fn mark(name: &'static str, since: Option<Instant>) {
    if let Some(t) = since {
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        MARKS.lock().unwrap_or_else(|e| e.into_inner()).push((name, ms));
    }
}

/// The parts noted since the last take, in order.
pub fn take() -> Vec<(&'static str, f64)> {
    std::mem::take(&mut *MARKS.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_only_while_collecting() {
        collect(false);
        mark("off", start());
        collect(true);
        mark("on", start());
        collect(false);
        let got = take();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "on");
    }
}
