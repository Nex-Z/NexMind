use crate::{
    Workspace,
    history::{Page, Thread},
    jobs::{JobResult, RunningTurn},
    room::Turn,
};
use rusqlite::{Connection, OptionalExtension, Result, Transaction, params};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Notice {
    pub run: i64,
    pub retryable: bool,
}

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='cancelled_lines')",
        [],
        |r| r.get(0),
    )?;
    if exists {
        return Ok(());
    }
    tx.execute_batch("CREATE TABLE cancelled_lines(run INTEGER PRIMARY KEY REFERENCES job_runs(id) ON DELETE CASCADE,
        display INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,source INTEGER REFERENCES messages(id) ON DELETE SET NULL);
        CREATE INDEX cancelled_by_display ON cancelled_lines(display,run);")?;
    let runs=tx.prepare("SELECT id,thread,dm,started FROM job_runs WHERE status='cancelled' AND (thread GLOB 'bot-*' OR thread GLOB 'task-*')")?
        .query_map([],|r|Ok((r.get(0)?,r.get::<_,String>(1)?,r.get::<_,Option<i64>>(2)?,r.get::<_,i64>(3)?)))?.collect::<Result<Vec<_>>>()?;
    for (run, raw, reply, started) in runs {
        if let Some(Thread::Bot(id)) = Thread::from_wire(&raw) {
            let display=match reply {
                Some(id)=>Some(id),
                None=>tx.query_row("SELECT max(m.id) FROM direct_messages m JOIN message_order o ON o.dm=m.id WHERE m.bot=? AND o.at_ms<=?",params![id,started],|r|r.get(0))?
            };
            if display.is_some() {
                record(tx, run, id, display)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn record(tx: &Transaction, run: i64, thread: i64, display: Option<i64>) -> Result<()> {
    let display = match display {
        Some(id) => id,
        None => match crate::branches::leaf(tx, thread)? {
            Some(id) => id,
            None => return Ok(()),
        },
    };
    tx.execute("WITH RECURSIVE path(id) AS (SELECT ?2 UNION ALL SELECT e.parent FROM dm_edges e JOIN path p ON p.id=e.message WHERE e.parent IS NOT NULL)
        INSERT INTO cancelled_lines(run,display,source) VALUES(?1,?2,(SELECT max(id) FROM path WHERE NOT EXISTS(SELECT 1 FROM assistant_messages a WHERE a.message=path.id) AND NOT EXISTS(SELECT 1 FROM typed_stop_messages s WHERE s.message=path.id)))",params![run,display])?;
    Ok(())
}

fn latest(db: &Connection, thread: Thread) -> Result<Option<i64>> {
    db.query_row(
        "SELECT max(id) FROM job_runs WHERE thread=?",
        [thread.wire_id()],
        |r| r.get(0),
    )
}

impl Workspace {
    pub fn refresh_cancelled(&self, thread: Thread, page: &mut Page) -> Result<bool> {
        let Thread::Bot(bot) = thread else {
            return Ok(false);
        };
        let (Some(first), Some(last)) = (page.messages.first(), page.messages.last()) else {
            return Ok(false);
        };
        let mut rows = self.0.prepare_cached(
            "SELECT c.display,c.run,c.source FROM cancelled_lines c JOIN job_runs r ON r.id=c.run
            WHERE r.thread=?1 AND c.display BETWEEN ?2 AND ?3 ORDER BY c.run",
        )?;
        let entries = rows
            .query_map(params![thread.wire_id(), first.id, last.id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>>>()?;
        let mut notices = HashMap::new();
        if !entries.is_empty() {
            let tail = crate::branches::leaf(&self.0, bot)?;
            let recent = latest(&self.0, thread)?;
            for (display, run, source) in entries {
                notices.insert(
                    display,
                    Notice {
                        run,
                        retryable: source.is_some() && tail == Some(display) && recent == Some(run),
                    },
                );
            }
        }
        let mut changed = false;
        for message in &mut page.messages {
            let notice = notices.remove(&message.id);
            changed |= message.cancelled != notice;
            message.cancelled = notice;
        }
        Ok(changed)
    }

    pub fn retry_cancelled(&mut self, id: i64, expected: i64) -> JobResult<Option<RunningTurn>> {
        let thread = Thread::Bot(id);
        let Some(lock) = self.run_lock(thread)? else {
            return Ok(None);
        };
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if latest(&tx, thread)? != Some(expected) {
            return Ok(None);
        }
        let leaf = crate::branches::leaf(&tx, id)?;
        let row=tx.query_row("SELECT c.source,m.body,t.bot FROM cancelled_lines c JOIN direct_messages m ON c.source=m.id JOIN visible_direct_threads t ON t.id=m.bot
            WHERE c.run=? AND c.display=? AND t.id=?",params![expected,leaf,id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?))).optional()?;
        let Some((source, text, bot)) = row else {
            return Ok(None);
        };
        crate::branches::edit_in(&tx, id, source, &text)?;
        let run = crate::jobs::record_start(&tx, thread, Turn::single(bot), lock)?;
        tx.commit()?;
        Ok(Some(run))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::End;
    #[test]
    fn retry_forks_the_original_user_line_and_refuses_competing_or_stale_clicks() -> JobResult<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("cancel.db");
        let mut db = Workspace::open(&path)?;
        let mut other = Workspace::open(&path)?;
        let bot = db.create_bot("A")?;
        let thread = Thread::Bot(bot);
        db.send(bot, "Repeat OAK")?;
        let first = db.start_turn(thread, Turn::single(bot))?;
        let old = first.id();
        db.end_turn(first, Some(1), End::Stopped, "O")?;
        let page = db.history(thread, None)?;
        assert!(page.messages.last().unwrap().cancelled.unwrap().retryable);
        let run = other.retry_cancelled(bot, old)?.unwrap();
        assert!(db.retry_cancelled(bot, old)?.is_none());
        let (prompt, anchor) = other.prompt_at_leaf(bot)?;
        assert!(
            prompt.last().unwrap()["content"]
                .as_str()
                .unwrap()
                .contains("Repeat OAK")
        );
        assert_eq!(other.recent(bot)?, ["Repeat OAK"]);
        other.end_turn(run, anchor, End::Completed, "OAK")?;
        assert!(db.retry_cancelled(bot, old)?.is_none());
        let page = db.history(thread, None)?;
        assert_eq!(page.messages[0].versions.count, 2);
        assert!(page.messages.iter().all(|m| m.cancelled.is_none()));
        db.switch_version(bot, 1)?;
        assert!(
            !db.history(thread, None)?
                .messages
                .last()
                .unwrap()
                .cancelled
                .unwrap()
                .retryable
        );
        db.send(bot, "Another request")?;
        let user = db.latest_message(thread)?;
        let next = db.start_turn(thread, Turn::single(bot))?;
        db.end_turn(next, user, End::Stopped, "")?;
        assert!(
            db.history(thread, None)?
                .messages
                .last()
                .unwrap()
                .cancelled
                .unwrap()
                .retryable
        );
        Ok(())
    }
}
