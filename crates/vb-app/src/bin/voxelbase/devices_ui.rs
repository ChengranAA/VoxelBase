//! Who this device knows (board ShareRoles 01′, 02 A): the card that stops
//! a connection when a server shows another key, the 04 page row that
//! opens the list of known devices, and that list (this device, the
//! servers it pinned; each can be forgotten).

use super::*;

/// What the device list shows, read when it opens (the keychain is read
/// once, not every frame).
pub(crate) struct DevicesView {
    pub me: Result<vb_app::ThisDevice, String>,
    pub servers: Vec<vb_app::KnownServer>,
    /// Devices met on a share (01′), most recent first.
    pub devices: Vec<vb_app::known::KnownDevice>,
    pub error: Option<String>,
}

impl DevicesView {
    fn load() -> Self {
        Self {
            me: vb_app::this_device(),
            servers: vb_app::known_server_list(),
            devices: vb_app::known::devices(),
            error: None,
        }
    }
}

/// A 30 px row of the 04 page: dot, name, then what is on the right.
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

impl VoxelBase {
    pub(crate) fn open_devices(&mut self, cx: &mut Context<Self>) {
        self.devices = Some(DevicesView::load());
        cx.notify();
    }

    pub(crate) fn forget_device(&mut self, key: String, cx: &mut Context<Self>) {
        let result = vb_app::known::forget(&key);
        let mut view = DevicesView::load();
        view.error = result.err();
        self.devices = Some(view);
        cx.notify();
    }

    pub(crate) fn forget_server(&mut self, address: String, cx: &mut Context<Self>) {
        let result = vb_app::forget_server(&address);
        let mut view = DevicesView::load();
        view.error = result.err();
        self.devices = Some(view);
        cx.notify();
    }

    /// The 04 page row that opens the list (hollow dot, like the other
    /// entries of the page).
    pub(crate) fn devices_entry(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let n = vb_app::known_server_list().len() + vb_app::known::devices().len();
        row("devices-open")
            .cursor_pointer()
            .hover(|s| s.bg(line(0.06)))
            .child(hollow())
            .child(ui::mono(self.tr("认得的设备", "Known devices"), 11.0).text_color(c(TEXT_3)))
            .child(div().flex_1())
            .child(ui::mono(format!("{n} ›"), 10.0).text_color(c(TEXT_2)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_devices(cx)))
    }

