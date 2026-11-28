use crate::{Workspace, history::Thread};
use rusqlite::{Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS direct_sends(
        thread INTEGER NOT NULL REFERENCES direct_threads(id) ON DELETE CASCADE,
        send_id TEXT, requested_reply INTEGER,
        line INTEGER UNIQUE REFERENCES bot_queue(id) ON DELETE CASCADE,
        message INTEGER UNIQUE REFERENCES messages(id) ON DELETE CASCADE,
        UNIQUE(thread,send_id), CHECK ((line IS NULL) <> (message IS NULL)));
        CREATE TABLE IF NOT EXISTS rewound_threads(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE);
        CREATE TABLE IF NOT EXISTS typed_stop_messages(message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,idle INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS typed_stop_anchors(run INTEGER PRIMARY KEY REFERENCES job_runs(id) ON DELETE CASCADE,message INTEGER NOT NULL REFERENCES typed_stop_messages(message) ON DELETE CASCADE);
        CREATE INDEX IF NOT EXISTS pending_direct_sends ON direct_sends(thread,line) WHERE line IS NOT NULL;")
}

fn resolve(db: &Connection, bot: i64, thread: Option<i64>) -> Result<i64> {
    db.query_row(
        "SELECT t.id FROM visible_direct_threads t LEFT JOIN task_selection s ON s.bot=t.bot
        WHERE t.bot=?1 AND t.id=coalesce(?2,s.thread,t.bot)",
        params![bot, thread],
        |r| r.get(0),
    )
}

impl Workspace {
    pub fn direct_send_thread(&self, bot: i64, thread: Option<i64>) -> Result<i64> {
        resolve(&self.0, bot, thread)
    }

    pub fn pending_api_threads(&self) -> Result<Vec<Thread>> {
        self.0.prepare_cached("SELECT kind,thread,min(queued) FROM (SELECT 0 AS kind,d.thread,min(q.queued_at) AS queued FROM direct_sends d
            JOIN visible_direct_threads t ON d.thread=t.id JOIN bot_queue q ON q.id=d.line GROUP BY d.thread
            UNION ALL SELECT 0,d.thread,min(q.queued_at) FROM live_delegations d
            JOIN visible_direct_threads t ON d.thread=t.id JOIN bot_queue q ON q.id=d.line GROUP BY d.thread
            UNION ALL SELECT 1,q.channel,min(q.queued_at) FROM service_room_answers a
            JOIN channel_queue q ON q.id=a.line GROUP BY q.channel UNION ALL SELECT 1,thread,accepted FROM room_service_plans
            UNION ALL SELECT 1,s.thread,min(q.queued_at) FROM room_sends s JOIN channel_queue q ON q.id=s.line GROUP BY s.thread)
            GROUP BY kind,thread ORDER BY min(queued)")?
            .query_map([],|r| Ok(if r.get::<_,bool>(0)? {Thread::Channel(r.get(1)?)} else {Thread::Bot(r.get(1)?)}))?.collect()
    }

    pub fn claim_service_queue(
        &mut self,
        thread: Thread,
    ) -> crate::jobs::JobResult<crate::jobs::QueueClaim> {
        use crate::{jobs::QueueClaim, room_questions::AnswerClaim};
        match thread {
            Thread::Bot(id) => self.claim_api_queue(id),
            Thread::Channel(id) => Ok(match self.take_room_answer(id, true)? {
                AnswerClaim::Started(run) => QueueClaim::Started(run),
                AnswerClaim::Unavailable => QueueClaim::Empty,
                AnswerClaim::Busy | AnswerClaim::Held | AnswerClaim::NoAnswer => QueueClaim::Busy,
            }),
        }
    }

    pub fn accept_direct_text(
        &self,
        bot: i64,
        thread_id: Option<i64>,
        text: &str,
        send_id: Option<&str>,
        reply: Option<i64>,
    ) -> Result<Option<Value>> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let receipt = self.accept_direct_in(&tx, bot, thread_id, text, send_id, reply)?;
        tx.commit()?;
        Ok(receipt)
    }
    pub(crate) fn accept_direct_in(
        &self,
        tx: &Transaction<'_>,
        bot: i64,
        thread_id: Option<i64>,
        text: &str,
        send_id: Option<&str>,
        reply: Option<i64>,
    ) -> Result<Option<Value>> {
        let id = resolve(tx, bot, thread_id)?;
        let thread = Thread::Bot(id);
        let wire = thread.wire_id();
        let existing=tx.query_row("SELECT d.line,d.message,d.requested_reply,coalesce(q.body,m.body)
            FROM direct_sends d LEFT JOIN bot_queue q ON q.id=d.line LEFT JOIN messages m ON m.id=d.message
            WHERE d.thread=? AND d.send_id=?",params![id,send_id],|r| Ok((r.get::<_,Option<i64>>(0)?,r.get::<_,Option<i64>>(1)?,r.get::<_,Option<i64>>(2)?,r.get::<_,String>(3)?))).optional()?;
        let line = if let Some((line, message, previous, body)) = existing {
            if previous != reply || body != text {
                return Ok(None);
            }
            if let Some(message) = message {
                let (mut page, index) = self.around_sized(thread, message, 1, false)?;
                let row = crate::pages::message(tx, thread, page.messages.remove(index))?;
                return Ok(Some(json!({"ok":true,"threadId":wire,"message":row})));
            }
            line.ok_or(rusqlite::Error::InvalidQuery)?
        } else {
            let target = reply
                .map(|n| crate::forks::local_number(tx, thread, n))
                .transpose()?;
            if let Some(message) = self.record_typed_stop(tx, id, text, target)? {
                tx.execute("INSERT INTO direct_sends(thread,send_id,requested_reply,message) VALUES(?,?,?,?)",
                    params![id,send_id,reply,message])?;
                let (mut page, index) = self.around_sized(thread, message, 1, false)?;
                let row = crate::pages::message(tx, thread, page.messages.remove(index))?;
                return Ok(Some(json!({"ok":true,"threadId":wire,"message":row})));
            }
            let line = crate::queue::enqueue(tx, thread, text, target, &[])?;
            tx.execute(
                "INSERT INTO direct_sends(thread,send_id,requested_reply,line) VALUES(?,?,?,?)",
                params![id, send_id, reply, line],
            )?;
            line
        };
        Ok(Some(
            json!({"ok":true,"queued":true,"queueId":line.to_string(),"threadId":wire}),
        ))
    }

    pub fn accept_direct_edit(
        &self,
        bot: i64,
        task: Option<i64>,
        number: i64,
        text: &str,
        send_id: Option<&str>,
    ) -> Result<Option<(Value, Option<crate::jobs::RunningTurn>)>> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let id = resolve(&tx, bot, task)?;
        let thread = Thread::Bot(id);
        let source = crate::forks::local_number(&tx, thread, number)?;
        let (parent, quote): (Option<i64>, Option<i64>) = tx.query_row(
            "SELECT e.parent,m.reply_to FROM direct_messages m JOIN dm_edges e ON e.message=m.id
             WHERE m.id=? AND m.bot=? AND NOT EXISTS(SELECT 1 FROM assistant_messages WHERE message=m.id)",
            params![source,id], |r| Ok((r.get(0)?,r.get(1)?)),
        )?;
        let prior = tx
            .query_row(
                "SELECT d.message,m.body,e.parent,m.reply_to FROM direct_sends d
             LEFT JOIN direct_messages m ON m.id=d.message LEFT JOIN dm_edges e ON e.message=m.id
             WHERE d.thread=? AND d.send_id=?",
                params![id, send_id],
                |r| {
                    Ok((
                        r.get::<_, Option<i64>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                    ))
                },
            )
            .optional()?;
        let (message, run) = if let Some((message, body, previous_parent, previous_quote)) = prior {
            match message {
                Some(m)
                    if body.as_deref() == Some(text)
                        && previous_parent == parent
                        && previous_quote == quote =>
                {
                    (m, None)
                }
                _ => return Ok(None),
            }
        } else {
            let lock = self
                .run_lock(thread)
                .map_err(|e| {
                    rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR_LOCK),
                        Some(e.to_string()),
                    )
                })?
                .ok_or_else(|| {
                    rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                        None,
                    )
                })?;
            let message = crate::branches::edit_in(&tx, id, source, text)?;
            let wire_quote = quote
                .map(|q| crate::forks::wire_number(&tx, thread, q))
                .transpose()?;
            tx.execute(
                "INSERT INTO direct_sends(thread,send_id,requested_reply,message) VALUES(?,?,?,?)",
                params![id, send_id, wire_quote, message],
            )?;
            let run = crate::jobs::record_start(&tx, thread, crate::room::Turn::single(bot), lock)?;
            (message, Some(run))
        };
        let (mut page, index) = self.around_sized(thread, message, 1, false)?;
        let row = crate::pages::message(&tx, thread, page.messages.remove(index))?;
        tx.commit()?;
        Ok(Some((json!({"ok":true,"message":row}), run)))
    }

    pub fn cancel_direct_send(&self, bot: i64, thread: Option<i64>, line: i64) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let id = resolve(&tx, bot, thread)?;
        self.cancel_waiting(Thread::Bot(id), line)?;
        tx.commit()
    }
}
