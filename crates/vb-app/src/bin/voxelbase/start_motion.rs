//! The start page's projected ripple surface and its frosted Recent layer.

use super::clock::{self, Instant};
use std::sync::Arc;
use std::time::Duration;

use gpui::RenderImage;
use vb_app::dots::rand;
use vb_app::{Rect, backdrop, wordmark};
use vb_render::Image;

use super::{VoxelBase, to_render_image};

const WAVE_RATE: f64 = 0.58;
/// Ripples start once every this many wave units: four beats (its card,
/// `start.waves`; the user chose the beat over the old 2.25, 2026-12-01).
const WAVE_INTERVAL: f64 = 4.0 * WAVE_RATE;
const WAVE_LIFE: f32 = 3.1;
const GLASS_STEP: u32 = 4;
const FRAME: Duration = Duration::from_millis(42);

pub(super) struct StartMotion {
    epoch: Instant,
    seed: u64,
    fixed_phase: Option<f64>,
    pub(super) anchor: f32,
    scheduled: bool,
    background: Option<(GlassKey, Background)>,
}

impl StartMotion {
    pub(super) fn debug_frame(&self) -> Option<(f64, u64)> {
        self.fixed_phase.map(|phase| (phase, self.seed))
    }

    /// Where the start screen's ripples are in their cycle (start.waves),
    /// 0..1: a new ripple starts each time it wraps.
    pub(super) fn wave_phase(&self) -> f64 {
        let frame = (self.epoch.elapsed().as_millis() / FRAME.as_millis()) as u64;
        let beats = vb_app::rhythm::TEMPO.beats(frame as f64 * FRAME.as_secs_f64());
        let quiet = beats * WAVE_RATE + rand(self.seed, 0, 40) * WAVE_INTERVAL;
        (quiet / WAVE_INTERVAL).fract()
    }

    pub(super) fn new() -> Self {
        Self {
            epoch: Instant::now(),
            seed: std::env::var("VOXELBASE_START_SEED")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(clock::seed),
            fixed_phase: std::env::var("VOXELBASE_START_PHASE")
                .ok()
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v >= 0.0),
            anchor: 0.5,
            scheduled: false,
            background: None,
        }
    }
}

/// Choose actual lit cells near the pointer and use them in both the mark
/// and the background. Their return is staggered at the end of the resolve.
fn drop_cells(seed: u64, anchor: f32) -> impl Iterator<Item = (usize, usize)> {
    let mask = wordmark::letters();
    [-0.23, 0.0, 0.23]
        .into_iter()
        .enumerate()
        .filter_map(move |(i, dx)| {
            let col = (anchor + dx).clamp(0.08, 0.92) * 52.0;
            let candidates: Vec<_> = (0..mask.len())
                .filter(|&j| mask[j] && ((j % wordmark::COLS) as f32 - col).abs() < 3.0)
                .collect();
            candidates
                .get((rand(seed, i, 44) * candidates.len() as f64) as usize)
                .map(|&j| (i, j))
        })
}

pub(super) fn settle_mark(levels: &mut [f32], seed: u64, anchor: f32, settle: f64) {
    if !(0.0..1.0).contains(&settle) {
        return;
    }
    for (i, j) in drop_cells(seed, anchor) {
        levels[j] = if settle < 0.60 + i as f64 * 0.17 {
            0.0
        } else {
            1.0
        };
    }
}

#[derive(Clone, Copy)]
struct Source {
    x: f32,
    y: f32,
    strength: f32,
    age: f32,
}

fn wave(x: f32, y: f32, source: Source) -> f32 {
    let age = source.age;
    if !(0.0..WAVE_LIFE).contains(&age) {
        return 0.0;
    }
    let front = (x - source.x).hypot(y - source.y) - age * 1.04;
    let packet = (-((front + 0.09) / 0.40).powi(2)).exp();
    let decay = (age * 5.0).min(1.0) * (1.0 - age / WAVE_LIFE).powf(1.4);
    source.strength * packet * decay * (front * 11.0).cos()
}

