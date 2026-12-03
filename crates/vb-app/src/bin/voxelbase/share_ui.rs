//! Sharing from this device, the simple first cut (boards Share 01 / 03 /
//! 04 / 06, ShareRoles 01 A, 03 A, ShareFlow 06 A “文件”): the 04 page's
//! two entry rows (share this file, nearby), the list of shares heard on
//! the network, the knock card on both sides, role words the sharer
//! clicks through, and stopping or leaving.
//!
//! What is shared is the file in focus when the share starts; opening
//! another file ends the share (or leaves the one joined). Sharing whole
//! blocks, subjects and folders waits for sessions per block and image
//! transfer (HANDOFF S2a–S2d).

use super::*;

use vb_sync::Role;

/// A 30 px row of the 04 page.
fn row(id: impl Into<gpui::ElementId>) -> Stateful<Div> {
    ui::hit(id)
        .h(px(30.0))
        .mx(px(-8.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .flex()
        .items_center()
        .gap(px(10.0))
}

fn hollow() -> Div {
    div()
        .flex_none()
        .size(px(7.0))
        .rounded_full()
        .border_1()
        .border_color(c(0x585A5A))
}

fn colour(author: u32) -> gpui::Rgba {
    let p = vb_app::peer_color(author);
    c(((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32)
}

/// The sharer's answer to a knock.
fn answer(
    cx: &mut Context<VoxelBase>,
    key: vb_sync::PublicKey,
    role: Option<Role>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this: &mut VoxelBase, _: &ClickEvent, _, cx| {
        if let Some(s) = this.session.as_mut() {
            s.admit(key, role);
        }
        cx.notify();
    })
}

/// The next role when the sharer clicks the role word (ShareRoles 03 A).
fn next_role(r: Role) -> Role {
    match r {
        Role::Follow => Role::View,
        Role::View => Role::Note,
        Role::Note => Role::Edit,
        Role::Edit => Role::Follow,
    }
}

impl VoxelBase {
    pub(crate) fn role_word(&self, r: Role) -> &'static str {
        match r {
            Role::Follow => self.tr("跟随", "Follow"),
            Role::View => self.tr("只看", "View"),
            Role::Note => self.tr("可以留言", "Notes"),
            Role::Edit => self.tr("可以改", "Edit"),
        }
    }

    /// Run the collaboration pump while a share, a joined share or the
    /// nearby list needs it; it stops by itself when none does.
    pub(crate) fn ensure_pump(&mut self, cx: &mut Context<Self>) {
        if self.pumping {
            return;
        }
        self.pumping = true;
        cx.spawn(async move |this: gpui::WeakEntity<VoxelBase>, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let go = this.update(cx, |this: &mut VoxelBase, cx| {
                    let mut changed = this
                        .session
                        .as_mut()
                        .is_some_and(|s| s.pump(&mut this.viewer));
                    if let Some(n) = &mut this.nearby {
                        changed |= n.poll();
                    }
                    changed |= this.poll_fetch(cx);
                    if changed {
                        this.dirty = true;
                        cx.notify();
                    }
                    let needed = this.share.is_some()
                        || this.joined.is_some()
                        || this.fetching.is_some()
                        || this.nearby.is_some();
                    if !needed {
                        this.pumping = false;
                    }
                    needed
                });
                if !matches!(go, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Listen for shares while the 04 page is open and nothing is joined.
    pub(crate) fn listen_nearby(&mut self, cx: &mut Context<Self>) {
        if self.open_section != 4 {
            self.nearby = None;
            self.nearby_open = false;
            return;
        }
        if self.nearby.is_none() && self.session.is_none() {
            match vb_app::share::Nearby::start() {
                Ok(n) => self.nearby = Some(n),
                Err(e) => self.share_error = Some(e),
            }
            self.ensure_pump(cx);
        }
    }

    fn start_share(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.image_source.clone() else {
            return;
        };
        let subject = self.breadcrumb_parts().pop().unwrap_or_default();
        let name = self.my_name.clone();
        let result = vb_app::share::Sharing::start(&name, &subject, source.clone(), &self.viewer)
            .and_then(|share| {
            let opts = share.own_session(&name);
            Session::start(&opts, &*source, &mut self.viewer).map(|s| (share, s))
        });
        match result {
            Ok((share, s)) => {
                self.share = Some(share);
                self.session = Some(s);
                self.nearby = None;
                self.nearby_open = false;
                self.share_error = None;
                self.ensure_pump(cx);
            }
            Err(e) => self.share_error = Some(e),
        }
        cx.notify();
    }

    fn join_share(&mut self, share: vb_app::share::Share, cx: &mut Context<Self>) {
        // The same data open here: join with it. Otherwise knock, then
        // take the sharer's image (S2d).
        let Some(source) = self
            .image_source
            .clone()
            .filter(|s| vb_sync::room_id(&**s, &self.viewer.seg.labels) == share.room)
        else {
            match vb_app::share::Fetch::start(&share, &self.my_name) {
                Ok(f) => {
                    self.fetching = Some((f, share.name.clone()));
                    self.nearby = None;
                    self.nearby_open = false;
                    self.share_error = None;
                    self.ensure_pump(cx);
                }
                Err(e) => self.share_error = Some(e),
            }
            cx.notify();
            return;
        };
        let Some(mut opts) = vb_app::share::join_options(&share, &self.my_name) else {
            return;
        };
        // A share is temporary: what is not sent when it ends is let go
        // (ShareFlow 10), so nothing is journalled next to the user's own.
        opts.journal_dir = Some(std::env::temp_dir().join("voxelbase-joined"));
        match Session::start(&opts, &*source, &mut self.viewer) {
            Ok(s) => {
                self.session = Some(s);
                self.joined = Some(share.name.clone());
                self.nearby = None;
                self.nearby_open = false;
                self.share_error = None;
                self.ensure_pump(cx);
            }
            Err(e) => self.share_error = Some(e),
        }
        cx.notify();
    }

    /// Knocking, then fetching: when the image is here, open it as the
    /// document with the session that fetched it.
    fn poll_fetch(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((f, _)) = &mut self.fetching else {
            return false;
        };
        let knocking = f.knocking.clone();
        match f.poll() {
            vb_app::share::Fetched::Waiting => f.knocking != knocking,
            vb_app::share::Fetched::Failed(e) => {
                self.fetching = None;
                self.share_error = Some(e);
                true
            }
            vb_app::share::Fetched::Ready(j) => {
                let who = self.fetching.take().map(|f| f.1).unwrap_or_default();
                let j = *j;
                // Not the lab server's: this image's session is the share's.
                let lab = self.session_opts.take();
                self.remote_title = Some(j.name);
                self.install_document(j.opened, None, false, cx);
                self.session_opts = lab;
                self.session = Some(j.session);
                self.joined = Some(who);
                self.dirty = true;
                true
            }
        }
    }

    /// While knocking on (or fetching from) a share whose file is not here.
    pub(crate) fn fetch_body(&self, cx: &mut Context<Self>) -> Div {
        let who = self.fetching.as_ref().map(|f| f.1.clone()).unwrap_or_default();
        let card = match self.fetching.as_ref().and_then(|f| f.0.knocking.clone()) {
            Some(code) => self.wait_card(code, who, cx),
            None => Self::notice_card()
                .child(ui::mono(self.tr("CONNECTING · 正在连接", "CONNECTING"), 9.0).text_color(c(TEXT_3)))
                .child(
                    ui::prose(if vb_app::i18n::english() {
                        format!("Reaching {who}; the image comes from their device.")
                    } else {
                        format!("正在连 {who}，影像从对方那边传过来。")
                    })
                    .text_size(px(12.0))
                    .text_color(c(TEXT)),
                )
                .child(
                    div().flex().justify_end().child(
                        self.small_button("fetch-leave", self.tr("不等了", "Give up"), false)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.end_share(cx))),
                    ),
                ),
        };
        div().px(px(14.0)).pb(px(12.0)).child(card)
    }

    /// Stop sharing, or leave the share joined.
    pub(crate) fn end_share(&mut self, cx: &mut Context<Self>) {
        self.fetching = None;
        if self.share.is_some() || self.joined.is_some() {
            self.session = None;
            self.viewer.peers.clear();
        }
        self.share = None;
        self.joined = None;
        self.viewer.read_only = false;
        self.listen_nearby(cx);
        self.dirty = true;
        cx.notify();
    }

    /// The 04 page's rows when not connected (Share 04 A): share this
    /// file, and who shares nearby.
    pub(crate) fn share_entries(&self, cx: &mut Context<Self>) -> Div {
        let can = self.image_source.is_some() && !self.idle();
        let n = self.nearby.as_ref().map_or(0, |n| n.shares().len());
        let mut d = div().flex().flex_col();
        let share = row("share-start")
            .child(hollow())
            .child(
                ui::mono(self.tr("分享这个文件", "Share this file"), 11.0)
                    .text_color(c(if can { TEXT_3 } else { 0x585A5A })),
            )
            .child(div().flex_1())
            .child(ui::mono("SHARE ›", 10.0).text_color(c(if can { TEXT_2 } else { 0x585A5A })));
        d = d.child(if can {
            share
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start_share(cx)))
        } else {
            share
        });
        d = d.child(
            row("share-nearby")
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)))
                .child(hollow())
                .child(ui::mono(self.tr("附近", "Nearby"), 11.0).text_color(c(TEXT_3)))
                .child(div().flex_1())
                .child(ui::mono(format!("{n} ›"), 10.0).text_color(c(TEXT_2)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.nearby_open = true;
                    cx.notify();
                })),
        );
        if let Some(e) = &self.share_error {
            d = d.child(
                ui::prose(e.clone())
                    .py(px(6.0))
                    .text_size(px(12.0))
                    .text_color(c(TEXT)),
            );
        }
        d
    }

    /// Shares heard on the network, in place of the 04 page's rows.
    pub(crate) fn nearby_body(&self, cx: &mut Context<Self>) -> Div {
        let mut list = div().px(px(14.0)).pb(px(12.0)).flex().flex_col();
        list = list.child(
            row("nearby-back")
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)))
                .child(ui::mono("‹", 11.0).text_color(c(TEXT_3)))
                .child(ui::mono(self.tr("协作", "Collaboration"), 11.0).text_color(c(TEXT_3)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.nearby_open = false;
                    cx.notify();
                })),
        );
        let shares = self.nearby.as_ref().map(|n| n.shares()).unwrap_or_default();
        if shares.is_empty() {
            list = list.child(
                ui::prose(self.tr(
                    "附近没有人在分享。同一个网络里有人分享时，会出现在这里。",
                    "No one nearby is sharing. Shares on this network show up here.",
                ))
                .py(px(6.0))
                .text_size(px(12.0))
                .text_color(c(TEXT_4)),
            );
        }
        for (i, s) in shares.into_iter().enumerate() {
            let label = format!("{} · {}", s.name, s.subject);
            let share = s.clone();
            let r = row(SharedString::from(format!("nearby-{i}")))
                .child(ui::dot(colour(s.author), 7.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(ui::mono(label, 11.0).text_color(c(TEXT_3))),
                )
                .child(
                    ui::mono(self.tr("敲门 ›", "Knock ›"), 10.0)
                        .text_color(c(TEXT_2)),
                );
            list = list.child(
                r.cursor_pointer()
                    .hover(|st| st.bg(line(0.06)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.join_share(share.clone(), cx)
                    })),
            );
        }
        list.child(
            ui::prose(self.tr(
                "没有这个文件也能敲门：进去后影像从对方那边传过来，看到哪里传哪里。",
                "No need to have the file: once in, the image comes from their device as you look.",
            ))
            .pt(px(8.0))
            .text_size(px(11.0))
            .text_color(c(TEXT_4)),
        )
    }

    fn small_button(&self, id: impl Into<gpui::ElementId>, label: &str, strong: bool) -> Stateful<Div> {
        ui::hit(id)
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .rounded(px(5.0))
            .border_1()
            .border_color(line(if strong { 0.40 } else { 0.18 }))
            .cursor_pointer()
            .hover(|s| s.bg(line(0.06)))
            .child(ui::mono(label.to_string(), 10.0).text_color(c(if strong {
                TEXT
            } else {
                TEXT_3
            })))
    }

    fn notice_card() -> Div {
        div()
            .mb(px(8.0))
            .p(px(12.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(line(0.12))
            .bg(ca(0x1C1C1C, 0.62))
            .flex()
            .flex_col()
            .gap(px(7.0))
    }

    /// As the sharer: one card per device knocking (ShareRoles 01 A — the
    /// code is on the card; choosing a role lets it in).
    pub(crate) fn knock_cards(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let Some(s) = self.session.as_ref().filter(|_| self.share.is_some()) else {
            return Vec::new();
        };
        let mut cards = Vec::new();
        for (i, k) in s.knocks.iter().enumerate() {
            let key = k.key;
            cards.push(
                Self::notice_card()
                    .child(ui::mono(self.tr("KNOCK · 有人敲门", "KNOCK"), 9.0).text_color(c(LIVE)))
                    .child(
                        ui::prose(if vb_app::i18n::english() {
                            format!("{} wants to come in.", k.name)
                        } else {
                            format!("{} 想进来。", k.name)
                        })
                        .text_size(px(12.0))
                        .text_color(c(TEXT)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(10.0))
                            .child(ui::mono(self.tr("码", "Code"), 9.0).text_color(c(TEXT_4)))
                            .child(ui::dots(k.code.clone(), 18.0).text_color(c(TEXT))),
                    )
                    .child(
                        ui::prose(self.tr(
                            "对一下对方屏幕上的码，一样再放进来。",
                            "Compare with the code on their screen; let them in only if it matches.",
                        ))
                        .text_size(px(11.0))
                        .text_color(c(TEXT_3)),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(6.0))
                            .child(
                                self.small_button(
                                    SharedString::from(format!("knock-no-{i}")),
                                    self.tr("不让进", "Refuse"),
                                    false,
                                )
                                .on_click(answer(cx, key, None)),
                            )
                            .child(
                                self.small_button(
                                    SharedString::from(format!("knock-view-{i}")),
                                    self.role_word(Role::View),
                                    false,
                                )
                                .on_click(answer(cx, key, Some(Role::View))),
                            )
                            .child(
                                self.small_button(
                                    SharedString::from(format!("knock-edit-{i}")),
                                    self.role_word(Role::Edit),
                                    true,
                                )
                                .on_click(answer(cx, key, Some(Role::Edit))),
                            ),
                    ),
            );
        }
        cards
    }

    /// As the one knocking: the code to read out while waiting.
    pub(crate) fn knocking_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let s = self.session.as_ref()?;
        let code = s.knocking.clone()?;
        let who = self.joined.clone().unwrap_or_default();
        Some(self.wait_card(code, who, cx))
    }

    /// KNOCKING: whom we wait for and the code to compare.
    fn wait_card(&self, code: String, who: String, cx: &mut Context<Self>) -> Div {
        {
            Self::notice_card()
                .child(ui::mono(self.tr("KNOCKING · 等对方让你进", "KNOCKING"), 9.0).text_color(c(TEXT_3)))
                .child(
                    ui::prose(if vb_app::i18n::english() {
                        format!("Waiting for {who} to let you in.")
                    } else {
                        format!("等 {who} 让你进。")
                    })
                    .text_size(px(12.0))
                    .text_color(c(TEXT)),
                )
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(10.0))
                        .child(ui::mono(self.tr("码", "Code"), 9.0).text_color(c(TEXT_4)))
                        .child(ui::dots(code, 18.0).text_color(c(TEXT))),
                )
                .child(
                    ui::prose(self.tr(
                        "对方屏幕上会出现同样的码。",
                        "The same code shows on their screen.",
                    ))
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3)),
                )
                .child(
                    div().flex().justify_end().child(
                        self.small_button("knocking-leave", self.tr("不等了", "Give up"), false)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.end_share(cx))),
                    ),
                )
        }
    }

    /// The role word at the end of a person's row: the sharer clicks it
    /// to give the next role; others only read it.
    pub(crate) fn role_cell(&self, author: u32, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let s = self.session.as_ref()?;
        let role = *s.roles.get(&author)?;
        let cell = ui::hit(SharedString::from(format!("role-{author}")))
            .flex()
            .items_center()
            .gap(px(10.0));
        let word = ui::mono(self.role_word(role), 10.0).text_color(c(TEXT_2));
        if self.share.is_none() {
            return Some(cell.child(word));
        }
        // Pointing at the row shows “send away” before the role word.
        let group = SharedString::from(format!("peer-{author}"));
        Some(
            cell.child(
                ui::hit(SharedString::from(format!("away-{author}")))
                    .opacity(0.0)
                    .group_hover(group, |st| st.opacity(1.0))
                    .cursor_pointer()
                    .child(ui::mono(self.tr("请走", "Remove"), 10.0).text_color(c(TEXT)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(s) = this.session.as_mut() {
                            s.send_away(author);
                        }
                        this.viewer.peer_left(author);
                        cx.notify();
                    })),
            )
            .child(
                ui::hit(SharedString::from(format!("role-word-{author}")))
                    .cursor_pointer()
                    .hover(|st| st.opacity(0.7))
                    .child(word)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(s) = this.session.as_mut() {
                            s.set_role(author, next_role(role));
                        }
                        cx.notify();
                    })),
            ),
        )
    }

    /// On a joined share: follow the sharer (their crosshair, centre and
    /// zoom), or come back after moving away (F), or stop following.
    pub(crate) fn follow_row(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.joined.as_ref()?;
        let s = self.session.as_ref()?;
        let sharer = s.sharer()?;
        let name = self.viewer.peers.get(&sharer)?.name.clone();
        let following = s.following == Some(sharer);
        let en = vb_app::i18n::english();
        let label = match (following, s.detached, en) {
            (false, _, false) => format!("跟随 {name}"),
            (false, _, true) => format!("Follow {name}"),
            (true, true, false) => format!("回到 {name} · F"),
            (true, true, true) => format!("Back to {name} · F"),
            (true, false, _) => self.tr("不跟随", "Stop following").to_string(),
        };
        Some(
            row("share-follow")
                .mt(px(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)))
                .child(hollow())
                .child(ui::mono(label, 11.0).text_color(c(if following { TEXT } else { TEXT_3 })))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(s) = this.session.as_mut() {
                        match (following, s.detached) {
                            (false, _) => s.follow(Some(sharer)),
                            (true, true) => s.come_back(),
                            (true, false) => s.follow(None),
                        }
                    }
                    cx.notify();
                })),
        )
    }

    /// Stop sharing / leave, under the people.
    pub(crate) fn share_end_row(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let label = if self.share.is_some() {
            self.tr("停止分享", "Stop sharing")
        } else if self.joined.is_some() {
            self.tr("离开", "Leave")
        } else {
            return None;
        };
        Some(
            row("share-end")
                .mt(px(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)))
                .child(hollow())
                .child(ui::mono(label, 11.0).text_color(c(TEXT_3)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.end_share(cx))),
        )
    }
}
