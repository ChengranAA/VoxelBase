//! Design tokens and building blocks of the UI, after Nothing's design
//! language (see `docs/design/nothing-study.md` and `tokens.json`):
//!
//! - monochrome chrome on an ink ground with a faint dot grid; colour is
//!   reserved for data (labels, QC scales);
//! - yellow is the single primary action (Save); red marks live states and
//!   "asked for you", always as a dot, never as text;
//! - Geist for text, Geist Mono for labels, Doto (dot matrix) for numbers;
//! - frosted panels: rgba(28,28,28,0.62) over a 24 px blur of what lies
//!   behind. GPUI has no custom shaders or backdrop filters, so the blur is
//!   ours: fixed panels sit on the plain ink ground, whose blur is uniform
//!   ink, so the composite is exact as a flat colour ([`FROSTED`]); layers
//!   that float over images (the quick ring) get a real blurred backdrop
//!   computed from the pane pixels (see `backdrop.rs`).

use std::borrow::Cow;

use gpui::prelude::FluentBuilder;
use vb_app::dots::{DotField, Ink};

use gpui::{
    AnyElement, AssetSource, Div, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Rgba, SharedString, Stateful, StatefulInteractiveElement, Styled, canvas, div,
    point, px, rgba, size,
};

// --- Probes (UI lint) -------------------------------------------------------
//
// With `VOXELBASE_PROBE=<file>` set, every text label, button and marked
// region records where it was painted and the visible (clipped) area
// around it; after each frame that changed, the list is written to the
// file. `tests/ui_lint.rs` drives the real window and checks it: text
// fully visible, room inside buttons, controls that do not move, nothing
// over the images, every button reachable. Off by default and free when
// off.

/// What a probe marks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Probe {
    /// A text label: must be fully visible (unless its clip is a `Clip`).
    Text,
    /// Something clickable: must have room around its text and be hit by a
    /// click at its centre.
    Button,
    /// A container that may clip its text on purpose (paths, long names).
    Clip,
    /// A vertical scroll area: text may leave it at the top or bottom
    /// (scrolled out of view), never at the sides.
    Scroll,
    /// Something floating: must not cover an `Image`.
    Overlay,
    /// An image area (views, 3D).
    Image,
    /// A tooltip: floats over anything by design.
    Tip,
    /// A panel (frosted card, view frame): text inside it must stay
    /// inside it.
    Panel,
    /// An area that may paint on the ground without a panel (status line,
    /// reserve dots): exempt from the gutter check.
    Region,
    /// A card or menu floating over the workspace (palette, workspace
    /// menu, save prompt): a panel nothing painted later may cover.
    Float,
}

struct Probed {
    kind: Probe,
    id: String,
    bounds: gpui::Bounds<gpui::Pixels>,
    mask: gpui::Bounds<gpui::Pixels>,
}

struct ProbeLog {
    path: std::path::PathBuf,
    frame: Vec<Probed>,
    /// Animated values of this frame (motion.md §2.3): `anim\tid\tk=v…`.
    anims: Vec<String>,
    /// The last manual clock step this frame shows.
    step: u64,
    clicks: std::collections::BTreeMap<String, u32>,
    last: String,
}

fn probe_log() -> Option<&'static std::sync::Mutex<ProbeLog>> {
    static LOG: std::sync::OnceLock<Option<std::sync::Mutex<ProbeLog>>> =
        std::sync::OnceLock::new();
    LOG.get_or_init(|| {
        std::env::var_os("VOXELBASE_PROBE").map(|p| {
            std::sync::Mutex::new(ProbeLog {
                path: p.into(),
                frame: Vec::new(),
                anims: Vec::new(),
                step: 0,
                clicks: Default::default(),
                last: String::new(),
            })
        })
    })
    .as_ref()
}

/// For the UI lint: `VOXELBASE_PROBE_PROGRESS=0.62` shows every
/// progress display (layers, meshing, thickness) as busy at that value, so
/// the busy states' layout can be checked; they are too brief otherwise.
pub fn forced_progress() -> Option<f32> {
    static P: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *P.get_or_init(|| {
        std::env::var("VOXELBASE_PROBE_PROGRESS")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .map(|p| p.clamp(0.0, 1.0))
    })
}

/// Record animated values of one element for this frame (trace tests,
/// motion.md §2.3).
pub fn probe_anim(id: &str, values: &[(&str, f32)]) {
    let Some(log) = probe_log() else { return };
    let mut line = format!("anim\t{id}");
    for (k, v) in values {
        line.push_str(&format!("\t{k}={v:.4}"));
    }
    log.lock().unwrap().anims.push(line);
}

/// The frame being drawn shows manual clock step `n`.
pub fn probe_step(n: u64) {
    if let Some(log) = probe_log() {
        log.lock().unwrap().step = n;
    }
}

/// Whether probes are recording.
pub fn probing() -> bool {
    probe_log().is_some()
}

/// Mark `el` (its own box) as `kind` named `id`.
pub fn probe<E: ParentElement>(el: E, kind: Probe, id: impl Into<String>) -> E {
    if !probing() {
        return el;
    }
    let id = id.into();
    el.child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                if let Some(log) = probe_log() {
                    let mask = window.content_mask().bounds;
                    let p = Probed {
                        kind,
                        id: id.clone(),
                        bounds,
                        mask,
                    };
                    let mut log = log.lock().unwrap();
                    // A tooltip paints after the root, so after this
                    // frame's flush, and a still window draws no next
                    // frame: its line goes into the written frame now.
                    if matches!(kind, Probe::Tip) {
                        let line = probe_line(&p);
                        if !log.last.contains(&line) {
                            let out = format!("{}{line}", log.last);
                            let tmp = log.path.with_extension("tmp");
                            if std::fs::write(&tmp, &out).is_ok() {
                                let _ = std::fs::rename(&tmp, &log.path);
                            }
                            log.last = out;
                        }
                    }
                    log.frame.push(p);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
}

/// A text label's probe as two pieces: put `start` first among the
/// label's children (it learns the label's box) and `end` last, in the
/// flow right after the final character (it learns where the text really
/// ends). The probe spans from the box's left edge to the end of the text,
/// so text overflowing a squeezed box is caught.
pub fn text_probe(label: String, gap: f32) -> Option<(AnyElement, AnyElement)> {
    if !probing() {
        return None;
    }
    let cell = std::rc::Rc::new(std::cell::Cell::new(None::<gpui::Bounds<gpui::Pixels>>));
    let c2 = cell.clone();
    let start = canvas(|_, _, _| (), move |bounds, _, _, _| cell.set(Some(bounds)))
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element();
    let end = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let (Some(b), Some(log)) = (c2.get(), probe_log()) else {
                return;
            };
            let right = bounds.origin.x.max(b.origin.x);
            log.lock().unwrap().frame.push(Probed {
                kind: Probe::Text,
                id: label.clone(),
                bounds: gpui::Bounds::new(b.origin, gpui::size(right - b.origin.x, b.size.height)),
                mask: window.content_mask().bounds,
            });
        },
    )
    .flex_none()
    .w(px(0.0))
    .h(px(1.0))
    .ml(px(-gap))
    .into_any_element();
    Some((start, end))
}

/// Mark a button: its box, and a click counter (to check it can be hit).
pub fn probe_button<E: ParentElement + InteractiveElement>(el: E, id: impl Into<String>) -> E {
    if !probing() {
        return el;
    }
    let id: String = id.into();
    let name = id.clone();
    probe(el, Probe::Button, id).on_mouse_down(gpui::MouseButton::Left, move |_, window, _| {
        if let Some(log) = probe_log() {
            *log.lock().unwrap().clicks.entry(name.clone()).or_default() += 1;
        }
        // A click that changes nothing still gets a frame, so the count
        // reaches the file.
        window.refresh();
    })
}

/// A clickable element, probed as a button (its box, room and clicks are
/// checked by the UI lint).
pub fn hit(id: impl Into<ElementId>) -> Stateful<Div> {
    let id: ElementId = id.into();
    let name = id.to_string();
    probe_button(div(), name).id(id)
}

/// One probe as a line of the dump.
fn probe_line(p: &Probed) -> String {
    let f = |p: gpui::Pixels| f32::from(p);
    let (b, m) = (p.bounds, p.mask);
    format!(
        "{:?}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        p.kind,
        p.id.replace(['\t', '\n'], " "),
        f(b.origin.x),
        f(b.origin.y),
        f(b.size.width),
        f(b.size.height),
        f(m.origin.x),
        f(m.origin.y),
        f(m.size.width),
        f(m.size.height)
    )
}

