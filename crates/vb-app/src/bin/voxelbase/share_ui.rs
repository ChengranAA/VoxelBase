//! Sharing from this device, the simple first cut (boards Share 01 / 03 /
//! 04 / 06, ShareRoles 01 A, 03 A, ShareFlow 06 A “文件”): the 04 page's
//! two entry rows (share this file, nearby), the list of shares heard on
//! the network, the knock card on both sides, role words the sharer
//! clicks through, and stopping or leaving.
//!
//! What is shared is chosen in SCOPE (`scope_ui`, board ShareScope): the
//! file, the subject, the workspace's blocks or the folder, each file a
//! room. A file outside the scope leaves the share running in the
//! background (Z1); the start page, or the same file opened again, ends
//! it.

use super::*;

use vb_sync::Role;

/// A 30 px row of the 04 page.
pub(super) fn row(id: impl Into<gpui::ElementId>) -> Stateful<Div> {
    ui::hit(id)
        .h(px(30.0))
        .mx(px(-8.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .flex()
        .items_center()
        .gap(px(10.0))
}

pub(super) fn hollow() -> Div {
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
        if let Some(s) = this.share_session_mut() {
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

/// The shared file while another one is open (ShareScope Z1): its
/// session, and a viewer for it to work on (its segmentation is the one
/// kept in `parked`, swapped in for each pump).
pub(crate) struct ShareBg {
    pub path: std::path::PathBuf,
    pub viewer: Viewer,
    pub session: Session,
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

    /// The share's session, also while its file is in the background.
    pub(crate) fn share_session(&self) -> Option<&Session> {
        self.session
            .as_ref()
            .or(self.share_bg.first().map(|b| &b.session))
    }

    pub(crate) fn share_session_mut(&mut self) -> Option<&mut Session> {
        match &mut self.session {
            Some(s) => Some(s),
            None => self.share_bg.first_mut().map(|b| &mut b.session),
        }
    }

    /// The viewer the share's people are on.
    pub(crate) fn share_viewer(&self) -> &Viewer {
        match self.share_bg.first() {
            Some(b) if self.session.is_none() => &b.viewer,
            _ => &self.viewer,
        }
    }

    /// Whether the file open here is one the share gives.
    pub(crate) fn in_share(&self) -> bool {
        self.share
            .as_ref()
            .zip(self.image_path.as_ref())
            .is_some_and(|(sh, p)| sh.covers(p))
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
                    let look = this.my_view_look();
                    let reduced = this.motion.reduced;
                    let camera = this.camera_3d();
                    let mut changed = this.session.as_mut().is_some_and(|s| {
                        let away = s.own_3d(camera);
                        s.view_look = look;
                        s.glide = !reduced;
                        s.pump(&mut this.viewer) | away
                    });
                    // Following: their layout, frame, window… (ShareScope 04 A).
                    if let Some(l) = this.session.as_mut().and_then(|s| s.followed_look.take()) {
                        this.apply_view_look(&l, cx);
                    }
                    if let Some(n) = &mut this.nearby {
                        changed |= n.poll();
                    }
                    // The shared files in the background (ShareScope Z1): each
                    // session works on its kept segmentation, and tells its
                    // followers which room we are in (or that we look
                    // elsewhere).
                    let here = this
                        .in_share()
                        .then(|| this.session.as_ref().map(|s| s.room_name().to_string()))
                        .flatten();
                    for bg in &mut this.share_bg {
                        bg.session.away = here.is_none();
                        bg.session.looking_at = here.clone();
                        if let Some(p) = this.parked.get_mut(&bg.path) {
                            std::mem::swap(&mut bg.viewer.seg, &mut p.seg);
                            changed |= bg.session.pump(&mut bg.viewer);
                            std::mem::swap(&mut bg.viewer.seg, &mut p.seg);
                        }
                    }
                    // The open file's layers are asked about; a workspace
                    // share asks about blocks newly kept (ShareFlow 2 B).
                    if here.is_some() {
                        let blocks = this.share.as_ref().and_then(|sh| {
                            (sh.scope == vb_app::share::Scope::Workspace)
                                .then(|| this.scope_files(sh.scope))
                                .flatten()
                        });
                        if let Some(sh) = &mut this.share {
                            changed |= sh.notice(&this.viewer);
                            if let Some((_, files)) = blocks {
                                changed |= sh.notice_blocks(files);
                            }
                        }
                    }
                    let news = this
                        .session
                        .as_mut()
                        .map(|s| std::mem::take(&mut s.given_news))
                        .unwrap_or_default();
                    if let Some((name, given)) = news.into_iter().last() {
                        let who = this.joined.clone().unwrap_or_default();
                        let text = match (vb_app::i18n::english(), given) {
                            (true, true) => format!("{who} shared {name}."),
                            (true, false) => format!("{who} took back {name}."),
                            (false, true) => format!("{who} 分享了 {name}。"),
                            (false, false) => format!("{who} 收回了 {name}。"),
                        };
                        this.show_toast(text, true, cx);
                        changed = true;
                    }
                    // Let in after knocking: the sharer's device is known
                    // from now on (ShareRoles 01′).
                    if let Some(s) = this.session.as_mut()
                        && std::mem::take(&mut s.let_in)
                        && let Some(sh) = &this.joined_share
                    {
                        let _ = vb_app::known::remember(&sh.key, &sh.name, None);
                    }
                    changed |= this.poll_scope(cx);
                    changed |= this.poll_theirs(cx);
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
        // The 04 page, and the start page's NEARBY (Share 03); never
        // while collaboration is off (CollabSwitch R3).
        if !self.collab_on() || (self.open_section != 4 && !self.start) {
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

    pub(super) fn start_share(&mut self, cx: &mut Context<Self>) {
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
            Ok((mut share, s)) => {
                if let Some(p) = &self.image_path {
                    share.pin(p);
                }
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

    pub(crate) fn join_share(&mut self, share: vb_app::share::Share, cx: &mut Context<Self>) {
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
                    self.joined_share = Some(share.clone());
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
                self.joined_share = Some(share.clone());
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
                // On the start page the NEARBY row says it once and comes
                // back (Share 03).
                if self.start {
                    self.show_toast(e.clone(), true, cx);
                    self.joined_share = None;
                    self.listen_nearby(cx);
                }
                self.share_error = Some(e);
                true
            }
            vb_app::share::Fetched::Ready(j) => {
                let who = self.fetching.take().map(|f| f.1).unwrap_or_default();
                let j = *j;
                // A block of theirs takes the focus; a file of a shared
                // subject or folder goes into the browse slot (ShareJoin).
                if let Some(id) = self.their_target.take() {
                    self.nav.open_target = Some(super::desk::Target::Block(id));
                } else if self.joined.is_some() {
                    self.nav.open_target = Some(super::desk::Target::Browse);
                }
                // In: the sharer's device is known from now on (01′).
                if let Some(sh) = &self.joined_share
                    && !matches!(vb_app::known::met(&sh.key, &sh.name), vb_app::known::Met::Known(_))
                {
                    let _ = vb_app::known::remember(&sh.key, &sh.name, None);
                }
                self.enter_joined(j.opened, j.session, j.remote, j.name, who, cx);
                true
            }
        }
    }

    /// While knocking on (or fetching from) a share whose file is not here.
    pub(crate) fn fetch_body(&self, cx: &mut Context<Self>) -> Div {
        let who = self.fetching.as_ref().map(|f| f.1.clone()).unwrap_or_default();
        let card = match self.fetching.as_ref().and_then(|f| f.0.knocking.clone()) {
            Some(code) => {
                let known = self.joined_share.as_ref().is_some_and(|sh| {
                    matches!(vb_app::known::met(&sh.key, &sh.name), vb_app::known::Met::Known(_))
                });
                self.wait_card((!known).then_some(code), who, cx)
            }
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
        self.share_bg.clear();
        self.drop_theirs();
        if self.share.is_some() || self.joined.is_some() {
            self.session = None;
            self.viewer.peers.clear();
        }
        self.share = None;
        self.joined = None;
        self.joined_share = None;
        self.want_entry = None;
        self.opening.clear();
        self.scope_confirm = None;
        self.viewer.read_only = false;
        self.viewer.no_notes = false;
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
                ui::mono(self.tr("分享", "Share"), 11.0)
                    .text_color(c(if can { TEXT_3 } else { 0x585A5A })),
            )
            .child(div().flex_1())
            .child(ui::mono("SHARE ›", 10.0).text_color(c(if can { TEXT_2 } else { 0x585A5A })));
        d = d.child(if can {
            share
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.share_open = !this.share_open;
                    cx.notify();
                }))
        } else {
            share
        });
        if can && self.share_open {
            d = d.child(self.scope_rows(cx));
        }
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

    pub(super) fn notice_card() -> Div {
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
        let Some(s) = self.share_session().filter(|_| self.share.is_some()) else {
            return Vec::new();
        };
        let mut cards = Vec::new();
        for (i, k) in s.knocks.iter().enumerate() {
            let key = k.key;
            let en = vb_app::i18n::english();
            // Known: no code, the role it had last lit (Enter gives it);
            // a known name with another key: a new device, the code must
            // match (ShareRoles 01′).
            let (kicker, kc, line_, sub, code) = match k.met {
                vb_app::known::Met::Known(r) => (
                    if en { format!("KNOCK · {}", k.name.to_uppercase()) } else { format!("KNOCK · {}", k.name) },
                    TEXT_3,
                    if en { format!("{} wants to come in.", k.name) } else { format!("{} 想加入。", k.name) },
                    match (r, en) {
                        (Some(r), true) => format!("Known · last time {}", self.role_word(r)),
                        (Some(r), false) => format!("认得 · 上次 {}", self.role_word(r)),
                        (None, true) => "Known".to_string(),
                        (None, false) => "认得".to_string(),
                    },
                    None,
                ),
                vb_app::known::Met::OtherKey => (
                    self.tr("KNOCK · 钥匙和上次不同", "KNOCK · KEY DIFFERS").to_string(),
                    LIVE,
                    if vb_app::i18n::english() {
                        format!("“{}” has another key than last time.", k.name)
                    } else {
                        format!("“{}”的钥匙和上次不同。", k.name)
                    },
                    self.tr(
                        "重装了系统，还是有人冒充？对码再决定。",
                        "A reinstall, or someone posing as it? Compare the code first.",
                    )
                    .to_string(),
                    Some(k.code.clone()),
                ),
                vb_app::known::Met::New => (
                    self.tr("KNOCK · 有人敲门", "KNOCK").to_string(),
                    LIVE,
                    if vb_app::i18n::english() {
                        format!("{} wants to come in.", k.name)
                    } else {
                        format!("{} 想进来。", k.name)
                    },
                    self.tr(
                        "对一下对方屏幕上的码，一样再放进来。",
                        "Compare with the code on their screen; let them in only if it matches.",
                    )
                    .to_string(),
                    Some(k.code.clone()),
                ),
            };
            let last = match k.met {
                vb_app::known::Met::Known(r) => Some(r.unwrap_or(Role::View)),
                _ => None,
            };
            let lit = |r: Role| last.map_or(r == Role::Edit, |l| l == r);
            let mut buttons = div().flex().justify_end().gap(px(6.0)).child(
                self.small_button(
                    SharedString::from(format!("knock-no-{i}")),
                    self.tr("不让进", "Refuse"),
                    false,
                )
                .on_click(answer(cx, key, None)),
            );
            if k.met == vb_app::known::Met::OtherKey {
                let word = if vb_app::i18n::english() {
                    format!("Code matches · {}", self.role_word(Role::View))
                } else {
                    format!("码对上了 · {}", self.role_word(Role::View))
                };
                buttons = buttons.child(
                    self.small_button(SharedString::from(format!("knock-view-{i}")), &word, true)
                        .on_click(answer(cx, key, Some(Role::View))),
                );
            } else {
                let mut roles = vec![Role::View, Role::Edit];
                if let Some(l) = last.filter(|l| !roles.contains(l)) {
                    roles.insert(1, l);
                }
                for r in roles {
                    buttons = buttons.child(
                        self.small_button(
                            SharedString::from(format!("knock-{r:?}-{i}")),
                            self.role_word(r),
                            lit(r),
                        )
                        .on_click(answer(cx, key, Some(r))),
                    );
                }
            }
            let mut card = Self::notice_card()
                .child(ui::mono(kicker, 9.0).text_color(c(kc)))
                .child(ui::prose(line_).text_size(px(12.0)).text_color(c(TEXT)));
            if let Some(code) = code {
                card = card.child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(10.0))
                        .child(ui::mono(self.tr("码", "Code"), 9.0).text_color(c(TEXT_4)))
                        .child(ui::dots(code, 18.0).text_color(c(TEXT))),
                );
            }
            cards.push(
                card.child(ui::prose(sub).text_size(px(11.0)).text_color(c(TEXT_3)))
                    .child(buttons),
            );
        }
        cards
    }

    /// As the one knocking: the code to read out while waiting.
    pub(crate) fn knocking_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let s = self.session.as_ref()?;
        let code = s.knocking.clone()?;
        let who = self.joined.clone().unwrap_or_default();
        // A sharer this device knows: no code to compare (01′).
        let known = self.joined_share.as_ref().is_some_and(|sh| {
            matches!(vb_app::known::met(&sh.key, &sh.name), vb_app::known::Met::Known(_))
        });
        Some(self.wait_card((!known).then_some(code), who, cx))
    }

    /// KNOCKING: whom we wait for and the code to compare.
    fn wait_card(&self, code: Option<String>, who: String, cx: &mut Context<Self>) -> Div {
        let known = code.is_none();
        let code_row = code.map(|code| {
            div()
                .flex()
                .items_baseline()
                .gap(px(10.0))
                .child(ui::mono(self.tr("码", "Code"), 9.0).text_color(c(TEXT_4)))
                .child(ui::dots(code, 18.0).text_color(c(TEXT)))
        });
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
                .children(code_row)
                .child(
                    ui::prose(if known {
                        self.tr("认得 · 不用对码。", "Known · no code to compare.")
                    } else {
                        self.tr("对方屏幕上会出现同样的码。", "The same code shows on their screen.")
                    })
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
        let s = self.share_session()?;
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
                        if let Some(s) = this.share_session_mut() {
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
                        if let Some(s) = this.share_session_mut() {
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

    /// A share's image kept here (ShareFiles 01, 1 B): used / limit;
    /// open, the sizes to pick and “clear”.
    pub(crate) fn cache_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let r = self.remote.as_ref()?;
        let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
        let words = format!("{:.1} / {:.0} GB ›", gb(r.used()), gb(r.limit()));
        let head = row("share-cache")
            .cursor_pointer()
            .hover(|s| s.bg(line(0.06)))
            .child(hollow())
            .child(ui::mono(self.tr("分享来的影像", "Shared image"), 11.0).text_color(c(TEXT_3)))
            .child(div().flex_1())
            .child(ui::mono(words, 10.0).text_color(c(TEXT_2)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.cache_open = !this.cache_open;
                cx.notify();
            }));
        let mut d = div().flex().flex_col().child(head);
        if self.cache_open {
            let now = vb_app::share::cache_limit_setting();
            let mut sizes = div().flex().flex_wrap().gap(px(6.0)).py(px(6.0));
            for (i, pick) in [None, Some(1), Some(2), Some(4), Some(8)].into_iter().enumerate() {
                let label = match pick {
                    None => self.tr("自动", "Auto").to_string(),
                    Some(n) => format!("{n} GB"),
                };
                sizes = sizes.child(
                    self.small_button(SharedString::from(format!("cache-{i}")), &label, now == pick)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Err(e) = vb_app::share::set_cache_limit(pick) {
                                this.share_error = Some(e.to_string());
                            }
                            if let Some(r) = &this.remote {
                                r.set_limit(vb_app::share::cache_limit_bytes());
                            }
                            cx.notify();
                        })),
                );
            }
            sizes = sizes.child(div().flex_1()).child(
                self.small_button("cache-clear", self.tr("清空", "Clear"), false)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(r) = &this.remote {
                            r.clear();
                        }
                        this.dirty = true;
                        cx.notify();
                    })),
            );
            d = d.child(sizes);
        }
        Some(d)
    }

    /// The others in a share, by name (for the ask card).
    pub(super) fn others(&self) -> String {
        let names: Vec<String> = self.viewer.peers.values().map(|p| p.name.clone()).collect();
        if names.is_empty() {
            self.tr("对方", "The others").to_string()
        } else {
            let en = vb_app::i18n::english();
            names.join(if en { ", " } else { "、" })
        }
    }

    /// A word to click inside a list row.
    pub(super) fn row_word(&self, id: impl Into<gpui::ElementId>, label: &str, strong: bool) -> Stateful<Div> {
        ui::hit(id)
            .px(px(4.0))
            .cursor_pointer()
            .child(ui::mono(label.to_string(), 10.0).text_color(c(if strong { TEXT } else { TEXT_3 })))
    }

    /// As the sharer: the layers opened during the share, asking whether
    /// they go too (ShareFiles 03 / 03′): one card, however many wait; it
    /// stays until answered and never blocks the pen.
    pub(crate) fn also_share_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let sh = self.share.as_ref()?;
        let n = sh.asking.len();
        if n == 0 {
            return None;
        }
        let give = |uid: u64, yes: bool| {
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let Some(sh) = &mut this.share {
                    sh.answer(uid, yes, &this.viewer);
                }
                cx.notify();
            })
        };
        let mut card = Self::notice_card();
        if n == 1 {
            let it = &sh.asking[0];
            card = card
                .child(ui::mono(self.tr("ALSO SHARE · 也分享？", "ALSO SHARE"), 9.0).text_color(c(LIVE)))
                .child(
                    ui::prose(if vb_app::i18n::english() {
                        format!("{} do not have {} yet.", self.others(), it.name)
                    } else {
                        format!("{} 那边还没有 {}。", self.others(), it.name)
                    })
                    .text_size(px(12.0))
                    .text_color(c(TEXT)),
                )
                .child(
                    ui::prose(if vb_app::i18n::english() {
                        format!("Layer · {} · kept in their memory only", size(it.bytes))
                    } else {
                        format!("图层 · {} · 只放对方的内存里", size(it.bytes))
                    })
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3)),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.0))
                        .child(
                            self.small_button("ask-no", self.tr("不", "No"), false)
                                .on_click(give(it.uid, false)),
                        )
                        .child(
                            self.small_button("ask-yes", self.tr("分享", "Share"), true)
                                .on_click(give(it.uid, true)),
                        ),
                );
            return Some(card);
        }
        card = card.child(
            ui::mono(
                if vb_app::i18n::english() {
                    format!("ALSO SHARE · {n} WAITING")
                } else {
                    format!("ALSO SHARE · {n} 个等你决定")
                },
                9.0,
            )
            .text_color(c(LIVE)),
        );
        for (i, it) in sh.asking.iter().enumerate() {
            card = card.child(
                div()
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        ui::mono(it.name.clone(), 11.0)
                            .flex_1()
                            .overflow_hidden()
                            .text_color(c(TEXT_2)),
                    )
                    .child(
                        self.row_word(SharedString::from(format!("ask-no-{i}")), self.tr("不", "No"), false)
                            .on_click(give(it.uid, false)),
                    )
                    .child(
                        self.row_word(SharedString::from(format!("ask-yes-{i}")), self.tr("分享", "Share"), true)
                            .on_click(give(it.uid, true)),
                    ),
            );
        }
        card = card.child(
            div().flex().justify_end().child(
                self.small_button("ask-all", self.tr("全部分享", "Share all"), true).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        if let Some(sh) = &mut this.share {
                            sh.answer_all(&this.viewer);
                        }
                        cx.notify();
                    },
                )),
            ),
        );
        Some(card)
    }

    /// As the sharer: what went out (ShareFiles 04 A), under the people:
    /// “given · N ›”; open, what waits for an answer, what went (the
    /// file itself, the scope, cannot be taken back alone; each layer
    /// can) and the layers here not given.
    pub(crate) fn given_rows(&self, cx: &mut Context<Self>) -> Option<Div> {
        let sh = self.share.as_ref()?;
        let n = 1 + sh.out.len();
        let head = row("share-given")
            .cursor_pointer()
            .hover(|s| s.bg(line(0.06)))
            .child(hollow())
            .child(ui::mono(self.tr("分享出去的", "Shared out"), 11.0).text_color(c(TEXT_3)))
            .child(div().flex_1())
            .child(ui::mono(format!("{n} ›"), 10.0).text_color(c(TEXT_2)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.given_open = !this.given_open;
                cx.notify();
            }));
        let mut d = div().flex().flex_col().child(head);
        if !self.given_open {
            return Some(d);
        }
        let section = |label: String, colour: u32| {
            ui::mono(label, 9.0).mt(px(6.0)).mb(px(2.0)).text_color(c(colour))
        };
        let ring = |colour: u32| {
            div()
                .flex_none()
                .size(px(7.0))
                .rounded_full()
                .border_1()
                .border_color(c(colour))
        };
        let mut list = div().pl(px(8.0)).flex().flex_col();
        if !sh.asking.is_empty() {
            list = list.child(section(
                format!("{} · {}", self.tr("等你决定", "WAITING FOR YOU"), sh.asking.len()),
                LIVE,
            ));
            for (i, it) in sh.asking.iter().enumerate() {
                let uid = it.uid;
                list = list.child(
                    row(SharedString::from(format!("given-ask-{i}")))
                        .child(ring(LIVE))
                        .child(ui::mono(it.name.clone(), 11.0).text_color(c(TEXT_3)))
                        .child(div().flex_1())
                        .child(
                            self.row_word(SharedString::from(format!("given-ask-yes-{i}")), self.tr("分享", "Share"), true)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if let Some(sh) = &mut this.share {
                                        sh.answer(uid, true, &this.viewer);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            self.row_word(SharedString::from(format!("given-ask-no-{i}")), self.tr("不", "No"), false)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if let Some(sh) = &mut this.share {
                                        sh.answer(uid, false, &this.viewer);
                                    }
                                    cx.notify();
                                })),
                        ),
                );
            }
        }
        list = list.child(section(format!("{} · {n}", self.tr("已出去", "OUT")), TEXT_4)).child(
            row("given-scope")
                .child(ui::dot(c(TEXT), 7.0))
                .child(
                    ui::mono(format!("{} · {}", self.tr("文件", "File"), sh.subject), 11.0)
                        .text_color(c(TEXT_2)),
                )
                .child(div().flex_1())
                .child(ui::mono(self.tr("范围", "SCOPE"), 10.0).text_color(c(TEXT_4))),
        );
        for (i, g) in sh.out.iter().enumerate() {
            let uid = g.item.uid;
            list = list.child(
                row(SharedString::from(format!("given-out-{i}")))
                    .child(ui::dot(c(TEXT), 7.0))
                    .child(ui::mono(g.item.name.clone(), 11.0).text_color(c(TEXT_2)))
                    .child(div().flex_1())
                    .child(
                        self.row_word(SharedString::from(format!("given-back-{i}")), self.tr("收回", "Take back"), false)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(sh) = &mut this.share {
                                    sh.take_back(uid);
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        if !sh.kept.is_empty() {
            list = list.child(section(
                format!("{} · {}", self.tr("没给的", "NOT GIVEN"), sh.kept.len()),
                TEXT_4,
            ));
            for (i, it) in sh.kept.iter().enumerate() {
                let uid = it.uid;
                list = list.child(
                    row(SharedString::from(format!("given-kept-{i}")))
                        .child(hollow())
                        .child(ui::mono(it.name.clone(), 11.0).text_color(c(TEXT_3)))
                        .child(div().flex_1())
                        .child(
                            self.row_word(SharedString::from(format!("given-kept-yes-{i}")), self.tr("也分享", "Share too"), false)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if let Some(sh) = &mut this.share {
                                        sh.answer(uid, true, &this.viewer);
                                    }
                                    cx.notify();
                                })),
                        ),
                );
            }
        }
        d = d.child(list);
        Some(d)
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

/// A size for people: MB below a GB.
pub(super) fn size(bytes: u64) -> String {
    let mb = bytes as f64 / (1u64 << 20) as f64;
    if mb < 1024.0 {
        format!("{} MB", mb.ceil() as u64)
    } else {
        format!("{:.1} GB", mb / 1024.0)
    }
}
