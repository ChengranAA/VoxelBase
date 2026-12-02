//! The right column while a folder is open with no image (board ColumnIdle,
//! second version: ① B + C, the rest by the recommendations, 2026-12-03).
//!
//! Open, it keeps its shape: the info block says the folder (② A) over a
//! crosshair readout left as a skeleton, and every tab is there, the ones
//! that need an image dimmed (COLLAB too, ③ A) and COMPUTE lit. Folded, the
//! rail says the folder's name and how many images, with the running time
//! at its foot. When the first image opens, the tabs light one after
//! another; when the last one closes they dim the other way (④ A).

use super::*;

/// One beat at 96 BPM, in seconds.
const BEAT: f64 = 60.0 / 96.0;
/// How dim a tab that needs an image is.
const DIM_TAB: f32 = 0.3;
/// The tabs while idle, in the order they take with an image.
const IDLE_PAGES: [(u8, &str); 7] = [
    (11, "layers"),
    (2, "tool"),
    (5, "3d"),
    (6, "notes"),
    (4, "collab"),
    (8, "file"),
    (13, "compute"),
];

/// Which way the column is changing, for the tabs' lighting.
#[derive(Default)]
pub(crate) struct Wake {
    /// 0 nothing, 1 the idle column, 2 the column with an image.
    was: u8,
    /// The shell clock when the change began, and whether it is lighting
    /// up (an image opened) or dimming (back to idle).
    run: Option<(f64, bool)>,
}

impl VoxelBase {
    /// A folder open and no image on screen yet (idle, or its first image
    /// loading), with computing on: the column stays. With computing off
    /// no tab is of use without an image, so there is none (ColumnIdle 03).
    pub(crate) fn idle_column(&self) -> bool {
        self.start && self.nav.ws.is_some() && self.compute.settings.enabled
    }

    /// Notice the column changing between idle and an image, and keep the
    /// frames coming while its tabs light or dim.
    pub(crate) fn idle_wake_step(&mut self, window: &mut Window) {
        let now = if self.idle_column() {
            1
        } else if !self.start && !self.viewer.mesh_only {
            2
        } else {
            0
        };
        let w = &mut self.idle_wake;
        if now != w.was {
            w.run = match (w.was, now) {
                _ if self.motion.reduced => None,
                (1, 2) => Some((ui::clock(), true)),
                (2, 1) => Some((ui::clock(), false)),
                _ => None,
            };
            w.was = now;
        }
        if let Some((t0, _)) = w.run {
            let n = IDLE_PAGES.len() as f64;
            if ui::clock() - t0 > BEAT * (1.0 + n / 8.0) {
                w.run = None;
            } else {
                window.request_animation_frame();
            }
        }
    }

    /// How lit tab `i` of the column with an image is while it wakes (1
    /// once it has).
    pub(crate) fn tile_wake(&self, i: usize, page: u8) -> f32 {
        match self.idle_wake.run {
            Some((t0, true)) if page != 13 => {
                let k = ((ui::clock() - t0 - i as f64 * BEAT / 8.0) / BEAT).clamp(0.0, 1.0);
                DIM_TAB + (1.0 - DIM_TAB) * vb_app::ease::SETTLE.at(k) as f32
            }
            _ => 1.0,
        }
    }

    /// The readouts of the column with an image while it wakes: they come
    /// up from the skeleton's 0.4 in one beat.
    pub(crate) fn readouts_wake(&self) -> f32 {
        match self.idle_wake.run {
            Some((t0, true)) => {
                let k = ((ui::clock() - t0) / BEAT).clamp(0.0, 1.0);
                0.4 + 0.6 * vb_app::ease::SETTLE.at(k) as f32
            }
            _ => 1.0,
        }
    }

    /// How dim idle tab `i` is: going back to idle, they dim from the last
    /// to the first.
    fn idle_tile_level(&self, i: usize) -> f32 {
        match self.idle_wake.run {
            Some((t0, false)) => {
                let from_end = IDLE_PAGES.len() - 2 - i.min(IDLE_PAGES.len() - 2);
                let k = ((ui::clock() - t0 - from_end as f64 * BEAT / 8.0) / BEAT).clamp(0.0, 1.0);
                1.0 - (1.0 - DIM_TAB) * vb_app::ease::SETTLE.at(k) as f32
            }
            _ => DIM_TAB,
        }
    }

