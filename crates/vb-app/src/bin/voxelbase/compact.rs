//! A state screen for window sizes that leave no usable imaging workspace.

use std::time::Instant;

use super::*;
use vb_app::dots::{DotField, Ink, rand};
use vb_app::dots3d::{Dot, DotCamera, DotField3d, ProjectedDot};
use vb_app::{ease, rhythm::TEMPO, wordmark};

#[derive(Default)]
pub(super) struct Compact {
    pub active: bool,
    since: Option<Instant>,
    seed: u64,
    tick_scheduled: bool,
}

impl Compact {
    pub fn update(&mut self, layout: &Layout, start: bool, animated: bool) -> bool {
        // A little extra space on recovery keeps live resizing from toggling
        // the two screens repeatedly at the same pixel.
        let active = !fits(layout, start, if self.active { 8.0 } else { 0.0 });
        if active == self.active {
            return false;
        }
        self.active = active;
        self.since = animated.then(Instant::now);
        if active {
            self.seed = ui::clock().to_bits();
        }
        true
    }

    pub fn elapsed(&self) -> Option<f64> {
        self.since.map(|since| since.elapsed().as_secs_f64())
    }
}

fn fits(layout: &Layout, start: bool, margin: f64) -> bool {
    let scale = layout.scale;
    let width = f64::from(layout.width) / scale;
    let height = f64::from(layout.height) / scale;
    if width < (if start { 700.0 } else { 760.0 }) + margin || height < 540.0 + margin {
        return false;
    }
    start
        || layout.panes.iter().all(|(_, pane)| {
            f64::from(pane.w) / scale >= 96.0 + margin && f64::from(pane.h) / scale >= 96.0 + margin
        })
}

const ARRIVE_SECS: f64 = 1.25;

fn projected_wordmark(
    seed: u64,
    time: f64,
    width: f32,
    height: f32,
    pitch: f32,
) -> Vec<ProjectedDot> {
    let stable_at = ARRIVE_SECS - ease::SETTLE.secs();
    // Once motion has settled, even the projection's depth ties should
    // be independent of the entry seed.
    let seed = if time < stable_at { seed } else { 0 };
    let gather = ease::GLIDE.at(time / stable_at);
    let settle = ease::SETTLE.after(time, stable_at) as f32;
    // Keep the same physical dots throughout the move. A seeded field
    // determines depth and displacement, so no frame toggles cells on/off.
    let marks = wordmark::styled(DotField::text("VOXELBASE"), settle, pitch);
    let [cx, cy] = marks.center();
    let dots = marks
        .ink
        .iter()
        .enumerate()
        .filter_map(|(i, &ink)| {
            if !ink.visible() {
                return None;
            }
            let delay = rand(seed, i, 8) * 0.14;
            let progress = ease::GLIDE.at((time - delay) / (stable_at - delay));
            let wave = 1.0 - progress;
            let x = (i % marks.cols) as f64 - f64::from(cx);
            let y = (i / marks.cols) as f64 - f64::from(cy);
            let noise = |salt| rand(seed, i, salt) * 2.0 - 1.0;
            let mut form = marks.form_at(i);
            form.spread += (wave * 0.43) as f32;
            form.size *= (1.0 - wave * 0.32) as f32;
            Some(Dot {
                position: [
                    wave * noise(31) * 6.0,
                    x + wave * noise(32) * 6.0,
                    -y + wave * noise(33) * 7.0,
                ],
                ink: ink.scaled(0.40 + 0.60 * ease::GLIDE.at((time - delay) / 0.72) as f32),
                form,
            })
        })
        .collect();
    let lean = 1.0 - gather;
    let camera = DotCamera {
        yaw: (rand(seed, 0, 71) - 0.5) * 0.7 * lean,
        pitch: (rand(seed, 0, 72) - 0.5) * 0.75 * lean,
        radius: f64::from(width.min(height) / (2.0 * pitch)),
        perspective: true,
    };
    camera.project(
        &DotField3d {
            center: [0.0; 3],
            dots,
        },
        width,
        height,
    )
}

fn grid(cols: usize, rows: usize, seed: u64, burst: Option<(f64, f64)>) -> DotField {
    let origin = (
        0.32 + rand(seed, 0, 201) * 0.36,
        0.35 + rand(seed, 0, 202) * 0.30,
    );
    let intensity = 0.065 + rand(seed, 0, 203) * 0.030;
    DotField::from_fn(cols, rows, |x, y| {
        let glow = burst.map_or(0.0, |(t, gain)| {
            let u = x as f64 / cols as f64;
            let v = y as f64 / rows as f64;
            let distance = (u - origin.0).hypot(v - origin.1);
            let phase = t / TEMPO.beat() - distance * 2.3;
            let envelope = (1.0 - (phase - 0.28).abs() / 0.28).clamp(0.0, 1.0);
            let grain = 0.35 + 0.65 * rand(seed, y * cols + x, 204);
            intensity * envelope * envelope * grain * gain
        });
        Ink::Faint((0.074 + glow) as f32)
    })
}

