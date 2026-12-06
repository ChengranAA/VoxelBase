//! MAP on the LAYERS page (board ColorMaps 01 B, 02, 03, 05 T3 B, T6 A):
//! a segmented row of the map in use and the two used before it, then ⋯,
//! which opens the whole list folded under a thin line (as ThreshMore 05
//! A). The list is grouped by what a map is for, each row a small ramp
//! and its name; pointing at one shows it in the view (R2), a click
//! keeps it. Under the list: REVERSE, BANDS and OPACITY. The word MAP
//! carries a red dot while the look is not the layer's own (R3).

use super::*;
use thresh_more::{ROW_H, SEG_H, fold_rows};
use vb_app::colormaps::Colormaps;
use vb_render::{CustomMap, Family, OverlayMap, Paint};

/// The small ramp of a list row, and its cells.
const RAMP_W: f32 = 120.0;
const RAMP_CELLS: usize = 24;
/// A list row (a map) and a group's caption.
const MAP_H: f32 = 24.0;
const GROUP_H: f32 = 22.0;
/// BANDS: dot 0 is continuous, dot k is k + 1 blocks (2–20).
const BAND_DOTS: usize = 20;
const OPACITY_DOTS: usize = 20;

fn rgb3(c3: [u8; 3]) -> u32 {
    ((c3[0] as u32) << 16) | ((c3[1] as u32) << 8) | c3[2] as u32
}

/// A ramp drawn as cells, `w` wide: a pair's two ramps side by side with
/// a 2 px gap, the negative one mirrored (R1, 01 A).
pub(crate) fn ramp_bar(paint: &Paint, w: f32, h: f32) -> Div {
    let cells = |colours: Vec<[u8; 3]>, w: f32| {
        let n = colours.len().max(1);
        div().flex().w(px(w)).h(px(h)).children(
            colours
                .into_iter()
                .map(move |k| div().w(px(w / n as f32)).h_full().bg(c(rgb3(k)))),
        )
    };
    let bar = match paint.swatch_negative(RAMP_CELLS / 2) {
        Some(mut neg) => {
            neg.reverse();
            let half = (w - 2.0) / 2.0;
            div()
                .flex()
                .gap(px(2.0))
                .child(cells(neg, half))
                .child(cells(paint.swatch(RAMP_CELLS / 2), half))
        }
        None => div().child(cells(paint.swatch(RAMP_CELLS), w)),
    };
    bar.flex_none().rounded(px(1.5)).overflow_hidden()
}

/// A map's name where the row is narrow.
fn short(m: OverlayMap) -> String {
    match m {
        OverlayMap::Viridis => "VIRI".into(),
        m => m.name(),
    }
}

impl VoxelBase {
    /// The map the layer has chosen (not the one being pointed at).
    fn chosen_map(&self) -> Option<OverlayMap> {
        let l = self.current_layer()?;
        Some(self.map_peek.unwrap_or(l.style.map))
    }

    /// Whether the current layer's colours are not as it opened (R3).
    fn map_changed(&self) -> bool {
        let Some(l) = self.current_layer() else {
            return false;
        };
        let d = vb_render::OverlayStyle::default();
        let s = &l.style;
        self.chosen_map() != Some(l.natural_map())
            || s.reverse
            || s.bands != 0
            || s.edges
            || (s.opacity - d.opacity).abs() > 1e-4
    }

    /// Choose `m` for the current layer: kept, first among the recent
    /// ones, the settings file written.
    fn choose_map(&mut self, m: OverlayMap, cx: &mut Context<Self>) {
        self.map_peek = None;
        let i = self.viewer.current_overlay;
        if let Some(l) = self.viewer.overlays.get_mut(i) {
            l.style.map = m;
        }
        self.colormaps.used(m);
        let _ = self.colormaps.save(&Colormaps::file());
        self.changed(cx);
    }

