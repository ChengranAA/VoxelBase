//! What a colleague shares, on this side (board ShareJoin, decided
//! 2026-12-03, 1–3 A): the sharer's blocks are a group in WORKSPACE after
//! our own (J1), a shared subject or folder is a source in FILES whose
//! files open in the browse slot (J2), and every one of their blocks on
//! screen stays connected, side by side too (J3). A block of theirs is a
//! workspace cell with `theirs` set: focusing it goes into its room (the
//! knock was once); the one left keeps its connection while it is still
//! on screen.

use super::*;

use vb_app::subjects::{Cell, Theirs};

/// One of their blocks on screen but not the focus: its connection and
/// the image it reads through it; its viewer is the cell's `live`.
pub(crate) struct TheirBg {
    pub id: u64,
    pub session: Session,
    pub remote: Arc<vb_sync::RemoteImage>,
}

impl VoxelBase {
    /// The sharer's colour (their author id).
    pub(crate) fn their_colour(&self) -> Option<u32> {
        let a = self.joined_share.as_ref()?.author;
        let p = vb_app::peer_color(a);
        Some(((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32)
    }

    /// The block of theirs whose room is `room`.
    pub(crate) fn their_cell(&self, room: &str) -> Option<u64> {
        let s = self.viewer.subjects.as_ref()?;
        s.cells
            .iter()
            .find(|c| c.theirs.as_ref().is_some_and(|t| t.room == room && !room.is_empty()))
            .map(|c| c.id)
    }

    /// Their block `id` takes the focus: its connection if it has one,
    /// else into its room (asking the sharer to open it first when it is
    /// not open yet).
    pub(crate) fn open_their_block(&mut self, id: u64, t: Theirs, cx: &mut Context<Self>) {
        if self.session.as_ref().is_some_and(|s| s.room_name() == t.room) {
            return;
        }
        let live = self
            .viewer
            .subjects
            .as_mut()
            .and_then(|s| s.by_id(id).map(|k| s.cells[k].live.take()))
            .flatten();
        if let (Some(i), Some(viewer)) = (self.their_bg.iter().position(|b| b.id == id), live) {
            let b = self.their_bg.remove(i);
            let opened = vb_app::open::Opened {
                source: b.remote.clone(),
                viewer: *viewer,
                image: None,
                labels: None,
                warnings: Vec::new(),
                series: None,
            };
            let who = self.joined.clone().unwrap_or_default();
            self.nav.open_target = Some(desk::Target::Block(id));
            self.enter_joined(opened, b.session, b.remote, t.name, who, cx);
            return;
        }
        self.their_target = Some(id);
        if t.room.is_empty() {
            if let Some(s) = &self.session {
                s.ask_open(&t.name);
            }
            self.want_entry = Some(t.name);
            cx.notify();
        } else {
            self.go_room(t.room, cx);
        }
    }

    /// Open a joined share's image as the document, with its session:
    /// another room of the same share keeps following whoever was
    /// followed (ShareScope Z2).
    pub(crate) fn enter_joined(
        &mut self,
        opened: vb_app::open::Opened,
        mut session: Session,
        remote: Arc<vb_sync::RemoteImage>,
        name: String,
        who: String,
        cx: &mut Context<Self>,
    ) {
        // Not the lab server's: this image's session is the share's.
        let lab = self.session_opts.take();
        let following = self.session.as_ref().and_then(|s| s.following);
        let share = self.joined_share.take();
        let target = self.nav.open_target;
        self.remote_title = Some(name);
        self.install_document(opened, None, false, cx);
        self.session_opts = lab;
        self.joined_share = share;
        if following.is_some() {
            session.follow(following);
        }
        // Its block shows what it reads (side by side too).
        if let Some(desk::Target::Block(id)) = target
            && let Some(s) = &mut self.viewer.subjects
            && let Some(k) = s.by_id(id)
        {
            s.cells[k].set_source(remote.clone());
        }
        self.session = Some(session);
        self.remote = Some(remote);
        self.joined = Some(who);
        self.dirty = true;
    }

    /// Leaving a block of theirs that stays on screen: its session goes
    /// on in the background with its segmentation (J3). Called before
    /// another document comes in.
    pub(crate) fn rest_their_block(&mut self, next: Option<desk::Target>) {
        let Some(s) = &self.viewer.subjects else {
            return;
        };
        let Some(id) = s.at.filter(|id| {
            s.by_id(*id).is_some_and(|k| s.cells[k].theirs.is_some()) && s.side.contains(id)
        }) else {
            return;
        };
        if next == Some(desk::Target::Block(id)) || self.joined.is_none() {
            return;
        }
        let (Some(session), Some(remote)) = (self.session.take(), self.remote.clone()) else {
            return;
        };
        let mut v = Viewer::with_source(self.viewer.image.clone(), self.viewer.window, None);
        let empty = vb_seg::LabelVolume::new(self.viewer.image.dims(), self.viewer.image.affine());
        v.seg = std::mem::replace(&mut self.viewer.seg, vb_seg::Replica::new(1, empty));
        v.peers = std::mem::take(&mut self.viewer.peers);
        v.user_name = self.viewer.user_name.clone();
        v.palette = self.viewer.palette.clone();
        if let Some(s) = &mut self.viewer.subjects
            && let Some(k) = s.by_id(id)
        {
            s.cells[k].live = Some(Box::new(v));
        }
        self.their_bg.push(TheirBg {
            id,
            session,
            remote,
        });
    }

    /// The pump's part on a joined share: the group follows the scope,
    /// their blocks on screen stay connected, the others let go.
    pub(crate) fn poll_theirs(&mut self, cx: &mut Context<Self>) -> bool {
        if self.joined.is_none() {
            return false;
        }
        let mut changed = false;
        if let Some(sc) = self.session.as_ref().and_then(|s| s.scope.clone())
            && self.their_scope.as_ref() != Some(&sc)
        {
            self.their_scope = Some(sc);
            changed |= self.sync_their_cells();
        }
        // Connected: their blocks on screen, not the focus.
        let on: Vec<(u64, Theirs)> = match &self.viewer.subjects {
            Some(s) => s
                .on_screen()
                .into_iter()
                .map(|k| &s.cells[k])
                .filter(|c| Some(c.id) != s.at)
                .filter_map(|c| c.theirs.clone().map(|t| (c.id, t)))
                .collect(),
            None => Vec::new(),
        };
        let n = (self.their_bg.len(), self.their_fetch.len());
        self.their_bg.retain(|b| on.iter().any(|o| o.0 == b.id));
        if let Some(s) = &mut self.viewer.subjects {
            for c in &mut s.cells {
                if c.live.is_some() && !self.their_bg.iter().any(|b| b.id == c.id) {
                    c.live = None;
                }
            }
        }
        self.their_fetch.retain(|f| on.iter().any(|o| o.0 == f.0));
        changed |= n != (self.their_bg.len(), self.their_fetch.len());
        for (id, t) in &on {
            if t.room.is_empty()
                || self.their_bg.iter().any(|b| b.id == *id)
                || self.their_fetch.iter().any(|f| f.0 == *id)
            {
                continue;
            }
            let Some(mut share) = self.joined_share.clone() else {
                break;
            };
            share.room = t.room.clone();
            if let Ok(f) = vb_app::share::Fetch::start(&share, &self.my_name) {
                self.their_fetch.push((*id, f));
            }
        }
        let mut i = 0;
        while i < self.their_fetch.len() {
            match self.their_fetch[i].1.poll() {
                vb_app::share::Fetched::Waiting => i += 1,
                vb_app::share::Fetched::Failed(_) => {
                    self.their_fetch.remove(i);
                }
                vb_app::share::Fetched::Ready(j) => {
                    let (id, _) = self.their_fetch.remove(i);
                    let j = *j;
                    if let Some(s) = &mut self.viewer.subjects
                        && let Some(k) = s.by_id(id)
                    {
                        s.cells[k].set_source(j.remote.clone());
                        s.cells[k].live = Some(Box::new(j.opened.viewer));
                    }
                    self.their_bg.push(TheirBg {
                        id,
                        session: j.session,
                        remote: j.remote,
                    });
                    changed = true;
                }
            }
        }
        if let Some(s) = &mut self.viewer.subjects {
            for b in &mut self.their_bg {
                if let Some(v) = s
                    .by_id(b.id)
                    .and_then(|k| s.cells[k].live.as_deref_mut())
                {
                    changed |= b.session.pump(v);
                }
            }
        }
        if changed {
            self.subjects_changed(cx);
        }
        changed
    }

    /// Their blocks as the scope lists them (a file or a workspace share;
    /// a subject or folder is a source in FILES instead). New ones come
    /// in at the end of the group; gone ones leave, unless in focus (the
    /// pump moves away from it first).
    fn sync_their_cells(&mut self) -> bool {
        let Some(sc) = self.their_scope.clone() else {
            return false;
        };
        let blocks = matches!(sc.kind.as_str(), "file" | "workspace");
        let mut s = match self.viewer.subjects.take() {
            Some(s) => s,
            None if blocks => self.new_subjects(),
            None => return false,
        };
        let mut changed = false;
        let at = s.at;
        let before = s.cells.len();
        s.cells.retain(|c| match &c.theirs {
            None => true,
            Some(t) => {
                Some(c.id) == at || (blocks && sc.entries.iter().any(|e| e.name == t.name))
            }
        });
        changed |= before != s.cells.len();
        if blocks {
            for e in &sc.entries {
                match s
                    .cells
                    .iter_mut()
                    .find(|c| c.theirs.as_ref().is_some_and(|t| t.name == e.name))
                {
                    Some(c) => {
                        if let Some(t) = &mut c.theirs
                            && t.room != e.room
                        {
                            t.room = e.room.clone();
                            changed = true;
                        }
                    }
                    None => {
                        s.cells.push(Cell::theirs(e.name.clone(), e.room.clone()));
                        changed = true;
                    }
                }
            }
        }
        // The block in focus is the open document's.
        if let Some(k) = at.and_then(|id| s.by_id(id))
            && s.cells[k].source.is_none()
            && let Some(r) = &self.remote
        {
            s.cells[k].set_source(r.clone());
        }
        self.viewer.subjects = (!s.cells.is_empty() || s.at.is_some()).then_some(s);
        changed
    }

    /// Leaving the share: their blocks fade out of WORKSPACE, the source
    /// leaves FILES; our own blocks stay as they are.
    pub(crate) fn drop_theirs(&mut self) {
        self.their_bg.clear();
        self.their_fetch.clear();
        self.their_scope = None;
        self.their_target = None;
        if let Some(mut s) = self.viewer.subjects.take() {
            if s.current().is_some_and(|k| s.cells[k].theirs.is_some()) {
                s.at = None;
            }
            let gone: Vec<u64> = s
                .cells
                .iter()
                .filter(|c| c.theirs.is_some())
                .map(|c| c.id)
                .collect();
            s.cells.retain(|c| c.theirs.is_none());
            s.side.retain(|id| !gone.contains(id));
            s.last.retain(|id| !gone.contains(id));
            if s.side.len() < 2 {
                s.side.clear();
            }
            self.viewer.subjects = (!s.cells.is_empty() || s.at.is_some()).then_some(s);
        }
    }

    /// Keep the browse slot showing their file as a block of theirs
    /// (ShareJoin 03 A: “留下” puts it in their group). Whether it did.
    pub(crate) fn keep_their_browse(&mut self) -> bool {
        if self.joined.is_none() || self.image_path.is_some() {
            return false;
        }
        let Some(room) = self.session.as_ref().map(|s| s.room_name().to_string()) else {
            return false;
        };
        let Some(name) = self
            .their_scope
            .as_ref()
            .and_then(|sc| sc.entries.iter().find(|e| e.room == room))
            .map(|e| e.name.clone())
        else {
            return false;
        };
        let mut s = self
            .viewer
            .subjects
            .take()
            .unwrap_or_else(|| self.new_subjects());
        if s.at.is_some() {
            self.viewer.subjects = Some(s);
            return false;
        }
        let mut cell = Cell::theirs(name, room);
        if let Some(r) = &self.remote {
            cell.set_source(r.clone());
        }
        s.at = Some(cell.id);
        s.cells.push(cell);
        self.viewer.subjects = Some(s);
        true
    }

    /// FILES while a subject or folder is shared with us (ShareJoin 03,
    /// J2): a source under its sharer's name; a file opens in the browse
    /// slot, kept it joins their group.
    pub(crate) fn their_source(&self, cx: &mut Context<Self>) -> Option<Div> {
        let sc = self
            .their_scope
            .as_ref()
            .filter(|sc| matches!(sc.kind.as_str(), "subject" | "folder"))?;
        let who = self.joined.clone().unwrap_or_default();
        let colour = self.their_colour().unwrap_or(TEXT);
        let here = self.session.as_ref().map(|s| s.room_name().to_string());
        let bytes: u64 = sc.entries.iter().map(|e| e.bytes).sum();
        let mut d = div().flex_none().px(px(8.0)).pt(px(6.0)).flex().flex_col().child(
            div()
                .h(px(28.0))
                .px(px(6.0))
                .rounded(px(5.0))
                .bg(line(0.04))
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(div().flex_none().size(px(7.0)).rounded_full().bg(c(colour)))
                .child(
                    ui::mono(format!("{who} · {}", sc.title), 11.0)
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(c(TEXT)),
                )
                .child(
                    ui::mono(format!("{} · {}", sc.entries.len(), share_ui::size(bytes)), 10.0)
                        .flex_none()
                        .text_color(c(TEXT_3)),
                ),
        );
        for (i, e) in sc.entries.iter().enumerate() {
            let on = here.as_deref() == Some(e.room.as_str()) && !e.room.is_empty();
            let wanted = self.want_entry.as_deref() == Some(e.name.as_str());
            // Read on their side, then coming: quiet dots where the size
            // is (QuietProgress 01 A).
            let coming = wanted
                || (self.fetching.is_some() && self.their_opening.as_deref() == Some(e.name.as_str()));
            let open = !e.room.is_empty();
            let dot = div()
                .flex_none()
                .size(px(5.0))
                .rounded_full()
                .when(open || wanted, |d| d.bg(c(colour)))
                .when(wanted, |d| d.opacity(0.5));
            let (name, room) = (e.name.clone(), e.room.clone());
            d = d.child(
                ui::hit(SharedString::from(format!("their-file-{i}")))
                    .h(px(26.0))
                    .pl(px(26.0))
                    .pr(px(6.0))
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(line(0.06)))
                    .when(on, |d| d.bg(line(0.05)))
                    .child(dot)
                    .child(
                        ui::mono(e.name.clone(), 11.0)
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(c(if on { TEXT } else { TEXT_2 })),
                    )
                    .child(if coming {
                        div()
                            .flex_none()
                            .child(ui::waiting_dots(3, 3.0, 3.0, true))
                            .into_any_element()
                    } else {
                        ui::mono(share_ui::size(e.bytes), 10.0)
                            .flex_none()
                            .text_color(c(TEXT_4))
                            .into_any_element()
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        // Into the browse slot (03 A): no block is the focus.
                        this.their_target = None;
                        this.their_opening = Some(name.clone());
                        if room.is_empty() {
                            if let Some(s) = &this.session {
                                s.ask_open(&name);
                            }
                            this.want_entry = Some(name.clone());
                            cx.notify();
                        } else {
                            this.go_room(room.clone(), cx);
                        }
                    })),
            );
        }
        Some(d)
    }

