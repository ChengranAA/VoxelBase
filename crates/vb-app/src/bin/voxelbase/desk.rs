//! The desk (boards FilesFlow 07–11, FilesPicks P4 A, P4′ A, P5 A): what
//! is on screen. Several images side by side are the subjects grid
//! (`viewer.subjects`): ⌘-click in the list puts a file on the desk or
//! takes it off. At the top of the FILES drawer, ON SCREEN is a small map
//! of the desk: a block per item, laid out as the views are, each with a
//! dot mark of two letters that tell it from the others. A click on a
//! block (or a cell's name) makes it the focus, the image the inspector
//! edits; a double click on a block, a cell or its name shows that item
//! alone in four views (2×2), Esc or another double click goes back.

use super::*;
use vb_app::files::Entry;
use vb_app::subjects::{Cell, Subjects};

/// The mark: a 15 × 11 field at a 5 px pitch (P4′ A).
const MARK_COLS: usize = 15;
const MARK_ROWS: usize = 11;
/// Blocks across the drawer before they wrap, and a block's width (the
/// mark, 73 px, in its frame).
const DESK_COLS: usize = 3;
const BLOCK_W: f32 = 83.0;
/// The mark's height in its frame (11 dots of 3 at a gap of 2, padding 4).
const MARK_H: f32 = 53.0;
/// The marks breathe at four frames a second: slow enough to cost
/// nothing, smooth for changes that take seconds.
const BREATH_FRAME: std::time::Duration = std::time::Duration::from_millis(250);
/// The picked bar's ground, a step above the drawer.
const PICK_GROUND: u32 = 0x1B1B1B;

impl VoxelBase {
    /// Show cell `i` alone in four views (P5 A): it becomes the open
    /// image, the grid steps aside until Esc or another double click.
    pub(crate) fn desk_enter(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(path) = self
            .viewer
            .subjects
            .as_ref()
            .and_then(|s| s.cells.get(i))
            .map(|c| c.path.clone())
        else {
            return;
        };
        if self.image_path.as_deref() != Some(path.as_path()) {
            self.request_open(path, nav::SegChoice::Default, cx);
        }
        let shown = self.viewer.subjects.as_ref().is_some_and(|s| s.shown);
        // Another layout leaves the grid (set_arrangement); already 2×2,
        // leave it here.
        self.set_arrangement(vb_app::Arrangement::Quad, cx);
        self.subjects_leave();
        self.desk_in = shown;
        cx.notify();
    }

