use super::{ROUTINE, RoutinePatch, history, save_definition, tool_schedule, trigger_info, wire};
use crate::{Workspace, history::Thread, memory_update::active, thread_notes::redact};
use rusqlite::{Error, OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

pub(crate) fn schema() -> Value {
    json!({"type":"function","function":{"name":"trigger","description":"Create your own scheduled routine on this computer. The change is applied immediately and recorded in this conversation with Undo. Use trigger_info to inspect it.","parameters":{
        "type":"object","additionalProperties":false,"required":["action","when","name","instructions","schedule"],"properties":{
            "action":{"type":"string","enum":["create"]},"when":{"type":"string","enum":["schedule"]},
            "name":{"type":"string","description":"Short routine title"},"instructions":{"type":"string","description":"What you should do on each run"},
            "schedule":{"type":"object","description":"Use type daily with local time HH:MM, weekly with time and weekdays (weekday names), once with a future at (RFC3339 offset), interval with every_minutes 5..1440 and optional starts_at, weekdays, window_start/end, ends_at, or cron with expression and IANA timeZone."}
        }
    }}})
}
fn normalized(mut s: Value, implicit: bool) -> Value {
    if implicit && let Some(obj) = s.as_object_mut() {
        obj.remove("anchorAt");
    }
    s
}
fn duplicate(tx: &Transaction, bot: i64, row: &Value, implicit: bool) -> Result<Option<String>> {
    let schedule = normalized(row["schedule"].clone(), implicit);
    let mut stmt = tx.prepare_cached(&format!(
        "{ROUTINE} AND bot=? AND enabled AND prompt=? AND id<>?"
    ))?;
    for other in stmt.query_map(
        params![bot, row["prompt"].as_str(), row["id"].as_str()],
        wire,
    )? {
        let other = other?;
        if normalized(other["schedule"].clone(), implicit) == schedule {
            return Ok(other["id"].as_str().map(str::to_owned));
        }
    }
    Ok(None)
}
fn content(args: &Value, key: &str, max: usize) -> Option<String> {
    args[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= max)
        .map(str::to_owned)
}
impl Workspace {
    pub(crate) fn create_trigger(
        &self,
        run: i64,
        call: &str,
        name: &str,
        args: &Value,
    ) -> Result<String> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let (bot, thread) = active(&tx, run)?;
        if let Some(receipt) = tx
            .query_row(
                "SELECT receipt FROM routine_actions WHERE run=? AND call=?",
                params![run, call],
                |r| r.get(0),
            )
            .optional()?
        {
            return Ok(receipt);
        }
        if (args["action"] != "create" && !(name == "create_trigger" && args["action"].is_null()))
            || (args["when"] != "schedule" && !args["when"].is_null())
            || args.as_object().is_none_or(|o| {
                o.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "action"
                            | "when"
                            | "name"
                            | "instructions"
                            | "schedule"
                            | "run_on"
                            | "overlap"
                            | "continuity"
                            | "run_on_startup"
                            | "same_conversation"
                    )
                })
            })
            || args.get("run_on").is_some_and(|v| v != "maus")
            || args.get("overlap").is_some_and(|v| v != "skip")
            || ["continuity", "run_on_startup", "same_conversation"]
                .iter()
                .any(|k| args.get(k).is_some_and(|v| v != false))
        {
            return Ok("Use action=create and when=schedule for a local routine owned by this bot with its own run conversation.".into());
        }
        let (Some(name), Some(prompt)) = (
            content(args, "name", 80),
            content(args, "instructions", 20000),
        ) else {
            return Ok(
                "Provide a name (up to 80 characters) and instructions (up to 20000 characters)."
                    .into(),
            );
        };
        let now = chrono::Utc::now().timestamp_millis();
        let (schedule, implicit) = match tool_schedule::parse(&args["schedule"], now) {
            Ok(s) => s,
            Err(e) => return Ok(e.into()),
        };
        let patch = RoutinePatch {
            name: Some(name),
            prompt: Some(prompt),
            bot_id: Some(bot.to_string()),
            schedule: Some(schedule),
            ..Default::default()
        };
        let row=match save_definition(&tx,None,patch,now){Ok(r)=>r,Err(Error::InvalidQuery)=>return Ok("Invalid schedule or no future occurrence. Check the time, weekdays, window and timezone.".into()),Err(e)=>return Err(e)};
        if let Some(id) = duplicate(&tx, bot, &row, implicit)? {
            return Ok(format!(
                "An enabled routine with those instructions and settings already exists ({id}). Use trigger_info to inspect it."
            ));
        }
        let request: String =
            tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let title = redact(row["name"].as_str().unwrap_or_default());
        let label = format!("已创建例程 · {title}");
        let definition = json!({"name":title,"instructions":redact(row["prompt"].as_str().unwrap_or_default()),"schedule":trigger_info::schedule(row["schedule"].clone()),"runOn":"maus","overlap":"skip"});
        let card = json!({"requestId":request,"title":label,"options":[],"tool":"trigger","answered":"allow","autoApplied":true,
            "routineRequest":{"version":1,"requestId":request,"botId":bot.to_string(),"threadId":thread.wire_id(),"operation":{"action":"create","routine":definition},"resultId":row["id"],"appliedAt":now}});
        let receipt =
            json!({"applied":true,"trigger_id":row["id"],"requestId":request,"name":title})
                .to_string();
        let (dm, room) = crate::person_messages::insert_tool_message(&tx, thread, bot, &label)?;
        tx.execute("INSERT INTO routine_actions(request,run,call,thread,routine,dm,room,card,receipt) VALUES(?,?,?,?,?,?,?,?,?)",params![request,run,call,thread.wire_id(),row["id"].as_str(),dm,room,card.to_string(),receipt])?;
        tx.commit()?;
        Ok(receipt)
    }
    pub fn undo_routine_action(&self, thread: Thread, request: &str) -> Result<Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        if self.visible_title(thread)?.is_none() {
            return Err(Error::QueryReturnedNoRows);
        }
        let (id, undone): (i64, bool) = tx.query_row(
            "SELECT routine,undone FROM routine_actions WHERE thread=? AND request=?",
            params![thread.wire_id(), request],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if undone {
            return Ok(json!({"ok":true,"undone":true,"alreadyUndone":true}));
        }
        if owned_card(&tx, thread, request)?.is_none() {
            return Ok(json!({"ok":false,"stale":true}));
        }
        match history::remove(&tx, id) {
            Ok(()) => (),
            Err(Error::QueryReturnedNoRows) => return Ok(json!({"ok":false,"stale":true})),
            Err(e) => return Err(e),
        }
        tx.execute(
            "UPDATE routine_actions SET undone=1 WHERE request=?",
            [request],
        )?;
        tx.commit()?;
        Ok(json!({"ok":true,"undone":true}))
    }
}
fn owned_card(db: &rusqlite::Connection, thread: Thread, request: &str) -> Result<Option<i64>> {
    db.query_row("SELECT r.id FROM routine_actions a JOIN routines r ON r.id=a.routine JOIN job_runs j ON j.id=a.run AND j.bot=r.bot
        JOIN visible_bots b ON b.id=r.bot WHERE a.thread=? AND a.request=? AND NOT a.undone AND r.id NOT IN(SELECT id FROM removed_routines)",
        params![thread.wire_id(),request],|r|r.get(0)).optional()
}
impl Workspace {
    pub fn routine_for_card(&self, thread: Thread, request: &str) -> Result<Value> {
        let tx = self.0.unchecked_transaction()?;
        let id = owned_card(&tx, thread, request)?.ok_or(Error::QueryReturnedNoRows)?;
        let row = tx.query_row(&format!("{ROUTINE} AND id=?"), [id], wire)?;
        tx.commit()?;
        Ok(row)
    }
    pub fn toggle_routine_card(&self, thread: Thread, request: &str, enabled: bool) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let id = owned_card(&tx, thread, request)?.ok_or(Error::QueryReturnedNoRows)?;
        save_definition(
            &tx,
            Some(id),
            RoutinePatch {
                enabled: Some(enabled),
                ..Default::default()
            },
            chrono::Utc::now().timestamp_millis(),
        )?;
        tx.commit()
    }
    pub fn refresh_routine_cards(&self, page: &mut crate::history::Page) -> Result<bool> {
        let mut changed = false;
        for m in &mut page.messages {
            let Some(card) = m.routine_card.as_mut() else {
                continue;
            };
            if card["copied"] == true || card["undone"] == true {
                continue;
            }
            let (undone,mut live)=self.0.prepare_cached("SELECT a.undone,r.id,r.name,b.name,r.enabled,r.next_at,f.status,f.scheduled,substr(f.output,1,180),r.updated,substr(r.prompt,1,150)
                FROM routine_actions a JOIN job_runs j ON j.id=a.run
                LEFT JOIN routines r ON r.id=a.routine AND r.bot=j.bot AND r.bot IN(SELECT id FROM visible_bots) AND r.id NOT IN(SELECT id FROM removed_routines)
                LEFT JOIN bots b ON b.id=r.bot LEFT JOIN routine_runs f ON f.id=(SELECT id FROM routine_runs WHERE routine=r.id ORDER BY scheduled DESC,id DESC LIMIT 1)
                WHERE a.request=?")?.query_row([card["requestId"].as_str()],|r|{
                    let live=r.get::<_,Option<i64>>(1)?.map(|id|->Result<Value>{Ok(json!({"id":id,"name":r.get::<_,String>(2)?,"bot":r.get::<_,String>(3)?,"enabled":r.get::<_,bool>(4)?,
                        "next":r.get::<_,Option<i64>>(5)?,"lastStatus":r.get::<_,Option<String>>(6)?,"lastAt":r.get::<_,Option<i64>>(7)?,"output":r.get::<_,Option<String>>(8)?.map(|s|redact(&s)),"updated":r.get::<_,i64>(9)?,"does":redact(&r.get::<_,String>(10)?)}))}).transpose()?;
                    Ok((r.get::<_,bool>(0)?,live))
                }).optional()?.unwrap_or((false,None));
            if let Some(row) = live.as_mut() {
                row["schedule"] = if let Some(prev) = m
                    .routine_state
                    .as_ref()
                    .filter(|p| p["updated"] == row["updated"])
                {
                    prev["schedule"].clone()
                } else {
                    self.0
                        .query_row(&format!("{ROUTINE} AND id=?"), [row["id"].as_i64()], wire)
                        .optional()?
                        .map(|v| v["schedule"].clone())
                        .unwrap_or_default()
                };
            }
            if undone {
                card["undone"] = json!(true);
                card["dismissed"] = json!(true);
                changed = true;
            }
            if m.routine_state != live {
                m.routine_state = live;
                changed = true;
            }
        }
        Ok(changed)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{forks::Anchor, jobs::End, room::Turn};
    #[test]
    fn create_receipt_card_branch_fork_and_scoped_undo()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let d = tempfile::tempdir()?;
        let path = d.path().join("create.db");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("Clock")?;
        let b = db.create_bot("Other")?;
        let thread = Thread::Bot(a);
        let job = db.start_turn(thread, Turn::single(a))?;
        let args = json!({"when":"schedule","action":"create","instructions":"Reply MARIGOLD","name":"Weekday review","schedule":"{\"type\":\"interval\",\"every_minutes\":10,\"weekdays\":[\"Thu\",\"thurs\",\"mon\"],\"window_start\":\"08:00\",\"window_end\":\"17:00\"}"});
        let rec = db.create_trigger(job.id(), "first", "trigger", &args)?;
        let r: Value = serde_json::from_str(&rec)?;
        assert_eq!(rec, db.create_trigger(job.id(), "first", "trigger", &args)?);
        assert!(
            db.create_trigger(job.id(), "second", "trigger", &args)?
                .contains("already exists")
        );
        let request = r["requestId"].as_str().unwrap();
        assert!(db.undo_routine_action(Thread::Bot(b), request).is_err());
        db.end_turn(job, None, End::Completed, "Done")?;
        let page = db.history(thread, None)?;
        assert_eq!(page.messages.len(), 2);
        assert_eq!(page.messages[1].parent, Some(page.messages[0].id));
        let fork = db.fork_task(a, a, Anchor::Latest)?;
        assert_eq!(
            db.history(Thread::Bot(fork), None)?.messages[0]
                .routine_card
                .as_ref()
                .unwrap()["copied"],
            true
        );
        assert!(db.undo_routine_action(Thread::Bot(fork), request).is_err());
        let mut visible = page;
        let other = Workspace::open(&path)?;
        other.toggle_routine_card(thread, request, false)?;
        assert!(db.refresh_routine_cards(&mut visible)?);
        assert_eq!(
            visible.messages[0].routine_state.as_ref().unwrap()["enabled"],
            false
        );
        assert!(
            other
                .toggle_routine_card(Thread::Bot(fork), request, true)
                .is_err()
        );
        other.toggle_routine_card(thread, request, true)?;
        let id = r["trigger_id"].as_str().unwrap().parse()?;
        let now = chrono::Utc::now().timestamp_millis();
        let mut previous = None;
        for delay in [60_000, 120_000] {
            let schedule = json!({"type": "once", "at": now + delay});
            let updated = other.save_routine(
                Some(id),
                RoutinePatch {
                    schedule: Some(serde_json::from_value(schedule.clone())?),
                    ..Default::default()
                },
                now,
            )?;
            let revision = updated["updatedAt"].as_i64().unwrap();
            if let Some(previous) = previous {
                assert_eq!(revision, previous + 1);
            }
            previous = Some(revision);
            assert!(db.refresh_routine_cards(&mut visible)?);
            let card = visible.messages[0].routine_state.as_ref().unwrap();
            assert_eq!(card["schedule"], schedule);
            assert_eq!(card["updated"], revision);
        }
        other.save_routine(
            Some(id),
            RoutinePatch {
                bot_id: Some(b.to_string()),
                ..Default::default()
            },
            chrono::Utc::now().timestamp_millis(),
        )?;
        assert!(other.routine_for_card(thread, request).is_err());
        assert_eq!(other.undo_routine_action(thread, request)?["stale"], true);
        assert!(db.refresh_routine_cards(&mut visible)?);
        assert!(visible.messages[0].routine_state.is_none());
        other.save_routine(
            Some(id),
            RoutinePatch {
                bot_id: Some(a.to_string()),
                ..Default::default()
            },
            chrono::Utc::now().timestamp_millis(),
        )?;
        assert_eq!(db.undo_routine_action(thread, request)?["undone"], true);
        assert!(db.refresh_routine_cards(&mut visible)?);
        drop(db);
        let db = Workspace::open(&path)?;
        assert!(db.routines()?["routines"].as_array().unwrap().is_empty());
        assert_eq!(
            db.undo_routine_action(thread, request)?["alreadyUndone"],
            true
        );
        assert_eq!(
            db.history(thread, None)?.messages[0]
                .routine_card
                .as_ref()
                .unwrap()["dismissed"],
            true
        );
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM routines", [], |r| r.get::<_, i64>(0))?,
            1
        );
        Ok(())
    }
    #[test]
    fn schedule_input_validates_dates_flags_and_names() {
        let now = 1_800_000_000_000;
        for bad in [
            json!({"type":"once","at":"2099-01-01T12:30:00"}),
            json!({"type":"once","at":"2026-01-01T00:00:00Z"}),
            json!({"type":"interval","every_minutes":10,"every_day":true,"weekdays":["Thu"]}),
            json!({"type":"interval","everyMinutes":8,"window_start":"09:00"}),
            json!({"type":"weekly","time":"09:00"}),
        ] {
            assert!(tool_schedule::parse(&bad, now).is_err(), "{bad}");
        }
        for good in [
            json!({"type":"once","at":"2099-01-01T12:30:00+08:00"}),
            json!({"type":"daily","time":"08:45"}),
            json!({"type":"weekly","time":"08:45","weekdays":["tues","friday"]}),
            json!({"type":"cron","expression":"0 9 L * *","timeZone":"Asia/Kolkata"}),
        ] {
            assert!(
                tool_schedule::parse(&good, now)
                    .unwrap()
                    .0
                    .next_after(now)
                    .unwrap()
                    .is_some(),
                "{good}"
            );
        }
    }
}
