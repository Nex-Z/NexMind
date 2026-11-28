use super::*;
use gpui_component::dialog::DialogButtonProps;
use std::time::Duration;

impl Chat {
    fn reload_bot_lists(&mut self) -> rusqlite::Result<()> {
        self.bots = self.store.bots()?;
        self.archived = self.store.archived_bots()?;
        self.tasks = self.store.direct_tasks()?;
        Ok(())
    }

    pub(super) fn confirm_archive(&self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, name)) = self.bots.iter().find(|b| b.0 == id) else {
            return;
        };
        let title = format!("归档 {name}？");
        let view = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            dialog
                .title(title.clone())
                .child("机器人会从侧栏移出。你可以在已归档机器人中恢复它和原有对话。")
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("归档")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, window, cx| {
                    view.update(cx, |chat, cx| {
                        let selected =
                            matches!(chat.selected,Some(Thread::Bot(t)) if chat.task_owner(t)==id);
                        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                            chat.flush_draft(cx)?;
                            chat.store.archive_bot(id)?;
                            chat.reload_bot_lists()?;
                            Ok(())
                        })();
                        if let Err(e) = result {
                            chat.error = e.to_string();
                            cx.notify();
                            return false;
                        }
                        if selected && let Some(next) = chat.bots.first() {
                            chat.select(chat.sidebar_thread(next.0), window, cx);
                        }
                        let timeout = cx.background_executor().timer(Duration::from_secs(5));
                        let task = cx.spawn(async move |view, cx| {
                            timeout.await;
                            let _ = view.update(cx, |chat, cx| {
                                chat.archive_undo = None;
                                cx.notify();
                            });
                        });
                        chat.archive_undo = Some((id, task));
                        chat.search_messages(cx);
                        cx.notify();
                        true
                    })
                    .unwrap_or(true)
                })
        });
    }

    fn restore_archived(&mut self, ids: &[i64], window: &mut Window, cx: &mut Context<Self>) {
        let result = self
            .store
            .restore_bots(ids)
            .and_then(|()| self.reload_bot_lists());
        match result {
            Ok(()) => {
                self.archive_undo = None;
                for task in &self.tasks {
                    if ids.contains(&task.bot) {
                        self.schedule_waiting(Thread::Bot(task.id), cx);
                    }
                }
                if let Some(first) = ids.first() {
                    self.refresh_preview(Thread::Bot(*first));
                    self.select(self.sidebar_thread(*first), window, cx);
                }
                for other in ids.iter().skip(1) {
                    self.refresh_preview(Thread::Bot(*other));
                }
                if window.has_active_dialog(cx) {
                    window.close_dialog(cx);
                    if !self.archived.is_empty() {
                        self.show_archived(window, cx);
                    }
                }
                self.search_messages(cx);
            }
            Err(e) => self.error = e.to_string(),
        }
        cx.notify();
    }

    fn show_archived(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let archive = self.archived.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let mut list = v_flex()
                .id("archived-list")
                .max_h(px(400.))
                .overflow_y_scroll()
                .gap_2();
            if archive.len() > 1 {
                let ids = archive.iter().map(|b| b.0).collect::<Vec<_>>();
                let view = view.clone();
                list = list.child(Button::new("restore-all").label("全部恢复").on_click(
                    move |_, w, cx| view.update(cx, |chat, cx| chat.restore_archived(&ids, w, cx)),
                ));
            }
            for (id, name) in &archive {
                let id = *id;
                let view = view.clone();
                list = list.child(
                    h_flex().justify_between().child(name.clone()).child(
                        Button::new(("restore", id as usize))
                            .label("恢复")
                            .on_click(move |_, w, cx| {
                                view.update(cx, |chat, cx| chat.restore_archived(&[id], w, cx));
                            }),
                    ),
                );
            }
            dialog.title("已归档机器人").child(list)
        });
    }

    pub(super) fn archive_footer(&self, cx: &Context<Self>) -> Div {
        let mut footer = v_flex().gap_1();
        if !self.archived.is_empty() {
            footer = footer.child(
                Button::new("archived-bots")
                    .ghost()
                    .label(format!("已归档机器人 ({})", self.archived.len()))
                    .on_click(cx.listener(|chat, _, window, cx| chat.show_archived(window, cx))),
            );
        }
        if let Some((id, _)) = &self.archive_undo
            && let Some((_, name)) = self.archived.iter().find(|b| b.0 == *id)
        {
            let id = *id;
            footer = footer.child(
                h_flex()
                    .justify_between()
                    .child(format!("已归档 {name}"))
                    .child(
                        Button::new("undo-archive")
                            .compact()
                            .label("撤销")
                            .on_click(cx.listener(move |chat, _, w, cx| {
                                chat.restore_archived(&[id], w, cx)
                            })),
                    ),
            );
        }
        footer
    }
}