    /// Back to side by side from an item shown alone. Returns whether it
    /// did.
    pub(crate) fn desk_back(&mut self, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.desk_in) {
            return false;
        }
        if self.viewer.subjects.as_ref().is_some_and(|s| !s.shown) {
            self.subjects_show(cx);
            return true;
        }
        false
    }

    /// Make cell `i` the focus: the open image (the inspector edits it).
    pub(crate) fn desk_focus(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(path) = self
            .viewer
            .subjects
            .as_ref()
            .and_then(|s| s.cells.get(i))
            .map(|c| c.path.clone())
        else {
            return;
        };
        if self.image_path.as_deref() != Some(path.as_path()) {
            self.request_open(path, nav::SegChoice::Default, cx);
        }
    }

    /// Take cell `i` off the desk (the file stays). One item left is the
    /// ordinary view again.
    pub(crate) fn desk_take_off(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.viewer.subjects {
            s.remove(i);
            if s.cells.len() < 2 {
                self.viewer.subjects = None;
                self.desk_in = false;
            }
        }
        self.dirty = true;
        self.surface_dirty = true;
        cx.notify();
    }

    /// ON SCREEN (P4 A): the desk's map, when more than one item is on it
    /// or while files are dragged (then with a slot to drop them on,
    /// DeskAdd 02 B). It arrives growing open, each block's dots spreading
    /// from its centre and its letters lighting last.
    pub(crate) fn desk_map(&self, cx: &mut Context<Self>) -> Option<Div> {
        let dragging = cx.has_active_drag();
        let items: Vec<(PathBuf, bool)> = match &self.viewer.subjects {
            Some(s) if !s.cells.is_empty() => {
                s.cells.iter().map(|c| (c.path.clone(), c.loading())).collect()
            }
            _ => self.image_path.iter().map(|p| (p.clone(), false)).collect(),
        };
        if items.len() < 2 && !dragging {
            return None;
        }
        let shown = self.viewer.subjects.as_ref().is_none_or(|s| s.shown);
        let names: Vec<String> = items.iter().map(|(p, _)| stem_of(p)).collect();
        let marks = tokens(&names);
        let focus = items
            .iter()
            .position(|(p, _)| self.image_path.as_deref() == Some(p.as_path()));
        // What the views show now, in grey (P5 A).
        // Side by side is what it shows anyway: only 2×2 says so (user
        // 2026-12-02).
        let now = if items.len() < 2 || shown {
            String::new()
        } else {
            format!(
                "2×2 · {}",
                focus.map_or_else(String::new, |f| names[f].clone())
            )
        };
        let beat = vb_app::rhythm::TEMPO.beat();
        let motion = self.motion.transitions();
        let breath = (motion && self.motion.ambient).then(breath_clock);
        let mut grid = div().flex().flex_wrap().gap(px(10.0));
        for (i, (path, loading)) in items.iter().enumerate() {
            let on = focus == Some(i);
            let token = &marks[i];
            let seed = vb_app::dots::seed_of(&path.to_string_lossy());
            // Arriving: a quarter beat apart when several come at once.
            let arrive = self
                .nav
                .desk_arrivals
                .get(path)
                .filter(|_| motion)
                .map(|t| {
                    let order = items[..i]
                        .iter()
                        .filter(|(q, _)| self.nav.desk_arrivals.get(q) == Some(t))
                        .count();
                    let x = (t.elapsed().as_secs_f64() - order as f64 * beat / 4.0) / (1.5 * beat);
                    vb_app::ease::SETTLE.at(x.clamp(0.0, 1.0)) as f32
                })
                .filter(|p| *p < 1.0);
            let from = path.parent().map(super::nav::short_path).unwrap_or_default();
            let mut face = mark(token, seed, on, *loading, breath, arrive);
            if arrive.is_some() {
                face = face.animate();
            }
            let block = ui::hit(SharedString::from(format!("desk-{i}")))
                .group(SharedString::from(format!("desk-{i}")))
                .relative()
                .w(px(BLOCK_W))
                .flex()
                .flex_col()
                .gap(px(5.0))
                .cursor_pointer()
                .child(
                    div()
                        .p(px(4.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(if on { ca(TEXT, 0.85) } else { line(0.10) })
                        .child(face),
                )
                // A definite width, so the wrapped name is measured at the
                // width it is drawn at (not one piece a line).
                .child(
                    div()
                        .w(px(BLOCK_W))
                        .text_color(c_(if on { TEXT } else { TEXT_3 }))
                        .opacity(arrive.unwrap_or(1.0))
                        .child(super::nav::wrapped(&names[i], 10.0).w(px(BLOCK_W))),
                )
                .tooltip(move |_, cx| cx.new(|_| ui::Tip(from.clone().into(), "".into())).into());
            // Only items on the desk come off it or take the focus there.
            let block = if self.viewer.subjects.is_some() {
                block
                    // × on hover takes it off the desk.
                    .child(
                        ui::hit(SharedString::from(format!("desk-off-{i}")))
                            .absolute()
                            .top(px(-6.0))
                            .right(px(-6.0))
                            .size(px(16.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.0))
                            .bg(c_(SURFACE))
                            .border_1()
                            .border_color(line(0.16))
                            .opacity(0.0)
                            .group_hover(SharedString::from(format!("desk-{i}")), |st| {
                                st.opacity(1.0)
                            })
                            .child(ui::mono("×", 10.0).text_color(c_(TEXT_2)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.desk_take_off(i, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        if ev.click_count() >= 2 {
                            if !this.desk_back(cx) {
                                this.desk_enter(i, cx);
                            }
                        } else {
                            this.desk_focus(i, cx);
                        }
                    }))
            } else {
                block
            };
            grid = grid.child(block);
        }
        // While dragging: where the files go.
        if dragging {
            grid = grid.child(
                div()
                    .id("desk-slot")
                    .w(px(BLOCK_W))
                    .h(px(MARK_H + 10.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .border_1()
                    .border_dashed()
                    .border_color(line(0.30))
                    .child(ui::mono("+", 14.0).text_color(c_(TEXT_3)))
                    .drag_over::<DragFiles>(|st, _, _, _| {
                        st.bg(line(0.08)).border_color(ca(TEXT, 0.8))
                    }),
            );
        }
        let body = div()
            .id("desk-map")
            .flex_none()
            .px(px(14.0))
            .pt(px(10.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .border_b_1()
            .border_color(line(0.08))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(ui::mono("workspace", 10.0).text_color(c_(TEXT_3)))
                    .child(div().flex_1())
                    .child(ui::mono(now, 9.0).text_color(c_(TEXT_4))),
            )
            .child(grid.max_w(px(BLOCK_W * DESK_COLS as f32 + 10.0 * (DESK_COLS - 1) as f32)))
            .drag_over::<DragFiles>(|st, _, _, _| st.bg(line(0.03)))
            .on_drop(cx.listener(|this, d: &DragFiles, _, cx| {
                this.desk_put(d.0.clone(), Put::Add, cx);
            }));
        // The map arrives growing open (SETTLE over a beat), then is
        // drawn at its own height.
        let grow = self
            .nav
            .desk_since
            .filter(|_| motion)
            .map(|t| vb_app::ease::SETTLE.at((t.elapsed().as_secs_f64() / beat).clamp(0.0, 1.0)) as f32)
            .filter(|p| *p < 1.0);
        Some(match grow {
            Some(p) => {
                let n = items.len() + usize::from(dragging);
                let rows = n.div_ceil(DESK_COLS);
                let lines = names.iter().map(|n| n.chars().count().div_ceil(13)).max().unwrap_or(1);
                let block_h = MARK_H + 10.0 + 5.0 + lines as f32 * 14.0;
                let full = 10.0 + 14.0 + 10.0 + rows as f32 * block_h + (rows - 1) as f32 * 10.0 + 13.0;
                div()
                    .flex_none()
                    .h(px(full * p))
                    .overflow_hidden()
                    .opacity(p)
                    .child(body)
            }
            None => div().flex_none().child(body),
        })
    }

    /// Follow the desk as drawn: when each item came on it, when the map
    /// came into view; keep the marks breathing (DeskAdd 01 A) with a
    /// slow redraw while the map shows, the window is in front and motion
    /// is allowed. Called from render.
    pub(crate) fn desk_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = match &self.viewer.subjects {
            Some(s) => s.cells.iter().map(|c| c.path.clone()).collect(),
            None => Vec::new(),
        };
        let now = super::clock::Instant::now();
        // The first time the desk forms, every item arrives together; the
        // open image was already on screen, so it does too (it gets its
        // mark).
        for p in &paths {
            if !self.nav.desk_seen.contains(p) {
                self.nav.desk_arrivals.insert(p.clone(), now);
            }
        }
        self.nav.desk_arrivals.retain(|p, _| paths.contains(p));
        self.nav.desk_seen = paths;
        let shown = self.nav.open && (self.nav.desk_seen.len() >= 2 || cx.has_active_drag());
        if shown && !self.nav.desk_map_shown {
            self.nav.desk_since = Some(now);
        }
        if !shown {
            self.nav.desk_since = None;
        }
        self.nav.desk_map_shown = shown;
        if !self.motion.transitions() {
            return;
        }
        let beat = vb_app::rhythm::TEMPO.beat();
        let arriving = self
            .nav
            .desk_since
            .is_some_and(|t| t.elapsed().as_secs_f64() < beat)
            || self
                .nav
                .desk_arrivals
                .values()
                .any(|t| t.elapsed().as_secs_f64() < 3.0 * beat);
        if shown && arriving {
            window.request_animation_frame();
        }
        if shown && self.motion.ambient && window.is_window_active() && !self.nav.desk_tick {
            self.nav.desk_tick = true;
            cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
                cx.background_executor().timer(BREATH_FRAME).await;
                let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                    this.nav.desk_tick = false;
                    cx.notify();
                });
            })
            .detach();
        }
    }

    // Picks (DeskAdd 02 A) ----------------------------------------------

    /// ⌘ click: pick the row or let it go.
    pub(crate) fn pick_toggle(&mut self, path: &std::path::Path) {
        match self.nav.picked.iter().position(|p| p == path) {
            Some(k) => {
                self.nav.picked.remove(k);
            }
            None => self.nav.picked.push(path.to_path_buf()),
        }
        self.nav.pick_anchor = Some(path.to_path_buf());
    }

    /// ⇧ click: pick every row from the last picked (or the open one) to
    /// this one, in the order drawn.
    pub(crate) fn pick_range(&mut self, path: &std::path::Path) {
        let Some(ws) = self.nav.ws.as_ref() else {
            return;
        };
        let order: Vec<PathBuf> = self
            .visible_in(ws)
            .into_iter()
            .map(|i| &ws.images[i])
            .filter(|e| puttable(e))
            .map(|e| e.path.clone())
            .collect();
        let anchor = self.nav.pick_anchor.clone().or_else(|| self.image_path.clone());
        let at = |p: &std::path::Path| order.iter().position(|q| q == p);
        match (anchor.as_deref().and_then(at), at(path)) {
            (Some(a), Some(b)) => {
                for p in &order[a.min(b)..=a.max(b)] {
                    if !self.nav.picked.contains(p) {
                        self.nav.picked.push(p.clone());
                    }
                }
            }
            _ => self.pick_toggle(path),
        }
    }

    /// ⌘A in the list: pick every image the filter shows.
    pub(crate) fn pick_all(&mut self) {
        let Some(ws) = self.nav.ws.as_ref() else {
            return;
        };
        self.nav.picked = self
            .visible_in(ws)
            .into_iter()
            .map(|i| &ws.images[i])
            .filter(|e| puttable(e))
            .map(|e| e.path.clone())
            .collect();
    }

    pub(crate) fn pick_clear(&mut self) {
        self.nav.picked.clear();
        self.nav.pick_anchor = None;
    }

    /// ↵ or the bar's button: on screen go the picks, alone while the desk
    /// is empty, added to it otherwise.
    pub(crate) fn pick_place(&mut self, only: bool, cx: &mut Context<Self>) {
        let picks = std::mem::take(&mut self.nav.picked);
        self.nav.pick_anchor = None;
        let mode = if only || self.viewer.subjects.is_none() {
            Put::Only
        } else {
            Put::Add
        };
        self.desk_put(picks, mode, cx);
    }

    /// Put files on the desk: `Only` makes the desk exactly these, `Add`
    /// puts them beside what is there (the open image first when there was
    /// no desk). The first of them is the focus when the desk is new.
    pub(crate) fn desk_put(&mut self, paths: Vec<PathBuf>, mode: Put, cx: &mut Context<Self>) {
        let Some(ws) = self.nav.ws.as_ref() else {
            return;
        };
        let entries: Vec<Entry> = paths
            .iter()
            .filter_map(|p| ws.images.iter().find(|e| &e.path == p))
            .filter(|e| puttable(e))
            .cloned()
            .collect();
        let Some(first) = entries.first().map(|e| e.path.clone()) else {
            return;
        };
        self.desk_in = false;
        // Nothing open yet: the first opens, the rest follow once it has.
        let Some(open) = self.image_path.clone() else {
            self.nav.desk_pending = entries.iter().skip(1).map(|e| e.path.clone()).collect();
            self.request_open(first, nav::SegChoice::Default, cx);
            return;
        };
        let name_of = |e: &Entry| Self::cell_name(e, true);
        let open_cell = |this: &Self| {
            let name = this
                .nav
                .ws
                .as_ref()
                .and_then(|ws| ws.images.iter().find(|x| x.path == open))
                .map_or_else(|| stem_of(&open), name_of);
            Cell::open(name, open.clone(), this.viewer.image.clone())
        };
        match mode {
            Put::Only => {
                if entries.len() == 1 {
                    self.viewer.subjects = None;
                } else {
                    let cells: Vec<Cell> = entries
                        .iter()
                        .map(|e| {
                            if e.path == open {
                                open_cell(self)
                            } else {
                                Cell::load(name_of(e), e)
                            }
                        })
                        .collect();
                    self.viewer.subjects =
                        Some(Subjects::new(cells, open.clone(), &*self.viewer.image));
                }
                if first != open {
                    self.request_open(first, nav::SegChoice::Default, cx);
                }
            }
            Put::Add => {
                if self.viewer.subjects.is_none() {
                    let cell = open_cell(self);
                    self.viewer.subjects =
                        Some(Subjects::new(vec![cell], open.clone(), &*self.viewer.image));
                }
                if let Some(s) = &mut self.viewer.subjects {
                    for e in &entries {
                        if !s.contains(&e.path) {
                            s.cells.push(Cell::load(name_of(e), e));
                        }
                    }
                    s.shown = true;
                    if s.cells.len() < 2 {
                        self.viewer.subjects = None;
                    }
                }
            }
        }
        self.subjects_changed(cx);
    }

    /// Files dropped on the views: each a layer of the open image (FilesDesk
    /// 09 A). Dropped anywhere else (the drawer, its map) they are not.
    pub(crate) fn drop_on_views(&mut self, d: &DragFiles, window: &Window, cx: &mut Context<Self>) {
        let l = self.layout();
        let p = window.mouse_position();
        let (x, y) = (f32::from(p.x) as f64 * l.scale, f32::from(p.y) as f64 * l.scale);
        let over_drawer = l.drawer.w > 0 && l.drawer.contains(x, y);
        let over_views = l.frames.iter().any(|r| r.w > 0 && r.contains(x, y))
            || (l.surface.w > 0 && l.surface.contains(x, y));
        if over_drawer || !over_views || self.image_path.is_none() {
            return;
        }
        let Some(ws) = self.nav.ws.as_ref() else {
            return;
        };
        let ids: Vec<usize> = d
            .0
            .iter()
            .filter(|p| self.image_path.as_ref() != Some(*p))
            .filter_map(|p| ws.images.iter().position(|e| &e.path == p))
            .collect();
        for i in ids {
            self.add_layer(i, cx);
        }
    }

    /// The bar that replaces the drawer's foot while rows are picked
    /// (DeskAdd 02 A): how many, and the button that puts them on screen.
    pub(crate) fn pick_bar(&self, cx: &mut Context<Self>) -> Div {
        let n = self.nav.picked.len();
        let desk = self.viewer.subjects.is_some();
        let primary = if desk {
            self.tr("加上台", "Add to screen")
        } else {
            self.tr("并排看", "Side by side")
        };
        let button = |id: &'static str, label: &str, lit: bool| {
            ui::hit(id)
                .flex_none()
                .h(px(24.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .when(lit, |d| d.bg(c_(TEXT)))
                .when(!lit, |d| d.border_1().border_color(line(0.16)).hover(|s| s.bg(line(0.08))))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(if lit { c_(INK) } else { c_(TEXT_2) })
                        .child(label.to_string()),
                )
        };
        div()
            .flex_none()
            .h(px(44.0))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .border_t_1()
            .border_color(line(0.12))
            .bg(c_(PICK_GROUND))
            .child(ui::dots(format!("{n:02}"), 13.0))
            .child(ui::mono(self.tr("已选", "picked"), 10.0).text_color(c_(TEXT_3)))
            .child(div().flex_1())
            .when(desk, |d| {
                d.child(
                    button("pick-only", self.tr("只看这些", "Only these"), false).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.pick_place(true, cx)),
                    ),
                )
            })
            .child(
                button("pick-place", primary, true)
                    .child(ui::mono("↵", 10.0).text_color(ca(INK, 0.5)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_place(false, cx))),
            )
            .child(
                ui::hit("pick-clear")
                    .flex_none()
                    .px(px(4.0))
                    .cursor_pointer()
                    .child(ui::mono("esc", 9.0).text_color(c_(TEXT_4)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.pick_clear();
                        cx.notify();
                    })),
            )
    }
}