/// Paint last in the root: writes the frame's probes when they changed.
pub fn probe_flush() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |_, _, window, _| {
            let Some(log) = probe_log() else { return };
            let mut log = log.lock().unwrap();
            let size = window.viewport_size();
            let f = |p: gpui::Pixels| f32::from(p);
            let mut out = format!("window\t{}\t{}\n", f(size.width), f(size.height));
            for p in &log.frame {
                out.push_str(&probe_line(p));
            }
            for (id, n) in &log.clicks {
                out.push_str(&format!("click\t{id}\t{n}\n"));
            }
            for a in &log.anims {
                out.push_str(a);
                out.push('\n');
            }
            out.push_str(&format!(
                "clock\t{}\t{:.6}\n",
                log.step,
                super::clock::since_start().as_secs_f64()
            ));
            log.anims.clear();
            log.frame.clear();
            if out != log.last {
                let tmp = log.path.with_extension("tmp");
                if std::fs::write(&tmp, &out).is_ok() {
                    let _ = std::fs::rename(&tmp, &log.path);
                }
                log.last = out;
            }
        },
    )
    .absolute()
    .size_0()
}

// --- Colours --------------------------------------------------------------

/// Window ground.
pub const INK: u32 = 0x040404;
/// Inset wells, inputs, viewport title strips.
pub const SURFACE: u32 = 0x0A0A0A;
/// Panels.
pub const PANEL: u32 = 0x181818;
/// The frosted material over the ink ground (blurred ink = ink):
/// 0.62 * 28 + 0.38 * 4.
pub const FROSTED: u32 = 0x131313;
/// Primary text, selected controls.
pub const TEXT: u32 = 0xF4F4F4;
pub const TEXT_2: u32 = 0xB1B3B3;
pub const TEXT_3: u32 = 0x9B9D9D;
/// Captions and group labels (≥ 4.5:1 on PANEL).
pub const TEXT_4: u32 = 0x858787;
/// The single primary action.
pub const SIGNAL: u32 = 0xFFC700;
/// Live / asked-for-you dots.
pub const LIVE: u32 = 0xC8102E;
pub const SANS: &str = "Geist";
pub const MONO: &str = "Geist Mono";
pub const DOT: &str = "Doto";

/// Fonts embedded in the binary (SIL OFL 1.1, see `assets/fonts`).
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../../../assets/fonts/Geist-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/Geist-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/Geist-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!(
            "../../../assets/fonts/GeistMono-Regular.ttf"
        )),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/GeistMono-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/Doto-Bold.ttf")),
    ]
}

/// Tint of the quick ring's frosted band (over a 24 px blur).
pub const RING_TINT: [f32; 4] = [24.0, 24.0, 24.0, 0.70];

pub fn rgb8(hex: u32) -> [u8; 3] {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
}

pub fn c(hex: u32) -> Rgba {
    rgba((hex << 8) | 0xFF)
}

/// `hex` with alpha `a` (0..1).
pub fn ca(hex: u32, a: f32) -> Rgba {
    rgba((hex << 8) | ((a.clamp(0.0, 1.0) * 255.0).round() as u32))
}

/// A hairline: white at `a`.
pub fn line(a: f32) -> Rgba {
    ca(0xFFFFFF, a)
}

// --- Type -------------------------------------------------------------------

/// Uppercase Geist Mono with 0.08 em tracking: labels, buttons, captions
/// of numbers.
/// The command key held, as the interface writes ⌘: Command on macOS;
/// Ctrl (or the Super / Win key) elsewhere, the same key the keyboard
/// shortcuts take there (§7.58 12).
pub fn cmd_held(m: &gpui::Modifiers) -> bool {
    m.platform || (!cfg!(target_os = "macos") && m.control)
}

pub fn mono(text: impl Into<SharedString>, size_px: f32) -> Div {
    tracked(text.into().to_uppercase(), MONO, size_px, 0.08)
}

/// [`mono`] with each character at its own opacity (`alpha(index)`): a
/// label settling letter by letter.
pub fn mono_settling(
    text: impl Into<SharedString>,
    size_px: f32,
    alpha: impl Fn(usize) -> f32,
) -> Div {
    let text = text.into().to_uppercase();
    let gap = size_px * 0.08;
    let (start, end) = text_probe(text.clone(), gap).unzip();
    div()
        .flex()
        .flex_none()
        .items_center()
        .font_family(MONO)
        .text_size(px(size_px))
        .gap(px(gap))
        .children(start)
        .children(text.chars().enumerate().map(|(i, ch)| {
            if ch == ' ' {
                div().flex_none().w(px(size_px * 0.6 - gap))
            } else {
                div().flex_none().opacity(alpha(i)).child(ch.to_string())
            }
        }))
        .children(end)
}

/// Colour `a` turned `t` of the way to `b` (0 → `a`, 1 → `b`).
pub fn mix(a: u32, b: u32, t: f32) -> gpui::Rgba {
    let t = t.clamp(0.0, 1.0);
    let ch = |v: u32, s: u32| ((v >> s) & 0xFF) as f32;
    let m = |s: u32| (ch(a, s) + (ch(b, s) - ch(a, s)) * t).round() as u32;
    c((m(16) << 16) | (m(8) << 8) | m(0))
}

/// A paragraph that wraps like set type in both languages: Chinese
/// punctuation never starts a line, an opening bracket never ends one,
/// and non-breaking spaces hold a group together (`vb_app::i18n::chunks`).
/// GPUI's own wrapping may break before any Chinese character, "，"
/// included, so body text goes through here.
pub fn prose(text: impl AsRef<str>) -> Div {
    div().flex().flex_wrap().children(
        vb_app::i18n::chunks(text.as_ref())
            .into_iter()
            .map(|piece| div().flex_none().child(piece)),
    )
}

/// Text with letter spacing. GPUI has no letter-spacing, so each glyph is
/// its own box with a gap; fine for the short labels this is used for.
/// Width of [`tracked`] text as it is laid out: each letter's advance in
/// `family`, the tracking between letters, spaces as `tracked` draws them.
pub fn tracked_width(cx: &gpui::App, text: &str, family: &'static str, size_px: f32, em: f32) -> f32 {
    let ts = cx.text_system();
    let id = ts.resolve_font(&gpui::font(family));
    let gap = size_px * em;
    let n = text.chars().count();
    let letters: f32 = text
        .chars()
        .map(|ch| {
            if ch == ' ' {
                size_px * 0.6 - gap
            } else {
                ts.advance(id, px(size_px), ch)
                    .map_or(size_px * 0.6, |a| f32::from(a.width))
            }
        })
        .sum();
    letters + gap * n.saturating_sub(1) as f32
}

/// Width of [`mono`] text.
pub fn mono_width(cx: &gpui::App, text: &str, size_px: f32) -> f32 {
    tracked_width(cx, &text.to_uppercase(), MONO, size_px, 0.08)
}

/// Width of plain text in `family` (no tracking).
pub fn plain_width(cx: &gpui::App, text: &str, family: &'static str, size_px: f32) -> f32 {
    tracked_width(cx, text, family, size_px, 0.0)
}

pub fn tracked(text: impl AsRef<str>, family: &'static str, size_px: f32, em: f32) -> Div {
    let gap = size_px * em;
    let (start, end) = text_probe(text.as_ref().to_string(), gap).unzip();
    div()
        .flex()
        .flex_none()
        .items_center()
        .font_family(family)
        .text_size(px(size_px))
        .gap(px(gap))
        .children(start)
        .children(text.as_ref().chars().map(move |ch| {
            // Letters never shrink: a clipped label keeps its spacing.
            if ch == ' ' {
                div().flex_none().w(px(size_px * 0.6 - gap))
            } else {
                div().flex_none().child(ch.to_string())
            }
        }))
        .children(end)
}

/// A dot-matrix number (Doto): coordinates, intensities, sizes, counts.
///
/// Doto's own full stop is a small cross of dots that reads like "+", so
/// decimal points are set in Geist (a round dot on the baseline, in the
/// same colour).
pub fn dots(text: impl Into<SharedString>, size_px: f32) -> Div {
    let text: SharedString = text.into();
    dots_in(probe(div(), Probe::Text, text.to_string()), text, size_px)
}

/// Dot figures that glow (`glow` 0..1, motion card `readout.glow`): the
/// figures brighten to white over a soft halo of copies of their own dots,
/// one and two pixels round (GPUI draws no text shadow).
pub fn dots_glow(text: impl Into<SharedString>, size_px: f32, colour: u32, glow: f32) -> Div {
    let text: SharedString = text.into();
    let g = glow.clamp(0.0, 1.0);
    let mix = |a: u32, b: u32, t: f32| {
        let ch = |s: u32| {
            let (x, y) = (((a >> s) & 0xFF) as f32, ((b >> s) & 0xFF) as f32);
            ((x + (y - x) * t).round() as u32) << s
        };
        ch(16) | ch(8) | ch(0)
    };
    let main = dots(text.clone(), size_px).text_color(c(mix(colour, 0xFFFFFF, g)));
    if g <= 0.0 {
        return main;
    }
    let mut out = div().relative().flex_none();
    for (dx, dy, a) in [
        (-1.0, 0.0, 0.22),
        (1.0, 0.0, 0.22),
        (0.0, -1.0, 0.22),
        (0.0, 1.0, 0.22),
        (-2.0, -2.0, 0.08),
        (2.0, -2.0, 0.08),
        (-2.0, 2.0, 0.08),
        (2.0, 2.0, 0.08),
    ] {
        out = out.child(
            dots_in(div(), text.clone(), size_px)
                .absolute()
                .top(px(dy))
                .left(px(dx))
                .text_color(ca(0xFFFFFF, a * g)),
        );
    }
    out.child(main.relative())
}

