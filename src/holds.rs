use crate::Workspace;
use rusqlite::{Result, Transaction, params};
use std::collections::BTreeMap;

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS room_holds(
        channel INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
        bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE, PRIMARY KEY(channel,bot));
        CREATE TABLE IF NOT EXISTS room_missed(
        channel INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
        bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
        message INTEGER NOT NULL REFERENCES channel_messages(id) ON DELETE CASCADE,
        PRIMARY KEY(channel,bot,message));",
    )
}

impl Workspace {
    pub fn room_holds(&self) -> Result<BTreeMap<i64, Vec<i64>>> {
        let mut stmt = self
            .0
            .prepare("SELECT channel,bot FROM thread_holds ORDER BY channel,bot")?;
        let mut rooms = BTreeMap::<i64, Vec<i64>>::new();
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            rooms.entry(r.get(0)?).or_default().push(r.get(1)?);
        }
        Ok(rooms)
    }
    pub fn set_room_hold(&mut self, room: i64, bot: i64, held: bool) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let owner = tx.query_row("SELECT room FROM room_threads WHERE id=?", [room], |r| {
            r.get::<_, i64>(0)
        })?;
        tx.query_row(
            "SELECT 1 FROM channel_members WHERE channel=? AND bot=?",
            params![owner, bot],
            |_| Ok(()),
        )?;
        change_hold(&tx, owner, bot, held)?;
        tx.commit()
    }
    pub fn note_missed(&mut self, room: i64, bot: i64) -> Result<()> {
        let tx = self.0.transaction()?;
        remember_missed(&tx, room, bot)?;
        tx.commit()
    }
    pub(crate) fn missed_context(&self, room: i64, bot: i64) -> Result<Vec<String>> {
        self.0.prepare_cached("SELECT coalesce(s.name,'User'),substr(m.body,1,1000) FROM room_missed h
            JOIN room_messages m ON m.id=h.message AND m.channel=h.channel
            LEFT JOIN channel_speakers s ON s.message=m.id WHERE h.channel=? AND h.bot=? ORDER BY m.id")?
            .query_map(params![room,bot],|r|Ok(format!("{}: {}",r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?.collect()
    }
}

pub(crate) fn remember_missed(tx: &Transaction, room: i64, bot: i64) -> Result<()> {
    use rusqlite::OptionalExtension;
    let last=tx.query_row("SELECT id,body FROM room_messages WHERE channel=?1 AND EXISTS(SELECT 1 FROM thread_holds WHERE channel=?1 AND bot=?2) ORDER BY id DESC LIMIT 1",params![room,bot],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?;
    if let Some((id, text)) = last
        && !matches!(
            crate::hold_words::classify(&text),
            crate::hold_words::Directive::Hold { .. }
        )
    {
        tx.execute(
            "INSERT OR IGNORE INTO room_missed(channel,bot,message) VALUES(?,?,?)",
            params![room, bot, id],
        )?;
    }
    tx.execute("DELETE FROM room_missed WHERE channel=?1 AND bot=?2 AND message IN
            (SELECT message FROM room_missed WHERE channel=?1 AND bot=?2 ORDER BY message DESC LIMIT -1 OFFSET 20)",params![room,bot])?;
    Ok(())
}

pub(crate) fn change_hold(tx: &Transaction, room: i64, bot: i64, held: bool) -> Result<()> {
    if held {
        tx.execute(
            "INSERT OR IGNORE INTO group_member_holds(room,bot) VALUES(?,?)",
            params![room, bot],
        )?;
        tx.execute("INSERT OR IGNORE INTO held_interrupts(run)
            SELECT j.id FROM job_runs j JOIN room_threads t ON j.thread=CASE WHEN t.id<0 THEN 'roomtask-'||(-t.id) ELSE 'channel-'||t.id END
            WHERE j.finished IS NULL AND j.bot=?2 AND t.room=?1",params![room,bot])?;
        tx.execute("INSERT OR IGNORE INTO run_stops(run) SELECT h.run FROM held_interrupts h JOIN job_runs j ON j.id=h.run WHERE j.finished IS NULL AND j.bot=?",[bot])?;
    } else {
        tx.execute(
            "DELETE FROM group_member_holds WHERE room=? AND bot=?",
            params![room, bot],
        )?;
    }
    Ok(())
}

impl Workspace {
    pub fn held_interrupt(&self, run: i64) -> Result<bool> {
        self.0
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM held_interrupts WHERE run=?)")?
            .query_row([run], |r| r.get(0))
    }
    pub(crate) fn group_hold_info(
        &self,
        room: i64,
    ) -> Result<serde_json::Map<String, serde_json::Value>> {
        let mut query = self
            .0
            .prepare_cached("SELECT bot,at FROM group_member_holds WHERE room=? ORDER BY bot")?;
        query
            .query_map([room], |r| {
                Ok((
                    r.get::<_, i64>(0)?.to_string(),
                    serde_json::json!({"at":r.get::<_,i64>(1)?}),
                ))
            })?
            .collect()
    }
}

pub(crate) fn prune_members(tx: &Transaction<'_>, room: i64) -> Result<()> {
    tx.execute("DELETE FROM group_member_holds WHERE room=?1 AND bot NOT IN (SELECT bot FROM channel_members WHERE channel=?1)",[room])?;
    tx.execute("DELETE FROM room_missed WHERE channel IN (SELECT id FROM room_threads WHERE room=?1) AND bot NOT IN (SELECT bot FROM channel_members WHERE channel=?1)",[room])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::Channel;
    #[test]
    fn member_hold_is_durable_local_and_replays_twenty_recent_lines() -> Result<()> {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("room.db");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("Writer")?;
        let b = db.create_bot("Review")?;
        let c = Channel {
            name: "Work".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![a, b],
        };
        let room = db.create_channel(&c)?;
        let other = db.create_channel(&c)?;
        assert!(db.set_room_hold(room, 99, true).is_err());
        db.set_room_hold(room, b, true)?;
        for i in 0..23 {
            db.send_channel(room, &format!("missed {i}"))?;
            db.note_missed(room, b)?;
            db.note_missed(room, b)?;
        }
        db.update_context(room, "updated", "", &[a, b])?;
        drop(db);
        let mut db = Workspace::open(&path)?;
        assert_eq!(db.room_holds()?, BTreeMap::from([(room, vec![b])]));
        assert!(db.missed_context(other, b)?.is_empty());
        db.set_room_hold(room, b, false)?;
        let missed = db.missed_context(room, b)?;
        assert_eq!(missed.len(), 20);
        assert_eq!(missed[0], "User: missed 3");
        assert!(
            db.room_turn_prompt(room, crate::room::Turn::single(b))?
                .iter()
                .any(|m| m["content"]
                    .as_str()
                    .is_some_and(|s| s.contains("While you were paused")))
        );
        db.save_room_reply(room, b, "read")?;
        assert!(db.missed_context(room, b)?.is_empty());
        db.set_room_hold(room, b, true)?;
        db.note_missed(room, b)?;
        db.update_context(room, "", "", &[a])?;
        assert!(db.room_holds()?.is_empty());
        assert!(db.missed_context(room, b)?.is_empty());
        Ok(())
    }
}

#[cfg(test)]
mod group_tests {
    use super::*;
    use crate::{channel::Channel, history::Thread, jobs::End, room::Turn};
    #[test]
    fn legacy_thread_hold_migrates_to_room_and_only_interrupts_held_speaker()
    -> crate::team_backup::BackupResult<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("holds.db");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("Mira")?;
        let b = db.create_bot("Jules")?;
        let room = Channel {
            name: "Work".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![a, b],
        };
        let x = db.create_channel(&room)?;
        let y = db.create_channel(&room)?;
        let side = db.create_room_thread(x, "Work task", true)?;
        db.0.execute("INSERT INTO room_holds VALUES(?,?)", params![side, b])?;
        drop(db);
        let mut db = Workspace::open(&path)?;
        assert_eq!(
            db.room_holds()?,
            BTreeMap::from([(x, vec![b]), (side, vec![b])])
        );
        let at = db.room_settings(x)?["holds"][b.to_string()]["at"]
            .as_i64()
            .unwrap();
        db.set_room_hold(side, b, true)?;
        assert_eq!(db.room_settings(x)?["holds"][b.to_string()]["at"], at);
        db.set_room_hold(x, b, false)?;
        let t = Thread::Channel(side);
        let main = Thread::Channel(x);
        let other = Thread::Channel(y);
        let ra = db.start_turn(t, Turn::single(a))?;
        let rb = db.start_turn(main, Turn::single(b))?;
        let elsewhere = db.start_turn(other, Turn::single(b))?;
        db.set_room_hold(side, b, true)?;
        assert!(db.stop_requested(rb.id())? && db.held_interrupt(rb.id())?);
        assert!(!db.stop_requested(ra.id())? && !db.stop_requested(elsewhere.id())?);
        db.send_channel(side, "Subtask context")?;
        db.note_missed(side, b)?;
        assert!(db.missed_context(x, b)?.is_empty());
        assert_eq!(db.missed_context(side, b)?, vec!["User: Subtask context"]);
        db.end_turn(rb, None, End::Stopped, "")?;
        db.end_turn(ra, None, End::Completed, "ok")?;
        db.end_turn(elsewhere, None, End::Completed, "ok")?;
        db.set_room_hold(x, b, false)?;
        assert!(db.room_holds()?.is_empty());
        assert!(db.room_settings(x)?.get("holds").is_none());
        Ok(())
    }
}

impl Workspace {
    pub fn accept_room_draft(
        &self,
        thread: i64,
        text: &str,
        reply: Option<i64>,
        picks: &[i64],
        queue: bool,
        scope: Option<&str>,
    ) -> crate::jobs::JobResult<Option<crate::decider::Plan>> {
        self.accept_room_files(thread, text, reply, picks, queue, scope, &[])
    }
    pub fn accept_room_files(
        &self,
        thread: i64,
        text: &str,
        reply: Option<i64>,
        picks: &[i64],
        queue: bool,
        scope: Option<&str>,
        files: &[crate::attachment_drafts::DraftFile],
    ) -> crate::jobs::JobResult<Option<crate::decider::Plan>> {
        use crate::history::Thread;
        let tx = Transaction::new_unchecked(&self.0, rusqlite::TransactionBehavior::Immediate)?;
        let owner = self.room_owner(thread)?;
        apply_message_holds(&tx, owner, text, picks)?;
        let id = Thread::Channel(thread);
        let body = if files.is_empty() {
            std::borrow::Cow::Borrowed(text)
        } else {
            std::borrow::Cow::Owned(crate::attachment_drafts::compose_files(
                &tx, id, text, files,
            )?)
        };
        let plan = if queue || crate::room_sends::pending(&tx, thread)? {
            if text.contains('@') {
                self.routing_targets(thread, text, reply, picks)?;
            }
            let line = crate::queue::enqueue(&tx, id, &body, reply, picks)?;
            if !files.is_empty() {
                tx.execute(
                    "INSERT INTO queued_file_captions(line,caption) VALUES(?,?)",
                    params![line, text],
                )?;
            }
            None
        } else {
            let plan = self.plan_round(thread, text, reply, picks, scope)?;
            crate::replies::insert_text(&tx, id, &body, reply)?;
            crate::tasks::title_from_submission(&tx, id, text)?;
            Some(plan)
        };
        tx.execute(
            "DELETE FROM channel_drafts WHERE owner=? AND body=?",
            params![thread, text],
        )?;
        tx.commit()?;
        Ok(plan)
    }
}

pub(crate) fn apply_message_holds(
    tx: &Transaction,
    owner: i64,
    text: &str,
    picks: &[i64],
) -> crate::jobs::JobResult<()> {
    use crate::hold_words::{self, Directive};
    let directive = hold_words::classify(text);
    if directive != Directive::Unchanged
        && (text.contains('@') || directive == Directive::Release { all: true })
    {
        let mut stmt=tx.prepare_cached("SELECT b.id,b.name FROM channel_members m JOIN visible_bots b ON b.id=m.bot WHERE m.channel=? ORDER BY m.rowid")?;
        let members = stmt
            .query_map([owner], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>>>()?;
        let (_, mut addressed) = crate::room::resolve_tags(text, &members, picks)?;
        let held = matches!(directive, Directive::Hold { .. });
        if matches!(
            directive,
            Directive::Hold { all: true } | Directive::Release { all: true }
        ) {
            addressed = if held {
                members.iter().map(|m| m.0).collect()
            } else {
                tx.prepare_cached("SELECT bot FROM group_member_holds WHERE room=?")?
                    .query_map([owner], |r| r.get(0))?
                    .collect::<Result<Vec<i64>>>()?
            };
        }
        for bot in addressed {
            change_hold(tx, owner, bot, held)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod directive_tests {
    use super::*;
    use crate::{channel::Channel, history::Thread};
    #[test]
    fn accept_updates_every_thread_before_queue_and_rolls_back_with_submission()
    -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("rooms.db"))?;
        let a = db.create_bot("Scout")?;
        let b = db.create_bot("Scout")?;
        let c = db.create_bot("Writer")?;
        let room = db.create_channel(&Channel {
            name: "Review".into(),
            members: vec![a, b, c],
            instructions: String::new(),
            folder: String::new(),
        })?;
        let side = db.create_room_thread(room, "Side", true)?;
        let holds = || {
            db.room_holds()
                .unwrap()
                .get(&room)
                .cloned()
                .unwrap_or_default()
        };
        assert!(
            db.accept_room_draft(side, "@Scout please stop", None, &[], true, None)
                .is_err()
        );
        assert!(
            db.accept_room_draft(side, "@Scout please stop", Some(999), &[b], true, None)
                .is_err()
        );
        assert!(holds().is_empty() && db.waiting_lines()?.is_empty());
        db.accept_room_draft(side, "@Scout stop", None, &[b], true, None)?;
        assert_eq!(holds(), vec![b]);
        db.accept_room_draft(
            room,
            "@Scout go, das ist halt ein Test",
            None,
            &[b],
            false,
            None,
        )?;
        assert_eq!(holds(), vec![b]);
        db.accept_room_draft(room, "@Scout pause the render", None, &[b], false, None)?;
        assert!(holds().is_empty());
        db.start_feed_discussion(room, "@all stop", None)?;
        assert_eq!(holds(), vec![a, b, c]);
        let tx = db.accept_room_draft(side, "retome, por favor", None, &[], false, None)?;
        assert!(tx.is_some() && holds().is_empty());
        db.accept_room_draft(side, "@Writer please pause", None, &[], false, None)?;
        db.note_missed(side, c)?;
        assert!(db.missed_context(side, c)?.is_empty());
        db.accept_room_draft(side, "hello everyone", None, &[], false, None)?;
        db.note_missed(side, c)?;
        assert_eq!(db.missed_context(side, c)?, vec!["User: hello everyone"]);
        assert!(db.waiting_lines()?.contains_key(&Thread::Channel(side)));
        Ok(())
    }
}