    /// The 04 page while joined but looking at our own file: whose share,
    /// and leaving it.
    pub(crate) fn joined_idle_row(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let who = self.joined.clone()?;
        let colour = self.their_colour().unwrap_or(TEXT);
        Some(
            share_ui::row("joined-idle")
                .child(div().flex_none().size(px(7.0)).rounded_full().bg(c(colour)))
                .child(
                    ui::mono(
                        if vb_app::i18n::english() {
                            format!("{who}'s share · in WORKSPACE")
                        } else {
                            format!("{who} 的分享 · 在 WORKSPACE 里")
                        },
                        11.0,
                    )
                    .text_color(c(TEXT_3)),
                )
                .child(div().flex_1())
                .child(
                    self.row_word("joined-leave", self.tr("离开", "Leave"), false)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.end_share(cx))),
                ),
        )
    }

    /// The FILE card's ⋯ on a colleague's file (J3).
    pub(crate) fn their_more(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if self.joined.is_none() || self.remote.is_none() || self.image_path.is_some() {
            return None;
        }
        Some(
            ui::hit("their-more")
                .w(px(36.0))
                .h(px(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(line(0.16))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.08)))
                .child(ui::mono("⋯", 12.0).text_color(c(TEXT)))
                .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let p = ev.position();
                    this.their_menu = Some((f32::from(p.x) - 200.0, f32::from(p.y) + 14.0));
                    cx.notify();
                })),
        )
    }

    /// The ⋯ float on a colleague's file: “save a copy of mine” (ShareJoin
    /// 05, 3 A).
    pub(crate) fn their_menu_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (x, y) = self.their_menu?;
        let scale = self.scale as f32;
        let (win_w, win_h) = (
            self.frame_size.0 as f32 / scale,
            self.frame_size.1 as f32 / scale,
        );
        let x = x.min(win_w - 210.0 - 8.0).max(8.0);
        let y = y.min(win_h - 40.0 - 8.0).max(8.0);
        let item = ui::hit("their-save-copy")
            .h(px(30.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .text_size(px(12.0))
            .text_color(c(TEXT))
            .cursor_pointer()
            .hover(|s| s.bg(line(0.08)))
            .child(self.tr("另存一份我的", "Save a copy of mine"))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.their_menu = None;
                this.save_their_copy(cx);
            }));
        let menu = ui::probe(ui::glass(8.0), ui::Probe::Float, "their-menu")
            .id("their-menu")
            .occlude()
            .w(px(210.0))
            .p(px(4.0))
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(item);
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("their-menu-dismiss")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.their_menu = None;
                                cx.notify();
                            }),
                        ),
                )
                .child(div().absolute().left(px(x)).top(px(y)).child(menu)),
        )
    }

    /// Save this moment's segmentation and label table where the user
    /// chooses; from then on it has nothing to do with theirs. The image
    /// is never saved (3 A).
    pub(crate) fn save_their_copy(&mut self, cx: &mut Context<Self>) {
        let dir = self
            .nav
            .ws
            .as_ref()
            .map(|ws| ws.root.clone())
            .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())));
        let stem = self
            .title
            .split('.')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("shared")
            .to_string();
        let name = format!("{stem}_seg.nii.gz");
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let _ = this.update(cx, |this: &mut VoxelBase, cx| {
                let forms =
                    vb_app::forms_for(this.labels_path.as_deref(), this.image_path.as_deref());
                let done = this
                    .viewer
                    .save_labels(&path, forms)
                    .map_err(|e| e.to_string())
                    .and_then(|()| {
                        this.viewer
                            .save_label_table(&vb_app::label_table_path(&path))
                            .map_err(|e| e.to_string())
                    });
                let en = vb_app::i18n::english();
                let msg = match done {
                    Ok(()) if en => (format!("Saved a copy: {}", path.display()), true),
                    Ok(()) => (format!("已另存一份：{}", path.display()), true),
                    Err(e) if en => (format!("Could not save: {e}"), false),
                    Err(e) => (format!("无法保存：{e}"), false),
                };
                this.show_toast(msg.0, msg.1, cx);
            });
        })
        .detach();
    }
}