/// How `desk_put` places files.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Put {
    Only,
    Add,
}

/// Files being dragged from the list.
#[derive(Clone)]
pub(crate) struct DragFiles(pub Vec<PathBuf>);

/// What follows the pointer while dragging: a white label with the name
/// (and how many).
pub(crate) struct DragGhost(pub SharedString);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(9.0))
            .py(px(5.0))
            .rounded(px(5.0))
            .bg(c_(TEXT))
            .text_color(c_(INK))
            .text_size(px(12.0))
            .shadow(vec![gpui::BoxShadow {
                color: ca(INK, 0.6).into(),
                offset: gpui::point(px(0.0), px(8.0)),
                blur_radius: px(20.0),
                spread_radius: px(0.0),
            }])
            .child(self.0.clone())
    }
}

/// A file the desk can hold: an image that opens (not a 4D DICOM series).
fn puttable(e: &Entry) -> bool {
    e.class.opens() && !(e.class == vb_app::files::Class::Series4d && e.dicom.is_some())
}

/// Seconds on the marks' own clock (DeskAdd 01 A).
fn breath_clock() -> f64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
}

/// A file's name without its folder and extensions (`.nii.gz` too).
pub(crate) fn stem_of(p: &std::path::Path) -> String {
    let n = p
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().to_string());
    for ext in [".nii.gz", ".nii", ".mgz", ".mgh", ".gii", ".dcm"] {
        if let Some(s) = n.strip_suffix(ext) {
            return s.to_string();
        }
    }
    match n.rsplit_once('.') {
        Some((s, _)) if !s.is_empty() => s.to_string(),
        _ => n,
    }
}