    /// The list itself, in place of the 04 page's rows.
    pub(crate) fn devices_body(&self, view: &DevicesView, cx: &mut Context<Self>) -> Div {
        let mut list = div().px(px(14.0)).pb(px(12.0)).flex().flex_col();
        list = list.child(
            row("devices-back")
                .cursor_pointer()
                .hover(|s| s.bg(line(0.06)))
                .child(ui::mono("‹", 11.0).text_color(c(TEXT_3)))
                .child(ui::mono(self.tr("协作", "Collaboration"), 11.0).text_color(c(TEXT_3)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.devices = None;
                    cx.notify();
                })),
        );
        let me = vb_app::peer_color(self.session.as_ref().map_or(1, |s| s.author()));
        let me = ((me[0] as u32) << 16) | ((me[1] as u32) << 8) | me[2] as u32;
        let (where_, fp) = match &view.me {
            Ok(d) => (
                if d.in_keychain {
                    self.tr("钥匙串", "Keychain")
                } else {
                    self.tr("文件", "File")
                },
                Some(d.fingerprint.clone()),
            ),
            Err(_) => (self.tr("读不到", "Unreadable"), None),
        };
        list = list.child(
            row("devices-me")
                .child(ui::dot(c(me), 7.0))
                .child(ui::mono(self.tr("这台设备", "This device"), 11.0).text_color(c(TEXT)))
                .child(div().flex_1())
                .child(ui::mono(where_, 10.0).text_color(c(TEXT_4))),
        );
        list = list.child(div().h(px(8.0)));
        // Devices met on a share: name, when last seen; pointing shows
        // “forget” (01′, 02 A).
        for (i, d) in view.devices.iter().enumerate() {
            let group = SharedString::from(format!("devices-dev-{i}"));
            let key = d.key.clone();
            let author = (0..d.key.len())
                .step_by(2)
                .filter_map(|k| d.key.get(k..k + 2).and_then(|b| u8::from_str_radix(b, 16).ok()))
                .collect::<Vec<u8>>()
                .try_into()
                .ok()
                .map_or(1, |k: vb_sync::PublicKey| vb_sync::identity::author_of(&k));
            let p = vb_app::peer_color(author);
            let dot = ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32;
            list = list.child(
                row(group.clone())
                    .group(group.clone())
                    .relative()
                    .hover(|st| st.bg(line(0.06)))
                    .child(ui::dot(c(dot), 7.0))
                    .child(ui::mono(d.name.clone(), 11.0).text_color(c(TEXT_2)))
                    .child(div().flex_1())
                    .child(
                        div()
                            .child(ui::mono(self.seen_word(d.seen), 10.0).text_color(c(TEXT_4)))
                            .group_hover(group.clone(), |st| st.opacity(0.0)),
                    )
                    .child(
                        ui::hit(SharedString::from(format!("devices-dev-forget-{i}")))
                            .absolute()
                            .right(px(8.0))
                            .opacity(0.0)
                            .group_hover(group, |st| st.opacity(1.0))
                            .cursor_pointer()
                            .child(ui::mono(self.tr("除名", "Forget"), 10.0).text_color(c(TEXT)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.forget_device(key.clone(), cx)
                            })),
                    ),
            );
        }
        if view.servers.is_empty() && view.devices.is_empty() {
            list = list.child(
                ui::prose(self.tr(
                    "还没有认得的设备。第一次对上码、或第一次连上服务器时记下它的钥匙。",
                    "No devices known yet. A key is remembered once its code matched, or the first time a server is reached.",
                ))
                .py(px(6.0))
                .text_size(px(12.0))
                .text_color(c(TEXT_4)),
            );
        }
        for (i, s) in view.servers.iter().enumerate() {
            let group = SharedString::from(format!("devices-server-{i}"));
            let address = s.address.clone();
            list = list.child(
                row(SharedString::from(format!("devices-server-{i}")))
                    .group(group.clone())
                    .hover(|st| st.bg(line(0.06)))
                    .child(hollow())
                    .child(
                        ui::mono(
                            format!("{} · {}", s.address, self.tr("服务器", "server")),
                            11.0,
                        )
                        .text_color(c(TEXT_3)),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .child(ui::mono(s.code.clone(), 10.0).text_color(c(TEXT_4)))
                            .group_hover(group.clone(), |st| st.opacity(0.0)),
                    )
                    .child(
                        ui::hit(SharedString::from(format!("devices-forget-{i}")))
                            .absolute()
                            .right(px(8.0))
                            .opacity(0.0)
                            .group_hover(group, |st| st.opacity(1.0))
                            .cursor_pointer()
                            .child(ui::mono(self.tr("除名", "Forget"), 10.0).text_color(c(TEXT)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.forget_server(address.clone(), cx)
                            })),
                    )
                    .relative(),
            );
        }
        if let Some(e) = &view.error {
            list = list.child(
                ui::prose(e.clone())
                    .py(px(6.0))
                    .text_size(px(12.0))
                    .text_color(c(TEXT)),
            );
        }
        if let Some(fp) = fp {
            list = list.child(
                div().h(px(24.0)).mt(px(8.0)).flex().items_center().child(
                    ui::mono(format!("{} {fp}", self.tr("我的码", "My code")), 9.0)
                        .text_color(c(0x585A5A)),
                ),
            );
        }
        list
    }

    /// When a device was last seen: today, n days ago, or the date.
    fn seen_word(&self, seen: u64) -> String {
        let now = vb_app::now_secs();
        let days = now.saturating_sub(seen) / 86_400;
        match days {
            0 => self.tr("今天", "Today").to_string(),
            1..=13 if vb_app::i18n::english() => format!("{days} days ago"),
            1..=13 => format!("{days} 天前"),
            _ => {
                let weeks = days / 7;
                if vb_app::i18n::english() {
                    format!("{weeks} weeks ago")
                } else {
                    format!("{weeks} 周前")
                }
            }
        }
    }

    /// A server showed another key than the one this device knew: it is
    /// not connected to until the codes are compared (board ShareRoles
    /// 01′). The choice stays until it is made.
    pub(crate) fn changed_server_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let changed = self.session.as_ref()?.changed_server()?;
        let button = |id: &'static str, label: &str, strong: bool| {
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
        };
        Some(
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
                .child(
                    ui::mono(self.tr("SERVER · 钥匙和上次不同", "SERVER · KEY CHANGED"), 9.0)
                        .text_color(c(LIVE)),
                )
                .child(
                    ui::prose(if vb_app::i18n::english() {
                        format!("{} shows another key than last time; not connected.", changed.address)
                    } else {
                        format!("{} 的钥匙和上次不同，没有连。", changed.address)
                    })
                    .text_size(px(12.0))
                    .text_color(c(TEXT)),
                )
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(10.0))
                        .child(ui::mono(self.tr("新的", "New"), 9.0).text_color(c(TEXT_4)))
                        .child(ui::dots(changed.code.clone(), 18.0).text_color(c(TEXT))),
                )
                .child(
                    ui::prose(self.tr(
                        "问管理员服务器启动时显示的码，一样再连；不一样可能有人冒充。",
                        "Ask the admin for the code the server printed at start; connect only if it matches.",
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
                            button("server-refuse", self.tr("不连", "Don't connect"), false).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if let Some(s) = this.session.as_mut() {
                                        s.refuse_changed_server();
                                    }
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            button(
                                "server-accept",
                                self.tr("码对上了，连", "Codes match, connect"),
                                true,
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(s) = this.session.as_mut() {
                                    s.accept_changed_server();
                                }
                                if this.devices.is_some() {
                                    this.devices = Some(DevicesView::load());
                                }
                                cx.notify();
                            })),
                        ),
                ),
        )
    }
}
