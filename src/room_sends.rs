use crate::{
    Workspace,
    decider::Plan,
    history::Thread,
    jobs::{JobResult, QueueClaim, record_start},
};
use rusqlite::{Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::fs::File;

pub(crate) fn save_plan(
    tx: &Transaction,
    thread: i64,
    plan: &Plan,
    scope: Option<&str>,
) -> Result<()> {
    if plan.turns.is_empty() && plan.decision.is_none() {
        tx.execute("DELETE FROM room_service_plans WHERE thread=?", [thread])?;
    } else {
        let raw = serde_json::to_string(plan).map_err(|_| rusqlite::Error::InvalidQuery)?;
        tx.execute("INSERT INTO room_service_plans(thread,plan,scope) VALUES(?,?,?) ON CONFLICT(thread) DO UPDATE SET plan=excluded.plan,scope=excluded.scope",
            params![thread,raw,scope])?;
    }
    Ok(())
}

pub(crate) fn pending(db: &Connection, thread: i64) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM room_service_plans WHERE thread=?)",
        [thread],
        |r| r.get(0),
    )
}

pub enum RoomWork {
    Claim(QueueClaim),
    Choose(RoomDecision),
}

pub struct RoomDecision {
    thread: i64,
    _lock: File,
    request: crate::decider::Request,
    fallback: Vec<crate::room::Turn>,
    scope: String,
}

impl Workspace {
    pub fn accept_room_text(
        &self,
        room: i64,
        thread: Option<i64>,
        body: &str,
        send_id: Option<&str>,
        reply: Option<i64>,
        picks: &[i64],
        scope: Option<&str>,
    ) -> Result<std::result::Result<Value, String>> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let id: i64 = tx.query_row("SELECT coalesce(?2,s.thread,c.id) FROM channels c LEFT JOIN room_thread_selection s ON s.room=c.id WHERE c.id=?1",
            params![room,thread],|r|r.get(0))?;
        if self.room_owner(id).optional()? != Some(room) {
            return Ok(Err(
                "the channel switched tasks before it could receive the message".into(),
            ));
        }
        let t = Thread::Channel(id);
        let receipt = |message| -> Result<Value> {
            let (mut page, at) = self.around_sized(t, message, 1, false)?;
            Ok(
                json!({"ok":true,"threadId":t.wire_id(),"message":crate::pages::message(&tx,t,page.messages.remove(at))?}),
            )
        };
        let queued = |line: i64| json!({"ok":true,"queued":true,"queueId":line.to_string(),"threadId":t.wire_id()});
        let previous = tx
            .query_row(
                "SELECT s.line,s.message,s.requested_reply,coalesce(q.body,m.body)
             FROM room_sends s LEFT JOIN channel_queue q ON q.id=s.line
             LEFT JOIN channel_messages m ON m.id=s.message WHERE s.thread=? AND s.send_id=?",
                params![id, send_id],
                |row| {
                    Ok((
                        row.get::<_, Option<i64>>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                },
            )
            .optional()?;
        if let Some((line, message, requested_reply, text)) = previous {
            if line.is_none() && message.is_none() {
                return Ok(Err("this queued sendId was cancelled".into()));
            }
            if requested_reply != reply || text.as_deref() != Some(body) {
                return Ok(Err("sendId already belongs to another message".into()));
            }
            let response = match line {
                Some(line) => queued(line),
                None => receipt(message.ok_or(rusqlite::Error::InvalidQuery)?)?,
            };
            return Ok(Ok(response));
        }
        let quote = reply
            .map(|wire| crate::forks::local_number(&tx, t, wire))
            .transpose()?;
        if let Err(message) = self.routing_targets(id, body, quote, picks) {
            return Ok(Err(message));
        }
        // Store only participating IDs; stale mention chips cannot address another room.
        let mut members = Vec::new();
        for bot in picks {
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM channel_members WHERE channel=? AND bot=?)",
                params![room, bot],
                |r| r.get::<_, bool>(0),
            )? {
                members.push(*bot);
            }
        }
        crate::holds::apply_message_holds(&tx, room, body, &members)
            .map_err(rusqlite::Error::ToSqlConversionFailure)?;
        let lock = self
            .run_lock(t)
            .map_err(rusqlite::Error::ToSqlConversionFailure)?;
        let busy = lock.is_none()
            || pending(&tx, id)?
            || tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM channel_queue WHERE channel=?)",
                [id],
                |r| r.get::<_, bool>(0),
            )?;
        let response = if busy {
            let line = crate::queue::enqueue(&tx, t, body, quote, &members)?;
            tx.execute(
                "INSERT INTO room_sends(thread,send_id,requested_reply,line) VALUES(?,?,?,?)",
                params![id, send_id, reply, line],
            )?;
            queued(line)
        } else {
            let plan = self
                .plan_round(id, body, quote, &members, scope)
                .map_err(rusqlite::Error::InvalidParameterName)?;
            crate::replies::insert_text(&tx, t, body, quote)?;
            let message = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO room_sends(thread,send_id,requested_reply,message) VALUES(?,?,?,?)",
                params![id, send_id, reply, message],
            )?;
            crate::tasks::title_from_submission(&tx, t, body)?;
            save_plan(&tx, id, &plan, scope)?;
            receipt(message)?
        };
        tx.commit()?;
        Ok(Ok(response))
    }
}

