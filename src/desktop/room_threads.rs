use super::*;
use gpui_component::dialog::DialogButtonProps;
use nexmind::room_threads::{RoomThread, RoomThreadPatch};

impl Chat {
    pub(super) fn room_sidebar_thread(&self, room: i64) -> Thread {
        if let Some(Thread::Channel(id)) = self.selected
            && self.room_tasks.iter().any(|t| t.room == room && t.id == id)
        {
            return Thread::Channel(id);
        }
        Thread::Channel(
            self.room_tasks
                .iter()
                .find(|t| t.room == room && t.selected)
                .map_or(room, |t| t.id),
        )
    }
    pub(super) fn new_room_task(&mut self, id: i64, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(feed) = &self.feed
            && w.viewport_size().width >= px(768.)
        {
            self.show_room(feed.room, w, cx);
            return;
        }
        match self
            .store
            .room_owner(id)
            .and_then(|room| self.store.create_room_thread(room, "", true))
        {
            Ok(next) => {
                self.select(Thread::Channel(next), w, cx);
                self.draft.focus_handle(cx).focus(w);
            }
            Err(e) => w.push_notification(e.to_string(), cx),
        }
    }
    pub(super) fn patch_room(
        &mut self,
        room: i64,
        id: i64,
        patch: RoomThreadPatch,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self
            .store
            .patch_room_thread(room, id, patch)
            .and_then(|()| self.store.room_threads())
        {
            Ok(tasks) => {
                self.room_tasks = tasks;
                self.rebuild_feed(cx);
                self.load_feed(true, cx);
                cx.notify();
                true
            }
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                false
            }
        }
    }
    fn rename_room_thread(&self, room: i64, id: i64, w: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.room_tasks.iter().find(|t| t.id == id) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(w, cx).default_value(task.title.clone()));
        let focus = input.focus_handle(cx);
        let view = cx.weak_entity();
        w.open_dialog(cx, move |d, _, _| {
            let input = input.clone();
            let view = view.clone();
            d.title("重命名会话")
                .child(Input::new(&input))
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("保存")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    let title = input.read(cx).value().to_string();
                    view.update(cx, |chat, cx| {
                        chat.patch_room(
                            room,
                            id,
                            RoomThreadPatch {
                                title: Some(title),
                                ..Default::default()
                            },
                            w,
                            cx,
                        )
                    })
                    .unwrap_or(true)
                })
        });
        focus.focus(w);
    }
    pub(super) fn room_thread_row(&self, t: &RoomThread, cx: &Context<Self>) -> AnyElement {
        let (id, closed, pinned) = (t.id, t.closed.is_some(), t.pinned);
        let title = nexmind::tasks::localized_title(&t.title);
        let text = if closed {
            format!("✓ {title}")
        } else if pinned {
            format!("★ {title}")
        } else {
            title.to_owned()
        };
        let text = if t.unread {
            format!("● {text}")
        } else {
            text
        };
        let row = Button::new(("room-thread-row", id as usize))
            .ghost()
            .compact()
            .w_full()
            .justify_start()
            .selected(self.selected == Some(Thread::Channel(id)))
            .label(text)
            .on_click(cx.listener(move |chat, _, w, cx| chat.select(Thread::Channel(id), w, cx)));
        self.room_card_actions(t, row, "room-thread-actions", cx)
    }
    pub(super) fn room_card_actions(
        &self,
        t: &RoomThread,
        row: impl IntoElement,
        key: &'static str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let actions = self.room_menu_actions(t, cx);
        div()
            .id((key, t.id as usize))
            .child(
                div()
                    .child(row)
                    .context_menu(move |menu, _, _| actions(menu)),
            )
            .into_any_element()
    }
    pub(super) fn room_menu_actions(
        &self,
        t: &RoomThread,
        cx: &Context<Self>,
    ) -> impl Fn(gpui_component::menu::PopupMenu) -> gpui_component::menu::PopupMenu + use<> {
        let (room, id, closed, pinned, archived) = (
            t.room,
            t.id,
            t.closed.is_some(),
            t.pinned,
            t.archived.is_some(),
        );
        let view = cx.weak_entity();
        let deletable = self
            .room_tasks
            .iter()
            .filter(|t| t.room == room)
            .take(2)
            .count()
            > 1;
        move |menu| {
            let rename = view.clone();
            let close = view.clone();
            let pin = view.clone();
            let archive = view.clone();
            menu.item(PopupMenuItem::new("重命名会话").on_click(move |_, w, cx| {
                let _ = rename.update(cx, |c, cx| c.rename_room_thread(room, id, w, cx));
            }))
            .item(
                PopupMenuItem::new(if closed {
                    "重新打开"
                } else {
                    "标记为已完成"
                })
                .on_click(move |_, w, cx| {
                    let _ = close.update(cx, |c, cx| {
                        c.patch_room(
                            room,
                            id,
                            RoomThreadPatch {
                                closed: Some(!closed),
                                ..Default::default()
                            },
                            w,
                            cx,
                        )
                    });
                }),
            )
            .item(
                PopupMenuItem::new(if pinned {
                    "取消置顶"
                } else {
                    "置顶会话"
                })
                .on_click(move |_, w, cx| {
                    let _ = pin.update(cx, |c, cx| {
                        c.patch_room(
                            room,
                            id,
                            RoomThreadPatch {
                                pinned: Some(!pinned),
                                ..Default::default()
                            },
                            w,
                            cx,
                        )
                    });
                }),
            )
            .item(
                PopupMenuItem::new(if archived {
                    "恢复会话"
                } else {
                    "归档会话"
                })
                .on_click(move |_, w, cx| {
                    let at = (!archived).then(|| chrono::Utc::now().timestamp_millis() as f64);
                    let _ = archive.update(cx, |c, cx| {
                        c.patch_room(
                            room,
                            id,
                            RoomThreadPatch {
                                archived: Some(at),
                                ..Default::default()
                            },
                            w,
                            cx,
                        )
                    });
                }),
            )
            .when(deletable, |menu| {
                let delete = view.clone();
                menu.separator()
                    .item(PopupMenuItem::new("删除会话").on_click(move |_, w, cx| {
                        let _ = delete.update(cx, |c, cx| {
                            c.confirm_task_delete(room, Thread::Channel(id), w, cx)
                        });
                    }))
            })
        }
    }
    pub(super) fn room_task_menu(&self, id: i64, cx: &Context<Self>) -> impl IntoElement {
        let active = self.room_tasks.iter().find(|t| t.id == id);
        let room = active.map_or(id, |t| t.room);
        let title = active.map_or("会话", |t| nexmind::tasks::localized_title(&t.title));
        let view = cx.weak_entity();
        let entries = self
            .room_tasks
            .iter()
            .filter(|t| t.room == room)
            .map(|t| {
                (
                    t.id,
                    nexmind::tasks::localized_title(&t.title).to_owned(),
                    t.closed.is_some(),
                )
            })
            .collect::<Vec<_>>();
        Button::new("room-task-picker")
            .compact()
            .ghost()
            .label(excerpt(title, 20))
            .tooltip("切换频道会话")
            .dropdown_menu_with_anchor(Corner::TopRight, move |mut menu, _, _| {
                for (key, name, closed) in &entries {
                    let key = *key;
                    let view = view.clone();
                    let name = if *closed {
                        format!("✓ {name}")
                    } else {
                        name.clone()
                    };
                    menu = menu.item(PopupMenuItem::new(name).checked(key == id).on_click(
                        move |_, w, cx| {
                            let _ = view.update(cx, |c, cx| c.select(Thread::Channel(key), w, cx));
                        },
                    ));
                }
                menu
            })
    }
}

