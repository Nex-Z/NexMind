use crate::{Workspace, history::Thread, room::Turn};
use rusqlite::{Result, Transaction, TransactionBehavior, params};
use std::collections::BTreeMap;

#[derive(PartialEq, Eq)]
pub struct WaitingLine {
    pub id: i64,
    pub preview: String,
}

impl Thread {
    fn queue_table(self) -> &'static str {
        match self {
            Thread::Bot(_) => "bot_queue",
            Thread::Channel(_) => "channel_queue",
        }
    }
}

impl Workspace {
    pub fn waiting_lines(&self) -> Result<BTreeMap<Thread, Vec<WaitingLine>>> {
        let mut waiting = BTreeMap::<_, Vec<_>>::new();
        for thread in [Thread::Bot(0), Thread::Channel(0)] {
            let (_, column, _) = thread.storage();
            let table = thread.queue_table();
            let mut stmt = self
                .0
                .prepare(&format!("SELECT {column},id,body FROM {table} ORDER BY id"))?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let owner = r.get(0)?;
                let thread = match thread {
                    Thread::Bot(_) => Thread::Bot(owner),
                    Thread::Channel(_) => Thread::Channel(owner),
                };
                waiting.entry(thread).or_default().push(WaitingLine {
                    id: r.get(1)?,
                    preview: crate::replies::queued_label(r.get_ref(2)?.as_str()?),
                });
            }
        }
        Ok(waiting)
    }
    pub fn enqueue_room(&mut self, room: i64, text: &str, reply: Option<i64>) -> Result<i64> {
        self.enqueue_addressed(room, text, reply, &[])
    }
    pub fn enqueue_addressed(
        &mut self,
        room: i64,
        text: &str,
        reply: Option<i64>,
        picks: &[i64],
    ) -> Result<i64> {
        self.enqueue_text(Thread::Channel(room), text, reply, picks)
    }

    pub fn enqueue_text(
        &mut self,
        thread: Thread,
        text: &str,
        reply: Option<i64>,
        picks: &[i64],
    ) -> Result<i64> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = enqueue(&tx, thread, text, reply, picks)?;
        let (drafts, owner) = thread.draft_table();
        tx.execute(
            &format!("DELETE FROM {drafts} WHERE owner=? AND body=?"),
            params![owner, text],
        )?;
        tx.commit()?;
        Ok(id)
    }
    pub fn cancel_waiting(&self, thread: Thread, id: i64) -> Result<()> {
        let (_, column, owner) = thread.storage();
        let table = thread.queue_table();
        if self.0.execute(
            &format!("DELETE FROM {table} WHERE {column}=? AND id=?"),
            params![owner, id],
        )? == 0
        {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    pub fn cancel_room_line(&self, room: i64, line: i64) -> Result<()> {
        let removed = self.0.execute(
            "DELETE FROM channel_queue WHERE id=?1 AND channel IN (SELECT id FROM room_threads WHERE room=?2)",
            params![line, room],
        )?;
        if removed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    pub fn edit_waiting(&mut self, thread: Thread, id: i64, current: &str) -> Result<String> {
        let (_, column, owner) = thread.storage();
        let table = thread.queue_table();
        let (drafts, _) = thread.draft_table();
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut text: String = tx.query_row(
            &format!("DELETE FROM {table} WHERE {column}=? AND id=? RETURNING body"),
            params![owner, id],
            |r| r.get(0),
        )?;
        if !current.trim().is_empty() {
            text.push_str("\n\n");
            text.push_str(current);
        }
        tx.execute(&format!("INSERT INTO {drafts}(owner,body) VALUES(?,?) ON CONFLICT(owner) DO UPDATE SET body=excluded.body"),params![owner,text])?;
        tx.commit()?;
        Ok(text)
    }

    pub fn dispatch_bot_queue(&self, bot: i64) -> Result<bool> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let sent = take_bot_batch(&tx, bot)?;
        tx.commit()?;
        Ok(sent)
    }

    pub fn dispatch_waiting(
        &self,
        room: i64,
    ) -> std::result::Result<Option<Vec<Turn>>, Box<dyn std::error::Error>> {
        Ok(self.dispatch_planned(room, None)?.map(|p| p.turns))
    }
    pub fn dispatch_planned(
        &self,
        room: i64,
        scope: Option<&str>,
    ) -> std::result::Result<Option<crate::decider::Plan>, Box<dyn std::error::Error>> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        if crate::room_sends::pending(&tx, room)? {
            return Ok(None);
        }
        let mut stmt=tx.prepare("SELECT id,body,reply_to,queued_at,(EXISTS(SELECT 1 FROM channel_answer_queue a WHERE a.line=q.id) OR EXISTS(SELECT 1 FROM room_sends s WHERE s.line=q.id)),f.caption FROM channel_queue q LEFT JOIN queued_file_captions f ON f.line=q.id WHERE channel=? ORDER BY id LIMIT 30")?;
        let mut rows = stmt.query([room])?;
        let mut picked = Vec::new();
        let mut previous: Option<i64> = None;
        let mut target = None;
        while let Some(r) = rows.next()? {
            if r.get::<_, bool>(4)? {
                break;
            }
            let at: i64 = r.get(3)?;
            let reply: Option<i64> = r.get(2)?;
            if let Some(last) = previous
                && (target != reply || !(0..=120_000).contains(&at.saturating_sub(last)))
            {
                break;
            }
            picked.push((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(5)?,
            ));
            previous = Some(at);
            target = reply;
        }
        drop(rows);
        drop(stmt);
        if picked.is_empty() {
            return Ok(None);
        }
        let text = picked
            .iter()
            .map(|(_, text, caption)| caption.as_deref().unwrap_or(text))
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut mentions = Vec::new();
        {
            let mut query =
                tx.prepare("SELECT bot FROM queue_mentions WHERE line=? ORDER BY bot")?;
            for (id, _, _) in &picked {
                for bot in query.query_map([id], |r| r.get::<_, i64>(0))? {
                    let bot = bot?;
                    if !mentions.contains(&bot) {
                        mentions.push(bot);
                    }
                }
            }
        }
        let turns = self.plan_round(room, &text, target, &mentions, scope)?;
        for (id, body, _) in picked {
            crate::replies::insert_text(&tx, Thread::Channel(room), &body, target)?;
            tx.execute("DELETE FROM channel_queue WHERE id=?", [id])?;
        }
        tx.commit()?;
        Ok(Some(turns))
    }
}

