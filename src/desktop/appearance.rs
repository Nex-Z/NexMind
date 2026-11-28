use super::*;
use gpui_component::{Theme, ThemeMode};
use nexmind::appearance::Appearance;

pub(super) fn apply(choice: Appearance, window: &mut Window, cx: &mut App) {
    let mode = match choice {
        Appearance::System => ThemeMode::from(window.appearance()),
        Appearance::Midnight => ThemeMode::Dark,
        Appearance::Daylight => ThemeMode::Light,
    };
    Theme::change(mode, Some(window), cx);
    let dark = mode.is_dark();
    let color = |day, night| -> Hsla { rgba(if dark { night } else { day }).into() };
    // Daylight and Midnight surface and ink tokens from reference/src/styles.css.
    let theme = Theme::global_mut(cx);
    theme.background = color(0xfcfcfcff, 0x121212ff);
    theme.foreground = color(0x1c1c1cff, 0xf5f5f5ff);
    theme.sidebar = color(0xf5f5f5ff, 0x0e0e0eff);
    theme.sidebar_foreground = theme.foreground;
    theme.border = color(0x1c1c1c3d, 0x383838ff);
    theme.sidebar_border = color(0x1c1c1c1f, 0xf5f5f50f);
    theme.muted = color(0xefefefff, 0x1f1f1fff);
    theme.muted_foreground = color(0x1c1c1cad, 0xf5f5f5a8);
    theme.secondary = color(0xe3e3e3ff, 0x282828ff);
    theme.secondary_foreground = theme.foreground;
    theme.accent = color(0xe4e4e4ff, 0x202020ff);
    theme.accent_foreground = theme.foreground;
    theme.sidebar_accent = theme.accent;
    theme.secondary_hover = color(0xd8d8d8ff, 0x2c2c2cff);
    theme.popover = color(0xffffffff, 0x1f1f1fff);
    theme.popover_foreground = theme.foreground;
    theme.ring = color(0x0b6dd3ff, 0x459ffeff);
    theme.link = color(0x0b69ccff, 0x7fc0ffff);
    theme.primary = theme.foreground;
    theme.primary_foreground = theme.background;
    theme.danger = color(0xcd2834ff, 0xff5667ff);
    window.refresh();
}

pub(super) fn user_bubble(color: Option<&str>, cx: &App) -> (Hsla, Hsla) {
    let surface = match color {
        Some("green") => Some(0x008739),
        Some("blue") => Some(0x0076d4),
        Some("red") => Some(0xd43e3e),
        Some("orange") => Some(0xaf6100),
        Some("purple") => Some(0x8057c8),
        Some("cyan") => Some(0x008094),
        Some("pink") => Some(0xd03b73),
        Some("yellow") => Some(0xe9b61e),
        Some("teal") => Some(0x00846e),
        Some("coral") => Some(0xcd4826),
        Some("silver") => Some(0x70757c),
        Some("chrome") => Some(0x6e767f),
        _ => None,
    };
    if let Some(surface) = surface {
        let ink = if color == Some("yellow") {
            0x101410
        } else {
            0xffffff
        };
        return (rgb(surface).into(), rgb(ink).into());
    }
    if cx.theme().is_dark() {
        (rgb(0x5a5a5a).into(), rgb(0xf5f5f5).into())
    } else {
        (rgb(0x1c1c1c).into(), rgb(0xfcfcfc).into())
    }
}