    /// The column while idle: the folder card over the readout skeleton,
    /// then the tabs.
    pub(crate) fn idle_inspector(&self, cx: &mut Context<Self>) -> Div {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .flex_col()
                    .gap(px(8.0))
                    .child(self.folder_card())
                    .child(self.readout_skeleton())
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .m(px(2.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(line(0.16)),
                    ),
            )
            .child(self.idle_pager(cx))
            .child(div().flex_1())
    }

    /// The folder in the image card's four rows (② A): what it is, its
    /// name, what it holds, where edits go.
    fn folder_card(&self) -> Div {
        let Some(ws) = &self.nav.ws else {
            return div();
        };
        let kind = match &ws.kind {
            vb_app::files::Kind::Bids { .. } => "bids",
            vb_app::files::Kind::Dicom => "dicom",
            vb_app::files::Kind::FreeSurfer => "freesurfer",
            vb_app::files::Kind::Folder => "",
        };
        let images = ws
            .images
            .iter()
            .filter(|e| e.issue().is_none() && e.class.opens())
            .count();
        let holds = if ws.is_bids() {
            let subjects = ws.groups().len();
            if vb_app::i18n::english() {
                format!("{subjects} subjects · {images} images")
            } else {
                format!("{subjects} 个被试 · {images} 张影像")
            }
        } else if vb_app::i18n::english() {
            format!("{images} images")
        } else {
            format!("{images} 张影像")
        };
        let name = ws.title();
        let row = |h: f32, content: Div| {
            div()
                .h(px(h))
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .overflow_hidden()
                .child(content)
        };
        let saves = self.saves_to(ws);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(row(
                16.0,
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(c(TEXT_4))
                    .child(ui::mono("folder", 10.0))
                    .when(!kind.is_empty(), |d| {
                        d.child(ui::mono("·", 10.0)).child(ui::mono(kind, 10.0))
                    }),
            ))
            .child(row(
                22.0,
                ui::probe(div(), ui::Probe::Clip, "idle-card-name")
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(14.0))
                    .text_color(c(TEXT))
                    .child(name.clone())
                    .child(ui::name_fade(c(INK), ui::need_plain(name, ui::SANS, 14.0), 1.0)),
            ))
            .child(row(16.0, ui::mono(holds, 10.0).flex_none().text_color(c(TEXT_2))))
            .child(row(
                16.0,
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::mono("saves to", 10.0).flex_none().text_color(c(TEXT_4)))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_family(ui::MONO)
                            .text_size(px(10.0))
                            .text_color(c(TEXT_2))
                            .child(saves.clone())
                            .child(ui::name_fade(c(INK), ui::need_plain(saves, ui::MONO, 10.0), 1.0)),
                    ),
            ));
        ui::probe(div(), ui::Probe::Region, "idle-readout")
            .flex_none()
            .p(px(16.0))
            .pb(px(10.0))
            .child(body)
    }

    /// Where edits go, as the files panel's foot says it: inside the folder
    /// relative to it, beside it with `../`, else the whole path.
    fn saves_to(&self, ws: &vb_app::files::Workspace) -> String {
        let root_name = || {
            ws.root
                .file_name()
                .map_or_else(|| ".".into(), |n| n.to_string_lossy().to_string())
        };
        let Some(p) = self.save_path.parent() else {
            return format!("{}/", root_name());
        };
        let rel = if let Ok(r) = p.strip_prefix(&ws.root) {
            r.display().to_string()
        } else if let Some(r) = ws.root.parent().and_then(|up| p.strip_prefix(up).ok()) {
            format!("../{}", r.display())
        } else {
            p.display().to_string()
        };
        if rel.is_empty() {
            format!("{}/", root_name())
        } else {
            format!("{rel}/")
        }
    }

    /// The crosshair readout with nothing to read: its keys and a dash
    /// each, at 0.4, so an image's numbers drop into place.
    fn readout_skeleton(&self) -> Div {
        let cell = |k: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(ui::mono(k, 9.0).text_color(c(TEXT_4)))
                .child(ui::dots("-", 18.0).text_color(c(TEXT_4)))
        };
        ui::probe(div(), ui::Probe::Region, "idle-cursor")
            .relative()
            .flex_none()
            .px(px(16.0))
            .pt(px(20.0))
            .pb(px(14.0))
            .opacity(0.4)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(16.0))
                    .right(px(16.0))
                    .h(px(1.0))
                    .bg(line(0.15)),
            )
            .child(
                div()
                    .grid()
                    .grid_cols(3)
                    .gap_x(px(8.0))
                    .child(cell("x"))
                    .child(cell("y"))
                    .child(cell("z")),
            )
    }

    /// Every tab in its place; those that need an image dim and do
    /// nothing, COMPUTE as it always is.
    fn idle_pager(&self, cx: &mut Context<Self>) -> Div {
        let later = self.tr("打开一张影像后可用", "Open an image to use this");
        let reduced = self.motion.reduced;
        ui::glass(8.0)
            .relative()
            .flex_none()
            .p(px(6.0))
            .grid()
            .grid_cols(4)
            .gap(px(2.0))
            .children(IDLE_PAGES.iter().enumerate().map(|(i, &(n, name))| {
                let tile = ui::hit(SharedId(format!("idle-page-{n}")))
                    .relative()
                    .h(px(40.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0));
                if n != 13 {
                    let name_up = name.to_uppercase();
                    return tile
                        .opacity(self.idle_tile_level(i))
                        .child(ui::tracked(name_up.clone(), ui::MONO, 10.0, 0.04).text_color(c(TEXT_4)))
                        .tooltip(move |_, cx| cx.new(|_| ui::Tip(name_up.clone().into(), later.into())).into());
                }
                let k = &self.compute;
                let on = k.open;
                let lit = if on || k.running() { 1.0 } else { 0.0 };
                tile.cursor_pointer()
                    .when(on, |d| d.bg(c(SURFACE)).border_1().border_color(line(0.16)))
                    .when(!on, |d| d.hover(|s| s.bg(line(0.05))))
                    .child(
                        ui::tracked(name.to_uppercase(), ui::MONO, 10.0, 0.04)
                            .text_color(ui::mix(TEXT_4, TEXT, lit)),
                    )
                    .when(k.running() && !on, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(4.0))
                                .right(px(5.0))
                                .child(ui::dot(c(TEXT), 4.0).opacity(if reduced {
                                    1.0
                                } else {
                                    compute_ui::breath()
                                })),
                        )
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_compute(cx)))
            }))
    }

    /// The folded column while idle (ColumnIdle 03): the folder's name,
    /// dim, then how many images, turned like the readings; the running
    /// time keeps the foot.
    pub(crate) fn idle_column_rail(&self, height: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        use vb_app::dots::{DIM, DotField, ON};
        let (name, count) = self.nav.ws.as_ref().map_or((String::new(), 0), |ws| {
            (
                ws.title().to_uppercase(),
                ws.images
                    .iter()
                    .filter(|e| e.issue().is_none() && e.class.opens())
                    .count(),
            )
        });
        let count = count.to_string();
        let field = |text: &str, ink| {
            let rows = ui::turned_rows(&[(text, ink)]);
            let h = rows.len() as f32 * 2.6;
            (ui::field(DotField::rows(&rows)).dot(1.9).gap(0.7), h)
        };
        let (number, number_h) = field(&count, ON);
        let room = height - 20.0 - number_h - 14.0 - self.compute_rail_h();
        // The name gives way from its end; the count never does.
        let mut shown_name: String = name.clone();
        let mut name_part = None;
        while !shown_name.is_empty() {
            let (f, h) = field(&shown_name, DIM);
            if h <= room {
                name_part = Some(f);
                break;
            }
            shown_name.pop();
        }
        div()
            .id("column-rail")
            .size_full()
            .rounded(px(8.0))
            .border_1()
            .border_color(line(0.12))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.0))
            .py(px(10.0))
            .cursor_pointer()
            .children(name_part.map(|f| div().flex_none().child(f)))
            .child(div().flex_none().child(number))
            .children(self.compute_rail_mark())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_column();
                cx.notify();
            }))
    }
}
