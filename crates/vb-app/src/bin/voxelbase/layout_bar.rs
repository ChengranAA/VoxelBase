//! The layout bar in the header (boards LayoutBar / LayoutGlyphs, chosen
//! glyph: thin frames). A glyph draws only how the work area is divided,
//! not what each part shows. At rest only the current layout's glyph sits
//! left of the collaboration Glyph, dim; under the pointer a hairline frame
//! comes up and the other layouts open leftwards from it (card
//! `layout.bar`), so the glyph under the pointer never moves.

use super::*;

/// The glyph's box, in px.
const W: f32 = 26.0;
const H: f32 = 16.0;
/// Space between glyphs when open.
const GAP: f32 = 10.0;

/// How a layout divides the work area: cells as (x, y, w, h) in the
/// glyph's box. The first cell is the large or first view.
fn cells(a: vb_app::Arrangement) -> &'static [(f32, f32, f32, f32)] {
    use vb_app::Arrangement::*;
    match a {
        Quad => &[
            (0.0, 0.0, 12.0, 7.0),
            (14.0, 0.0, 12.0, 7.0),
            (0.0, 9.0, 12.0, 7.0),
            (14.0, 9.0, 12.0, 7.0),
        ],
        Main => &[
            (0.0, 0.0, 16.0, 16.0),
            (18.0, 0.0, 8.0, 4.0),
            (18.0, 6.0, 8.0, 4.0),
            (18.0, 12.0, 8.0, 4.0),
        ],
        Single => &[(0.0, 0.0, 26.0, 16.0)],
        Montage => &[
            (0.0, 0.0, 8.0, 7.0),
            (9.0, 0.0, 8.0, 7.0),
            (18.0, 0.0, 8.0, 7.0),
            (0.0, 9.0, 8.0, 7.0),
            (9.0, 9.0, 8.0, 7.0),
            (18.0, 9.0, 8.0, 7.0),
        ],
        Pair => &[(0.0, 0.0, 12.0, 16.0), (14.0, 0.0, 12.0, 16.0)],
    }
}

/// SUBJECTS (board Volume3D 03): a grid of small equal cells, each with
/// a name bar over it.
const SUBJECTS: &[(f32, f32, f32, f32)] = &[
    (0.0, 2.0, 5.0, 5.0),
    (7.0, 2.0, 5.0, 5.0),
    (14.0, 2.0, 5.0, 5.0),
    (21.0, 2.0, 5.0, 5.0),
    (0.0, 11.0, 5.0, 5.0),
    (7.0, 11.0, 5.0, 5.0),
    (14.0, 11.0, 5.0, 5.0),
    (21.0, 11.0, 5.0, 5.0),
];

/// One glyph: thin rounded frames; the current layout brighter, with the
/// signal dot in its first cell.
fn glyph(a: vb_app::Arrangement, current: bool) -> Div {
    glyph_of(cells(a), current)
}

fn glyph_of(cells: &[(f32, f32, f32, f32)], current: bool) -> Div {
    let ink = if current { 0.8 } else { 0.36 };
    let mut g = div().relative().w(px(W)).h(px(H)).flex_none();
    for &(x, y, w, h) in cells {
        g = g.child(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .border_1()
                .border_color(ui::ca(0xF4F4F4, ink))
                .rounded(px(1.5)),
        );
    }
    if current {
        let (x, y, _, _) = cells[0];
        g = g.child(
            div()
                .absolute()
                .left(px(x + 2.5))
                .top(px(y + 2.5))
                .size(px(3.0))
                .rounded_full()
                .bg(c(ui::LIVE)),
        );
    }
    g
}

impl VoxelBase {
    pub(crate) fn layout_bar(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.layout_bar.eased(self.motion.reduced);
        let current = self.arrangement;
        // SUBJECTS: only once the grid was used; current while shown.
        // Side by side is left from the workspace, not from here (Workspace
        // 03 A): while it shows, the bar offers no other layout.
        let subjects = self
            .viewer
            .subjects
            .as_ref()
            .filter(|s| !s.on_screen().is_empty())
            .map(|s| s.shown);
        let mut bar = ui::hit("layout-bar")
            .flex()
            .items_center()
            .flex_none()
            .h(px(32.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(line(0.12 * p))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if this.layout_bar.set(*over) {
                    cx.notify();
                }
            }));
        if p > 0.0 {
            if subjects == Some(false) {
                bar = bar.child(
                    div()
                        .flex_none()
                        .w(px((W + GAP) * p))
                        .h(px(H))
                        .overflow_hidden()
                        .opacity(p)
                        .child(
                            ui::hit("layout-subjects")
                                .w(px(W))
                                .h(px(H))
                                .cursor_pointer()
                                .opacity(0.8)
                                .hover(|s| s.opacity(1.0))
                                .child(glyph_of(SUBJECTS, false))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.subjects_show(cx);
                                })),
                        ),
                );
            }
            for a in vb_app::Arrangement::ALL
                .into_iter()
                .filter(|a| *a != current && subjects != Some(true))
            {
                bar = bar.child(
                    div()
                        .flex_none()
                        .w(px((W + GAP) * p))
                        .h(px(H))
                        .overflow_hidden()
                        .opacity(p)
                        .child(
                            ui::hit(SharedString::from(format!("layout-{}", a.name())))
                                .w(px(W))
                                .h(px(H))
                                .cursor_pointer()
                                .opacity(0.8)
                                .hover(|s| s.opacity(1.0))
                                .child(glyph(a, false))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.set_arrangement(a, cx);
                                })),
                        ),
                );
            }
        }
        let now = if subjects == Some(true) {
            glyph_of(SUBJECTS, true)
        } else {
            glyph(current, true)
        };
        bar.child(div().opacity(0.6 + 0.4 * p).child(now))
    }
}
