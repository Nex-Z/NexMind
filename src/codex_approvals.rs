use crate::{Workspace, history::Thread};
use rusqlite::{Result, Transaction, params};

pub(super) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS codex_approvals(
        request TEXT PRIMARY KEY, run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,
        rpc_id TEXT NOT NULL, command TEXT NOT NULL, expires INTEGER NOT NULL,
        decision TEXT CHECK(decision IN ('allow','deny')), UNIQUE(run,rpc_id));
        CREATE INDEX IF NOT EXISTS codex_approvals_run ON codex_approvals(run);",
    )
}

pub(super) async fn register(
    run: &crate::person_messages::ToolRun,
    rpc_id: String,
    command: String,
) -> std::result::Result<String, String> {
    let run = run.clone();
    tokio::task::spawn_blocking(move || -> rusqlite::Result<String> {
        let db = rusqlite::Connection::open_with_flags(
            run.path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        )?;
        let key = uuid::Uuid::new_v4().to_string();
        let changed = db.execute(
            "INSERT INTO codex_approvals(request,run,rpc_id,command,expires)
            SELECT ?,id,?,?,unixepoch()+900 FROM job_runs WHERE id=? AND finished IS NULL
            AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=job_runs.id)",
            params![key, rpc_id, command, run.run],
        )?;
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(key)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

pub(super) async fn resolved(
    run: &crate::person_messages::ToolRun,
) -> std::result::Result<Vec<(String, bool)>, String> {
    let run = run.clone();
    tokio::task::spawn_blocking(move || -> rusqlite::Result<Vec<(String,bool)>> {
        let db=rusqlite::Connection::open_with_flags(run.path,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut stmt=db.prepare("SELECT a.request,coalesce(a.decision='allow' AND j.finished IS NULL AND s.run IS NULL,0)
            FROM codex_approvals a JOIN job_runs j ON j.id=a.run LEFT JOIN run_stops s ON s.run=j.id
            WHERE a.run=? AND (a.decision IS NOT NULL OR a.expires<=unixepoch() OR j.finished IS NOT NULL OR s.run IS NOT NULL)")?;
        stmt.query_map([run.run],|r|Ok((r.get(0)?,r.get(1)?)))?.collect()
    }).await.map_err(|e|e.to_string())?.map_err(|e|e.to_string())
}
impl Workspace {
    pub fn pending_codex_commands(&self, thread: Thread) -> Result<Vec<(String, String)>> {
        Ok(self
            .pending_codex_command_snapshot(thread)?
            .into_iter()
            .map(|(key, command, _)| (key, command))
            .collect())
    }
    pub fn pending_codex_command_snapshot(
        &self,
        thread: Thread,
    ) -> Result<Vec<(String, String, i64)>> {
        let mut query = self.0.prepare_cached(
            "SELECT a.request,a.command,a.expires FROM job_runs j
            JOIN codex_approvals a ON a.run=j.id WHERE j.thread=? AND j.finished IS NULL
            AND a.decision IS NULL AND a.expires>unixepoch()
            AND NOT EXISTS(SELECT 1 FROM run_stops s WHERE s.run=j.id) ORDER BY a.rowid",
        )?;
        query
            .query_map([thread.wire_id()], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect()
    }
    pub fn decide_codex_approval(
        &self,
        thread: Thread,
        request: &str,
        allow: bool,
    ) -> Result<bool> {
        Ok(self.0.execute("UPDATE codex_approvals SET decision=? WHERE request=? AND decision IS NULL
            AND expires>unixepoch() AND run IN (SELECT id FROM job_runs WHERE thread=? AND finished IS NULL)
            AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=codex_approvals.run)",
            params![if allow {"allow"} else {"deny"},request,thread.wire_id()])? == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::Turn;

    #[test]
    fn separate_connections_racing_to_decide_keep_the_winning_decision_after_reopen()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.sqlite3");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let thread = Thread::Bot(bot);
        let job = db.start_turn(thread, Turn::single(bot))?;
        db.0.execute(
            "INSERT INTO codex_approvals VALUES('race',?,'1','echo test',unixepoch()+900,NULL)",
            [job.id],
        )?;
        let barrier = std::sync::Barrier::new(2);
        let outcomes = std::thread::scope(|scope| -> rusqlite::Result<_> {
            let second = Workspace::open(&path)?;
            let barrier_ref = &barrier;
            let allow = scope.spawn(move || {
                barrier_ref.wait();
                second.decide_codex_approval(thread, "race", true)
            });
            barrier.wait();
            let deny = db.decide_codex_approval(thread, "race", false)?;
            Ok((allow.join().unwrap()?, deny))
        })?;
        assert_ne!(outcomes.0, outcomes.1);
        drop(db);
        let reopened = Workspace::open(&path)?;
        let saved: String = reopened.0.query_row(
            "SELECT decision FROM codex_approvals WHERE request='race'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(saved, if outcomes.0 { "allow" } else { "deny" });
        assert!(reopened.pending_codex_commands(thread)?.is_empty());
        Ok(())
    }
    #[test]
    fn only_the_live_owner_can_decide_once()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Workspace::open(&dir.path().join("workspace.sqlite3"))?;
        let bot = db.create_bot("Writer")?;
        let other = db.create_bot("Review")?;
        let thread = Thread::Bot(bot);
        let job = db.start_turn(thread, Turn::single(bot))?;
        for (key, seconds) in [("active", 900), ("expired", -1), ("stopping", 900)] {
            db.0.execute("INSERT INTO codex_approvals(request,run,rpc_id,command,expires) VALUES(?1,?2,?1,'demo',unixepoch()+?3)",params![key,job.id,seconds])?;
        }
        assert_eq!(db.pending_codex_commands(thread)?.len(), 2);
        assert!(db.pending_codex_commands(Thread::Bot(other))?.is_empty());
        assert!(!db.decide_codex_approval(Thread::Bot(other), "active", true)?);
        assert!(!db.decide_codex_approval(thread, "expired", true)?);
        assert!(db.decide_codex_approval(thread, "active", false)?);
        assert!(!db.decide_codex_approval(thread, "active", true)?);
        db.0.execute("INSERT INTO run_stops(run) VALUES(?)", [job.id])?;
        assert!(!db.decide_codex_approval(thread, "stopping", true)?);
        assert!(db.pending_codex_commands(thread)?.is_empty());
        Ok(())
    }
}
