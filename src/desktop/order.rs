use super::*;
use notify::{EventKind, RecursiveMode, Watcher};

#[derive(Clone)]
pub(super) struct DraggedBot {
    pub id: i64,
    pub name: String,
    pub pinned: bool,
}
impl Render for DraggedBot {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .text_color(cx.theme().foreground)
            .child(self.name.clone())
    }
}

impl Chat {
    pub(super) fn move_bot(&mut self, from: i64, to: i64, cx: &mut Context<Self>) {
        let pinned = self.flags.get(&from).copied().unwrap_or_default().pinned;
        let query = self.sidebar_search.read(cx).value().trim().to_lowercase();
        let mut group = self
            .bots
            .iter()
            .filter(|(id, name)| {
                self.flags.get(id).copied().unwrap_or_default().pinned == pinned
                    && name.to_lowercase().contains(&query)
            })
            .map(|b| b.0)
            .collect::<Vec<_>>();
        let (Some(a), Some(b)) = (
            group.iter().position(|id| *id == from),
            group.iter().position(|id| *id == to),
        ) else {
            return;
        };
        if a == b {
            return;
        }
        group.remove(a);
        group.insert(b, from);
        match self.store.reorder_bots(&group) {
            Ok(_) => match self.store.bots() {
                Ok(bots) => self.bots = bots,
                Err(e) => self.error = e.to_string(),
            },
            Err(e) => self.error = e.to_string(),
        }
        cx.notify();
    }

