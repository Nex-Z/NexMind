use super::*;
use gpui_component::dialog::DialogButtonProps;
use nexmind::{departments::MemberAction, team_map::MapOrder};

#[derive(Clone)]
pub(super) struct MapDrag {
    pub id: i64,
    pub team: i64,
    pub name: String,
}

impl Chat {
    pub(super) fn arrange_map(
        &mut self,
        team: i64,
        bot: i64,
        order: MapOrder,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = self
            .store
            .arrange_map_bot(team, bot, order)
            .and_then(|_| self.sync_catalog(w, cx));
        if let Err(e) = result {
            w.push_notification(e.to_string(), cx);
        }
        cx.notify();
    }
    pub(super) fn drop_map_member(
        &mut self,
        drag: &MapDrag,
        team: i64,
        order: MapOrder,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if team == drag.team {
            if self
                .map_page
                .as_ref()
                .and_then(|p| p.teams.get(&team))
                .is_some_and(|t| t.members.iter().any(|m| m.id == drag.id && !m.leader))
            {
                self.arrange_map(team, drag.id, order, w, cx);
            }
            return;
        }
        let Some(destination) = self.map_page.as_ref().and_then(|p| p.teams.get(&team)) else {
            return;
        };
        let name = destination.name.clone();
        let label = if name.is_empty() {
            "通用部门"
        } else {
            &name
        };
        let title = format!("将 {} 移到{}？", drag.name, label);
        let bot = drag.id;
        let source = drag.team;
        let chat = cx.weak_entity();
        w.open_dialog(cx, move |d, _, _| {
            let (name, chat) = (name.clone(), chat.clone());
            d.title(title.clone())
                .w(px(430.))
                .child("移动后，该机器人将使用目标部门的共享简报。已有会话跟随机器人。")
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("移动")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    let _ = chat.update(cx, |c, cx| {
                        match c.store.change_department_members(
                            &name,
                            &[bot],
                            &[],
                            MemberAction::Transfer {
                                from: source,
                                to: team,
                            },
                        ) {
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
