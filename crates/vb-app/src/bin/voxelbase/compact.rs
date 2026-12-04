//! A state screen for window sizes that leave no usable imaging workspace.

use super::clock::Instant;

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
    /// The size has been checked once (a window that opens small plays
    /// the wordmark's gathering; later the fold carries it in).
    decided: bool,
    /// Waiting motion's strength (0–1) and when it was last updated.
    wait: f32,
    wait_at: Option<Instant>,
    /// The window size last drawn, and when it last changed.
    size: (u32, u32),
    size_at: Option<Instant>,
    wait_scheduled: bool,
}

/// Seconds without input or resizing before the waiting motion begins.
const WAIT_AFTER: f64 = 1.2;
/// Seconds for the waiting motion to fade in, and to give way.
const WAIT_IN: f64 = 0.6;
const WAIT_OUT: f64 = 0.15;

impl Compact {
    /// The waiting motion's strength last drawn (trace tests).
    pub fn wait_strength(&self) -> f32 {
        self.wait
    }

    /// The waiting motion's strength now: rises after a pause in input and
    /// resizing, gives way at once (in 0.15 s) when either resumes.
    pub fn waiting(&mut self, size: (u32, u32), last_input: Instant, allowed: bool) -> f32 {
        let now = Instant::now();
        if size != self.size {
            self.size = size;
            self.size_at = Some(now);
        }
        let quiet = self
            .size_at
            .map_or(last_input, |t| t.max(last_input))
            .elapsed()
            .as_secs_f64();
        let dt = self
            .wait_at
            .replace(now)
            .map_or(0.0, |t| now.duration_since(t).as_secs_f64());
        let up = allowed && quiet >= WAIT_AFTER;
        self.wait = if up {
            // Rise only for the time since the pause became long enough
            // (the first frame after a quiet spell spans the whole spell).
            let dt = dt.min(quiet - WAIT_AFTER);
            (self.wait + (dt / WAIT_IN) as f32).min(1.0)
        } else {
            (self.wait - (dt / WAIT_OUT) as f32).max(0.0)
        };
        self.wait
    }
}

/// Waiting motion on the meter: a soft light running along the dots still
/// to go (the way the window has to grow), `t` seconds into waiting.
fn meter_row(n: usize, lit: usize, t: f64, wait: f32) -> DotField {
    let rest = n.saturating_sub(lit) as f64;
    let period = TEMPO.beat() * 2.0;
    let head = (t / period).fract() * (rest + 4.0) - 2.0;
    DotField::row((0..n).map(|j| {
        if j < lit {
            return vb_app::dots::ON;
        }
        let d = (j - lit) as f64 - head;
        let glow = (-(d / 1.4).powi(2)).exp() as f32 * wait;
        Ink::Faint(0.16 + 0.42 * glow)
    }))
}

/// Waiting motion on the wordmark: every four beats a soft light sweeps
/// across it on a slant (dots bloom a little as it passes).
fn mark_sweep(marks: DotField, pitch: f32, t: f64, wait: f32) -> DotField {
    if wait <= 0.0 {
        return marks;
    }
    let period = TEMPO.beat() * 4.0;
    let span = wordmark::COLS as f64 + wordmark::ROWS as f64 * 0.6 + 16.0;
    let at = (t / period).fract() * span - 8.0;
    marks.shaped(|x, y, ink, mut form| {
        if !ink.visible() {
            return form;
        }
        let d = x as f64 + (wordmark::ROWS - 1 - y) as f64 * 0.6 - at;
        let glow = (-(d / 2.4).powi(2)).exp() as f32 * wait;
        form.spread += glow * pitch * 0.32;
        form.size *= 1.0 + glow * 0.14;
        form
    })
}

/// The smallest window (logical px): the compact screen still shows its
/// wordmark, two rows of readouts and the size meter whole.
pub(super) const MIN_WINDOW: (f32, f32) = (400.0, 420.0);

/// Where the compact screen's pieces go in a window (logical px).
#[derive(Debug, Clone, Copy)]
pub(super) struct Geometry {
    pub pitch: f32,
    pub diameter: f32,
    pub mark_x: f32,
    pub top: f32,
    pub mark_w: f32,
    pub mark_h: f32,
    pub column: f32,
    pub per_row: usize,
    pub row_h: f32,
    pub reads_y: f32,
    pub meter_top: f32,
    pub fit_rows: usize,
}

