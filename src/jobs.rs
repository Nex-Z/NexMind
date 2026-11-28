use crate::{Workspace, history::Thread, room::Turn};
use rusqlite::{Result as DbResult, Transaction, TransactionBehavior, params};
use std::{
    error::Error,
    fs::{File, OpenOptions},
    path::PathBuf,
};

pub(crate) type JobResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

pub(crate) fn initialize(tx: &Transaction<'_>) -> DbResult<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS job_runs(id INTEGER PRIMARY KEY,thread TEXT NOT NULL,bot INTEGER NOT NULL REFERENCES bots(id),
        started INTEGER NOT NULL DEFAULT(CAST(unixepoch('subsec')*1000 AS INTEGER)), finished INTEGER,
        status TEXT NOT NULL DEFAULT 'running',outcome TEXT, dm INTEGER REFERENCES messages(id),room INTEGER REFERENCES channel_messages(id));
        CREATE INDEX IF NOT EXISTS jobs_by_thread ON job_runs(thread,finished,id);
        CREATE INDEX IF NOT EXISTS job_terminal_dm ON job_runs(dm) WHERE dm IS NOT NULL;
        CREATE INDEX IF NOT EXISTS job_terminal_room ON job_runs(room) WHERE room IS NOT NULL;
        CREATE UNIQUE INDEX IF NOT EXISTS one_active_run ON job_runs(thread) WHERE finished IS NULL;
        CREATE TABLE IF NOT EXISTS run_output(id INTEGER PRIMARY KEY,run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,body TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS output_resets(frame INTEGER PRIMARY KEY REFERENCES run_output(id) ON DELETE CASCADE);
        CREATE INDEX IF NOT EXISTS output_by_run ON run_output(run,id);
        CREATE TRIGGER IF NOT EXISTS remove_finished_output AFTER UPDATE OF finished ON job_runs WHEN NEW.finished IS NOT NULL BEGIN
            DELETE FROM run_output WHERE run=NEW.id; END;
        CREATE TABLE IF NOT EXISTS run_stops(run INTEGER PRIMARY KEY REFERENCES job_runs(id) ON DELETE CASCADE);
        CREATE TRIGGER IF NOT EXISTS remove_finished_stop AFTER UPDATE OF finished ON job_runs WHEN NEW.finished IS NOT NULL BEGIN
            DELETE FROM run_stops WHERE run=NEW.id; END;")
}

pub struct RunningTurn {
    _lock: File,
    pub(crate) id: i64,
    thread: Thread,
    speaker: Turn,
}
#[derive(Clone, Copy, PartialEq)]
pub enum End {
    Completed,
    Stopped,
    TimedOut(u16),
    Failed,
}

