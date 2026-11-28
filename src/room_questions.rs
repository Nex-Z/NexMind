use crate::{
    Workspace,
    history::Thread,
    jobs::{RunningTurn, record_start},
    room::Turn,
};
use rusqlite::{Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params};
use std::collections::HashSet;

pub(crate) fn record_reply(
    tx: &Transaction,
    thread: i64,
    speaker: Turn,
    body: &str,
) -> Result<i64> {
    let append = |text| crate::room::insert_room_reply(tx, thread, speaker, text);
    let Some(asked) = crate::questions::parse(body) else {
        return append(body);
    };
    if !asked.before.is_empty() {
        append(asked.before)?;
    }
    let message = append(asked.question)?;
    tx.execute("UPDATE room_questions SET state='replaced' WHERE copied=0 AND state='open' AND EXISTS(
        SELECT 1 FROM room_messages m JOIN channel_speakers s ON s.message=m.id WHERE m.channel=? AND s.bot=? AND m.id=room_questions.message)",params![thread,speaker.bot])?;
    tx.execute("INSERT INTO room_questions(message,request,suggestion) VALUES(?,'needs-input-'||lower(hex(randomblob(16))),?)",params![message,asked.suggestion])?;
    Ok(message)
}

pub(crate) fn enqueue(tx: &Transaction, id: i64, message: i64, text: &str) -> Result<i64> {
    let speaker:i64=tx.query_row("SELECT s.bot FROM channel_speakers s JOIN room_messages m ON m.id=s.message WHERE m.channel=? AND m.id=?",params![id,message],|r|r.get(0))?;
    if !member(tx, id, speaker)? {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            Some("question author is unavailable".into()),
        ));
    }
    tx.execute(
        "INSERT INTO channel_queue(channel,body,reply_to) VALUES(?,?,?)",
        params![id, text, message],
    )?;
    let line = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO channel_answer_queue(line,bot) VALUES(?,?)",
        params![line, speaker],
    )?;
    Ok(line)
}
fn member(db: &Connection, thread: i64, bot: i64) -> Result<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM room_threads t JOIN channel_members m ON m.channel=t.room JOIN visible_bots b ON b.id=m.bot WHERE t.id=? AND m.bot=?)",params![thread,bot],|r|r.get(0))
}
fn first(db: &Connection, id: i64) -> Result<Option<(i64, i64)>> {
    db.query_row("SELECT line,bot FROM channel_answer_queue WHERE line=(SELECT id FROM channel_queue WHERE channel=? ORDER BY id LIMIT 1)",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional()
}
pub enum AnswerClaim {
    NoAnswer,
    Busy,
    Held,
    Unavailable,
    Started(RunningTurn),
}
impl Workspace {
    pub fn pending_room_answers(&self) -> Result<HashSet<Thread>> {
        let mut q = self.0.prepare_cached(
            "SELECT c.channel FROM channel_answer_queue a CROSS JOIN channel_queue c ON c.id=a.line
            WHERE c.id=(SELECT id FROM channel_queue WHERE channel=c.channel ORDER BY id LIMIT 1)
            AND NOT EXISTS(SELECT 1 FROM thread_holds h WHERE h.channel=c.channel AND h.bot=a.bot)",
        )?;
        q.query_map([], |r| Ok(Thread::Channel(r.get(0)?)))?
            .collect()
    }
    pub fn claim_room_answer(&mut self, id: i64) -> crate::jobs::JobResult<AnswerClaim> {
        self.take_room_answer(id, false)
    }
    pub(crate) fn take_room_answer(
        &mut self,
        id: i64,
        service_only: bool,
    ) -> crate::jobs::JobResult<AnswerClaim> {
        if first(&self.0, id)?.is_none() {
            return Ok(AnswerClaim::NoAnswer);
        }
        let thread = Thread::Channel(id);
        let Some(lock) = self.run_lock(thread)? else {
            return Ok(AnswerClaim::Busy);
        };
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if crate::room_sends::pending(&tx, id)? {
            return Ok(AnswerClaim::Busy);
        }
        let Some((line, bot)) = first(&tx, id)? else {
            return Ok(AnswerClaim::NoAnswer);
        };
        if service_only
            && !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM service_room_answers WHERE line=?)",
                [line],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Ok(AnswerClaim::NoAnswer);
        }
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM thread_holds WHERE channel=? AND bot=?)",
            params![id, bot],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(AnswerClaim::Held);
        }
        let (body, quote): (String, Option<i64>) = tx.query_row(
            "SELECT body,reply_to FROM channel_queue WHERE id=?",
            [line],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        crate::replies::insert_text(&tx, thread, &body, quote)?;
        tx.execute("INSERT OR IGNORE INTO reaction_started SELECT id FROM reaction_answers WHERE room_line=?",[line])?;
        tx.execute("DELETE FROM channel_queue WHERE id=?", [line])?;
        let run = record_start(&tx, thread, Turn::single(bot), lock)?;
        if !member(&tx, id, bot)? {
            tx.execute("UPDATE job_runs SET finished=max(started,CAST(unixepoch('subsec')*1000 AS INTEGER)),status='failed',outcome='responder_unavailable' WHERE id=?",[run.id])?;
            tx.commit()?;
            return Ok(AnswerClaim::Unavailable);
        }
        tx.commit()?;
        Ok(AnswerClaim::Started(run))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{channel::Channel, forks::Anchor, jobs::End, pages::Cursor};
    #[test]
    fn room_answers_follow_the_asker_across_holds_forks_and_competing_windows()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("room-question.db");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("First")?;
        let b = db.create_bot("Writer")?;
        let room = db.create_channel(&Channel {
            name: "Design".into(),
            members: vec![a, b],
            folder: String::new(),
            instructions: String::new(),
        })?;
        let id = db.create_room_thread(room, "choice", false)?;
        let t = Thread::Channel(id);
        db.send_channel(id, "Plan review")?;
        for (bot, text) in [
            (a, "NEEDS INPUT: Which month?"),
            (b, "Draft ready.\nNEEDS INPUT: Which day?\nDefault: Monday"),
        ] {
            let run = db.start_turn(t, Turn::single(bot))?;
            db.end_turn(run, None, End::Completed, text)?;
        }
        let copy = db.fork_room_thread(room, id, Anchor::Latest)?;
        let req = db
            .history(t, None)?
            .messages
            .last()
            .unwrap()
            .question
            .as_ref()
            .unwrap()
            .request
            .clone();
        assert!(
            db.answer_question(Thread::Channel(copy), &req, "Tuesday")
                .is_err()
        );
        let summary = db.job_view(t, "all", 0, true)?.unwrap();
        assert_eq!(summary["needsInput"].as_array().unwrap().len(), 2);
        assert!(
            db.room_threads()?
                .iter()
                .find(|t| t.id == id)
                .unwrap()
                .needs_answer
        );
        db.patch_room_thread(
            room,
            id,
            crate::room_threads::RoomThreadPatch {
                closed: Some(true),
                ..Default::default()
            },
        )?;
        db.set_room_hold(id, b, true)?;
        assert_eq!(db.answer_question(t, &req, "Thursday")?["queued"], true);
        assert!(db.dispatch_planned(id, None).unwrap().is_none());
        assert!(!db.pending_room_answers()?.contains(&t));
        assert!(matches!(db.claim_room_answer(id)?, AnswerClaim::Held));
        db.set_room_hold(id, b, false)?;
        assert!(db.pending_room_answers()?.contains(&t));
        assert!(db.pending_api_threads()?.is_empty());
        let mut second = Workspace::open(&path)?;
        let AnswerClaim::Started(run) = second.claim_room_answer(id)? else {
            panic!("answer missing")
        };
        assert_eq!(run.speaker().bot, b);
        assert_eq!(
            db.room_threads()?
                .iter()
                .find(|t| t.id == id)
                .unwrap()
                .closed,
            None
        );
        assert!(matches!(db.claim_room_answer(id)?, AnswerClaim::NoAnswer));
        second.end_turn(run, None, End::Completed, "Booked for Thursday")?;
        let page = db.wire_page(t, Cursor::Tail, 10)?.unwrap();
        let rows = page["messages"].as_array().unwrap();
        assert_eq!(rows[4]["replyToId"], rows[3]["id"]);
        assert_eq!(rows[5]["from"]["botId"], b.to_string());
        assert_eq!(
            db.job_view(t, "all", 0, true)?.unwrap()["needsInput"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(db.waiting_lines()?.is_empty());
        let first_request = db
            .history(t, None)?
            .messages
            .into_iter()
            .filter_map(|m| m.question)
            .find(|q| q.state == "open")
            .unwrap()
            .request;
        db.set_room_hold(id, a, true)?;
        db.answer_via_service(t, &first_request, "May")?;
        assert_eq!(db.pending_api_threads()?, [t]);
        assert!(matches!(
            second.claim_service_queue(t)?,
            crate::jobs::QueueClaim::Busy
        ));
        db.set_room_hold(id, a, false)?;
        let crate::jobs::QueueClaim::Started(run) = second.claim_service_queue(t)? else {
            panic!("service answer missing")
        };
        assert_eq!(run.speaker().bot, a);
        second.end_turn(run, None, End::Completed, "May it is")?;
        assert!(db.pending_api_threads()?.is_empty());
        assert!(db.waiting_lines()?.is_empty());
        Ok(())
    }
}
