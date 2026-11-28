use super::*;
use chrono::{Local, NaiveTime, TimeZone};
use gpui_component::menu::PopupMenu;
use nexmind::{task_state::TaskPatch, tasks::DirectTask};

pub(super) fn now() -> f64 {
    chrono::Utc::now().timestamp_millis() as f64
}
pub(super) fn snoozed(t: &DirectTask) -> bool {
    t.snoozed.is_some_and(|n| n == 0. || n > now())
}
pub(super) fn status(t: &DirectTask) -> Option<&'static str> {
    if t.archived.is_some() {
        Some("已归档")
    } else if t.closed_by.is_some() {
        Some("已完成")
    } else if snoozed(t) {
        Some("已延后")
    } else if t.unread {
        Some("未读")
    } else if t.pinned {
        Some("已置顶")
    } else {
        None
    }
}
fn local_deadline(tomorrow: bool) -> Option<f64> {
    let now = Local::now();
    let time = NaiveTime::from_hms_opt(if tomorrow { 9 } else { 18 }, 0, 0)?;
    let mut day = now.date_naive();
    if tomorrow || now.time() >= time {
        day = day.succ_opt()?;
    }
    Local
        .from_local_datetime(&day.and_time(time))
        .earliest()
        .map(|x| x.timestamp_millis() as f64)
}

impl Chat {
    pub(super) fn choose_main_thread(
        &mut self,
        bot: i64,
        thread: i64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(e) = self
            .store
            .set_main_thread(bot, Some(thread))
            .and_then(|()| self.reload_tree())
        {
            w.push_notification(e.to_string(), cx);
        }
        cx.notify();
    }

    pub(super) fn task_deadline(&mut self, cx: &mut Context<Self>) {
        let at = now();
        let nearest = self
            .tasks
            .iter()
            .filter_map(|t| t.snoozed)
            .filter(|ts| *ts > at)
            .min_by(f64::total_cmp);
        if self.wake.as_ref().map(|(n, _)| *n) == nearest {
            return;
        }
        self.wake = nearest.map(|n| {
            let millis = (n - at).ceil().clamp(1., 2_147_483_647.) as u64;
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(millis));
            (
                n,
                cx.spawn(async move |chat, cx| {
                    timer.await;
                    let _ = chat.update(cx, |chat, cx| {
                        chat.wake = None;
                        cx.notify();
                    });
                }),
            )
        });
    }
    fn change_task_flags(
        &mut self,
        id: i64,
        patch: TaskPatch<'_>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bot = self.task_owner(id);
        let t = Thread::Bot(id);
        if patch.archived.is_some() || patch.snoozed.is_some() {
            match self.store.turn_running(t) {
                Ok(false) if !self.is_busy(t) => {}
                Ok(_) => {
                    w.push_notification("请在当前回复结束后更改会话状态", cx);
                    return;
                }
                Err(e) => {
                    w.push_notification(e.to_string(), cx);
                    return;
                }
            }
        }
        if let Err(e) = self
            .store
            .update_task(bot, id, patch)
            .and_then(|()| self.reload_tree())
        {
            w.push_notification(e.to_string(), cx);
        }
        cx.notify();
    }
}

pub(super) fn menu(
    mut menu: PopupMenu,
    t: &DirectTask,
    view: WeakEntity<Chat>,
    busy: bool,
    w: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let id = t.id;
    let pin = t.pinned;
    let archived = t.archived.is_some();
    let main_view = view.clone();
    let bot = t.bot;
    if t.can_set_main() {
        menu = menu.item(
            PopupMenuItem::new(if t.main {
                "当前主会话"
            } else {
                "设为主会话"
            })
            .disabled(t.main)
            .on_click(move |_, w, cx| {
                let _ = main_view.update(cx, |chat, cx| {
                    chat.choose_main_thread(bot, id, w, cx);
                });
            }),
        );
    }
    let mark = view.clone();
    let unread = t.unread;
    menu = menu.item(
        PopupMenuItem::new(if unread {
            "标为已读"
        } else {
            "标为未读"
        })
        .on_click(move |_, w, cx| {
            let _ = mark.update(cx, |chat, cx| {
                use nexmind::direct_reads::ReadAction;
                let action = if unread {
                    ReadAction::Read
                } else {
                    ReadAction::Unread
                };
                if let Err(e) = chat
                    .store
                    .direct_read(bot, Some(id), action, None)
                    .and_then(|()| chat.refresh_direct_reads())
                {
                    w.push_notification(e.to_string(), cx);
                }
                cx.notify();
            });
        }),
    );
    let pv = view.clone();
    menu = menu.item(
        PopupMenuItem::new(if pin {
            "取消置顶会话"
        } else {
            "置顶会话"
        })
        .on_click(move |_, w, cx| {
            let _ = pv.update(cx, |c, cx| {
                c.change_task_flags(
                    id,
                    TaskPatch {
                        pinned: Some(!pin),
                        ..Default::default()
                    },
                    w,
                    cx,
                )
            });
        }),
    );
    let av = view.clone();
    menu = menu.item(
        PopupMenuItem::new(if archived {
            "恢复会话"
        } else {
            "归档会话"
        })
        .disabled(busy)
        .on_click(move |_, w, cx| {
            let _ = av.update(cx, |c, cx| {
                c.change_task_flags(
                    id,
                    TaskPatch {
                        archived: Some((!archived).then(now)),
                        ..Default::default()
                    },
                    w,
                    cx,
                )
            });
        }),
    );
    if snoozed(t) {
        let wake = view.clone();
        menu = menu.item(PopupMenuItem::new("取消延后").on_click(move |_, w, cx| {
            let _ = wake.update(cx, |c, cx| {
                c.change_task_flags(
                    id,
                    TaskPatch {
                        snoozed: Some(None),
                        ..Default::default()
                    },
                    w,
                    cx,
                )
            });
        }));
    }
    if busy {
        return menu;
    }
    menu.submenu("稍后处理", w, cx, move |mut menu, _, _| {
        for (label, deadline) in [
            ("有新动态时", Some(0.)),
            ("下一个 18:00", local_deadline(false)),
            ("明天 09:00", local_deadline(true)),
        ] {
            let Some(n) = deadline else { continue };
            let view = view.clone();
            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                let _ = view.update(cx, |c, cx| {
                    c.change_task_flags(
                        id,
                        TaskPatch {
                            snoozed: Some(Some(n)),
                            ..Default::default()
                        },
                        w,
                        cx,
                    )
                });
            }));
        }
        menu
    })
}