impl Workspace {
    pub fn data_version(&self) -> DbResult<i64> {
        self.0
            .pragma_query_value(None, "data_version", |r| r.get(0))
    }
    pub(crate) fn run_lock(&self, thread: Thread) -> JobResult<Option<File>> {
        let db = PathBuf::from(self.0.path().ok_or("找不到会话数据库")?);
        let folder = db.with_extension("run-locks");
        std::fs::create_dir_all(&folder)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(folder.join(thread.wire_id()))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }
    pub fn turn_running(&self, thread: Thread) -> JobResult<bool> {
        if let Thread::Channel(id) = thread
            && crate::room_sends::pending(&self.0, id)?
        {
            return Ok(true);
        }
        let running: bool = self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM job_runs WHERE thread=? AND finished IS NULL)",
            [thread.wire_id()],
            |r| r.get(0),
        )?;
        if !running {
            return Ok(false);
        }
        if let Some(_guard) = self.run_lock(thread)? {
            let tx = rusqlite::Transaction::new_unchecked(
                &self.0,
                rusqlite::TransactionBehavior::Immediate,
            )?;
            mark_abandoned(&tx, thread)?;
            tx.commit()?;
            return Ok(false);
        }
        Ok(true)
    }
    pub fn start_turn(&mut self, thread: Thread, speaker: Turn) -> JobResult<RunningTurn> {
        let lock = self.run_lock(thread)?.ok_or("此会话正在另一个窗口回复")?;
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        if self.visible_title(thread)?.is_none() {
            return Err("找不到会话".into());
        }
        if let Thread::Bot(id) = thread
            && self.direct_owner(id)? != speaker.bot
        {
            return Err("机器人与会话不匹配".into());
        }
        if let Thread::Channel(id) = thread {
            if crate::room_sends::pending(&tx, id)? {
                return Err("频道正在派发下一轮回复".into());
            }
            tx.query_row("SELECT 1 FROM room_threads t JOIN channel_members m ON m.channel=t.room JOIN visible_bots b ON b.id=m.bot WHERE t.id=? AND m.bot=? AND NOT EXISTS(SELECT 1 FROM group_member_holds h WHERE h.room=t.room AND h.bot=m.bot)",params![id,speaker.bot],|_|Ok(()))?;
        }
        let run = record_start(&tx, thread, speaker, lock)?;
        tx.commit()?;
        Ok(run)
    }
    pub fn claim_direct_queue(&mut self, id: i64) -> JobResult<QueueClaim> {
        self.claim_queue(id, false)
    }
    pub fn claim_api_queue(&mut self, id: i64) -> JobResult<QueueClaim> {
        self.claim_queue(id, true)
    }
    fn claim_queue(&mut self, id: i64, api_only: bool) -> JobResult<QueueClaim> {
        let thread = Thread::Bot(id);
        let Some(lock) = self.run_lock(thread)? else {
            return Ok(QueueClaim::Busy);
        };
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if api_only
            && !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM direct_sends WHERE thread=?1 AND line IS NOT NULL)
                     OR EXISTS(SELECT 1 FROM live_delegations WHERE thread=?1 AND line IS NOT NULL)",
                [id],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Ok(QueueClaim::Empty);
        }
        if !crate::queue::take_bot_batch(&tx, id)? {
            return Ok(QueueClaim::Empty);
        }
        let bot = tx.query_row(
            "SELECT bot FROM visible_direct_threads WHERE id=?",
            [id],
            |r| r.get(0),
        )?;
        let run = record_start(&tx, thread, Turn::single(bot), lock)?;
        tx.commit()?;
        Ok(QueueClaim::Started(run))
    }
    pub fn end_turn(
        &mut self,
        run: RunningTurn,
        anchor: Option<i64>,
        end: End,
        body: &str,
    ) -> DbResult<()> {
        self.settle_turn(run, anchor, end, body).map(|_| ())
    }
    pub fn settle_turn(
        &mut self,
        run: RunningTurn,
        anchor: Option<i64>,
        end: End,
        body: &str,
    ) -> DbResult<End> {
        self.settle_turn_with_reason(run, anchor, end, body, None)
    }
    pub fn settle_turn_with_reason(
        &mut self,
        run: RunningTurn,
        anchor: Option<i64>,
        end: End,
        body: &str,
        reason: Option<&str>,
    ) -> DbResult<End> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let end = if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM run_stops WHERE run=?)",
            [run.id],
            |r| r.get::<_, bool>(0),
        )? {
            End::Stopped
        } else {
            end
        };
        let anchor: Option<i64> = tx
            .query_row(
                "SELECT max(dm) FROM (SELECT coalesce((SELECT max(id) FROM messages WHERE reply_to=p.dm),p.dm) AS dm FROM provider_questions p WHERE run=?1 UNION ALL SELECT dm FROM shared_template_posts WHERE run=?1 UNION ALL SELECT dm FROM attached_file_calls WHERE run=?1 UNION ALL SELECT dm FROM inbox_news WHERE run=?1 UNION ALL SELECT dm FROM routine_actions WHERE run=?1 UNION ALL SELECT message FROM typed_stop_anchors WHERE run=?1 UNION ALL SELECT message FROM check_backs WHERE run=?1)",
                [run.id],
                |r| r.get::<_, Option<i64>>(0),
            )?
            .or(anchor);
        let (mut dm, mut room) = (None, None);
        let solo_decision = if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM routine_solo_goal_runs g JOIN routine_runs r ON r.id=g.run WHERE r.job=?)",
            [run.id], |row| row.get::<_, bool>(0),
        )? {
            let (visible, decision) = if end == End::Stopped {
                (String::new(), None)
            } else {
                crate::goal_decision::parse(body)
            };
            let decision = match decision {
                Some(crate::goal_decision::Decision::Continue { next, instruction, detail }) if end == End::Completed => {
                    let name: String = tx.query_row("SELECT name FROM bots WHERE id=?", [run.speaker.bot], |r| r.get(0))?;
                    if crate::goal_decision::names_coordinator(&next, run.speaker.bot, &name) {
                        Some(crate::goal_decision::Decision::Continue { next, instruction, detail })
                    } else {
                        Some(crate::goal_decision::Decision::Blocked(format!("{name} selected a teammate who is not an active member of this channel.")))
                    }
                }
                None if end == End::Completed => {
                    let name: String = tx.query_row("SELECT name FROM bots WHERE id=?", [run.speaker.bot], |r| r.get(0))?;
                    Some(crate::goal_decision::Decision::Blocked(format!("{name} did not provide a valid next-step decision.")))
                }
                other => other,
            };
            Some((visible, decision))
        } else {
            None
        };
        let body = solo_decision
            .as_ref()
            .map_or(body, |(visible, _)| visible.as_str());
        if let Some((_, Some(crate::goal_decision::Decision::NeedsInput(question)))) =
            &solo_decision
            && end == End::Completed
            && let Thread::Bot(thread) = run.thread
        {
            dm = Some(crate::questions::record_question(
                &tx,
                thread,
                anchor,
                crate::questions::Asked {
                    before: body,
                    question,
                    suggestion: None,
                },
            )?);
        } else if end != End::Failed && !body.trim().is_empty() {
            match run.thread {
                Thread::Bot(bot) => {
                    dm = Some(if end == End::Completed {
                        crate::questions::record_reply(&tx, bot, anchor, body)?
                    } else {
                        crate::branches::insert_anchored_reply(&tx, bot, anchor, body)?
                    });
                }
                Thread::Channel(id) => {
                    room = Some(if end == End::Completed {
                        crate::room_questions::record_reply(&tx, id, run.speaker, body)?
                    } else {
                        crate::room::insert_room_reply(&tx, id, run.speaker, body)?
                    })
                }
            }
        }
        let (status, outcome) = match end {
            End::Completed => ("completed", "done"),
            End::Stopped => ("cancelled", "stopped"),
            End::TimedOut(_) => ("failed", "timed_out"),
            End::Failed => ("failed", "provider_error"),
        };
        let changed=tx.execute("UPDATE job_runs SET finished=max(started,CAST(unixepoch('subsec')*1000 AS INTEGER)),status=?,outcome=?,dm=?,room=? WHERE id=? AND finished IS NULL",
            params![status,outcome,dm,room,run.id])?;
        if end == End::Completed
            && let Some((_, Some(decision))) = &solo_decision
        {
            use crate::goal_decision::Decision;
            let outcome = match decision {
                Decision::Completed(detail) => Some(("completed", detail)),
                Decision::Blocked(detail) => Some(("blocked", detail)),
                Decision::Continue { instruction, .. } => {
                    let (number,thread,turns): (i64,i64,i64) = tx.query_row(
                        "SELECT id,thread,(SELECT count(*) FROM routine_steps WHERE run=r.id) FROM routine_runs r WHERE job=?",
                        [run.id],|row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)))?;
                    let key = instruction
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .to_lowercase();
                    tx.execute(
                        "INSERT INTO solo_goal_assignments VALUES(?,?,?)",
                        params![run.id, key, turns >= crate::goal_decision::MAX_TURNS as i64],
                    )?;
                    let repeats:i64 = tx.query_row("SELECT count(*) FROM solo_goal_assignments a JOIN routine_steps s ON s.job=a.job WHERE s.run=? AND a.instruction_key=?",params![number,key],|row|row.get(0))?;
                    if turns >= crate::goal_decision::MAX_TURNS as i64 || repeats >= 3 {
                        let reason = if turns >= crate::goal_decision::MAX_TURNS as i64 {
                            "Paused at the 13-turn safety limit. Send the goal again to continue with a fresh bounded run."
                        } else {
                            "The team repeated the same assignment three times without resolving the goal."
                        };
                        tx.execute(
                            "INSERT INTO solo_goal_outcomes VALUES(?,'blocked')",
                            [number],
                        )?;
                        tx.execute(
                            "INSERT INTO routine_cancellation_reasons VALUES(?,?)",
                            params![number, reason],
                        )?;
                        tx.execute(
                            "UPDATE routine_runs SET status='failed',output=NULL WHERE id=?",
                            [number],
                        )?;
                    } else {
                        tx.execute("UPDATE direct_sends SET send_id=NULL WHERE thread=? AND send_id=? AND message IS NOT NULL",params![thread,format!("routine_run_{number}")])?;
                        tx.execute("UPDATE routine_runs SET status='queued',job=NULL,finished=NULL,output=NULL WHERE id=?",[number])?;
                        crate::routines::queue_run(
                            &tx,
                            run.speaker.bot,
                            "",
                            instruction,
                            number,
                            Some(thread),
                        )?;
                    }
                    None
                }
                Decision::NeedsInput(_) => None,
            };
            if let Some((state, detail)) = outcome {
                tx.execute("INSERT INTO solo_goal_outcomes SELECT id,?1 FROM routine_runs WHERE job=?2 AND status='completed'", params![state,run.id])?;
                if state == "blocked" {
                    tx.execute("INSERT INTO routine_cancellation_reasons(run,reason) SELECT id,?1 FROM routine_runs WHERE job=?2 AND status='completed'",params![detail,run.id])?;
                    tx.execute("UPDATE routine_runs SET status='failed',output=NULL WHERE job=? AND status='completed'",[run.id])?;
                } else {
                    tx.execute(
                        "UPDATE routine_runs SET output=? WHERE job=? AND status='completed'",
                        params![detail, run.id],
                    )?;
                }
            }
        }
        if matches!(end, End::Failed | End::TimedOut(_))
            && let Some(reason) = reason.filter(|s| !s.trim().is_empty())
        {
            tx.execute(
                "INSERT OR IGNORE INTO routine_cancellation_reasons(run,reason)
                SELECT id,substr(?2,1,1024) FROM routine_runs WHERE job=?1 AND status='failed'",
                params![run.id, reason],
            )?;
        }
        crate::peer_tasks::deliver(&tx, run.id, outcome, body)?;
        if changed != 1 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        if end == End::Completed
            && let Thread::Bot(_) = run.thread
        {
            if let Some(card) = dm {
                crate::routines::settle_question(&tx, run.id, card)?;
            }
            tx.execute(
                "UPDATE thread_save_notices SET display=? WHERE run=?",
                params![dm.or(anchor), run.id],
            )?;
        }
        if end == End::Stopped
            && let Thread::Bot(id) = run.thread
        {
            crate::cancelled::record(&tx, run.id, id, dm.or(anchor))?;
        }
        if let End::TimedOut(minutes) = end {
            tx.execute(
                "INSERT INTO room_stalls VALUES(?,?)",
                params![run.id, minutes],
            )?;
        }
        if let Thread::Channel(id) = run.thread {
            if end != End::Completed && crate::room_sends::pending(&tx, id)? {
                if end == End::Stopped
                    && tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM held_interrupts WHERE run=?)",
                        [run.id],
                        |r| r.get::<_, bool>(0),
                    )?
                {
                    crate::holds::remember_missed(&tx, id, run.speaker.bot)?;
                } else {
                    tx.execute("DELETE FROM room_service_plans WHERE thread=?", [id])?;
                }
            }
            crate::room_reads::mark(&tx, id, true)?;
        }
        tx.commit()?;
        if self.memory_enabled(run.speaker.bot).unwrap_or(false) {
            let _ = self.observe_memory(run.speaker.bot, Some(run.thread));
        }
        Ok(end)
    }
}

