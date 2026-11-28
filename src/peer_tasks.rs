use crate::{Workspace, history::Thread};
use rusqlite::{Connection, OptionalExtension, Result, Transaction, params};
use serde_json::{Value, json};

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS peer_jobs(
        id INTEGER PRIMARY KEY AUTOINCREMENT,caller INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,call_id TEXT NOT NULL,
        origin INTEGER NOT NULL REFERENCES direct_threads(id) ON DELETE CASCADE,recipient INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
        target INTEGER NOT NULL REFERENCES direct_threads(id) ON DELETE CASCADE, resume INTEGER NOT NULL,
        job INTEGER UNIQUE REFERENCES job_runs(id) ON DELETE SET NULL,status TEXT NOT NULL DEFAULT 'queued',
        assignment TEXT NOT NULL,UNIQUE(caller,call_id,recipient));
        CREATE TABLE IF NOT EXISTS peer_deliveries(
         assignment INTEGER NOT NULL REFERENCES peer_jobs(id) ON DELETE CASCADE,kind TEXT NOT NULL CHECK(kind IN ('task','result')),
         line INTEGER UNIQUE REFERENCES bot_queue(id) ON DELETE SET NULL,message INTEGER UNIQUE REFERENCES messages(id) ON DELETE CASCADE,PRIMARY KEY(assignment,kind));
        CREATE INDEX IF NOT EXISTS peer_jobs_pending ON peer_jobs(target,status);
        CREATE TABLE IF NOT EXISTS peer_thread_openers(
          target INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,
          sender INTEGER NOT NULL,name TEXT NOT NULL,origin INTEGER NOT NULL,
          standing INTEGER NOT NULL,at INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS peer_jobs_by_target ON peer_jobs(target,id);
        CREATE INDEX IF NOT EXISTS peer_jobs_by_origin ON peer_jobs(origin,id);
        CREATE VIEW IF NOT EXISTS waiting_peer_origins AS SELECT DISTINCT origin FROM peer_jobs WHERE resume=1 AND status IN ('queued','running');")
}

