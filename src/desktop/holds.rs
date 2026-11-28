use super::*;

impl Chat {
    pub(super) fn member_held(&self, room: i64, bot: i64) -> bool {
        self.held.get(&room).is_some_and(|ids| ids.contains(&bot))
    }
    fn set_hold(&mut self, room: i64, bot: i64, held: bool, cx: &mut Context<Self>) {
        if let Err(e) = self.store.set_room_hold(room, bot, held) {
            self.error = e.to_string();
            cx.notify();
            return;
        }
        if let Err(e) = self.refresh_holds(cx) {
            self.error = e.to_string();
        }
        cx.notify();
    }

    pub(super) fn finish_held(&mut self, thread: Thread, cx: &mut Context<Self>) {
        let Thread::Channel(room) = thread else {
            return;
        };
        let Some(active) = self.pending.remove(&thread) else {
            return;
        };
        if let Err(e) = self.store.note_missed(room, active.speaker.bot) {
            self.error = e.to_string();
        }
        if let Err(e) = self.store.end_turn(
            active.run,
            active.anchor,
            nexmind::jobs::End::Stopped,
            &active.text,
        ) {
            self.error = e.to_string();
        }
        self.request_reply(thread, active.remaining, cx);
        self.refresh_preview(thread);
        if self.selected == Some(thread) {
            self.load_feed(true, cx);
        }
        cx.notify();
    }
    pub(super) fn refresh_holds(&mut self, cx: &mut Context<Self>) -> rusqlite::Result<()> {
        let next = self.store.room_holds()?;
        if self.held != next {
            let previous = std::mem::replace(&mut self.held, next);
            for (room, members) in previous {
                if members.iter().any(|bot| !self.member_held(room, *bot)) {
                    self.schedule_waiting(Thread::Channel(room), cx);
                }
            }
            let stop = self
                .pending
                .iter()
                .filter_map(|(thread, active)| match thread {
                    Thread::Channel(room) if self.member_held(*room, active.speaker.bot) => {
                        Some(*thread)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            for thread in stop {
                self.finish_held(thread, cx);
            }
            cx.notify();
        }
        Ok(())
    }

    pub(super) fn hold_controls(&self, room: i64, cx: &Context<Self>) -> Option<Div> {
        let active = self
            .pending
            .get(&Thread::Channel(room))
            .map(|r| r.speaker.bot);
        let paused: Vec<_> = self
            .held
            .get(&room)
            .into_iter()
            .flatten()
            .filter_map(|id| self.bots.iter().find(|(bot, _)| bot == id))
            .collect();
        let mut row = h_flex().gap_1().flex_wrap();
        let mut visible = !paused.is_empty();
        if visible {
            let names = paused
                .iter()
                .map(|(_, name)| name.as_str())
                .collect::<Vec<_>>()
                .join("、");
            row = row.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "已暂停 {names}。再次 @ 提及成员或发送 resume 即可恢复。"
                    )),
            );
        }
        for (bot, name) in paused {
            let bot = *bot;
            row = row.child(
                Button::new(("release-member", bot as usize))
                    .compact()
                    .ghost()
                    .label(format!("恢复 {name}"))
                    .on_click(
                        cx.listener(move |chat, _, _, cx| chat.set_hold(room, bot, false, cx)),
                    ),
            );
        }
        if let Some(bot) = active
            && !self.member_held(room, bot)
            && self.members.len() > 1
            && let Some((_, name)) = self.bots.iter().find(|(id, _)| *id == bot)
        {
            visible = true;
            row = row.child(
                Button::new("hold-speaker")
                    .compact()
                    .label(format!("暂停 {name}"))
                    .on_click(
                        cx.listener(move |chat, _, _, cx| chat.set_hold(room, bot, true, cx)),
                    ),
            );
        }
        visible.then_some(row)
    }
}