pub enum QueueClaim {
    Empty,
    Busy,
    Started(RunningTurn),
}
impl RunningTurn {
    pub fn id(&self) -> i64 {
        self.id
    }
    pub fn thread(&self) -> Thread {
        self.thread
    }
    pub fn speaker(&self) -> Turn {
        self.speaker
    }
}
pub(crate) fn record_start(
    tx: &Transaction,
    thread: Thread,
    speaker: Turn,
    lock: File,
) -> DbResult<RunningTurn> {
    mark_abandoned(tx, thread)?;
    tx.execute(
        "INSERT INTO job_runs(thread,bot) VALUES(?,?)",
        params![thread.wire_id(), speaker.bot],
    )?;
    let id = tx.last_insert_rowid();
    if let Thread::Channel(t) = thread {
        tx.execute("UPDATE room_reaction_notes SET job=? WHERE room=(SELECT room FROM room_threads WHERE id=?) AND bot=? AND job IS NULL",params![id,t,speaker.bot])?;
    }
    if let Thread::Bot(t) = thread {
        if tx.execute("DELETE FROM rewound_threads WHERE thread=?", [t])? > 0 {
            let wire = thread.wire_id();
            for table in [
                "codex_sessions",
                "claude_sessions",
                "grok_sessions",
                "opencode_sessions",
                "copilot_sessions",
                "cursor_sessions",
            ] {
                tx.execute(&format!("DELETE FROM {table} WHERE thread=?"), [&wire])?;
            }
        }
        tx.execute("DELETE FROM thread_closures WHERE thread=?", [t])?;
    }
    if !crate::routines::claim(tx, thread, id)? && !crate::peer_tasks::claim(tx, thread, id)? {
        crate::about_me::record_origin(tx, id, thread)?;
    }
    Ok(RunningTurn {
        _lock: lock,
        id,
        thread,
        speaker,
    })
}

