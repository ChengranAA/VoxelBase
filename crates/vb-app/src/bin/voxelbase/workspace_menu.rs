//! Workspace preferences and the toolbar menu.

use super::*;
use vb_app::dots::{DotField, Form, Ink};

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Language {
    #[serde(rename = "zh-CN")]
    #[default]
    Chinese,
    #[serde(rename = "en")]
    English,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum MotionLevel {
    Off,
    Reduced,
    #[default]
    Full,
}

/// `interface.json`: `{"language": "zh-CN" | "en", "motion": "off" |
/// "reduced" | "full", "collab": false | true, "ctl": false | true}`.
/// Collaboration is off until turned on in the menu (board CollabSwitch
/// R1); so is command-line control (board Ctl 01 A).
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub language: Language,
    pub motion: MotionLevel,
    pub collab: bool,
    pub ctl: bool,
}

impl Preferences {
    fn path() -> PathBuf {
        vb_app::config::path("interface.json")
    }

    /// Before JSON: `interface.txt`, `language=en` and `motion=…` lines.
    fn legacy(text: &str) -> Self {
        let mut prefs = Self::default();
        for line in text.lines() {
            match line {
                "language=en" => prefs.language = Language::English,
                "motion=off" => prefs.motion = MotionLevel::Off,
                "motion=reduced" => prefs.motion = MotionLevel::Reduced,
                _ => {}
            }
        }
        prefs
    }

    pub(crate) fn load() -> Self {
        let prefs = vb_app::config::load(&Self::path(), Self::legacy).unwrap_or_default();
        vb_app::i18n::set_english(prefs.language == Language::English);
        prefs
    }

    fn save(self) -> std::io::Result<()> {
        vb_app::config::save(&Self::path(), &self)
    }
}

impl VoxelBase {
    pub(super) fn workspace_modal(&self) -> bool {
        self.workspace_menu_open
            || self.leaving
            || self.nav.guard.as_ref().is_some_and(|g| g.sheet())
    }