impl Geometry {
    /// Design board "Compact2", option A: the wordmark, the readouts under
    /// it, a hairline, the size meter: one column, everything on its left
    /// edge, the column centred in the window and the group centred
    /// vertically (no empty band between the parts). Spacing keeps to an
    /// 8 px rhythm. On short windows the meter keeps to the bottom and the
    /// readouts give way row by row.
    pub fn new(width: f32, height: f32, reads: usize) -> Self {
        let column = (width - 48.0).clamp(120.0, 440.0);
        // The mark never wider than the column it heads.
        let pitch = (width * 0.48 / wordmark::COLS as f32)
            .min(height / 12.0)
            .min(column * 0.72 / wordmark::COLS as f32)
            .clamp(0.01, 5.2);
        let (mark_w, mark_h) = (wordmark::COLS as f32 * pitch, wordmark::ROWS as f32 * pitch);
        let per_row = if column >= 340.0 { 2 } else { 1 };
        let row_h = 48.0f32;
        let meter_h = 56.0f32;
        let wanted = reads.div_ceil(per_row) as f32 * row_h;
        let (after_mark, before_meter) = (32.0, 24.0);
        let block = mark_h + after_mark + wanted + before_meter + meter_h;
        let top = ((height - block) / 2.0).max(16.0).round();
        let meter_top = (top + mark_h + after_mark + wanted + before_meter)
            .min(height - 16.0 - meter_h)
            .round();
        let reads_y = (top + mark_h + after_mark).round();
        Geometry {
            pitch,
            diameter: pitch * 0.64,
            mark_x: ((width - column) / 2.0).round(),
            top,
            mark_w,
            mark_h,
            column,
            per_row,
            row_h,
            reads_y,
            meter_top,
            fit_rows: ((meter_top - 16.0 - reads_y) / row_h).floor().max(0.0) as usize,
        }
    }
}

impl Compact {
    /// Whether the window (just) became too small for the workspace, or
    /// big enough again; switches at the limit itself.
    pub fn update(&mut self, layout: &Layout, animated: bool) -> bool {
        let first = !std::mem::replace(&mut self.decided, true);
        // A little extra space on recovery keeps live resizing from toggling
        // the two screens repeatedly at the same pixel.
        let active = !fits(layout, if self.active { 8.0 } else { 0.0 });
        if active == self.active {
            return false;
        }
        self.active = active;
        self.since = (first && animated).then(Instant::now);
        if active {
            self.seed = ui::clock().to_bits();
        }
        true
    }

    pub fn elapsed(&self) -> Option<f64> {
        self.since.map(|since| since.elapsed().as_secs_f64())
    }
}

/// The minimum size of the full workspace, in logical pixels.
const WORKSPACE_MIN: (f64, f64) = (720.0, 540.0);

fn fits(layout: &Layout, margin: f64) -> bool {
    let scale = layout.scale;
    let width = f64::from(layout.width) / scale;
    let height = f64::from(layout.height) / scale;
    let (need_w, need_h) = WORKSPACE_MIN;
    width >= need_w + margin
        && height >= need_h + margin
        // The largest view must fit: in 1+3 the column beside it may grow
        // small (the time drawer open) without the workspace folding away.
        // Panes an arrangement leaves out (single, montage, pair) are
        // empty on purpose; 3D alone in SINGLE counts as the view.
        && layout
            .panes
            .iter()
            .map(|(_, pane)| *pane)
            .chain(std::iter::once(layout.surface))
            .filter(|pane| pane.w > 0)
            .max_by_key(|pane| u64::from(pane.w) * u64::from(pane.h))
            .is_some_and(|pane| {
                f64::from(pane.w) / scale >= 96.0 + margin
                    && f64::from(pane.h) / scale >= 96.0 + margin
            })
}