/// Two characters for each name on the desk that tell it from the others
/// (P4′ A): drop the parts another item shares and read the first part
/// left (see [`part_token`]); when two items would still read the same,
/// the later one tries its next parts.
pub(crate) fn tokens(desk: &[String]) -> Vec<String> {
    let split = |n: &str| -> Vec<String> {
        n.split(['_', '.'])
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect()
    };
    let mut seen: std::collections::BTreeMap<String, usize> = Default::default();
    for n in desk {
        let mut parts = split(n);
        parts.sort();
        parts.dedup();
        for p in parts {
            *seen.entry(p).or_default() += 1;
        }
    }
    let mut out: Vec<String> = Vec::new();
    for name in desk {
        let all = split(name);
        // Its own parts first, then the shared ones.
        let (own, shared): (Vec<String>, Vec<String>) = all
            .iter()
            .cloned()
            .partition(|p| seen.get(p).copied().unwrap_or(0) < 2);
        let candidates: Vec<String> = own
            .iter()
            .chain(shared.iter())
            .map(|p| part_token(p))
            .collect();
        let pick = candidates
            .iter()
            .find(|t| !out.contains(t))
            .or(candidates.first())
            .cloned()
            .unwrap_or_else(|| "··".into());
        out.push(pick);
    }
    out
}