impl RoomDecision {
    pub async fn resolve(mut self, provider: Option<crate::ollama::Provider>) -> ResolvedDecision {
        let started = std::time::Instant::now();
        let result = match provider.filter(|p| p.scope() == self.scope) {
            Some(provider) => self.request.choose(provider).await,
            None => Err("决策连接已改变".into()),
        };
        let (turns, status) = match result {
            Ok(turns) => (turns, "已路由".to_owned()),
            Err(reason) => (std::mem::take(&mut self.fallback), reason),
        };
        ResolvedDecision {
            thread: self.thread,
            _lock: self._lock,
            scope: self.scope,
            turns,
            status,
            ms: started.elapsed().as_millis() as u64,
        }
    }
}

pub struct ResolvedDecision {
    thread: i64,
    _lock: File,
    scope: String,
    turns: Vec<crate::room::Turn>,
    status: String,
    ms: u64,
}

impl Workspace {
    pub fn finish_room_decision(&self, decision: ResolvedDecision) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        if pending(&tx, decision.thread)? {
            self.record_decision(&decision.scope, &decision.status, decision.ms)?;
            save_plan(
                &tx,
                decision.thread,
                &Plan {
                    turns: decision.turns,
                    decision: None,
                },
                Some(&decision.scope),
            )?;
        }
        tx.commit()
    }

    pub fn claim_room_work(&mut self, id: i64, scope: Option<&str>) -> JobResult<RoomWork> {
        let t = Thread::Channel(id);
        let Some(lock) = self.run_lock(t)? else {
            return Ok(RoomWork::Claim(QueueClaim::Busy));
        };
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let saved: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT plan,scope FROM room_service_plans WHERE thread=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (mut plan, origin) = if let Some((raw, scope)) = saved {
            (serde_json::from_str::<Plan>(&raw)?, scope)
        } else {
            let requested: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM room_sends WHERE thread=?1 AND line IS NOT NULL) OR EXISTS(SELECT 1 FROM service_room_answers a JOIN channel_queue q ON q.id=a.line WHERE q.channel=?1)",
                [id],|r|r.get(0))?;
            if !requested {
                return Ok(RoomWork::Claim(QueueClaim::Empty));
            }
            let first = tx.query_row("SELECT id,body,reply_to,EXISTS(SELECT 1 FROM channel_answer_queue a WHERE a.line=q.id) FROM channel_queue q WHERE channel=? ORDER BY id LIMIT 1",
                [id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<i64>>(2)?,r.get::<_,bool>(3)?))).optional()?;
            let Some((line, body, quote, answer)) = first else {
                return Ok(RoomWork::Claim(QueueClaim::Empty));
            };
            if answer {
                drop(tx);
                drop(lock);
                use crate::room_questions::AnswerClaim;
                return Ok(RoomWork::Claim(match self.take_room_answer(id, false)? {
                    AnswerClaim::Started(run) => QueueClaim::Started(run),
                    AnswerClaim::Held | AnswerClaim::Busy => QueueClaim::Busy,
                    AnswerClaim::Unavailable | AnswerClaim::NoAnswer => QueueClaim::Empty,
                }));
            }
            let picks = tx
                .prepare_cached("SELECT bot FROM queue_mentions WHERE line=? ORDER BY bot")?
                .query_map([line], |r| r.get(0))?
                .collect::<Result<Vec<i64>>>()?;
            let plan = self.plan_round(id, &body, quote, &picks, scope)?;
            crate::replies::insert_text(&tx, t, &body, quote)?;
            tx.execute(
                "UPDATE room_sends SET message=?,line=NULL WHERE line=?",
                params![tx.last_insert_rowid(), line],
            )?;
            tx.execute("DELETE FROM channel_queue WHERE id=?", [line])?;
            save_plan(&tx, id, &plan, scope)?;
            (plan, scope.map(str::to_owned))
        };
        if let Some(request) = plan.decision.take() {
            tx.commit()?;
            return Ok(RoomWork::Choose(RoomDecision {
                thread: id,
                _lock: lock,
                request,
                fallback: plan.turns,
                scope: origin.unwrap_or_default(),
            }));
        }
        let mut remaining = plan.turns.into_iter();
        while let Some(speaker) = remaining.next() {
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM thread_holds WHERE channel=? AND bot=?)",
                params![id, speaker.bot],
                |r| r.get::<_, bool>(0),
            )? {
                crate::holds::remember_missed(&tx, id, speaker.bot)?;
                continue;
            }
            if !tx.query_row("SELECT EXISTS(SELECT 1 FROM room_threads t JOIN channel_members m ON m.channel=t.room JOIN visible_bots b ON b.id=m.bot WHERE t.id=? AND m.bot=?)",
                params![id,speaker.bot],|r|r.get::<_,bool>(0))? {continue;}
            save_plan(
                &tx,
                id,
                &Plan {
                    turns: remaining.collect(),
                    decision: None,
                },
                origin.as_deref(),
            )?;
            let run = record_start(&tx, t, speaker, lock)?;
            if tx.execute("UPDATE routine_runs SET job=?,status='running' WHERE id=(SELECT run FROM routine_goal_runs WHERE task=?) AND status='queued'",params![run.id(),id])? > 0 {
                crate::routines::stamp_task_start(&tx, t, run.id())?;
                tx.execute("INSERT INTO routine_steps SELECT job,id FROM routine_runs WHERE job=?", [run.id()])?;
            }
            tx.commit()?;
            return Ok(RoomWork::Claim(QueueClaim::Started(run)));
        }
        tx.execute("DELETE FROM room_service_plans WHERE thread=?", [id])?;
        tx.commit()?;
        Ok(RoomWork::Claim(QueueClaim::Empty))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        channel::Channel,
        jobs::{End, RunningTurn},
        room::Policy,
    };
    fn start(db: &mut Workspace, id: i64) -> JobResult<RunningTurn> {
        match db.claim_room_work(id, None)? {
            RoomWork::Claim(QueueClaim::Started(run)) => Ok(run),
            _ => Err("expected one responder".into()),
        }
    }

    #[test]
    fn receipts_and_remaining_speakers_survive_competition_restart_and_cancel() -> JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.sqlite3");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("Editor")?;
        let b = db.create_bot("Editor")?;
        let room = db.create_channel(&Channel {
            name: "Team".into(),
            folder: String::new(),
            instructions: String::new(),
            members: vec![a, b],
        })?;
        db.update_channel(room, "", "", &[a, b], Policy::Everyone)?;
        let id = db.create_room_thread(room, "Day", true)?;
        let t = Thread::Channel(id);
        let send = |db: &Workspace, text: &str, key: &str, quote: Option<i64>, picks: &[i64]| {
            db.accept_room_text(room, None, text, Some(key), quote, picks, None)
        };
        assert!(send(&db, "@Editor report", "bad", None, &[])?.is_err());
        assert!(
            db.accept_room_text(room, Some(999), "foreign", None, None, &[], None)?
                .is_err()
        );
        assert!(db.history(t, None)?.messages.is_empty());
        let first = send(&db, "report", "first", None, &[])??;
        assert_eq!(first["message"]["via"], "api");
        assert_eq!(first["message"]["sendId"], "first");
        assert_eq!(first["threadId"], t.wire_id());
        assert_eq!(send(&db, "report", "first", None, &[])??, first);
        assert!(send(&db, "other", "first", None, &[])?.is_err());
        let quote = t.cursor(first["message"]["id"].as_str().unwrap()).unwrap();
        let run = start(&mut db, id)?;
        assert_eq!(run.speaker().bot, a);
        let mut other = Workspace::open(&path)?;
        assert!(matches!(
            other.claim_room_work(id, None)?,
            RoomWork::Claim(QueueClaim::Busy)
        ));
        let queued = send(&other, "@Editor follow", "next", Some(quote), &[b])??;
        assert_eq!(queued["queued"], true);
        let removed = send(&other, "remove", "drop", None, &[])??;
        other.cancel_room_line(room, removed["queueId"].as_str().unwrap().parse()?)?;
        assert!(send(&other, "remove", "drop", None, &[])?.is_err());
        assert!(
            other
                .dispatch_planned(id, None)
                .map_err(|e| e.to_string())?
                .is_none()
        );
        db.end_turn(run, None, End::Completed, "part one")?;
        drop(db);
        let next = start(&mut other, id)?;
        assert_eq!(next.speaker().bot, b);
        other.end_turn(next, None, End::Completed, "part two")?;
        let follow = start(&mut other, id)?;
        assert_eq!(follow.speaker().bot, b);
        other.end_turn(follow, None, End::Completed, "quoted")?;
        let delivered = send(&other, "@Editor follow", "next", Some(quote), &[b])??;
        assert_eq!(delivered["message"]["replyToId"], first["message"]["id"]);
        assert_eq!(other.history(t, None)?.messages.len(), 5);
        let copy = other.fork_room_thread(room, id, crate::forks::Anchor::Latest)?;
        let history = other.history(Thread::Channel(copy), None)?;
        assert!(
            history.messages[0].via_api
                && history.messages[3].via_api
                && !history.messages[2].via_api
        );
        assert!(
            history.messages[0]
                .model_text(true)
                .starts_with("Local API message")
        );
        assert!(other.pending_api_threads()?.is_empty());
        assert!(
            other
                .history(Thread::Channel(room), None)?
                .messages
                .is_empty()
        );
        Ok(())
    }

    #[tokio::test]
    async fn decision_restart_uses_fallback_and_manual_stop_ends_remaining_round() -> JobResult<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("api-plans.db");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("Writer")?;
        let b = db.create_bot("Reviewer")?;
        let room = db.create_channel(&Channel {
            name: "Studio".into(),
            folder: String::new(),
            instructions: String::new(),
            members: vec![a, b],
        })?;
        db.update_channel(room, "", "", &[a, b], Policy::Auto(Some(b)))?;
        db.set_decision_model("test-scope", Some("chooser"))?;
        db.accept_room_text(
            room,
            None,
            "How should we proceed?",
            None,
            None,
            &[],
            Some("test-scope"),
        )??;
        let choose = match db.claim_room_work(room, Some("test-scope"))? {
            RoomWork::Choose(choice) => choice,
            _ => return Err("expected decision".into()),
        };
        drop(choose);
        drop(db);
        let mut db = Workspace::open(&path)?;
        let choose = match db.claim_room_work(room, Some("test-scope"))? {
            RoomWork::Choose(choice) => choice,
            _ => return Err("lost decision".into()),
        };
        db.finish_room_decision(choose.resolve(None).await)?;
        let run = start(&mut db, room)?;
        assert_eq!(run.speaker().bot, b);
        db.end_turn(run, None, End::Completed, "answer")?;
        db.accept_room_text(room, None, "@everyone review", None, None, &[], None)??;
        let run = start(&mut db, room)?;
        db.end_turn(run, None, End::Stopped, "")?;
        assert!(db.pending_api_threads()?.is_empty());
        db.accept_room_text(room, None, "@everyone describe", None, None, &[], None)??;
        let run = start(&mut db, room)?;
        drop(run);
        let next = start(&mut db, room)?;
        assert_eq!(next.speaker().bot, b);
        assert_eq!(
            db.0.query_row(
                "SELECT count(*) FROM job_runs WHERE outcome='interrupted'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            1
        );
        db.end_turn(next, None, End::Completed, "done")?;
        Ok(())
    }
}