fn dots_in(base: Div, text: SharedString, size_px: f32) -> Div {
    let base = base
        .font_family(DOT)
        .font_weight(FontWeight::BOLD)
        .text_size(px(size_px))
        .line_height(px(size_px * 1.1));
    if !text.contains('.') {
        return base.child(text);
    }
    let mut row = base.flex().flex_none();
    for (i, part) in text.split('.').enumerate() {
        if i > 0 {
            row = row.child(div().font_family(SANS).px(px(size_px * 0.06)).child("."));
        }
        if !part.is_empty() {
            row = row.child(div().child(part.to_string()));
        }
    }
    row
}

// --- Materials --------------------------------------------------------------

/// A frosted panel for the rail, inspector and other cards.
pub fn glass(radius: f32) -> Div {
    probe(div(), Probe::Panel, "panel")
        .relative()
        .bg(c(FROSTED))
        .border_1()
        .border_color(line(0.10))
        .rounded(px(radius))
}

/// An inspector section: its own frosted panel, 14 px padding.
pub fn card() -> Div {
    glass(8.0).pb(px(6.0))
}

/// An inset well: readouts, tracks, inputs.
pub fn well(radius: f32) -> Div {
    div()
        .bg(c(SURFACE))
        .border_1()
        .border_color(line(0.08))
        .rounded(px(radius.min(6.0)))
}

/// A secondary control: hairline outline, no fill; hover lifts the fill.
pub fn raised(id: impl Into<ElementId>, _radius: f32) -> Stateful<Div> {
    let id: ElementId = id.into();
    let name = id.to_string();
    probe_button(div(), name)
        .id(id)
        .relative()
        .border_1()
        .border_color(line(0.14))
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(line(0.06)).border_color(line(0.24)))
        .active(|s| s.bg(line(0.12)))
}

