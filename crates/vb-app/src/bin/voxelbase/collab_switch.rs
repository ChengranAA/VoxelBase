//! Collaboration on or off (board CollabSwitch): off until turned on in
//! the workspace menu (01 A), remembered in `interface.json`. Off, nothing
//! of it shows and nothing goes on the network (02 A); turning it off asks
//! first (04 A), ends a share, and leaves no trace: this device's key,
//! the servers and devices it knew, the shares' cache (03 B).

use super::*;

impl VoxelBase {
    /// Whether collaboration shows: turned on, or in a session already
    /// (one joined from the command line).
    pub(crate) fn collab_on(&self) -> bool {
        self.preferences.collab || self.session.is_some()
    }

    /// Turn collaboration on, or off (and forget its key).
    fn collab_set(&mut self, on: bool, cx: &mut Context<Self>) {
        self.collab_asking_off = false;
        let mut prefs = self.preferences;
        prefs.collab = on;
        self.apply_preferences(prefs, cx);
        if on {
            self.listen_nearby(cx);
            return;
        }
        self.end_share(cx);
        // A lab server's session too.
        self.session = None;
        self.viewer.peers.clear();
        self.nearby = None;
        self.nearby_open = false;
        if self.open_section == 4 {
            self.open_section = 0;
        }
        match vb_app::forget_collaboration() {
            Ok(()) => {
                let done = self.tr("协作已停用，钥匙已删除", "Collaboration off; its key is deleted");
                self.show_toast(done.to_string(), true, cx);
            }
            Err(e) => {
                let prefix = self.tr("协作已停用，但没删干净", "Collaboration off, but not all of it was deleted");
                self.show_toast(format!("{prefix}: {e}"), false, cx);
            }
        }
        self.dirty = true;
        cx.notify();
    }

    /// The workspace menu's 协作 section, under 计算 (01 A).
    pub(crate) fn collab_menu_section(&self, cx: &mut Context<Self>) -> Div {
        let on = self.preferences.collab;
        let option = |app: &Self, cx: &mut Context<Self>, id: &'static str, label: &'static str, selected: bool| {
            app.menu_control(id, cx)
                .flex_1()
                .h(px(30.0))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.0))
                .child(app.menu_dots(id, 1, selected))
                .child(div().text_size(px(11.0)).text_color(c(if selected { TEXT } else { TEXT_3 })).child(label))
        };
        let choice = |app: &Self, cx: &mut Context<Self>, id: &'static str, label: &'static str, red: bool| {
            app.menu_control(id, cx)
                .h(px(28.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(4.0))
                .children(red.then(|| ui::dot(c(LIVE), 5.0)))
                .child(div().text_size(px(11.0)).text_color(c(TEXT)).child(label))
        };
        let switch = div()
            .flex()
            .child(option(self, cx, "wm-collab-on", self.tr("启用", "On"), on).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    if !this.preferences.collab {
                        this.collab_set(true, cx);
                    }
                },
            )))
            .child(option(self, cx, "wm-collab-off", self.tr("停用", "Off"), !on).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    if this.preferences.collab {
                        this.collab_asking_off = true;
                        cx.notify();
                    }
                },
            )));
        let hint = if on {
            self.tr("已启用。协作在 COLLAB 页签。", "On. Collaboration is in the COLLAB tab.")
        } else {
            self.tr(
                "已停用。不联网找人，也不用这台设备的钥匙。",
                "Off. Nothing looks for people on the network; this device's key is not used.",
            )
        };
        let mut out = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(div().text_size(px(11.0)).text_color(c(TEXT_3)).child(self.tr("协作", "Collaboration")))
            .child(switch)
            .child(div().text_size(px(11.0)).text_color(c(TEXT_3)).child(ui::prose(hint)));
        if on && self.collab_asking_off {
            let sharing = self.share.is_some() || self.joined.is_some() || self.session.is_some();
            let mut ask = self
                .tr(
                    "停用会删掉这台设备的协作钥匙、认得的服务器与设备、分享缓存。再启用时是新身份，别人要重新核对。",
                    "Turning off deletes this device's collaboration key, the servers and devices it knows, and the shares' cache. Turned on again, it is a new device: others check the code again.",
                )
                .to_string();
            if sharing {
                ask.push_str(self.tr("正在分享，会先结束分享。", " The share in progress ends first."));
            }
            out = out
                .child(div().text_size(px(11.0)).text_color(c(TEXT_2)).child(ui::prose(ask)))
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(choice(self, cx, "wm-collab-off-yes", self.tr("停用并删除", "Turn off and delete"), true).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.collab_set(false, cx)),
                        ))
                        .child(choice(self, cx, "wm-collab-off-cancel", self.tr("取消", "Cancel"), false).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.collab_asking_off = false;
                                cx.notify();
                            }),
                        )),
                );
        }
        out
    }
}
