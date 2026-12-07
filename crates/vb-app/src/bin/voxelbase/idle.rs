//! A folder open with no image yet (board Idle 01 A): the views wait on
//! the reserve's dots (the folder's title and counts are in FILES and the
//! column, so nothing is written over them); the file under the
//! pointer in FILES shows its card there, read from its header and
//! sidecar only.

use std::path::Path;

use super::*;

/// The card comes after the pointer has rested this long on a row (T1)…
const PEEK_AFTER: Duration = Duration::from_millis(250);
/// …and stays a beat after it leaves FILES, so moving between rows never
/// flickers back to the empty ground.
const PEEK_STAYS: Duration = Duration::from_millis(625);

fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.0} KB", (b / 1e3).max(1.0))
    }
}

/// The card's fade (user 2026-12-02: “hover 的信息要有可打断的出现消失
/// 动效”): it arrives on SETTLE (½ beat) and leaves on LEAVE (¼ beat);
/// turned round part-way, it goes on from where it is.
#[derive(Clone, Copy)]
pub(crate) struct Fade {
    from: f32,
    to: f32,
    since: clock::Instant,
}

impl Fade {
    fn curve(&self) -> vb_app::ease::Curve {
        if self.to > self.from {
            vb_app::ease::SETTLE
        } else {
            vb_app::ease::LEAVE
        }
    }

    fn progress(&self) -> f64 {
        (self.since.elapsed().as_secs_f64() / self.curve().secs()).min(1.0)
    }

    fn value(&self) -> f32 {
        let k = self.curve().at(self.progress()) as f32;
        self.from + (self.to - self.from) * k
    }

    fn done(&self) -> bool {
        self.progress() >= 1.0
    }
}

impl VoxelBase {
    /// Nothing to name: the empty stand-in behind the start screen, a
    /// folder with no image yet, an image still loading. Not meshes alone,
    /// not the phantom.
    pub(crate) fn no_image(&self) -> bool {
        self.image_path.is_none() && !self.phantom && !self.viewer.mesh_only
    }

    /// No image yet, the folder open and nothing loading.
    pub(crate) fn idle(&self) -> bool {
        self.start && self.nav.ws.is_some() && self.nav.opening.is_none()
    }

    /// How much of the card shows (0 none, 1 the card).
    fn peek_level(&self) -> f32 {
        match &self.nav.peek_fade {
            Some(f) => f.value(),
            None => f32::from(u8::from(self.nav.peek.is_some())),
        }
    }

    /// Fade the card towards `to` from wherever it is now.
    fn fade_peek(&mut self, to: f32, cx: &mut Context<Self>) {
        if !self.motion.transitions() {
            self.nav.peek_fade = None;
            if to == 0.0 {
                self.nav.peek = None;
            }
            cx.notify();
            return;
        }
        let from = self.peek_level();
        self.nav.peek_fade = Some(Fade {
            from,
            to,
            since: clock::Instant::now(),
        });
        self.tick_peek(cx);
    }

