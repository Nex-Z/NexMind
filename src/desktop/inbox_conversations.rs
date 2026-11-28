use super::*;
use gpui_component::Sizable;
use nexmind::inbox_threads::{Activity, Section, Status};

impl Chat {
    fn filter_menu(
        &self,
        id: &'static str,
        label: String,
        options: Vec<(String, Filter)>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let view = cx.weak_entity();
        let current = self.inbox.filter;
        let panel_focus = self.panel_focus.clone();
        Button::new(id)
            .compact()
            .ghost()
            .label(label)
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.action_context(panel_focus.clone());
                for (label, filter) in &options {
                    let view = view.clone();
                    let filter = *filter;
                    menu = menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(current == filter)
                            .on_click(move |_, w, cx| {
                                let _ = view.update(cx, |c, cx| {
                                    c.inbox.filter = filter;
                                    if let Err(e) = c.refresh_inbox() {
                                        w.push_notification(e.to_string(), cx);
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    }
    pub(super) fn inbox_thread_list(&self, cx: &Context<Self>) -> Div {
        let list = &self.inbox.conversations;
        let filter = self.inbox.filter;
        let mut content = v_flex().w_full().gap_1();
        if list.owners.is_empty() && filter == Filter::default() && !self.inbox.attention_pinned {
            return content;
        }
        let mut owners = vec![(
            "全部成员".into(),
            Filter {
                owner: None,
                ..filter
            },
        )];
        let mut label = String::from("全部成员");
        for (owner, name) in &list.owners {
            let name = if matches!(owner, Thread::Channel(_)) {
                format!("# {name}")
            } else {
                name.clone()
            };
            if filter.owner == Some(*owner) {
                label = name.clone();
            }
            owners.push((
                name,
                Filter {
                    owner: Some(*owner),
                    ..filter
                },
            ));
        }
        let names = [
            (None, "全部状态"),
            (Some(Status::Working), "工作中"),
            (Some(Status::Waiting), "等待中"),
            (Some(Status::Finished), "已结束"),
        ];
        let status = names.iter().find(|s| s.0 == filter.status).unwrap().1;
        content = content.child(
            h_flex()
                .gap_1()
                .child(self.filter_menu("inbox-owner", label, owners, cx))
                .child(
                    self.filter_menu(
                        "inbox-status",
                        status.into(),
                        names
                            .into_iter()
                            .map(|(status, name)| (name.into(), Filter { status, ..filter }))
                            .collect(),
                        cx,
                    ),
                ),
        );
        if list.rows.is_empty() && (!self.inbox.attention_pinned || filter != Filter::default()) {
            return content.child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(div().text_sm().child("没有符合筛选条件的会话"))
                    .when(filter != Filter::default(), |v| {
                        v.child(
                            Button::new("inbox-clear-filter")
                                .compact()
                                .ghost()
                                .label("清除筛选")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.inbox.filter = Filter::default();
                                    if let Err(error) = this.refresh_inbox() {
                                        window.push_notification(error.to_string(), cx);
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }
        for (section, title) in [
            (Section::Pinned, "已置顶"),
            (Section::Active, "活跃会话"),
            (Section::Finished, "已完成"),
        ] {
            let mut rows = list.rows.iter().filter(|r| r.section == section).peekable();
            if rows.peek().is_none() && !(section == Section::Active && self.inbox.attention_pinned)
            {
                continue;
            }
            content = content.child(self.attention_heading(title, section == Section::Active, cx));
            for r in rows {
                content = content.child(self.attention_row(r, false, cx));
            }
        }
        content
    }
    fn attention_heading(&self, title: &'static str, toggle: bool, cx: &Context<Self>) -> Div {
        let pinned = self.inbox.attention_pinned;
        h_flex()
            .mt_2()
            .pt_1()
            .gap_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(title),
            )
            .when(toggle, |v| {
                v.child(
                    Button::new(if title == "侧栏活跃会话" {
                        "sidebar-unpin"
                    } else {
                        "inbox-toggle-pin"
                    })
                    .compact()
                    .ghost()
                    .label(if pinned {
                        "取消固定"
                    } else {
                        "固定到侧栏"
                    })
                    .on_click(cx.listener(move |c, _, w, cx| {
                        if let Err(e) = c
                            .store
                            .set_attention_pinned(!pinned)
                            .and_then(|()| c.refresh_inbox())
                        {
                            w.push_notification(e.to_string(), cx);
                        }
                        cx.notify();
                    })),
                )
            })
    }
    pub(crate) fn attention_sidebar(&self, cx: &Context<Self>) -> Option<Div> {
        if !self.inbox.attention_pinned {
            return None;
        }
        let mut group = v_flex()
            .px_2()
            .child(self.attention_heading("侧栏活跃会话", true, cx));
        for r in &self.inbox.conversations.sidebar {
            group = group.child(self.attention_row(r, true, cx));
        }
        Some(group)
    }
    fn attention_row(
        &self,
        r: &nexmind::inbox_threads::Conversation,
        sidebar: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        use gpui_component::{Icon, IconName};
        let id = r.thread;
        let (status, icon) = match r.activity {
            Activity::Working => ("工作中", IconName::LoaderCircle),
            Activity::TeammatesWorking => ("队友正在工作", IconName::LoaderCircle),
            Activity::Queued => ("已排队", IconName::Loader),
            Activity::Waiting => ("等待回复", IconName::Bell),
            Activity::Unread => ("未读", IconName::Info),
            Activity::Read => ("已读", IconName::CircleCheck),
        };
        let detail = if r.section == Section::Finished {
            format!(
                "{} · {status} · {}",
                r.owner_name,
                updated_label(r.updated, chrono::Utc::now().timestamp_millis())
            )
        } else {
            format!("{} · {status}", r.owner_name)
        };
        h_flex()
            .id(SharedString::from(format!(
                "attention-{sidebar}-{}",
                id.wire_id()
            )))
            .px_2()
            .py_1()
            .gap_2()
            .rounded_md()
            .cursor_pointer()
            .hover(|v| v.bg(cx.theme().secondary))
            .when(self.selected == Some(id), |v| v.bg(cx.theme().secondary))
            .child(
                Icon::new(icon)
                    .small()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .child(nexmind::tasks::localized_title(&r.title).to_owned()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(detail),
                    ),
            )
            .on_click(cx.listener(move |c, _, w, cx| {
                c.inbox.open = false;
                c.select(id, w, cx);
            }))
    }
}