pub(super) fn updated_label(at: i64, now: i64) -> String {
    if at <= 0 {
        return String::new();
    }
    let seconds = now.saturating_sub(at).max(0).saturating_add(500) / 1000;
    if seconds >= 7 * 86400 {
        return chrono::DateTime::from_timestamp_millis(at)
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%Y/%-m/%-d %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
    }
    let minutes = (seconds + 30) / 60;
    let hours = (minutes + 30) / 60;
    if seconds < 45 {
        "刚刚".into()
    } else if minutes < 60 {
        format!("{minutes} 分钟前")
    } else if seconds < 86400 {
        format!("{hours} 小时前")
    } else {
        let days = (hours + 12) / 24;
        if days == 1 {
            "昨天".into()
        } else {
            format!("{days} 天前")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::updated_label;

    #[test]
    fn relative_labels_follow_rounded_thread_clock_boundaries() {
        let at = 1_750_000_000_000;
        for (elapsed, expected) in [
            (-1000, "刚刚"),
            (44_499, "刚刚"),
            (44_500, "1 分钟前"),
            (3_569_499, "59 分钟前"),
            (3_569_500, "1 小时前"),
            (86_399_499, "24 小时前"),
            (86_399_500, "昨天"),
            (604_799_499, "7 天前"),
        ] {
            assert_eq!(updated_label(at, at + elapsed), expected);
        }
        let date = chrono::DateTime::from_timestamp_millis(at)
            .unwrap()
            .with_timezone(&chrono::Local)
            .format("%Y/%-m/%-d %H:%M")
            .to_string();
        assert_eq!(updated_label(at, at + 604_799_500), date);
        assert!(updated_label(0, at).is_empty());
    }
}
