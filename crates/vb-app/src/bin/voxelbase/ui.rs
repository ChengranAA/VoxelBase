//! Design tokens and building blocks of the glass UI (see the design
//! canvas: neutral ground, frosted-glass panels, raised controls, inset
//! wells, thick-glass floats). GPUI has no in-window backdrop blur, so
//! "glass" is the design's reduced-transparency form: a 72% tint with an
//! edge highlight and a soft drop shadow.

use std::borrow::Cow;

use gpui::{
    AnyElement, AssetSource, BoxShadow, Div, ElementId, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Rgba, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Svg, div, hsla, point, px, rgba, svg,
};

// --- Colours --------------------------------------------------------------

pub const BG: u32 = 0x1A1C1F;
pub const TEXT: u32 = 0xE8EAED;
pub const TEXT_2: u32 = 0xB7BDC4;
pub const TEXT_3: u32 = 0x8E959E;
pub const AMBER: u32 = 0xF5B700;
pub const GREEN: u32 = 0x3DD68C;
pub const BLUE: u32 = 0x4C9AFF;
pub const RED: u32 = 0xFF6B4A;

pub fn c(hex: u32) -> Rgba {
    rgba((hex << 8) | 0xFF)
}

/// `hex` with alpha `a` (0..1).
pub fn ca(hex: u32, a: f32) -> Rgba {
    rgba((hex << 8) | ((a.clamp(0.0, 1.0) * 255.0).round() as u32))
}

fn shadow(y: f32, blur: f32, alpha: f32) -> BoxShadow {
    BoxShadow {
        color: hsla(0.0, 0.0, 0.0, alpha),
        offset: point(px(0.0), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.0),
    }
}

// --- Materials --------------------------------------------------------------

/// L1: a glass panel (header, rail, inspector, footer).
pub fn glass(radius: f32) -> Div {
    div()
        .relative()
        .bg(ca(0x24272C, 0.72))
        .border_1()
        .border_color(ca(0xFFFFFF, 0.09))
        .rounded(px(radius))
        .shadow(vec![shadow(12.0, 32.0, 0.40), shadow(1.0, 2.0, 0.5)])
        .child(highlight(radius))
}

/// The 1 px top edge highlight that makes a surface read as glass.
pub fn highlight(radius: f32) -> Div {
    div()
        .absolute()
        .top_0()
        .left(px(radius))
        .right(px(radius))
        .h(px(1.0))
        .bg(ca(0xFFFFFF, 0.10))
}

/// A thin glass layer inside a panel (inspector sections).
pub fn card() -> Div {
    div()
        .relative()
        .bg(ca(0xFFFFFF, 0.035))
        .border_1()
        .border_color(ca(0xFFFFFF, 0.07))
        .rounded(px(10.0))
        .child(highlight(10.0).bg(ca(0xFFFFFF, 0.07)))
}

/// An inset well: readouts, tracks, selected / pressed states.
pub fn well(radius: f32) -> Div {
    div()
        .bg(ca(0x000000, 0.32))
        .border_1()
        .border_color(ca(0x000000, 0.35))
        .rounded(px(radius))
}

/// A raised glass control with hover and press (press = goes inset).
pub fn raised(id: impl Into<ElementId>, radius: f32) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .bg(ca(0xFFFFFF, 0.07))
        .border_1()
        .border_color(ca(0xFFFFFF, 0.10))
        .rounded(px(radius))
        .shadow(vec![shadow(1.0, 2.0, 0.35)])
        .cursor_pointer()
        .hover(|s| s.bg(ca(0xFFFFFF, 0.12)))
        .active(|s| s.bg(ca(0x000000, 0.30)).border_color(ca(0x000000, 0.35)))
        .child(highlight(radius).bg(ca(0xFFFFFF, 0.14)))
}