fn mark_abandoned(db: &Transaction, thread: Thread) -> DbResult<()> {
    let abandoned=db.prepare_cached("SELECT p.job FROM peer_jobs p JOIN job_runs j ON j.id=p.job WHERE j.thread=? AND j.finished IS NULL AND p.status='running'")?.query_map([thread.wire_id()],|r|r.get::<_,i64>(0))?.collect::<DbResult<Vec<_>>>()?;
    for job in abandoned {
        crate::peer_tasks::deliver(
            db,
            job,
            "interrupted",
            "执行进程已中断，可从发起会话重新派工。",
        )?;
    }
    db.execute(
        "INSERT OR IGNORE INTO routine_cancellation_reasons(run,reason)
        SELECT r.id,'目标完成前，负责执行的进程已退出。' FROM job_runs j
        JOIN routine_runs r ON r.job=j.id JOIN routine_solo_goal_runs g ON g.run=r.id
        WHERE j.thread=? AND j.finished IS NULL AND r.status='running'",
        [thread.wire_id()],
    )?;
    db.execute("UPDATE job_runs SET status='failed',outcome='interrupted',finished=max(started,CAST(unixepoch('subsec')*1000 AS INTEGER)) WHERE thread=? AND finished IS NULL",[thread.wire_id()])?;
    Ok(())
}

