use super::*;
use gpui_component::IconName;
#[path = "inbox_reading.rs"]
mod reading;
use nexmind::inbox::InboxRow;
use nexmind::inbox_threads::{ConversationList, Filter};
#[path = "inbox_conversations.rs"]
mod conversations;

#[derive(Default)]
pub(super) struct Inbox {
    pub open: bool,
    pub count: u32,
    rows: Vec<InboxRow>,
    conversations: ConversationList,
    filter: Filter,
    pub(super) query: String,
    attention_pinned: bool,
    finished: bool,
    wide: bool,
    reading: Option<String>,
    refocus: bool,
}

fn matches_query(item: &InboxRow, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let text = match item {
        InboxRow::Ask(a) => format!(
            "{} {} {} {}",
            a.name,
            a.title,
            a.text,
            a.suggestion.as_deref().unwrap_or("")
        ),
        InboxRow::News(n) => format!("{} {} {}", n.name, n.title, n.text),
    }
    .to_lowercase();
    query.split_whitespace().all(|term| text.contains(term))
}
impl Chat {
    pub(super) fn refresh_inbox(&mut self) -> rusqlite::Result<bool> {
        let pinned = self.store.attention_pinned()?;
        let rows = if self.inbox.open || pinned {
            self.store.inbox_rows()?
        } else {
            vec![]
        };
        let count = if self.inbox.open || pinned {
            rows.iter().filter(|r| r.counted()).count() as u32
        } else {
            self.store.inbox_count()?
        };
        let conversations = if self.inbox.open || pinned {
            self.store.inbox_conversations(&rows, self.inbox.filter)?
        } else {
            ConversationList::default()
        };
        let changed = self.inbox.attention_pinned != pinned
            || self.inbox.count != count
            || self.inbox.rows != rows
            || self.inbox.conversations != conversations;
        self.inbox.conversations = conversations;
        self.inbox.attention_pinned = pinned;
        if let Some(key) = &self.inbox.reading {
            let active = self
                .inbox
                .rows
                .iter()
                .position(|r| r.id() == *key && !r.done());
            if let Some(index) = active
                && !rows.iter().any(|r| r.id() == *key && !r.done())
            {
                self.inbox.refocus = true;
                self.inbox.reading = self.inbox.rows[index + 1..]
                    .iter()
                    .chain(self.inbox.rows[..index].iter().rev())
                    .filter(|r| matches_query(r, &self.inbox.query))
                    .map(InboxRow::id)
                    .find(|id| rows.iter().any(|r| r.id() == *id && !r.done()));
                if let Some(next) = &self.inbox.reading {
                    self.store.inbox_mark(next, "read")?;
                    return self.refresh_inbox();
                }
            } else if !rows.iter().any(|r| r.id() == *key) {
                self.inbox.reading = None;
            }
        }
        self.inbox.rows = rows;
        self.inbox.count = count;
        Ok(changed)
    }
    pub(super) fn inbox_button(&self, cx: &Context<Self>) -> Button {
        Button::new("open-inbox")
            .ghost()
            .justify_start()
            .w_full()
            .h(px(48.))
            .px(px(8.))
            .tooltip("收件箱")
            .child(
                h_flex()
                    .w_full()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(36.))
                            .rounded_full()
                            .bg(cx.theme().secondary)
                            .child(
                                gpui_component::Icon::new(gpui_component::IconName::Inbox)
                                    .size(px(16.)),
                            ),
                    )
                    .child(div().flex_1().text_left().text_sm().child("收件箱"))
                    .when(self.inbox.count > 0, |row| {
                        row.child(
                            div()
                                .rounded_full()
                                .px_1p5()
                                .bg(cx.theme().warning)
                                .text_xs()
                                .child(if self.inbox.count > 9 {
                                    "9+".to_owned()
                                } else {
                                    self.inbox.count.to_string()
                                }),
                        )
                    }),
            )
            .selected(self.inbox.open)
            .on_click(cx.listener(|chat, _, w, cx| {
                if !chat.flush_memory(w, cx) {
                    return;
                }
                chat.routine_page = None;
                chat.map_page = None;
                chat.inbox.open = !chat.inbox.open;
                chat.inbox.reading = None;
                if chat.inbox.open {
                    chat.inbox.filter = Filter::default();
                    chat.inbox.query.clear();
                    chat.inbox_search
                        .update(cx, |input, cx| input.set_value("", w, cx));
                    chat.panel_focus.focus(w);
                    chat.profile = None;
                    chat.panel = None;
                    chat.narrow_sidebar = false;
                }
                if let Err(e) = chat.refresh_inbox() {
                    chat.error = e.to_string();
                }
                cx.notify();
            }))
    }
    fn inbox_panel(&self, narrow: bool, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let frame = v_flex()
            .h_full()
            .flex_shrink_0()
            .when(narrow, |v| v.w_full())
            .when(!narrow, |v| {
                v.w(if self.inbox.wide {
                    (w.viewport_size().width * 0.6).min(px(640.))
                } else if self.advanced_sidebar {
                    px(380.)
                } else {
                    px(320.)
                })
            })
            .border_l_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .key_context("InboxPanel")
            .track_focus(&self.panel_focus)
            .on_action(cx.listener(|c, _: &panel::DismissPanel, w, cx| c.leave_inbox(w, cx)));
        if let Some(key) = &self.inbox.reading
            && let Some(index) = self.inbox.rows.iter().position(|r| r.id() == *key)
        {
            return frame.child(self.inbox_reading(index, w, cx));
        }
        let mut rows = v_flex()
            .id("inbox-asks")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2()
            .p_3();
        let has_current = self.inbox.rows.iter().any(|item| !item.done());
        if !has_current {
            rows = rows.child(
                v_flex()
                    .w_full()
                    .items_center()
                    .pt(px(28.)).pb(px(40.))
                    .child(gpui_component::Icon::new(IconName::Inbox).size(px(22.)))
                    .child(div().mt(px(12.)).text_sm().child("还没有给你的内容。"))
                    .child(
                        div()
                            .mt(px(4.)).max_w(px(224.))
                            .text_center().text_size(px(13.)).line_height(px(18.))
                            .text_color(cx.theme().muted_foreground)
                            .child("When a bot needs your OK, has a question or finishes something, it shows up here."),
                    ),
            );
        }
        let query = &self.inbox.query;
        let terms: Vec<_> = query.split_whitespace().collect();
        if has_current {
            rows = rows.child(Input::new(&self.inbox_search));
        }
        let mut visible_current = false;
        let mut finished_header = false;
        for item in &self.inbox.rows {
            if !matches_query(item, &self.inbox.query) {
                continue;
            }
            visible_current |= !item.done();
            let (key, thread, message, unread, name, title, text, controls) = match item {
                InboxRow::Ask(a) => (
                    a.id(),
                    a.thread,
                    a.message,
                    a.unread,
                    &a.name,
                    &a.title,
                    &a.text,
                    questions::controls(cx.weak_entity(), a.thread, &a.text, &a.question(), false),
                ),
                InboxRow::News(n) => {
                    if n.done && !finished_header {
                        finished_header = true;
                        rows = rows.child(
                            Button::new("inbox-finished")
                                .ghost()
                                .compact()
                                .label(if self.inbox.finished {
                                    "收起已完成"
                                } else {
                                    "查看已完成"
                                })
                                .on_click(cx.listener(|c, _, _, cx| {
                                    c.inbox.finished = !c.inbox.finished;
                                    cx.notify();
                                })),
                        );
                    }
                    if n.done && !self.inbox.finished {
                        continue;
                    }
                    let thread = n.thread;
                    let id = n.message;
                    let read = n.id();
                    let mut actions = h_flex().gap_2().child(
                        Button::new((SharedString::from(n.id()), 2usize))
                            .compact()
                            .label("回复")
                            .on_click(cx.listener(move |c, _, w, cx| c.read_inbox(&read, w, cx))),
                    );
                    if !n.done {
                        let key = n.id();
                        actions = actions.child(
                            Button::new((SharedString::from(key.clone()), 3usize))
                                .ghost()
                                .compact()
                                .label("标记完成")
                                .on_click(cx.listener(move |c, _, w, cx| {
                                    if let Err(e) = c
                                        .store
                                        .inbox_mark(&key, "done")
                                        .and_then(|_| c.refresh_inbox())
                                    {
                                        w.push_notification(e.to_string(), cx);
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                    (
                        n.id(),
                        thread,
                        id,
                        !n.seen,
                        &n.name,
                        &n.title,
                        &n.text,
                        actions.into_any_element(),
                    )
                }
            };
            rows = rows.child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_1()
                            .justify_between()
                            .child(
                                Button::new((SharedString::from(key.clone()), 4usize))
                                    .ghost()
                                    .compact()
                                    .label(format!("{} · {}", name, title))
                                    .on_click(cx.listener({
                                        let read = key.clone();
                                        move |c, _, w, cx| c.read_inbox(&read, w, cx)
                                    })),
                            )
                            .child(
                                Button::new((SharedString::from(key.clone()), 0usize))
                                    .compact()
                                    .ghost()
                                    .label(if unread {
                                        "标为已读"
                                    } else {
                                        "标为未读"
                                    })
                                    .on_click(cx.listener({
                                        let id = key.clone();
                                        move |c, _, w, cx| {
                                            let result = c
                                                .store
                                                .inbox_mark(
                                                    &id,
                                                    if unread { "read" } else { "unread" },
                                                )
                                                .and_then(|_| c.refresh_inbox());
                                            if let Err(e) = result {
                                                w.push_notification(e.to_string(), cx);
                                            }
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .id((SharedString::from(key.clone()), 5usize))
                            .cursor_pointer()
                            .child(text.clone())
                            .on_click(cx.listener({
                                let read = key.clone();
                                move |c, _, w, cx| c.read_inbox(&read, w, cx)
                            })),
                    )
                    .child(controls)
                    .child(
                        Button::new((SharedString::from(key.clone()), 1usize))
                            .compact()
                            .ghost()
                            .label("查看原会话")
                            .on_click(cx.listener(move |c, _, w, cx| {
                                let _ = c.store.inbox_mark(&key, "read");
                                c.inbox.open = false;
                                c.select(thread, w, cx);
                                c.locate(thread, message, w, cx);
                            })),
                    ),
            );
        }
        if has_current && !terms.is_empty() && !visible_current {
            rows = rows.child(div().text_center().text_sm().child("没有匹配的收件箱消息"));
        }
        frame
            .child(
                h_flex()
                    .p_3()
                    .gap_2()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(gpui_component::Icon::new(IconName::Inbox).size(px(16.)))
                            .child("收件箱")
                            .when(self.inbox.count > 0, |title| {
                                title.child(
                                    div()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(self.inbox.count.to_string()),
                                )
                            }),
                    )
                    .when(
                        self.inbox.rows.iter().any(|r| match r {
                            InboxRow::Ask(a) => a.unread,
                            InboxRow::News(n) => !n.seen,
                        }),
                        |row| {
                            row.child(
                                Button::new("inbox-read-all")
                                    .compact()
                                    .ghost()
                                    .label("全部标为已读")
                                    .on_click(cx.listener(|c, _, w, cx| {
                                        let result =
                                            c.store.read_all_asks().and_then(|_| c.refresh_inbox());
                                        if let Err(e) = result {
                                            w.push_notification(e.to_string(), cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                        },
                    )
                    .when(!narrow, |row| {
                        row.child(
                            Button::new("inbox-width")
                                .w(px(34.))
                                .h(px(34.))
                                .rounded_full()
                                .icon(if self.inbox.wide {
                                    IconName::Minimize
                                } else {
                                    IconName::Maximize
                                })
                                .tooltip(if self.inbox.wide {
                                    "收窄收件箱"
                                } else {
                                    "加宽收件箱"
                                })
                                .on_click(cx.listener(|c, _, _, cx| {
                                    c.inbox.wide = !c.inbox.wide;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new("close-inbox")
                            .w(px(34.))
                            .h(px(34.))
                            .rounded_full()
                            .icon(IconName::Close)
                            .tooltip("关闭收件箱")
                            .on_click(cx.listener(|c, _, w, cx| c.leave_inbox(w, cx))),
                    ),
            )
            .child(rows.when(terms.is_empty(), |v| v.child(self.inbox_thread_list(cx))))
    }
}

#[derive(IntoElement)]
pub(super) struct Pane {
    pub chat: Entity<Chat>,
    pub narrow: bool,
}
impl RenderOnce for Pane {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        self.chat.update(cx, |chat, cx| {
            if std::mem::take(&mut chat.inbox.refocus) {
                chat.panel_focus.focus(w);
            }
            chat.inbox_panel(self.narrow, w, cx)
        })
    }
}