    /// The view goes back to the chosen map if one was being shown.
    pub(crate) fn end_map_peek(&mut self) {
        if let Some(m) = self.map_peek.take() {
            let i = self.viewer.current_overlay;
            if let Some(l) = self.viewer.overlays.get_mut(i) {
                l.style.map = m;
            }
        }
    }

    /// Open or fold the list.
    fn toggle_map_list(&mut self, cx: &mut Context<Self>) {
        self.map_open = !self.map_open;
        self.map_fold.set(self.map_open);
        if !self.map_open {
            self.end_map_peek();
            self.close_map_edit(false, cx);
        }
        self.changed(cx);
    }

    /// MAP: the word (red dot R3) and four segments — the map in use, the
    /// two used last, ⋯ (01 B).
    pub(crate) fn map_row(&self, cx: &mut Context<Self>) -> Div {
        let chosen = self.chosen_map().unwrap_or(OverlayMap::Hot);
        let mut seg = ui::segmented();
        for (k, m) in self.colormaps.offered(chosen).into_iter().enumerate() {
            seg = seg.child(
                ui::segment(SharedString::from(format!("map-{k}")), &short(m), m == chosen)
                    .min_w_0()
                    .overflow_hidden()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.choose_map(m, cx);
                    })),
            );
        }
        seg = seg.child(
            ui::segment("map-more", "⋯", self.map_open)
                .flex_none()
                .w(px(32.0))
                .flex_basis(px(32.0))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_map_list(cx))),
        );
        let word = div()
            .w(px(64.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(ui::mono("map", 10.0).text_color(c(TEXT_4)))
            .when(self.map_changed(), |d| {
                d.child(div().size(px(4.0)).rounded(px(2.0)).flex_none().bg(c(LIVE)))
            });
        div()
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(word)
            .child(seg.flex_1().min_w_0())
    }

    /// The list under ⋯, folding (01 A's list, 03, T3 B, T6 A): None
    /// while folded and still.
    pub(crate) fn map_more(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.map_fold.eased(self.motion.reduced);
        if p <= 0.001 && !self.map_fold.moving() {
            return None;
        }
        let l = self.current_layer()?;
        let style = l.style;
        let chosen = self.chosen_map().unwrap_or(style.map);
        let mut rows: Vec<AnyElement> = Vec::new();
        let group = |t: &'static str| -> AnyElement {
            div()
                .h(px(GROUP_H))
                .pt(px(6.0))
                .pl(px(28.0))
                .flex()
                .items_center()
                .child(ui::caption(t))
                .into_any_element()
        };
        let map_row = |m: OverlayMap, id: String, cx: &mut Context<Self>| -> AnyElement {
            let on = m == chosen && !style.edges;
            let paint = Paint::new(m, style.reverse, style.bands);
            ui::probe_button(div(), id.clone())
                .id(SharedString::from(id))
                .h(px(MAP_H))
                .mx(px(6.0))
                .pl(px(22.0))
                .pr(px(8.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .rounded(px(5.0))
                .cursor_pointer()
                .when(on, |d| d.bg(line(0.08)))
                .hover(|s| s.bg(line(0.05)))
                .child(ramp_bar(&paint, RAMP_W, 6.0))
                .child(
                    ui::mono(m.name(), 10.0)
                        .text_color(if on { c(TEXT) } else { c(TEXT_3) })
                        .whitespace_nowrap(),
                )
                .when(self.colormaps.is_new(m), |d| {
                    d.child(ui::mono("NEW", 9.0).text_color(c(LIVE)))
                })
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    let i = this.viewer.current_overlay;
                    let Some(l) = this.viewer.overlays.get_mut(i) else {
                        return;
                    };
                    if *over {
                        if this.map_peek.is_none() {
                            this.map_peek = Some(l.style.map);
                        }
                        l.style.map = m;
                    } else if this.map_peek.is_some() && l.style.map == m {
                        this.end_map_peek();
                    }
                    this.changed(cx);
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let i = this.viewer.current_overlay;
                    if let Some(l) = this.viewer.overlays.get_mut(i) {
                        l.style.edges = false;
                    }
                    this.choose_map(m, cx);
                    this.map_open = false;
                    this.map_fold.set(false);
                }))
                .into_any_element()
        };
        let families = [
            (Family::Pair, self.tr("成对 · 正负各一条", "Pairs · one ramp each way")),
            (Family::Sequential, self.tr("一条 · 看大小", "One ramp · for size")),
            (Family::Diverging, self.tr("跨零 · 负蓝正红，零是灰", "Across zero · blue, grey, red")),
            (Family::Single, self.tr("一种颜色 · mask、ROI", "One colour · masks, ROIs")),
            (Family::Cyclic, self.tr("一圈 · 相位、角度", "A circle · phase, angle")),
            (Family::Rainbow, self.tr("彩虹 · 不建议", "Rainbow · not advised")),
        ];
        for (f, title) in families {
            rows.push(group(title));
            for m in OverlayMap::BUILT_IN.into_iter().filter(|m| m.family() == f) {
                rows.push(map_row(m, format!("map-list-{}", m.key()), cx));
            }
        }
        // The user's maps (04): each with EDIT at its end; while the
        // editor is open, only the editor.
        rows.push(group(self.tr("我的", "Mine")));
        if self.map_edit.is_none() {
            for k in 0..self.colormaps.maps.len() {
                let m = OverlayMap::Custom(k as u8);
                let edit = ui::probe_button(div(), format!("map-mine-edit-{k}"))
                    .id(SharedString::from(format!("map-mine-edit-{k}")))
                    .absolute()
                    .right(px(20.0))
                    .top(px(4.0))
                    .h(px(16.0))
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .text_color(c(TEXT_4))
                    .hover(|s| s.text_color(c(TEXT)).bg(line(0.08)))
                    .child(ui::mono(self.tr("改", "EDIT"), 9.0))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_map_edit(Some(k), None, cx);
                    }));
                rows.push(
                    div()
                        .relative()
                        .child(map_row(m, format!("map-mine-{k}"), cx))
                        .child(edit)
                        .into_any_element(),
                );
            }
        }
        rows.extend(self.map_mine_rows(cx));
        // EDGES (T6 A): the layer drawn as its one-pixel edge.
        rows.push(group(self.tr("边 · 查对齐", "Edges · check alignment")));
        let edges = style.edges;
        rows.push(
            ui::probe_button(div(), "map-edges")
                .id("map-edges")
                .h(px(MAP_H))
                .mx(px(6.0))
                .pl(px(22.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .rounded(px(5.0))
                .cursor_pointer()
                .when(edges, |d| d.bg(line(0.08)))
                .hover(|s| s.bg(line(0.05)))
                .child(
                    div()
                        .w(px(RAMP_W))
                        .h(px(6.0))
                        .flex_none()
                        .border_1()
                        .border_color(c(rgb3(Paint::new(chosen, false, 0).rgb(1.0, 1.0, 1.0)))),
                )
                .child(
                    ui::mono("EDGES", 10.0).text_color(if edges { c(TEXT) } else { c(TEXT_3) }),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.end_map_peek();
                    let i = this.viewer.current_overlay;
                    let mut to = None;
                    if let Some(l) = this.viewer.overlays.get_mut(i) {
                        l.style.edges = !l.style.edges;
                        if l.style.edges && l.style.map.family() != Family::Single {
                            to = Some(OverlayMap::Signal);
                        }
                    }
                    match to {
                        Some(m) => this.choose_map(m, cx),
                        None => this.changed(cx),
                    }
                }))
                .into_any_element(),
        );
        // REVERSE, BANDS (03) and OPACITY (T3 B).
        let row = |name: &'static str, marked: bool, control: AnyElement| -> AnyElement {
            div()
                .relative()
                .mt(px(if name == "reverse" { 6.0 } else { 0.0 }))
                .h(px(ROW_H))
                .flex()
                .items_center()
                .gap(px(8.0))
                .pl(px(28.0))
                .pr(px(14.0))
                .when(marked, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(8.0))
                            .top(px(ROW_H / 2.0 - 2.0))
                            .size(px(4.0))
                            .rounded(px(2.0))
                            .bg(c(LIVE)),
                    )
                })
                .child(ui::caption(name).w(px(50.0)).flex_none())
                .child(control)
                .into_any_element()
        };
        let set_reverse = |on: bool| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                let i = this.viewer.current_overlay;
                if let Some(l) = this.viewer.overlays.get_mut(i) {
                    l.style.reverse = on;
                }
                this.changed(cx);
            })
        };
        let reverse = ui::segmented()
            .h(px(SEG_H))
            .p(px(2.0))
            .flex_1()
            .child(
                ui::segment("map-rev-0", "OFF", !style.reverse)
                    .text_size(px(10.0))
                    .on_click(set_reverse(false)),
            )
            .child(
                ui::segment("map-rev-1", "ON", style.reverse)
                    .text_size(px(10.0))
                    .on_click(set_reverse(true)),
            );
        rows.push(row("reverse", style.reverse, reverse.into_any_element()));
        let bands = style.bands;
        let band_text = |k: usize| if k == 0 { "CONT".to_string() } else { format!("{}", k + 1) };
        let strip = self.scrub(
            view3d_ui::Strip {
                id: "map-bands".into(),
                n: BAND_DOTS,
                at: Some(if bands == 0 { 0 } else { (bands as usize - 1).min(BAND_DOTS - 1) }),
                mark: None,
                follows: false,
                red: false,
                after: false,
                dot: 3.5,
                w: view3d_ui::STRIP_W,
                figure_w: view3d_ui::FIGURE_W,
                edit: None,
            },
            if bands == 0 { "CONT".into() } else { format!("{bands}") },
            band_text,
            None,
            |v, k, twice| {
                let i = v.current_overlay;
                if let Some(l) = v.overlays.get_mut(i) {
                    l.style.bands = if twice || k == 0 { 0 } else { (k + 1) as u8 };
                }
            },
            cx,
        );
        rows.push(row("bands", bands != 0, strip.into_any_element()));
        let o = style.opacity;
        let default_o = vb_render::OverlayStyle::default().opacity;
        let value = |i: usize| (i + 1) as f32 / OPACITY_DOTS as f32;
        let strip = self.scrub(
            view3d_ui::Strip {
                id: "map-opacity".into(),
                n: OPACITY_DOTS,
                at: Some(((o * OPACITY_DOTS as f32).round() as usize).clamp(1, OPACITY_DOTS) - 1),
                mark: None,
                follows: false,
                red: false,
                after: false,
                dot: 3.5,
                w: view3d_ui::STRIP_W,
                figure_w: view3d_ui::FIGURE_W,
                edit: None,
            },
            format!("{:.0}", o * 100.0),
            move |i| format!("{:.0}", value(i) * 100.0),
            Some("%"),
            move |v, i, twice| {
                let k = v.current_overlay;
                if let Some(l) = v.overlays.get_mut(k) {
                    l.style.opacity = if twice { default_o } else { value(i) };
                }
            },
            cx,
        );
        rows.push(row(
            "opacity",
            (o - default_o).abs() > 1e-4,
            strip.into_any_element(),
        ));
        Some(fold_rows(p, rows, &self.map_heights, self.map_fold.moving()))
    }

    /// Under the user's maps: + NEW and + FROM FILE, or the editor (04 A,
    /// C): NAME, the ramp over its stops (+ − to add or drop one), the
    /// chosen stop's colour from our palette or typed as #hex, FOR, and
    /// ESC / ↵ (and DELETE for a map that exists).
    fn map_mine_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hit = |id: &'static str, word: &'static str| {
            ui::probe_button(div(), id)
                .id(id)
                .h(px(20.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .rounded(px(4.0))
                .cursor_pointer()
                .text_color(c(TEXT_3))
                .hover(|s| s.text_color(c(TEXT)).bg(line(0.06)))
                .child(ui::mono(word, 10.0).whitespace_nowrap())
        };
        let Some(e) = self.map_edit.as_ref() else {
            return vec![
                div()
                    .h(px(MAP_H))
                    .pl(px(24.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(hit("map-new", self.tr("+ 新建", "+ NEW")).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| this.open_map_edit(None, None, cx),
                    )))
                    .child(hit("map-file", self.tr("+ 从文件", "+ FROM FILE")).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.map_from_file(cx)),
                    ))
                    .into_any_element(),
            ];
        };
        let mut rows = Vec::new();
        let row = |name: &'static str, control: AnyElement| -> AnyElement {
            div()
                .min_h(px(ROW_H))
                .flex()
                .items_center()
                .gap(px(8.0))
                .pl(px(28.0))
                .pr(px(14.0))
                .child(ui::caption(name).w(px(50.0)).flex_none())
                .child(control)
                .into_any_element()
        };
        // NAME, typed where it is.
        let shown = div().child(ui::mono(e.name.to_uppercase(), 11.0).text_color(c(TEXT)));
        rows.push(row(
            "name",
            div()
                .flex()
                .child(self.num_column(thresh_more::NumField::MapName, shown, e.name.clone(), None, cx))
                .into_any_element(),
        ));
        rows.extend(self.num_hint(&[thresh_more::NumField::MapName]).map(|d| d.into_any_element()));
        // The ramp, its stops under it: a click chooses one.
        let paint = Paint::new(self.map_edit_map(), false, 0);
        let n = e.stops.len();
        let pitch = if n > 1 { RAMP_W / (n - 1) as f32 } else { 0.0 };
        let mut stops = div().relative().w(px(RAMP_W)).h(px(12.0));
        for (k, st) in e.stops.iter().enumerate() {
            let on = k == e.sel;
            stops = stops.child(
                ui::probe_button(div(), format!("map-stop-{k}"))
                    .id(SharedString::from(format!("map-stop-{k}")))
                    .absolute()
                    .left(px(pitch * k as f32 - 5.0))
                    .top(px(1.0))
                    .size(px(10.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .bg(c(rgb3(*st)))
                    .border_2()
                    .border_color(if on { c(LIVE) } else { line(0.3) })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(e) = this.map_edit.as_mut() {
                            e.sel = k;
                        }
                        this.num_edit = None;
                        this.changed(cx);
                    })),
            );
        }
        let can_add = n < EDIT_STOPS;
        let can_drop = n > 2;
        let plus_minus = |id: &'static str, word: &'static str, on: bool, d: i32| {
            let h = hit(id, word);
            if on {
                h.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.map_edit_stops(d);
                    this.changed(cx);
                }))
            } else {
                h.opacity(0.3).cursor_default()
            }
        };
        rows.push(
            div()
                .h(px(34.0))
                .pl(px(86.0))
                .pr(px(14.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(ramp_bar(&paint, RAMP_W, 8.0))
                        .child(stops),
                )
                .child(plus_minus("map-stop-add", "+", can_add, 1))
                .child(plus_minus("map-stop-drop", "−", can_drop, -1))
                .into_any_element(),
        );
        // The chosen stop's colour: our palette, or #hex.
        let mut swatches = div().flex().flex_none().items_center().gap(px(3.0));
        for (k, col) in EDIT_PALETTE.into_iter().enumerate() {
            swatches = swatches.child(
                ui::probe_button(div(), format!("map-col-{k}"))
                    .id(SharedString::from(format!("map-col-{k}")))
                    .size(px(10.0))
                    .rounded(px(2.0))
                    .cursor_pointer()
                    .bg(c(col))
                    .border_1()
                    .border_color(line(0.2))
                    .hover(|s| s.border_color(c(TEXT)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.map_edit_colour([(col >> 16) as u8, (col >> 8) as u8, col as u8]);
                        this.num_edit = None;
                        this.changed(cx);
                    })),
            );
        }
        let hex = self.map_edit_text(thresh_more::NumField::MapHex);
        let shown = div().child(ui::mono(hex.clone(), 10.0).text_color(c(TEXT_2)));
        let stop_word = format!("{} {}", self.tr("点", "STOP"), e.sel + 1);
        rows.push(
            div()
                .min_h(px(ROW_H))
                .flex()
                .items_center()
                .gap(px(8.0))
                .pl(px(28.0))
                .pr(px(14.0))
                .child(ui::caption(stop_word).w(px(50.0)).flex_none())
                .child(swatches)
                .child(div().flex_1())
                .child(self.num_column(thresh_more::NumField::MapHex, shown, hex, None, cx))
                .into_any_element(),
        );
        rows.extend(self.num_hint(&[thresh_more::NumField::MapHex]).map(|d| d.into_any_element()));
        // FOR: how the map is used (02).
        let fam = e.family;
        let mut seg = ui::segmented().h(px(SEG_H)).p(px(2.0)).flex_1();
        for (k, (f, word)) in [
            (Family::Pair, self.tr("成对", "PAIR")),
            (Family::Sequential, self.tr("一条", "ONE")),
            (Family::Diverging, self.tr("跨零", "ZERO")),
            (Family::Cyclic, self.tr("一圈", "CIRCLE")),
        ]
        .into_iter()
        .enumerate()
        {
            seg = seg.child(
                ui::segment(SharedString::from(format!("map-for-{k}")), word, fam == f)
                    .text_size(px(10.0))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(e) = this.map_edit.as_mut() {
                            e.family = f;
                        }
                        this.map_edit_show();
                        this.changed(cx);
                    })),
            );
        }
        rows.push(row("for", seg.into_any_element()));
        // ESC / ↵, and DELETE for a map that exists (R6).
        let existing = e.of.is_some();
        rows.push(
            div()
                .h(px(ROW_H))
                .pl(px(80.0))
                .pr(px(14.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(hit("map-edit-esc", self.tr("ESC 不要", "ESC DISCARD")).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.close_map_edit(false, cx)),
                ))
                .child(hit("map-edit-save", self.tr("↵ 存", "↵ SAVE")).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| this.close_map_edit(true, cx),
                )))
                .when(existing, |d| {
                    d.child(div().flex_1()).child(
                        hit("map-edit-delete", self.tr("删掉", "DELETE")).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| this.delete_edited_map(cx),
                        )),
                    )
                })
                .into_any_element(),
        );
        rows
    }

    /// The map the editor shows: the draft's place in the registry.
    fn map_edit_map(&self) -> OverlayMap {
        let i = match self.map_edit.as_ref().and_then(|e| e.of) {
            Some(i) => i,
            None => self.colormaps.maps.len(),
        };
        OverlayMap::Custom(i as u8)
    }

    /// Put the draft in the registry and on the current layer, so the
    /// view shows it while it is made (04 A).
    fn map_edit_show(&mut self) {
        let Some(e) = self.map_edit.as_ref() else {
            return;
        };
        let draft = CustomMap {
            name: e.name.clone(),
            family: e.family,
            stops: e.stops.clone(),
        };
        let mut maps = self.colormaps.maps.clone();
        match e.of {
            Some(i) if i < maps.len() => maps[i] = draft,
            _ => maps.push(draft),
        }
        vb_render::set_custom_maps(maps);
        let m = self.map_edit_map();
        let i = self.viewer.current_overlay;
        if let Some(l) = self.viewer.overlays.get_mut(i) {
            l.style.map = m;
            l.style.edges = false;
        }
    }

    /// Open the editor: on the user's map `of`, on a file's map `from`,
    /// or on a new one.
    pub(crate) fn open_map_edit(&mut self, of: Option<usize>, from: Option<CustomMap>, cx: &mut Context<Self>) {
        self.end_map_peek();
        let was = self.current_layer().map_or(OverlayMap::Hot, |l| l.style.map);
        let base = match (of.and_then(|i| self.colormaps.maps.get(i).cloned()), from) {
            (Some(m), _) | (None, Some(m)) => m,
            (None, None) => CustomMap {
                name: self.colormaps.free_name("my-map"),
                family: Family::Sequential,
                stops: vec![[10, 30, 40], [58, 161, 126], [231, 247, 200]],
            },
        };
        self.map_edit = Some(MapEdit {
            name: base.name,
            stops: base.stops,
            sel: 0,
            family: base.family,
            of,
            was,
        });
        self.num_edit = None;
        self.map_edit_show();
        self.changed(cx);
    }

    /// Leave the editor, keeping the map (`save`) or not.
    pub(crate) fn close_map_edit(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(e) = self.map_edit.take() else {
            return;
        };
        self.num_edit = None;
        let i = self.viewer.current_overlay;
        if !save {
            vb_render::set_custom_maps(self.colormaps.maps.clone());
            if let Some(l) = self.viewer.overlays.get_mut(i) {
                l.style.map = e.was;
            }
            self.changed(cx);
            return;
        }
        let name = match e.of {
            Some(k) if self.colormaps.maps.get(k).is_some_and(|m| m.name.eq_ignore_ascii_case(&e.name)) => e.name,
            _ if self.colormaps.maps.iter().any(|m| m.name.eq_ignore_ascii_case(&e.name)) => {
                self.colormaps.free_name(&e.name)
            }
            _ => e.name,
        };
        let map = CustomMap {
            name,
            family: e.family,
            stops: e.stops,
        };
        let k = match e.of {
            Some(k) if k < self.colormaps.maps.len() => {
                self.colormaps.maps[k] = map;
                vb_render::set_custom_maps(self.colormaps.maps.clone());
                k
            }
            _ => self.colormaps.put(map),
        };
        self.choose_map(OverlayMap::Custom(k as u8), cx);
    }

    /// Delete the map being edited (R6): layers using it go back to HOT,
    /// and a toast says so.
    fn delete_edited_map(&mut self, cx: &mut Context<Self>) {
        let Some(k) = self.map_edit.take().and_then(|e| e.of) else {
            return;
        };
        self.num_edit = None;
        self.delete_map(k, cx);
    }

    /// Delete my map `k`: layers using it go back to HOT, and a toast says
    /// how many. Returns that number.
    pub(crate) fn delete_map(&mut self, k: usize, cx: &mut Context<Self>) -> usize {
        let Some(gone) = self.colormaps.remove(k) else {
            return 0;
        };
        let _ = self.colormaps.save(&Colormaps::file());
        let mut hit = 0;
        for l in &mut self.viewer.overlays {
            let mut fix = |m: &mut OverlayMap| match *m {
                OverlayMap::Custom(j) if j as usize == k => {
                    *m = OverlayMap::Hot;
                    hit += 1;
                }
                OverlayMap::Custom(j) if j as usize > k => *m = OverlayMap::Custom(j - 1),
                _ => {}
            };
            fix(&mut l.style.map);
            if let Some(on) = l.on.as_deref_mut() {
                fix(&mut on.style.map);
            }
        }
        let name = gone.name.to_uppercase();
        let text = if vb_app::i18n::english() {
            format!("Deleted {name}; {hit} layer(s) back to HOT")
        } else {
            format!("已删掉 {name}，{hit} 层回到 HOT")
        };
        self.show_toast(text, true, cx);
        self.changed(cx);
        hit
    }

    /// Add (`d` > 0, after the chosen stop) or drop the chosen stop.
    fn map_edit_stops(&mut self, d: i32) {
        let Some(e) = self.map_edit.as_mut() else {
            return;
        };
        if d > 0 && e.stops.len() < EDIT_STOPS {
            let a = e.stops[e.sel];
            let b = e.stops.get(e.sel + 1).copied().unwrap_or(a);
            let mid = [0, 1, 2].map(|i| ((a[i] as u16 + b[i] as u16) / 2) as u8);
            e.stops.insert(e.sel + 1, mid);
            e.sel += 1;
        } else if d < 0 && e.stops.len() > 2 {
            e.stops.remove(e.sel);
            e.sel = e.sel.min(e.stops.len() - 1);
        }
        self.num_edit = None;
        self.map_edit_show();
    }

    /// The chosen stop becomes `rgb`.
    fn map_edit_colour(&mut self, rgb: [u8; 3]) {
        if let Some(e) = self.map_edit.as_mut()
            && let Some(s) = e.stops.get_mut(e.sel)
        {
            *s = rgb;
        }
        self.map_edit_show();
    }

    /// The editor's name or chosen stop as a field starts.
    pub(crate) fn map_edit_text(&self, f: thresh_more::NumField) -> String {
        let Some(e) = self.map_edit.as_ref() else {
            return String::new();
        };
        match f {
            thresh_more::NumField::MapName => e.name.clone(),
            _ => e
                .stops
                .get(e.sel)
                .map(|s| format!("#{:02X}{:02X}{:02X}", s[0], s[1], s[2]))
                .unwrap_or_default(),
        }
    }

    /// Take a typed name or #hex; false when it cannot be read.
    pub(crate) fn map_edit_take(&mut self, f: thresh_more::NumField, text: &str) -> bool {
        match f {
            thresh_more::NumField::MapName => {
                let t = text.trim();
                if t.is_empty() {
                    return false;
                }
                if let Some(e) = self.map_edit.as_mut() {
                    e.name = t.to_lowercase();
                }
                self.map_edit_show();
                true
            }
            _ => match parse_hex(text) {
                Some(rgb) => {
                    self.map_edit_colour(rgb);
                    true
                }
                None => false,
            },
        }
    }

    /// Esc and ↵ while the editor is open and nothing is typed.
    pub(crate) fn map_edit_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.map_edit.is_none() || self.num_edit.is_some() {
            return false;
        }
        match e.keystroke.key.as_str() {
            "escape" => self.close_map_edit(false, cx),
            "enter" => self.close_map_edit(true, cx),
            _ => return false,
        }
        true
    }

    /// FROM FILE (04 B → C): a colour map file read into the editor; a
    /// file that cannot be read says why.
    fn map_from_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.tr("读一条色带", "Read a colour map").into()),
        });
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                match vb_app::colormaps::from_file(&path, &this.colormaps) {
                    Ok(m) => this.open_map_edit(None, Some(m), cx),
                    Err(e) => {
                        let text = if vb_app::i18n::english() {
                            format!("Cannot read this colour map: {e}")
                        } else {
                            format!("读不了这条色带：{e}")
                        };
                        this.show_toast(text, false, cx);
                    }
                }
            });
        })
        .detach();
    }
}

/// The colour map being made (board ColorMaps 04 A).
pub(crate) struct MapEdit {
    pub name: String,
    pub stops: Vec<[u8; 3]>,
    /// The chosen stop.
    pub sel: usize,
    pub family: Family,
    /// The user's map being changed; None: a new one.
    pub of: Option<usize>,
    /// The layer's map before the editor opened (ESC goes back to it).
    pub was: OverlayMap,
}

/// Stops a hand-made map has at most (a file's may have more).
const EDIT_STOPS: usize = 5;

/// The colours a stop can take with a click: blacks to white, our red,
/// signal yellow, and a few hues.
const EDIT_PALETTE: [u32; 10] = [
    0x000000, 0x0A1E28, 0x8A8A8A, 0xFFFFFF, LIVE, ui::SIGNAL, 0x3AA17E, 0xE7F7C8, 0x2F6DB5, 0x7B4FB8,
];

/// `#RRGGBB` (or `RRGGBB`, `#RGB`) as a colour.
pub(crate) fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let t = text.trim().trim_start_matches('#');
    let t: String = match t.len() {
        3 => t.chars().flat_map(|c| [c, c]).collect(),
        6 => t.to_string(),
        _ => return None,
    };
    let v = u32::from_str_radix(&t, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}
