//! The window by hand (board WindowLevel): LAYERS' under row opens a
//! WINDOW strip (02) — the image's histogram in dots, the window lit, a
//! white dot at each end; a press near an end takes that end, between
//! them the whole window (the level); `auto` goes back. It sets the pane
//! pressed last: the image or the paired one (W3). A pane whose window
//! was set says W/L in its corner (03), a click there goes back to auto.
//! Each file's window is kept in the folder (04 A); a 4D run keeps one
//! for its frames and one for its mean (05 A).

use super::*;
use std::rc::Rc;
use vb_app::window as win;

/// Bins (dot columns) across the strip, and dots up each.
const BINS: usize = 48;
const LEVELS: u32 = 6;
/// The strip's height: six dots of 3 px, 1 px apart, and room for the ends.
const STRIP_H: f32 = 28.0;

/// `x` short: whole numbers from 100, else two decimals.
fn num(x: f32) -> String {
    if x.abs() >= 100.0 {
        format!("{x:.0}")
    } else {
        format!("{x:.2}")
    }
}

/// A window's ends for the WINDOW row (LayersTidy 03 A): whole numbers
/// grouped by thousands with a space, decimals only when the window is
/// narrower than 10.
fn ends(w: (f32, f32)) -> String {
    let one = |x: f32| {
        if (w.1 - w.0).abs() < 10.0 {
            return format!("{x:.2}");
        }
        let n = x.round() as i64;
        let digits = n.unsigned_abs().to_string();
        let mut out = String::new();
        for (i, ch) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(' ');
            }
            out.push(ch);
        }
        if n < 0 { format!("-{out}") } else { out }
    };
    format!("{} – {}", one(w.0), one(w.1))
}

/// W/L words for a window: width and centre.
pub(crate) fn wl(w: (f32, f32)) -> String {
    format!("W {} · L {}", num(w.1 - w.0), num((w.0 + w.1) / 2.0))
}

impl VoxelBase {
    /// Which window the strip sets: the paired pane's when it was pressed
    /// last (W3).
    pub(crate) fn window_target(&self) -> bool {
        self.viewer.pair.is_some()
            && self.viewer.pair_focus
            && self.arrangement == vb_app::Arrangement::Pair
    }

    /// The histogram behind the strip, for the image it sets now; made
    /// again when that image changes (each frame, before drawing).
    pub(crate) fn refresh_window_hist(&mut self) {
        if !self.window_open {
            return;
        }
        let pair = self.window_target();
        let key = match (&self.viewer.pair, pair) {
            (Some((_, v)), true) => Arc::as_ptr(v) as *const () as usize,
            _ => Arc::as_ptr(&self.viewer.image) as *const () as usize,
        };
        if self.win_hist.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let values = match (&self.viewer.pair, pair) {
            (Some((_, v)), true) => win::sample(&**v),
            _ => win::sample(&*self.viewer.image),
        };
        let auto = if pair { self.viewer.pair_window_auto } else { self.viewer.window_auto };
        self.win_hist = Some((key, win::histogram(values, BINS, auto)));
    }

    /// Set a window by hand, or (None) go back to auto; a 4D run keeps it
    /// for what it shows.
    pub(crate) fn put_window(&mut self, pair: bool, w: Option<(f32, f32)>) {
        match w {
            Some(w) => self.viewer.set_window_of(pair, w),
            None => self.viewer.auto_window_of(pair),
        }
        if !pair {
            self.fourd_keep_window();
        }
        self.dirty = true;
    }

    /// A press (`from` None) or a drag at bin `k` on the strip.
    fn window_pick(&mut self, k: usize, twice: bool, press: bool) {
        let pair = self.window_target();
        let Some((_, h)) = self.win_hist.clone() else { return };
        if twice {
            self.put_window(pair, None);
            return;
        }
        let (now, _) = self.viewer.window_of(pair);
        if press || self.win_grab.is_none() {
            self.win_grab = Some((win::grab(&h, now, k), k, now));
        }
        let Some((g, from, start)) = self.win_grab else { return };
        self.put_window(pair, Some(win::drag(&h, g, start, from, k)));
    }