impl Workspace {
    pub fn job_view(
        &self,
        thread: Thread,
        scope: &str,
        since: i64,
        full: bool,
    ) -> JobResult<Option<serde_json::Value>> {
        use serde_json::{Value, json};
        use std::hash::{DefaultHasher, Hash, Hasher};
        self.turn_running(thread)?;
        let tx = self.0.unchecked_transaction()?;
        let Some(title) = self.visible_title(thread)? else {
            return Ok(None);
        };
        let wire = thread.wire_id();
        let (queued, kind): (i64, &str) = match thread {
            Thread::Bot(id) => (
                tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM bot_queue WHERE bot=?)",
                    [id],
                    |r| r.get(0),
                )?,
                "bot",
            ),
            Thread::Channel(id) => (
                tx.query_row(
                    "SELECT count(*) FROM channel_queue WHERE channel=?",
                    [id],
                    |r| r.get(0),
                )?,
                "room",
            ),
        };
        let mut counts = json!({"queued":0,"running":0,"waiting":0,"needsInput":0,"completed":0,"failed":0,"cancelled":0});
        let mut version = DefaultHasher::new();
        queued.hash(&mut version);
        let mut roots = Vec::new();
        {
            let mut stmt=tx.prepare("SELECT id,status FROM job_runs WHERE thread=? AND (finished IS NULL OR finished>=?) ORDER BY id")?;
            let mut rows = stmt.query(params![wire, since])?;
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                let status = row.get_ref(1)?.as_str()?;
                id.hash(&mut version);
                status.hash(&mut version);
                counts[status] = json!(counts[status].as_u64().unwrap_or(0) + 1);
                roots.push(format!("run-{id}"));
            }
        }
        let mut nodes = Vec::new();
        {
            let mut stmt=tx.prepare("SELECT r.id,r.bot,b.name,r.started,r.finished,r.status,r.outcome,
                CASE WHEN ?3 THEN coalesce(m.body,c.body) ELSE substr(coalesce(m.body,c.body),1,281) END
                FROM job_runs r JOIN bots b ON b.id=r.bot LEFT JOIN messages m ON m.id=r.dm LEFT JOIN channel_messages c ON c.id=r.room
                WHERE r.thread=?1 AND (r.finished IS NULL OR r.finished>=?2) ORDER BY r.id DESC LIMIT 500")?;
            let mut rows = stmt.query(params![wire, since, full])?;
            while let Some(row) = rows.next()? {
                let id = format!("run-{}", row.get::<_, i64>(0)?);
                let name = row.get_ref(2)?.as_str()?;
                let started: i64 = row.get(3)?;
                let mut node = json!({"id":id,"rootId":id,"depth":0,"botId":row.get::<_,i64>(1)?.to_string(),"botName":name,
                    "threadId":wire,"threadTitle":title,"status":row.get_ref(5)?.as_str()?,"mode":"work","reply":"resume",
                    "awaited":true,"createdAt":started,"startedAt":started,"executions":1});
                if let Thread::Channel(room) = thread {
                    node["groupId"] = json!(self.room_owner(room)?.to_string());
                }
                if let Some(finished) = row.get::<_, Option<i64>>(4)? {
                    node["finishedAt"] = json!(finished);
                }
                if let Some(outcome) = row.get::<_, Option<String>>(6)? {
                    node["outcome"] = json!(outcome);
                }
                if let Some(text) = row.get::<_, Option<String>>(7)? {
                    node["result"] = if full || text.encode_utf16().count() <= 280 {
                        json!(text)
                    } else {
                        let mut len = 0;
                        let mut excerpt = String::new();
                        for c in text.chars() {
                            len += c.len_utf16();
                            if len > 280 {
                                break;
                            }
                            excerpt.push(c);
                        }
                        excerpt.push('…');
                        json!(excerpt)
                    };
                }
                nodes.push(node);
            }
        }
        nodes.reverse();
        let busy = counts["running"].as_u64().unwrap_or(0) > 0;
        let lead = nodes.last();
        let who = lead
            .and_then(|n| n["botName"].as_str())
            .unwrap_or(if kind == "bot" { "The bot" } else { "The room" });
        let mut needs = Vec::new();
        {
            let (sql,id)=match thread {
                Thread::Bot(id)=>("SELECT q.request,m.body,b.id,b.name FROM dm_questions q CROSS JOIN messages m ON m.id=q.message CROSS JOIN bots b ON b.id=m.bot
                    WHERE q.copied=0 AND q.state='open' AND EXISTS(SELECT 1 FROM dm_active a WHERE a.bot=? AND a.id=q.message) ORDER BY q.message",id),
                Thread::Channel(id)=>("SELECT q.request,m.body,s.bot,s.name FROM room_questions q CROSS JOIN room_messages m ON m.id=q.message
                    CROSS JOIN channel_speakers s ON s.message=m.id WHERE m.channel=? AND q.copied=0 AND q.state='open' ORDER BY q.message",id),
            };
            let mut cards = tx.prepare_cached(sql)?;
            let mut rows = cards.query([id])?;
            while let Some(row) = rows.next()? {
                let request: String = row.get(0)?;
                request.hash(&mut version);
                needs.push(json!({"id":request,"question":row.get::<_,String>(1)?,"botId":row.get::<_,i64>(2)?.to_string(),"botName":row.get::<_,String>(3)?,"threadId":wire}));
            }
        }
        counts["needsInput"] = json!(needs.len());
        let (state, reason) = if !needs.is_empty() {
            ("needs-input", format!("{who} is waiting for an answer"))
        } else if busy {
            ("running", format!("{who} is working"))
        } else if queued > 0 {
            ("running", "A message is waiting its turn".into())
        } else if let Some(node) = lead {
            match node["status"].as_str() {
                Some("completed") => ("completed", format!("{who} finished")),
                Some("cancelled") => (
                    "failed",
                    format!("{who}'s work ended because it was stopped"),
                ),
                _ => (
                    "failed",
                    format!(
                        "{who}'s work ended as {}",
                        node["outcome"].as_str().unwrap_or("failed")
                    ),
                ),
            }
        } else {
            ("idle", "Nothing is running in this conversation".into())
        };
        let mut conversation = json!({"kind":kind,"busy":busy,"queued":queued});
        if kind == "bot" {
            conversation["activity"] = Value::from(if !needs.is_empty() {
                "waiting-on-you"
            } else if busy {
                "working"
            } else {
                "idle"
            });
        }
        tx.commit()?;
        Ok(Some(
            json!({"threadId":wire,"scope":scope,"since":since,"now":chrono::Utc::now().timestamp_millis(),"state":state,
            "reason":reason,"version":format!("{:016x}",version.finish()),"conversation":conversation,"roots":roots,"nodes":nodes,"hidden":0,
            "counts":counts,"needsInput":needs}),
        ))
    }
}
#[cfg(test)]
mod claim_tests {
    use super::*;
    #[test]
    fn two_connections_claim_each_batch_once_or_keep_it_queued() -> JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("claim.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Review")?;
        let thread = Thread::Bot(bot);
        db.enqueue_text(thread, "first", None, &[])?;
        db.0.execute_batch("CREATE TEMP TRIGGER fail_claim BEFORE INSERT ON job_runs BEGIN SELECT RAISE(ABORT,'injected failure');END;")?;
        assert!(db.claim_direct_queue(bot).is_err());
        assert_eq!(db.waiting_lines()?[&thread].len(), 1);
        assert!(db.recent(bot)?.is_empty());
        db.0.execute_batch("DROP TRIGGER fail_claim")?;
        let start = std::sync::Arc::new(std::sync::Barrier::new(2));
        let held = std::sync::Arc::new(std::sync::Barrier::new(2));
        let try_claim = |mut workspace: Workspace| {
            let start = start.clone();
            let held = held.clone();
            std::thread::spawn(move || -> JobResult<bool> {
                start.wait();
                let claim = workspace.claim_direct_queue(bot)?;
                held.wait();
                match claim {
                    QueueClaim::Started(run) => {
                        workspace.end_turn(
                            run,
                            workspace.latest_message(thread)?,
                            End::Completed,
                            "answer",
                        )?;
                        Ok(true)
                    }
                    QueueClaim::Busy => Ok(false),
                    QueueClaim::Empty => Err("batch consumed without a running reservation".into()),
                }
            })
        };
        let a = try_claim(Workspace::open(&path)?);
        let b = try_claim(Workspace::open(&path)?);
        assert_ne!(a.join().unwrap()?, b.join().unwrap()?);
        assert_eq!(db.recent(bot)?, ["first", "answer"]);
        db.enqueue_text(thread, "second", None, &[])?;
        let QueueClaim::Started(run) = db.claim_direct_queue(bot)? else {
            panic!("expected reservation")
        };
        let mut sibling = Workspace::open(&path)?;
        sibling.enqueue_text(thread, "follow-up", None, &[])?;
        assert!(matches!(sibling.claim_direct_queue(bot)?, QueueClaim::Busy));
        // A dead owner releases the file lock while its committed run remains in the ledger.
        drop(run);
        let QueueClaim::Started(run) = sibling.claim_direct_queue(bot)? else {
            panic!("expected recovery")
        };
        sibling.end_turn(run, sibling.latest_message(thread)?, End::Completed, "done")?;
        assert_eq!(
            db.recent(bot)?,
            ["first", "answer", "second", "follow-up", "done"]
        );
        let abandoned: i64 = db.0.query_row(
            "SELECT count(*) FROM job_runs WHERE outcome='interrupted'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(abandoned, 1);
        assert!(db.waiting_lines()?.is_empty());
        Ok(())
    }
}
