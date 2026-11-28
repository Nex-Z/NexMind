use crate::{Workspace, history::Thread};
use rusqlite::{Result, Transaction, TransactionBehavior, params};
use std::collections::{HashMap, HashSet};

pub enum StopResult {
    Missing(Vec<String>),
    Accepted { bots: Vec<String>, stopped: usize },
}

impl Workspace {
    pub fn live_runs(&self) -> Result<HashMap<Thread, i64>> {
        let rows = self
            .0
            .prepare_cached("SELECT thread,id FROM job_runs WHERE finished IS NULL")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<Result<Vec<_>>>()?;
        let mut live = HashMap::new();
        for (raw, id) in rows {
            if let Some(thread) = Thread::from_wire(&raw)
                && self.turn_running(thread).map_err(|e| {
                    rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR),
                        Some(e.to_string()),
                    )
                })?
            {
                live.insert(thread, id);
            }
        }
        Ok(live)
    }
    pub fn stop_requested(&self, run: i64) -> Result<bool> {
        self.0
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM run_stops WHERE run=?)")?
            .query_row([run], |r| r.get(0))
    }
    pub fn stop_run(&self, thread: Thread, run: i64) -> Result<bool> {
        Ok(self.0.execute("INSERT OR IGNORE INTO run_stops(run) SELECT id FROM job_runs WHERE id=? AND thread=? AND finished IS NULL",params![run,thread.wire_id()])?!=0)
    }
    pub fn stop_bot_turns(&self, ids: Option<Vec<String>>) -> Result<StopResult> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let all = self
            .bots()?
            .into_iter()
            .map(|b| b.0.to_string())
            .collect::<Vec<_>>();
        let mut bots = ids.unwrap_or_else(|| all.clone());
        let mut distinct = HashSet::new();
        bots.retain(|s| distinct.insert(s.clone()));
        let known: HashSet<_> = all.into_iter().collect();
        let missing = bots
            .iter()
            .filter(|s| !known.contains(*s))
            .cloned()
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Ok(StopResult::Missing(missing));
        }
        let mut stopped = 0;
        for (thread, run) in self.live_runs()? {
            let bot = tx.query_row("SELECT bot FROM job_runs WHERE id=?", [run], |r| {
                r.get::<_, i64>(0)
            })?;
            if distinct.contains(&bot.to_string()) && self.stop_run(thread, run)? {
                stopped += 1;
            }
        }
        tx.commit()?;
        Ok(StopResult::Accepted { bots, stopped })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{jobs::End, room::Turn};

    #[test]
    fn stop_is_scoped_to_an_existing_run_and_preserves_partial_text()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("turns.db");
        let mut writer = Workspace::open(&path)?;
        let remote = Workspace::open(&path)?;
        let a = writer.create_bot("Writer")?;
        let b = writer.create_bot("Review")?;
        let first = writer.start_turn(Thread::Bot(a), Turn::single(a))?;
        let other = writer.start_turn(Thread::Bot(b), Turn::single(b))?;
        let id = first.id();
        assert!(matches!(
            remote.stop_bot_turns(Some(vec![a.to_string(), "missing".into()]))?,
            StopResult::Missing(_)
        ));
        assert!(!remote.stop_requested(id)?);
        assert!(matches!(
            remote.stop_bot_turns(Some(vec![a.to_string(), a.to_string()]))?,
            StopResult::Accepted { stopped: 1, .. }
        ));
        assert!(!remote.stop_requested(other.id())?);
        assert!(writer.settle_turn(first, None, End::Completed, "partial")? == End::Stopped);
        assert_eq!(writer.recent(a)?, ["partial"]);
        let next = writer.start_turn(Thread::Bot(a), Turn::single(a))?;
        assert!(!remote.stop_run(Thread::Bot(a), id)?);
        assert!(!remote.stop_requested(next.id())?);
        assert!(matches!(
            remote.stop_bot_turns(None)?,
            StopResult::Accepted { stopped: 2, .. }
        ));
        writer.end_turn(other, None, End::Stopped, "")?;
        writer.end_turn(next, None, End::Stopped, "")?;
        assert!(remote.live_runs()?.is_empty());
        Ok(())
    }
}