impl Chat {
    pub(super) fn user_bubble_colors(&self, cx: &App) -> (Hsla, Hsla) {
        user_bubble(
            self.bubble_color
                .as_deref()
                .filter(|_| self.colored_bubbles),
            cx,
        )
    }
    pub(super) fn user_bubble_background(&self, surface: Hsla) -> Background {
        if !self.advanced_sidebar || !self.colored_bubbles {
            return surface.into();
        }
        let deep = match self.bubble_color.as_deref() {
            Some("green") => 0x00674b,
            Some("blue") => 0x3344d1,
            Some("red") => 0xb50640,
            Some("orange") => 0x964200,
            Some("purple") => 0x5735c7,
            Some("cyan") => 0x006183,
            Some("pink") => 0xac007e,
            Some("yellow") => 0xe29000,
            Some("teal") => 0x006564,
            Some("coral") => 0xb11b2a,
            Some("silver") => 0x575b63,
            Some("chrome") => 0x575b67,
            _ => return surface.into(),
        };
        linear_gradient(
            225.,
            linear_color_stop(surface, 0.),
            linear_color_stop(rgb(deep), 1.),
        )
    }
    pub(super) fn appearance_menu(&self, simple: bool, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let selected = self.appearance;
        let colored = self.colored_bubbles;
        let width = self.chat_width;
        Button::new("workspace-menu")
            .ghost()
            .when(simple, |button| {
                button
                    .with_size(px(36.))
                    .w(px(36.))
                    .h(px(36.))
                    .rounded(px(18.))
                    .bg(cx.theme().secondary)
                    .child(
                        gpui_component::Icon::new(gpui_component::IconName::User)
                            .with_size(px(16.)),
                    )
            })
            .when(!simple, |button| button.label("NexMind"))
            .tooltip("工作区设置")
            .dropdown_menu(move |mut menu, _, _cx| {
                if simple {
                    let routines = view.clone();
                    let map = view.clone();
                    menu = menu
                        .item(PopupMenuItem::new("任务与例程").on_click(move |_, w, cx| {
                            let _ = routines.update(cx, |chat, cx| chat.open_routines(w, cx));
                        }))
                        .item(PopupMenuItem::new("团队地图").on_click(move |_, w, cx| {
                            let _ = map.update(cx, |chat, cx| chat.open_team_map(w, cx));
                        }))
                        .separator();
                }
                let live = view.clone();
                menu = menu
                    .item(
                        PopupMenuItem::new("实时通话设置…").on_click(move |_, w, cx| {
                            let _ = live.update(cx, |chat, cx| chat.live_preferences_dialog(w, cx));
                        }),
                    )
                    .label("外观");
                for (choice, name) in [
                    (Appearance::System, "跟随系统"),
                    (Appearance::Daylight, "Daylight · 浅色"),
                    (Appearance::Midnight, "Midnight · 深色"),
                ] {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(name)
                            .checked(choice == selected)
                            .on_click(move |_, w, cx| {
                                let _ = view.update(cx, |chat, cx| {
                                    match chat.store.set_appearance(choice) {
                                        Ok(()) => {
                                            chat.appearance = choice;
                                            apply(choice, w, cx);
                                        }
                                        Err(e) => chat.error = e.to_string(),
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                }
                use nexmind::appearance::ChatWidth;
                menu = menu.label("聊天宽度");
                for (choice, name) in [
                    (ChatWidth::Standard, "标准"),
                    (ChatWidth::Wide, "宽"),
                    (ChatWidth::Full, "全宽"),
                ] {
                    let view = view.clone();
                    menu = menu.item(PopupMenuItem::new(name).checked(width == choice).on_click(
                        move |_, _, cx| {
                            let _ = view.update(cx, |chat, cx| {
                                match chat.store.set_chat_width(choice) {
                                    Ok(()) => chat.chat_width = choice,
                                    Err(error) => chat.error = error.to_string(),
                                }
                                cx.notify();
                            });
                        },
                    ));
                }
                let settings = view.clone();
                menu.item(
                    PopupMenuItem::new("用机器人颜色显示我的消息")
                        .checked(colored)
                        .on_click({
                            let v = view.clone();
                            move |_, _, cx| {
                                let _ = v.update(cx, |chat, cx| {
                                    match chat.store.set_colored_bubbles(!colored) {
                                        Ok(()) => chat.colored_bubbles = !colored,
                                        Err(e) => chat.error = e.to_string(),
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                )
                .item(
                    PopupMenuItem::new("高级模式")
                        .checked(
                            view.upgrade().is_some_and(|v| {
                                v.read(_cx).store.advanced_mode().unwrap_or(false)
                            }),
                        )
                        .on_click({
                            let v = view.clone();
                            move |_, _, cx| {
                                let _ = v.update(cx, |chat, cx| {
                                    match chat.store.set_advanced_mode(!chat.advanced_sidebar) {
                                        Ok(()) => chat.advanced_sidebar = !chat.advanced_sidebar,
                                        Err(e) => chat.error = e.to_string(),
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                )
                .separator()
                .item(PopupMenuItem::new("关于我…").on_click({
                    let v = view.clone();
                    move |_, w, cx| {
                        let _ = v.update(cx, |c, cx| c.open_about_me(w, cx));
                    }
                }))
                .item(PopupMenuItem::new("插件 · MCP 服务器…").on_click({
                    let v = view.clone();
                    move |_, w, cx| {
                        let _ = v.update(cx, |c, cx| c.open_plugins(None, w, cx));
                    }
                }))
                .item(PopupMenuItem::new("检测 Claude Code…").on_click({
                    let v = view.clone();
                    move |_, w, cx| {
                        let _ = v.update(cx, |c, cx| c.check_claude(w, cx));
                    }
                }))
                .item(PopupMenuItem::new("检测 Grok Build CLI…").on_click({
                    let v = view.clone();
                    move |_, w, cx| {
                        let _ = v.update(cx, |c, cx| c.check_grok(w, cx));
                    }
                }))
                .item(PopupMenuItem::new("模型连接…").on_click(move |_, w, cx| {
                    let _ = settings.update(cx, |chat, cx| chat.connection_dialog(w, cx));
                }))
                .item(PopupMenuItem::new("通用部门简报…").on_click({
                    let v = view.clone();
                    move |_, w, cx| {
                        let _ = v.update(cx, |c, cx| c.edit_team_brief("", w, cx));
                    }
                }))
                .item(PopupMenuItem::new("频道默认回复等待时间…").on_click({
                    let v = view.clone();
                    move |_, w, cx| {
                        let _ = v.update(cx, |c, cx| c.limit_dialog(None, w, cx));
                    }
                }))
            })
    }
}
