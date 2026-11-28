use super::*;
use nexmind::room_feed::Summary;
use std::collections::{HashMap, HashSet};

pub(super) struct Feed {
    pub room: i64,
    pub members: Vec<i64>,
    pub open: Option<i64>,
    archived: bool,
    rows: Vec<Summary>,
    visible: Vec<Item>,
    revealed: HashSet<i64>,
    marked: Vec<(usize, i64)>,
    jump: Option<(usize, i64, bool)>,
    list: ListState,
    read: Option<Task<()>>,
    edit: Option<Task<()>>,
    saved: String,
    failed: bool,
    loaded: bool,
}
enum Item {
    ArchiveToggle,
    Empty,
    Row(usize),
    Fold(Vec<i64>),
}

impl Chat {
    pub(super) fn show_room(&mut self, room: i64, w: &mut Window, cx: &mut Context<Self>) {
        if !self.flush_memory(w, cx) {
            return;
        }
        self.inbox.open = false;
        self.map_page = None;
        self.routine_page = None;
        if w.viewport_size().width < px(768.) {
            self.exit_feed(cx);
            self.select(self.room_sidebar_thread(room), w, cx);
            return;
        }
        if self.feed.as_ref().is_some_and(|f| f.room == room) {
            if let Some(f) = &mut self.feed {
                f.open = None;
            }
            self.panel = None;
            self.narrow_sidebar = false;
            self.rebuild_feed(cx);
            self.feed_input.focus_handle(cx).focus(w);
            return;
        }
        self.exit_feed(cx);
        let thread = self.room_sidebar_thread(room);
        self.select_view(thread, false, w, cx);
        if self.selected != Some(thread) {
            return;
        }
        let (saved, members) = match self
            .store
            .feed_draft(room)
            .and_then(|draft| Ok((draft, self.store.channel(room)?.members)))
        {
            Ok(data) => data,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        self.feed_input
            .update(cx, |s, cx| s.set_value(saved.clone(), w, cx));
        self.feed = Some(Feed {
            room,
            members,
            open: None,
            archived: false,
            rows: vec![],
            visible: vec![],
            revealed: Default::default(),
            marked: Vec::new(),
            jump: None,
            list: ListState::new(0, ListAlignment::Bottom, px(160.)),
            read: None,
            edit: None,
            saved,
            failed: false,
            loaded: false,
        });
        self.load_feed(false, cx);
        self.feed_input.focus_handle(cx).focus(w);
    }
    pub(super) fn exit_feed(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.flush_feed(cx) {
            self.error = e.to_string();
        }
        self.feed = None;
    }
    pub(super) fn flush_feed(&mut self, cx: &App) -> rusqlite::Result<()> {
        if let Some(f) = &mut self.feed {
            let text = self.feed_input.read(cx).value();
            if text.as_ref() != f.saved {
                self.store.set_feed_draft(f.room, &text)?;
                f.saved = text.to_string();
            }
        }
        Ok(())
    }
    pub(super) fn feed_edited(&mut self, cx: &mut Context<Self>) {
        if self.feed.is_none() {
            return;
        }
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(450));
        let edit = cx.spawn(async move |view, cx| {
            timer.await;
            let _ = view.update(cx, |chat, cx| {
                if let Err(e) = chat.flush_feed(cx) {
                    chat.error = e.to_string();
                    cx.notify();
                }
            });
        });
        self.feed.as_mut().unwrap().edit = Some(edit);
        cx.notify();
    }
    pub(super) fn load_feed(&mut self, debounce: bool, cx: &mut Context<Self>) {
        let Some(f) = &mut self.feed else { return };
        let Some(path) = self.store.search_path() else {
            return;
        };
        let (room, archived) = (f.room, f.archived);
        let rt = self.runtime.clone();
        f.read = Some(cx.spawn(async move |view, cx| {
            if debounce {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(400))
                    .await;
            }
            let result = rt
                .spawn_blocking(move || nexmind::room_feed::read(&path, room, archived))
                .await
                .map_err(|e| e.to_string())
                .and_then(|v| v.map_err(|e| e.to_string()));
            let _ = view.update(cx, |chat, cx| {
                let Some(f) = &mut chat.feed else { return };
                if (f.room, f.archived) != (room, archived) {
                    return;
                }
                match result {
                    Ok(rows) => {
                        f.rows = rows;
                        f.failed = false;
                        f.loaded = true;
                    }
                    Err(_) => f.failed = !f.loaded,
                }
                chat.rebuild_feed(cx);
            });
        }));
    }
    pub(super) fn rebuild_feed(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &mut self.feed else { return };
        let tasks: HashMap<_, _> = self
            .room_tasks
            .iter()
            .filter(|t| t.room == f.room)
            .map(|t| (t.id, t))
            .collect();
        let mut items = Vec::new();
        let has_archived = f.loaded && tasks.values().any(|t| t.archived.is_some());
        if has_archived {
            items.push(Item::ArchiveToggle);
        }
        f.marked.clear();
        for (i, row) in f.rows.iter().enumerate() {
            let Some(t) = tasks.get(&row.id) else {
                continue;
            };
            if row.first.is_none() || (!f.archived && t.archived.is_some()) {
                continue;
            }
            let thread = Thread::Channel(t.id);
            if t.closed.is_some()
                && !t.pinned
                && !t.unread
                && !t.needs_answer
                && f.open != Some(t.id)
                && !f.revealed.contains(&t.id)
                && !self.pending.contains_key(&thread)
                && !self.routing.contains_key(&thread)
                && !self.waiting.contains_key(&thread)
            {
                if let Some(Item::Fold(ids)) = items.last_mut() {
                    ids.push(t.id);
                } else {
                    items.push(Item::Fold(vec![t.id]));
                }
            } else {
                if t.unread || t.needs_answer {
                    f.marked.push((items.len(), t.id));
                }
                items.push(Item::Row(i));
            }
        }
        if f.loaded && items.len() == usize::from(has_archived) {
            items.push(Item::Empty);
        }
        // Preserve the viewport when an existing discussion gains a reply.
        if items.len() != f.visible.len() {
            f.list.reset(items.len());
        }
        f.visible = items;
        cx.notify();
    }
    pub(super) fn open_feed_thread(&mut self, id: i64, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.feed {
            f.open = Some(id);
        }
        self.select(Thread::Channel(id), w, cx);
        self.rebuild_feed(cx);
    }
    fn send_feed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(room) = self.feed.as_ref().map(|f| f.room) else {
            return;
        };
        let text = self.feed_input.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        if let Err(e) = self.flush_feed(cx) {
            w.push_notification(e.to_string(), cx);
            return;
        }
        match self.store.start_feed_with_connection(
            room,
            &text,
            Some(self.provider.scope()),
            self.provider_ready,
        ) {
            Ok((id, plan)) => {
                if let Err(e) = self.refresh_holds(cx) {
                    self.error = e.to_string();
                }
                if let Some(f) = &mut self.feed {
                    f.saved.clear();
                    f.edit = None;
                }
                self.feed_input.update(cx, |s, cx| s.set_value("", w, cx));
                self.open_feed_thread(id, w, cx);
                self.refresh_preview(Thread::Channel(id));
                self.begin_plan(Thread::Channel(id), plan, cx);
                self.load_feed(false, cx);
                self.draft.focus_handle(cx).focus(w);
            }
            Err(e) => w.push_notification(e, cx),
        }
    }
}
impl Chat {
    fn feed_speaker(&self, bot: Option<i64>) -> String {
        match bot {
            Some(id) => self
                .bots
                .iter()
                .chain(&self.archived)
                .find(|b| b.0 == id)
                .map_or_else(|| "机器人".into(), |b| b.1.clone()),
            None => "你".into(),
        }
    }
    fn feed_item(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(f) = &self.feed else {
            return div().into_any_element();
        };
        match f.visible.get(index) {
            Some(Item::ArchiveToggle) => h_flex()
                .mt_2()
                .justify_center()
                .child(
                    Button::new("feed-archived")
                        .ghost()
                        .h_7()
                        .label(if f.archived {
                            "隐藏已归档"
                        } else {
                            "显示已归档"
                        })
                        .on_click(cx.listener(|chat, _, _, cx| {
                            if let Some(f) = &mut chat.feed {
                                f.archived = !f.archived;
                            }
                            chat.rebuild_feed(cx);
                            chat.load_feed(false, cx);
                        })),
                )
                .into_any_element(),
            Some(Item::Empty) => div()
                .w_full()
                .py_6()
                .text_center()
                .text_size(px(13.))
                .text_color(cx.theme().muted_foreground)
                .child("还没有讨论。在下方输入即可发起讨论。")
                .into_any_element(),
            Some(Item::Fold(ids)) => {
                let next = ids.iter().rev().take(10).copied().collect::<Vec<_>>();
                Button::new(("feed-fold", index))
                    .ghost()
                    .w_full()
                    .label(format!("展开已完成的讨论（{}）", ids.len()))
                    .on_click(cx.listener(move |chat, _, _, cx| {
                        if let Some(f) = &mut chat.feed {
                            f.revealed.extend(next.iter().copied());
                        }
                        chat.rebuild_feed(cx);
                        if let Some(f) = &chat.feed {
                            f.list.scroll_to_reveal_item(index);
                        }
                    }))
                    .into_any_element()
            }
            Some(Item::Row(i)) => {
                let row = &f.rows[*i];
                let first = row
                    .first
                    .as_ref()
                    .expect("visible discussion has an opening line");
                let id = row.id;
                let who = self.feed_speaker(first.bot);
                let preview = first.preview();
                let preview = if first.bot.is_some() {
                    markdown_body::Body {
                        key: format!("feed-preview-{id}-{preview}").into(),
                        source: preview.into(),
                    }
                    .into_any_element()
                } else {
                    div().child(preview).into_any_element()
                };
                let now = chrono::Local::now().timestamp_millis();
                let face = |bot: Option<i64>, name: &str, size| {
                    panel::bot_identity(
                        bot.and_then(|id| self.mascots.get(&id)),
                        name,
                        size,
                        window,
                        cx,
                    )
                };
                let mut replies = h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground);
                if row.replies == 0 {
                    replies = replies.child("暂无回复");
                } else {
                    let mut faces = h_flex().gap(px(2.));
                    for bot in row.repliers.iter().copied().take(3) {
                        faces = faces.child(face(bot, &self.feed_speaker(bot), 18.));
                    }
                    replies = replies
                        .child(faces)
                        .child(format!("{} 条回复", row.replies));
                    if let Some(last) = row.last_reply_at {
                        replies = replies.child(format!(
                            "最近回复：{}",
                            room_threads::updated_label(last, now)
                        ));
                    }
                }
                let task = self.room_tasks.iter().find(|t| t.id == id);
                let state = task.and_then(|t| {
                    if t.archived.is_some() {
                        Some("已归档")
                    } else if t.closed.is_some() {
                        Some("已完成")
                    } else if t.pinned {
                        Some("已置顶")
                    } else {
                        None
                    }
                });
                let card = div()
                    .relative()
                    .w_full()
                    .px_3()
                    .py_2()
                    .child(
                        h_flex()
                            .w_full()
                            .items_start()
                            .gap_3()
                            .child(face(first.bot, &who, 32.))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .items_start()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap_2()
                                            .child(who)
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(room_threads::updated_label(
                                                        first.at, now,
                                                    )),
                                            )
                                            .children(task.and_then(|t| {
                                                if t.needs_answer {
                                                    Some("待你回答")
                                                } else if t.unread {
                                                    Some("● 未读")
                                                } else {
                                                    None
                                                }
                                            }))
                                            .children(state),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_left()
                                            .whitespace_normal()
                                            .text_size(px(15.))
                                            .line_height(px(22.))
                                            .max_h(px(110.))
                                            .overflow_hidden()
                                            .child(preview),
                                    )
                                    .child(replies),
                            ),
                    )
                    .child(
                        Button::new(("feed-discussion", id as usize))
                            .absolute()
                            .inset_0()
                            .w_full()
                            .h_full()
                            .ghost()
                            .selected(f.open == Some(id))
                            .on_click(
                                cx.listener(move |chat, _, w, cx| chat.open_feed_thread(id, w, cx)),
                            ),
                    );
                match task {
                    Some(t) => {
                        let menu = self.room_menu_actions(t, cx);
                        div()
                            .relative()
                            .group("feed-discussion-row")
                            .child(self.room_card_actions(t, card, "feed-card-actions", cx))
                            .child(
                                div()
                                    .absolute()
                                    .top_1()
                                    .right_1()
                                    .occlude()
                                    .opacity(0.)
                                    .group_hover("feed-discussion-row", |s| s.opacity(1.))
                                    .in_focus(|s| s.opacity(1.))
                                    .child(
                                        Button::new(("feed-discussion-more", id as usize))
                                            .ghost()
                                            .compact()
                                            .label("⋯")
                                            .tooltip("讨论操作")
                                            .dropdown_menu(move |m, _, _| menu(m)),
                                    ),
                            )
                            .into_any_element()
                    }
                    None => card.into_any_element(),
                }
            }
            None => div().into_any_element(),
        }
    }
    pub(super) fn feed_panel(&self, window: &Window, cx: &Context<Self>) -> Div {
        let f = self.feed.as_ref().expect("active feed");
        let room = f.room;
        let name = self
            .channels
            .iter()
            .find(|c| c.0 == room)
            .map(|c| c.1.clone())
            .unwrap_or_default();
        let thread = self.room_sidebar_thread(room);
        let mut header = h_flex()
            .gap_2()
            .child(panel::identity(&name, 30., cx))
            .child(
                div()
                    .id("feed-details-trigger")
                    .min_w_0()
                    .track_focus(&self.panel_opener)
                    .key_context("Identity")
                    .border_1()
                    .rounded_md()
                    .border_color(if self.panel_opener.is_focused(window) {
                        cx.theme().ring
                    } else {
                        cx.theme().transparent
                    })
                    .on_action(cx.listener(move |chat, _: &panel::TogglePanel, w, cx| {
                        chat.toggle_details(thread, w, cx)
                    }))
                    .child(
                        Button::new("feed-details")
                            .ghost()
                            .compact()
                            .tab_stop(false)
                            .tooltip("打开频道详情")
                            .child(div().truncate().child(name))
                            .on_click(cx.listener(move |chat, _, w, cx| {
                                chat.toggle_details(thread, w, cx)
                            })),
                    ),
            )
            .child(div().flex_1());
        let mut faces = h_flex();
        for id in f.members.iter().take(3) {
            if let Some((_, name)) = self.bots.iter().chain(&self.archived).find(|b| b.0 == *id) {
                faces = faces.child(panel::bot_identity(
                    self.mascots.get(id),
                    name,
                    24.,
                    window,
                    cx,
                ));
            }
        }
        if f.members.len() > 3 {
            faces = faces.child(format!("+{}", f.members.len() - 3));
        } else if f.members.is_empty() {
            faces = faces.child("成员");
        }
        header = header.child(
            Button::new("manage-room-members")
                .ghost()
                .compact()
                .tooltip("管理频道成员")
                .child(faces)
                .on_click(cx.listener(move |chat, _, w, cx| chat.open_room_members(room, w, cx))),
        );
        let view = cx.weak_entity();
        // GPUI measures just the virtualized rows. Use their painted bounds so
        // bottom-aligned lists, wrapped previews, and window resizes agree.
        let painted = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let rows = painted.clone();
        let body = list(f.list.clone(), move |index, window, cx| {
            let row = view
                .update(cx, |c, cx| c.feed_item(index, window, cx))
                .unwrap_or_else(|_| div().into_any_element());
            let rows = rows.clone();
            div()
                .child(row)
                .on_children_prepainted(move |bounds, _, _| {
                    if let Some(b) = bounds.first() {
                        rows.borrow_mut().push((index, *b));
                    }
                })
                .into_any_element()
        })
        .size_full();
        let view = cx.weak_entity();
        let measured =
            div()
                .size_full()
                .child(body)
                .on_children_prepainted(move |bounds, _, cx| {
                    let Some(frame) = bounds.first() else { return };
                    let mut first = usize::MAX;
                    let mut last = 0;
                    for (ix, b) in painted.borrow_mut().drain(..) {
                        if b.bottom() > frame.top() && b.top() < frame.bottom() {
                            first = first.min(ix);
                            last = last.max(ix);
                        }
                    }
                    let _ = view.update(cx, |c, cx| {
                        let Some(f) = c.feed.as_mut().filter(|f| f.room == room) else {
                            return;
                        };
                        let jump = if first <= last {
                            hidden_mark(&f.marked, first, last)
                        } else {
                            None
                        };
                        if f.jump != jump {
                            f.jump = jump;
                            cx.notify();
                        }
                    });
                });
        let mut body = div().relative().flex_1().min_h_0().child(measured);
        if let Some((index, id, above)) = f.jump {
            body = body.child(
                div().absolute().right_2().bottom_2().occlude().child(
                    Button::new("feed-jump-unread")
                        .compact()
                        .label(if above {
                            "↑ 上方有待查看讨论"
                        } else {
                            "↓ 下方有待查看讨论"
                        })
                        .on_click(cx.listener(move |c, _, _, cx| {
                            if let Some(f) = &c.feed
                                && f.marked.binary_search(&(index, id)).is_ok()
                            {
                                f.list.scroll_to_reveal_item(index);
                                cx.notify();
                            }
                        })),
                ),
            );
        }
        let panel = v_flex()
            .h_full()
            .flex_1()
            .min_w_0()
            .p_4()
            .gap_3()
            .child(header);
        if f.failed {
            body = v_flex().flex_1().min_h_0().justify_end().child(
                h_flex()
                    .justify_center()
                    .gap_2()
                    .py_6()
                    .text_size(px(13.))
                    .text_color(cx.theme().muted_foreground)
                    .child("无法加载讨论。")
                    .child(
                        Button::new("feed-retry")
                            .label("重试")
                            .on_click(cx.listener(|c, _, _, cx| c.load_feed(false, cx))),
                    ),
            );
        }
        let mut composer = h_flex()
            .gap_2()
            .w_full()
            .child(div().flex_1().min_w_0().child(Input::new(&self.feed_input)))
            .child(self.context_menu(Some(Thread::Channel(room)), "feed-context", cx));
        if !self.feed_input.read(cx).value().trim().is_empty() {
            composer = composer.child(
                Button::new("send-feed")
                    .icon(gpui_component::IconName::ArrowUp)
                    .tooltip("发起讨论")
                    .on_click(cx.listener(|c, _, w, cx| c.send_feed(w, cx))),
            );
        }
        panel.child(body).child(
            div()
                .key_context("FeedComposer")
                .on_action(cx.listener(|c, _: &SendDraft, w, cx| {
                    if c.feed_input
                        .update(cx, |s, cx| s.marked_text_range(w, cx).is_none())
                    {
                        c.send_feed(w, cx);
                    }
                }))
                .on_action(cx.listener(|c, _: &InsertBreak, w, cx| {
                    c.feed_input.update(cx, |s, cx| {
                        if s.marked_text_range(w, cx).is_none() {
                            s.replace("\n", w, cx);
                        }
                    })
                }))
                .child(composer),
        )
    }
}
fn hidden_mark(marked: &[(usize, i64)], first: usize, last: usize) -> Option<(usize, i64, bool)> {
    let above = marked[..marked.partition_point(|m| m.0 < first)]
        .last()
        .copied();
    let below = marked.get(marked.partition_point(|m| m.0 <= last)).copied();
    match (above, below) {
        (Some((a, id)), Some((b, _))) if first - a <= b - last => Some((a, id, true)),
        (_, Some((b, id))) => Some((b, id, false)),
        (Some((a, id)), None) => Some((a, id, true)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::hidden_mark;
    #[test]
    fn jump_skips_visible_marks_and_chooses_nearest_hidden_row() {
        let marks = [(0, 7), (1, 8), (9, 10), (18, 20)];
        assert_eq!(hidden_mark(&marks, 0, 18), None);
        assert_eq!(hidden_mark(&marks, 2, 6), Some((1, 8, true)));
        assert_eq!(hidden_mark(&marks, 2, 8), Some((1, 8, true)));
        assert_eq!(hidden_mark(&marks, 4, 8), Some((9, 10, false)));
        assert_eq!(hidden_mark(&marks, 9, 17), Some((18, 20, false)));
    }
}
