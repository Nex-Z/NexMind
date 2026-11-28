use super::*;

impl Chat {
    pub(super) fn refresh_waiting(&mut self) {
        match self.store.waiting_lines() {
            Ok(waiting) => self.waiting = waiting,
            Err(e) => self.error = e.to_string(),
        }
    }

    pub(super) fn schedule_waiting(&self, thread: Thread, cx: &mut Context<Self>) {
        if self.waiting.contains_key(&thread) {
            let view = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = view.update(cx, |chat, cx| chat.drain_waiting(thread, cx));
            });
        }
    }

    fn drain_waiting(&mut self, thread: Thread, cx: &mut Context<Self>) {
        if self.is_busy(thread) || !self.thread_engine_ready(thread) {
            return;
        }
        if let Thread::Bot(id) = thread {
            use nexmind::jobs::QueueClaim;
            match self.store.claim_direct_queue(id) {
                Ok(QueueClaim::Started(run)) => {
                    self.refresh_waiting();
                    self.show_dispatch(thread);
                    self.launch_reply(thread, run.speaker(), Default::default(), Some(run), cx);
                }
                Ok(QueueClaim::Busy) => self.retry_external(thread, cx),
                Ok(QueueClaim::Empty) => self.refresh_waiting(),
                Err(e) => self.error = e.to_string(),
            }
            cx.notify();
            return;
        }
        let Thread::Channel(room) = thread else {
            return;
        };
        use nexmind::room_questions::AnswerClaim;
        match self.store.claim_room_answer(room) {
            Ok(AnswerClaim::NoAnswer) => (),
            Ok(AnswerClaim::Busy) => {
                self.retry_external(thread, cx);
                return;
            }
            Ok(AnswerClaim::Held) => return,
            Ok(AnswerClaim::Unavailable) => {
                self.error = "发问成员已离开频道，答案已保存".into();
                self.refresh_waiting();
                self.show_dispatch(thread);
                self.schedule_waiting(thread, cx);
                cx.notify();
                return;
            }
            Ok(AnswerClaim::Started(run)) => {
                self.refresh_waiting();
                self.show_dispatch(thread);
                self.launch_reply(thread, run.speaker(), Default::default(), Some(run), cx);
                cx.notify();
                return;
            }
            Err(e) => {
                self.error = e.to_string();
                cx.notify();
                return;
            }
        }
        match self.store.turn_running(thread) {
            Ok(true) => {
                self.retry_external(thread, cx);
                return;
            }
            Err(e) => {
                self.error = e.to_string();
                cx.notify();
                return;
            }
            Ok(false) => {}
        }
        let result = self
            .store
            .dispatch_planned(room, Some(self.provider.scope()));
        self.refresh_waiting();
        match result {
            Ok(Some(turns)) => {
                self.show_dispatch(thread);
                self.begin_plan(thread, turns, cx);
            }
            Ok(None) => {}
            Err(e) => self.error = format!("待发消息：{e}"),
        }
        cx.notify();
    }

    // A foreign process can exit without another WAL event. Keep one retry
    // only while this conversation has actual waiting work.
    fn retry_external(&mut self, thread: Thread, cx: &mut Context<Self>) {
        if self.wait_retry.contains_key(&thread) {
            return;
        }
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_secs(1));
        self.wait_retry.insert(
            thread,
            cx.spawn(async move |view, cx| {
                timer.await;
                let _ = view.update(cx, |chat, cx| {
                    chat.wait_retry.remove(&thread);
                    if chat.waiting.contains_key(&thread) {
                        chat.drain_waiting(thread, cx);
                    }
                });
            }),
        );
    }
    pub(super) fn show_dispatch(&mut self, thread: Thread) {
        if self.selected == Some(thread) && self.located.is_none() {
            match self.store.history(thread, None) {
                Ok(page) => {
                    self.reset_history_tail(
                        page.messages.len() + usize::from(page.earlier.is_some()),
                    );
                    self.history = page;
                }
                Err(e) => self.error = e.to_string(),
            }
        }
        self.refresh_preview(thread);
    }

    pub(super) fn waiting_view(&self, thread: Thread, cx: &Context<Self>) -> Option<Div> {
        let lines = self.waiting.get(&thread)?;
        let mut list = v_flex()
            .id("queued-messages")
            .max_h(px(144.))
            .overflow_y_scroll()
            .gap_1()
            .child(format!("待发消息 ({})", lines.len()));
        for line in lines {
            let id = line.id;
            let preview = SharedString::from(line.preview.clone());
            let tooltip = preview.clone();
            list = list.child(
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .id(("queued-preview", id as usize))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .tooltip(move |window, cx| {
                                gpui_component::tooltip::Tooltip::new(tooltip.clone())
                                    .build(window, cx)
                            })
                            .child(preview),
                    )
                    .child(
                        Button::new(("edit-queued", id as usize))
                            .compact()
                            .label("编辑")
                            .tooltip("编辑：把这条消息移回输入框")
                            .on_click(cx.listener(move |this, _, w, cx| {
                                let current = this.draft.read(cx).value();
                                match this.store.edit_waiting(thread, id, &current) {
                                    Ok(text) => {
                                        let cursor = if current.trim().is_empty() {
                                            text.len()
                                        } else {
                                            text.len() - current.len() - 2
                                        };
                                        this.saved_draft = text.clone();
                                        this.draft.update(cx, |s, cx| {
                                            use gpui_component::input::RopeExt;
                                            s.set_value(text, w, cx);
                                            let pos = s.text().offset_to_position(cursor);
                                            s.set_cursor_position(pos, w, cx);
                                        });
                                        this.draft.focus_handle(cx).focus(w);
                                    }
                                    Err(rusqlite::Error::QueryReturnedNoRows) => {
                                        this.error =
                                            "这条消息已离开待发列表，当前草稿已保留".into();
                                    }
                                    Err(e) => this.error = e.to_string(),
                                }
                                this.refresh_waiting();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("cancel-queued", id as usize))
                            .compact()
                            .label("取消")
                            .tooltip("删除这条排队的消息")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Err(e) = this.store.cancel_waiting(thread, id) {
                                    this.error = match e {
                                        rusqlite::Error::QueryReturnedNoRows => {
                                            "这条消息已离开待发列表".into()
                                        }
                                        other => other.to_string(),
                                    };
                                }
                                this.refresh_waiting();
                                this.schedule_waiting(thread, cx);
                                cx.notify();
                            })),
                    ),
            );
        }
        Some(div().child(list))
    }
}
