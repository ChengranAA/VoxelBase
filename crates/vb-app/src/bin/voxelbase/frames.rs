//! Frame timing (motion spec M12), for finding where animation stutters:
//! with `VOXELBASE_FRAMES=<file>` every frame writes one line, the time
//! from `render` starting to the last paint (build, layout and paint on
//! the CPU) and the time since the previous frame began.
//!
//!   frame  <n>  <cpu ms>  <gap ms>  [<part>=<ms> …]
//!
//! The parts include the 3D view's (`3d.*`, from `vb_mesh::stage`): its
//! colours, drawing and reading back, overlays and the image for GPUI.

use std::io::Write;
use std::sync::Mutex;
use std::time::Instant; // clock: real (frame timing)

use gpui::{canvas, IntoElement, Styled};

struct Log {
    file: std::fs::File,
    n: u64,
    began: Option<Instant>,
    last_began: Option<Instant>,
    notes: String,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);
static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

pub fn on() -> bool {
    *ON.get_or_init(|| {
        let Some(path) = std::env::var_os("VOXELBASE_FRAMES") else {
            return false;
        };
        match std::fs::File::create(path) {
            Ok(file) => {
                // The 3D view's parts too (`vb_mesh::stage`).
                vb_mesh::stage::collect(true);
                *LOG.lock().unwrap() = Some(Log {
                    file,
                    n: 0,
                    began: None,
                    last_began: None,
                    notes: String::new(),
                });
                true
            }
            Err(_) => false,
        }
    })
}

/// At the top of `render`.
pub fn begin() {
    if !on() {
        return;
    }
    if let Some(log) = LOG.lock().unwrap().as_mut() {
        log.began = Some(Instant::now()); // clock: real
    }
}

/// A part of this frame's work, timed from `since`.
pub fn note(name: &str, since: Instant) {
    if !on() {
        return;
    }
    if let Some(log) = LOG.lock().unwrap().as_mut() {
        let ms = since.elapsed().as_secs_f64() * 1000.0;
        log.notes.push_str(&format!("\t{name}={ms:.2}"));
    }
}

/// Painted last: closes the frame's line.
pub fn end() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |_, _, _, _| {
            let mut guard = LOG.lock().unwrap();
            let Some(log) = guard.as_mut() else { return };
            let Some(began) = log.began.take() else {
                return;
            };
            let now = Instant::now(); // clock: real
            let cpu = (now - began).as_secs_f64() * 1000.0;
            let gap = log
                .last_began
                .map_or(0.0, |l| (began - l).as_secs_f64() * 1000.0);
            log.last_began = Some(began);
            log.n += 1;
            let mut notes = std::mem::take(&mut log.notes);
            for (name, ms) in vb_mesh::stage::take() {
                notes.push_str(&format!("\t{name}={ms:.2}"));
            }
            let _ = writeln!(log.file, "frame\t{}\t{cpu:.2}\t{gap:.2}{notes}", log.n);
        },
    )
    .absolute()
    .size_0()
}

/// With `VOXELBASE_FRAMES_DRIVE` set, the window plays its own moves to
/// be timed: FILES opens or closes, then the column folds or unfolds,
/// every 1.5 s after a 3 s settle.
pub fn drive(cx: &mut gpui::Context<super::VoxelBase>) {
    if std::env::var_os("VOXELBASE_FRAMES_DRIVE").is_none() {
        return;
    }
    cx.spawn(async move |this: gpui::WeakEntity<super::VoxelBase>, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_secs(3))
            .await;
        for k in 0u32.. {
            let alive = this.update(cx, |this, cx| {
                if k % 4 < 2 {
                    this.toggle_navigator();
                } else {
                    this.toggle_column();
                }
                cx.notify();
            });
            if alive.is_err() {
                break;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
        }
    })
    .detach();
}
