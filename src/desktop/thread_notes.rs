use super::*;
use gpui_component::dialog::DialogButtonProps;
use nexmind::thread_notes::Saved;
use std::{cell::RefCell, rc::Rc};

impl Chat {
    pub(super) fn edit_thread_notes(&self, thread: i64, w: &mut Window, cx: &mut Context<Self>) {
        let bot = self.task_owner(thread);
        let doc = match self.store.thread_notes(bot, thread) {
            Ok(doc) => doc,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        let hash = Rc::new(RefCell::new(doc.hash));
        let scope = if doc.scoped {
            "此会话的记忆默认保存到这里。"
        } else {
            "主会话使用机器人记忆，此处的笔记仅随本会话加载。"
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .auto_grow(5, 14)
                .default_value(doc.text)
        });
        let focus = input.focus_handle(cx);
        let view = cx.weak_entity();
        w.open_dialog(cx, move |d, _, _| {
            let (view_reload, view_save) = (view.clone(), view.clone());
            let (hash_reload, hash_save) = (hash.clone(), hash.clone());
            let (input_reload, input_save) = (input.clone(), input.clone());
            d.title("会话笔记")
                .child(div().text_sm().child(scope))
                .child(Input::new(&input))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("reload-thread-notes")
                                .compact()
                                .ghost()
                                .label("重新载入")
                                .on_click(move |_, w, cx| {
                                    let _ = view_reload.update(cx, |c, cx| {
                                        match c.store.thread_notes(bot, thread) {
                                            Ok(doc) => {
                                                *hash_reload.borrow_mut() = doc.hash;
                                                input_reload.update(cx, |v, cx| {
                                                    v.set_value(doc.text, w, cx)
                                                });
                                            }
                                            Err(e) => w.push_notification(e.to_string(), cx),
                                        }
                                    });
                                }),
                        )
                        .child(div().text_xs().child("清空并保存可删除笔记。")),
                )
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("保存")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    let text = input_save.read(cx).value().to_string();
                    view_save
                        .update(cx, |chat, cx| {
                            match chat.store.write_thread_notes(
                                bot,
                                thread,
                                (!text.is_empty()).then_some(text.as_str()),
                                Some(&hash_save.borrow()),
                            ) {
                                Ok(Saved::Document(_)) => true,
                                Ok(Saved::Conflict(_)) => {
                                    w.push_notification(
                                        "笔记已在其他窗口更改。请复制需要保留的文字，再重新载入。",
                                        cx,
                                    );
                                    false
                                }
                                Ok(Saved::TooLarge) => {
                                    w.push_notification("每份笔记最多 256 KiB。", cx);
                                    false
                                }
                                Err(e) => {
                                    w.push_notification(e.to_string(), cx);
                                    false
                                }
                            }
                        })
                        .unwrap_or(false)
                })
        });
        focus.focus(w);
    }
}