pub(crate) fn schemas() -> [Value; 2] {
    [
        json!({"type":"function","function":{"name":"list_bots","description":"List the local teammates this bot can contact.","parameters":{"type":"object","properties":{}}}}),
        json!({"type":"function","function":{"name":"coordinate_bots","description":"Give a concrete task to 1–4 local teammates, then finish this turn. Their results come back to this conversation. Use thread new for a separate task.","parameters":{"type":"object","required":["bot_ids","message"],"properties":{"bot_ids":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":4},"message":{"type":"string"},"title":{"type":"string"},"thread":{"type":"string","description":"standing, new, or a task threadId previously opened by this bot on the recipient"},"reply":{"type":"string","enum":["resume","none"]}}}}}),
    ]
}
fn queue(tx: &Transaction, thread: i64, id: i64, kind: &str, text: &str) -> Result<()> {
    let line = crate::queue::enqueue(tx, Thread::Bot(thread), text, None, &[])?;
    tx.execute(
        "INSERT INTO direct_sends(thread,line) VALUES(?,?)",
        params![thread, line],
    )?;
    tx.execute(
        "INSERT INTO peer_deliveries(assignment,kind,line) VALUES(?,?,?)",
        params![id, kind, line],
    )?;
    Ok(())
}
impl Workspace {
    pub(crate) fn coordinate(
        &mut self,
        run: i64,
        call: &str,
        name: &str,
        args: Value,
    ) -> Result<String> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let Some((sender,wire))=tx.query_row("SELECT j.bot,j.thread FROM job_runs j JOIN person_started_turns p ON p.run=j.id WHERE j.id=? AND j.finished IS NULL AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=j.id)",[run],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()? else{return Ok("This turn cannot delegate work.".into())};
        let Some(Thread::Bot(origin)) = Thread::from_wire(&wire) else {
            return Ok("Use a local private conversation for this assignment.".into());
        };
        if name == "list_bots" {
            let rows = tx
                .prepare_cached(
                    "SELECT id,name FROM visible_bots WHERE id<>? ORDER BY id LIMIT 500",
                )?
                .query_map([sender], |r| {
                    Ok(json!({"id":r.get::<_,i64>(0)?.to_string(),"name":r.get::<_,String>(1)?}))
                })?
                .collect::<Result<Vec<_>>>()?;
            return Ok(json!(rows).to_string());
        }
        let message = args["message"].as_str().unwrap_or("").trim();
        if message.is_empty() || message.encode_utf16().count() > 16000 {
            return Ok("Provide a concrete assignment of at most 16000 characters.".into());
        }
        let Some(ids) = args["bot_ids"]
            .as_array()
            .filter(|list| (1..=4).contains(&list.len()))
        else {
            return Ok("Choose 1–4 teammate ids from list_bots.".into());
        };
        let Some(mode) = args
            .get("thread")
            .map_or(Some("standing"), Value::as_str)
            .filter(|v| {
                matches!(*v, "new" | "standing")
                    || matches!(Thread::from_wire(v),Some(Thread::Bot(id)) if id<0)
            })
        else {
            return Ok("Unsupported target thread.".into());
        };
        let Some(reply) = args
            .get("reply")
            .map_or(Some("resume"), Value::as_str)
            .filter(|v| matches!(*v, "resume" | "none"))
        else {
            return Ok("Choose resume or none.".into());
        };
        let mut receipts = Vec::new();
        for item in ids {
            let Some(to) = item
                .as_str()
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|id| *id != sender)
            else {
                return Ok("Unknown teammate id or self target.".into());
            };
            let existing = tx
                .query_row(
                    "SELECT id,target FROM peer_jobs WHERE caller=? AND call_id=? AND recipient=?",
                    params![run, call, to],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
                )
                .optional()?;
            let (id, target) = if let Some(record) = existing {
                record
            } else {
                let available = tx
                    .query_row("SELECT 1 FROM visible_bots WHERE id=?", [to], |_| Ok(()))
                    .optional()?;
                if available.is_none() {
                    return Ok("That teammate is unavailable.".into());
                };
                let existing_thread = match mode {
                    "new" => None,
                    "standing" => tx.query_row(
                        "SELECT p.target FROM peer_jobs p JOIN visible_direct_threads d ON d.id=p.target
                         LEFT JOIN task_flags f ON f.thread=d.id
                         LEFT JOIN peer_thread_openers o ON o.target=d.id
                         WHERE coalesce(o.standing,1)=1 AND p.id=(SELECT min(first.id) FROM peer_jobs first WHERE first.target=d.id)
                           AND p.origin=? AND p.recipient=? AND f.archived IS NULL ORDER BY d.id LIMIT 1",
                        params![origin,to],|r|r.get::<_,i64>(0)).optional()?,
                    explicit => {
                        let Some(Thread::Bot(target))=Thread::from_wire(explicit) else{return Ok("Invalid work thread.".into());};
                        let owned:bool=tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM peer_jobs p JOIN job_runs j ON j.id=p.caller
                             JOIN visible_direct_threads d ON d.id=p.target LEFT JOIN task_flags f ON f.thread=d.id
                             LEFT JOIN peer_thread_openers o ON o.target=d.id
                             LEFT JOIN thread_closures c ON c.thread=d.id
                             WHERE j.bot=? AND d.bot=? AND d.id=? AND (f.archived IS NULL OR
                               (o.standing=0 AND o.sender=j.bot AND c.actor=o.sender AND c.at=f.archived)))",
                            params![sender,to,target],|r|r.get(0))?;
                        if !owned{return Ok("Choose a task thread from a receipt for work you opened on this teammate.".into());}
                        tx.execute("UPDATE task_flags SET archived=NULL WHERE thread=? AND archived IS NOT NULL", [target])?;
                        Some(target)
                    }
                };
                let target = match existing_thread {
                    Some(id) => id,
                    None => {
                        let name: String =
                            tx.query_row("SELECT name FROM bots WHERE id=?", [sender], |r| {
                                r.get(0)
                            })?;
                        let standing = mode == "standing";
                        let title = if standing {
                            format!("@{name} · work")
                        } else {
                            args["title"]
                                .as_str()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                                .unwrap_or_else(|| {
                                    message
                                        .split_whitespace()
                                        .collect::<Vec<_>>()
                                        .join(" ")
                                        .chars()
                                        .take(60)
                                        .collect()
                                })
                        };
                        let id = crate::tasks::insert_task(&tx, to, &title)?;
                        tx.execute("INSERT INTO peer_thread_openers VALUES(?,?,?,?,?,CAST(unixepoch('subsec')*1000 AS INTEGER))",
                            params![id,sender,name,origin,standing])?;
                        id
                    }
                };
                tx.execute("INSERT INTO peer_jobs(caller,call_id,origin,recipient,target,resume,assignment) VALUES(?,?,?,?,?,?,?)",params![run,call,origin,to,target,reply=="resume",message])?;
                let id = tx.last_insert_rowid();
                queue(
                    &tx,
                    target,
                    id,
                    "task",
                    &format!("[站内任务 #{id} · 来自 Bot {sender}] {message}"),
                )?;
                (id, target)
            };
            receipts.push(json!({"botId":to.to_string(),"requestId":format!("peer-{id}"),"threadId":Thread::Bot(target).wire_id(),"outcome":"queued"}));
        }
        tx.commit()?;
        Ok(json!({"receipts":receipts,"message":"Finish this turn. Results for assignments with reply=resume return here automatically."}).to_string())
    }
}
pub(crate) fn claim(db: &Connection, thread: Thread, job: i64) -> Result<bool> {
    let Thread::Bot(target) = thread else {
        return Ok(false);
    };
    let delivery=db.query_row("SELECT assignment,kind FROM peer_deliveries WHERE message=(SELECT max(id) FROM dm_active WHERE bot=?)",[target],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?;
    let Some((id, kind)) = delivery else {
        return Ok(false);
    };
    if kind == "task" {
        db.execute(
            "UPDATE peer_jobs SET job=?,status='running' WHERE id=? AND status='queued'",
            params![job, id],
        )?;
    }
    Ok(true)
}

pub(crate) fn deliver(tx: &Transaction, job: i64, outcome: &str, body: &str) -> Result<()> {
    let row=tx.query_row("SELECT p.id,p.origin,p.resume,b.name FROM peer_jobs p JOIN bots b ON b.id=p.recipient WHERE p.job=? AND p.status='running'",[job],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,bool>(2)?,r.get::<_,String>(3)?))).optional()?;
    let Some((id, origin, resume, name)) = row else {
        return Ok(());
    };
    tx.execute(
        "UPDATE peer_jobs SET status=? WHERE id=?",
        params![outcome, id],
    )?;
    if resume
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM visible_direct_threads WHERE id=?)",
            [origin],
            |r| r.get::<_, bool>(0),
        )?
    {
        let result: String = body.chars().take(6000).collect();
        queue(
            tx,
            origin,
            id,
            "result",
            &format!("[站内任务 #{id} · {name} · {outcome}]\n{result}"),
        )?;
    }
    if outcome == "done" {
        let closed = tx.execute(
            "INSERT INTO thread_closures(thread,actor,name,at)
             SELECT o.target,o.sender,coalesce(b.name,o.name),CAST(unixepoch('subsec')*1000 AS INTEGER)
             FROM peer_jobs p JOIN peer_thread_openers o ON o.target=p.target
             JOIN job_runs caller ON caller.id=p.caller AND caller.bot=o.sender
             LEFT JOIN bots b ON b.id=o.sender
             WHERE p.id=? AND (o.standing=1 OR (
                 NOT EXISTS(SELECT 1 FROM task_flags f WHERE f.thread=o.target AND (f.pinned OR f.archived IS NOT NULL))
                 AND NOT EXISTS(SELECT 1 FROM task_projects pr WHERE pr.thread=o.target)
                 AND NOT EXISTS(SELECT 1 FROM job_runs j JOIN person_started_turns human ON human.run=j.id
                     WHERE j.thread='task-'||(-o.target))
                 AND NOT EXISTS(SELECT 1 FROM bot_queue q WHERE q.bot=o.target)
             )) AND NOT EXISTS(
                 SELECT 1 FROM peer_jobs pending WHERE pending.target=p.target AND pending.status IN ('queued','running'))
             ON CONFLICT(thread) DO NOTHING",
            [id],
        )?;
        if closed == 1 {
            tx.execute("INSERT INTO task_flags(thread,archived)
                    SELECT o.target,c.at FROM peer_jobs p JOIN peer_thread_openers o ON o.target=p.target
                    JOIN thread_closures c ON c.thread=o.target LEFT JOIN direct_reads r ON r.thread=o.target
                    WHERE p.id=? AND o.standing=0 AND coalesce(r.unread,0)=0
                    AND NOT EXISTS(SELECT 1 FROM check_backs cb WHERE cb.thread=o.target AND cb.status='pending')
                    ON CONFLICT(thread) DO UPDATE SET archived=excluded.archived", [id])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{End, QueueClaim};

    #[test]
    fn receipt_and_standing_use_distinct_thread_selection() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("targets.sqlite");
        let mut db = Workspace::open(&path)?;
        let sender = db.create_bot("Desk")?;
        let recipient = db.create_bot("Editor")?;
        db.enqueue_text(Thread::Bot(sender), "Send work", None, &[])?;
        let QueueClaim::Started(run) = db.claim_direct_queue(sender)? else {
            panic!("missing turn")
        };
        let route =
            |db: &mut Workspace, call: &str, mode: &str| -> crate::jobs::JobResult<String> {
                let response = db.coordinate(
                    run.id(),
                    call,
                    "coordinate_bots",
                    json!({"bot_ids":[recipient.to_string()],"message":"Review","thread":mode}),
                )?;
                Ok(serde_json::from_str::<Value>(&response)
                    .ok()
                    .and_then(|v| v["receipts"][0]["threadId"].as_str().map(str::to_owned))
                    .unwrap_or(response))
            };
        let first = route(&mut db, "first", "new")?;
        let second = route(&mut db, "second", "new")?;
        assert_ne!(first, second);
        let mut reopened = Workspace::open(&path)?;
        assert_eq!(route(&mut reopened, "named", &first)?, first);
        let standing = route(&mut reopened, "standing", "standing")?;
        assert_ne!(standing, first);
        assert_ne!(standing, second);
        let settings = reopened.task_settings(recipient)?;
        let task = |id: &str| {
            settings["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["threadId"] == id)
                .unwrap()
        };
        assert_eq!(task(&standing)["title"], "@Desk · work");
        assert_eq!(task(&standing)["openedBy"]["kind"], "work");
        assert_eq!(task(&first)["openedBy"]["oneShot"], true);
        assert_eq!(
            task(&first)["openedBy"]["threadId"],
            Thread::Bot(sender).wire_id()
        );
        assert!(route(&mut reopened, "foreign", "task-999")?.contains("receipt"));
        let Some(Thread::Bot(id)) = Thread::from_wire(&second) else {
            panic!("bad task")
        };
        reopened
            .0
            .execute("INSERT INTO task_flags(thread,archived) VALUES(?,1)", [id])?;
        assert_eq!(route(&mut reopened, "remaining", "standing")?, standing);
        let outsider = reopened.create_bot("Observer")?;
        reopened.enqueue_text(Thread::Bot(outsider), "Check access", None, &[])?;
        let QueueClaim::Started(observer) = reopened.claim_direct_queue(outsider)? else {
            panic!("missing observer turn")
        };
        let denied = reopened.coordinate(
            observer.id(),
            "foreign-receipt",
            "coordinate_bots",
            json!({"bot_ids":[recipient.to_string()],"message":"Replace work","thread":first}),
        )?;
        assert!(denied.contains("you opened"));
        let assignments: i64 = reopened.0.query_row(
            "SELECT count(*) FROM peer_jobs WHERE caller=?",
            [observer.id()],
            |r| r.get(0),
        )?;
        assert_eq!(assignments, 0);
        Ok(())
    }
    #[test]
    fn kept_one_shot_threads_survive_completion_and_restart() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("kept.sqlite");
        let mut db = Workspace::open(&path)?;
        let sender = db.create_bot("Desk")?;
        let recipient = db.create_bot("Editor")?;
        let project = db.save_project(recipient, None, Some("Articles"), None)?;
        db.enqueue_text(Thread::Bot(sender), "Assign reviews", None, &[])?;
        let QueueClaim::Started(caller) = db.claim_direct_queue(sender)? else {
            panic!("caller")
        };
        let dispatch = |db: &mut Workspace,
                        call: &str,
                        mode: &str|
         -> crate::jobs::JobResult<String> {
            let response: Value = serde_json::from_str(&db.coordinate(caller.id(), call, "coordinate_bots",
                json!({"bot_ids":[recipient.to_string()],"message":"Review","thread":mode,"reply":"none"}))?)?;
            Ok(response["receipts"][0]["threadId"].as_str().unwrap().into())
        };
        for condition in ["pinned", "project", "person", "unread", "wait"] {
            let wire = dispatch(&mut db, condition, "new")?;
            let Some(Thread::Bot(target)) = Thread::from_wire(&wire) else {
                panic!("target")
            };
            let QueueClaim::Started(worker) = db.claim_direct_queue(target)? else {
                panic!("worker")
            };
            match condition {
                "pinned" => {
                    db.0.execute(
                        "INSERT INTO task_flags(thread,pinned) VALUES(?,1)",
                        [target],
                    )?;
                }
                "project" => db.patch_task(recipient, target, None, Some(Some(project)))?,
                "person" => {
                    db.enqueue_text(Thread::Bot(target), "I am keeping this task", None, &[])?;
                }
                "unread" => db.direct_read(
                    recipient,
                    Some(target),
                    crate::direct_reads::ReadAction::Unread,
                    None,
                )?,
                "wait" => {
                    db.0.execute(
                        "INSERT INTO check_backs(bot,thread,run,call_id,note,condition,due,wake)
                        VALUES(?,?,?,'wait','Follow up','',2000000000000,2000000000000)",
                        params![recipient, target, worker.id()],
                    )?;
                }
                _ => unreachable!(),
            }
            db.end_turn(
                worker,
                db.latest_message(Thread::Bot(target))?,
                End::Completed,
                "Reviewed",
            )?;
            drop(db);
            db = Workspace::open(&path)?;
            let state = |db: &Workspace| -> crate::jobs::JobResult<Value> {
                Ok(db.task_settings(recipient)?["tasks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|task| task["threadId"] == wire)
                    .unwrap()
                    .clone())
            };
            let task = state(&db)?;
            assert!(task["archivedAt"].is_null(), "{condition}");
            assert_eq!(
                task["closedBy"].is_object(),
                matches!(condition, "unread" | "wait"),
                "{condition}"
            );
            if condition == "person" {
                let QueueClaim::Started(person) = db.claim_direct_queue(target)? else {
                    panic!("user turn")
                };
                db.end_turn(
                    person,
                    db.latest_message(Thread::Bot(target))?,
                    End::Completed,
                    "Understood",
                )?;
                assert_eq!(dispatch(&mut db, "continued", &wire)?, wire);
                let QueueClaim::Started(next) = db.claim_direct_queue(target)? else {
                    panic!("next assignment")
                };
                db.end_turn(
                    next,
                    db.latest_message(Thread::Bot(target))?,
                    End::Completed,
                    "Reviewed again",
                )?;
                assert!(state(&db)?["closedBy"].is_null());
            }
        }
        Ok(())
    }

    #[test]
    fn only_result_archives_reopen_by_receipt() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("archive.sqlite");
        let mut db = Workspace::open(&path)?;
        let sender = db.create_bot("Desk")?;
        let recipient = db.create_bot("Editor")?;
        db.enqueue_text(Thread::Bot(sender), "Delegate", None, &[])?;
        let QueueClaim::Started(caller) = db.claim_direct_queue(sender)? else {
            panic!("caller")
        };
        let dispatch = |db: &mut Workspace, call: &str, mode: &str| {
            db.coordinate(caller.id(), call, "coordinate_bots",
            json!({"bot_ids":[recipient.to_string()],"message":"Review","thread":mode,"reply":"none"}))
        };
        let first: Value = serde_json::from_str(&dispatch(&mut db, "first", "new")?)?;
        let wire = first["receipts"][0]["threadId"].as_str().unwrap();
        let Some(Thread::Bot(target)) = Thread::from_wire(wire) else {
            panic!("target")
        };
        let QueueClaim::Started(worker) = db.claim_direct_queue(target)? else {
            panic!("worker")
        };
        db.end_turn(
            worker,
            db.latest_message(Thread::Bot(target))?,
            End::Completed,
            "Reviewed",
        )?;
        drop(db);
        let mut db = Workspace::open(&path)?;
        let archived: bool = db.0.query_row("SELECT f.archived=c.at FROM task_flags f JOIN thread_closures c USING(thread) WHERE thread=?", [target], |r|r.get(0))?;
        assert!(archived);
        db.0.execute(
            "UPDATE task_flags SET archived=archived+100 WHERE thread=?",
            [target],
        )?;
        assert!(dispatch(&mut db, "manual", wire)?.contains("you opened"));
        db.0.execute("UPDATE task_flags SET archived=(SELECT at FROM thread_closures WHERE thread=?1) WHERE thread=?1", [target])?;
        let next: Value = serde_json::from_str(&dispatch(&mut db, "followup", wire)?)?;
        assert_eq!(next["receipts"][0]["threadId"], wire);
        let open: bool = db.0.query_row(
            "SELECT archived IS NULL FROM task_flags WHERE thread=?",
            [target],
            |r| r.get(0),
        )?;
        assert!(open);
        Ok(())
    }

    #[test]
    fn standing_work_closes_on_success_and_reopens_when_claimed() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("standing.sqlite");
        let mut db = Workspace::open(&path)?;
        let sender = db.create_bot("Desk")?;
        let recipient = db.create_bot("Editor")?;
        let mut previous = None;
        for end in [End::Completed, End::Failed] {
            db.enqueue_text(Thread::Bot(sender), "Delegate", None, &[])?;
            let QueueClaim::Started(caller) = db.claim_direct_queue(sender)? else {
                panic!("missing caller")
            };
            let receipt: Value = serde_json::from_str(&db.coordinate(
                caller.id(),
                "assign",
                "coordinate_bots",
                json!({"bot_ids":[recipient.to_string()],"message":"Review","reply":"none"}),
            )?)?;
            let wire = receipt["receipts"][0]["threadId"].as_str().unwrap();
            let Some(Thread::Bot(target)) = Thread::from_wire(wire) else {
                panic!("missing task")
            };
            if let Some(prior) = previous {
                assert_eq!(target, prior);
            }
            previous = Some(target);
            db.end_turn(
                caller,
                db.latest_message(Thread::Bot(sender))?,
                End::Completed,
                "Assigned",
            )?;
            let QueueClaim::Started(worker) = db.claim_direct_queue(target)? else {
                panic!("missing worker")
            };
            let status = |db: &Workspace| -> rusqlite::Result<Value> {
                Ok(db.task_settings(recipient)?["tasks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|t| t["threadId"] == wire)
                    .unwrap()
                    .clone())
            };
            assert!(status(&db)?["closedBy"].is_null());
            db.end_turn(
                worker,
                db.latest_message(Thread::Bot(target))?,
                end,
                "Result",
            )?;
            drop(db);
            db = Workspace::open(&path)?;
            let task = status(&db)?;
            if end == End::Completed {
                assert_eq!(task["closedBy"]["botId"], sender.to_string());
                assert_eq!(task["closedBy"]["name"], "Desk");
            } else {
                assert!(task["closedBy"].is_null());
            }
            assert!(task["archivedAt"].is_null());
        }
        Ok(())
    }

    #[test]
    fn a_reopened_host_returns_one_receipt_after_the_recipient_exits() -> crate::jobs::JobResult<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("peers.sqlite");
        let mut db = Workspace::open(&path)?;
        let sender = db.create_bot("Coordinator")?;
        let recipient = db.create_bot("Counter")?;
        let origin = Thread::Bot(sender);
        db.enqueue_text(origin, "Ask Counter", None, &[])?;
        let QueueClaim::Started(caller) = db.claim_direct_queue(sender)? else {
            panic!("missing caller")
        };
        let args = json!({"bot_ids":[recipient.to_string()],"message":"Count","thread":"new"});
        for _ in 0..2 {
            db.coordinate(caller.id(), "call", "coordinate_bots", args.clone())?;
        }
        db.end_turn(
            caller,
            db.latest_message(origin)?,
            End::Completed,
            "Assigned",
        )?;
        assert_eq!(db.task_settings(sender)?["waitingForTeammates"], true);
        assert!(
            db.direct_tasks()?
                .iter()
                .any(|t| t.id == sender && t.waiting_for_teammates)
        );
        use crate::inbox_threads::{Activity, Filter, Section};
        let inbox = db.inbox_conversations(
            &[],
            Filter {
                owner: Some(origin),
                status: Some(crate::inbox_threads::Status::Waiting),
            },
        )?;
        let working = db.inbox_conversations(
            &[],
            Filter {
                owner: Some(origin),
                status: Some(crate::inbox_threads::Status::Working),
            },
        )?;
        assert!(working.rows.iter().all(|row| row.thread != origin));
        assert!(inbox.rows.iter().any(|row| row.thread == origin
            && row.section == Section::Active
            && row.activity == Activity::TeammatesWorking));
        let target: i64 =
            db.0.query_row("SELECT target FROM peer_jobs", [], |r| r.get(0))?;
        let QueueClaim::Started(worker) = db.claim_direct_queue(target)? else {
            panic!("missing worker")
        };
        assert!(
            db.coordinate(worker.id(), "nested", "coordinate_bots", args)?
                .contains("cannot delegate")
        );
        let observer = Workspace::open(&path)?;
        observer.routine_tick(1_700_000_000_000)?;
        assert!(observer.waiting_lines()?.is_empty());
        drop(worker);
        drop(db);
        observer.routine_tick(1_700_000_000_001)?;
        observer.routine_tick(1_700_000_000_002)?;
        assert_eq!(observer.waiting_lines()?[&origin].len(), 1);
        let state: String = observer
            .0
            .query_row("SELECT status FROM peer_jobs", [], |r| r.get(0))?;
        assert_eq!(state, "interrupted");
        assert_eq!(
            observer.task_settings(sender)?["waitingForTeammates"],
            false
        );
        assert!(
            observer
                .direct_tasks()?
                .iter()
                .all(|t| !t.waiting_for_teammates)
        );
        assert!(
            observer
                .inbox_conversations(&[], Filter::default())?
                .rows
                .iter()
                .all(|row| row.activity != Activity::TeammatesWorking)
        );
        Ok(())
    }
}
