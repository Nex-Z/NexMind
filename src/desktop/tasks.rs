use super::*;
use gpui_component::dialog::DialogButtonProps;

impl Chat {
    pub(super) fn task_owner(&self, id: i64) -> i64 {
        if id > 0 {
            id
        } else {
            self.tasks.iter().find(|t| t.id == id).map_or(id, |t| t.bot)
        }
    }
    pub(super) fn sidebar_thread(&self, bot: i64) -> Thread {
        if let Some(Thread::Bot(id)) = self.selected
            && self.task_owner(id) == bot
        {
            return Thread::Bot(id);
        }
        Thread::Bot(
            self.tasks
                .iter()
                .find(|t| t.bot == bot && t.selected)
                .map_or(bot, |t| t.id),
        )
    }
    pub(super) fn task_title_dialog(
        &self,
        bot: i64,
        thread: Option<i64>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = thread
            .and_then(|id| self.tasks.iter().find(|t| t.id == id))
            .map(|t| t.title.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("会话名称")
                .default_value(title)
        });
        let focus = input.focus_handle(cx);
        let view = cx.weak_entity();
        w.open_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            let input = input.clone();
            dialog
                .title(if thread.is_some() {
                    "重命名会话"
                } else {
                    "新建会话"
                })
                .child(Input::new(&input))
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("保存")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    let title = input.read(cx).value().trim().to_owned();
                    if thread.is_some() && title.is_empty() {
                        return false;
                    }
                    view.update(cx, |chat, cx| {
                        let result = match thread {
                            Some(id) => chat.store.rename_task(bot, id, &title).map(|()| id),
                            None => chat.store.create_task(bot, &title, true),
                        };
                        match result {
                            Ok(id) => {
                                if thread.is_none() || chat.selected == Some(Thread::Bot(id)) {
                                    chat.select(Thread::Bot(id), w, cx);
                                } else if let Err(e) = chat.reload_tree() {
                                    w.push_notification(e.to_string(), cx);
                                    return false;
                                } else {
                                    cx.notify();
                                }
                                true
                            }
                            Err(e) => {
                                w.push_notification(e.to_string(), cx);
                                false
                            }
                        }
                    })
                    .unwrap_or(true)
                })
        });
        focus.focus(w);
    }
}

impl Chat {
    pub(super) fn fork_from(
        &mut self,
        thread: Thread,
        message: Option<i64>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy(thread) {
            w.push_notification("请在当前回复结束后创建新会话", cx);
            return;
        }
        let Some(path) = self.store.search_path() else {
            return;
        };
        let runtime = self.runtime.clone();
        cx.spawn_in(w, async move |view, cx| {
            let result = runtime
                .spawn_blocking(move || -> rusqlite::Result<Thread> {
                    let mut db = Workspace::open(&path)?;
                    let anchor = match message {
                        Some(id) => {
                            nexmind::forks::Anchor::Message(db.public_message_number(thread, id)?)
                        }
                        None => nexmind::forks::Anchor::Latest,
                    };
                    match thread {
                        Thread::Bot(n) => db
                            .fork_task(db.direct_owner(n)?, n, anchor)
                            .map(Thread::Bot),
                        Thread::Channel(n) => db
                            .fork_room_thread(db.room_owner(n)?, n, anchor)
                            .map(Thread::Channel),
                    }
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = cx.update(|w, cx| {
                let _ = view.update(cx, |chat, cx| match result {
                    Ok(id) if chat.selected == Some(thread) => {
                        chat.select(id, w, cx);
                        chat.refresh_preview(id);
                        chat.load_feed(false, cx);
                    }
                    Ok(_) => {
                        w.push_notification("已创建独立会话", cx);
                    }
                    Err(e) => {
                        w.push_notification(e, cx);
                    }
                });
            });
        })
        .detach();
    }
}

impl Chat {
    pub(super) fn confirm_task_delete(
        &self,
        owner: i64,
        thread: Thread,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match thread {
            Thread::Bot(id) => self
                .tasks
                .iter()
                .find(|t| t.bot == owner && t.id == id)
                .map(|t| t.display_title()),
            Thread::Channel(id) => self
                .room_tasks
                .iter()
                .find(|t| t.room == owner && t.id == id)
                .map(|t| nexmind::tasks::localized_title(&t.title)),
        };
        let Some(name) = name else { return };
        let title = format!("删除“{name}”？");
        let Some(path) = self.store.search_path() else {
            return;
        };
        let runtime = self.runtime.clone();
        let view = cx.weak_entity();
        w.open_dialog(cx, move |d, _, _| {
            let runtime = runtime.clone();
            let view = view.clone();
            let path = path.clone();
            d.title(title.clone())
                .child("这个会话的消息、草稿和待发消息将永久删除。已创建的独立副本仍可打开。")
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("删除会话")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    let _ = view.update(cx, |_, cx| {
                        let path = path.clone();
                        let work = runtime.spawn_blocking(move || -> rusqlite::Result<_> {
                            let mut db = Workspace::open(&path)?;
                            match thread {
                                Thread::Bot(id) => db.delete_tasks(owner, &[id], false),
                                Thread::Channel(id) => db.delete_room_threads(owner, &[id], false),
                            }
                        });
                        cx.spawn_in(w, async move |view, cx| {
                            let result = work
                                .await
                                .map_err(|e| e.to_string())
                                .and_then(|r| r.map_err(|e| e.to_string()));
                            let _ = view.update_in(cx, |chat, w, cx| match result {
                                Ok(r) if r.refused.iter().any(|x| x.1 == "busy") => {
                                    w.push_notification("此会话正在回复，请先停止", cx)
                                }
                                Ok(_) => {
                                    if let Err(e) = chat.sync_catalog(w, cx) {
                                        w.push_notification(e.to_string(), cx);
                                    }
                                }
                                Err(e) => w.push_notification(e, cx),
                            });
                        })
                        .detach();
                    });
                    true
                })
        });
    }
}
