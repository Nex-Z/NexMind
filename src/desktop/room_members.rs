use super::*;
use gpui_component::Disableable;

struct RoomMembers {
    chat: WeakEntity<Chat>,
    room: i64,
    opened: Vec<i64>,
    picked: Vec<i64>,
    bots: Vec<(i64, String)>,
    mascots: std::collections::HashMap<i64, nexmind::appearance::Mascot>,
    error: String,
}

impl Chat {
    pub(super) fn open_room_members(&self, room: i64, w: &mut Window, cx: &mut Context<Self>) {
        let channel = match self.store.channel(room) {
            Ok(channel) => channel,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        let bots = self
            .bots
            .iter()
            .chain(
                self.archived
                    .iter()
                    .filter(|(id, _)| channel.members.contains(id)),
            )
            .cloned()
            .collect();
        let chat = cx.weak_entity();
        let editor = cx.new(|_| RoomMembers {
            chat,
            room,
            picked: channel.members.clone(),
            opened: channel.members,
            bots,
            mascots: self.mascots.clone(),
            error: String::new(),
        });
        w.open_dialog(cx, move |d, _, _| {
            d.title("管理成员")
                .w(px(340.))
                .child(channel.name.clone())
                .child(editor.clone())
        });
    }
}

impl Render for RoomMembers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut choices = v_flex()
            .id("room-member-list")
            .gap(px(2.))
            .max_h(px(256.))
            .overflow_y_scroll();
        for (id, name) in &self.bots {
            let id = *id;
            let picked = self.picked.contains(&id);
            let check = h_flex()
                .size(px(18.))
                .flex_shrink_0()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(cx.theme().border)
                .when(picked, |mark| {
                    mark.bg(cx.theme().primary)
                        .text_color(cx.theme().primary_foreground)
                        .child("✓")
                });
            choices = choices.child(
                Button::new(("room-member", id as usize))
                    .ghost()
                    .w_full()
                    .h(px(40.))
                    .child(
                        h_flex()
                            .w((window.viewport_size().width.min(px(340.)) - px(76.)).max(px(0.)))
                            .gap_2()
                            .child(panel::bot_identity(
                                self.mascots.get(&id),
                                name,
                                28.,
                                window,
                                cx,
                            ))
                            .child(div().min_w_0().flex_1().truncate().child(name.clone()))
                            .child(check),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.picked.retain(|picked| *picked != id);
                        if !picked {
                            this.picked.push(id);
                        }
                        cx.notify();
                    })),
            );
        }
        v_flex()
            .gap_3()
            .child(choices)
            .when(self.picked.is_empty(), |d| d.child("请至少保留一位成员"))
            .when(!self.error.is_empty(), |d| d.child(self.error.clone()))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-room-members")
                            .label("取消")
                            .on_click(|_, w, cx| w.close_dialog(cx)),
                    )
                    .child(
                        Button::new("save-room-members")
                            .primary()
                            .disabled(self.picked.is_empty())
                            .label(format!("保存（{} 位成员）", self.picked.len()))
                            .on_click(cx.listener(|this, _, w, cx| {
                                let next: Vec<_> = this
                                    .opened
                                    .iter()
                                    .copied()
                                    .chain(
                                        this.bots
                                            .iter()
                                            .map(|b| b.0)
                                            .filter(|id| !this.opened.contains(id)),
                                    )
                                    .filter(|id| this.picked.contains(id))
                                    .collect();
                                match this.chat.update(cx, |chat, cx| -> rusqlite::Result<()> {
                                    chat.store
                                        .save_room_members(this.room, &this.opened, &next)?;
                                    if let Some(feed) = &mut chat.feed {
                                        feed.members.clone_from(&next);
                                    }
                                    chat.members = next;
                                    chat.policy = chat.store.room_policy(this.room)?;
                                    cx.notify();
                                    Ok(())
                                }) {
                                    Ok(Err(e)) => {
                                        this.error = match e {
                                            rusqlite::Error::InvalidParameterName(message) => {
                                                message
                                            }
                                            other => other.to_string(),
                                        };
                                        cx.notify();
                                    }
                                    _ => w.close_dialog(cx),
                                }
                            })),
                    ),
            )
    }
}