    pub(super) fn tr(&self, zh: &'static str, en: &'static str) -> &'static str {
        match self.preferences.language {
            Language::Chinese => zh,
            Language::English => en,
        }
    }

    pub(super) fn quick_name(&self, action: vb_app::quick::QuickAction) -> &'static str {
        self.tr(action.name(), action.english())
    }

    pub(super) fn apply_preferences(&mut self, prefs: Preferences, cx: &mut Context<Self>) {
        self.preferences = prefs;
        vb_app::i18n::set_english(prefs.language == Language::English);
        self.motion.set_level(prefs.motion);
        self.logo = None;
        self.fill_touches.clear();
        self.clear_start_glass();
        if let Err(error) = prefs.save() {
            let prefix = self.tr("无法保存界面设置", "Could not save interface preferences");
            self.show_toast(format!("{prefix}: {error}"), false, cx);
        }
        cx.notify();
    }

    pub(super) fn menu_dots(&self, id: &'static str, count: usize, selected: bool) -> impl IntoElement {
        let hovered = self.workspace_menu_hover.filter(|(key, _)| *key == id);
        let age = hovered.map(|(_, since)| since.elapsed().as_secs_f32());
        let animated = !self.motion.reduced
            && age.is_some_and(|t| f64::from(t) < vb_app::motion::MENU_DOTS.secs());
        let mut field = DotField::row(std::iter::repeat_n(
            Ink::Paper(if hovered.is_some() || selected {
                1.0
            } else {
                0.38
            }),
            count,
        ));
        if let Some(age) = age.filter(|_| animated) {
            field.form = Some(
                (0..count)
                    .map(|i| {
                        let t = ((age - i as f32 * 0.06) / 0.28).clamp(0.0, 1.0);
                        Form {
                            dy: -3.5 * (t * std::f32::consts::PI).sin(),
                            ..Form::default()
                        }
                    })
                    .collect(),
            );
        }
        let dots = ui::field(field).dot(3.0).gap(3.0);
        if animated { dots.animate() } else { dots }
    }

    pub(super) fn menu_control(&self, id: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        ui::probe_button(div(), id)
            .id(id)
            .cursor_pointer()
            .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                if *inside {
                    this.workspace_menu_hover = Some((id, super::clock::Instant::now()));
                } else if this
                    .workspace_menu_hover
                    .is_some_and(|(current, _)| current == id)
                {
                    this.workspace_menu_hover = None;
                }
                cx.notify();
            }))
    }

    pub(super) fn workspace_menu_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.menu_button(32.0, cx)
    }

    /// The same menu from the start page's footer (it has no rail).
    pub(super) fn start_menu_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.menu_button(26.0, cx)
    }

    fn menu_button(&self, side: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.tr("工作区菜单", "Workspace menu");
        self.menu_control("workspace-menu", cx)
            .size(px(side))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .child(self.menu_dots("workspace-menu", 3, self.workspace_menu_open))
            .tooltip(move |_, cx| cx.new(|_| ui::Tip(label.into(), "".into())).into())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.workspace_menu_open = true;
                this.menu = None;
                this.leave_file_filter();
                cx.notify();
            }))
    }

    pub(super) fn workspace_menu_panel(
        &self,
        layout: &Layout,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.workspace_menu_open {
            return None;
        }
        let option = |app: &Self, cx: &mut Context<Self>, id, label, selected| {
            app.menu_control(id, cx)
                .flex_1()
                .h(px(30.0))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.0))
                .child(app.menu_dots(id, 1, selected))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(c(if selected { TEXT } else { TEXT_3 }))
                        .child(label),
                )
        };
        let mut languages = div().flex();
        for (id, text, value) in [
            ("wm-zh", "简体中文", Language::Chinese), // i18n: data
            ("wm-en", "English", Language::English),
        ] {
            languages = languages.child(
                option(self, cx, id, text, self.preferences.language == value).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.apply_preferences(
                            Preferences {
                                language: value,
                                ..this.preferences
                            },
                            cx,
                        );
                    }),
                ),
            );
        }
        let mut levels = div().flex();
        for (id, text, value) in [
            ("wm-off", self.tr("关闭", "Off"), MotionLevel::Off),
            (
                "wm-reduced",
                self.tr("轻量", "Reduced"),
                MotionLevel::Reduced,
            ),
            ("wm-full", self.tr("完整", "Full"), MotionLevel::Full),
        ] {
            levels = levels.child(
                option(self, cx, id, text, self.preferences.motion == value).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.apply_preferences(
                            Preferences {
                                motion: value,
                                ..this.preferences
                            },
                            cx,
                        );
                    },
                )),
            );
        }
        let hint = match self.preferences.motion {
            MotionLevel::Off => self.tr(
                "装饰动画静止，进度和状态照常更新。",
                "Decorative motion stops. Progress and status still update.",
            ),
            MotionLevel::Reduced => self.tr(
                "保留操作反馈，暂停背景律动。",
                "Interaction feedback stays. Ambient motion pauses.",
            ),
            MotionLevel::Full => self.tr(
                "保留背景律动、字标动效和操作反馈。",
                "Ambient motion, wordmark animation and interaction feedback.",
            ),
        };
        let scale = self.scale as f32;
        // The atlas page: the float widens as its page comes in.
        let k = self.atlas_page_k();
        let page = self.regions.page;
        let rail = layout.rail;
        // From the rail's foot; on the start page, above its footer.
        let (left, bottom) = if self.start {
            (px(16.0), px(44.0))
        } else {
            (
                px((rail.x + rail.w) as f32 / scale + 8.0),
                px((self.frame_size.1 - rail.y - rail.h) as f32 / scale),
            )
        };
        // The menu body (board Rhythm / ComputeMenu / Pointer 05‴ A).
        let menu = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3))
                    .child(self.tr("界面语言", "Interface language")),
            )
            .child(languages)
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3))
                    .child(self.tr("动效", "Motion")),
            )
            .child(levels)
            .child(
                div()
                    .min_h(px(30.0))
                    .text_size(px(11.0))
                    .text_color(c(TEXT_3))
                    .child(ui::prose(hint)),
            )
            // 计算: on / off, and deleting its environment
            // (board ComputeMenu).
            .child(div().h(px(1.0)).bg(line(0.12)))
            .child(self.compute_menu_section(cx))
            // 协作: on / off; off deletes its key (board CollabSwitch).
            .child(div().h(px(1.0)).bg(line(0.12)))
            .child(self.collab_menu_section(cx))
            // 命令行控制: on / off (board Ctl 01 A).
            .child(div().h(px(1.0)).bg(line(0.12)))
            .child(self.ctl_menu_section(cx))
            // 图谱 ›: the atlas page (board Pointer 05‴ A).
            .child(div().h(px(1.0)).bg(line(0.12)))
            .child(
                self.menu_control("wm-atlases", cx)
                    .h(px(30.0))
                    .pr(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(self.menu_dots("wm-atlases", 3, false))
                    .child(div().text_size(px(12.0)).child(self.tr("图谱", "Atlases")))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(c(TEXT_4))
                            .child(self.atlas_count()),
                    )
                    .child(ui::mono("›", 12.0).text_color(c(TEXT_3)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.atlas_page_open(true);
                        cx.notify();
                    })),
            )
            .when(!self.start, |d| {
                d.child(div().h(px(1.0)).bg(line(0.12))).child(
                    self.menu_control("wm-start", cx)
                        .h(px(30.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(self.menu_dots("wm-start", 3, false))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .child(self.tr("返回起始页", "Return to Start")),
                        )
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.request_start(cx)),
                        ),
                )
            });
        let menu_w = 236.0;
        let page_w = 376.0;
        let (flow, over) = if page {
            let flow = div()
                .relative()
                .left(px(page_w * (1.0 - k)))
                .opacity(k)
                .child(self.atlas_page(cx));
            let over = (k < 1.0).then(|| {
                div()
                    .absolute()
                    .top(px(12.0))
                    .left(px(12.0 - menu_w * k))
                    .w(px(menu_w))
                    .opacity(1.0 - k)
                    .child(menu)
            });
            (flow, over)
        } else {
            let flow = div()
                .relative()
                .left(px(-menu_w * k))
                .opacity(1.0 - k)
                .child(menu);
            let over = (k > 0.0).then(|| {
                div()
                    .absolute()
                    .top(px(12.0))
                    .left(px(12.0 + page_w * (1.0 - k)))
                    .w(px(page_w))
                    .opacity(k)
                    .child(self.atlas_page(cx))
            });
            (flow, over)
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("workspace-menu-dismiss")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.workspace_menu_open = false;
                                this.regions.page = false;
                                this.workspace_menu_hover = None;
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    ui::probe(ui::glass(8.0), ui::Probe::Float, "workspace-menu")
                        .id("workspace-menu-panel")
                        .occlude()
                        .absolute()
                        .left(left)
                        .bottom(bottom)
                        .w(px(260.0 + 140.0 * k))
                        .p(px(12.0))
                        .overflow_hidden()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        // The menu slides out left as the atlas page slides in
                        // from the right (05‴ A): both are there while they
                        // pass; the one arriving sets the height.
                        .child(flow)
                        .children(over),
                ),
        )
    }
}
