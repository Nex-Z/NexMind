use super::*;
use gpui_component::{Disableable, IconName, Sizable, dialog::DialogButtonProps};
use nexmind::history::TranscriptMessage;

impl Chat {
    pub(super) fn version_buttons(
        &self,
        thread: Thread,
        msg: &TranscriptMessage,
        view: &Entity<Chat>,
    ) -> Option<Div> {
        let Thread::Bot(bot) = thread else {
            return None;
        };
        let v = &msg.versions;
        if v.count < 2 {
            return None;
        }
        let arrow = |previous: bool, target: Option<i64>| {
            let view = view.downgrade();
            Button::new((
                if previous {
                    "version-back"
                } else {
                    "version-next"
                },
                msg.id as usize,
            ))
            .compact()
            .ghost()
            .icon(if previous {
                IconName::ChevronLeft
            } else {
                IconName::ChevronRight
            })
            .tooltip(if previous {
                "上一版本"
            } else {
                "下一版本"
            })
            .disabled(target.is_none() || self.is_busy(thread))
            .on_click(move |_, w, cx| {
                let Some(target) = target else { return };
                let _ = view.update(cx, |chat, cx| {
                    if chat.is_busy(thread) || chat.selected != Some(thread) {
                        return;
                    }
                    match chat.store.switch_version(bot, target) {
                        Ok(_) => {
                            chat.refresh_preview(thread);
                            chat.select(thread, w, cx);
                        }
                        Err(e) => {
                            chat.error = e.to_string();
                            cx.notify();
                        }
                    }
                });
            })
        };
        Some(
            h_flex()
                .text_xs()
                .items_center()
                .child(arrow(true, v.previous))
                .child(format!("{}/{}", v.index, v.count))
                .child(arrow(false, v.next)),
        )
    }

    pub(super) fn edit_message(
        &mut self,
        thread: Thread,
        id: i64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Thread::Bot(bot) = thread else { return };
        if self.selected != Some(thread) || self.is_busy(thread) {
            return;
        }
        if !self.thread_engine_ready(thread) {
            w.push_notification("请先恢复模型连接", cx);
            return;
        }
        if self.model.is_none() {
            w.push_notification("请先为机器人选择模型", cx);
            return;
        }
        let Some(msg) = self
            .history
            .messages
            .iter()
            .find(|m| m.id == id && !m.assistant)
        else {
            return;
        };
        let expected_leaf = match self.store.active_direct_leaf(bot) {
            Ok(Some(leaf)) => leaf,
            Ok(None) => return,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .auto_grow(2, 8)
                .default_value(msg.text.clone())
        });
        let focus = input.focus_handle(cx);
        let view = cx.weak_entity();
        w.open_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            let input = input.clone();
            dialog
                .title("编辑消息")
                .child(Input::new(&input))
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("重新发送")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    let text = input.read(cx).value().trim().to_owned();
                    if text.is_empty() {
                        return false;
                    }
                    view.update(cx, |chat, cx| {
                        if chat.selected != Some(thread) || chat.is_busy(thread) {
                            return false;
                        }
                        match chat.store.start_edited_turn(bot, id, expected_leaf, &text) {
                            Ok(run) => {
                                chat.refresh_preview(thread);
                                chat.select(thread, w, cx);
                                chat.launch_reply(
                                    thread,
                                    run.speaker(),
                                    Default::default(),
                                    Some(run),
                                    cx,
                                );
                                true
                            }
                            Err(e) => {
                                w.push_notification(e.to_string(), cx);
                                false
                            }
                        }
                    })
                    .unwrap_or(true)
                })
        });
        focus.focus(w);
    }
}

pub(super) fn stopped_row(
    view: WeakEntity<Chat>,
    thread: Thread,
    notice: nexmind::cancelled::Notice,
    cx: &App,
) -> Div {
    h_flex()
        .px_2()
        .py_1()
        .gap_2()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child("已由你停止。")
        .when(notice.retryable, move |row| {
            row.child(
                Button::new(("retry-cancelled", notice.run as usize))
                    .small()
                    .rounded(px(16.))
                    .label("重试")
                    .on_click(move |_, w, cx| {
                        let Thread::Bot(id) = thread else {
                            return;
                        };
                        let _ = view.update(cx, |chat, cx| {
                            if chat.selected != Some(thread) {
                                return;
                            }
                            match chat.store.retry_cancelled(id, notice.run) {
                                Ok(Some(run)) => {
                                    chat.select(thread, w, cx);
                                    chat.launch_reply(
                                        thread,
                                        run.speaker(),
                                        Default::default(),
                                        Some(run),
                                        cx,
                                    );
                                }
                                Ok(None) => {
                                    w.push_notification("会话已经更新", cx);
                                }
                                Err(e) => {
                                    w.push_notification(e.to_string(), cx);
                                }
                            }
                        });
                    }),
            )
        })
}