/// The amber primary button.
pub fn primary(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .h(px(32.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .rounded(px(9.0))
        .bg(gpui::linear_gradient(
            180.0,
            gpui::linear_color_stop(c(0xFFCB3D), 0.0),
            gpui::linear_color_stop(c(0xF0AB00), 1.0),
        ))
        .border_1()
        .border_color(ca(0x6E5000, 0.7))
        .shadow(vec![BoxShadow {
            color: Hsla::from(ca(AMBER, 0.22)),
            offset: point(px(0.0), px(4.0)),
            blur_radius: px(14.0),
            spread_radius: px(0.0),
        }])
        .text_color(c(0x16120A))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(13.0))
        .cursor_pointer()
        .hover(|s| s.bg(c(0xFFCF4A)))
        .active(|s| s.bg(c(0xE0A000)))
        .child(highlight(9.0).bg(ca(0xFFFFFF, 0.55)))
}

/// A switch: inset track, raised knob; amber when on.
pub fn switch(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    let track = if on {
        div()
            .bg(ca(AMBER, 0.85))
            .border_1()
            .border_color(ca(0x785A00, 0.6))
            .rounded(px(11.0))
    } else {
        well(11.0)
    };
    track
        .id(id)
        .relative()
        .w(px(38.0))
        .h(px(22.0))
        .flex_none()
        .cursor_pointer()
        .child(
            div()
                .absolute()
                .top(px(2.0))
                .left(px(if on { 18.0 } else { 2.0 }))
                .size(px(16.0))
                .rounded(px(8.0))
                .bg(gpui::linear_gradient(
                    180.0,
                    gpui::linear_color_stop(c(0xFFFFFF), 0.0),
                    gpui::linear_color_stop(c(0xD3D7DC), 1.0),
                ))
                .shadow(vec![shadow(1.0, 3.0, 0.6)]),
        )
}

/// One segment of a segmented control (selected = raised bright glass).
pub fn segment(id: impl Into<ElementId>, label: &str, on: bool) -> Stateful<Div> {
    let base = div()
        .id(id)
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.0))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .child(label.to_string());
    if on {
        base.bg(ca(0xFFFFFF, 0.16))
            .border_1()
            .border_color(ca(0xFFFFFF, 0.14))
            .text_color(c(0xFFFFFF))
            .shadow(vec![shadow(1.0, 3.0, 0.45)])
    } else {
        base.text_color(c(0xA9B0B8))
            .hover(|s| s.text_color(c(0xFFFFFF)))
    }
}

/// Inset track holding segments.
pub fn segmented() -> Div {
    well(9.0).flex().gap(px(2.0)).p(px(2.0)).h(px(32.0))
}

/// A 44 px tool button: hover = raised; current = pressed in + amber bar.
pub fn tool(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    key: &'static str,
    on: bool,
) -> Stateful<Div> {
    let colour = if on { c(AMBER) } else { c(TEXT_2) };
    let mut b = div()
        .id(id)
        .relative()
        .size(px(44.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(10.0))
        .border_1()
        .cursor_pointer()
        .child(icon(icon_name).size(px(18.0)).text_color(colour))
        .child(
            div()
                .absolute()
                .right(px(4.0))
                .bottom(px(2.0))
                .text_size(px(9.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if on { c(AMBER) } else { c(TEXT_3) })
                .child(key),
        );
    if on {
        b = b
            .bg(ca(0x000000, 0.40))
            .border_color(ca(0x000000, 0.40))
            .child(
                div()
                    .absolute()
                    .left(px(-8.0))
                    .top(px(11.0))
                    .bottom(px(11.0))
                    .w(px(3.0))
                    .rounded(px(2.0))
                    .bg(c(AMBER))
                    .shadow(vec![BoxShadow {
                        color: Hsla::from(ca(AMBER, 0.6)),
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px(8.0),
                        spread_radius: px(0.0),
                    }]),
            );
    } else {
        b = b
            .border_color(ca(0xFFFFFF, 0.0))
            .hover(|s| s.bg(ca(0xFFFFFF, 0.09)).border_color(ca(0xFFFFFF, 0.10)));
    }
    b
}

/// Section header: number, title, optional right-hand element.
pub fn section_head(
    number: &str,
    title: impl Into<SharedString>,
    right: Option<AnyElement>,
) -> Div {
    div()
        .h(px(40.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(c(TEXT_3))
                .child(number.to_string()),
        )
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(div().flex_1())
        .children(right)
}

/// Small caption text.
pub fn caption(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.0))
        .text_color(c(TEXT_2))
        .child(text.into())
}

/// A key-value readout row (inside a well).
pub fn readout(key: &str, value: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .text_size(px(12.0))
        .child(
            div()
                .w(px(44.0))
                .text_color(c(TEXT_3))
                .child(key.to_string()),
        )
        .child(value)
}

pub fn swatch(colour: u32, round: bool) -> Div {
    div()
        .size(px(12.0))
        .rounded(px(if round { 6.0 } else { 3.0 }))
        .bg(c(colour))
        .flex_none()
}

pub fn icon(name: &'static str) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg")))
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