    pub(super) fn sync_catalog(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> rusqlite::Result<()> {
        if let Some(panel::Detail::Memory(page)) = &self.panel {
            page.update(cx, |p, cx| p.sync_status(w, cx))?;
        }
        if let Some(page) = &self.routine_page {
            page.update(cx, |p, cx| p.refresh(cx))?;
        }
        self.refresh_settings_approval(cx)?;
        self.refresh_approvals(cx)?;
        self.refresh_holds(cx)?;
        let bots = self.store.bots()?;
        let mascots = self.store.mascots()?;
        if self.mascots != mascots {
            self.mascots = mascots;
            cx.notify();
        }
        if let Some(map) = &mut self.map_page {
            let teams = self.store.team_map(self.provider.scope())?;
            if teams != map.teams || bots != self.bots {
                map.form.replace_roster(&teams, &bots, w, cx);
                map.handles.retain(|id, _| teams.contains_key(id));
                for id in teams.keys() {
                    map.handles
                        .entry(*id)
                        .or_insert_with(|| cx.focus_handle().tab_stop(true));
                }
                map.teams = teams;
                cx.notify();
            }
        }
        let teams = self.store.team_sections()?;
        let tasks = self.store.direct_tasks()?;
        let folders = self.store.projects()?;
        let stalls = self.store.room_stalls()?;
        let default_limit = self.store.default_room_limit()?;
        let rooms = self.store.room_threads()?;
        let channels = self.store.channels()?;
        if let Some(feed) = &mut self.feed
            && channels.iter().any(|c| c.0 == feed.room)
        {
            let members = self.store.channel(feed.room)?.members;
            if members != feed.members {
                feed.members = members;
                cx.notify();
            }
        }
        let flags = self.store.sidebar_flags()?;
        let archived = self.store.archived_bots()?;
        let lost = self.selected.and_then(|thread| match thread {
            Thread::Bot(id) if !tasks.iter().any(|t| t.id == id) => {
                Some(Thread::Bot(self.task_owner(id)))
            }
            Thread::Channel(id) if !rooms.iter().any(|t| t.id == id) => self
                .room_tasks
                .iter()
                .find(|t| t.id == id)
                .map(|t| Thread::Channel(t.room)),
            _ => None,
        });
        let pinned = self
            .selected
            .map(|t| self.store.pinned_message(t))
            .transpose()?
            .flatten();
        let inbox_changed = self.refresh_inbox()?;
        let mut external = self.store.live_runs()?;
        let mut stopping = Vec::new();
        for (thread, reply) in &self.pending {
            external.remove(thread);
            if self.store.stop_requested(reply.run.id())? {
                stopping.push(*thread);
            }
        }
        let runs_changed = self.external_runs != external;
        self.external_runs = external;
        let live_changed = self.store.refresh_live_text(
            self.selected
                .and_then(|t| self.external_runs.get(&t).copied()),
            &mut self.external_text,
        )?;
        for t in stopping {
            if let Some(reply) = self.pending.get(&t)
                && self.store.held_interrupt(reply.run.id())?
            {
                self.finish_held(t, cx);
            } else {
                self.stop_generation(t, cx);
            }
        }
        let waiting = self.store.waiting_lines()?;
        let queue_changed = waiting != self.waiting;
        self.waiting = waiting;
        self.wait_retry.retain(|t, _| self.waiting.contains_key(t));
        for (task, bot) in self.store.queued_room_goals()? {
            let thread = Thread::Channel(task);
            if self.is_busy(thread) || !self.thread_engine_ready(Thread::Bot(bot)) {
                continue;
            }
            match self
                .store
                .claim_room_work(task, Some(self.provider.scope()))
            {
                Ok(nexmind::room_sends::RoomWork::Claim(nexmind::jobs::QueueClaim::Started(
                    run,
                ))) => {
                    self.show_dispatch(thread);
                    self.launch_reply(thread, run.speaker(), Default::default(), Some(run), cx);
                }
                Err(e) => self.error = e.to_string(),
                _ => {}
            }
        }
        let answers = self.store.pending_room_answers()?;
        for thread in self.waiting.keys().copied() {
            if (matches!(thread, Thread::Bot(_)) || answers.contains(&thread))
                && !self.is_busy(thread)
            {
                self.schedule_waiting(thread, cx);
            }
        }
        let mut history_changed = self
            .selected
            .map(|thread| self.store.refresh_questions(thread, &mut self.history))
            .transpose()?
            .unwrap_or(false);
        if let Some(t) = self.selected {
            history_changed |= self.store.refresh_cancelled(t, &mut self.history)?;
            history_changed |= self.store.refresh_routine_cards(&mut self.history)?;
            history_changed |= self.store.refresh_reactions(t, &mut self.history)?;
        }
        if lost.is_none()
            && let Some(t) = self.selected
            && self.located.is_none()
            && !self.is_busy(t)
            && self.store.latest_message(t)? != self.history.messages.last().map(|m| m.id)
        {
            if self.history_at_tail() || self.history.messages.is_empty() {
                let page = self.store.history(t, None)?;
                self.reset_history_tail(page.messages.len() + usize::from(page.earlier.is_some()));
                self.history = page;
            } else {
                self.located = self.history.messages.last().map(|m| m.id);
            }
            self.refresh_preview(t);
            history_changed = true;
        }
        if let (Some(panel::Detail::Bot(shown)), Some(Thread::Bot(thread))) =
            (&self.panel, self.selected)
            && self.profile.is_none()
            && lost.is_none()
        {
            let updated = self.store.bot_profile(self.task_owner(thread))?;
            if updated != *shown {
                self.panel = Some(panel::Detail::Bot(updated));
                cx.notify();
            }
        }
        let feed_changed = self.room_tasks != rooms;
        let changed = self.teams != teams
            || self.stalls != stalls
            || self.default_room_limit != default_limit
            || self.channels != channels
            || self.room_tasks != rooms
            || self.bots != bots
            || self.tasks != tasks
            || self.tree.folders != folders
            || self.pinned != pinned
            || self.flags != flags
            || self.archived != archived;
        if !changed {
            if history_changed || queue_changed || runs_changed || live_changed || inbox_changed {
                cx.notify();
            }
            return Ok(());
        }
        self.stalls = stalls;
        self.default_room_limit = default_limit;
        self.tasks = tasks;
        self.channels = channels;
        self.room_tasks = rooms;
        self.bots = bots;
        self.teams = teams;
        self.tree.folders = folders;
        self.flags = flags;
        self.archived = archived;
        self.pinned = pinned;
        if feed_changed {
            self.load_feed(true, cx);
        }
        let direct: std::collections::HashSet<_> = self.tasks.iter().map(|t| t.id).collect();
        let valid_rooms: std::collections::HashSet<_> =
            self.room_tasks.iter().map(|t| t.id).collect();
        let valid = |t: &Thread| match t {
            Thread::Bot(n) => direct.contains(n),
            Thread::Channel(n) => valid_rooms.contains(n),
        };
        self.previews.retain(|t, _| valid(t));
        self.quotes.retain(|t, _| valid(t));
        self.failures.retain(|t, _| valid(t));
        if let Some(owner) = lost {
            if let Some(Thread::Bot(old)) = self.selected
                && self.store.direct_owner(old).is_ok()
            {
                self.flush_draft(cx)?;
            }
            self.draft_timer = None;
            self.selected = None;
            self.observed_approvals.clear();
            self.approval_refresh = None;
            let fallback = match owner {
                Thread::Bot(bot) => self
                    .tasks
                    .iter()
                    .find(|t| t.bot == bot && t.selected)
                    .map(|t| Thread::Bot(t.id)),
                Thread::Channel(room) => self
                    .room_tasks
                    .iter()
                    .find(|t| t.room == room && t.selected)
                    .map(|t| Thread::Channel(t.id)),
            }
            .or_else(|| self.bots.first().map(|b| self.sidebar_thread(b.0)))
            .or_else(|| {
                self.room_tasks
                    .iter()
                    .find(|t| t.selected)
                    .map(|t| Thread::Channel(t.id))
            });
            if let Some(t) = fallback {
                self.select(t, w, cx);
                if matches!(owner, Thread::Channel(_))
                    && let Some(f) = &mut self.feed
                {
                    f.open = None;
                    self.rebuild_feed(cx);
                }
            }
        }
        self.search_messages(cx);
        cx.notify();
        Ok(())
    }
    pub(super) fn watch_roster(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let db = self.store.search_path().ok_or("找不到工作区路径")?;
        let mut wal = db.as_os_str().to_owned();
        wal.push("-wal");
        let folder = db.parent().ok_or("找不到工作区目录")?.to_owned();
        let (send, mut receive) = tokio::sync::mpsc::channel::<()>(1);
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if event.is_ok_and(|e| {
                    !matches!(e.kind, EventKind::Access(_))
                        && e.paths.iter().any(|p| p == &db || p.as_os_str() == wal)
                }) {
                    let _ = send.try_send(());
                }
            })?;
        watcher.watch(&folder, RecursiveMode::NonRecursive)?;
        let mut version = self.store.data_version()?;
        // Re-read after installing the watch to cover changes made during startup.
        self.sync_catalog(w, cx)?;
        self.roster_watch = Some(cx.spawn_in(w, async move |view, cx| {
            let _watcher = watcher;
            while receive.recv().await.is_some() {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
                while receive.try_recv().is_ok() {}
                let result = view.update_in(cx, |chat, w, cx| -> rusqlite::Result<()> {
                    let current = chat.store.data_version()?;
                    if current != version || chat.roster_error.is_some() {
                        chat.advanced_sidebar = chat.store.advanced_mode()?;
                        chat.sync_catalog(w, cx)?;
                        version = current;
                        if chat.roster_error.take().is_some() {
                            cx.notify();
                        }
                    }
                    Ok(())
                });
                match result {
                    Ok(Ok(())) => {}
                    Err(_) => break,
                    Ok(Err(e)) => {
                        let _ = view.update(cx, |chat, cx| {
                            chat.roster_error = Some(e.to_string());
                            cx.notify();
                        });
                    }
                }
            }
        }));
        Ok(())
    }
}
