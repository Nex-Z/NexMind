use super::*;
#[derive(Default, Deserialize)]
pub struct HistoryFilter {
    pub thread: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub since: Option<String>,
    pub history: Option<String>,
}
fn time(v: Option<&str>) -> Option<f64> {
    v?.parse::<f64>().ok().filter(|n| n.is_finite())
}

pub(super) fn cancel_pending(conn: &Connection, definition: i64, deleted: bool) -> Result<()> {
    let waiting_reason = if deleted {
        "The routine was deleted while this run waited for you"
    } else {
        "The routine was paused while this run waited for you"
    };
    conn.execute("INSERT OR IGNORE INTO routine_cancellation_reasons(run,reason)
        SELECT id,CASE status WHEN 'waiting' THEN ?2 ELSE 'The routine was paused before this run started' END
        FROM routine_runs WHERE routine=?1 AND (status='waiting' OR (status='queued' AND NOT ?3))",
        params![definition, waiting_reason, deleted])?;
    conn.execute("DELETE FROM room_service_plans WHERE thread IN
        (SELECT g.task FROM routine_goal_runs g JOIN routine_runs r ON r.id=g.run WHERE r.routine=? AND r.status='queued')", [definition])?;
    conn.execute("UPDATE routine_runs SET status='cancelled',finished=CAST(unixepoch('subsec')*1000 AS INTEGER)
        WHERE routine=? AND status='queued' AND id IN (SELECT run FROM routine_goal_runs)", [definition])?;
    // The queue deletion trigger settles a not-yet-admitted execution. An already running turn keeps its own lifetime.
    conn.execute("DELETE FROM bot_queue WHERE id IN(SELECT s.line FROM routine_runs r JOIN direct_sends s ON s.thread=r.thread AND s.send_id='routine_run_'||r.id
        WHERE r.routine=? AND r.status='queued' AND s.line IS NOT NULL)",[definition])?;
    let waiting = conn
        .prepare_cached("SELECT id FROM routine_runs WHERE routine=? AND status='waiting'")?
        .query_map([definition], |r| r.get(0))?
        .collect::<Result<Vec<i64>>>()?;
    let now = chrono::Utc::now().timestamp_millis();
    for id in waiting {
        waits::end_wait(conn, id, now)?;
        conn.execute(
            "UPDATE routine_runs SET status='cancelled',finished=? WHERE id=?",
            params![now, id],
        )?;
    }
    Ok(())
}
pub(super) fn remove(tx: &Transaction, id: i64) -> Result<()> {
    if tx.execute("INSERT OR IGNORE INTO removed_routines SELECT id FROM routines WHERE id=? AND bot IN(SELECT id FROM visible_bots)",[id])?==0{return Err(rusqlite::Error::QueryReturnedNoRows);}
    tx.execute(
        "UPDATE routines SET enabled=0,next_at=NULL WHERE id=?",
        [id],
    )?;
    tx.execute("UPDATE routine_runs SET seen=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE routine=? AND status IN ('failed','missed') AND seen IS NULL",[id])?;
    cancel_pending(tx, id, true)?;
    Ok(())
}
impl Workspace {
    pub fn remove_routine(&self, id: i64) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        remove(&tx, id)?;
        tx.commit()
    }
    pub fn cancel_routine_run(&self, id: i64, now: i64) -> Result<Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let (thread, job) = tx.query_row(
            "SELECT r.thread,g.task,r.job FROM routine_runs r LEFT JOIN routine_goal_runs g ON g.run=r.id
             WHERE r.id=? AND r.status IN('queued','running','waiting') AND r.bot IN(SELECT id FROM visible_bots)",
            [id], |r| {
                let thread = match r.get::<_, Option<i64>>(1)? {
                    Some(task) => Some(Thread::Channel(task)),
                    None => r.get::<_,Option<i64>>(0)?.map(Thread::Bot),
                };
                Ok((thread, r.get::<_, Option<i64>>(2)?))
            })?;
        if let Some(Thread::Channel(task)) = thread {
            tx.execute("DELETE FROM room_service_plans WHERE thread=?", [task])?;
        }
        if let (Some(job), Some(thread)) = (job, thread) {
            self.stop_run(thread, job)?;
        } else if let Some(Thread::Bot(thread)) = thread {
            tx.execute("DELETE FROM bot_queue WHERE id=(SELECT line FROM direct_sends WHERE thread=? AND send_id=?)",params![thread,format!("routine_run_{id}")])?;
        }
        tx.execute(
            "UPDATE routine_runs SET status='cancelled',finished=? WHERE id=?",
            params![now, id],
        )?;
        waits::end_wait(&tx, id, now)?;
        let row = tx.query_row(&format!("{RUN} WHERE id=?"), [id], run_wire)?;
        tx.commit()?;
        Ok(row)
    }
    pub fn see_routine_problems(&self, now: i64) -> Result<Vec<Value>> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let ids=tx.prepare_cached("SELECT id FROM routine_runs WHERE seen IS NULL AND status IN('failed','missed') AND bot IN(SELECT id FROM visible_bots)")?
            .query_map([],|r|r.get(0))?.collect::<Result<Vec<i64>>>()?;
        let mut rows = Vec::new();
        for id in ids {
            rows.push(self.mark_routine_seen(id, now)?);
        }
        tx.commit()?;
        Ok(rows)
    }
    pub fn routine_history(&self, filter: HistoryFilter) -> Result<Value> {
        let tx = self.0.unchecked_transaction()?;
        let visible = "bot IN(SELECT id FROM visible_bots)";
        let mut params = Vec::<rusqlite::types::Value>::new();
        let query = if let Some(raw) = filter.thread.filter(|v| !v.is_empty()) {
            let (condition, id) = match Thread::from_wire(&raw) {
                Some(Thread::Bot(t)) => ("thread=?", Some(t)),
                Some(Thread::Channel(t)) => (
                    "id IN (SELECT run FROM routine_goal_runs WHERE task=?)",
                    Some(t),
                ),
                None => ("thread=?", None),
            };
            params.push(id.into());
            format!("{RUN} WHERE {visible} AND {condition}")
        } else if let Some(since) = time(filter.since.as_deref()) {
            params.push(since.into());
            format!("WITH ranked AS(SELECT r.*,row_number() OVER(PARTITION BY routine ORDER BY scheduled DESC,id DESC) AS position FROM ({RUN} WHERE {visible}) r),
                windowed AS(SELECT *,min(CASE WHEN status='completed' THEN position END) OVER(PARTITION BY routine) AS first_success FROM ranked)
                SELECT * FROM windowed WHERE scheduled>=? OR position<=5 OR first_success IS NULL OR position<=first_success OR status IN('queued','running','waiting') OR (status IN('missed','failed') AND seen IS NULL)")
        } else {
            params.push(time(filter.from.as_deref()).into());
            params.push(time(filter.to.as_deref()).into());
            format!(
                "{RUN} WHERE {visible} AND (?1 IS NULL OR scheduled>=?1) AND (?2 IS NULL OR scheduled<=?2)"
            )
        };
        let runs = tx
            .prepare(&format!("{query} ORDER BY scheduled DESC,id DESC"))?
            .query_map(rusqlite::params_from_iter(params), run_wire)?
            .collect::<Result<Vec<_>>>()?;
        let defs = self.routine_defs()?;
        let mut result = json!({"routines":defs,"runs":runs});
        if let Some(id) = filter.history.and_then(|v| v.parse::<i64>().ok())
            && defs.iter().any(|v| v["id"] == id.to_string())
        {
            let mut stmt = tx.prepare_cached(&format!(
                "{RUN} WHERE routine=? AND trigger='schedule' ORDER BY scheduled DESC,id DESC"
            ))?;
            let occurrences=stmt.query_map([id],|r|{
                let row=run_wire(r)?;
                let attempts=i64::from(!row["startedAt"].is_null());
                let status=row["status"].as_str().unwrap_or_default();
                let state=match status {"completed"=>"ran","cancelled"=>"skipped",other=>other};
                let mut item=json!({"dueAt":row["scheduledFor"],"state":state,"attempts":attempts,"madeAt":row["createdAt"],"runIds":[row["id"]]});
                for (from,to) in [("startedAt","startedAt"),("finishedAt","endedAt")]{if !row[from].is_null(){item[to]=row[from].clone();}}
                if row["skippedCount"].as_i64().unwrap_or(0)>0{item["count"]=row["skippedCount"].clone();}
                Ok(item)
            })?.collect::<Result<Vec<_>>>()?;
            result["occurrences"] = json!(occurrences);
        }
        tx.commit()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{End, QueueClaim};
    fn q(from: Option<i64>) -> HistoryFilter {
        HistoryFilter {
            from: from.map(|n| n.to_string()),
            ..Default::default()
        }
    }
    #[test]
    fn cancelled_work_and_deleted_schedules_keep_queryable_history()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("history.db"))?;
        let bot = db.create_bot("Review")?;
        let now = 1_700_000_000_000;
        db.save_routine(
            None,
            RoutinePatch {
                bot_id: Some(bot.to_string()),
                name: Some("Report".into()),
                prompt: Some("Write".into()),
                schedule: Some(Schedule::Once { at: now + 1 }),
                ..Default::default()
            },
            now,
        )?;
        let a = db.run_routine(1, now)?;
        assert_eq!(db.cancel_routine_run(1, now + 1)?["status"], "cancelled");
        assert!(db.cancel_routine_run(1, now + 1).is_err());
        let b = db.run_routine(1, now + 2)?;
        let t = Thread::from_wire(b["threadId"].as_str().unwrap()).unwrap();
        let QueueClaim::Started(job) = db.claim_service_queue(t)? else {
            panic!("missing run")
        };
        assert_eq!(db.cancel_routine_run(2, now + 3)?["status"], "cancelled");
        assert!(db.stop_requested(job.id())?);
        db.end_turn(job, None, End::Completed, "late completion")?;
        db.dispatch_routine(now + CATCH_UP + 2)?;
        let grouped = db.routine_history(HistoryFilter {
            history: Some("1".into()),
            ..q(None)
        })?;
        assert_eq!(grouped["occurrences"][0]["state"], "missed");
        assert_eq!(db.see_routine_problems(now + 5)?.len(), 1);
        assert!(db.see_routine_problems(now + 6)?.is_empty());
        let by_thread = db.routine_history(HistoryFilter {
            thread: a["threadId"].as_str().map(str::to_owned),
            ..q(None)
        })?;
        assert_eq!(by_thread["runs"].as_array().unwrap().len(), 1);
        assert!(
            db.routine_history(q(Some(now + 300)))?["runs"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let c = db.run_routine(1, now + 10)?;
        db.remove_routine(1)?;
        assert!(db.pending_api_threads()?.is_empty());
        assert!(db.run_routine(1, now + 12).is_err());
        let saved = db.routine_history(HistoryFilter {
            since: Some((now + 20).to_string()),
            ..q(None)
        })?;
        assert!(saved["routines"].as_array().unwrap().is_empty());
        assert!(
            saved["runs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["id"] == c["id"] && r["routineId"] == "1" && r["status"] == "cancelled")
        );
        Ok(())
    }
}