/// The yellow primary button (only Save uses it).
pub fn primary(id: impl Into<ElementId>) -> Stateful<Div> {
    let id: ElementId = id.into();
    let name = id.to_string();
    probe_button(div(), name)
        .id(id)
        .relative()
        .h(px(34.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .gap(px(10.0))
        .rounded(px(4.0))
        .bg(c(SIGNAL))
        .text_color(c(INK))
        .font_family(MONO)
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(12.0))
        .cursor_pointer()
        .hover(|s| s.bg(c(0xFFD233)))
        .active(|s| s.bg(c(0xE6B300)))
}

/// A switch: outlined track; on = paper track with an ink knob.
pub fn switch(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .w(px(36.0))
        .h(px(20.0))
        .flex_none()
        .rounded(px(10.0))
        .border_1()
        .border_color(if on { c(TEXT) } else { line(0.24) })
        .bg(if on { c(TEXT) } else { c(SURFACE) })
        .cursor_pointer()
        .child(
            div()
                .absolute()
                .top(px(3.0))
                .left(px(if on { 19.0 } else { 3.0 }))
                .size(px(12.0))
                .rounded(px(6.0))
                .bg(if on { c(INK) } else { c(TEXT_3) }),
        )
}

/// One segment of a segmented control (selected = paper, ink text).
pub fn segment(id: impl Into<ElementId>, label: &str, on: bool) -> Stateful<Div> {
    let id: ElementId = id.into();
    let name = id.to_string();
    let base = probe_button(div(), name)
        .id(id)
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .font_family(MONO)
        .text_size(px(11.0))
        .cursor_pointer()
        .child(label.to_string());
    if on {
        base.bg(c(TEXT))
            .text_color(c(INK))
            .font_weight(FontWeight::MEDIUM)
    } else {
        base.text_color(c(TEXT_3))
            .hover(|s| s.text_color(c(TEXT)).bg(line(0.06)))
    }
}

/// Outlined track holding segments.
pub fn segmented() -> Div {
    div()
        .flex()
        .gap(px(3.0))
        .p(px(3.0))
        .h(px(34.0))
        .border_1()
        .border_color(line(0.12))
        .rounded(px(6.0))
}

/// A rail tool: an icon only (name and key live in its tooltip). At rest
/// it has no frame; hover draws a faint one; the current tool is paper.
/// `side` px square: 36, or 32 when the rail is short (the quick ring and
/// the menu button keep their room).
pub fn tool_sized(id: impl Into<ElementId>, icon_name: &'static str, on: bool, side: f32) -> Stateful<Div> {
    let id: ElementId = id.into();
    let name = id.to_string();
    let b = probe_button(div(), name)
        .id(id)
        .size(px(side))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .child(icon(icon_name, 15.0, if on { c(INK) } else { c(TEXT) }));
    if on {
        b.bg(c(TEXT))
    } else {
        b.hover(|s| s.bg(line(0.08)))
    }
}

/// Section title in mono, with optional right-hand content.
pub fn section_head(title: impl Into<SharedString>, right: Option<AnyElement>) -> Div {
    div()
        .h(px(42.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_color(c(TEXT_3))
        .child(mono(title.into(), 11.0))
        .child(div().flex_1())
        .children(right)
}

/// Small caption text.
pub fn caption(text: impl Into<SharedString>) -> Div {
    mono(text, 10.0).text_color(c(TEXT_4))
}

pub fn swatch(colour: u32, round: bool) -> Div {
    div()
        .size(px(10.0))
        .rounded(px(if round { 5.0 } else { 2.0 }))
        .bg(c(colour))
        .flex_none()
}

/// A status dot.
pub fn dot(colour: Rgba, d: f32) -> Div {
    div()
        .size(px(d))
        .rounded(px(d / 2.0))
        .bg(colour)
        .flex_none()
}

/// Determinate progress: `n` dots lit up to `frac`.
pub fn dot_bar(frac: f32, n: usize, d: f32) -> Dots {
    field(DotField::bar(n, frac)).dot(d).gap(d * 0.66)
}

/// Indeterminate activity on the shared dot clock, or a steady row.
pub fn waiting_dots(n: usize, diameter: f32, gap: f32, animated: bool) -> Dots {
    let marks = if animated {
        DotField::wave(n, super::motion::breath_phase(clock()))
    } else {
        DotField::row(std::iter::repeat_n(Ink::Paper(0.45), n))
    };
    let dots = field(marks).dot(diameter).gap(gap);
    if animated { dots.animate() } else { dots }
}

// --- Dot fields -------------------------------------------------------------
//
// Every dot matrix in the shell is a `vb_app::dots::DotField` drawn by this
// one painter, so pitch, size and colours stay consistent.

/// Seconds since the shell started: the one clock all dot motion runs on.
pub fn clock() -> f64 {
    static T0: std::sync::OnceLock<super::clock::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(super::clock::Instant::now)
        .elapsed()
        .as_secs_f64()
}

/// The colour of a dot.
pub fn ink(i: Ink) -> Rgba {
    match i {
        Ink::Clear => ca(0, 0.0),
        Ink::Paper(a) => ca(TEXT, a),
        Ink::Faint(a) => line(a),
        Ink::Live => c(LIVE),
        Ink::Data(rgb) => c(rgb),
        Ink::Tint(rgb, a) => ca(rgb, a),
    }
}

/// Dots laid along a circular arc instead of a grid (the quick-ring dial):
/// dot `k` of `n` sits at angle `start + sweep · k / (n − 1)` (degrees,
/// clockwise from +x), radius `r` around (`cx`, `cy`) in the element.
#[derive(Clone, Copy)]
pub struct Arc {
    pub cx: f32,
    pub cy: f32,
    pub r: f32,
    pub start_deg: f32,
    pub sweep_deg: f32,
}

/// One dot of any shape, centred at `at` (relative to `origin`), `d` across.
pub(super) fn paint_dot(
    window: &mut gpui::Window,
    origin: gpui::Point<gpui::Pixels>,
    at: (f32, f32),
    d: f32,
    form: vb_app::dots::Form,
    colour: Rgba,
) {
    let spread = form.spread.min(5.0);
    if !spread.is_finite() || spread <= 0.05 {
        paint_sharp_dot(window, origin, at, d, form, colour);
        return;
    }
    // On screen a soft dot costs few quads (a big window holds thousands
    // of dots: tens of copies each overflowed the GPU's instance buffer).
    // A round one: a core and two fainter concentric halos. Other shapes:
    // a 3×3 spread of copies. (`dot_samples` keeps the fine version for
    // offline snapshots.)
    if form.shape == vb_app::dots::Shape::Circle {
        for (grow, share) in [(1.0f32, 0.22f32), (0.5, 0.33)] {
            paint_sharp_dot(
                window,
                origin,
                at,
                d + 2.0 * spread * grow,
                form,
                Rgba {
                    a: colour.a * share,
                    ..colour
                },
            );
        }
        // The core thins as the dot softens, so the whole stays as bright.
        let core = (1.0 - spread / 5.0 * 0.6).clamp(0.4, 1.0);
        paint_sharp_dot(
            window,
            origin,
            at,
            d,
            form,
            Rgba {
                a: colour.a * core,
                ..colour
            },
        );
        return;
    }
    let transmission = 1.0 - colour.a.min(0.98);
    const TAPS: [(f32, f32); 3] = [(-0.7, 0.25), (0.0, 0.5), (0.7, 0.25)];
    for &(x, wx) in &TAPS {
        for &(y, wy) in &TAPS {
            let a = 1.0 - transmission.powf(wx * wy);
            paint_sharp_dot(
                window,
                origin,
                (at.0 + spread * x, at.1 + spread * y),
                d,
                form,
                Rgba { a, ..colour },
            );
        }
    }
}

pub(super) fn dot_samples(
    at: (f32, f32),
    spread: f32,
    alpha: f32,
    mut draw: impl FnMut((f32, f32), f32),
) {
    if !spread.is_finite() || spread <= 0.0 {
        draw(at, alpha);
        return;
    }

    // Approximate a separable Gaussian by drawing translated copies of the
    // same silhouette. This softens both edges of a ring and works for paths
    // as well as quads. Compound opacity keeps the interior from brightening.
    const NARROW: [(f32, f32); 5] = [
        (-1.0, 0.06),
        (-0.5, 0.24),
        (0.0, 0.40),
        (0.5, 0.24),
        (1.0, 0.06),
    ];
    // Keep translations close enough that the samples do not resolve into
    // separate marks at the wide end of the control.
    const WIDE: [(f32, f32); 9] = [
        (-1.0, 0.028),
        (-0.75, 0.066),
        (-0.5, 0.124),
        (-0.25, 0.180),
        (0.0, 0.204),
        (0.25, 0.180),
        (0.5, 0.124),
        (0.75, 0.066),
        (1.0, 0.028),
    ];
    let spread = spread.min(5.0);
    let taps: &[_] = if spread > 2.5 { &WIDE } else { &NARROW };
    let transmission = 1.0 - alpha.min(0.98);
    for &(x, wx) in taps {
        for &(y, wy) in taps {
            draw(
                (at.0 + spread * x, at.1 + spread * y),
                1.0 - transmission.powf(wx * wy),
            );
        }
    }
}

fn paint_sharp_dot(
    window: &mut gpui::Window,
    origin: gpui::Point<gpui::Pixels>,
    at: (f32, f32),
    d: f32,
    form: vb_app::dots::Form,
    colour: Rgba,
) {
    use vb_app::dots::Shape;
    let (x, y) = at;
    // A polygon through `pts` (unit coordinates, turned by the form's
    // angle, scaled to `d`).
    let polygon = |window: &mut gpui::Window, pts: &[(f32, f32)]| {
        let (s, c) = form.angle.sin_cos();
        let mut b = gpui::PathBuilder::fill();
        for (n, &(u, v)) in pts.iter().enumerate() {
            let p = origin + point(px(x + (u * c - v * s) * d), px(y + (u * s + v * c) * d));
            if n == 0 {
                b.move_to(p);
            } else {
                b.line_to(p);
            }
        }
        b.close();
        if let Ok(path) = b.build() {
            window.paint_path(path, colour);
        }
    };
    let b = gpui::Bounds::new(
        origin + point(px(x - d / 2.0), px(y - d / 2.0)),
        size(px(d), px(d)),
    );
    match form.shape {
        Shape::Circle => window.paint_quad(gpui::fill(b, colour).corner_radii(px(d / 2.0))),
        Shape::Square if form.angle.abs() < 1e-3 => {
            window.paint_quad(gpui::fill(b, colour).corner_radii(px(d * 0.12)))
        }
        Shape::Square => polygon(
            window,
            &[(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)],
        ),
        Shape::Diamond => polygon(window, &[(0.0, -0.6), (0.6, 0.0), (0.0, 0.6), (-0.6, 0.0)]),
        Shape::Ring => window.paint_quad(gpui::quad(
            b,
            px(d / 2.0),
            gpui::transparent_black(),
            px((d * 0.2).max(1.0)),
            colour,
            gpui::BorderStyle::Solid,
        )),
        Shape::Dash => polygon(
            window,
            &[(-0.8, -0.18), (0.8, -0.18), (0.8, 0.18), (-0.8, 0.18)],
        ),
        Shape::Cross => {
            polygon(
                window,
                &[(-0.6, -0.14), (0.6, -0.14), (0.6, 0.14), (-0.6, 0.14)],
            );
            polygon(
                window,
                &[(-0.14, -0.6), (0.14, -0.6), (0.14, 0.6), (-0.14, 0.6)],
            );
        }
    }
}

/// Pointer focus for a row or a wrapped group of dots.
#[derive(Default)]
pub(super) struct DotHover(Option<(usize, super::clock::Instant)>);

impl DotHover {
    pub(super) fn target(&self) -> Option<usize> {
        self.0.map(|(index, _)| index)
    }

    pub(super) fn set(&mut self, target: Option<usize>) -> bool {
        if self.target() == target {
            return false;
        }
        self.0 = target.map(|index| (index, super::clock::Instant::now()));
        true
    }

    /// How far the hover has come (dots.hover), 0..1; None when nothing
    /// is hovered.
    pub(super) fn phase(&self) -> Option<f32> {
        let (_, since) = self.0?;
        Some((since.elapsed().as_secs_f64() / vb_app::motion::DOT_HOVER.secs()).min(1.0) as f32)
    }

    pub(super) fn draw(&self, mut marks: DotField, spread: f32, reduced: bool) -> Dots {
        let Some((index, since)) = self.0 else {
            return field(marks);
        };
        let phase =
            (since.elapsed().as_secs_f64() / vb_app::motion::DOT_HOVER.secs()).min(1.0) as f32;
        if reduced {
            marks.focus_row(index, 0.55, 0.0);
            return field(marks);
        }
        let gain = 1.0 - 0.55 * (1.0 - phase).powi(3);
        marks.focus_row(index, gain, spread);
        let dots = field(marks);
        if phase < 1.0 { dots.animate() } else { dots }
    }
}

/// The painter: a [`DotField`] drawn as dots of any shape.
#[derive(IntoElement)]
pub struct Dots {
    field: DotField,
    dot: f32,
    gap: (f32, f32),
    knob: f32,
    live_scale: f32,
    arc: Option<Arc>,
    size: Option<(f32, f32)>,
    animate: bool,
}

/// Draw `f`: 5 px dots, 3 px apart, unless told otherwise.
pub fn field(f: DotField) -> Dots {
    Dots {
        field: f,
        dot: 5.0,
        gap: (3.0, 3.0),
        knob: 9.0,
        live_scale: 1.0,
        arc: None,
        size: None,
        animate: false,
    }
}

impl Dots {
    /// Dot diameter.
    pub fn dot(mut self, d: f32) -> Self {
        self.dot = d;
        self
    }

    /// Space between dots (both directions).
    pub fn gap(mut self, g: f32) -> Self {
        self.gap = (g, g);
        self
    }

    /// Different gaps across and down (a plot wider than it is tall).
    pub fn gaps(mut self, across: f32, down: f32) -> Self {
        self.gap = (across, down);
        self
    }

    /// Centre-to-centre distance (sets the gap from the dot size).
    pub fn pitch(mut self, p: f32) -> Self {
        self.gap = (p - self.dot, p - self.dot);
        self
    }

    /// Diameter of the knob dot (`DotField::knob`).
    pub fn knob(mut self, d: f32) -> Self {
        self.knob = d;
        self
    }

    /// Size factor of red dots (the NOTICE swell).
    pub fn live_scale(mut self, k: f32) -> Self {
        self.live_scale = k;
        self
    }

    /// Lay the dots along an arc in a `w × h` element.
    pub fn arc(mut self, arc: Arc, w: f32, h: f32) -> Self {
        self.arc = Some(arc);
        self.size = Some((w, h));
        self
    }

    /// Fix the element size (default: exactly the dots).
    pub fn size(mut self, w: f32, h: f32) -> Self {
        self.size = Some((w, h));
        self
    }

    /// Keep redrawing (the field is a function of [`clock`]).
    pub fn animate(mut self) -> Self {
        self.animate = true;
        self
    }

    /// Natural size of the grid.
    pub fn extent(&self) -> (f32, f32) {
        let f = &self.field;
        let span = |n: usize, g: f32| {
            if n == 0 {
                0.0
            } else {
                n as f32 * self.dot + (n - 1) as f32 * g
            }
        };
        (span(f.cols, self.gap.0), span(f.rows, self.gap.1))
    }
}

impl gpui::RenderOnce for Dots {
    fn render(self, _: &mut gpui::Window, _: &mut gpui::App) -> impl IntoElement {
        let (w, h) = self.size.unwrap_or_else(|| self.extent());
        let Dots {
            field: f,
            dot,
            gap,
            knob,
            live_scale,
            arc,
            animate,
            ..
        } = self;
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let n = f.ink.len();
                for (k, &i) in f.ink.iter().enumerate() {
                    if !i.visible() {
                        continue;
                    }
                    let (col, row) = (k % f.cols.max(1), k / f.cols.max(1));
                    // Centre of the dot, relative to the element.
                    let (x, y) = match arc {
                        Some(a) => {
                            let t = if n > 1 {
                                k as f32 / (n - 1) as f32
                            } else {
                                0.0
                            };
                            let ang = (a.start_deg + a.sweep_deg * t).to_radians();
                            (a.cx + a.r * ang.cos(), a.cy + a.r * ang.sin())
                        }
                        None => (
                            col as f32 * (dot + gap.0) + dot / 2.0,
                            row as f32 * (dot + gap.1) + dot / 2.0,
                        ),
                    };
                    let form = f.form_at(k);
                    let mut d = if f.knob == Some(k) { knob } else { dot } * form.size;
                    if i == Ink::Live {
                        d *= live_scale;
                    }
                    if d <= 0.05 {
                        continue;
                    }
                    let (x, y) = (x + form.dx, y + form.dy);
                    paint_dot(window, bounds.origin, (x, y), d, form, ink(i));
                    if f.ring == Some(k) {
                        let r = d + 3.0;
                        let b = gpui::Bounds::new(
                            bounds.origin + point(px(x - r / 2.0), px(y - r / 2.0)),
                            size(px(r), px(r)),
                        );
                        window.paint_quad(gpui::quad(
                            b,
                            px(r / 2.0),
                            gpui::transparent_black(),
                            px(1.5),
                            c(0xFFFFFF),
                            gpui::BorderStyle::Solid,
                        ));
                    }
                }
                if animate {
                    window.request_animation_frame();
                }
            },
        )
        .w(px(w))
        .h(px(h))
        .flex_none()
    }
}

/// A paper tooltip: a name and its key.
pub struct Tip(pub SharedString, pub SharedString);

impl gpui::Render for Tip {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        probe(div(), Probe::Tip, "tip")
            .h(px(26.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(4.0))
            .bg(c(TEXT))
            .text_color(c(INK))
            .child(mono(self.0.clone(), 10.0))
            .when(!self.1.is_empty(), |d| {
                d.child(mono(self.1.clone(), 10.0).opacity(0.6))
            })
    }
}

/// Text that may wrap after `_`, `-`, `.` and spaces (a sentence with a
/// file name in it), never inside a piece.
pub fn breakable(text: &str) -> Div {
    div().flex().flex_wrap().children(
        name_pieces(text)
            .into_iter()
            .map(|p| div().flex_none().child(p)),
    )
}

/// A name in pieces a line may break between: after `_`, `-`, `.`, `/`
/// or a space, but never inside an extension (`T1w.nii.gz` stays whole:
/// no break before a dot-led run of up to four letters or digits).
fn name_pieces(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let extension_after = |i: usize| {
        let run = chars[i + 1..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
        (1..=4).contains(&run) && chars.get(i + 1 + run).is_none_or(|c| matches!(c, '.' | ' '))
    };
    let mut out = Vec::new();
    let mut cur = String::new();
    for (i, &ch) in chars.iter().enumerate() {
        cur.push(ch);
        let breaks = match ch {
            '_' | '-' | ' ' | '/' => true,
            '.' => !extension_after(i),
            _ => false,
        };
        if breaks {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// A paper tooltip for a whole name (a folded folder's head, a file
/// row): body text in its own case, wrapping in a fixed measure, over
/// its place in small mono when given.
pub struct NameTip(pub SharedString, pub SharedString);

impl gpui::Render for NameTip {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        probe(div(), Probe::Tip, "tip")
            .w(px(260.0))
            .px(px(10.0))
            .py(px(8.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .rounded(px(4.0))
            .bg(c(TEXT))
            .text_color(c(INK))
            // Breaks after _ - . and spaces, so a file name wraps too.
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .children(name_pieces(&self.0).into_iter().map(|p| div().flex_none().child(p))),
            )
            .when(!self.1.is_empty(), |d| {
                d.child(
                    mono(self.1.clone(), 9.0)
                        .opacity(0.6)
                        .overflow_hidden()
                        .whitespace_nowrap(),
                )
            })
            .overflow_hidden()
    }
}

// --- Dot fields as one image ------------------------------------------------
//
// A field of thousands of dots painted quad by quad costs GPUI a primitive,
// a bounds-tree insert and an ordering search per dot, every frame the
// window redraws (most of an idle frame). `paint_raster` computes the same
// dots into one opaque image instead, drawn edge for edge as the GPU draws
// a round quad (coverage `0.5 − distance` over the pixels whose centres lie
// inside the quad), and keeps it until its inputs change.

/// Device pixels of one field, on an opaque ground, in BGRA.
pub struct Raster {
    w: usize,
    h: usize,
    scale: f32,
    /// The field's origin (logical) less the image's first device pixel.
    off: (f32, f32),
    buf: Vec<u8>,
}

impl Raster {
    /// A round dot `d` across centred at `at` (logical, from the field's
    /// origin), as `paint_quad` with corner radius `d / 2` draws it.
    pub fn circle(&mut self, at: (f32, f32), d: f32, colour: Rgba) {
        if colour.a <= 0.0 || d <= 0.0 {
            return;
        }
        let s = self.scale;
        let (cx, cy) = ((at.0 + self.off.0) * s, (at.1 + self.off.1) * s);
        let r = d * s / 2.0;
        // Pixel centres i + 0.5 in [c − r, c + r).
        let span = |c: f32, n: usize| {
            let lo = (c - r - 0.5).ceil().max(0.0) as usize;
            let hi = ((c + r - 0.5).ceil().max(0.0) as usize).min(n);
            lo..hi
        };
        let (rgb, a) = (
            [colour.b * 255.0, colour.g * 255.0, colour.r * 255.0],
            colour.a.min(1.0),
        );
        for y in span(cy, self.h) {
            let dy = y as f32 + 0.5 - cy;
            for x in span(cx, self.w) {
                let dx = x as f32 + 0.5 - cx;
                let cover = (0.5 - ((dx * dx + dy * dy).sqrt() - r)).clamp(0.0, 1.0);
                let k = a * cover;
                if k <= 0.0 {
                    continue;
                }
                let p = &mut self.buf[4 * (y * self.w + x)..][..3];
                for (v, c) in p.iter_mut().zip(rgb) {
                    *v = (*v as f32 * (1.0 - k) + c * k).round() as u8;
                }
            }
        }
    }

    /// `paint_dot` for a round dot (the only shape fields use).
    pub fn dot(&mut self, at: (f32, f32), d: f32, form: vb_app::dots::Form, colour: Rgba) {
        debug_assert!(form.shape == vb_app::dots::Shape::Circle);
        let spread = form.spread.min(5.0);
        if !spread.is_finite() || spread <= 0.05 {
            self.circle(at, d, colour);
            return;
        }
        for (grow, share) in [(1.0f32, 0.22f32), (0.5, 0.33)] {
            self.circle(
                at,
                d + 2.0 * spread * grow,
                Rgba {
                    a: colour.a * share,
                    ..colour
                },
            );
        }
        let core = (1.0 - spread / 5.0 * 0.6).clamp(0.4, 1.0);
        self.circle(
            at,
            d,
            Rgba {
                a: colour.a * core,
                ..colour
            },
        );
    }
}

type RasterCache = std::collections::HashMap<&'static str, (u64, std::sync::Arc<gpui::RenderImage>)>;

thread_local! {
    static RASTERS: std::cell::RefCell<RasterCache> = Default::default();
    /// Replaced images, dropped from the atlas a second after and only at
    /// the start of a render (`drop_retired`, as `VoxelBase::stale`).
    /// Dropping them while painting, after a count of replacements, could
    /// free an atlas texture made in the same frame before its upload, and
    /// the renderer panicked at its flush.
    static RETIRED: std::cell::RefCell<Vec<(std::time::Instant, std::sync::Arc<gpui::RenderImage>)>> = Default::default(); // clock: real
}

/// Paint the field `id` over `bounds` on an opaque `ground`: drawn by
/// `draw` when `key` (every input of the dots) or the bounds changed, else
/// the image from before.
pub fn paint_raster(
    window: &mut gpui::Window,
    bounds: gpui::Bounds<gpui::Pixels>,
    id: &'static str,
    key: u64,
    ground: Rgba,
    draw: impl FnOnce(&mut Raster),
) {
    use std::hash::{Hash, Hasher};
    let s = window.scale_factor();
    let (bx, by) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    let (bw, bh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let (x0, y0) = ((bx * s).floor(), (by * s).floor());
    let (x1, y1) = (((bx + bw) * s).ceil(), ((by + bh) * s).ceil());
    let (w, h) = ((x1 - x0).max(0.0) as usize, (y1 - y0).max(0.0) as usize);
    if w == 0 || h == 0 {
        return;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (key, [bx, by, bw, bh, s].map(f32::to_bits)).hash(&mut hasher);
    let key = hasher.finish();

    let (image, old) = RASTERS.with_borrow_mut(|cache| {
        if let Some((k, img)) = cache.get(id)
            && *k == key
        {
            return (img.clone(), None);
        }
        let px = [ground.b, ground.g, ground.r].map(|v| (v * 255.0).round() as u8);
        let mut r = Raster {
            w,
            h,
            scale: s,
            off: (bx - x0 / s, by - y0 / s),
            buf: [px[0], px[1], px[2], 255].repeat(w * h),
        };
        draw(&mut r);
        let frame = image::RgbaImage::from_raw(w as u32, h as u32, r.buf).expect("raster size");
        let img = std::sync::Arc::new(gpui::RenderImage::new(vec![image::Frame::new(frame)]));
        let old = cache.insert(id, (key, img.clone())).map(|(_, old)| old);
        (img, old)
    });
    if let Some(old) = old {
        let now = std::time::Instant::now(); // clock: real
        RETIRED.with_borrow_mut(|retired| retired.push((now, old)));
    }
    // Nudged so the renderer's floor / ceil land on the image's pixels.
    let at = gpui::Bounds::new(
        point(px((x0 + 0.01) / s), px((y0 + 0.01) / s)),
        size(px((w as f32 - 0.02) / s), px((h as f32 - 0.02) / s)),
    );
    window
        .paint_image(at, at, gpui::Corners::default(), image, 0, false)
        .ok();
}

/// Hash of a field's inputs, for `paint_raster`'s key.
/// Frees the rasters replaced more than a second ago. Called at the start
/// of a render, before anything of the frame is painted.
pub fn drop_retired(window: &mut gpui::Window) {
    let now = std::time::Instant::now(); // clock: real
    RETIRED.with_borrow_mut(|retired| {
        while retired
            .first()
            .is_some_and(|(t, _)| now.duration_since(*t) > std::time::Duration::from_secs(1))
        {
            window.drop_image(retired.remove(0).1).ok();
        }
    });
}

pub fn raster_key(parts: &[f64]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in parts {
        p.to_bits().hash(&mut h);
    }
    h.finish()
}

/// The ink ground with a faint 24 px dot grid. Still, it is one cached
/// image (`paint_raster`: free on every other redraw); drifting, its dots
/// are quads, since a full-window image uploaded at each drift step costs
/// more. `drift` (seconds of idleness) lets every dot breathe on its own
/// seeded phase, 8 beats a cycle, between 60 % and 140 % of its brightness.
pub fn dot_grid(drift: Option<f64>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let step = 24.0f32;
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let cols = (w / step).ceil() as usize + 1;
            // Fade in over the first two beats of drifting.
            let (cycle, fade) = match drift {
                Some(t) => (
                    vb_app::rhythm::TEMPO.beats(t) / 8.0,
                    (vb_app::rhythm::TEMPO.beats(t) / 2.0).min(1.0) as f32,
                ),
                None => (0.0, 0.0),
            };
            let dots = |mut put: Box<dyn FnMut(f32, f32, f32) + '_>| {
                let (mut y, mut row) = (step / 2.0, 0usize);
                while y < h {
                    let (mut x, mut col) = (step / 2.0, 0usize);
                    while x < w {
                        let mut a = 0.07;
                        if fade > 0.0 {
                            let k = row * cols + col;
                            let ph = cycle + vb_app::dots::rand(1, k, 14);
                            let wave = 0.5 - 0.5 * (std::f64::consts::TAU * ph).cos();
                            a *= 1.0 + fade * (wave as f32 * 0.8 - 0.4);
                        }
                        put(x, y, a);
                        x += step;
                        col += 1;
                    }
                    y += step;
                    row += 1;
                }
            };
            if drift.is_none() {
                paint_raster(window, bounds, "dot-grid", 0, c(INK), |r| {
                    dots(Box::new(|x, y, a| r.circle((x, y), 2.0, ca(0xFFFFFF, a))))
                });
                return;
            }
            dots(Box::new(|x, y, a| {
                let b = gpui::Bounds::new(
                    bounds.origin + point(px(x - 1.0), px(y - 1.0)),
                    size(px(2.0), px(2.0)),
                );
                window.paint_quad(gpui::fill(b, ca(0xFFFFFF, a)).corner_radii(px(1.0)));
            }));
        },
    )
    .absolute()
    .size_full()
}

/// Nothing's Glyph as ambient status: rows of dots in a hairline box.
/// `swell` > 1 grows the red dots (NOTICE) and keeps redrawing.
pub fn glyph(rows: &[Vec<Ink>], swell: f32) -> Div {
    let dots = field(DotField::rows(rows))
        .dot(4.0)
        .gap(2.0)
        .live_scale(swell);
    div()
        .px(px(6.0))
        .py(px(4.0))
        .border_1()
        .border_color(line(0.12))
        .rounded(px(4.0))
        .child(if swell > 1.0 { dots.animate() } else { dots })
}

pub fn icon(name: &'static str, side: f32, color: Rgba) -> impl IntoElement {
    icon_rotated(name, side, color, 0.0)
}

pub fn icon_rotated(name: &'static str, side: f32, color: Rgba, radians: f32) -> impl IntoElement {
    let path = SharedString::from(format!("icons/{name}.svg"));
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            // GPUI 0.2 rejects SVG rasters when either layout dimension is 0.
            if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
                return;
            }
            let mut matrix = gpui::TransformationMatrix::unit();
            if radians != 0.0 {
                let center = bounds.center().scale(window.scale_factor());
                matrix = matrix
                    .translate(center)
                    .rotate(gpui::radians(radians))
                    .translate(center * -1.0);
            }
            if let Err(err) = window.paint_svg(bounds, path, None, matrix, color.into(), cx) {
                log::error!("could not paint icon {name}: {err}");
            }
        },
    )
    .size(px(side))
    .flex_none()
}

/// Icons embedded in the binary (stroke paths from the design canvas).
pub struct Icons;

const ICONS: &[(&str, &str)] = &[
    (
        "nav",
        r##"<path d="M4 3l10 5-4.5 1.5L8 14z" fill="none" stroke="#000" stroke-width="1.5" stroke-linejoin="round"/>"##,
    ),
    (
        "brush",
        r##"<circle cx="9" cy="9" r="5.5" fill="none" stroke="#000" stroke-width="1.5"/><circle cx="9" cy="9" r="1.5" fill="#000"/>"##,
    ),
    (
        "adapt",
        r##"<circle cx="9" cy="9" r="5.5" fill="none" stroke="#000" stroke-width="1.5" stroke-dasharray="2 2"/><path d="M6 9h6M9 6v6" stroke="#000" stroke-width="1.5"/>"##,
    ),
    (
        "geo",
        r##"<path d="M3 13c3-6 6-8 12-8" fill="none" stroke="#000" stroke-width="1.5"/><path d="M3 15h12" stroke="#000" stroke-width="1.5"/>"##,
    ),
    (
        "grow",
        r##"<path d="M4 4v10" stroke="#000" stroke-width="1.5"/><path d="M8 9h7M12 6l3 3-3 3" fill="none" stroke="#000" stroke-width="1.5"/>"##,
    ),
    (
        "shrink",
        r##"<path d="M14 4v10" stroke="#000" stroke-width="1.5"/><path d="M10 9H3M6 6L3 9l3 3" fill="none" stroke="#000" stroke-width="1.5"/>"##,
    ),
    (
        "fill",
        r##"<path d="M3 9l5-5 6 6-5 5z" fill="none" stroke="#000" stroke-width="1.5" stroke-linejoin="round"/><path d="M5 9h8" stroke="#000" stroke-width="1.5"/><path d="M15 12c0 1.5-.8 2.5-1.5 2.5S12 13.5 12 12l1.5-2z" fill="#000"/>"##,
    ),
    (
        "cube",
        r##"<path d="M9 2l6 3.5v7L9 16l-6-3.5v-7z" fill="none" stroke="#000" stroke-width="1.4" stroke-linejoin="round"/><path d="M3 5.5L9 9l6-3.5M9 9v7" fill="none" stroke="#000" stroke-width="1.4"/>"##,
    ),
    (
        "dim",
        r##"<rect x="2.5" y="7" width="7" height="7" fill="none" stroke="#000" stroke-width="1.4"/><path d="M9.5 7l3.5-3.5h3v7L12.5 14H9.5M13 3.5V7m0 0h3.5" fill="none" stroke="#000" stroke-width="1.4" stroke-linejoin="round"/>"##,
    ),
    (
        "layers",
        r##"<path d="M9 2.5l6.5 3.5L9 9.5 2.5 6z" fill="none" stroke="#000" stroke-width="1.4" stroke-linejoin="round"/><path d="M2.5 9.2L9 12.7l6.5-3.5M2.5 12.4L9 15.9l6.5-3.5" fill="none" stroke="#000" stroke-width="1.4" stroke-linejoin="round"/>"##,
    ),
    (
        "interp",
        r##"<path d="M3 3.5h12M3 14.5h12" stroke="#000" stroke-width="1.6" stroke-linecap="round"/><path d="M5 7.2h8M6 10.8h6" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-dasharray="1.6 1.6"/>"##,
    ),
    (
        "plus",
        r##"<circle cx="9" cy="9" r="6.5" fill="none" stroke="#000" stroke-width="1.4"/><path d="M9 6v6M6 9h6" stroke="#000" stroke-width="1.5" stroke-linecap="round"/>"##,
    ),
    (
        "reset",
        r##"<path d="M4 9a5 5 0 105-5H6.5" fill="none" stroke="#000" stroke-width="1.5" stroke-linecap="round"/><path d="M8 1.8L5.8 4 8 6.2" fill="none" stroke="#000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    ),
    (
        "tilt",
        r##"<path d="M3 12.5L7 4h8l-4 8.5z" fill="none" stroke="#000" stroke-width="1.4" stroke-linejoin="round"/><path d="M2 15.5h14" stroke="#000" stroke-width="1.3" stroke-linecap="round" opacity="0.6"/>"##,
    ),
    (
        "conflict",
        r##"<circle cx="7" cy="9" r="4.5" fill="none" stroke="#000" stroke-width="1.4"/><circle cx="11" cy="9" r="4.5" fill="none" stroke="#000" stroke-width="1.4"/>"##,
    ),
    (
        "topology",
        r##"<ellipse cx="9" cy="9" rx="7" ry="4.5" fill="none" stroke="#000" stroke-width="1.4"/><path d="M5.5 8.5c2 1.8 5 1.8 7 0M6.8 9.6c1.2-1 3.2-1 4.4 0" fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round"/>"##,
    ),
    (
        "note",
        r##"<path d="M9 16s5-4.7 5-8.5A5 5 0 004 7.5C4 11.3 9 16 9 16z" fill="none" stroke="#000" stroke-width="1.4" stroke-linejoin="round"/><circle cx="9" cy="7.5" r="1.8" fill="#000"/>"##,
    ),
    (
        "labels",
        r##"<rect x="2.5" y="2.5" width="13" height="13" rx="3" fill="none" stroke="#000" stroke-width="1.4"/><circle cx="7" cy="7" r="2" fill="#000"/><path d="M9.5 15.5l6-6" stroke="#000" stroke-width="1.4"/>"##,
    ),
    (
        "fit",
        r##"<path d="M2.5 6.5v-4h4M11.5 2.5h4v4M15.5 11.5v4h-4M6.5 15.5h-4v-4" fill="none" stroke="#000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    ),
    (
        "gear",
        r##"<circle cx="9" cy="9" r="2.6" fill="none" stroke="#000" stroke-width="1.5"/><path d="M9 1.8v2.4M9 13.8v2.4M1.8 9h2.4M13.8 9h2.4M3.9 3.9l1.7 1.7M12.4 12.4l1.7 1.7M3.9 14.1l1.7-1.7M12.4 5.6l1.7-1.7" stroke="#000" stroke-width="1.5" stroke-linecap="round"/>"##,
    ),
    ("dot", r##"<circle cx="9" cy="9" r="3.2" fill="#000"/>"##),
    (
        "folder",
        r##"<path d="M2.5 5h4.5l1.7 1.7h6.8v7.3H2.5z" fill="none" stroke="#000" stroke-width="1.5" stroke-linejoin="round"/>"##,
    ),
    (
        "lasso",
        r##"<path d="M9 3c4 0 7 2 7 4.5S13 12 9 12 2 10 2 7.5 5 3 9 3z" fill="none" stroke="#000" stroke-width="1.5" stroke-dasharray="2.5 1.8"/><path d="M5 11.5c-1 1.5-.5 3 1 3.5" fill="none" stroke="#000" stroke-width="1.5"/>"##,
    ),
    (
        "eye",
        r##"<path d="M1.5 9C3.5 5 6 3.5 9 3.5S14.5 5 16.5 9c-2 4-4.5 5.5-7.5 5.5S3.5 13 1.5 9z" fill="none" stroke="#000" stroke-width="1.5" stroke-linejoin="round"/><circle cx="9" cy="9" r="2.3" fill="#000"/>"##,
    ),
    (
        "eye-off",
        r##"<path d="M1.5 9C3.5 5 6 3.5 9 3.5S14.5 5 16.5 9c-2 4-4.5 5.5-7.5 5.5S3.5 13 1.5 9z" fill="none" stroke="#000" stroke-width="1.5" stroke-linejoin="round" opacity="0.6"/><path d="M3 15L15 3" stroke="#000" stroke-width="1.6"/>"##,
    ),
    (
        "lock",
        r##"<rect x="3.5" y="8" width="11" height="7.5" rx="1.5" fill="#000"/><path d="M6 8V6a3 3 0 016 0v2" fill="none" stroke="#000" stroke-width="1.6"/>"##,
    ),
    (
        "unlock",
        r##"<rect x="3.5" y="8" width="11" height="7.5" rx="1.5" fill="none" stroke="#000" stroke-width="1.4"/><path d="M6 8V6a3 3 0 015.6-1.5" fill="none" stroke="#000" stroke-width="1.4"/>"##,
    ),
    (
        "erase",
        r##"<path d="M4 12l6-8 5 4-6 8H5z" fill="none" stroke="#000" stroke-width="1.5" stroke-linejoin="round"/><path d="M3 16h12" stroke="#000" stroke-width="1.5"/>"##,
    ),
    (
        "undo",
        r##"<path d="M5 6H11a3.5 3.5 0 010 7H7" fill="none" stroke="#000" stroke-width="1.6"/><path d="M7.5 3L4.5 6l3 3" fill="none" stroke="#000" stroke-width="1.6"/>"##,
    ),
    (
        "redo",
        r##"<path d="M13 6H7a3.5 3.5 0 000 7h4" fill="none" stroke="#000" stroke-width="1.6"/><path d="M10.5 3l3 3-3 3" fill="none" stroke="#000" stroke-width="1.6"/>"##,
    ),
    (
        "check",
        r##"<path d="M3 9.5l3.5 3.5L15 5" fill="none" stroke="#000" stroke-width="2"/>"##,
    ),
    (
        "chev",
        r##"<path d="M7 4l5 5-5 5" fill="none" stroke="#000" stroke-width="1.6"/>"##,
    ),
    ("warn", r##"<path d="M9 2L16.5 15H1.5z" fill="#000"/>"##),
];

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let name = path
            .strip_prefix("icons/")
            .and_then(|p| p.strip_suffix(".svg"));
        Ok(name.and_then(|n| ICONS.iter().find(|(k, _)| *k == n)).map(|(_, body)| {
            Cow::Owned(format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="18" height="18" viewBox="0 0 18 18">{body}</svg>"##).into_bytes())
        }))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .map(|(k, _)| SharedString::from(format!("icons/{k}.svg")))
            .collect())
    }
}

/// How wide a name is drawn, asked at paint time (the room it is given is
/// only known then).
pub type Need = std::rc::Rc<dyn Fn(&gpui::App) -> f32>;

/// [`Need`] of plain text in `family`.
pub fn need_plain(text: impl Into<SharedString>, family: &'static str, size_px: f32) -> Need {
    let text: SharedString = text.into();
    std::rc::Rc::new(move |cx| plain_width(cx, &text, family, size_px))
}

/// [`Need`] of a [`mono`] label.
pub fn need_mono(text: impl Into<SharedString>, size_px: f32) -> Need {
    let text: SharedString = text.into();
    std::rc::Rc::new(move |cx| mono_width(cx, &text, size_px))
}

/// How far a cut name fades.
pub const NAME_FADE: f32 = 28.0;

/// The end of a name that does not fit, fading into `ground` (names.md
/// F2, F3): laid over the name's box, it measures the name when it paints
/// and draws nothing when the name fits in `lines` lines of the box, so a
/// short name on any ground is left alone. On the last line, at the right.
pub fn name_fade(ground: Rgba, need: Need, lines: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, cx| {
            let w = f32::from(b.size.width);
            if w <= 0.0 || need(cx) <= w * lines + 0.5 {
                return;
            }
            let h = f32::from(b.size.height);
            let line = h / lines.max(1.0);
            let clear = Rgba { a: 0.0, ..ground };
            let fade = gpui::Bounds::new(
                gpui::point(b.origin.x + px(w - NAME_FADE.min(w)), b.origin.y + px(h - line)),
                gpui::size(px(NAME_FADE.min(w)), px(line)),
            );
            window.paint_quad(gpui::fill(
                fade,
                gpui::linear_gradient(
                    90.0,
                    gpui::linear_color_stop(clear, 0.0),
                    gpui::linear_color_stop(ground, 1.0),
                ),
            ));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// A one-line element cut at the width of its column, its end fading into
/// `ground` when it does not fit; for a place that already has the whole
/// name in its own tip.
pub fn cut(el: impl IntoElement, need: Need, ground: Rgba) -> Div {
    probe(div(), Probe::Clip, "cut")
        .relative()
        .w_full()
        .min_w_0()
        .flex()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(el)
        .child(name_fade(ground, need, 1.0))
}

/// Any one-line element (a [`mono`] label, a styled run) cut at the edge
/// of the room it is given, its end fading into `ground` when it does not
/// fit, the whole of it (`full`) in a tip on hover. Takes the rest of a
/// flex row.
pub fn faded(
    id: impl Into<String>,
    el: impl IntoElement,
    need: Need,
    full: impl Into<SharedString>,
    ground: Rgba,
) -> gpui::Stateful<Div> {
    faded_tip(id, el, need, full, ground, false)
}

/// [`faded`], its tip only while the name is cut when `only_when_cut`
/// (the name shown is the whole name).
pub fn faded_tip(
    id: impl Into<String>,
    el: impl IntoElement,
    need: Need,
    full: impl Into<SharedString>,
    ground: Rgba,
    only_when_cut: bool,
) -> gpui::Stateful<Div> {
    let id: String = id.into();
    let full: SharedString = full.into();
    // Whether the name is cut, as last painted: with `only_when_cut`,
    // only a cut name has a tip (issue #33: a name that fits needs none
    // over its neighbours).
    let cut = std::rc::Rc::new(std::cell::Cell::new(false));
    let measure = {
        let (cut, need) = (cut.clone(), need.clone());
        canvas(
            |_, _, _| (),
            move |b, _, _, cx| {
                let w = f32::from(b.size.width);
                cut.set(w > 0.0 && need(cx) > w + 0.5);
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    };
    probe(div(), Probe::Clip, id.clone())
        .id(SharedString::from(id))
        .relative()
        .flex_1()
        .min_w_0()
        .flex()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(el)
        .child(measure)
        .child(name_fade(ground, need, 1.0))
        // GPUI takes a tip away only while drawing a frame: leaving the
        // name asks for one (issue #33: it stayed over the image).
        .on_hover(|hovered, window, _| {
            if !*hovered {
                window.refresh();
            }
        })
        .tooltip(move |_, cx| {
            if cut.get() || !only_when_cut {
                gpui::AppContext::new(cx, |_| NameTip(full.clone(), "".into())).into()
            } else {
                gpui::AppContext::new(cx, |_| NoTip).into()
            }
        })
}

/// No tip: what a name that fits shows (issue #33).
pub struct NoTip;

impl gpui::Render for NoTip {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A name in a narrow place (names.md F2, F3): one line of `size_px`
/// Geist, the end fading into `ground` when it does not fit, the whole
/// name in a tip on hover. Never an ellipsis, never cut by a character
/// count; `shown` may be shortened ([`vb_app::names::short`]), the tip
/// always has `full`.
pub fn long_name(
    id: impl Into<String>,
    shown: impl Into<SharedString>,
    full: impl Into<SharedString>,
    size_px: f32,
    ground: Rgba,
) -> gpui::Stateful<Div> {
    let shown: SharedString = shown.into();
    let full: SharedString = full.into();
    let need = need_plain(shown.clone(), SANS, size_px);
    let whole = shown == full;
    faded_tip(id, div().text_size(px(size_px)).child(shown), need, full, ground, whole)
}

// --- Scroll edges -------------------------------------------------------------

/// How tall the fade at a scroll edge is.
pub const EDGE_FADE: f32 = 20.0;

/// What lies under a scroll area, for its edge fades to fade into.
#[derive(Clone)]
pub enum Under {
    /// A flat colour (the ink ground, a frosted panel).
    Flat(u32),
    /// A frosted image painted over the panel's bounds (the start page's
    /// recent list), its bounds recorded while it paints.
    Image {
        image: std::sync::Arc<gpui::RenderImage>,
        panel: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
        radius: f32,
    },
}

/// Every scroll area fades at both edges wherever there is more beyond:
/// the top while scrolled down, the bottom while more lies below. Place
/// the two in a `relative` parent sized like the scroll area. A fade that
/// shows is probed as an overlay, so the lint reads what is under it as
/// covered, not as crammed.
pub fn scroll_edges(handle: &gpui::ScrollHandle, id: &str, under: Under) -> [AnyElement; 2] {
    let above = f32::from(-handle.offset().y).max(0.0);
    let below = f32::from(handle.max_offset().y + handle.offset().y).max(0.0);
    [
        edge(
            handle.clone(),
            format!("{id}-fade-top"),
            true,
            above,
            under.clone(),
        ),
        edge(handle.clone(), format!("{id}-fade"), false, below, under),
    ]
}

fn edge(
    handle: gpui::ScrollHandle,
    id: String,
    top: bool,
    beyond: f32,
    under: Under,
) -> AnyElement {
    let place = |d: Div| {
        let d = d.absolute().left_0().right_0().h(px(EDGE_FADE));
        if top { d.top_0() } else { d.bottom_0() }
    };
    let strength_now = move || {
        // The scroll element has laid out its contents this frame,
        // including after a resize or a page change.
        let beyond = if top {
            -f32::from(handle.offset().y)
        } else {
            f32::from(handle.max_offset().y + handle.offset().y)
        };
        (beyond / EDGE_FADE).clamp(0.0, 1.0)
    };
    let fade: AnyElement = match under {
        Under::Flat(hex) => canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let s = strength_now();
                if s > 0.0 {
                    let (from, to) = if top { (s, 0.0) } else { (0.0, s) };
                    let gradient = gpui::linear_gradient(
                        180.0,
                        gpui::linear_color_stop(ca(hex, from), 0.0),
                        gpui::linear_color_stop(ca(hex, to), 1.0),
                    );
                    window.paint_quad(gpui::fill(bounds, gradient));
                }
            },
        )
        .size_full()
        .into_any_element(),
        Under::Image {
            image,
            panel,
            radius,
        } => {
            // Images take no gradient: thin bands of the same image, each
            // more opaque towards the edge, clipped to its band.
            const BANDS: usize = 10;
            let strength = (beyond / EDGE_FADE).clamp(0.0, 1.0);
            let band = EDGE_FADE / BANDS as f32;
            let mut stack = div().size_full().relative();
            for i in 0..BANDS {
                // 0 at the inner end, 1 at the edge.
                let k = (i as f32 + 0.5) / BANDS as f32;
                let a = if top { 1.0 - k } else { k } * strength;
                if a <= 0.0 {
                    continue;
                }
                let (image, panel) = (image.clone(), panel.clone());
                stack = stack.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(i as f32 * band))
                        .h(px(band))
                        .opacity(a)
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    let Some(panel) = panel.get() else { return };
                                    window.with_content_mask(
                                        Some(gpui::ContentMask { bounds }),
                                        |window| {
                                            let _ = window.paint_image(
                                                panel,
                                                panel,
                                                px(radius).into(),
                                                image,
                                                0,
                                                false,
                                            );
                                        },
                                    );
                                },
                            )
                            .size_full(),
                        ),
                );
            }
            stack.into_any_element()
        }
    };
    if beyond > 0.5 {
        place(probe(div(), Probe::Overlay, id))
            .child(fade)
            .into_any_element()
    } else {
        place(div()).child(fade).into_any_element()
    }
}

/// Text in the 5 × 7 dot font turned 90° clockwise, so it reads top to
/// bottom in a column seven dots wide (the folded inspector rail, board
/// ColumnRail A″): one ink per run, a blank row between characters, three
/// between runs. A point or a minus takes only the columns it uses.
pub fn turned_rows(runs: &[(&str, Ink)]) -> Vec<Vec<Ink>> {
    let blank = || vec![Ink::Clear; 7];
    let mut rows: Vec<Vec<Ink>> = Vec::new();
    for (i, (text, ink)) in runs.iter().enumerate() {
        if i > 0 {
            rows.extend((0..3).map(|_| blank()));
        }
        for (k, ch) in text.chars().enumerate() {
            if k > 0 {
                rows.push(blank());
            }
            let g = vb_app::dots::glyph(ch);
            let lit = |r: usize, c: usize| (g[r] >> (4 - c)) & 1 == 1;
            let cols: Vec<usize> = match ch {
                '.' => (0..5).filter(|&c| (0..7).any(|r| lit(r, c))).collect(),
                '-' => vec![1, 2, 3],
                _ => (0..5).collect(),
            };
            for c in cols {
                rows.push(
                    (0..7)
                        .map(|x| if lit(6 - x, c) { *ink } else { Ink::Clear })
                        .collect(),
                );
            }
        }
    }
    rows
}
