use super::*;
use gpui_component::{Disableable, dialog::DialogButtonProps};
use nexmind::section_context::{MAX_BYTES, SectionContext};

struct BriefEditor {
    chat: WeakEntity<Chat>,
    saved: SectionContext,
    input: Entity<InputState>,
    _change: Subscription,
}
impl Chat {
    pub(super) fn edit_team_brief(&self, section: &str, w: &mut Window, cx: &mut Context<Self>) {
        let saved = match self.store.section_context(section) {
            Ok(value) => value,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        let chat = cx.weak_entity();
        let editor = cx.new(|cx| {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .auto_grow(8, 15)
                    .default_value(saved.text.clone())
            });
            let change = cx.subscribe(&input, |_: &mut BriefEditor, _, _: &InputEvent, cx| {
                cx.notify()
            });
            BriefEditor {
                chat,
                saved,
                input,
                _change: change,
            }
        });
        BriefEditor::open(editor, w, cx);
    }
}
impl BriefEditor {
    fn open(editor: Entity<Self>, w: &mut Window, cx: &mut App) {
        let input = editor.read(cx).input.clone();
        w.open_dialog(cx, move |d, _, cx| {
            let close = editor.clone();
            d.title(format!("{} · 团队简报", editor.read(cx).saved.label))
                .w(px(680.))
                .child(editor.clone())
                .on_cancel(move |_, w, cx| {
                    let state = close.read(cx);
                    if state.input.read(cx).value().as_ref() != state.saved.text {
                        let pending = close.clone();
                        w.defer(cx, move |w, cx| Self::confirm_discard(pending, w, cx));
                    }
                    true
                })
        });
        w.on_next_frame(move |w, cx| input.read(cx).focus_handle(cx).focus(w));
    }
    fn confirm_discard(editor: Entity<Self>, w: &mut Window, cx: &mut App) {
        w.open_dialog(cx, move |d, _, _| {
            let retained = editor.clone();
            d.title("放弃未保存的简报更改？")
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("放弃更改")
                        .cancel_text("继续编辑"),
                )
                .on_ok(|_, _, _| true)
                .on_cancel(move |_, w, cx| {
                    let retained = retained.clone();
                    w.defer(cx, move |w, cx| Self::open(retained, w, cx));
                    true
                })
        });
    }
    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value();
        match self.chat.update(cx, |c, _| {
            c.store.save_brief_by_id(self.saved.team_id, &text)
        }) {
            Ok(Ok(saved)) => {
                if text.as_ref() != saved.text {
                    self.input
                        .update(cx, |i, cx| i.set_value(saved.text.clone(), w, cx));
                }
                self.saved = saved;
            }
            Ok(Err(e)) => w.push_notification(e.to_string(), cx),
            Err(_) => w.push_notification("工作区已关闭", cx),
        }
        cx.notify();
    }
}
impl Render for BriefEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self.input.read(cx).value();
        let bytes = text.len();
        let stamp = self
            .saved
            .updated_at
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|t| {
                format!(
                    "上次保存 {}",
                    t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M")
                )
            })
            .unwrap_or_default();
        let tint = if bytes > MAX_BYTES {
            cx.theme().danger
        } else {
            cx.theme().muted_foreground
        };
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .child("本部门的机器人会在每一轮对话中参考这里的事实、目标和偏好。"),
            )
            .child(Input::new(&self.input))
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_xs().child(stamp))
                    .child(
                        div()
                            .text_xs()
                            .text_color(tint)
                            .child(format!("{bytes} / {MAX_BYTES} 字节")),
                    ),
            )
            .child(
                h_flex().justify_end().child(
                    Button::new("save-team-brief")
                        .primary()
                        .label("保存")
                        .disabled(bytes > MAX_BYTES || text.as_ref() == self.saved.text)
                        .on_click(cx.listener(|p, _, w, cx| p.save(w, cx))),
                ),
            )
    }
}

impl Chat {
    pub(super) fn rename_team_dialog(
        &self,
        id: i64,
        current: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = current.to_owned();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(from.clone())
                .validate(|s, _| s.encode_utf16().count() <= 60)
        });
        let focus = input.focus_handle(cx);
        let view = cx.weak_entity();
        let error = cx.new(|_| String::new());
        w.open_dialog(cx, move |d, _, cx| {
            let (from, input, view) = (from.clone(), input.clone(), view.clone());
            let error = error.clone();
            let reason = error.read(cx).clone();
            d.title("重命名部门")
                .w(px(430.))
                .child(
                    v_flex()
                        .gap_1()
                        .child(div().text_sm().child("部门名称"))
                        .child(Input::new(&input)),
                )
                .when(!reason.is_empty(), |d| {
                    d.child(div().text_sm().text_color(cx.theme().danger).child(reason))
                })
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("保存")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    let to = input.read(cx).value().to_string();
                    view.update(cx, |chat, cx| {
                        match chat.store.rename_department(&from, Some(id), &to) {
                            Ok(Ok(_)) => {
                                if let Err(e) = chat.sync_catalog(w, cx) {
                                    w.push_notification(e.to_string(), cx);
                                }
                                cx.notify();
                                true
                            }
                            Ok(Err(refusal)) => {
                                error.update(cx, |s, _| *s = refusal.message().into());
                                w.refresh();
                                false
                            }
                            Err(e) => {
                                error.update(cx, |s, _| *s = e.to_string());
                                w.refresh();
                                false
                            }
                        }
                    })
                    .unwrap_or(true)
                })
        });
        w.on_next_frame(move |w, _| focus.focus(w));
    }
}