impl Workspace {
    pub(crate) fn record_typed_stop(
        &self,
        tx: &Transaction<'_>,
        thread: i64,
        text: &str,
        reply: Option<i64>,
    ) -> Result<Option<i64>> {
        use crate::stop_words::{Target, classify};
        let name: Option<String> = if text.contains('@') {
            Some(tx.query_row("SELECT b.name FROM visible_direct_threads t JOIN visible_bots b ON b.id=t.bot WHERE t.id=?", [thread], |r| r.get(0))?)
        } else {
            None
        };
        let Some(target) = classify(text, name.as_deref()) else {
            return Ok(None);
        };
        let owner = self.direct_owner(thread)?;
        let current = Thread::Bot(thread);
        let mut runs = Vec::new();
        for (candidate, run) in self.live_runs()? {
            if candidate == current
                || (target == Target::Everyone
                    && matches!(candidate, Thread::Bot(id) if self.direct_owner(id)? == owner))
            {
                runs.push((candidate, run));
            }
        }
        if runs.is_empty() && target == Target::Current {
            return Ok(None);
        }
        crate::replies::insert_text(tx, current, text, reply)?;
        let message = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO typed_stop_messages(message,idle) VALUES(?,?)",
            params![message, runs.is_empty()],
        )?;
        for (candidate, run) in runs {
            self.stop_run(candidate, run)?;
            if candidate == current {
                tx.execute("INSERT INTO typed_stop_anchors(run,message) VALUES(?,?) ON CONFLICT(run) DO UPDATE SET message=excluded.message",params![run,message])?;
            }
        }
        Ok(Some(message))
    }

    pub fn stop_from_draft(&self, thread: i64, text: &str, reply: Option<i64>) -> Result<bool> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        if self.record_typed_stop(&tx, thread, text, reply)?.is_none() {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM bot_drafts WHERE owner=? AND body=?",
            params![thread, text],
        )?;
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod text_tests {
    use super::*;
    use crate::{jobs::End, pages::Cursor, room::Turn};
    #[test]
    fn typed_stops_keep_receipts_partial_replies_and_other_owners_separate()
    -> crate::jobs::JobResult<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("stop.db");
        let mut db = Workspace::open(&path)?;
        let other = Workspace::open(&path)?;
        let a = db.create_bot("Ari")?;
        let b = db.create_bot("B")?;
        let t = db.create_task(a, "Subtask", false)?;
        let current = Thread::Bot(a);
        db.send(a, "original")?;
        let source = db.latest_message(current)?.unwrap();
        let run = db.start_turn(current, Turn::single(a))?;
        let sibling = db.start_turn(Thread::Bot(t), Turn::single(a))?;
        let unrelated = db.start_turn(Thread::Bot(b), Turn::single(b))?;
        let id = Some("idempotent_stop_text");
        let receipt = other
            .accept_direct_text(a, Some(a), "@Ari stop", id, Some(source))?
            .unwrap();
        assert_eq!(receipt["message"]["text"], "@Ari stop");
        assert_eq!(receipt["message"]["sendId"], id.unwrap());
        assert!(db.stop_requested(run.id())?);
        assert!(!db.stop_requested(sibling.id())?);
        assert_eq!(
            receipt,
            other
                .accept_direct_text(a, Some(a), "@Ari stop", id, Some(source))?
                .unwrap()
        );
        assert!(
            other
                .accept_direct_text(a, Some(a), "changed", id, None)?
                .is_none()
        );
        db.end_turn(run, Some(source), End::Stopped, "partial")?;
        assert_eq!(db.recent(a)?, ["original", "@Ari stop", "partial"]);
        let partial = db.latest_message(current)?.unwrap();
        let retry_source: i64 = db.0.query_row(
            "SELECT source FROM cancelled_lines WHERE display=?",
            [partial],
            |r| r.get(0),
        )?;
        assert_eq!(retry_source, source);
        assert!(other.stop_from_draft(a, "@everyone halt", None)?);
        assert!(db.stop_requested(sibling.id())?);
        assert!(!db.stop_requested(unrelated.id())?);
        db.end_turn(sibling, None, End::Stopped, "")?;
        assert!(other.stop_from_draft(a, "@everyone halt", None)?);
        assert!(!other.stop_from_draft(a, "please stop", None)?);
        let p = other.wire_page(current, Cursor::Tail, 20)?.unwrap();
        assert!(
            p["messages"]
                .as_array()
                .unwrap()
                .last()
                .is_some_and(|r| r["kind"] == "activity")
        );
        db.end_turn(unrelated, None, End::Completed, "done")?;
        Ok(())
    }
}
