use super::*;
use gpui_component::dialog::DialogButtonProps;
use nexmind::room_threads::RoomThreadPatch;

impl Chat {
    fn save_limit(
        &mut self,
        thread: Option<(i64, i64)>,
        minutes: Option<u16>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some((room, id)) = thread {
            return self.patch_room(
                room,
                id,
                RoomThreadPatch {
                    limit: Some(minutes),
                    ..Default::default()
                },
                w,
                cx,
            );
        }
        let Some(minutes) = minutes else { return false };
        match self.store.set_default_room_limit(minutes) {
            Ok(()) => {
                self.default_room_limit = minutes;
                cx.notify();
                true
            }
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                false
            }
        }
    }
    pub(super) fn limit_dialog(
        &self,
        thread: Option<(i64, i64)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let minutes = thread
            .and_then(|(_, id)| self.room_tasks.iter().find(|t| t.id == id)?.limit)
            .unwrap_or(self.default_room_limit);
        let input = cx.new(|cx| InputState::new(w, cx).default_value(minutes.to_string()));
        let focus = input.focus_handle(cx);
        let view = cx.weak_entity();
        w.open_dialog(cx, move |d, _, _| {
            let input = input.clone();
            let view = view.clone();
            d.title(if thread.is_some() {
                "此讨论的回复等待时间"
            } else {
                "频道默认回复等待时间"
            })
            .child("连续没有新进展时停止回复。请输入 1 至 1440 分钟。")
            .child(Input::new(&input))
            .confirm()
            .button_props(
                DialogButtonProps::default()
                    .ok_text("保存")
                    .cancel_text("取消"),
            )
            .on_ok(move |_, w, cx| {
                let text = input.read(cx).value();
                let value = text.trim();
                let Some(n) = value.parse::<u16>().ok().filter(|n| {
                    (1..=1440).contains(n) && value.bytes().all(|b| b.is_ascii_digit())
                }) else {
                    w.push_notification("请输入 1 至 1440 的整数", cx);
                    return false;
                };
                view.update(cx, |c, cx| c.save_limit(thread, Some(n), w, cx))
                    .unwrap_or(false)
            })
        });
        focus.focus(w);
    }
    pub(super) fn limit_menu(&self, thread: i64, cx: &Context<Self>) -> AnyElement {
        let Some(t) = self.room_tasks.iter().find(|t| t.id == thread) else {
            return div().into_any_element();
        };
        let target = Some((t.room, t.id));
        let value = t.limit;
        let default = self.default_room_limit;
        let view = cx.weak_entity();
        let label = value.map_or_else(
            || format!("默认（{default} 分钟）"),
            |n| format!("{n} 分钟"),
        );
        Button::new("conversation-turn-limit")
            .compact()
            .label(label)
            .dropdown_menu(move |mut menu, _, _| {
                for n in [None, Some(30), Some(60), Some(120)] {
                    let v = view.clone();
                    let label = n.map_or_else(
                        || format!("默认（{default} 分钟）"),
                        |n| format!("{n} 分钟"),
                    );
                    menu = menu.item(PopupMenuItem::new(label).checked(value == n).on_click(
                        move |_, w, cx| {
                            let _ = v.update(cx, |c, cx| c.save_limit(target, n, w, cx));
                        },
                    ))
                }
                let v = view.clone();
                menu.item(PopupMenuItem::new("自定义…").on_click(move |_, w, cx| {
                    let _ = v.update(cx, |c, cx| c.limit_dialog(target, w, cx));
                }))
            })
            .into_any_element()
    }
}
