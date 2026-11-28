use super::*;
use gpui_component::popover::{Popover, PopoverState};
actions!(
    task_picker,
    [
        AcceptMatch,
        PreviousMatch,
        NextMatch,
        SaveTitle,
        CancelTitle
    ]
);

pub(super) fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", AcceptMatch, Some("DirectTaskPicker > Input")),
        KeyBinding::new("enter", SaveTitle, Some("InlineTaskTitle > Input")),
        KeyBinding::new("escape", CancelTitle, Some("InlineTaskTitle > Input")),
        KeyBinding::new("up", PreviousMatch, Some("DirectTaskPicker > Input")),
        KeyBinding::new("down", NextMatch, Some("DirectTaskPicker > Input")),
    ]);
}
fn open(
    view: &WeakEntity<Chat>,
    panel: &WeakEntity<PopoverState>,
    id: i64,
    w: &mut Window,
    cx: &mut App,
) {
    let _ = panel.update(cx, |p, cx| p.dismiss(w, cx));
    let _ = view.update(cx, |chat, cx| {
        chat.select(Thread::Bot(id), w, cx);
        chat.draft.focus_handle(cx).focus(w);
    });
}
impl Chat {
    fn edit_picker_title(&mut self, target: i64, w: &mut Window, cx: &mut Context<Self>) {
        self.picker_dismiss = None;
        let Some(task) = self.tasks.iter().find(|t| t.id == target) else {
            return;
        };
        self.picker_renaming = Some(target);
        let title = task.title.clone();
        self.picker_title
            .update(cx, |input, cx| input.set_value(title, w, cx));
        self.picker_title.focus_handle(cx).focus(w);
        cx.notify();
    }
    pub(super) fn finish_picker_title(
        &mut self,
        save: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.picker_renaming.take() else {
            return;
        };
        let text = self.picker_title.read(cx).value();
        let title = text.trim();
        if save
            && !title.is_empty()
            && self
                .tasks
                .iter()
                .any(|t| t.id == target && t.title != title)
        {
            if let Err(e) = self
                .store
                .rename_task(self.task_owner(target), target, title)
                .and_then(|()| self.reload_tree())
            {
                w.push_notification(e.to_string(), cx);
            }
        }
        cx.notify();
    }
    pub(super) fn task_menu(&self, id: i64, cx: &Context<Self>) -> impl IntoElement {
        let bot = self.task_owner(id);
        let view = cx.weak_entity();
        let filter = self.task_filter.clone();
        let on_change = view.clone();
        let current = self.tasks.iter().find(|t| t.id == id);
        let title = current
            .filter(|t| t.id < 0 || !self.bots.iter().any(|b| b.0 == bot && b.1 == t.title))
            .map_or("会话", |t| t.display_title());
        Popover::new("task-picker")
            .anchor(Corner::TopRight)
            .track_focus(&filter.focus_handle(cx))
            .trigger(
                Button::new("task-picker-trigger")
                    .compact()
                    .ghost()
                    .label(nexmind::replies::excerpt(title, 20))
                    .tooltip("切换机器人会话"),
            )
            .on_open_change(move |opened, w, cx| {
                if !*opened {
                    let _ = on_change.update(cx, |chat, cx| {
                        chat.picker_dismiss = None;
                        chat.finish_picker_title(true, w, cx);
                    });
                } else {
                    let _ = on_change.update(cx, |chat, cx| {
                        chat.task_match = 0;
                        chat.task_filter
                            .update(cx, |input, cx| input.set_value("", w, cx));
                    });
                }
            })
            .content(move |_, w, pcx| {
                let mut sheet = v_flex()
                    .w(px(330.).min(w.viewport_size().width - px(24.)))
                    .gap_1()
                    .key_context("DirectTaskPicker");
                let Some(chat) = view.upgrade() else {
                    return sheet;
                };
                let chat = chat.read(pcx);
                let needle = filter.read(pcx).value().trim().to_lowercase();
                let mut list = v_flex()
                    .id("task-picker-items")
                    .max_h(px(320.).min(w.viewport_size().height * 0.48))
                    .overflow_y_scroll();
                let folders = chat
                    .tree
                    .folders
                    .iter()
                    .filter(|p| p.bot == bot)
                    .map(Some)
                    .chain(std::iter::once(None));
                let mut ids = Vec::new();

                let panel = pcx.weak_entity();
                for folder in folders {
                    let folder_id = folder.map(|p| p.id);
                    let grouped = folder.is_some_and(|p| p.name.to_lowercase().contains(&needle));
                    let mut tasks = chat
                        .tasks
                        .iter()
                        .filter(|t| {
                            t.bot == bot
                                && t.project == folder_id
                                && (grouped
                                    || needle.is_empty()
                                    || t.title.to_lowercase().contains(&needle)
                                    || t.display_title().to_lowercase().contains(&needle))
                        })
                        .collect::<Vec<_>>();
                    if !needle.is_empty() && !grouped {
                        tasks.sort_by_key(|t| {
                            !t.display_title().to_lowercase().starts_with(&needle)
                        });
                    }
                    if tasks.is_empty() {
                        continue;
                    }
                    if let Some(p) = folder {
                        list = list.child(
                            h_flex()
                                .gap_1()
                                .text_xs()
                                .text_color(pcx.theme().muted_foreground)
                                .child(folder_icons::symbol(p.emoji.as_deref().unwrap_or("")))
                                .child(p.name.clone()),
                        );
                    }
                    for t in tasks {
                        let target = t.id;
                        let v = view.clone();
                        let pop = panel.clone();
                        let index = ids.len();
                        ids.push(target);
                        if chat.picker_renaming == Some(target) {
                            let save = view.clone();
                            let cancel = view.clone();
                            list = list.child(
                                div()
                                    .key_context("InlineTaskTitle")
                                    .on_action(move |_: &SaveTitle, w, cx| {
                                        let _ = save.update(cx, |c, cx| {
                                            c.finish_picker_title(true, w, cx);
                                            c.task_filter.focus_handle(cx).focus(w);
                                        });
                                    })
                                    .on_action(move |_: &CancelTitle, w, cx| {
                                        let _ = cancel.update(cx, |c, cx| {
                                            c.finish_picker_title(false, w, cx);
                                            c.task_filter.focus_handle(cx).focus(w);
                                        });
                                    })
                                    .child(Input::new(&chat.picker_title)),
                            );
                            continue;
                        }
                        let context = view.clone();
                        let row = Button::new(("pick-task", target as usize))
                            .compact()
                            .ghost()
                            .justify_start()
                            .w_full()
                            .selected(index == chat.task_match)
                            .when(target == id, |button| {
                                button.icon(gpui_component::IconName::Check)
                            })
                            .child(div().truncate().child(t.display_title().to_owned()))
                            .when_some(task_state::status(t), |b, s| {
                                b.child(
                                    div()
                                        .text_xs()
                                        .text_color(pcx.theme().muted_foreground)
                                        .child(s),
                                )
                            })
                            .tooltip(t.closed_by.as_ref().map_or_else(
                                || "单击切换，双击或右键重命名".to_owned(),
                                |name| format!("由 {name} 标记完成。双击或右键重命名"),
                            ))
                            .on_click(move |ev, w, cx| {
                                if ev.is_keyboard() {
                                    open(&v, &pop, target, w, cx);
                                    return;
                                }
                                let pop = pop.clone();
                                let _ = v.update(cx, |c, cx| {
                                    if ev.click_count() > 1 {
                                        c.edit_picker_title(target, w, cx);
                                        return;
                                    }
                                    if c.selected != Some(Thread::Bot(target)) {
                                        c.select(Thread::Bot(target), w, cx);
                                    }
                                    c.picker_dismiss = Some(cx.spawn_in(w, async move |_, cx| {
                                        cx.background_executor()
                                            .timer(std::time::Duration::from_millis(500))
                                            .await;
                                        let _ = pop.update_in(cx, |p, w, cx| p.dismiss(w, cx));
                                    }));
                                });
                            });
                        list = list.child(
                            div()
                                .on_mouse_down(MouseButton::Right, move |_, w, cx| {
                                    cx.stop_propagation();
                                    let _ = context
                                        .update(cx, |c, cx| c.edit_picker_title(target, w, cx));
                                })
                                .child(row),
                        );
                    }
                }
                if ids.is_empty() {
                    list = list.child(
                        div()
                            .p_2()
                            .text_color(pcx.theme().muted_foreground)
                            .child("没有匹配的会话"),
                    );
                }
                let target = ids.get(chat.task_match).or_else(|| ids.first()).copied();
                let count = ids.len();
                let up = view.clone();
                let down = view.clone();
                let v = view.clone();
                let pop = panel.clone();
                sheet = sheet
                    .on_action(move |_: &AcceptMatch, w, cx| {
                        if let Some(t) = target {
                            open(&v, &pop, t, w, cx);
                        }
                    })
                    .on_action(move |_: &PreviousMatch, _, cx| {
                        let _ = up.update(cx, |c, cx| {
                            c.task_match = c.task_match.saturating_sub(1);
                            cx.notify();
                        });
                    })
                    .on_action(move |_: &NextMatch, _, cx| {
                        let _ = down.update(cx, |c, cx| {
                            c.task_match = (c.task_match + 1).min(count.saturating_sub(1));
                            cx.notify();
                        });
                    })
                    .child(Input::new(&filter))
                    .child(list);
                let new = view.clone();
                let new_panel = panel.clone();
                let rename = view.clone();
                sheet.child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("picker-new")
                                .compact()
                                .ghost()
                                .label("新建会话")
                                .on_click(move |_, w, cx| {
                                    let _ = new_panel.update(cx, |p, cx| p.dismiss(w, cx));
                                    let _ = new.update(cx, |c, cx| c.quick_task(bot, None, w, cx));
                                }),
                        )
                        .child(
                            Button::new("picker-rename")
                                .compact()
                                .ghost()
                                .label("重命名会话")
                                .on_click(move |_, w, cx| {
                                    let _ = panel.update(cx, |p, cx| p.dismiss(w, cx));
                                    let _ = rename.update(cx, |c, cx| {
                                        c.task_title_dialog(bot, Some(id), w, cx)
                                    });
                                }),
                        ),
                )
            })
    }
}

