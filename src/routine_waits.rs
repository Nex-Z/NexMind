use super::*;

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='routine_waits')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    tx.execute_batch("CREATE TABLE IF NOT EXISTS routine_steps(job INTEGER PRIMARY KEY REFERENCES job_runs(id) ON DELETE CASCADE,
        run INTEGER NOT NULL REFERENCES routine_runs(id) ON DELETE CASCADE);
        CREATE INDEX IF NOT EXISTS routine_steps_by_run ON routine_steps(run);
        INSERT OR IGNORE INTO routine_steps SELECT job,id FROM routine_runs WHERE job IS NOT NULL AND NOT EXISTS(SELECT 1 FROM routine_steps s WHERE s.job=routine_runs.job);
        CREATE TABLE IF NOT EXISTS routine_waits(question INTEGER PRIMARY KEY REFERENCES dm_questions(message) ON DELETE CASCADE,
        run INTEGER NOT NULL REFERENCES routine_runs(id) ON DELETE CASCADE,since INTEGER NOT NULL,ended INTEGER);
        CREATE UNIQUE INDEX IF NOT EXISTS routine_wait_active ON routine_waits(run) WHERE ended IS NULL;
        INSERT INTO routine_waits SELECT q.message,r.id,j.finished,NULL FROM routine_runs r JOIN job_runs j ON j.id=r.job
        JOIN inbox_asks a ON NOT a.is_room AND a.thread=r.thread AND a.message=j.dm JOIN dm_questions q ON q.message=j.dm
        WHERE r.status='completed' AND q.state='open';
        UPDATE routine_runs SET status='waiting',finished=NULL,output=NULL WHERE id IN(SELECT run FROM routine_waits);")
}
pub(crate) fn settled(conn: &Connection, job: i64, card: i64) -> Result<()> {
    let linked=conn.execute("INSERT INTO routine_waits(question,run,since) SELECT q.message,r.id,j.finished FROM routine_runs r JOIN job_runs j ON j.id=r.job
        JOIN dm_questions q ON q.message=j.dm JOIN dm_active a ON a.bot=r.thread AND a.id=q.message
        WHERE j.id=? AND j.dm=? AND j.status='completed' AND r.status='completed' AND q.state='open' AND q.copied=0",params![job,card])?;
    if linked > 0 {
        conn.execute(
            "UPDATE routine_runs SET status='waiting',finished=NULL,output=NULL WHERE job=?",
            [job],
        )?;
    }
    Ok(())
}
pub(super) fn post_question(tx: &Transaction, destination: Option<i64>) -> Result<bool> {
    let pending = tx
        .query_row(
            "SELECT w.question,p.destination,m.body FROM routine_waits w
         JOIN routine_reports p ON p.run=w.run JOIN dm_questions q ON q.message=w.question
         JOIN messages m ON m.id=q.message JOIN visible_direct_threads t ON t.id=p.destination
         WHERE w.ended IS NULL AND q.state='open' AND (?1 IS NULL OR t.id=?1)
         AND NOT EXISTS(SELECT 1 FROM routine_question_copies c WHERE c.question=q.message)
         AND NOT EXISTS(SELECT 1 FROM job_runs j WHERE j.finished IS NULL AND
             j.thread=CASE WHEN t.id<0 THEN 'task-'||abs(t.id) ELSE 'bot-'||t.id END)
         ORDER BY w.since,w.question LIMIT 1",
            [destination],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((question, thread, text)) = pending else {
        return Ok(false);
    };
    crate::replies::insert_text(tx, Thread::Bot(thread), &text, None)?;
    let message = tx.last_insert_rowid();
    tx.execute("INSERT INTO assistant_messages VALUES(?)", [message])?;
    tx.execute(
        "INSERT INTO routine_question_copies VALUES(?,?)",
        params![question, message],
    )?;
    crate::direct_reads::incoming(tx, thread, message)?;
    Ok(true)
}
pub(super) fn resume(conn: &Connection, thread: i64, job: i64) -> Result<bool> {
    let data=conn.query_row("SELECT r.id,w.question FROM routine_waits w JOIN routine_runs r ON w.run=r.id JOIN dm_questions q ON q.message=w.question
        WHERE r.thread=?1 AND r.status='waiting' AND w.ended IS NULL AND q.state IN('answered','dismissed') AND EXISTS(
        SELECT 1 FROM dm_active a JOIN messages m ON m.id=a.id WHERE a.bot=?1 AND m.reply_to=w.question AND NOT EXISTS(SELECT 1 FROM assistant_messages a WHERE a.message=m.id))",
        [thread],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).optional()?;
    let Some((run, question)) = data else {
        return Ok(false);
    };
    conn.execute("UPDATE routine_waits SET ended=max(since,(SELECT started FROM job_runs WHERE id=?)) WHERE question=?",params![job,question])?;
    conn.execute(
        "UPDATE routine_runs SET job=?,status='running' WHERE id=?",
        params![job, run],
    )?;
    Ok(true)
}
pub(super) fn end_wait(conn: &Connection, id: i64, now: i64) -> Result<()> {
    conn.execute("UPDATE dm_questions SET state='dismissed' WHERE state='open' AND message IN(SELECT question FROM routine_waits WHERE run=? AND ended IS NULL)",[id])?;
    conn.execute(
        "UPDATE routine_waits SET ended=max(since,?2) WHERE run=?1 AND ended IS NULL",
        params![id, now],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{End, QueueClaim, RunningTurn};
    fn admit(
        db: &mut Workspace,
        t: Thread,
    ) -> std::result::Result<RunningTurn, Box<dyn std::error::Error + Send + Sync>> {
        match db.claim_service_queue(t)? {
            QueueClaim::Started(job) => Ok(job),
            _ => Err("no queued step".into()),
        }
    }
    #[test]
    fn abandoned_goal_explains_failure_in_task_and_history() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("abandoned.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Reader")?;
        db.save_routine(
            None,
            RoutinePatch {
                name: Some("Review".into()),
                prompt: Some("Check".into()),
                bot_id: Some(bot.to_string()),
                target: Some("room-goal".into()),
                schedule: Some(Schedule::Once { at: 100_000 }),
                ..Default::default()
            },
            0,
        )?;
        let run = db.run_routine(1, 1)?;
        let thread = Thread::from_wire(run["threadId"].as_str().unwrap()).unwrap();
        let job = admit(&mut db, thread)?;
        let observer = Workspace::open(&path)?;
        assert!(observer.turn_running(thread)?);
        drop(job);
        drop(db);
        assert!(!observer.turn_running(thread)?);
        drop(observer);
        let db = Workspace::open(&path)?;
        let history = &db.routines()?["runs"][0];
        assert_eq!(history["status"], "failed");
        assert_eq!(history["error"], "目标完成前，负责执行的进程已退出。");
        let execution = db
            .direct_tasks()?
            .into_iter()
            .find(|t| Thread::Bot(t.id) == thread)
            .unwrap()
            .execution
            .unwrap();
        assert_eq!(execution.solo_goal_status.as_deref(), Some("failed"));
        assert_eq!(execution.goal_detail.as_deref(), history["error"].as_str());
        Ok(())
    }
    #[test]
    fn stopping_between_goal_steps_removes_only_the_queued_continuation()
    -> crate::jobs::JobResult<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("stop.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Reader")?;
        db.save_routine(
            None,
            RoutinePatch {
                target: Some("room-goal".into()),
                bot_id: Some(bot.to_string()),
                name: Some("Read".into()),
                prompt: Some("Read the file".into()),
                schedule: Some(Schedule::Once { at: 100_000 }),
                ..Default::default()
            },
            0,
        )?;
        let first = db.run_routine(1, 1)?;
        let thread = Thread::from_wire(first["threadId"].as_str().unwrap()).unwrap();
        let step = admit(&mut db, thread)?;
        db.end_turn(step,db.latest_message(thread)?,End::Completed,
            r#"Checking.<openmaus-goal>{"status":"continue","next":"Reader","instruction":"Check again"}</openmaus-goal>"#)?;
        let task = db
            .direct_tasks()?
            .into_iter()
            .find(|t| Thread::Bot(t.id) == thread)
            .unwrap();
        let execution = task.execution.unwrap();
        assert_eq!(execution.solo_goal_status.as_deref(), Some("queued"));
        assert_eq!(
            db.cancel_routine_run(execution.run_id, 3)?["goalStatus"],
            "stopped"
        );
        drop(db);
        let mut db = Workspace::open(&path)?;
        assert!(matches!(db.claim_service_queue(thread)?, QueueClaim::Empty));
        assert_eq!(db.routines()?["runs"][0]["goalStatus"], "stopped");
        assert_eq!(
            db.0.query_row(
                "SELECT count(*) FROM routine_steps WHERE run=?",
                [execution.run_id],
                |r| r.get::<_, i64>(0)
            )?,
            1
        );
        let next = db.run_routine(1, 4)?;
        let active = Thread::from_wire(next["threadId"].as_str().unwrap()).unwrap();
        let job = admit(&mut db, active)?;
        let last_message = db.latest_message(active)?;
        db.cancel_routine_run(next["id"].as_str().unwrap().parse()?, 5)?;
        db.end_turn(job, db.latest_message(active)?, End::Completed,
            r#"Late reply.<openmaus-goal>{"status":"continue","next":"Reader","instruction":"Too late"}</openmaus-goal>"#)?;
        assert!(matches!(db.claim_service_queue(active)?, QueueClaim::Empty));
        assert_eq!(db.latest_message(active)?, last_message);
        assert_eq!(db.routines()?["runs"][0]["goalStatus"], "stopped");
        Ok(())
    }

    #[test]
    fn solo_continuations_survive_reopen_and_stop_at_both_limits() -> crate::jobs::JobResult<()> {
        for repeated in [true, false] {
            let temp = tempfile::tempdir()?;
            let path = temp.path().join("steps.db");
            let mut db = Workspace::open(&path)?;
            let bot = db.create_bot("Reader")?;
            db.save_routine(
                None,
                RoutinePatch {
                    name: Some("Review".into()),
                    prompt: Some("Check".into()),
                    bot_id: Some(bot.to_string()),
                    target: Some("room-goal".into()),
                    schedule: Some(Schedule::Once { at: 100_000 }),
                    ..Default::default()
                },
                0,
            )?;
            let first = db.run_routine(1, 1)?;
            let thread = Thread::from_wire(first["threadId"].as_str().unwrap()).unwrap();
            let limit = if repeated { 3 } else { 13 };
            let mut anchor = None;
            for step in 1..=limit {
                let job = admit(&mut db, thread)?;
                if step == 1 {
                    anchor = db.latest_message(thread)?;
                    assert!(anchor.is_some());
                }
                let instruction = if repeated {
                    "Review again".into()
                } else {
                    format!("Review item {step}")
                };
                let decision =
                    json!({"status":"continue","next":"@Reader","instruction":instruction});
                db.end_turn(
                    job,
                    db.latest_message(thread)?,
                    End::Completed,
                    &format!("Checking.\n<openmaus-goal>{decision}</openmaus-goal>"),
                )?;
                if step == 1 && repeated {
                    db.0.execute("DROP TABLE solo_goal_anchors", [])?;
                }
                drop(db);
                db = Workspace::open(&path)?;
                let run = &db.routines()?["runs"][0];
                assert_eq!(run["id"], first["id"]);
                assert_eq!(run["threadId"], first["threadId"]);
                let task = db
                    .direct_tasks()?
                    .into_iter()
                    .find(|t| Thread::Bot(t.id) == thread)
                    .unwrap();
                let execution = task.execution.unwrap();
                assert_eq!(execution.goal_anchor, anchor);
                assert_eq!(execution.finished_goal_turns, step);
                if step < limit {
                    assert_eq!(execution.goal_detail, None);
                    assert_eq!(run["status"], "queued");
                } else {
                    let detail = execution.goal_detail.as_deref().unwrap();
                    assert!(detail.contains(if repeated { "three times" } else { "13-turn" }));
                    assert_eq!(run["status"], "failed");
                    assert_eq!(
                        execution.solo_goal_status.as_deref(),
                        run["goalStatus"].as_str()
                    );
                    assert_eq!(
                        run["goalStatus"],
                        if repeated { "blocked" } else { "limit-reached" }
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn solo_goal_answer_resumes_after_restart() -> crate::jobs::JobResult<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("goal.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Reader")?;
        db.save_routine(
            None,
            RoutinePatch {
                name: Some("Review".into()),
                prompt: Some("Check".into()),
                bot_id: Some(bot.to_string()),
                target: Some("room-goal".into()),
                schedule: Some(Schedule::Once { at: 100_000 }),
                ..Default::default()
            },
            0,
        )?;
        let run = db.run_routine(1, 1)?;
        let t = Thread::from_wire(run["threadId"].as_str().unwrap()).unwrap();
        let job = admit(&mut db, t)?;
        db.end_turn(
            job,
            db.latest_message(t)?,
            End::Completed,
            r#"<openmaus-goal>{"status":"needs-input","detail":"Which file?"}</openmaus-goal>"#,
        )?;
        drop(db);
        let mut db = Workspace::open(&path)?;
        let waiting = &db.routines()?["runs"][0];
        assert_eq!(waiting["goalStatus"], "needs-input");
        assert_eq!(waiting["attention"], "Which file?");
        let task = db
            .direct_tasks()?
            .into_iter()
            .find(|task| Thread::Bot(task.id) == t)
            .unwrap();
        assert_eq!(
            task.execution.unwrap().goal_detail.as_deref(),
            Some("Which file?")
        );
        assert!(waiting["finishedAt"].is_null());
        let card = db.inbox_asks()?.pop().unwrap();
        assert_eq!(
            db.answer_via_service(t, &card.request, "README")?["queued"],
            true
        );
        let job = admit(&mut db, t)?;
        db.end_turn(job, db.latest_message(t)?, End::Completed,
            r#"Reviewed.<openmaus-goal>{"status":"completed","detail":"Review complete"}</openmaus-goal>"#)?;
        let result = &db.routines()?["runs"][0];
        assert_eq!(result["id"], run["id"]);
        assert_eq!(result["goalStatus"], "completed");
        assert_eq!(result["output"], "Review complete");
        let Thread::Bot(task_id) = t else {
            unreachable!()
        };
        let original = db
            .direct_tasks()?
            .into_iter()
            .find(|task| task.id == task_id)
            .and_then(|task| task.execution?.goal_anchor)
            .unwrap();
        let edited = db.edit_bot_text(task_id, original, "Review another file")?;
        assert!(
            db.history(t, None)?
                .messages
                .iter()
                .all(|message| message.id != original)
        );
        drop(db);
        let mut db = Workspace::open(&path)?;
        assert!(db.on_active_path(t, edited)?);
        db.switch_version(task_id, original)?;
        assert!(
            db.history(t, None)?
                .messages
                .iter()
                .any(|message| message.id == original)
        );
        assert!(!db.on_active_path(t, edited)?);
        let second = db.run_routine(1, 3)?;
        let thread = Thread::from_wire(second["threadId"].as_str().unwrap()).unwrap();
        let job = admit(&mut db, thread)?;
        db.end_turn(
            job,
            db.latest_message(thread)?,
            End::Completed,
            "Reviewed without a decision.",
        )?;
        let history = db.routines()?;
        let blocked = history["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == second["id"])
            .unwrap();
        assert_eq!(blocked["status"], "failed");
        assert_eq!(blocked["goalStatus"], "blocked");
        assert_eq!(
            blocked["error"],
            "Reader did not provide a valid next-step decision."
        );
        assert!(blocked["output"].is_null());
        Ok(())
    }

    #[test]
    fn answers_resume_the_same_execution_and_pause_clears_only_its_open_card()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("waits.db"))?;
        let now = chrono::Utc::now().timestamp_millis();
        let bot = db.create_bot("Writer")?;
        db.save_routine(
            None,
            RoutinePatch {
                name: Some("Dispatch".into()),
                prompt: Some("Ask for a code".into()),
                bot_id: Some(bot.to_string()),
                schedule: Some(Schedule::Interval(IntervalPattern {
                    anchor_at: now + 60000,
                    every_minutes: 5,
                    ..Default::default()
                })),
                ..Default::default()
            },
            now,
        )?;
        let first = db.run_routine(1, now)?;
        let t = Thread::from_wire(first["threadId"].as_str().unwrap()).unwrap();
        let job = admit(&mut db, t)?;
        db.end_turn(
            job,
            db.latest_message(t)?,
            End::Completed,
            "NEEDS INPUT: Which code? Default: SAGE",
        )?;
        let waiting = &db.routines()?["runs"][0];
        assert_eq!(waiting["status"], "waiting");
        assert!(waiting["finishedAt"].is_null());
        let card = db.inbox_asks()?.pop().unwrap();
        db.routine_tick(now)?;
        assert!(
            db.direct_tasks()?
                .iter()
                .find(|t| t.id == bot)
                .unwrap()
                .unread
        );
        db.direct_read(bot, Some(bot), crate::direct_reads::ReadAction::Read, None)?;
        drop(db);
        let mut db = Workspace::open(&dir.path().join("waits.db"))?;
        db.routine_tick(now)?;
        assert!(
            !db.direct_tasks()?
                .iter()
                .find(|t| t.id == bot)
                .unwrap()
                .unread
        );
        let main = Thread::Bot(bot);
        let copies = db.wire_page(main, crate::pages::Cursor::Tail, 20)?.unwrap();
        let copies: Vec<_> = copies["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["card"]["requestId"] == card.request)
            .collect();
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0]["automation"]["needsYou"], true);
        assert_eq!(copies[0]["automation"]["executionThreadId"], t.wire_id());
        assert!(copies[0]["automation"]["copyOf"].is_string());
        assert_eq!(
            db.answer_question(main, &card.request, "JADE")?["queued"],
            true
        );
        assert!(
            db.answer_question(main, &card.request, "JADE")?
                .get("queued")
                .is_none()
        );
        assert_eq!(
            db.answer_via_service(t, &card.request, "OTHER")?["outcome"],
            "unavailable"
        );
        let page = db.wire_page(main, crate::pages::Cursor::Tail, 20)?.unwrap();
        assert!(
            page["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["card"]["answeredText"] == "JADE")
        );
        let next = admit(&mut db, t)?;
        assert_eq!(db.routines()?["runs"][0]["status"], "running");
        db.end_turn(
            next,
            db.latest_message(t)?,
            End::Completed,
            "JADE dispatched",
        )?;
        let result = &db.routines()?["runs"][0];
        assert_eq!(result["id"], first["id"]);
        assert_eq!(result["output"], "JADE dispatched");
        assert!(result["waitedMs"].as_i64().unwrap() >= 0);
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM routine_steps WHERE run=1", [], |r| {
                r.get::<_, i64>(0)
            })?,
            2
        );
        let second = db.run_routine(1, now + 20)?;
        let other = Thread::from_wire(second["threadId"].as_str().unwrap()).unwrap();
        let job = admit(&mut db, other)?;
        db.end_turn(
            job,
            db.latest_message(other)?,
            End::Completed,
            "NEEDS INPUT: Which size?",
        )?;
        db.save_routine(
            Some(1),
            RoutinePatch {
                enabled: Some(false),
                ..Default::default()
            },
            now + 30,
        )?;
        assert!(db.inbox_asks()?.is_empty());
        assert_eq!(db.routines()?["runs"][0]["status"], "cancelled");
        Ok(())
    }
}
