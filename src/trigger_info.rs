use super::{ROUTINE, RUN, run_wire, wire};
use crate::{Workspace, memory_update::active, thread_notes::redact, thread_recall::clip};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, Result, params};
use serde_json::{Value, json};

pub(super) const DAYS: [&str; 7] = [
    "sunday",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
];
pub(crate) fn schema() -> Value {
    json!({"type":"function","function":{"name":"trigger_info","description":"List your scheduled routines on this computer. With trigger_id, read the full instructions and the ten most recent fires, including result text and source conversations.","parameters":{"type":"object","additionalProperties":false,"properties":{"action":{"type":"string","enum":["list"]},"trigger_id":{"type":"string","description":"Optional ID from a previous listing."}}}}})
}
fn timestamp(v: &Value) -> Value {
    v.as_i64()
        .and_then(DateTime::from_timestamp_millis)
        .map_or(Value::Null, |d| {
            json!(d.to_rfc3339_opts(SecondsFormat::Millis, true))
        })
}
pub(super) fn schedule(mut s: Value) -> Value {
    if s["type"] == "daily" {
        s["type"] = json!("weekly");
    }
    for key in ["at", "anchorAt", "endsAt"] {
        if let Some(value) = s.get_mut(key) {
            *value = timestamp(value);
        }
    }
    if let Some(days) = s["weekdays"].as_array_mut() {
        for d in days {
            if let Some(name) = d.as_u64().and_then(|n| DAYS.get(n as usize)) {
                *d = json!(name);
            }
        }
    }
    s
}
fn fire(r: Value) -> Value {
    let excerpt = |key: &str, length| {
        r[key]
            .as_str()
            .map(|s| clip(&redact(s), length).0.to_string())
    };
    json!({"id":r["id"],"status":r["status"],"triggerSource":r["triggerSource"],"scheduledFor":timestamp(&r["scheduledFor"]),
        "startedAt":timestamp(&r["startedAt"]),"finishedAt":timestamp(&r["finishedAt"]),"executionThreadId":r["threadId"],
        "output":excerpt("output",1000),"attention":excerpt("attention",500),"error":excerpt("error",500)})
}
fn describe(db: &Connection, row: Value, detail: bool) -> Result<Value> {
    let id = row["id"].as_str().ok_or(rusqlite::Error::InvalidQuery)?;
    let bot = row["botId"].as_str().ok_or(rusqlite::Error::InvalidQuery)?;
    let raw = row["prompt"].as_str().unwrap_or_default();
    let safe = redact(raw);
    let (instructions, truncated) = if detail {
        (safe.as_str(), false)
    } else {
        clip(&safe, 2000)
    };
    let fires = db
        .prepare_cached(&format!(
            "{RUN} WHERE routine=? AND bot=? ORDER BY scheduled DESC,id DESC LIMIT ?"
        ))?
        .query_map(params![id, bot, if detail { 10 } else { 1 }], run_wire)?
        .map(|r| r.map(fire))
        .collect::<Result<Vec<_>>>()?;
    let mut v = json!({"id":id,"kind":"schedule","name":redact(row["name"].as_str().unwrap_or_default()),"schedule":schedule(row["schedule"].clone()),
        "runOn":row["runOn"],"enabled":row["enabled"],"nextRunAt":timestamp(&row["nextRunAt"]),
        "instructions":instructions,"instructionsTruncated":truncated,"instructionsRedacted":safe!=raw,"overlap":"skip",
        "latestRun":fires.first()});
    if detail {
        v["recentFires"] = json!(fires);
    }
    Ok(v)
}
impl Workspace {
    pub(crate) fn trigger_info(&self, run: i64, args: &Value) -> Result<String> {
        let tx = self.0.unchecked_transaction()?;
        let (bot, _) = active(&tx, run)?;
        if args.get("action").is_some_and(|a| a != "list")
            || args.as_object().is_none_or(|o| {
                o.keys()
                    .any(|k| !matches!(k.as_str(), "action" | "trigger_id"))
            })
        {
            return Ok(
                "Use trigger_info to list this bot's schedules or read one with trigger_id.".into(),
            );
        }
        let requested = args.get("trigger_id").filter(|v| !v.is_null());
        let id = requested.and_then(Value::as_str).map(str::trim);
        let mut result = json!({"now":Utc::now().to_rfc3339_opts(SecondsFormat::Millis,true),"timeZone":iana_time_zone::get_timezone().unwrap_or_else(|_|chrono::Local::now().format("%:z").to_string())});
        if requested.is_some() && id.is_none_or(|v| v.parse::<i64>().is_err()) {
            return Ok("Provide a trigger_id from this bot's trigger_info listing.".into());
        }
        let mut stmt = tx.prepare_cached(&format!(
            "{ROUTINE} AND bot=?1 AND (?2 IS NULL OR id=?2) ORDER BY created DESC,id DESC LIMIT 100"
        ))?;
        let records = stmt
            .query_map(params![bot, id], wire)?
            .collect::<Result<Vec<_>>>()?;
        drop(stmt);
        if id.is_some() {
            if let Some(row) = records.into_iter().next() {
                result["trigger"] = describe(&tx, row, true)?;
            } else {
                result["error"] = json!("No trigger with that id belongs to this bot.");
                result["missing"] = json!(true);
            }
        } else {
            result["triggers"] = json!(
                records
                    .into_iter()
                    .map(|r| describe(&tx, r, false))
                    .collect::<Result<Vec<_>>>()?
            );
        }
        tx.commit()?;
        Ok(result.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history::Thread, jobs::End, room::Turn, routines::RoutinePatch};
    #[test]
    fn listing_scopes_full_text_and_limits_recent_fires()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let temp = tempfile::tempdir()?;
        let mut db = Workspace::open(&temp.path().join("triggers.db"))?;
        let a = db.create_bot("Review")?;
        let b = db.create_bot("Desk")?;
        let test_secret = "sk-example_private_fixture";
        for (owner, title) in [(a, "Report"), (b, "Unrelated plan")] {
            let request: RoutinePatch = serde_json::from_value(
                json!({"botId":owner.to_string(),"name":title,"prompt":format!("{} {test_secret}","X".repeat(2001)),"schedule":{"type":"daily","time":"09:00","weekdays":[1,5]}}),
            )?;
            db.save_routine(None, request, 1_000_000)?;
        }
        for i in 0..12 {
            db.0.execute("INSERT INTO routine_runs(routine,bot,name,prompt,trigger,scheduled,created,status,output) VALUES(1,?1,'Report','Report','manual',?2,?2,'completed',?3)",params![a,i*1000,format!("Result {i} {test_secret}")])?;
        }
        let turn = db.start_turn(Thread::Bot(a), Turn::single(a))?;
        let read = |args: Value| -> Value {
            serde_json::from_str(&db.trigger_info(turn.id(), &args).unwrap()).unwrap()
        };
        let menu = read(json!({}));
        let list = menu["triggers"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["instructionsTruncated"], true);
        assert_eq!(list[0]["instructionsRedacted"], true);
        assert_eq!(list[0]["schedule"]["weekdays"], json!(["monday", "friday"]));
        let detail = read(json!({"trigger_id":"1"}));
        let r = &detail["trigger"];
        assert_eq!(r["recentFires"].as_array().unwrap().len(), 10);
        assert_eq!(r["recentFires"][0]["id"], "12");
        assert_eq!(r["recentFires"][9]["id"], "3");
        assert_eq!(r["instructionsTruncated"], false);
        assert!(!detail.to_string().contains(test_secret));
        let other = read(json!({"trigger_id":"2"}));
        assert_eq!(other["missing"], true);
        assert!(!other.to_string().contains("Unrelated"));
        let id = turn.id();
        db.end_turn(turn, None, End::Completed, "done")?;
        assert!(db.trigger_info(id, &json!({})).is_err());
        Ok(())
    }
}