impl VoxelBase {
    pub(super) fn compact_screen(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let size = window.viewport_size();
        let width = f32::from(size.width);
        let height = f32::from(size.height);
        let seed = self.compact.seed;
        let elapsed = self.compact.elapsed().filter(|_| self.motion.transitions());
        let arriving = elapsed.filter(|&t| t < ARRIVE_SECS);
        let idle = elapsed.and_then(|_| self.motion.drifting());
        if arriving.is_some() {
            window.request_animation_frame();
        } else if elapsed.is_some() && !self.compact.tick_scheduled {
            self.compact.tick_scheduled = true;
            let wait = if idle.is_some() {
                Duration::from_millis(95)
            } else {
                Duration::from_secs_f64(
                    (motion::IDLE_DRIFT - self.motion.last_input.elapsed().as_secs_f64()).max(0.08),
                )
            };
            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    this.compact.tick_scheduled = false;
                    if this.compact.active {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        let pulse = TEMPO.beat() * 8.0;
        let (grid_seed, burst) = if let Some(idle) = idle {
            (
                seed ^ ((idle / pulse).floor() as u64).wrapping_add(1),
                Some((idle % pulse, 1.0)),
            )
        } else {
            (
                seed,
                arriving.map(|t| {
                    let fade = 1.0 - ease::LEAVE.after(t, ARRIVE_SECS - ease::LEAVE.secs());
                    (t - TEMPO.beat() / 2.0, fade)
                }),
            )
        };
        let grid_pitch = 7.0f32.max((width * height / 3_400.0).sqrt());
        let cols = (width / grid_pitch).floor().max(1.0) as usize;
        let rows = (height / grid_pitch).floor().max(1.0) as usize;
        let pitch = (width * 0.48 / wordmark::COLS as f32)
            .min(height / 12.0)
            .clamp(0.01, 5.2);
        let diameter = pitch * 0.64;
        let mark = if let Some(time) = arriving {
            let points = projected_wordmark(seed, time, width, height, pitch);
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    for p in &points {
                        ui::paint_dot(
                            window,
                            bounds.origin,
                            (p.position[0], p.position[1]),
                            diameter * p.scale * p.form.size,
                            p.form,
                            ui::ink(p.ink),
                        );
                    }
                },
            )
            .absolute()
            .inset_0()
            .into_any_element()
        } else {
            let marks = wordmark::styled(DotField::text("VOXELBASE"), 1.0, pitch);
            ui::field(marks)
                .dot(diameter)
                .pitch(pitch)
                .into_any_element()
        };
        ui::probe(div(), ui::Probe::Region, "compact-screen")
            .id("compact-screen")
            .size_full()
            .overflow_hidden()
            .bg(c(INK))
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&self.focus)
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
                let was_drifting = this.motion.drifting().is_some();
                this.motion.moved();
                if was_drifting {
                    cx.notify();
                }
            }))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        ui::field(grid(cols, rows, grid_seed, burst))
                            .dot(1.45)
                            .pitch(grid_pitch),
                    ),
            )
            .child(mark)
            .when(ui::probing(), |d| d.child(ui::probe_flush()))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_wordmarks_are_seeded_and_finish_in_the_same_place() {
        let frame = |seed, time| projected_wordmark(seed, time, 660.0, 660.0, 5.0);
        assert_eq!(frame(11, 0.4), frame(11, 0.4));
        assert_ne!(frame(11, 0.4), frame(12, 0.4));
        assert_eq!(frame(11, 0.0).len(), frame(11, 0.4).len());
        assert_eq!(frame(11, 0.4).len(), frame(11, ARRIVE_SECS).len());
        assert_eq!(frame(11, ARRIVE_SECS), frame(12, ARRIVE_SECS));
        assert_eq!(
            frame(11, ARRIVE_SECS).len(),
            wordmark::letters().into_iter().filter(|&dot| dot).count()
        );
    }

    #[test]
    fn minimum_size_depends_on_the_drawer_and_timeline() {
        let layout =
            |w, h, drawer, timeline| Layout::with_options(w, h, 1.0, drawer, 28.0, timeline);
        assert!(fits(&layout(880, 620, false, 0.0), false, 0.0));
        assert!(!fits(&layout(660, 660, true, 1100.0), false, 0.0));
        assert!(!fits(&layout(880, 620, true, 370.0), false, 0.0));
        assert!(fits(&layout(1024, 700, true, 110.0), false, 0.0));
        assert!(!fits(&layout(1000, 510, false, 0.0), false, 0.0));
        let mut compact = Compact::default();
        assert!(compact.update(&layout(750, 600, false, 0.0), false, false));
        assert!(!compact.update(&layout(763, 600, false, 0.0), false, false));
        assert!(compact.active);
        assert!(compact.update(&layout(780, 600, false, 0.0), false, false));
        assert!(!compact.active);
    }
}
