use super::*;
use gpui_component::{Disableable, checkbox::Checkbox};
use nexmind::departments::MemberAction;
use std::collections::BTreeSet;

struct DepartmentEditor {
    chat: WeakEntity<Chat>,
    target: Option<i64>,
    name: Entity<InputState>,
    candidates: Vec<(i64, String)>,
    initial: BTreeSet<i64>,
    picked: BTreeSet<i64>,
    error: String,
    _input: Subscription,
}

impl Chat {
    pub(super) fn edit_members(
        &mut self,
        target: Option<i64>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match target {
            Some(id) if id != 0 => {
                let Some(team) = self.teams.groups.get(&id) else {
                    return;
                };
                team.name.clone()
            }
            _ => String::new(),
        };
        let candidates: Vec<_> = self
            .bots
            .iter()
            .filter(|(id, _)| {
                target != Some(0) || self.teams.owners.contains_key(&Thread::Bot(*id))
            })
            .cloned()
            .collect();
        let initial: BTreeSet<_> = candidates
            .iter()
            .filter_map(|(id, _)| {
                target
                    .filter(|t| *t != 0 && self.teams.owners.get(&Thread::Bot(*id)) == Some(t))
                    .map(|_| *id)
            })
            .collect();
        let title = match target {
            None => "新建部门".to_owned(),
            Some(0) => "移入通用部门".to_owned(),
            Some(_) => format!("管理成员 · {name}"),
        };
        let chat = cx.weak_entity();
        let editor = cx.new(|cx| {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .default_value(name)
                    .validate(|s, _| s.encode_utf16().count() <= 60)
            });
            let sub = cx.subscribe_in(
                &input,
                w,
                |editor: &mut DepartmentEditor, _, event, w, cx| match event {
                    InputEvent::PressEnter { .. } if editor.can_save(cx) => editor.save(w, cx),
                    InputEvent::Change => {
                        editor.error.clear();
                        cx.notify();
                    }
                    _ => {}
                },
            );
            DepartmentEditor {
                chat,
                target,
                name: input,
                candidates,
                picked: initial.clone(),
                initial,
                error: String::new(),
                _input: sub,
            }
        });
        self.creating = false;
        let focus = editor.read(cx).name.focus_handle(cx);
        w.open_dialog(cx, move |d, _, _| {
            d.title(title.clone()).w(px(430.)).child(editor.clone())
        });
        if target.is_none() {
            w.on_next_frame(move |w, _| focus.focus(w));
        }
        cx.notify();
    }
}

impl DepartmentEditor {
    fn can_save(&self, cx: &App) -> bool {
        match self.target {
            None => !self.name.read(cx).value().trim().is_empty(),
            Some(_) => self.initial != self.picked,
        }
    }
    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        let action = match self.target {
            None => MemberAction::Create,
            Some(0) => MemberAction::Assign,
            id => MemberAction::Edit { expected_id: id },
        };
        let add: Vec<_> = self.picked.difference(&self.initial).copied().collect();
        let remove: Vec<_> = self.initial.difference(&self.picked).copied().collect();
        let name = self.name.read(cx).value().to_string();
        let result = self.chat.update(cx, |chat, cx| {
            match chat
                .store
                .change_department_members(&name, &add, &remove, action)
            {
                Ok(Ok(_)) => {
                    if let Err(e) = chat.sync_catalog(w, cx) {
                        w.push_notification(e.to_string(), cx);
                    }
                    cx.notify();
                    Ok(())
                }
                Ok(Err(e)) => Err(e.message().to_owned()),
                Err(e) => Err(e.to_string()),
            }
        });
        match result {
            Ok(Err(error)) => {
                self.error = error;
                cx.notify();
            }
            _ => w.close_dialog(cx),
        }
    }
}
impl Render for DepartmentEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex().gap_2();
        if self.target.is_none() {
            body = body
                .child(div().text_sm().child("部门名称"))
                .child(Input::new(&self.name));
        }
        let mut members = v_flex()
            .id("department-candidates")
            .max_h(px(256.))
            .overflow_y_scroll();
        for (id, name) in &self.candidates {
            let id = *id;
            members = members.child(
                Checkbox::new(("department-member", id as usize))
                    .label(name.clone())
                    .checked(self.picked.contains(&id))
                    .on_click(cx.listener(move |e, checked: &bool, _, cx| {
                        if *checked {
                            e.picked.insert(id);
                        } else {
                            e.picked.remove(&id);
                        }
                        e.error.clear();
                        cx.notify();
                    })),
            );
        }
        body = body
            .child(div().text_sm().child("机器人"))
            .child(members.gap_2().p_2());
        if self.candidates.is_empty() {
            body = body.child(div().text_sm().child("没有可选成员"));
        }
        if !self.error.is_empty() {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(self.error.clone()),
            );
        }
        body.child(
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("members-cancel")
                        .label("取消")
                        .on_click(|_, w, cx| w.close_dialog(cx)),
                )
                .child(
                    Button::new("members-save")
                        .primary()
                        .disabled(!self.can_save(cx))
                        .label(if self.target.is_none() {
                            "创建"
                        } else {
                            "保存"
                        })
                        .on_click(cx.listener(|e, _, w, cx| e.save(w, cx))),
                ),
        )
    }
}

impl Chat {
    pub(super) fn confirm_delete_department(
        &self,
        id: i64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_component::{button::ButtonVariant, dialog::DialogButtonProps};
        let Some(group) = self.teams.groups.get(&id) else {
            return;
        };
        let name = group.name.clone();
        let view = cx.weak_entity();
        w.open_dialog(cx, move |d, _, _| {
            let (name, view) = (name.clone(), view.clone());
            d.title(format!("删除部门「{name}」？"))
                .w(px(430.))
                .child("机器人和频道将移回通用部门，已有会话会保留。部门和共享简报将永久删除。")
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("删除部门")
                        .ok_variant(ButtonVariant::Danger)
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    let _ = view.update(cx, |c, cx| {
                        match c.store.delete_department(&name, Some(id)) {
                            Ok(Ok(_)) => {
                                if let Err(e) = c.sync_catalog(w, cx) {
                                    w.push_notification(e.to_string(), cx);
                                }
                                cx.notify();
                            }
                            Ok(Err(e)) => w.push_notification(e.message(), cx),
                            Err(e) => w.push_notification(e.to_string(), cx),
                        }
                    });
                    true
                })
        });
    }
}
