//! The same file from every subject, side by side (board Volume3D 03
//! A + C): the file ⋯ menu's "Side by side in every subject", ⌘-click in
//! the navigator to add or take away a file, the cells' names over them
//! (a click makes a cell large, ⌘-click takes it away), the layout bar's
//! SUBJECTS glyph. Choosing another layout leaves the grid (the glyph
//! brings it back); × or ⌘K closes it and unloads every cell.

use super::*;
use vb_app::subjects::{self, Cell, Subjects};

impl VoxelBase {
    /// The arrangement drawn: SINGLE while the subjects are shown.
    pub(crate) fn shown_arrangement(&self) -> vb_app::Arrangement {
        if self.viewer.subjects_shown().is_some() {
            vb_app::Arrangement::Single
        } else {
            self.arrangement
        }
    }

    /// Can entry `i` be put side by side in every subject?
    pub(crate) fn subjects_offered(&self, i: usize) -> bool {
        self.nav
            .ws
            .as_ref()
            .is_some_and(|ws| subjects::same_file(&ws.images, i).len() > 1)
    }

    /// The cell's name: the subject (and session), or the file for one
    /// that is not a subject's.
    fn cell_name(e: &vb_app::files::Entry, with_file: bool) -> String {
        let mut n = if e.subject.is_empty() {
            e.name.stem.clone()
        } else {
            format!("sub-{}", e.subject)
        };
        if !e.session.is_empty() {
            n += &format!(" · ses-{}", e.session);
        }
        if with_file && !e.subject.is_empty() {
            n += &format!(" · {}", e.title());
        }
        n
    }

    /// Entry `i` from every subject, side by side.
    pub(crate) fn subjects_side_by_side(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(ws) = &self.nav.ws else {
            return;
        };
        let found = subjects::same_file(&ws.images, i);
        if found.len() < 2 {
            let t = self.tr(
                "其他被试里没有这个文件。",
                "No other subject has this file.",
            );
            self.show_toast(t.into(), false, cx);
            return;
        }
        let open = self.image_path.clone();
        let cells: Vec<Cell> = found
            .iter()
            .map(|&j| {
                let e = &ws.images[j];
                let name = Self::cell_name(e, false);
                if open.as_deref() == Some(e.path.as_path()) {
                    Cell::open(name, e.path.clone(), self.viewer.image.clone())
                } else {
                    Cell::load(name, e)
                }
            })
            .collect();
        let at = ws.images[i].path.clone();
        self.viewer.subjects = Some(Subjects::new(cells, at, &*self.viewer.image));
        self.subjects_changed(cx);
    }

    /// ⌘-click on a navigator row: the file joins the grid (starting one
    /// with the open image) or leaves it. Returns whether it was handled.
    pub(crate) fn subjects_pick(&mut self, i: usize, cx: &mut Context<Self>) -> bool {
        let Some(e) = self
            .nav
            .ws
            .as_ref()
            .and_then(|ws| ws.images.get(i))
            .cloned()
        else {
            return false;
        };
        if !e.class.opens() || e.class == vb_app::files::Class::Series4d && e.dicom.is_some() {
            return false;
        }
        if self.viewer.subjects.is_none() {
            let Some(open) = self.image_path.clone() else {
                return false;
            };
            if open == e.path {
                return true;
            }
            let ws = self.nav.ws.as_ref().unwrap();
            let name = ws.images.iter().find(|x| x.path == open).map_or_else(
                || {
                    open.file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().to_string())
                },
                |x| Self::cell_name(x, true),
            );
            let first = Cell::open(name, open.clone(), self.viewer.image.clone());
            self.viewer.subjects = Some(Subjects::new(vec![first], open, &*self.viewer.image));
        }
        let name = Self::cell_name(&e, true);
        if let Some(s) = &mut self.viewer.subjects {
            s.shown = true;
            s.toggle(name, &e);
            if s.cells.is_empty() {
                self.viewer.subjects = None;
            }
        }
        self.subjects_changed(cx);
        true
    }

    /// Leave the grid for another layout (kept for the SUBJECTS glyph).
    pub(crate) fn subjects_leave(&mut self) -> bool {
        match &mut self.viewer.subjects {
            Some(s) if s.shown => {
                s.shown = false;
                self.dirty = true;
                self.surface_dirty = true;
                true
            }
            _ => false,
        }
    }

    pub(crate) fn subjects_show(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.viewer.subjects {
            s.shown = true;
        }
        self.subjects_changed(cx);
    }

    /// Close the grid and unload every cell.
    pub(crate) fn subjects_close(&mut self, cx: &mut Context<Self>) {
        self.viewer.subjects = None;
        self.subjects_changed(cx);
    }

    fn subjects_changed(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        self.surface_dirty = true;
        cx.notify();
    }

    /// The names over the cells.
    pub(crate) fn subjects_captions(
        &self,
        layout: &Layout,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(s) = self.viewer.subjects_shown() else {
            return Vec::new();
        };
        let r = layout
            .panes
            .iter()
            .map(|(_, r)| *r)
            .find(|r| r.w > 0 && r.h > 0)
            .unwrap_or(layout.surface);
        let k = self.scale as f32;
        let lp = |v: u32| px(v as f32 / k);
        let mut out = Vec::new();
        for (i, _, band) in self.viewer.subject_tiles(r, layout.scale) {
            if band.w == 0 {
                continue;
            }
            let c = &s.cells[i];
            let open = c.path == s.open || self.image_path.as_deref() == Some(c.path.as_path());
            let state: AnyElement = if c.loading() {
                ui::waiting_dots(3, 3.0, 3.0, true).into_any_element()
            } else if c.error.is_some() {
                ui::mono(self.tr("读不了", "unreadable"), 9.0)
                    .text_color(c_(TEXT_4))
                    .into_any_element()
            } else {
                div().into_any_element()
            };
            let mut el = ui::hit(SharedString::from(format!("subject-{i}")))
                .absolute()
                .left(lp(band.x))
                .top(lp(band.y))
                .w(lp(band.w))
                .h(lp(band.h))
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(6.0))
                .cursor_pointer()
                .child(
                    ui::mono(c.name.to_uppercase(), 10.0)
                        .text_color(c_(if open { TEXT } else { TEXT_3 }))
                        .hover(|st| st.text_color(c_(TEXT))),
                )
                .child(state)
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    if let Some(s) = &mut this.viewer.subjects {
                        if ev.modifiers().platform {
                            s.remove(i);
                            if s.cells.is_empty() {
                                this.viewer.subjects = None;
                            }
                        } else {
                            s.focus = if s.focus == Some(i) { None } else { Some(i) };
                        }
                    }
                    this.subjects_changed(cx);
                }));
            if i == 0 {
                el = el.child(div().flex_1()).child(
                    ui::hit("subjects-close")
                        .size(px(18.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .hover(|st| st.bg(line(0.08)))
                        .child(ui::mono("×", 11.0).text_color(c_(TEXT_3)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.subjects_close(cx);
                        })),
                );
            }
            out.push(el.into_any_element());
        }
        out
    }
}

fn c_(v: u32) -> gpui::Rgba {
    gpui::rgb(v)
}