impl Chat {
    pub(super) fn new_task_button(&self, id: i64, cx: &Context<Self>) -> Button {
        let bot = self.task_owner(id);
        Button::new("quick-new-task")
            .compact()
            .ghost()
            .icon(gpui_component::IconName::Plus)
            .tooltip("新建会话")
            .on_click(cx.listener(move |chat, _, w, cx| {
                let project = chat
                    .tasks
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.project);
                chat.quick_task(bot, project, w, cx);
            }))
    }
    pub(super) fn simple_switcher(
        &self,
        bot: i64,
        id: Option<i64>,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let now = task_state::now();
        let mut tasks: Vec<_> = self
            .tasks
            .iter()
            .filter(|t| t.bot == bot && t.shown_in_switcher(id.unwrap_or(bot), now))
            .map(|t| (Some(t.id), t.display_title()))
            .collect();
        if id.is_none() {
            tasks.push((None, "新建对话"));
        }
        if tasks.len() < 2 {
            return div().into_any_element();
        }
        if self.switch_options.is_empty() {
            let title = tasks
                .iter()
                .find(|(key, _)| *key == id)
                .map_or("会话", |(_, text)| *text)
                .to_owned();
            let ids: Vec<_> = tasks.iter().map(|(key, _)| *key).collect();
            let open = move |chat: &mut Chat, w: &mut Window, cx: &mut Context<Chat>| {
                chat.switch_options = ids.iter().map(|&key| (key, cx.focus_handle())).collect();
                if let Some(index) = ids.iter().position(|&key| key == id) {
                    let scroll = chat.switch_scroll.clone();
                    let focus = chat.switch_options[index].1.clone();
                    w.on_next_frame(move |w, _| {
                        focus.focus(w);
                        // The first prepaint establishes the horizontal viewport.
                        w.on_next_frame(move |w, _| {
                            scroll.scroll_to_item(index);
                            w.refresh();
                        });
                        w.refresh();
                    });
                }
                cx.notify();
            };
            let activate = open.clone();
            return div()
                .id("simple-thread-trigger-focus")
                .track_focus(&self.switch_trigger)
                .on_key_down(cx.listener(move |chat, event: &KeyDownEvent, w, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        activate(chat, w, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    Button::new("simple-thread-switch")
                        .tab_stop(false)
                        .compact()
                        .ghost()
                        .tooltip(title.clone())
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(div().text_color(cx.theme().muted_foreground).child("·"))
                                .child(div().min_w_0().max_w(px(180.)).truncate().child(title))
                                .child(
                                    gpui_component::Icon::new(
                                        gpui_component::IconName::ChevronDown,
                                    )
                                    .size(px(12.))
                                    .text_color(cx.theme().muted_foreground),
                                ),
                        )
                        .on_click(cx.listener(move |chat, _, w, cx| open(chat, w, cx))),
                )
                .into_any_element();
        }
        let mut row = h_flex()
            .id("simple-thread-options")
            .track_scroll(&self.switch_scroll)
            .min_w_0()
            .max_w((window.viewport_size().width - px(316.)).clamp(px(70.), px(540.)))
            .overflow_x_scroll()
            .gap_1()
            .on_mouse_down_out(cx.listener(|chat, _, _, cx| {
                chat.switch_options.clear();
                cx.notify();
            }))
            .on_key_down(cx.listener(move |chat, e: &KeyDownEvent, w, cx| {
                let Some(i) = chat
                    .switch_options
                    .iter()
                    .position(|(_, h)| h.is_focused(w))
                else {
                    return;
                };
                let last = chat.switch_options.len() - 1;
                let next = match e.keystroke.key.as_str() {
                    "left" => i.saturating_sub(1),
                    "right" => (i + 1).min(last),
                    "home" => 0,
                    "end" => last,
                    "enter" | "space" => {
                        let target = chat.switch_options[i].0;
                        if target != id
                            && let Some(target) = target
                        {
                            chat.select(Thread::Bot(target), w, cx);
                        }
                        chat.switch_options.clear();
                        let trigger = chat.switch_trigger.clone();
                        w.on_next_frame(move |w, _| trigger.focus(w));
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    "escape" => {
                        chat.switch_options.clear();
                        let trigger = chat.switch_trigger.clone();
                        w.on_next_frame(move |w, _| trigger.focus(w));
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    _ => return,
                };
                chat.switch_scroll.scroll_to_item(next);
                chat.switch_options[next].1.focus(w);
                cx.stop_propagation();
                cx.notify();
            }));
        let mut title_wrapper = cx
            .text_system()
            .line_wrapper(window.text_style().font(), px(13.));
        for (index, (target, title)) in tasks.into_iter().enumerate() {
            let Some((_, focus)) = self.switch_options.iter().find(|(key, _)| *key == target)
            else {
                continue;
            };
            row = row.child(
                div()
                    .id(("simple-thread-focus", index))
                    .flex_shrink_0()
                    .track_focus(focus)
                    .child(
                        Button::new(("simple-thread", index))
                            .tab_stop(false)
                            .compact()
                            .ghost()
                            .selected(target == id)
                            .rounded(px(14.))
                            .h(px(28.))
                            .px(px(12.))
                            .max_w(px(168.))
                            .tooltip(title.to_owned())
                            .child(
                                div()
                                    .max_w(px(144.))
                                    .truncate()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .child(title_wrapper.truncate_line(
                                        title.to_owned().into(),
                                        px(144.),
                                        "…",
                                        &mut Vec::new(),
                                    )),
                            )
                            .on_click(cx.listener(move |chat, _, w, cx| {
                                if target != id
                                    && let Some(target) = target
                                {
                                    chat.select(Thread::Bot(target), w, cx);
                                }
                                chat.switch_options.clear();
                                let trigger = chat.switch_trigger.clone();
                                w.on_next_frame(move |w, _| trigger.focus(w));
                                cx.notify();
                            })),
                    ),
            );
        }
        let scroll = self.switch_scroll.clone();
        let edges = canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                let hidden = -scroll.offset().x;
                let remaining = scroll.max_offset().width - hidden;
                let width = px(40.).min(bounds.size.width / 2.);
                let color = cx.theme().background;
                for (distance, x, angle) in [
                    (hidden, bounds.left(), 90.),
                    (remaining, bounds.right() - width, 270.),
                ] {
                    if distance > px(1.) {
                        w.paint_quad(fill(
                            Bounds::new(point(x, bounds.top()), size(width, bounds.size.height)),
                            linear_gradient(
                                angle,
                                linear_color_stop(color, 0.),
                                linear_color_stop(color.opacity(0.), 1.),
                            ),
                        ));
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        h_flex()
            .min_w_0()
            .child(div().relative().min_w_0().child(row).child(edges))
            .child(self.new_task_button(id.unwrap_or(bot), cx))
            .into_any_element()
    }
}