/// Two characters from one part of a name: `sub-07` → 07; another BIDS
/// entity with a number gives its key's letter and the last digit
/// (`ses-2` → S2, `run-02` → R2); a word its first two letters (`T1w` →
/// T1, `acq-mprage` → MP); a bare number its last two digits.
fn part_token(part: &str) -> String {
    let (key, value) = match part.split_once('-') {
        Some((k, v)) if !v.is_empty() => (Some(k), v),
        _ => (None, part),
    };
    let digits: String = value.chars().filter(char::is_ascii_digit).collect();
    let last2 = |d: &str| {
        let k = d.len().saturating_sub(2);
        format!("{:0>2}", &d[k..])
    };
    let two = |s: &str| s.chars().take(2).collect::<String>().to_uppercase();
    let numeric = !digits.is_empty() && value.chars().all(|c| c.is_ascii_digit());
    match key {
        Some("sub") if !digits.is_empty() => last2(&digits),
        Some(k) if numeric => {
            let letter = k.chars().next().map_or('·', |c| c.to_ascii_uppercase());
            format!("{letter}{}", digits.chars().last().unwrap_or('0'))
        }
        Some(_) => two(value),
        None if numeric => last2(&digits),
        None => two(value),
    }
}

/// The mark (P4′ A): two dot letters on a small field, worn at its edges
/// by dots seeded from the file, so the same file always looks the same.
/// The focus is lit with a little spread and a red dot top right.
///
/// `breath` (seconds) makes the worn dots breathe (DeskAdd 01 A): each
/// between OFF and DIM on its own slow cycle, and a few just outside the
/// wear surface now and then, so the edge itself moves; the letters never
/// do. `arrive` (0 → 1) spreads the dots from the centre, the letters
/// lighting last.
fn mark(
    token: &str,
    seed: u64,
    focus: bool,
    loading: bool,
    breath: Option<f64>,
    arrive: Option<f32>,
) -> ui::Dots {
    use vb_app::dots::{DotField, Ink, rand};
    let mut f = DotField::new(MARK_COLS, MARK_ROWS);
    let lit = if focus { Ink::Paper(1.0) } else { Ink::Paper(0.62) };
    let (cx0, cy0) = ((MARK_COLS - 11) / 2, (MARK_ROWS - 7) / 2);
    let mut letter = [false; MARK_COLS * MARK_ROWS];
    for (k, ch) in token.chars().take(2).enumerate() {
        for (r, bits) in vb_app::dots::glyph(ch).iter().enumerate() {
            for c in 0..5 {
                if bits & (1 << (4 - c)) != 0 {
                    letter[(cy0 + r) * MARK_COLS + cx0 + k * 6 + c] = true;
                }
            }
        }
    }
    let (mx, my) = ((MARK_COLS - 1) as f32 / 2.0, (MARK_ROWS - 1) as f32 / 2.0);
    // How far the arrival has spread (in the same distance as the wear),
    // and whether the letters are lit yet.
    let reach = arrive.map_or(f32::MAX, |p| p * 1.6);
    let letters_on = arrive.is_none_or(|p| p > 0.6);
    for r in 0..MARK_ROWS {
        for c in 0..MARK_COLS {
            let k = r * MARK_COLS + c;
            let d = (((c as f32 - mx) / mx).powi(2) + ((r as f32 - my) / my).powi(2)).sqrt();
            if d > reach {
                f.ink[k] = Ink::Clear;
                continue;
            }
            if letter[k] && !loading && letters_on {
                f.ink[k] = lit;
                continue;
            }
            if letter[k] && arrive.is_some() {
                f.ink[k] = Ink::Faint(0.22);
                continue;
            }
            // Sparser towards the edges: the field has a centre.
            let keep = 0.75 * (1.0 - d / 1.45).max(0.0);
            let roll = rand(seed, k, 0) as f32;
            let base = 0.12 + 0.10 * rand(seed, k, 1) as f32;
            let here = roll < keep;
            let near = !here && roll < keep + 0.15;
            f.ink[k] = match breath {
                None if here => Ink::Faint(base),
                None => Ink::Clear,
                Some(t) if here || near => {
                    let period = 9.0 + 7.0 * rand(seed, k, 2);
                    let phase = rand(seed, k, 3);
                    let w = 0.5 + 0.5 * (std::f64::consts::TAU * (t / period + phase)).cos();
                    let a = if here {
                        base * (0.25 + 0.75 * w as f32)
                    } else {
                        // Just outside the wear: only near the top of its
                        // cycle, and never as bright.
                        base * 0.8 * ((w as f32 - 0.75) / 0.25).max(0.0)
                    };
                    if a > 0.01 { Ink::Faint(a) } else { Ink::Clear }
                }
                Some(_) => Ink::Clear,
            };
        }
    }
    if focus && letters_on {
        f.ink[MARK_COLS - 1] = Ink::Live;
    }
    ui::field(f.shaped(move |_, _, i, form| vb_app::dots::Form {
        spread: if focus && matches!(i, Ink::Paper(_)) { 0.8 } else { 0.0 },
        ..form
    }))
    .dot(3.0)
    .gap(2.0)
}

fn c_(v: u32) -> gpui::Rgba {
    gpui::rgb(v)
}