const ARRIVE_SECS: f64 = vb_app::motion::COMPACT_ARRIVE.beats * 0.625;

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
        let st = self.stage;
        let reads = self.compact_readouts();
        let g = Geometry::new(width, height, reads.len());
        let (pitch, diameter) = (g.pitch, g.diameter);
        let (mark_x, top, mark_w, mark_h) = (g.mark_x, g.top, g.mark_w, g.mark_h);
        let (column, per_row, row_h, reads_y, meter_top) =
            (g.column, g.per_row, g.row_h, g.reads_y, g.meter_top);
        let reads: Vec<_> = reads.into_iter().take(g.fit_rows * per_row).collect();
        // Folding: 1 at rest. While the fold runs, the overlay draws the
        // wordmark on its way between here and the header.
        let folding = self.fold.moving();
        let p = if folding { st.fold } else { 1.0 };
        let gliding = folding;
        // Waiting: after a pause the meter and the wordmark move a little;
        // any input or resizing makes them give way at once.
        let wait = self.compact.waiting(
            (width.round() as u32, height.round() as u32),
            self.motion.last_input,
            self.motion.transitions() && !folding && arriving.is_none(),
        );
        if wait > 0.0 {
            window.request_animation_frame();
        } else if self.motion.transitions() && !folding && !self.compact.wait_scheduled {
            // Wake up when the pause is long enough for the waiting motion.
            self.compact.wait_scheduled = true;
            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs_f64(WAIT_AFTER + 0.05))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.compact.wait_scheduled = false;
                    if this.compact.active {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        let clock = ui::clock();
        let mark = if gliding {
            div().into_any_element()
        } else if let Some(time) = arriving {
            let points = projected_wordmark(seed, time, width, height, pitch);
            // The projection is centred in its box: centre the box on the mark.
            let (cx_, cy_) = (mark_x + mark_w / 2.0, top + mark_h / 2.0);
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
            .left(px(cx_ - width / 2.0))
            .top(px(cy_ - height / 2.0))
            .w(px(width))
            .h(px(height))
            .into_any_element()
        } else {
            let marks = mark_sweep(
                wordmark::styled(DotField::text("VOXELBASE"), 1.0, pitch),
                pitch,
                clock,
                wait,
            );
            div()
                .absolute()
                .left(px(mark_x))
                .top(px(top))
                .child(
                    ui::field(marks)
                        .dot(diameter)
                        .pitch(pitch)
                        .size(mark_w, mark_h),
                )
                .into_any_element()
        };
        // Readouts rise in after the wordmark (fold, or the gathering when
        // the window opened small).
        let rise = |k: usize| match arriving {
            Some(t) => transition::Look::arrive(
                t,
                ARRIVE_SECS * 0.55 + k as f64 * vb_app::ease::STAGGER,
                0.0,
                8.0,
            ),
            None => {
                let a = transition::fold_window(p, 0.6 + 0.04 * k as f32, 0.3);
                transition::Look {
                    o: a,
                    dx: 0.0,
                    dy: (1.0 - a) * 8.0,
                }
            }
        };
        let cell_w = (column - (per_row as f32 - 1.0) * 16.0) / per_row as f32;
        let grid_el = div()
            .absolute()
            .left(px(mark_x))
            .top(px(reads_y))
            .w(px(column))
            .flex()
            .flex_wrap()
            .gap_x(px(16.0))
            .children(reads.into_iter().enumerate().map(|(k, (key, value))| {
                rise(k).on(div()
                    .w(px(cell_w))
                    .h(px(row_h))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(ui::mono(key, 9.0).text_color(c(TEXT_4)))
                    .child(value))
            }));
        let meter = self.size_meter(width, height, column, clock, wait);
        let meter_look = match arriving {
            Some(t) => transition::Look::arrive(t, ARRIVE_SECS * 0.7, 0.0, 6.0),
            None => {
                let a = transition::fold_window(p, 0.72, 0.28);
                transition::Look {
                    o: a,
                    dx: 0.0,
                    dy: (1.0 - a) * 6.0,
                }
            }
        };
        let layout = self.layout();
        ui::probe(div(), ui::Probe::Region, "compact-screen")
            .id("compact-screen")
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(c(INK))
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
                    .opacity(transition::fold_window(p, 0.5, 0.3))
                    .child(
                        ui::field(grid(cols, rows, grid_seed, burst))
                            .dot(1.45)
                            .pitch(grid_pitch),
                    ),
            )
            .child(mark)
            .child(grid_el)
            // A hairline between what is said and the meter.
            .child(
                div()
                    .absolute()
                    .left(px(mark_x))
                    .top(px(meter_top - 12.0))
                    .w(px(column))
                    .h(px(1.0))
                    .bg(line(0.10))
                    .opacity(transition::fold_window(p, 0.7, 0.3)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(mark_x))
                    .top(px(meter_top))
                    .w(px(column))
                    // (The look moves the content: the box stays placed.)
                    .child(meter_look.on(meter)),
            )
            .children(self.wordmark_glide(&layout))
            .when(ui::probing(), |d| d.child(ui::probe_flush()))
            .into_any_element()
    }

    /// What the compact screen says (keys in the interface's mono caps).
    pub(super) fn compact_readouts(&self) -> Vec<(&'static str, AnyElement)> {
        let v = &self.viewer;
        // One line, its end fading into the screen (names.md F2; the
        // compact screen has no tips).
        let name = |t: String| {
            ui::cut(
                div().text_size(px(13.0)).text_color(c(TEXT)).child(t.clone()),
                ui::need_plain(t, ui::SANS, 13.0),
                c(INK),
            )
            .into_any_element()
        };
        let mut out = vec![
            ("image", name(self.title.clone())),
            (
                "crosshair · mm",
                ui::dots(
                    format!("{:.2} {:.2} {:.2}", v.cursor[0], v.cursor[1], v.cursor[2]),
                    16.0,
                )
                .text_color(c(TEXT))
                .into_any_element(),
            ),
            (
                "label · size",
                name(format!(
                    "{} · {:.1} mm",
                    v.label_name(v.edit.label),
                    v.edit.radius_mm
                )),
            ),
        ];
        if let Some(f) = &self.fourd {
            out.push((
                "frame",
                ui::dots(format!("{} / {}", f.frame + 1, f.series.frames), 16.0)
                    .text_color(c(TEXT))
                    .into_any_element(),
            ));
        }
        if self.unsaved() {
            let n = v.seg.undo_depth().abs_diff(self.saved_at.0).max(1);
            out.push((
                "unsaved",
                ui::dots(format!("{n}"), 16.0)
                    .text_color(c(ui::SIGNAL))
                    .into_any_element(),
            ));
        }
        let mine = v.notes_for_me();
        if self.session.is_some() || (mine > 0 && self.collab_on()) {
            let people = self.session.as_ref().map_or(0, |_| v.peers.len() + 1);
            out.push((
                "collab",
                ui::mono(format!("{people} online · {mine} for me"), 11.0)
                    .text_color(c(TEXT_2))
                    .into_any_element(),
            ));
        }
        out
    }

    /// How far the window is from fitting: a row of dots each for width
    /// and height, lit up to the current size.
    fn size_meter(&self, width: f32, height: f32, column: f32, clock: f64, wait: f32) -> Div {
        let (need_w, need_h) = WORKSPACE_MIN;
        let n = ((column - 110.0) / 7.0).clamp(8.0, 40.0) as usize;
        let row = |key: &'static str, have: f32, need: f64| {
            let lit = ((have as f64 / need).min(1.0) * n as f64).round() as usize;
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(ui::mono(key, 9.0).w(px(10.0)).text_color(c(TEXT_4)))
                .child(ui::field(meter_row(n, lit, clock, wait)).dot(4.0).gap(3.0))
                .child(ui::mono(format!("{:.0} / {need:.0}", have), 9.0).text_color(c(TEXT_3)))
        };
        let short_w = (need_w - width as f64).max(0.0);
        let short_h = (need_h - height as f64).max(0.0);
        let en = vb_app::i18n::english();
        let more = match (short_w > 0.0, short_h > 0.0) {
            (true, true) => Some((
                format!("再加宽 {short_w:.0} px、加高 {short_h:.0} px 即可回到工作区"),
                format!("{short_w:.0} px wider and {short_h:.0} px taller to get back"),
            )),
            (true, false) => Some((
                format!("再加宽 {short_w:.0} px 即可回到工作区"),
                format!("{short_w:.0} px wider to get back to the workspace"),
            )),
            (false, true) => Some((
                format!("再加高 {short_h:.0} px 即可回到工作区"),
                format!("{short_h:.0} px taller to get back to the workspace"),
            )),
            (false, false) => None,
        };
        let hint = if let Some((zh, english)) = more {
            if en { english } else { zh }
        } else if !self.compact.active {
            // Unfolding: the window is big enough already.
            self.tr("尺寸够了，回到工作区", "Big enough: back to the workspace")
                .to_string()
        } else {
            self.tr(
                "视图还太小：再放大一点即可回到工作区",
                "The views are still too small: a little larger",
            )
            .to_string()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(row("w", width, need_w))
            .child(row("h", height, need_h))
            .child(
                div()
                    .mt(px(2.0))
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3))
                    .child(ui::prose(hint)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_motion_starts_after_a_pause_and_gives_way_at_once() {
        use super::super::clock::Instant;
        use std::time::Duration;
        let mut c = Compact::default();
        let long_ago = Instant::now() - Duration::from_secs(5);
        // First sight of the size counts as a change: nothing yet.
        assert_eq!(c.waiting((600, 500), long_ago, true), 0.0);
        c.size_at = Some(long_ago);
        std::thread::sleep(Duration::from_millis(120));
        let rising = c.waiting((600, 500), long_ago, true);
        assert!(rising > 0.1 && rising < 1.0, "{rising}");
        c.wait = 1.0;
        // Input: gone within 0.15 s.
        c.waiting((600, 500), Instant::now(), true);
        std::thread::sleep(Duration::from_millis(160));
        assert_eq!(c.waiting((600, 500), Instant::now(), true), 0.0);
        // Resizing interrupts too; motion off never starts it.
        c.wait = 1.0;
        c.waiting((640, 500), long_ago, true);
        std::thread::sleep(Duration::from_millis(160));
        assert_eq!(c.waiting((640, 500), long_ago, true), 0.0);
        let mut off = Compact {
            size_at: Some(long_ago),
            ..Default::default()
        };
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(off.waiting((0, 0), long_ago, false), 0.0);
    }

    #[test]
    fn the_smallest_window_still_holds_the_compact_screen() {
        let (w, h) = MIN_WINDOW;
        let g = Geometry::new(w, h, 5);
        assert!(g.mark_x >= 16.0 && g.mark_x + g.column <= w - 16.0);
        assert!(g.mark_w <= g.column);
        assert!(g.fit_rows >= 2, "two rows of readouts: {}", g.fit_rows);
        assert!(g.top >= 16.0 && g.meter_top + 56.0 <= h - 16.0);
        assert_eq!(g.per_row, 2);
    }

    #[test]
    fn the_meter_light_runs_on_the_dots_still_to_go() {
        let row = meter_row(20, 8, 0.3, 1.0);
        assert!(row.ink[..8].iter().all(|&i| i == vb_app::dots::ON));
        let still = meter_row(20, 8, 0.3, 0.0);
        assert!(still.ink[8..].iter().all(|&i| i == Ink::Faint(0.16)));
        assert_ne!(row.ink, still.ink);
    }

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
        assert!(fits(&layout(880, 620, false, 0.0), 0.0));
        // A 756×882 logical-pixel macOS half tile at Retina scale.
        let tiled = Layout::with_options(1512, 1764, 2.0, false, 28.0, 100.0);
        assert!(fits(&tiled, 8.0));
        assert!(!fits(&layout(660, 660, true, 1100.0), 0.0));
        assert!(!fits(&layout(880, 620, true, 370.0), 0.0));
        assert!(fits(&layout(1024, 700, true, 110.0), 0.0));
        assert!(!fits(&layout(1000, 510, false, 0.0), 0.0));
        let mut compact = Compact::default();
        assert!(compact.update(&layout(710, 600, false, 0.0), false));
        assert!(!compact.update(&layout(723, 600, false, 0.0), false));
        assert!(compact.active);
        assert!(compact.update(&layout(756, 882, false, 0.0), false));
        assert!(!compact.active);
    }
}
