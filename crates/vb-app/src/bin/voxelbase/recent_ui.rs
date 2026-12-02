//! Taking a card off the start page's recent list (board Idle 02 B): the
//! right button opens two choices, “remove from recent” and “forget this
//! folder”, which also forgets what the folder remembered; ⌫ and ⇧⌫ do
//! the same for the card under the pointer.

use super::*;

const MENU_W: f32 = 210.0;

impl VoxelBase {
    /// Take recent card `k` off; `forget` also drops the folder's memory.
    pub(crate) fn drop_recent(&mut self, k: usize, forget: bool, cx: &mut Context<Self>) {
        self.nav.recent_menu = None;
        self.nav.recent_hover = None;
        let Some(r) = self.recents.get(k) else {
            return;
        };
        let path = r.path.clone();
        if let Err(e) = vb_app::recent::remove(&vb_app::recent::default_path(), &path) {
            log::warn!("recent: {e}");
        }
        if forget {
            let file = vb_app::laid::Memory::default_path();
            for folder in [path.clone(), vb_app::files::workspace_root(&path)] {
                if let Err(e) = self.laid_memory.forget(&file, &folder) {
                    log::warn!("laid: {e}");
                }
            }
        }
        self.recents.remove(k);
        cx.notify();
    }

    /// The two choices for a recent card, where the right button was
    /// pressed.
    pub(crate) fn recent_menu_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (k, at) = self.nav.recent_menu?;
        let r = self.recents.get(k)?;
        let folder = r.path.is_dir();
        let item = |id: &'static str, label: &'static str, key: &'static str| {
            ui::hit(id)
                .h(px(30.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .rounded(px(4.0))
                .text_size(px(12.0))
                .text_color(c(TEXT))
                .cursor_pointer()
                .hover(|s| s.bg(line(0.08)))
                .child(div().flex_1().child(label))
                .child(ui::mono(key, 10.0).text_color(c(TEXT_4)))
        };
        let remove = item(
            "recent-remove",
            self.tr("从最近里去掉", "Remove from recent"),
            "⌫",
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.drop_recent(k, false, cx)));
        let forget = folder.then(|| {
            item(
                "recent-forget",
                self.tr("忘记这个文件夹", "Forget this folder"),
                "⇧⌫",
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.drop_recent(k, true, cx)))
        });
        let hint = folder.then(|| {
            div()
                .px(px(10.0))
                .pt(px(2.0))
                .pb(px(4.0))
                .text_size(px(11.0))
                .text_color(c(TEXT_4))
                .child(ui::prose(self.tr(
                    "“忘记”连它记住的设置一起删；文件夹里的数据不动。",
                    "Forgetting also drops what it remembered; the data in the folder stays.",
                )))
        });
        let rows = 1 + 2 * usize::from(folder);
        let scale = self.scale as f32;
        let (win_w, win_h) = (
            self.frame_size.0 as f32 / scale,
            self.frame_size.1 as f32 / scale,
        );
        let h = 8.0 + rows as f32 * 32.0 + 12.0;
        let x = at.0.min(win_w - MENU_W - 8.0).max(8.0);
        let y = at.1.min(win_h - h - 8.0).max(8.0);
        let menu = ui::probe(ui::glass(8.0), ui::Probe::Float, "recent-menu")
            .id("recent-menu")
            .occlude()
            .w(px(MENU_W))
            .p(px(4.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(remove)
            .children(forget)
            .children(hint);
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("recent-menu-dismiss")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.nav.recent_menu = None;
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                this.nav.recent_menu = None;
                                cx.notify();
                            }),
                        ),
                )
                .child(div().absolute().left(px(x)).top(px(y)).child(menu)),
        )
    }
}
