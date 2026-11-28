use super::*;
use gpui_component::Disableable;

impl Chat {
    pub(super) fn read_inbox(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.store.inbox_mark(id, "read") {
            w.push_notification(e.to_string(), cx);
            return;
        }
        self.inbox.reading = Some(id.to_owned());
        if let Err(e) = self.refresh_inbox() {
            w.push_notification(e.to_string(), cx);
        }
        self.panel_focus.focus(w);
        cx.notify();
    }

    pub(super) fn leave_inbox(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.inbox.reading.take().is_some() {
            self.panel_focus.focus(w);
        } else {
            self.inbox.open = false;
            self.draft.focus_handle(cx).focus(w);
        }
        cx.notify();
    }

    pub(super) fn inbox_reading(
        &self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let row = &self.inbox.rows[index];
        let id = row.id();
        let (thread, message, name, title, text, why, controls) = match row {
            InboxRow::Ask(a) => (
                a.thread,
                a.message,
                &a.name,
                &a.title,
                &a.text,
                "待你回答",
                questions::controls(cx.weak_entity(), a.thread, &a.text, &a.question(), false),
            ),
            InboxRow::News(n) => {
                let thread = n.thread;
                let message = n.message;
                let input = w.use_keyed_state(
                    SharedString::from(format!("inbox-reply-{id}")),
                    cx,
                    |w, cx| InputState::new(w, cx).placeholder("回复到原会话"),
                );
                let mut buttons = h_flex().gap_2().child(
                    Button::new("send-news-reply")
                        .compact()
                        .label("发送回复")
                        .on_click(cx.listener({
                            let input = input.clone();
                            move |c, _, w, cx| {
                                let text = input.read(cx).value().to_string();
                                if text.trim().is_empty() {
                                    input.focus_handle(cx).focus(w);
                                    return;
                                }
                                match c.store.reply_to_news(thread, message, &text) {
                                    Ok(()) => {
                                        input.update(cx, |i, cx| i.set_value("", w, cx));
                                        c.panel_focus.focus(w);
                                        c.refresh_waiting();
                                        c.schedule_waiting(thread, cx);
                                    }
                                    Err(e) => w.push_notification(e.to_string(), cx),
                                }
                                cx.notify();
                            }
                        })),
                );
                if !n.done {
                    let id = id.clone();
                    buttons = buttons.child(
                        Button::new("finish-inbox-message")
                            .ghost()
                            .compact()
                            .label("标记完成")
                            .on_click(cx.listener(move |c, _, w, cx| {
                                if let Err(e) = c
                                    .store
                                    .inbox_mark(&id, "done")
                                    .and_then(|_| c.refresh_inbox())
                                {
                                    w.push_notification(e.to_string(), cx);
                                }
                                cx.notify();
                            })),
                    );
                }
                (
                    thread,
                    message,
                    &n.name,
                    &n.title,
                    &n.text,
                    if n.done { "已完成" } else { "普通消息" },
                    v_flex()
                        .gap_2()
                        .child(Input::new(&input))
                        .child(buttons)
                        .into_any_element(),
                )
            }
        };
        let neighbor = |step: isize| -> Option<String> {
            if self.inbox.rows[index].done() {
                return None;
            }
            let mut i = index;
            loop {
                i = i.checked_add_signed(step)?;
                let row = self.inbox.rows.get(i)?;
                if !row.done() && matches_query(row, &self.inbox.query) {
                    return Some(row.id());
                }
            }
        };
        let nav = |label: &'static str, next: Option<String>| {
            Button::new(label)
                .ghost()
                .compact()
                .label(label)
                .disabled(next.is_none())
                .on_click(cx.listener(move |c, _, w, cx| {
                    if let Some(next) = &next {
                        c.read_inbox(next, w, cx);
                    }
                }))
        };
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .p_2()
                    .gap_1()
                    .child(
                        Button::new("back-to-inbox")
                            .ghost()
                            .compact()
                            .label("返回")
                            .on_click(cx.listener(|c, _, w, cx| c.leave_inbox(w, cx))),
                    )
                    .child(div().flex_1().child("收件箱"))
                    .child(nav("上一条", neighbor(-1)))
                    .child(nav("下一条", neighbor(1)))
                    .child(
                        Button::new("close-reader")
                            .ghost()
                            .compact()
                            .icon(gpui_component::IconName::Close)
                            .on_click(cx.listener(|c, _, w, cx| {
                                c.inbox.reading = None;
                                c.leave_inbox(w, cx);
                            })),
                    ),
            )
            .child(
                Button::new("reading-origin")
                    .ghost()
                    .compact()
                    .justify_start()
                    .label(title.clone())
                    .on_click(cx.listener(move |c, _, w, cx| {
                        c.inbox.reading = None;
                        c.select(thread, w, cx);
                        c.locate(thread, message, w, cx);
                    })),
            )
            .child(
                v_flex()
                    .id("inbox-reader-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_3()
                    .p_3()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(panel::identity(name, 22., cx))
                            .child(name.clone())
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(why),
                            ),
                    )
                    .child(markdown_body::Body {
                        key: format!("inbox-words-{id}").into(),
                        source: text.clone().into(),
                    })
                    .child(div().text_sm().child("你"))
                    .child(controls),
            )
    }
}