pub(crate) fn enqueue(
    tx: &Transaction<'_>,
    thread: Thread,
    text: &str,
    reply: Option<i64>,
    picks: &[i64],
) -> Result<i64> {
    let (messages, column, owner) = thread.storage();
    let table = thread.queue_table();
    let card = match thread {
        Thread::Bot(id) => crate::questions::typed_target(tx, id, text, reply)?,
        Thread::Channel(_) => None,
    };
    let reply = reply.or(card);
    let added=tx.execute(&format!("INSERT INTO {table}({column},body,reply_to)
            SELECT ?1,?2,?3 WHERE ?3 IS NULL OR EXISTS(SELECT 1 FROM {messages} WHERE {column}=?1 AND id=?3)"),
            params![owner,text,reply])?;
    if added != 1 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    let id = tx.last_insert_rowid();
    crate::tasks::title_from_submission(tx, thread, text)?;
    if let Some(card) = card {
        tx.execute(
            "INSERT INTO queued_question_answers VALUES(?,?)",
            params![id, card],
        )?;
    }
    if matches!(thread, Thread::Channel(_)) {
        for bot in picks {
            tx.execute(
                "INSERT OR IGNORE INTO queue_mentions(line,bot) VALUES(?,?)",
                params![id, bot],
            )?;
        }
    }

    Ok(id)
}

pub(crate) fn take_bot_batch(tx: &Transaction, bot: i64) -> Result<bool> {
    let mut stmt = tx.prepare("SELECT q.id,q.queued_at,(EXISTS(SELECT 1 FROM peer_deliveries d WHERE d.line=q.id) OR EXISTS(SELECT 1 FROM check_back_deliveries d WHERE d.line=q.id)
        ) AS independent,
        EXISTS(SELECT 1 FROM direct_sends s JOIN routine_runs r ON r.thread=s.thread AND s.send_id='routine_run_'||r.id WHERE s.line=q.id AND r.status='queued'),
        EXISTS(SELECT 1 FROM routine_runs r WHERE r.thread=q.bot AND r.status IN ('running','waiting')), EXISTS(SELECT 1 FROM desktop_draft_lines l WHERE l.line=q.id) FROM bot_queue q JOIN visible_direct_threads b ON b.id=q.bot WHERE q.bot=? ORDER BY q.id")?;
    let mut rows = stmt.query([bot])?;
    let mut first = None;
    let mut cutoff = None;
    let mut desktop_batch = None;
    let mut previous = None;
    while let Some(row) = rows.next()? {
        let at: i64 = row.get(1)?;
        let routine: bool = row.get(3)?;
        if routine && row.get::<_, bool>(4)? {
            if cutoff.is_some() {
                break;
            }
            continue;
        }
        let desktop = row.get::<_, bool>(5)?;
        if desktop_batch.is_some_and(|prior| prior != desktop) {
            break;
        }
        desktop_batch = Some(desktop);
        let separate_turn = routine || row.get::<_, bool>(2)?;
        if separate_turn && cutoff.is_some() {
            break;
        }
        if previous.is_some_and(|last| !(0..=120_000).contains(&at.saturating_sub(last))) {
            break;
        }
        let line = row.get::<_, i64>(0)?;
        first.get_or_insert(line);
        cutoff = Some(line);
        if separate_turn {
            break;
        }
        previous = Some(at);
    }
    drop(rows);
    drop(stmt);
    let (Some(first), Some(last)) = (first, cutoff) else {
        return Ok(false);
    };
    crate::questions::settle_batch(tx, bot, last)?;
    let mut query = tx.prepare(
        "SELECT id,body,reply_to FROM bot_queue WHERE bot=? AND id BETWEEN ? AND ? ORDER BY id",
    )?;
    let mut rows = query.query(params![bot, first, last])?;
    let mut count = 0;
    let mut last_message = None;
    while let Some(row) = rows.next()? {
        let line: i64 = row.get(0)?;
        crate::replies::insert_text(tx, Thread::Bot(bot), &row.get::<_, String>(1)?, row.get(2)?)?;
        let message = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO restored_messages(dm,assistant,record,metadata)
             SELECT ?1,0,0,json_object('via','call','callId',call_id)
             FROM live_delegations WHERE line=?2",
            params![message, line],
        )?;
        if desktop_batch == Some(true) {
            tx.execute("INSERT INTO desktop_draft_messages VALUES(?)", [message])?;
        }
        tx.execute("INSERT OR IGNORE INTO reaction_started SELECT id FROM reaction_answers WHERE dm_line=?",[line])?;
        tx.execute(
            "UPDATE direct_sends SET message=?,line=NULL WHERE line=?",
            params![message, line],
        )?;
        tx.execute(
            "UPDATE peer_deliveries SET message=?,line=NULL WHERE line=?",
            params![message, line],
        )?;
        tx.execute(
            "UPDATE check_back_deliveries SET message=?,line=NULL WHERE line=?",
            params![message, line],
        )?;
        last_message = Some(message);
        count += 1;
    }
    drop(rows);
    drop(query);
    if count > 1 {
        tx.execute(
            "INSERT INTO bot_batch_sizes(last_message,size) VALUES(?,?)",
            params![last_message, count],
        )?;
    }
    tx.execute(
        "DELETE FROM bot_queue WHERE bot=? AND id BETWEEN ? AND ?",
        params![bot, first, last],
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::Channel;

    #[test]
    fn desktop_draft_origin_survives_dispatch_and_never_marks_a_service_message()
    -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("origin.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let thread = Thread::Bot(bot);
        db.enqueue_text(thread, "service", None, &[])?;
        db.enqueue_desktop_draft(bot, "desktop", None, &[])?;
        db.enqueue_text(thread, "service again", None, &[])?;
        drop(db);
        let db = Workspace::open(&path)?;
        for expected in [false, true, false] {
            assert!(db.dispatch_bot_queue(bot)?);
            let last = db.latest_message(thread)?.unwrap();
            let marked: bool = db.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM desktop_draft_messages WHERE message=?)",
                [last],
                |r| r.get(0),
            )?;
            assert_eq!(marked, expected);
        }
        assert!(!db.dispatch_bot_queue(bot)?);
        Ok(())
    }
    #[test]
    fn a_stale_queue_row_cannot_edit_or_cancel_the_next_message() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.db");
        let mut desktop = Workspace::open(&path)?;
        let bot = desktop.create_bot("Writer")?;
        let thread = Thread::Bot(bot);
        let stale = desktop.enqueue_text(thread, "already dispatched", None, &[])?;
        let worker = Workspace::open(&path)?;
        assert!(worker.dispatch_bot_queue(bot)?);
        let next = desktop.enqueue_text(thread, "next message", None, &[])?;
        desktop.set_draft(thread, "unfinished")?;
        assert!(matches!(
            desktop.edit_waiting(thread, stale, "unfinished"),
            Err(rusqlite::Error::QueryReturnedNoRows)
        ));
        assert!(matches!(
            desktop.cancel_waiting(thread, stale),
            Err(rusqlite::Error::QueryReturnedNoRows)
        ));
        assert_eq!(desktop.draft(thread)?, "unfinished");
        assert_eq!(
            desktop.edit_waiting(thread, next, "unfinished")?,
            "next message\n\nunfinished"
        );
        assert!(!worker.dispatch_bot_queue(bot)?);
        drop(desktop);
        let reopened = Workspace::open(&path)?;
        assert_eq!(reopened.draft(thread)?, "next message\n\nunfinished");
        let history = reopened.history(thread, None)?;
        assert_eq!(history.messages.len(), 1);
        assert_eq!(history.messages[0].text, "already dispatched");
        Ok(())
    }

    #[test]
    fn queued_labels_survive_restart_and_edit_restores_original_text() -> crate::jobs::JobResult<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("queue.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let thread = Thread::Bot(bot);
        let plain = format!("{}\n**keep formatting**", "x".repeat(180));
        db.enqueue_text(thread, &plain, None, &[])?;
        let attachment = format!(
            "**Inspect**\n<attached-image path=\"attachments/{}.png\" />",
            "x".repeat(180)
        );
        let id = db.enqueue_text(thread, &attachment, None, &[])?;
        drop(db);
        let mut db = Workspace::open(&path)?;
        let waiting = db.waiting_lines()?;
        assert_eq!(waiting[&thread][0].preview, plain);
        assert_eq!(waiting[&thread][1].preview, "Inspect [图片]");
        assert_eq!(db.edit_waiting(thread, id, "")?, attachment);
        Ok(())
    }

    #[test]
    fn private_waiting_is_scoped_durable_and_dispatches_each_line_once()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("queue.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let other = db.create_bot("Reader")?;
        let thread = Thread::Bot(bot);
        let room = db.create_channel(&Channel {
            name: "Room".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![bot],
        })?;
        db.save_reply(other, "private quote")?;
        db.set_draft(thread, "first")?;
        assert!(db.enqueue_text(thread, "first", Some(1), &[]).is_err());
        assert_eq!(db.draft(thread)?, "first");
        let first = db.enqueue_text(thread, "first", None, &[])?;
        assert_eq!(db.draft(thread)?, "");
        let channel_id = db.enqueue_room(room, "channel", None)?;
        assert_eq!(first, channel_id);
        assert!(db.cancel_waiting(Thread::Bot(other), first).is_err());
        let editable = db.enqueue_text(thread, "edit", None, &[])?;
        assert_eq!(
            db.edit_waiting(thread, editable, "existing")?,
            "edit\n\nexisting"
        );
        let removed = db.enqueue_text(thread, "cancel", None, &[])?;
        db.cancel_waiting(thread, removed)?;
        db.save_reply(bot, "older quote")?;
        db.enqueue_text(thread, "second", Some(2), &[])?;
        let late = db.enqueue_text(thread, "later", None, &[])?;
        db.0.execute("UPDATE bot_queue SET queued_at=0 WHERE id<?", [late])?;
        db.0.execute("UPDATE bot_queue SET queued_at=120001 WHERE id=?", [late])?;
        db.archive_bot(bot)?;
        drop(db);
        let mut db = Workspace::open(&path)?;
        assert!(!db.dispatch_bot_queue(bot)?);
        db.restore_bots(&[bot])?;
        assert!(db.dispatch_bot_queue(bot)?);
        let prompt = db.prompt(bot)?;
        let batch = prompt.last().unwrap()["content"].as_str().unwrap();
        assert!(
            batch.starts_with("first\n\n")
                && batch.contains("older quote")
                && batch.ends_with("second")
        );
        assert_eq!(db.waiting_lines()?[&thread].len(), 1);
        assert_eq!(db.waiting_lines()?[&Thread::Channel(room)].len(), 1);
        assert_eq!(db.draft(thread)?, "edit\n\nexisting");
        assert!(db.dispatch_bot_queue(bot)?);
        assert!(!db.dispatch_bot_queue(bot)?);
        assert_eq!(db.recent(bot)?, ["older quote", "first", "second", "later"]);
        Ok(())
    }

    #[test]
    fn private_batch_keeps_more_than_one_transcript_page_in_model_input() -> Result<()> {
        let mut db = Workspace::open(std::path::Path::new(":memory:"))?;
        let bot = db.create_bot("Writer")?;
        let lines: Vec<_> = (0..64).map(|n| format!("word{n}")).collect();
        for line in &lines {
            db.enqueue_text(Thread::Bot(bot), line, None, &[])?;
        }
        assert!(db.dispatch_bot_queue(bot)?);
        assert_eq!(
            db.prompt(bot)?,
            vec![serde_json::json!({"role":"user","content":lines.join("\n\n")})]
        );
        assert_eq!(db.recent(bot)?, lines);
        Ok(())
    }

    #[test]
    fn selected_twins_survive_reopen_and_batched_dispatch()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("picks.sqlite");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("Twin")?;
        let b = db.create_bot("Twin")?;
        let c = db.create_bot("Twin One")?;
        let room = db.create_channel(&Channel {
            name: "Room".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![a, b, c],
        })?;
        assert!(db.addressed_round(room, "@Twin", None, &[]).is_err());
        assert!(
            db.addressed_round(room, "@everyone and @Twin", None, &[c])
                .is_err()
        );
        let picks = vec![(b, "Twin".to_owned()), (c, "Twin One".to_owned())];
        let text = "【@Twin One】 and @Twin!";
        assert_eq!(crate::room::picked_ids(text, &picks), [c, b]);
        assert!(crate::room::picked_ids("@everyone", &picks).is_empty());
        db.enqueue_addressed(room, text, None, &[c, b])?;
        db.enqueue_addressed(room, "More for @Twin", None, &[a])?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(
            db.dispatch_waiting(room)?
                .unwrap()
                .into_iter()
                .map(|t| t.bot)
                .collect::<Vec<_>>(),
            [c, a, b]
        );
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM queue_mentions", [], |r| r
                .get::<_, usize>(0))?,
            0
        );
        Ok(())
    }
    #[test]
    fn batching_obeys_the_thirty_line_limit_and_neighboring_time_gap()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let mut db = Workspace::open(std::path::Path::new(":memory:"))?;
        let room = db.create_channel(&Channel {
            name: "R".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![],
        })?;
        for n in 0..34 {
            let id = db.enqueue_room(room, &n.to_string(), None)?;
            let at = match n {
                0..=30 => 0,
                31 => 120_001,
                32 => 120_000,
                _ => 240_000,
            };
            db.0.execute(
                "UPDATE channel_queue SET queued_at=? WHERE id=?",
                params![at, id],
            )?;
        }
        for remaining in [4, 3, 2, 0] {
            assert_eq!(db.dispatch_waiting(room)?.unwrap().len(), 0);
            assert_eq!(
                db.waiting_lines()?
                    .get(&Thread::Channel(room))
                    .map_or(0, Vec::len),
                remaining
            );
        }
        assert_eq!(db.recent_channel(room)?.len(), 34);
        Ok(())
    }

    #[test]
    fn queued_words_restore_coalesce_and_never_reappear_after_dispatch()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("queue.sqlite");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("A")?;
        let channel = Channel {
            name: "Work".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![a],
        };
        let room = db.create_channel(&channel)?;
        let other = db.create_channel(&channel)?;
        db.save_room_reply(room, a, "quote")?;
        db.set_draft(Thread::Channel(room), "one")?;
        let one = db.enqueue_room(room, "one", None)?;
        let two = db.enqueue_room(room, "two", None)?;
        assert!(db.draft(Thread::Channel(room))?.is_empty());
        let edit = db.enqueue_room(room, "edit this", None)?;
        assert!(db.cancel_waiting(Thread::Channel(other), one).is_err());
        assert_eq!(
            db.edit_waiting(Thread::Channel(room), edit, "new draft")?,
            "edit this\n\nnew draft"
        );
        let cancel = db.enqueue_room(room, "cancel this", None)?;
        db.cancel_waiting(Thread::Channel(room), cancel)?;
        db.enqueue_room(room, "quoted", Some(1))?;
        assert!(db.enqueue_room(other, "wrong quote", Some(1)).is_err());
        assert_eq!(db.recent_channel(room)?, ["quote"]);
        db.0.execute("UPDATE channel_queue SET queued_at=0 WHERE id=?", [one])?;
        db.0.execute(
            "UPDATE channel_queue SET queued_at=120000 WHERE id=?",
            [two],
        )?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.draft(Thread::Channel(room))?, "edit this\n\nnew draft");
        assert_eq!(db.waiting_lines()?[&Thread::Channel(room)].len(), 3);
        assert_eq!(db.dispatch_waiting(room)?.unwrap()[0].bot, a);
        assert_eq!(db.recent_channel(room)?, ["quote", "one", "two"]);
        db.dispatch_waiting(room)?;
        assert_eq!(
            db.history(Thread::Channel(room), None)?
                .messages
                .last()
                .unwrap()
                .quote
                .as_ref()
                .unwrap()
                .id,
            1
        );
        assert!(db.dispatch_waiting(room)?.is_none());
        Ok(())
    }
}