fn camera(y: f32) -> f32 {
    3.5 / (3.5 + y * 0.55)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Dot {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub alpha: f32,
}

#[derive(Clone, Copy, PartialEq)]
struct GlassKey {
    w: u32,
    h: u32,
    top: u32,
    frame: u64,
    logo: Option<(Instant, u64, Option<Instant>)>,
    reduced: bool,
    ambient: bool,
}

#[derive(Clone)]
pub(super) struct Background {
    pub(super) dots: Arc<[Dot]>,
    pub(super) glass: Arc<RenderImage>,
}

pub(super) fn recent_width(width: f32) -> f32 {
    460.0f32.min((width * 0.53).max(0.0))
}

impl VoxelBase {
    pub(super) fn start_background(
        &mut self,
        leaving: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Background {
        let reduced = self.motion.reduced;
        let ambient = self.motion.ambient;
        let s = self.scale.max(0.1);
        let (w, h) = (
            (f64::from(self.frame_size.0) / s) as f32,
            (f64::from(self.frame_size.1) / s) as f32,
        );
        let state = &mut self.start_motion;
        if leaving
            && let Some((key, background)) = &state.background
            && key.w == w as u32
            && key.h == h as u32
            && key.top == self.top_inset as u32
        {
            return background.clone();
        }
        let responding = self
            .logo
            .is_some_and(|(since, _, _)| since.elapsed().as_secs_f64() < 5.5);
        let live = !leaving && !reduced && (ambient || responding) && state.fixed_phase.is_none();
        let frame = if live {
            (state.epoch.elapsed().as_millis() / FRAME.as_millis()) as u64
        } else {
            0
        };
        let key = GlassKey {
            w: w as u32,
            h: h as u32,
            top: self.top_inset as u32,
            frame,
            logo: self.logo,
            reduced,
            ambient,
        };
        if let Some((old, background)) = &state.background
            && *old == key
            && (!live || state.scheduled)
        {
            return background.clone();
        }
        let seconds = frame as f64 * FRAME.as_secs_f64();
        let beats = vb_app::rhythm::TEMPO.beats(seconds);
        let clock = state.fixed_phase.map_or(beats, |phase| phase + 1.0);
        let mut sources = Vec::with_capacity(5);
        let mut duck = 1.0;
        if !reduced {
            if ambient {
                let interval = WAVE_INTERVAL;
                let quiet = clock * WAVE_RATE + rand(state.seed, 0, 40) * interval;
                let cycle = (quiet / interval).floor() as usize;
                for offset in [0, 1] {
                    let i = cycle.wrapping_sub(offset);
                    sources.push(Source {
                        x: ((rand(state.seed, i, 41) - 0.5) * 2.45) as f32,
                        y: ((rand(state.seed, i, 42) - 0.5) * 1.55) as f32,
                        strength: (0.092 + rand(state.seed, i, 43) * 0.043) as f32,
                        age: (quiet % interval + offset as f64 * interval) as f32,
                    });
                }
            }

            let reply = if let Some(phase) = state.fixed_phase {
                if phase < 3.0 {
                    duck = 0.26;
                }
                Some(((phase - 3.0) * WAVE_RATE, state.seed))
            } else if let Some((entered, seed, left)) = self.logo {
                let hovered = left
                    .map_or_else(|| entered.elapsed(), |left| left.duration_since(entered))
                    .as_secs_f64();
                let settle = if hovered < wordmark::RESOLVE_END && left.is_some() {
                    hovered + wordmark::LEAVE
                } else {
                    wordmark::RESOLVE_END
                };
                let age = entered.elapsed().as_secs_f64();
                if left.map_or_else(
                    || hovered % wordmark::CYCLE < wordmark::RESOLVE_END,
                    |left| left.elapsed().as_secs_f64() < wordmark::LEAVE,
                ) {
                    duck = 0.26;
                }
                Some((vb_app::rhythm::TEMPO.beats(age - settle) * WAVE_RATE, seed))
            } else {
                None
            };
            if let Some((age, seed)) = reply.filter(|(age, _)| (0.0..3.7).contains(age)) {
                let layout = super::start::StartLayout::new(w, h);
                let pitch = layout.pitch;
                let left = 8.0 + layout.pad;
                for (i, j) in drop_cells(seed, state.anchor) {
                    let y = -0.59 + (j / wordmark::COLS) as f32 * 0.055;
                    let screen_x = left + ((j % wordmark::COLS) as f32 + 0.5) * pitch;
                    sources.push(Source {
                        x: (screen_x - w * 0.5) / (w.max(1.0) * 0.40 * camera(y)) - y * 0.21,
                        y,
                        strength: (0.20 + rand(seed, i, 45) * 0.11) as f32,
                        age: age as f32 - i as f32 * 0.30,
                    });
                }
            }
        }
        let dots = surface(w, h, state.seed, duck, &sources);
        if state.background.as_ref().is_none_or(|(k, _)| *k != key) {
            let next = Background {
                glass: to_render_image(glass(&dots, key)),
                dots: dots.into(),
            };
            if let Some((_, old)) = state.background.replace((key, next)) {
                self.stale.push((std::time::Instant::now(), old.glass)); // clock: real
            }
        }
        if live && !state.scheduled {
            state.scheduled = true;
            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                cx.background_executor().timer(FRAME).await;
                let _ = this.update(cx, |this, cx| {
                    this.start_motion.scheduled = false;
                    if this.start && this.nav.ws.is_none() {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        state.background.as_ref().unwrap().1.clone()
    }

    pub(super) fn clear_start_glass(&mut self) {
        if let Some((_, old)) = self.start_motion.background.take() {
            self.stale.push((std::time::Instant::now(), old.glass)); // clock: real
        }
    }
}

fn surface(w: f32, h: f32, seed: u64, duck: f32, sources: &[Source]) -> Vec<Dot> {
    let mut dots = Vec::with_capacity(49 * 37);
    let layout = super::start::StartLayout::new(w, h);
    let left = layout.left;
    let pad = 8.0 + layout.pad;
    let button_height = 52.0 + 44.0 * layout.reveal;
    let action_h = if (left - 2.0 * layout.pad).min(layout.actions_max) < 448.0 {
        2.0 * button_height + 8.0
    } else {
        button_height
    };
    let rects = [
        [
            pad,
            28.0 + pad,
            left - pad,
            28.0 + pad + layout.pitch * 7.0 + 18.0 + layout.reveal * 72.0,
        ],
        [
            pad,
            h - 46.0 - pad - action_h,
            (left - pad).min(pad + layout.actions_max),
            h - 46.0 - pad,
        ],
        [8.0, h - 38.0, w - 8.0, h],
    ];
    for row in (0..37).rev() {
        let y = (row as f32 - 18.0) / 16.0;
        let k = camera(y);
        for col in 0..49 {
            if w < 640.0 && col % 2 != 0 {
                continue;
            }
            let x = (col as f32 - 24.0) / 15.0;
            let height: f32 = sources.iter().map(|&s| wave(x, y, s)).sum();
            let px = w * (0.5 + (x + y * 0.21) * 0.40 * k);
            let py = h * (0.5 + (y * 0.51 - height * 0.61) * 1.08 * k);
            if px < 0.0 || px > w || py < 0.0 || py > h {
                continue;
            }
            let gain = rects
                .iter()
                .map(|&[l, t, r, b]| {
                    let d = (l - px)
                        .max(px - r)
                        .max(0.0)
                        .hypot((t - py).max(py - b).max(0.0));
                    0.25 + 0.75 * (d / 64.0).min(1.0)
                })
                .fold(1.0, f32::min);
            let crest = height.max(0.0);
            let trough = (-height).max(0.0);
            let grain = 0.80 + rand(seed, row * 49 + col, 46) as f32 * 0.20;
            dots.push(Dot {
                x: px,
                y: py,
                radius: (1.05 + crest * 3.2 + trough * 0.8) * k,
                alpha: (0.105 + crest * 3.0 + trough * 0.75).min(0.72) * duck * gain * grain,
            });
        }
    }
    dots
}

/// Pre-integrate the same painted dots on the blur grid, so subpixel dots do
/// not disappear when sampled. Then use the existing frosted-glass filter.
fn glass(dots: &[Dot], key: GlassKey) -> Image {
    let step = GLASS_STEP as f32;
    let (w, h) = (
        key.w.div_ceil(GLASS_STEP).max(1),
        key.h.div_ceil(GLASS_STEP).max(1),
    );
    let whole = Rect { x: 0, y: 0, w, h };
    let mut light = vec![0.0; (w * h) as usize];
    for &dot in dots {
        let x = dot.x / step - 0.5;
        let y = dot.y / step - 0.5;
        let (fx, fy) = (x.fract().rem_euclid(1.0), y.fract().rem_euclid(1.0));
        let (ix, iy) = (x.floor() as i32, y.floor() as i32);
        let energy = (dot.radius / step).powi(2) * std::f32::consts::PI * dot.alpha;
        for (dx, wx) in [(0, 1.0 - fx), (1, fx)] {
            for (dy, wy) in [(0, 1.0 - fy), (1, fy)] {
                let (u, v) = (ix + dx, iy + dy);
                if u >= 0 && v >= 0 && u < w as i32 && v < h as i32 {
                    light[(v as u32 * w + u as u32) as usize] += energy * wx * wy;
                }
            }
        }
    }
    let rgba = light
        .into_iter()
        .flat_map(|v| {
            let n = (4.0 + v.min(1.0) * 240.0).round() as u8;
            [n, n, n, 255]
        })
        .collect();
    let image = Image {
        width: w,
        height: h,
        rgba,
    };
    let x = ((key.w as f32 - 8.0 - recent_width(key.w as f32)).max(0.0) / step) as u32;
    let y = ((8 + key.top) / GLASS_STEP).min(h - 1);
    let right = key.w.saturating_sub(8).div_ceil(GLASS_STEP).max(x + 1);
    let bottom = key.h.saturating_sub(46).div_ceil(GLASS_STEP).max(y + 1);
    let region = Rect {
        x,
        y,
        w: right - x,
        h: bottom - y,
    };
    let scene = backdrop::Scene {
        ground: [4; 3],
        rects: vec![],
        images: vec![(whole, &image)],
    };
    backdrop::frosted(
        &scene,
        region,
        16.0 / f64::from(GLASS_STEP),
        [24., 24., 24., 0.62],
        1,
    )
}