    /// Start the card moving: the frames that follow are asked for in
    /// `settle_peek`, at the display's own rate.
    fn tick_peek(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    /// Each frame while the card moves: settle it when it has stopped,
    /// else ask for the next frame (vsync, not a timer).
    pub(crate) fn settle_peek(&mut self, window: &mut Window) {
        let swapping = self
            .nav
            .peek_swap
            .is_some_and(|t| t.elapsed().as_secs_f64() < vb_app::ease::LEAVE.secs());
        if !swapping {
            self.nav.peek_swap = None;
        }
        let fading = match self.nav.peek_fade {
            Some(f) if !f.done() => true,
            Some(f) => {
                self.nav.peek_fade = None;
                if f.to == 0.0 {
                    self.nav.peek = None;
                }
                false
            }
            None => false,
        };
        if fading || swapping {
            window.request_animation_frame();
        }
    }

    /// A FILES row under the pointer (`over`) or left.
    pub(crate) fn peek_row(&mut self, path: &Path, over: bool, cx: &mut Context<Self>) {
        if !self.idle() {
            return;
        }
        if over {
            self.nav.peek_hover = Some(path.to_path_buf());
            if self.nav.peek.is_some() {
                // Showing (or fading out): the next one at once, from
                // wherever the fade is.
                self.show_peek(path, cx);
                return;
            }
            let want = path.to_path_buf();
            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                cx.background_executor().timer(PEEK_AFTER).await;
                let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                    if this.idle() && this.nav.peek_hover.as_ref() == Some(&want) {
                        this.show_peek(&want, cx);
                    }
                });
            })
            .detach();
        } else if self.nav.peek_hover.as_deref() == Some(path) {
            self.nav.peek_hover = None;
            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                cx.background_executor().timer(PEEK_STAYS).await;
                let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                    if this.nav.peek_hover.is_none() && this.nav.peek.is_some() {
                        this.fade_peek(0.0, cx);
                    }
                });
            })
            .detach();
        }
    }

    fn show_peek(&mut self, path: &Path, cx: &mut Context<Self>) {
        let same = self.nav.peek.as_ref().is_some_and(|(p, _)| p == path);
        if !same {
            let entry = self
                .nav
                .ws
                .iter()
                .chain(&self.nav.more)
                .find_map(|ws| ws.find(path).map(|i| ws.images[i].clone()));
            let Some(e) = entry else {
                return;
            };
            let had = self.nav.peek.is_some();
            self.nav.peek = Some((path.to_path_buf(), vb_app::peek::peek(&e)));
            // Another row's card: its words come in where the last one's
            // were (¼ beat), nothing moves.
            if had && self.motion.transitions() {
                self.nav.peek_swap = Some(clock::Instant::now());
                self.tick_peek(cx);
            }
        }
        if self.nav.peek_fade.is_some_and(|f| f.to < 1.0) || self.peek_level() < 1.0 {
            self.fade_peek(1.0, cx);
        }
        cx.notify();
    }

    /// Where the views go while a folder is open with no image.
    pub(crate) fn idle_panel(&self, layout: &Layout, cx: &mut Context<Self>) -> Div {
        let s = self.scale as f32;
        let panes = layout.frames.iter().filter(|f| f.w > 0 && f.h > 0);
        let x0 = panes.clone().map(|f| f.x).min().unwrap_or(0);
        let y0 = panes.clone().map(|f| f.y).min().unwrap_or(0);
        let y1 = panes.clone().map(|f| f.y + f.h).max().unwrap_or(0);
        // With the idle column (board ColumnIdle) the card keeps to the
        // views' room; without it, it runs on over the column's.
        let x1 = if self.idle_column() {
            panes.map(|f| f.x + f.w).max().unwrap_or(0)
        } else {
            layout.inspector.x + layout.inspector.w
        };
        // The card fades in and out, either way interruptible.
        let level = self.peek_level();
        let swap = self.nav.peek_swap.map_or(1.0, |t| {
            vb_app::ease::SETTLE
                .at((t.elapsed().as_secs_f64() / vb_app::ease::LEAVE.secs()).min(1.0)) as f32
        });
        let top = div()
            .absolute()
            .inset_0()
            .children(
                self.nav
                    .peek
                    .as_ref()
                    .filter(|_| level > 0.0)
                    .map(|(_, p)| self.peek_card(p).opacity(level * swap)),
            );
        ui::probe(div(), ui::Probe::Panel, "idle")
            .absolute()
            .left(px(x0 as f32 / s))
            .top(px(y0 as f32 / s))
            .w(px(x1.saturating_sub(x0) as f32 / s))
            .h(px(y1.saturating_sub(y0) as f32 / s))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(0.10))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(div().relative().flex_1().min_h_0().child(top))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.reserve_field("idle-reserve", cx)),
            )
    }

    /// The file's card (01 A): name, where and how big, then its header
    /// and sidecar in one key column.
    fn peek_card(&self, p: &vb_app::peek::Peek) -> Div {
        let key = |k: &'static str| {
            div()
                .flex_none()
                .w(px(64.0))
                .child(ui::mono(k, 9.0).text_color(c(TEXT_4)))
        };
        let mut where_ = vec![p.rel.clone(), size_text(p.bytes)];
        if let Some(t) = p.modified {
            where_.push(format!("{} ago", ago_short(t, vb_app::now_secs())));
        }
        let state = match p.state {
            2 => "edited",
            1 => "labelled, not edited",
            _ => "to do",
        };
        let state_dot = match p.state {
            2 => vb_app::dots::ON,
            1 => vb_app::dots::DIM,
            _ => vb_app::dots::OFF,
        };
        div()
            .absolute()
            .inset_0()
            .px(px(28.0))
            .pt(px(26.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .child(ui::long_name("idle-peek-name", p.name.clone(), p.name.clone(), 18.0, c(INK))),
            )
            .child(
                div()
                    .mb(px(6.0))
                    .flex()
                    .child(ui::faded(
                        "idle-peek-where",
                        ui::mono(where_.join(" · "), 10.0).text_color(c(TEXT_4)),
                        ui::need_mono(where_.join(" · "), 10.0),
                        where_.join(" · "),
                        c(INK),
                    )),
            )
            .children(p.big.iter().map(|(k, v)| {
                div()
                    .flex()
                    .items_center()
                    .min_h(px(20.0))
                    .child(key(k))
                    .child(ui::dots(v.clone(), 15.0).text_color(c(TEXT)))
            }))
            .children(p.rows.iter().map(|(k, v)| {
                div()
                    .flex()
                    .items_center()
                    .min_h(px(18.0))
                    .child(key(k))
                    .child(ui::faded(
                        format!("idle-peek-{k}"),
                        ui::mono(v.clone(), 10.0).text_color(c(TEXT)),
                        ui::need_mono(v.clone(), 10.0),
                        v.clone(),
                        c(INK),
                    ))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_h(px(18.0))
                    .child(key("STATE"))
                    .child(ui::field(vb_app::dots::DotField::cells([state_dot], 1)).dot(5.0))
                    .child(ui::mono(state, 10.0).ml(px(8.0)).text_color(c(TEXT))),
            )
            .child(
                ui::mono(
                    self.tr("↵ 打开 · ⌘↵ 放上屏幕", "↵ open · ⌘↵ on screen"),
                    10.0,
                )
                .mt(px(8.0))
                .text_color(c(TEXT_4)),
            )
    }
}