    /// The WINDOW row under the under row (02), when it is open.
    pub(crate) fn window_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.window_open || self.viewer.mesh_only {
            return None;
        }
        let (_, h) = self.win_hist.as_ref()?;
        let pair = self.window_target();
        let (w, set) = self.viewer.window_of(pair);
        let (a, b) = (h.bin(w.0), h.bin(w.1));
        let heights = h.heights(LEVELS);
        let mut cols = div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(2.0))
            .h(px(STRIP_H - 4.0))
            .flex()
            .items_end()
            .gap(px(1.0));
        for (k, &n) in heights.iter().enumerate() {
            let lit = k >= a && k <= b;
            let mut col = div().flex_1().flex().flex_col().justify_end().items_center().gap(px(1.0));
            for _ in 0..n {
                col = col.child(div().size(px(3.0)).rounded_full().bg(ca(TEXT, if lit { 0.75 } else { 0.2 })));
            }
            cols = cols.child(col);
        }
        // The window's place, faintly; its ends white bars through the
        // dots, the height of the strip.
        let place = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(gpui::relative(a as f32 / BINS as f32))
            .w(gpui::relative((b + 1 - a) as f32 / BINS as f32))
            .rounded(px(2.0))
            .bg(line(0.04));
        let end = |k: usize| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(gpui::relative((k as f32 + 0.5) / BINS as f32))
                .ml(px(-1.0))
                .w(px(2.0))
                .rounded(px(1.0))
                .bg(c(TEXT))
        };
        let bounds = Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
        let measure = bounds.clone();
        let strip = ui::probe_button(div(), "window-strip")
            .id("window-strip")
            .relative()
            .w_full()
            .h(px(STRIP_H))
            .cursor_pointer()
            .child(place)
            .child(cols)
            .child(end(a))
            .child(end(b))
            .child(canvas(|_, _, _| (), move |bb, _, _, _| measure.set(bb)).absolute().inset_0())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let b = bounds.get();
                    let k = view3d_ui::scrub_index(e.position.x, b, BINS);
                    let twice = e.click_count >= 2;
                    this.window_pick(k, twice, true);
                    let pick: view3d_ui::Pick = Rc::new(|this: &mut VoxelBase, k, _| this.window_pick(k, false, false));
                    this.scrub_drag = (!twice).then(|| view3d_ui::ScrubDrag {
                        id: "window-strip".into(),
                        n: BINS,
                        bounds: b,
                        last: k,
                        pick,
                    });
                    this.changed(cx);
                }),
            );
        let who = (self.viewer.pair.is_some() && self.arrangement == vb_app::Arrangement::Pair)
            .then(|| if pair { self.tr("并排", "pair") } else { self.tr("主图", "image") });
        let auto = ui::hit("window-auto")
            .flex_none()
            .px(px(4.0))
            .when(set, |d| d.cursor_pointer().border_b_1().border_color(c(TEXT)))
            .child(ui::mono("auto", 9.0).text_color(c(if set { TEXT } else { TEXT_4 })))
            .when(set, |d| {
                d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let pair = this.window_target();
                    this.put_window(pair, None);
                    this.changed(cx);
                }))
            });
        // Two lines (LayersTidy 03 A): the words and numbers, then the
        // strip across the whole width; nothing over anything (R1).
        Some(
            div()
                .px(px(14.0))
                .py(px(4.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .h(px(18.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(ui::mono("window", 9.0).flex_none().text_color(c(TEXT_4)))
                        .children(who.map(|t| ui::mono(t, 9.0).flex_none().text_color(c(TEXT_2))))
                        .child(div().flex_1())
                        .child(ui::mono(ends(w), 10.0).flex_none().text_color(c(TEXT_2)))
                        .child(auto),
                )
                .child(strip),
        )
    }

    /// W/L in the corner of a pane whose window was set (03): the image's
    /// on its active plane's pane, the paired one on its own. A click goes
    /// back to auto.
    pub(crate) fn window_marks(&self, layout: &Layout, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = self.scale as f32;
        let lp = |v: u32| px(v as f32 / s);
        let mut out = Vec::new();
        let mut put = |id: &'static str, r: vb_app::Rect, w: (f32, f32), pair: bool, lift: f32| {
            out.push(
                ui::hit(id)
                    .absolute()
                    .right(lp(layout.width.saturating_sub(r.x + r.w)) + px(8.0))
                    .top(lp(r.y + r.h) - px(18.0 + lift))
                    .cursor_pointer()
                    .child(ui::mono(wl(w), 9.0).text_color(c(TEXT_2)))
                    .hover(|d| d.opacity(0.75))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.put_window(pair, None);
                        this.changed(cx);
                    }))
                    .into_any_element(),
            );
        };
        let (w, set) = self.viewer.window_of(false);
        if set
            && let Some((_, r)) = layout
                .panes
                .iter()
                .find(|(p, r)| *p == self.viewer.active_plane && *r != layout.pair && r.w > 0)
        {
            put("window-wl", *r, w, false, 0.0);
        }
        let (w, set) = self.viewer.window_of(true);
        if set && layout.pair.w > 0 && self.viewer.pair.is_some() {
            // Above the space line when there is one.
            put("window-wl-pair", layout.pair, w, true, 16.0);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::ends;

    #[test]
    fn the_ends_read_as_numbers() {
        assert_eq!(ends((0.0, 1135.0)), "0 – 1 135");
        assert_eq!(ends((-32768.0, 32767.0)), "-32 768 – 32 767");
        assert_eq!(ends((0.25, 1.5)), "0.25 – 1.50");
        assert_eq!(ends((120.0, 999.0)), "120 – 999");
    }
}
