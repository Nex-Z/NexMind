use crate::{Workspace, history::Thread};
#[path = "routine_calendar.rs"]
mod calendar;
#[path = "routine_cron.rs"]
mod cron;
pub use cron::CronPlan;
#[path = "routine_tool_schedule.rs"]
mod tool_schedule;
#[path = "routine_tools.rs"]
mod tools;
pub(crate) use tools::schema as trigger_schema;
#[path = "trigger_info.rs"]
mod trigger_info;
pub(crate) use trigger_info::schema as trigger_info_schema;
#[path = "routine_history.rs"]
mod history;
#[path = "routine_intervals.rs"]
mod intervals;
use calendar::Daily;
pub(crate) use calendar::resolve as wall_time;
pub use history::HistoryFilter;
pub use intervals::{IntervalPattern, WindowHours};
#[path = "routine_waits.rs"]
mod waits;
use rusqlite::{
    Connection, OptionalExtension, Result, Row, Transaction, TransactionBehavior, params,
};
use serde::Deserialize;
use serde_json::{Value, json};
pub(crate) use waits::{initialize as initialize_waits, settled as settle_question};

const MAX_DATE: i64 = 8_640_000_000_000_000;
const CATCH_UP: i64 = 12 * 60 * 60_000;

#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum Schedule {
    Once {
        at: i64,
    },
    Interval(IntervalPattern),
    Cron(CronPlan),
    Daily {
        time: String,
        #[serde(default)]
        weekdays: Vec<i64>,
    },
}
impl Schedule {
    pub(crate) fn validate_definition(&self) -> Result<()> {
        self.fields().map(|_| ())
    }
    fn fields(&self) -> Result<(i64, Option<i64>, Option<Daily>)> {
        match self {
            Self::Once { at } if (0..=MAX_DATE).contains(at) => Ok((*at, None, None)),
            Self::Interval(p) => {
                let i = p.validated()?;
                Ok((i.anchor, Some(i.minutes), None))
            }
            Self::Cron(_) => Ok((0, None, None)),
            Self::Daily { time, weekdays } => Ok((0, None, Some(Daily::parse(time, weekdays)?))),
            _ => Err(rusqlite::Error::InvalidQuery),
        }
    }
    pub fn next_after(&self, after: i64) -> Result<Option<i64>> {
        if let Self::Cron(p) = self {
            return Ok(p.next(after));
        }
        if let Self::Interval(pattern) = self {
            return Ok(pattern.validated()?.next(after));
        }
        let (anchor, minutes, daily) = self.fields()?;
        Ok(match daily {
            Some(d) => d.next(&chrono::Local, after),
            None => next(anchor, minutes, after),
        })
    }
}
fn next(anchor: i64, minutes: Option<i64>, after: i64) -> Option<i64> {
    if anchor > after {
        return Some(anchor);
    }
    let period = minutes? * 60_000;
    let result = anchor + ((after - anchor) / period + 1) * period;
    (result <= MAX_DATE).then_some(result)
}
pub(crate) fn wire(r: &Row) -> Result<Value> {
    let anchor: i64 = r.get(5)?;
    let minutes: Option<i64> = r.get(6)?;
    let mut schedule = if let Some(expression) = r.get::<_, Option<String>>(13)? {
        json!({"type":"cron","expression":expression,"timeZone":r.get::<_,String>(14)?})
    } else if let Some(time) = r.get::<_, Option<String>>(10)? {
        let days: String = r.get(11)?;
        json!({"type":"daily","time":time,"weekdays":serde_json::from_str::<Vec<i64>>(&days).map_err(|_|rusqlite::Error::InvalidQuery)?})
    } else {
        minutes.map_or_else(
            || json!({"type":"once","at":anchor}),
            |n| json!({"type":"interval","anchorAt":anchor,"everyMinutes":n}),
        )
    };
    if let Some(raw) = r.get::<_, Option<String>>(12)? {
        let fields: serde_json::Map<String, Value> =
            serde_json::from_str(&raw).map_err(|_| rusqlite::Error::InvalidQuery)?;
        schedule
            .as_object_mut()
            .ok_or(rusqlite::Error::InvalidQuery)?
            .extend(fields);
    }
    let mut result = json!({"id":r.get::<_,i64>(0)?.to_string(),"botId":r.get::<_,i64>(1)?.to_string(),"name":r.get::<_,String>(2)?,"prompt":r.get::<_,String>(3)?,
        "enabled":r.get::<_,bool>(4)?,"schedule":schedule,"nextRunAt":r.get::<_,Option<i64>>(7)?,"createdAt":r.get::<_,i64>(8)?,"updatedAt":r.get::<_,i64>(9)?,"target":"bot","runOn":"maus"});
    result["durationMinutes"] = json!(r.get::<_, f64>(18)?.round().clamp(5., 240.) as i64);
    if let Some(id) = r.get::<_, Option<i64>>(16)? {
        result["resultsThreadId"] = json!(Thread::Bot(id).wire_id());
    }
    if r.get::<_, bool>(17)? {
        result["target"] = json!("room-goal");
    }
    if let Some(room) = r.get::<_, Option<i64>>(15)? {
        result["target"] = json!("room-goal");
        result["groupId"] = json!(room.to_string());
    }
    Ok(result)
}
pub(crate) fn quiet_report(output: &str, attached: bool) -> bool {
    let last = output.trim().lines().last().unwrap_or_default();
    let marker = last.trim_matches(|c: char| c.is_whitespace() || "*_`\"'.!-".contains(c));
    (output.trim().is_empty() && !attached) || marker.eq_ignore_ascii_case("nothing new")
}
fn run_wire(r: &Row) -> Result<Value> {
    let t: Option<i64> = r.get(8)?;
    let mut result = json!({"id":r.get::<_,i64>(0)?.to_string(),"routineId":r.get::<_,Option<i64>>(1)?.map(|n|n.to_string()),"botId":r.get::<_,i64>(2)?.to_string(),
        "name":r.get::<_,String>(3)?,"routineName":r.get::<_,String>(3)?,"target":"bot","runOn":"maus","manual":r.get::<_,String>(4)?=="manual","triggerSource":r.get::<_,String>(4)?,"prompt":r.get::<_,String>(13)?,"startedAt":r.get::<_,Option<i64>>(14)?,"workedMs":r.get::<_,i64>(15)?,"waitedMs":r.get::<_,i64>(16)?,"attention":r.get::<_,Option<String>>(17)?,"scheduledFor":r.get::<_,i64>(5)?,"createdAt":r.get::<_,i64>(6)?,
        "status":r.get::<_,String>(7)?,"threadId":t.map(|id|Thread::Bot(id).wire_id()),"finishedAt":r.get::<_,Option<i64>>(9)?,
        "output":r.get::<_,Option<String>>(10)?,"skippedCount":r.get::<_,i64>(11)?,"seenAt":r.get::<_,Option<i64>>(12)?});
    if let Some(state) = r.get::<_, Option<String>>(23)? {
        match state.as_str() {
            "posted" => {
                if let (Some(destination), Some(message)) =
                    (r.get::<_, Option<i64>>(24)?, r.get::<_, Option<i64>>(25)?)
                {
                    let thread = Thread::Bot(destination);
                    result["report"] = json!({"state":state,"threadId":thread.wire_id(),"messageId":thread.message_id(message)});
                }
            }
            "quiet" | "pending" => result["report"] = json!({"state":state}),
            _ => return Err(rusqlite::Error::InvalidQuery),
        }
    }
    if let Some(id) = r.get::<_, Option<i64>>(22)? {
        result["resultsThreadId"] = json!(Thread::Bot(id).wire_id());
    }
    if r.get::<_, bool>(26)? {
        result["target"] = json!("room-goal");
        if result["status"] == "waiting" && result["attention"].is_string() {
            result["goalStatus"] = json!("needs-input");
        }
    }
    if let Some(decision) = r.get::<_, Option<String>>(27)? {
        result["goalStatus"] = json!(decision);
    }
    if let Some(room) = r.get::<_, Option<i64>>(20)? {
        result["target"] = json!("room-goal");
        result["groupId"] = json!(room.to_string());
        result["threadId"] = json!(
            r.get::<_, Option<i64>>(21)?
                .map(|id| Thread::Channel(id).wire_id())
        );
    }
    if result["target"] == "room-goal" && result["status"] == "cancelled" {
        result["goalStatus"] = json!("stopped");
    }
    if let Some(reason) = r.get::<_, Option<String>>(18)? {
        result["error"] = json!(reason);
    }
    if let Some(source) = r.get::<_, Option<String>>(19)? {
        let source: Value =
            serde_json::from_str(&source).map_err(|_| rusqlite::Error::InvalidQuery)?;
        result["webhookId"] = source["webhookId"].clone();
        result["deliveryId"] = source["deliveryId"].clone();
        if source["byPerson"] == 1 {
            result["byPerson"] = json!(true);
        }
    }
    Ok(result)
}
pub(crate) const ROUTINE: &str = "SELECT id,bot,name,prompt,enabled,anchor,minutes,next_at,created,updated,(SELECT clock FROM routine_calendar WHERE routine=routines.id),(SELECT weekdays FROM routine_calendar WHERE routine=routines.id),(SELECT restrictions FROM routine_intervals WHERE routine=routines.id),(SELECT expression FROM routine_cron WHERE routine=routines.id),(SELECT zone FROM routine_cron WHERE routine=routines.id),(SELECT room FROM routine_goal_rooms WHERE routine=routines.id),(SELECT thread FROM routine_destinations WHERE routine=routines.id),EXISTS(SELECT 1 FROM routine_solo_goals WHERE routine=routines.id),coalesce((SELECT duration FROM restored_routines WHERE id=routines.id),30) FROM routines WHERE id NOT IN(SELECT id FROM removed_routines)";
const RUN: &str = "SELECT id,routine,bot,name,trigger,scheduled,created,status,thread,finished,output,skipped,seen,prompt,(SELECT min(j.started) FROM routine_steps s JOIN job_runs j ON j.id=s.job WHERE s.run=routine_runs.id) AS started,
    (SELECT coalesce(sum(max(0,coalesce(j.finished,CAST(unixepoch('subsec')*1000 AS INTEGER))-j.started)),0) FROM routine_steps s JOIN job_runs j ON j.id=s.job WHERE s.run=routine_runs.id) AS worked,
    (SELECT coalesce(sum(max(0,coalesce(ended,CAST(unixepoch('subsec')*1000 AS INTEGER))-since)),0) FROM routine_waits w WHERE w.run=routine_runs.id) AS waited,
    (SELECT m.body FROM routine_waits w JOIN messages m ON w.question=m.id WHERE w.run=routine_runs.id AND w.ended IS NULL) AS attention,
    coalesce((SELECT reason FROM routine_cancellation_reasons WHERE run=routine_runs.id),
        (SELECT '频道目标完成前，负责执行的进程已退出。' FROM job_runs j JOIN routine_goal_runs g ON g.run=routine_runs.id
         WHERE j.id=routine_runs.job AND j.outcome='interrupted')),(SELECT json_object('webhookId',webhook,'deliveryId',delivery,'byPerson',by_person) FROM webhook_run_sources WHERE run=routine_runs.id),(SELECT room FROM routine_goal_runs WHERE run=routine_runs.id),(SELECT task FROM routine_goal_runs WHERE run=routine_runs.id),(SELECT thread FROM routine_run_destinations WHERE run=routine_runs.id),
    (SELECT state FROM routine_reports WHERE run=routine_runs.id),(SELECT destination FROM routine_reports WHERE run=routine_runs.id),
    (SELECT message FROM routine_reports WHERE run=routine_runs.id),EXISTS(SELECT 1 FROM routine_solo_goal_runs WHERE run=routine_runs.id),(SELECT state FROM solo_goal_terminal_states WHERE run=routine_runs.id) FROM routine_runs";
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RoutinePatch {
    pub name: Option<String>,
    pub prompt: Option<String>,
    pub bot_id: Option<String>,
    pub schedule: Option<Schedule>,
    pub enabled: Option<bool>,
    pub duration_minutes: Option<f64>,
    pub target: Option<String>,
    #[serde(default, deserialize_with = "destination_patch")]
    pub group_id: Option<Option<String>>,
    pub run_on: Option<String>,
    #[serde(default, deserialize_with = "destination_patch")]
    pub results_thread_id: Option<Option<String>>,
}
fn destination_patch<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(input).map(Some)
}
fn short(input: &str, limit: usize) -> Result<String> {
    let value = input.trim();
    if value.is_empty() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut units = 0;
    Ok(value
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= limit
        })
        .collect())
}
/// SQLite cannot drop a column-level UNIQUE constraint in place. Rebuild the
/// parent with foreign keys temporarily disabled so children retain their IDs.
pub(crate) fn migrate_shared_threads(conn: &mut Connection) -> Result<()> {
    const OLD: &str = "thread INTEGER UNIQUE REFERENCES direct_threads";
    const NEW: &str = "thread INTEGER REFERENCES direct_threads";
    let schema = |c: &Connection| -> Result<Option<String>> {
        c.query_row(
            "SELECT sql FROM sqlite_schema WHERE type='table' AND name='routine_runs'",
            [],
            |r| r.get(0),
        )
        .optional()
    };
    if !schema(conn)?.is_some_and(|s| s.contains(OLD)) {
        return Ok(());
    }
    conn.execute_batch("PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON;")?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(sql) = schema(&tx)?.filter(|s| s.contains(OLD)) {
        let indexes = tx.prepare("SELECT sql FROM sqlite_schema WHERE tbl_name='routine_runs' AND type IN ('index','trigger') AND sql IS NOT NULL ORDER BY rowid")?
            .query_map([], |r| r.get::<_,String>(0))?.collect::<Result<Vec<_>>>()?;
        let sequence: Option<i64> = tx
            .query_row(
                "SELECT seq FROM sqlite_sequence WHERE name='routine_runs'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        tx.execute_batch("ALTER TABLE routine_runs RENAME TO routine_runs_legacy")?;
        tx.execute_batch(&sql.replace(OLD, NEW))?;
        tx.execute_batch("INSERT INTO routine_runs SELECT * FROM routine_runs_legacy; DROP TABLE routine_runs_legacy;")?;
        for ddl in indexes {
            tx.execute_batch(&ddl)?;
        }
        if let Some(high) = sequence {
            tx.execute(
                "UPDATE sqlite_sequence SET seq=max(seq,?) WHERE name='routine_runs'",
                [high],
            )?;
        }
        if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
            return Err(rusqlite::Error::InvalidQuery);
        }
    }
    tx.commit()?;
    conn.execute_batch("PRAGMA legacy_alter_table=OFF; PRAGMA foreign_keys=ON;")
}

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    let had_sources: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='webhook_run_sources')",
        [],
        |r| r.get(0),
    )?;
    let old_settlement: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='trigger' AND name='settle_routine' AND instr(sql,'NEW.room')=0)",
        [], |row| row.get(0))?;
    let overwrites_cancelled: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='settle_routine' AND instr(sql,'AND finished IS NULL')=0)",
        [], |row| row.get(0))?;
    if old_settlement || overwrites_cancelled {
        tx.execute_batch("DROP TRIGGER settle_routine")?;
    }
    if tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='queue_routine_report' AND instr(sql,'NEW.trigger=''webhook''')=0)", [], |r|r.get::<_,bool>(0))? {
        tx.execute_batch("DROP TRIGGER queue_routine_report")?;
    }
    let had_destination_cleanup: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='discard_missing_report_destination')", [], |r|r.get(0))?;
    let cascades_destination: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_list('routine_destinations') WHERE [table]='direct_threads')",
        [], |row| row.get(0))?;
    if cascades_destination {
        tx.execute_batch(
            "ALTER TABLE routine_destinations RENAME TO previous_routine_destinations",
        )?;
    }
    tx.execute_batch(include_str!("routines.sql"))?;
    if cascades_destination {
        tx.execute_batch("INSERT INTO routine_destinations SELECT routine,thread FROM previous_routine_destinations;
            DROP TABLE previous_routine_destinations")?;
    }
    if !had_destination_cleanup {
        tx.execute(
            "DELETE FROM routine_reports WHERE state='pending' AND destination IS NULL",
            [],
        )?;
    }
    if old_settlement {
        tx.execute("UPDATE routine_runs SET output=(SELECT m.body FROM job_runs j JOIN channel_messages m ON m.id=j.room WHERE j.id=routine_runs.job)
            WHERE output IS NULL AND finished IS NOT NULL AND id IN(SELECT run FROM routine_goal_runs)",[])?;
    }
    if !had_sources {
        tx.execute("INSERT INTO webhook_run_sources(run,webhook,delivery,by_person)
            SELECT d.run,d.webhook,d.delivery,0 FROM webhook_deliveries d JOIN routine_runs r ON r.id=d.run",[])?;
    }
    Ok(())
}

impl Workspace {
    fn routine_defs(&self) -> Result<Vec<Value>> {
        self.0
            .prepare_cached(&format!(
                "{ROUTINE} AND bot IN(SELECT id FROM visible_bots) ORDER BY created DESC,id DESC"
            ))?
            .query_map([], wire)?
            .collect()
    }
    pub fn routines(&self) -> Result<Value> {
        self.routines_for(None)
    }
    pub fn routines_for(&self, routine: Option<i64>) -> Result<Value> {
        let records = self.routine_defs()?;
        let filter = if routine.is_some() {
            "AND routine=?1 ORDER BY scheduled DESC,id DESC"
        } else {
            "ORDER BY scheduled DESC,id DESC LIMIT 200"
        };
        let runs = self
            .0
            .prepare_cached(&format!(
                "{RUN} WHERE bot IN(SELECT id FROM visible_bots) {filter}"
            ))?
            .query_map(rusqlite::params_from_iter(routine), run_wire)?
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"routines":records,"runs":runs}))
    }
    pub fn save_routine(&self, id: Option<i64>, p: RoutinePatch, now: i64) -> Result<Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let row = save_definition(&tx, id, p, now)?;
        tx.commit()?;
        Ok(row)
    }
}

pub(crate) fn save_definition(
    tx: &Transaction,
    id: Option<i64>,
    p: RoutinePatch,
    now: i64,
) -> Result<Value> {
    if p.target
        .as_deref()
        .is_some_and(|v| v != "bot" && v != "room-goal")
        || p.run_on.as_deref().is_some_and(|v| v != "maus")
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let old = match id {
        Some(id) => tx.query_row(
            &format!("{ROUTINE} AND id=? AND bot IN(SELECT id FROM visible_bots)"),
            [id],
            wire,
        )?,
        None => Value::Null,
    };
    let bot = p
        .bot_id
        .as_deref()
        .or(old["botId"].as_str())
        .and_then(|v| v.parse::<i64>().ok())
        .ok_or(rusqlite::Error::InvalidQuery)?;
    tx.query_row("SELECT 1 FROM visible_bots WHERE id=?", [bot], |_| Ok(()))?;
    let is_goal = p.target.as_deref().or(old["target"].as_str()) == Some("room-goal");
    let group = p
        .group_id
        .as_ref()
        .map(|id| id.as_deref())
        .unwrap_or_else(|| old["groupId"].as_str());
    let goal_room = if let Some(group) = group.filter(|_| is_goal) {
        let room = group
            .parse::<i64>()
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        tx.query_row(
            "SELECT 1 FROM channel_members WHERE channel=? AND bot=?",
            params![room, bot],
            |_| Ok(()),
        )?;
        Some(room)
    } else {
        None
    };
    let name = short(
        p.name
            .as_deref()
            .or(old["name"].as_str())
            .unwrap_or_default(),
        80,
    )?;
    let prompt = short(
        p.prompt
            .as_deref()
            .or(old["prompt"].as_str())
            .unwrap_or_default(),
        20_000,
    )?;
    let enabled = p
        .enabled
        .unwrap_or_else(|| old["enabled"].as_bool().unwrap_or(true));
    let changed = p.schedule.is_some() || old["enabled"] != enabled;
    let mut schedule = p
        .schedule
        .or_else(|| serde_json::from_value(old["schedule"].clone()).ok())
        .ok_or(rusqlite::Error::InvalidQuery)?;
    let restrictions = if let Schedule::Interval(pattern) = &mut schedule {
        pattern.inherit(&old["schedule"])?;
        let restrictions = pattern.restrictions()?;
        restrictions
            .as_object()
            .is_some_and(|r| !r.is_empty())
            .then(|| restrictions.to_string())
    } else {
        None
    };
    let (anchor, minutes, daily) = schedule.fields()?;
    if let Schedule::Cron(plan) = &schedule
        && changed
        && plan.next(now).is_none()
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let due = if !enabled {
        None
    } else if changed {
        Some(
            schedule
                .next_after(now)?
                .ok_or(rusqlite::Error::InvalidQuery)?,
        )
    } else {
        old["nextRunAt"].as_i64()
    };
    let id=tx.query_row("INSERT INTO routines(id,bot,name,prompt,enabled,anchor,minutes,next_at,created,updated) VALUES(?,?,?,?,?,?,?,?,?9,?9)
            ON CONFLICT(id) DO UPDATE SET bot=excluded.bot,name=excluded.name,prompt=excluded.prompt,enabled=excluded.enabled,
            anchor=excluded.anchor,minutes=excluded.minutes,next_at=excluded.next_at,updated=max(routines.updated+1,excluded.updated) RETURNING id",params![id,bot,name,prompt,enabled,anchor,minutes,due,now],|r|r.get::<_,i64>(0))?;
    if let Some(minutes) = p.duration_minutes {
        let minutes = if minutes == 0. {
            30.
        } else {
            minutes.round().clamp(5., 240.)
        };
        tx.execute("INSERT INTO restored_routines(id,duration) VALUES(?,?) ON CONFLICT(id) DO UPDATE SET duration=excluded.duration",params![id,minutes])?;
    }
    if p.results_thread_id.is_some() || is_goal || old["botId"].as_str() != Some(&bot.to_string()) {
        tx.execute("DELETE FROM routine_destinations WHERE routine=?", [id])?;
        if let Some(Some(wire)) = p.results_thread_id {
            let Some(Thread::Bot(thread)) = Thread::from_wire(&wire) else {
                return Err(rusqlite::Error::InvalidQuery);
            };
            if is_goal {
                return Err(rusqlite::Error::InvalidQuery);
            }
            tx.query_row("SELECT 1 FROM visible_direct_threads WHERE id=? AND bot=? AND NOT EXISTS(SELECT 1 FROM routine_runs WHERE thread=?)",
                params![thread,bot,thread], |_| Ok(()))?;
            tx.execute(
                "INSERT INTO routine_destinations VALUES(?,?)",
                params![id, thread],
            )?;
        }
    }
    if is_goal && goal_room.is_none() {
        tx.execute("INSERT OR IGNORE INTO routine_solo_goals VALUES(?)", [id])?;
    } else {
        tx.execute("DELETE FROM routine_solo_goals WHERE routine=?", [id])?;
    }
    if let Some(room) = goal_room {
        tx.execute("INSERT INTO routine_goal_rooms VALUES(?,?) ON CONFLICT(routine) DO UPDATE SET room=excluded.room",params![id,room])?;
    } else {
        tx.execute("DELETE FROM routine_goal_rooms WHERE routine=?", [id])?;
    }
    if let (Some(daily), Schedule::Daily { time, .. }) = (daily, &schedule) {
        tx.execute("INSERT INTO routine_calendar VALUES(?,?,?) ON CONFLICT(routine) DO UPDATE SET clock=excluded.clock,weekdays=excluded.weekdays",params![id,time,json!(daily.days()).to_string()])?;
    } else {
        tx.execute("DELETE FROM routine_calendar WHERE routine=?", [id])?;
    }
    if let Schedule::Cron(plan) = &schedule {
        tx.execute("INSERT INTO routine_cron VALUES(?,?,?) ON CONFLICT(routine) DO UPDATE SET expression=excluded.expression,zone=excluded.zone",params![id,plan.expression,plan.zone.name()])?;
    } else {
        tx.execute("DELETE FROM routine_cron WHERE routine=?", [id])?;
    }
    if let Some(raw) = restrictions {
        tx.execute("INSERT INTO routine_intervals(routine,restrictions) VALUES(?,?) ON CONFLICT(routine) DO UPDATE SET restrictions=excluded.restrictions", params![id,raw])?;
    } else {
        tx.execute("DELETE FROM routine_intervals WHERE routine=?", [id])?;
    }
    if p.enabled == Some(false) {
        history::cancel_pending(tx, id, false)?;
    }
    tx.query_row(&format!("{ROUTINE} AND id=?"), [id], wire)
}

fn routine_task_title(name: &str, created: i64) -> Result<String> {
    let local = chrono::DateTime::from_timestamp_millis(created)
        .ok_or(rusqlite::Error::InvalidQuery)?
        .with_timezone(&chrono::Local);
    let suffix = format!(" · {}", local.format("%b %-d, %-I:%M %p"));
    let prefix = short(name, 80 - suffix.encode_utf16().count())?;
    Ok(format!("{}{suffix}", prefix.trim_end()))
}

fn record(
    tx: &Transaction,
    id: i64,
    trigger: &str,
    scheduled: i64,
    now: i64,
    skipped: i64,
) -> Result<i64> {
    let (bot, name, prompt): (i64, String, String) = tx.query_row(
        "SELECT bot,name,prompt FROM routines WHERE id=? AND id NOT IN(SELECT id FROM removed_routines) AND bot IN (SELECT id FROM visible_bots)",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let busy:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM routine_runs WHERE routine=? AND status IN('queued','running','waiting'))",[id],|r|r.get(0))?;
    let overlap = busy
        && trigger == "schedule"
        && tx.query_row(
            "SELECT minutes IS NOT NULL OR EXISTS(SELECT 1 FROM routine_calendar c WHERE c.routine=routines.id) OR EXISTS(SELECT 1 FROM routine_cron c WHERE c.routine=routines.id),(SELECT thread FROM routine_destinations WHERE routine=routines.id),EXISTS(SELECT 1 FROM routine_solo_goals WHERE routine=routines.id) FROM routines WHERE id=?",
            [id],
            |r| r.get::<_, bool>(0),
        )?;
    let skipped = if overlap { skipped.max(1) } else { skipped };
    let status = if skipped > 0 { "missed" } else { "queued" };
    let number=tx.query_row("INSERT INTO routine_runs(routine,bot,name,prompt,trigger,scheduled,created,status,skipped,finished)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,CASE WHEN ?8='queued' THEN NULL ELSE ?7 END) RETURNING id",
        params![id,bot,name,prompt,trigger,scheduled,now,status,skipped],|r|r.get::<_,i64>(0))?;
    tx.execute(
        "INSERT INTO routine_run_destinations(run,thread)
        SELECT ?1,coalesce(t.id,m.id) FROM resolved_main_threads m
        LEFT JOIN routine_destinations d ON d.routine=?2
        LEFT JOIN visible_direct_threads t ON t.id=d.thread AND t.bot=m.bot
            AND substr(t.name,-10)!=' · Results' AND t.name!=?4
            AND NOT EXISTS(SELECT 1 FROM routine_runs execution WHERE execution.thread=t.id)
        WHERE m.bot=?3 AND NOT EXISTS(SELECT 1 FROM routine_solo_goals WHERE routine=?2) AND NOT EXISTS(SELECT 1 FROM routine_goal_rooms WHERE routine=?2)",
        params![
            number,
            id,
            bot,
            crate::tasks::task_title(&format!("{name} · Results"))
        ],
    )?;
    tx.execute(
        "INSERT INTO routine_solo_goal_runs SELECT ?1 FROM routine_solo_goals WHERE routine=?2",
        params![number, id],
    )?;
    let room: Option<i64> = tx
        .query_row(
            "SELECT room FROM routine_goal_rooms WHERE routine=?",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(room) = room {
        let missing_lead = status == "queued"
            && !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM channel_members WHERE channel=? AND bot=?)",
                params![room, bot],
                |row| row.get::<_, bool>(0),
            )?;
        if missing_lead {
            tx.execute(
                "UPDATE routine_runs SET status='failed',finished=? WHERE id=?",
                params![now, number],
            )?;
            tx.execute(
                "INSERT INTO routine_cancellation_reasons(run,reason) VALUES(?,?)",
                params![number, "指定频道或该频道的负责人已不存在。"],
            )?;
        }
        tx.execute(
            "INSERT INTO routine_goal_runs(run,room) VALUES(?,?)",
            params![number, room],
        )?;
    } else if status == "queued" {
        queue_run(
            tx,
            bot,
            &routine_task_title(&name, now)?,
            &prompt,
            number,
            None,
        )?;
    }
    Ok(number)
}

pub(crate) fn queue_run(
    tx: &Transaction,
    bot: i64,
    name: &str,
    prompt: &str,
    number: i64,
    previous: Option<i64>,
) -> Result<()> {
    let thread = match previous {
        Some(thread) => thread,
        None => crate::tasks::insert_task(tx, bot, name)?,
    };
    tx.execute(
        "UPDATE routine_runs SET thread=? WHERE id=?",
        params![thread, number],
    )?;
    tx.execute(
        "INSERT INTO bot_queue(bot,body) VALUES(?,?)",
        params![thread, prompt],
    )?;
    let line = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO direct_sends(thread,send_id,line) VALUES(?,?,?)",
        params![thread, format!("routine_run_{number}"), line],
    )?;
    Ok(())
}

impl Workspace {
    pub fn run_routine(&self, id: i64, now: i64) -> Result<Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let run = record(&tx, id, "manual", now, now, 0)?;
        let row = tx.query_row(&format!("{RUN} WHERE id=?"), [run], run_wire)?;
        tx.commit()?;
        Ok(row)
    }
    pub fn next_routine_at(&self) -> Result<Option<i64>> {
        self.0.query_row("SELECT min(next_at) FROM routines WHERE enabled AND next_at IS NOT NULL AND bot IN(SELECT id FROM visible_bots)",[],|r|r.get(0))
    }
    pub fn dispatch_routine(&self, now: i64) -> Result<bool> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let entry=tx.query_row(&format!("{ROUTINE} AND enabled AND next_at<=? AND bot IN(SELECT id FROM visible_bots) ORDER BY next_at,id LIMIT 1"),[now],wire).optional()?;
        let Some(entry) = entry else {
            return Ok(false);
        };
        let id = entry["id"]
            .as_str()
            .and_then(|s| s.parse::<i64>().ok())
            .ok_or(rusqlite::Error::InvalidQuery)?;
        let first = entry["nextRunAt"]
            .as_i64()
            .ok_or(rusqlite::Error::InvalidQuery)?;
        let schedule: Schedule = serde_json::from_value(entry["schedule"].clone())
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        let (newest, older) = match &schedule {
            Schedule::Daily { time, weekdays } => {
                Daily::parse(time, weekdays)?.passed(&chrono::Local, first, now)?
            }
            Schedule::Interval(p) => p.validated()?.passed(first, now),
            Schedule::Cron(plan) => plan.passed(first, now),
            Schedule::Once { .. } => (first, 0),
        };
        if now - newest > CATCH_UP {
            record(&tx, id, "schedule", first, now, older + 1)?;
        } else {
            if older > 0 {
                record(&tx, id, "schedule", first, now, older)?;
            }
            record(&tx, id, "schedule", newest, now, 0)?;
        }
        let following = schedule.next_after(newest)?;
        tx.execute(
            "UPDATE routines SET next_at=?,enabled=? WHERE id=?",
            params![following, following.is_some(), id],
        )?;
        tx.commit()?;
        Ok(true)
    }
    pub fn mark_routine_seen(&self, id: i64, now: i64) -> Result<Value> {
        if self.0.execute("UPDATE routine_runs SET seen=coalesce(seen,?2) WHERE id=?1 AND bot IN(SELECT id FROM visible_bots)",params![id,now])?==0 {return Err(rusqlite::Error::QueryReturnedNoRows);}
        self.0
            .query_row(&format!("{RUN} WHERE id=?"), [id], run_wire)
    }

    pub fn webhook_panel_runs(
        &self,
        webhook: &str,
        retained: &[i64],
        now: i64,
    ) -> Result<Vec<Value>> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let query = format!("WITH history AS (
            SELECT r.id,r.seen,r.status,row_number() OVER (ORDER BY coalesce(
                (SELECT min(j.started) FROM routine_steps s JOIN job_runs j ON j.id=s.job WHERE s.run=r.id),
                r.scheduled,r.created) DESC,r.id DESC) AS position
            FROM webhook_run_sources w JOIN routine_runs r ON r.id=w.run
            WHERE w.webhook=?1 AND r.bot IN (SELECT id FROM visible_bots))
            {RUN} WHERE id IN (SELECT id FROM history WHERE position<=5 OR
                (seen IS NULL AND status IN ('failed','missed')) OR id IN (SELECT value FROM json_each(?2)))
            ORDER BY coalesce(started,scheduled,created) DESC,id DESC");
        let rows = tx
            .prepare_cached(&query)?
            .query_map(params![webhook, json!(retained).to_string()], run_wire)?
            .collect::<Result<Vec<_>>>()?;
        tx.execute("UPDATE routine_runs SET seen=?2 WHERE seen IS NULL AND status IN ('failed','missed')
            AND bot IN (SELECT id FROM visible_bots) AND id IN (SELECT run FROM webhook_run_sources WHERE webhook=?1)",
            params![webhook,now])?;
        tx.commit()?;
        Ok(rows)
    }
}
pub(crate) fn stamp_task_start(conn: &Connection, thread: Thread, job: i64) -> Result<()> {
    let row = conn
        .query_row(
            "SELECT r.name,r.created,j.started FROM routine_runs r JOIN job_runs j ON j.id=r.job
         WHERE j.id=? AND r.trigger IN ('manual','schedule')",
            [job],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )
        .optional()?;
    if let Some((name, created, started)) = row {
        let before = routine_task_title(&name, created)?;
        let after = routine_task_title(&name, started)?;
        if before != after {
            let (table, id) = match thread {
                Thread::Bot(t) => ("direct_threads", t),
                Thread::Channel(t) => ("room_threads", t),
            };
            conn.execute(
                &format!("UPDATE {table} SET title=? WHERE id=? AND title=?"),
                params![after, id, before],
            )?;
        }
    }
    Ok(())
}
pub(crate) fn claim(conn: &Connection, thread: Thread, job: i64) -> Result<bool> {
    let Thread::Bot(t) = thread else {
        return Ok(false);
    };
    let attached=conn.execute("UPDATE routine_runs SET job=?2,status='running' WHERE thread=?1 AND status='queued' AND job IS NULL
        AND EXISTS(SELECT 1 FROM direct_sends s WHERE s.thread=?1 AND s.send_id='routine_run_'||routine_runs.id AND s.message IS NOT NULL)",params![t,job])?!=0;
    if attached {
        conn.execute(
            "INSERT OR IGNORE INTO solo_goal_anchors(run,message)
            SELECT g.run,s.message FROM routine_solo_goal_runs g JOIN routine_runs r ON r.id=g.run
            JOIN direct_sends s ON s.thread=r.thread AND s.send_id='routine_run_'||r.id
            WHERE r.job=? AND s.message IS NOT NULL",
            [job],
        )?;
        stamp_task_start(conn, thread, job)?;
    }
    let attached = attached || waits::resume(conn, t, job)?;
    if attached {
        conn.execute(
            "INSERT INTO routine_steps SELECT ?1,id FROM routine_runs WHERE job=?1",
            [job],
        )?;
    }
    Ok(attached)
}

impl Workspace {
    pub fn queued_room_goals(&self) -> Result<Vec<(i64, i64)>> {
        self.0
            .prepare_cached(
                "SELECT g.task,r.bot FROM routine_goal_runs g JOIN routine_runs r ON r.id=g.run
            JOIN room_service_plans p ON p.thread=g.task WHERE r.status='queued' ORDER BY r.id",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }
    fn prepare_next_goal(&self, now: i64) -> Result<()> {
        const MISSING: &str = "SELECT r.id,g.task FROM routine_goal_runs g JOIN routine_runs r ON r.id=g.run
            WHERE r.status='queued' AND NOT EXISTS (SELECT 1 FROM channel_members m JOIN visible_bots b ON b.id=m.bot
            WHERE m.channel=g.room AND m.bot=r.bot)";
        let waiting = self
            .0
            .prepare_cached(
                "SELECT 1 FROM routine_goal_runs g JOIN routine_runs r ON r.id=g.run
            WHERE g.task IS NULL AND r.status='queued' LIMIT 1",
            )?
            .exists([])?;
        if !waiting && !self.0.prepare_cached(MISSING)?.exists([])? {
            return Ok(());
        }
        // Reconcile orphaned jobs before consulting the run ledger under the write lock.
        self.live_runs()?;
        const NEXT: &str = "SELECT r.id,g.room,r.bot,r.name,r.prompt FROM routine_goal_runs g
            JOIN routine_runs r ON r.id=g.run WHERE g.task IS NULL AND r.status='queued'
            AND NOT EXISTS (SELECT 1 FROM job_runs j WHERE j.finished IS NULL AND
                (j.bot=r.bot OR j.thread='channel-'||g.room OR j.thread IN
                    (SELECT 'roomtask-'||(-t.id) FROM room_threads t WHERE t.room=g.room AND t.id<0)))
            AND NOT EXISTS (SELECT 1 FROM routine_goal_runs admitted JOIN routine_runs busy ON busy.id=admitted.run
                WHERE admitted.task IS NOT NULL AND busy.status='queued' AND (admitted.room=g.room OR busy.bot=r.bot))
            ORDER BY r.id LIMIT 1";
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let missing = tx
            .prepare_cached(MISSING)?
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
            })?
            .collect::<Result<Vec<_>>>()?;
        for (run, task) in missing {
            if let Some(task) = task {
                tx.execute("DELETE FROM room_service_plans WHERE thread=?", [task])?;
            }
            tx.execute(
                "UPDATE routine_runs SET status='failed',finished=? WHERE id=?",
                params![now, run],
            )?;
            tx.execute(
                "INSERT INTO routine_cancellation_reasons(run,reason) VALUES(?,?)",
                params![run, "指定频道或该频道的负责人已不存在。"],
            )?;
        }
        let next = tx
            .query_row(NEXT, [], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .optional()?;
        if let Some((run, room, bot, name, prompt)) = next {
            let task = crate::room_threads::insert_room_thread(
                &tx,
                room,
                &routine_task_title(&name, now)?,
            )?;
            crate::replies::insert_text(&tx, Thread::Channel(task), &prompt, None)?;
            crate::room_sends::save_plan(
                &tx,
                task,
                &crate::decider::Plan {
                    turns: vec![crate::room::Turn::single(bot)],
                    decision: None,
                },
                None,
            )?;
            tx.execute(
                "UPDATE routine_goal_runs SET task=? WHERE run=?",
                params![task, run],
            )?;
        }
        tx.commit()
    }
    fn flush_routine_report(&self) -> Result<()> {
        if !self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM routine_reports WHERE state='pending')",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            return Ok(());
        }
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        Self::post_next_report(&tx, None)?;
        tx.commit()
    }
    pub(crate) fn post_next_report(
        tx: &Transaction,
        only_destination: Option<i64>,
    ) -> Result<bool> {
        if waits::post_question(tx, only_destination)? {
            return Ok(true);
        }
        let pending = tx.query_row(
            "SELECT r.id,p.destination,r.name,coalesce(r.output,''),r.status,r.routine,r.finished,
                    (SELECT reason FROM routine_cancellation_reasons WHERE run=r.id),
                    EXISTS(SELECT 1 FROM attached_file_calls WHERE run=r.job) FROM routine_reports p
             JOIN routine_runs r ON r.id=p.run JOIN visible_bots b ON b.id=r.bot
             WHERE p.state='pending' AND r.status IN ('completed','failed') AND p.destination IS NOT NULL
             AND (?1 IS NULL OR p.destination=?1)
             AND NOT EXISTS(SELECT 1 FROM job_runs j WHERE j.thread=(CASE WHEN p.destination<0 THEN 'task-'||abs(p.destination) ELSE 'bot-'||p.destination END) AND j.finished IS NULL)
             ORDER BY r.finished,r.id LIMIT 1", [only_destination],
            |row| Ok((row.get::<_,i64>(0)?,row.get::<_,i64>(1)?,row.get::<_,String>(2)?,row.get::<_,String>(3)?,row.get::<_,String>(4)?,
                row.get::<_,Option<i64>>(5)?,row.get::<_,i64>(6)?,row.get::<_,Option<String>>(7)?,row.get::<_,bool>(8)?)),
        ).optional()?;
        if let Some((run, destination, name, output, status, routine, finished, reason, attached)) =
            pending
        {
            let quiet = quiet_report(&output, attached);
            let text = if status == "failed" {
                Some(match reason {
                    Some(detail) if !detail.trim().is_empty() => {
                        format!("这次执行没有完成：{}", detail.trim())
                    }
                    _ => "这次执行没有完成。".to_owned(),
                })
            } else if quiet {
                let previous_failed = tx.query_row(
                    "SELECT r.status='failed' FROM routine_reports p JOIN routine_runs r ON r.id=p.run
                     WHERE p.destination=?1 AND (r.routine=?2 OR EXISTS(SELECT 1 FROM webhook_run_sources a
                        JOIN webhook_run_sources b ON a.webhook=b.webhook WHERE a.run=r.id AND b.run=?3))
                     AND p.message IS NOT NULL ORDER BY p.message DESC LIMIT 1",
                    params![destination,routine,run], |row| row.get::<_,bool>(0),
                ).optional()?.unwrap_or(false);
                previous_failed.then(|| {
                    let time = chrono::DateTime::from_timestamp_millis(finished)
                        .map(|t| {
                            t.with_timezone(&chrono::Local)
                                .format("%H:%M %Z")
                                .to_string()
                        })
                        .unwrap_or_else(|| finished.to_string());
                    format!("已恢复：{name} 已于 {time} 正常完成")
                })
            } else {
                Some(output.trim().to_owned())
            };
            if let Some(text) = text {
                let body = format!("{name}\n\n{text}");
                let body = if status == "completed" && !quiet {
                    crate::attachment_drafts::report_files(tx, run, destination, &body)?
                } else {
                    body
                };
                crate::replies::insert_text(tx, Thread::Bot(destination), &body, None)?;
                let message = tx.last_insert_rowid();
                tx.execute(
                    "INSERT INTO assistant_messages(message) VALUES(?)",
                    [message],
                )?;
                if status == "failed" {
                    crate::direct_reads::incoming(tx, destination, message)?;
                }
                tx.execute(
                    "UPDATE routine_reports SET state='posted',message=? WHERE run=?",
                    params![message, run],
                )?;
            } else {
                tx.execute(
                    "UPDATE routine_reports SET state='quiet' WHERE run=?",
                    [run],
                )?;
            }
            return Ok(true);
        }
        Ok(false)
    }
    pub fn routine_tick(&self, now: i64) -> Result<std::time::Duration> {
        self.tick_check_back(now)?;
        self.flush_routine_report()?;
        // Checking the OS turn lock distinguishes a stopped process from another live desktop.
        let running = self
            .0
            .prepare_cached(
                    "SELECT thread, 0 FROM routine_runs WHERE status='running' AND thread IS NOT NULL
                     UNION SELECT target, 0 FROM peer_jobs WHERE status='running'
                     UNION SELECT g.task, 1 FROM routine_goal_runs g JOIN routine_runs r ON r.id=g.run
                       WHERE r.status='running' AND g.task IS NOT NULL",
            )?
            .query_map([], |r| {
                let id = r.get(0)?;
                Ok(if r.get::<_, bool>(1)? { Thread::Channel(id) } else { Thread::Bot(id) })
            })?
            .collect::<Result<Vec<_>>>()?;
        for thread in running {
            self.turn_running(thread)
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
        }
        self.prepare_next_goal(now)?;
        let Some(due) = self.next_routine_at()? else {
            return Ok(std::time::Duration::from_secs(5));
        };
        if due <= now {
            self.dispatch_routine(now)?;
            self.prepare_next_goal(now)?;
            return Ok(std::time::Duration::from_secs(1));
        }
        Ok(std::time::Duration::from_millis(
            (due - now).clamp(1, 5000) as u64
        ))
    }
}
/// Standalone desktop: the existing database watcher admits a due run through the same queue as the service.
pub async fn desktop_clock(path: std::path::PathBuf) {
    let Ok(Ok(mut db)) = tokio::task::spawn_blocking(move || Workspace::open(&path)).await else {
        eprintln!("例程时钟无法打开工作区");
        return;
    };
    loop {
        let Ok((store, result)) = tokio::task::spawn_blocking(move || {
            let wait = db.routine_tick(chrono::Utc::now().timestamp_millis());
            (db, wait)
        })
        .await
        else {
            return;
        };
        db = store;
        tokio::time::sleep(result.unwrap_or(std::time::Duration::from_secs(5))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{End, QueueClaim};
    #[test]
    fn deleted_destination_drops_pending_report_and_keeps_run_snapshot()
    -> crate::jobs::JobResult<()> {
        for delete_first in [false, true] {
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("deleted.db");
            let mut db = Workspace::open(&path)?;
            let bot = db.create_bot("Reader")?;
            let task = db.create_task(bot, "Reports", false)?;
            let wire = Thread::Bot(task).wire_id();
            db.save_routine(
                None,
                RoutinePatch {
                    bot_id: Some(bot.to_string()),
                    name: Some("Review".into()),
                    prompt: Some("Check".into()),
                    results_thread_id: Some(Some(wire.clone())),
                    schedule: Some(Schedule::Once { at: 100_000 }),
                    ..Default::default()
                },
                0,
            )?;
            let run = db.run_routine(1, 1)?;
            let Some(Thread::Bot(exec)) = Thread::from_wire(run["threadId"].as_str().unwrap())
            else {
                panic!("missing task")
            };
            let QueueClaim::Started(worker) = db.claim_direct_queue(exec)? else {
                panic!("missing turn")
            };
            if delete_first {
                db.delete_tasks(bot, &[task], false)?;
            }
            db.end_turn(
                worker,
                db.latest_message(Thread::Bot(exec))?,
                End::Completed,
                "Filed",
            )?;
            if !delete_first {
                db.delete_tasks(bot, &[task], false)?;
            }
            drop(db);
            let db = Workspace::open(&path)?;
            db.routine_tick(2)?;
            let row = &db.routines()?["runs"][0];
            assert_eq!(row["resultsThreadId"], wire);
            assert_eq!(row["output"], "Filed");
            assert!(row.get("report").is_none());
            assert!(db.latest_message(Thread::Bot(bot))?.is_none());
        }
        Ok(())
    }
    #[test]
    fn failure_then_quiet_reports_recovery_only_once_after_reopen() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("recover.db");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Reader")?;
        db.save_routine(
            None,
            RoutinePatch {
                bot_id: Some(bot.to_string()),
                name: Some("Review".into()),
                prompt: Some("Check".into()),
                schedule: Some(Schedule::Once { at: 100_000 }),
                ..Default::default()
            },
            0,
        )?;
        drop(db);
        for (end, output, reason) in [
            (End::Failed, "", Some("超时")),
            (End::Failed, "", Some("再次超时")),
            (End::Completed, "Nothing new.", None),
            (End::Completed, "NOTHING NEW", None),
        ] {
            let mut db = Workspace::open(&path)?;
            let run = db.run_routine(1, 1)?;
            let Some(Thread::Bot(task)) = Thread::from_wire(run["threadId"].as_str().unwrap())
            else {
                panic!("missing task")
            };
            let QueueClaim::Started(turn) = db.claim_direct_queue(task)? else {
                panic!("missing turn")
            };
            let anchor = db.latest_message(Thread::Bot(task))?;
            db.settle_turn_with_reason(turn, anchor, end, output, reason)?;
            db.flush_routine_report()?;
            let destination = db
                .direct_tasks()?
                .into_iter()
                .find(|t| t.id == bot)
                .unwrap();
            assert_eq!(destination.unread, reason.is_some());
            db.direct_read(bot, Some(bot), crate::direct_reads::ReadAction::Read, None)?;
        }
        let db = Workspace::open(&path)?;
        let rows = db.0.prepare("SELECT p.state,m.body FROM routine_reports p LEFT JOIN messages m ON m.id=p.message ORDER BY run")?
            .query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?)))?.collect::<Result<Vec<_>>>()?;
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows[0].1.as_deref(),
            Some("Review\n\n这次执行没有完成：超时")
        );
        assert_eq!(
            rows[1].1.as_deref(),
            Some("Review\n\n这次执行没有完成：再次超时")
        );
        assert!(
            rows[2]
                .1
                .as_deref()
                .unwrap()
                .contains("已恢复：Review 已于")
        );
        assert_eq!(rows[3], ("quiet".into(), None));
        let page = db
            .wire_page(Thread::Bot(bot), crate::pages::Cursor::Tail, 20)?
            .unwrap();
        let reports: Vec<_> = page["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["automation"].is_object())
            .collect();
        assert_eq!(reports.len(), 3);
        assert_eq!(reports[0]["automation"]["failed"], true);
        assert_eq!(reports[0]["text"], "这次执行没有完成：超时");
        assert_eq!(reports[1]["automation"]["failed"], true);
        assert_eq!(reports[2]["automation"]["recovered"], true);
        Ok(())
    }
    #[test]
    fn webhook_panel_keeps_opening_failures_and_reads_only_its_hook() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let db = Workspace::open(&dir.path().join("panel.db"))?;
        let bot = db.create_bot("Reader")?;
        for id in 1..=9 {
            let hook = if id == 9 { "other" } else { "desk" };
            let status = if id == 1 || id == 9 {
                "failed"
            } else {
                "completed"
            };
            db.0.execute(
                "INSERT INTO routine_runs(id,bot,name,prompt,trigger,scheduled,created,status)
                VALUES(?1,?2,'Desk','Review','webhook',?1,?1,?3)",
                params![id, bot, status],
            )?;
            db.0.execute(
                "INSERT INTO webhook_run_sources VALUES(?1,?2,?1,0)",
                params![id, hook],
            )?;
        }
        let first = db.webhook_panel_runs("desk", &[], 10)?;
        assert_eq!(first.len(), 6);
        assert_eq!(first.last().unwrap()["id"], "1");
        assert!(first.last().unwrap()["seenAt"].is_null());
        assert_eq!(
            db.webhook_panel_runs("desk", &[1], 11)?.last().unwrap()["seenAt"],
            10
        );
        assert_eq!(db.webhook_panel_runs("desk", &[], 12)?.len(), 5);
        assert!(db.webhook_panel_runs("other", &[], 13)?[0]["seenAt"].is_null());
        Ok(())
    }
    #[test]
    fn legacy_results_titles_resolve_to_current_main_at_dispatch() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("legacy.db"))?;
        let bot = db.create_bot("Reader")?;
        let main = db.create_task(bot, "Inbox", false)?;
        db.set_main_thread(bot, Some(main))?;
        let long_name = "Daily".repeat(15);
        for (index, (name, title, fallback)) in [
            ("Review", "Old · Results".to_owned(), true),
            (long_name.as_str(), format!("{long_name} · Results"), true),
            ("Review", "Historical Results".to_owned(), false),
        ]
        .into_iter()
        .enumerate()
        {
            let target = db.create_task(bot, &title, false)?;
            db.save_routine(
                None,
                RoutinePatch {
                    bot_id: Some(bot.to_string()),
                    name: Some(name.into()),
                    prompt: Some("Check".into()),
                    results_thread_id: Some(Some(Thread::Bot(target).wire_id())),
                    schedule: Some(Schedule::Once { at: 100_000 }),
                    ..Default::default()
                },
                0,
            )?;
            let run = db.run_routine(index as i64 + 1, 1)?;
            assert_eq!(
                run["resultsThreadId"],
                Thread::Bot(if fallback { main } else { target }).wire_id()
            );
        }
        Ok(())
    }
    #[test]
    fn replacing_deleted_destination_preserves_prior_run_after_reopen() -> crate::jobs::JobResult<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("reselected.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Reader")?;
        let old = db.create_task(bot, "Previous destination", false)?;
        let old_wire = Thread::Bot(old).wire_id();
        db.save_routine(
            None,
            RoutinePatch {
                bot_id: Some(bot.to_string()),
                name: Some("Review".into()),
                prompt: Some("Check".into()),
                results_thread_id: Some(Some(old_wire.clone())),
                schedule: Some(Schedule::Once { at: 100_000 }),
                ..Default::default()
            },
            0,
        )?;
        let first = db.run_routine(1, 1)?;
        assert_eq!(db.delete_tasks(bot, &[old], false)?.deleted, [old]);
        let records = db.routines_for(Some(1))?;
        assert_eq!(records["routines"][0]["resultsThreadId"], old_wire);
        assert_eq!(
            db.run_routine(1, 2)?["resultsThreadId"],
            Thread::Bot(bot).wire_id()
        );
        let replacement = Thread::Bot(db.create_task(bot, "Replacement", false)?).wire_id();
        db.save_routine(
            Some(1),
            RoutinePatch {
                results_thread_id: Some(Some(replacement.clone())),
                ..Default::default()
            },
            2,
        )?;
        drop(db);
        let db = Workspace::open(&path)?;
        let records = db.routines_for(Some(1))?;
        assert_eq!(records["routines"][0]["resultsThreadId"], replacement);
        let original = records["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == first["id"])
            .unwrap();
        assert_eq!(original["resultsThreadId"], old_wire);
        assert!(db.visible_title(Thread::Bot(old))?.is_none());
        assert_eq!(db.run_routine(1, 3)?["resultsThreadId"], replacement);
        Ok(())
    }
    #[test]
    fn report_delivers_file_once_to_destination_selected_at_dispatch() -> crate::jobs::JobResult<()>
    {
        verify_file_report("Filed")?;
        verify_file_report("")
    }
    fn verify_file_report(caption: &str) -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("destination.db"))?;
        let bot = db.create_bot("Reader")?;
        let task = db.create_task(bot, "Bulletins", false)?;
        let wire = Thread::Bot(task).wire_id();
        db.save_routine(
            None,
            RoutinePatch {
                bot_id: Some(bot.to_string()),
                name: Some("Review".into()),
                prompt: Some("Check".into()),
                results_thread_id: Some(Some(wire.clone())),
                schedule: Some(Schedule::Once { at: 100_000 }),
                ..Default::default()
            },
            0,
        )?;
        let run = db.run_routine(1, 1)?;
        assert_eq!(run["resultsThreadId"], wire);
        let other = db.create_bot("Other")?;
        let invalid = json!({"resultsThreadId":Thread::Bot(other).wire_id()});
        assert!(
            db.save_routine(Some(1), serde_json::from_value(invalid).unwrap(), 2)
                .is_err()
        );
        assert_eq!(
            db.save_routine(Some(1), RoutinePatch::default(), 2)?["resultsThreadId"],
            wire
        );
        let clear = serde_json::from_value(json!({"resultsThreadId":null})).unwrap();
        assert!(
            db.save_routine(Some(1), clear, 3)?
                .get("resultsThreadId")
                .is_none()
        );
        let Some(Thread::Bot(exec)) = Thread::from_wire(run["threadId"].as_str().unwrap()) else {
            panic!("missing execution task")
        };
        let tasks = db.direct_tasks()?;
        let banner = tasks
            .iter()
            .find(|t| t.id == exec)
            .unwrap()
            .execution
            .as_ref()
            .unwrap();
        assert_eq!(
            (banner.name.as_str(), banner.routine, banner.destination),
            ("Review", Some(1), Some(task))
        );
        assert!(
            tasks
                .iter()
                .find(|t| t.id == task)
                .unwrap()
                .execution
                .is_none()
        );
        let QueueClaim::Started(worker) = db.claim_direct_queue(exec)? else {
            panic!("missing turn")
        };
        let anchor = db.latest_message(Thread::Bot(exec))?;
        let source = dir.path().join("brief.txt");
        std::fs::write(&source, b"verified report")?;
        let file = db.stage_draft_file(Thread::Bot(exec), &source)?;
        let tx = db.0.transaction()?;
        crate::attachment_drafts::compose_files(&tx, Thread::Bot(exec), "", &[file])?;
        let path: String = tx.query_row("SELECT path FROM sent_files", [], |r| r.get(0))?;
        tx.commit()?;
        let root = db.memory_root(bot)?;
        std::fs::create_dir_all(root.join("reports"))?;
        let generated = root.join("reports").join("fresh.txt");
        std::fs::write(&generated, b"verified report")?;
        let input = if caption.is_empty() {
            generated.to_str().unwrap()
        } else {
            &path
        };
        assert_eq!(
            db.attach_sent_file(worker.id(), "escape", "../other/secret.txt", None)?,
            "File unavailable in this conversation."
        );
        assert_eq!(
            db.attach_sent_file(worker.id(), "missing", "outside", None)?,
            "File unavailable in this conversation."
        );
        assert_eq!(
            db.attach_sent_file(worker.id(), "file", input, Some(r"folder\review & notes"))?,
            "File sent."
        );
        assert_eq!(
            db.attach_sent_file(worker.id(), "file", input, Some(r"folder\review & notes"))?,
            "File already sent."
        );
        db.end_turn(
            worker,
            db.latest_message(Thread::Bot(exec))?.or(anchor),
            End::Completed,
            caption,
        )?;
        drop(db);
        let db = Workspace::open(&dir.path().join("destination.db"))?;
        db.flush_routine_report()?;
        let execution = db
            .wire_page(Thread::Bot(exec), crate::pages::Cursor::Tail, 10)?
            .unwrap();
        let messages = execution["messages"].as_array().unwrap();
        let sent = messages
            .iter()
            .find(|m| m["attachments"].is_array())
            .unwrap();
        assert!(sent["sentInTurn"].is_string() && sent.get("turnId").is_none());
        if !caption.is_empty() {
            let reply = messages.iter().find(|m| m["turnTerminal"] == true).unwrap();
            assert_eq!(reply["turnId"], sent["sentInTurn"]);
        }
        let target: i64 = db.0.query_row(
            "SELECT m.bot FROM direct_messages m JOIN routine_reports p ON p.message=m.id",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(target, task);
        db.flush_routine_report()?;
        let page = db
            .wire_page(Thread::Bot(task), crate::pages::Cursor::Tail, 10)?
            .unwrap();
        let messages = page["messages"].as_array().unwrap();
        let reports: Vec<_> = messages
            .iter()
            .filter(|m| m["automation"].is_object())
            .collect();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0]["text"], caption);
        assert!(reports[0]["automation"].get("recovered").is_none());
        let files = reports[0]["attachments"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0]["name"], "review & notes");
        assert_eq!(files[0]["mime"], "text/plain");
        assert!(files[0]["path"].as_str().unwrap().ends_with(".txt"));
        let original: String = db.0.query_row(
            "SELECT name FROM draft_files JOIN sent_files ON file=id WHERE path=?",
            [path],
            |r| r.get(0),
        )?;
        assert_eq!(original, "brief.txt");
        let mut saved = Vec::new();
        db.copy_sent_file(
            Thread::Bot(task),
            files[0]["path"].as_str().unwrap(),
            &mut saved,
        )?;
        assert_eq!(saved, b"verified report");
        Ok(())
    }
    #[test]
    fn default_report_snapshots_reassigned_main_thread() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("main-destination.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Reader")?;
        let main = db.create_task(bot, "Bulletins", false)?;
        db.set_main_thread(bot, Some(main))?;
        db.save_routine(
            None,
            RoutinePatch {
                bot_id: Some(bot.to_string()),
                name: Some("Review".into()),
                prompt: Some("Check".into()),
                schedule: Some(Schedule::Once { at: 100_000 }),
                ..Default::default()
            },
            0,
        )?;
        let run = db.run_routine(1, 1)?;
        assert_eq!(run["resultsThreadId"], Thread::Bot(main).wire_id());
        db.set_main_thread(bot, Some(bot))?;
        let exec = Thread::from_wire(run["threadId"].as_str().unwrap()).unwrap();
        let Thread::Bot(id) = exec else {
            panic!("expected execution task")
        };
        let QueueClaim::Started(worker) = db.claim_direct_queue(id)? else {
            panic!("missing turn")
        };
        db.end_turn(worker, db.latest_message(exec)?, End::Completed, "Filed")?;
        drop(db);
        let db = Workspace::open(&path)?;
        db.flush_routine_report()?;
        let target: i64 = db.0.query_row(
            "SELECT destination FROM routine_reports WHERE state='posted'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(target, main);
        Ok(())
    }
    #[test]
    fn busy_destination_releases_report_after_its_own_reply() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("busy-report.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Reader")?;
        let main = Thread::Bot(bot);
        let busy = db.start_turn(main, crate::room::Turn::single(bot))?;
        db.save_routine(
            None,
            RoutinePatch {
                name: Some("Review".into()),
                prompt: Some("Check".into()),
                bot_id: Some(bot.to_string()),
                schedule: Some(Schedule::Once { at: 100_000 }),
                ..Default::default()
            },
            0,
        )?;
        let run = db.run_routine(1, 1)?;
        let Some(Thread::Bot(task)) = Thread::from_wire(run["threadId"].as_str().unwrap()) else {
            panic!("missing task")
        };
        let QueueClaim::Started(worker) = db.claim_direct_queue(task)? else {
            panic!("missing run")
        };
        let anchor = db.latest_message(Thread::Bot(task))?;
        db.end_turn(worker, anchor, End::Completed, "Filed")?;
        let peer = Workspace::open(&path)?;
        peer.flush_routine_report()?;
        assert_eq!(
            peer.0
                .query_row("SELECT state FROM routine_reports", [], |r| r
                    .get::<_, String>(0))?,
            "pending"
        );
        db.end_turn(busy, None, End::Completed, "My reply")?;
        drop(db);
        drop(peer);
        let db = Workspace::open(&path)?;
        db.flush_routine_report()?;
        let messages =
            db.0.prepare("SELECT body FROM direct_messages WHERE bot=? ORDER BY id")?
                .query_map([bot], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>>>()?;
        assert!(messages.ends_with(&["My reply".into(), "Review\n\nFiled".into()]));
        assert_eq!(
            messages
                .iter()
                .filter(|m| m.as_str() == "Review\n\nFiled")
                .count(),
            1
        );
        Ok(())
    }
    #[test]
    fn completed_reports_survive_restart_and_post_once() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reports.db");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Reader")?;
        db.save_routine(
            None,
            RoutinePatch {
                name: Some("Review".into()),
                prompt: Some("Check".into()),
                bot_id: Some(bot.to_string()),
                schedule: Some(Schedule::Once { at: 100_000 }),
                ..Default::default()
            },
            0,
        )?;
        for output in [
            "Checked 14 emails.\n**NOTHING NEW**",
            "There is nothing new from Acme, but Bob replied.",
        ] {
            let run = db.run_routine(1, 1)?;
            db.0.execute(
                "UPDATE routine_runs SET status='completed',finished=2,output=? WHERE id=?",
                params![output, run["id"].as_str().unwrap()],
            )?;
        }
        drop(db);
        let db = Workspace::open(&path)?;
        assert!(
            db.routines()?["runs"]
                .as_array()
                .unwrap()
                .iter()
                .all(|run| run["report"] == json!({"state":"pending"}))
        );
        for _ in 0..3 {
            db.flush_routine_report()?;
        }
        let history = db.routines()?;
        let runs = history["runs"].as_array().unwrap();
        assert_eq!(runs[1]["report"], json!({"state":"quiet"}));
        let message = db.0.query_row(
            "SELECT message FROM routine_reports WHERE state='posted'",
            [],
            |row| row.get::<_, i64>(0),
        )?;
        let thread = Thread::Bot(bot);
        assert_eq!(
            runs[0]["report"],
            json!({"state":"posted","threadId":thread.wire_id(),"messageId":thread.message_id(message)})
        );
        let counts: (i64, i64) = db.0.query_row(
            "SELECT sum(state='quiet'),sum(state='posted') FROM routine_reports",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(counts, (1, 1));
        let lines = db.0.query_row("SELECT count(*) FROM direct_messages m JOIN assistant_messages a ON a.message=m.id WHERE m.bot=? AND m.body=?",
            params![bot,"Review\n\nThere is nothing new from Acme, but Bob replied."], |r|r.get::<_,i64>(0))?;
        assert_eq!(lines, 1);
        Ok(())
    }
    #[test]
    fn focused_history_includes_runs_older_than_the_workspace_window() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let db = Workspace::open(&dir.path().join("history.db"))?;
        let bot = db.create_bot("Reader")?;
        let routine = db.save_routine(
            None,
            RoutinePatch {
                name: Some("Daily".into()),
                prompt: Some("Review".into()),
                bot_id: Some(bot.to_string()),
                schedule: Some(Schedule::Once { at: 100_000 }),
                ..Default::default()
            },
            0,
        )?;
        let id: i64 = routine["id"].as_str().unwrap().parse().unwrap();
        db.0.execute(
            "WITH RECURSIVE ticks(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ticks WHERE n<201)
            INSERT INTO routine_runs(routine,bot,name,prompt,trigger,scheduled,created,status)
            SELECT ?1,?2,'Daily','Review','manual',n,n,'completed' FROM ticks",
            params![id, bot],
        )?;
        assert_eq!(db.routines()?["runs"].as_array().unwrap().len(), 200);
        let focused = db.routines_for(Some(id))?;
        assert_eq!(focused["runs"].as_array().unwrap().len(), 201);
        assert_eq!(focused["runs"][200]["scheduledFor"], 1);
        db.remove_routine(id)?;
        drop(db);
        let reopened = Workspace::open(&dir.path().join("history.db"))?;
        let history = reopened.routines_for(Some(id))?;
        assert!(history["routines"].as_array().unwrap().is_empty());
        assert_eq!(history["runs"], focused["runs"]);
        Ok(())
    }

    #[test]
    fn task_title_keeps_local_run_time_within_the_utf16_limit() -> Result<()> {
        use chrono::TimeZone;
        let time = chrono::Local
            .with_ymd_and_hms(2026, 11, 27, 14, 5, 0)
            .unwrap()
            .timestamp_millis();
        let title = routine_task_title(&"📋".repeat(40), time)?;
        assert!(title.ends_with(" · Nov 27, 2:05 PM"));
        assert!(title.encode_utf16().count() <= 80);
        assert_eq!(
            routine_task_title("Review", time + 60_000)?,
            "Review · Nov 27, 2:06 PM"
        );
        Ok(())
    }

    #[test]
    fn cancelled_solo_goal_keeps_status_after_definition_changes() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("solo.db");
        let db = Workspace::open(&path)?;
        let lead = db.create_bot("Lead")?;
        let goal = db.save_routine(
            None,
            RoutinePatch {
                name: Some("Review".into()),
                prompt: Some("Check".into()),
                bot_id: Some(lead.to_string()),
                target: Some("room-goal".into()),
                schedule: Some(Schedule::Once { at: 100_000 }),
                ..Default::default()
            },
            0,
        )?;
        let id = goal["id"].as_str().unwrap().parse().unwrap();
        let run = db.run_routine(id, 1)?;
        let run_id = run["id"].as_str().unwrap().parse().unwrap();
        let stopped = db.cancel_routine_run(run_id, 2)?;
        assert_eq!(stopped["goalStatus"], "stopped");
        db.save_routine(
            Some(id),
            RoutinePatch {
                target: Some("bot".into()),
                ..Default::default()
            },
            3,
        )?;
        drop(db);
        let reopened = Workspace::open(&path)?;
        let history = reopened.routines()?;
        assert_eq!(history["routines"][0]["target"], "bot");
        assert_eq!(history["runs"][0], stopped);
        let execution = reopened
            .direct_tasks()?
            .into_iter()
            .find(|task| Thread::Bot(task.id).wire_id() == stopped["threadId"])
            .unwrap()
            .execution
            .unwrap();
        assert_eq!(
            execution.solo_goal_status.as_deref(),
            stopped["goalStatus"].as_str()
        );
        Ok(())
    }

    #[test]
    fn archived_goal_lead_is_reconciled_before_and_after_task_allocation() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("archive.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Lead")?;
        let peer = db.create_bot("Peer")?;
        let room = db.create_channel(&crate::channel::Channel {
            name: "Review".into(),
            members: vec![bot, peer],
            instructions: String::new(),
            folder: String::new(),
        })?;
        let goal = db.save_routine(
            None,
            RoutinePatch {
                name: Some("Review".into()),
                prompt: Some("Check".into()),
                bot_id: Some(bot.to_string()),
                group_id: Some(Some(room.to_string())),
                target: Some("room-goal".into()),
                schedule: Some(Schedule::Once { at: 100_000 }),
                ..Default::default()
            },
            0,
        )?;
        let id = goal["id"].as_str().unwrap().parse().unwrap();
        db.run_routine(id, 1)?;
        db.prepare_next_goal(2)?;
        db.run_routine(id, 3)?;
        db.archive_bot(bot).unwrap();
        drop(db);
        let mut db = Workspace::open(&path)?;
        db.routine_tick(4)?;
        db.restore_bots(&[bot])?;
        let history = db.routines()?;
        let runs = history["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 2);
        for run in runs {
            assert_eq!(run["status"], "failed");
            assert!(run["error"].as_str().unwrap().contains("负责人"));
        }
        assert!(runs[0]["threadId"].is_null());
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM room_service_plans", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }

    #[test]
    fn busy_goal_waits_while_an_independent_room_starts() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Workspace::open(&dir.path().join("busy.db"))?;
        let mut rooms = Vec::new();
        for name in ["Busy", "Free"] {
            let bot = db.create_bot(name)?;
            let room = db.create_channel(&crate::channel::Channel {
                name: name.into(),
                members: vec![bot],
                instructions: String::new(),
                folder: String::new(),
            })?;
            let routine = db.save_routine(
                None,
                RoutinePatch {
                    name: Some(name.into()),
                    prompt: Some("Review".into()),
                    bot_id: Some(bot.to_string()),
                    group_id: Some(Some(room.to_string())),
                    target: Some("room-goal".into()),
                    schedule: Some(Schedule::Once { at: 100_000 }),
                    ..Default::default()
                },
                0,
            )?;
            rooms.push((bot, room, routine["id"].as_str().unwrap().parse().unwrap()));
        }
        let (bot, _, routine) = rooms[0];
        let turn = db
            .start_turn(Thread::Bot(bot), crate::room::Turn::single(bot))
            .unwrap();
        db.run_routine(routine, 1)?;
        db.run_routine(rooms[1].2, 1)?;
        db.prepare_next_goal(2)?;
        let helper = db.create_bot("Helper")?;
        db.save_room_members(rooms[0].1, &[bot], &[bot, helper])?;
        let side = db.create_room_thread(rooms[0].1, "Side task", false)?;
        let tasks = |db: &Workspace| {
            db.0.prepare("SELECT task FROM routine_goal_runs ORDER BY run")?
                .query_map([], |row| row.get::<_, Option<i64>>(0))?
                .collect::<Result<Vec<_>>>()
        };
        let initial = tasks(&db)?;
        assert!(initial[0].is_none() && initial[1].is_some());
        drop(turn);
        let side_turn = db
            .start_turn(Thread::Channel(side), crate::room::Turn::single(helper))
            .unwrap();
        db.prepare_next_goal(3)?;
        assert_eq!(tasks(&db)?, initial);
        drop(side_turn);
        db.prepare_next_goal(3)?;
        let resumed = tasks(&db)?;
        assert!(resumed[0].is_some());
        assert_eq!(resumed[1], initial[1]);
        Ok(())
    }

    #[test]
    fn manual_goal_after_coordinator_removal_fails_without_creating_a_task() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("removed-lead.db");
        let mut db = Workspace::open(&path)?;
        let lead = db.create_bot("Lead")?;
        let peer = db.create_bot("Peer")?;
        let room = db.create_channel(&crate::channel::Channel {
            name: "Review".into(),
            members: vec![lead, peer],
            instructions: String::new(),
            folder: String::new(),
        })?;
        let now = 1_700_000_000_000;
        let routine = db.save_routine(
            None,
            RoutinePatch {
                name: Some("Review".into()),
                prompt: Some("Check draft".into()),
                bot_id: Some(lead.to_string()),
                group_id: Some(Some(room.to_string())),
                target: Some("room-goal".into()),
                enabled: Some(false),
                schedule: Some(Schedule::Once { at: now + 1000 }),
                ..Default::default()
            },
            now,
        )?;
        db.save_room_members(room, &[lead, peer], &[peer])?;
        let run = db.run_routine(routine["id"].as_str().unwrap().parse().unwrap(), now)?;
        assert_eq!(run["status"], "failed");
        assert!(run["threadId"].is_null());
        assert_eq!(run["groupId"], room.to_string());
        assert!(run["error"].as_str().unwrap().contains("负责人"));
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.routines()?["runs"][0], run);
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM channels", [], |r| r.get::<_, i64>(0))?,
            1
        );
        Ok(())
    }

    #[test]
    fn peer_clock_preserves_live_goal_and_reconciles_released_turn()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("goals.db");
        let mut owner = Workspace::open(&path)?;
        let bot = owner.create_bot("Lead")?;
        let room = owner.create_channel(&crate::channel::Channel {
            name: "Review".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![bot],
        })?;
        let now = 1_700_000_000_000;
        owner.save_routine(
            None,
            RoutinePatch {
                name: Some("Review".into()),
                prompt: Some("Review the draft".into()),
                bot_id: Some(bot.to_string()),
                group_id: Some(Some(room.to_string())),
                target: Some("room-goal".into()),
                schedule: Some(Schedule::Once { at: now + 1000 }),
                ..Default::default()
            },
            now,
        )?;
        owner.routine_tick(now + 1000)?;
        let task = owner
            .0
            .query_row("SELECT task FROM routine_goal_runs", [], |r| r.get(0))?;
        let title: String =
            owner
                .0
                .query_row("SELECT title FROM room_threads WHERE id=?", [task], |r| {
                    r.get(0)
                })?;
        assert_eq!(title, routine_task_title("Review", now + 1000)?);
        let crate::room_sends::RoomWork::Claim(QueueClaim::Started(turn)) =
            owner.claim_room_work(task, None)?
        else {
            panic!("missing coordinator turn")
        };
        let peer = Workspace::open(&path)?;
        peer.routine_tick(now + 2000)?;
        assert_eq!(peer.routines()?["runs"][0]["status"], "running");
        let started = peer.routines()?["runs"][0]["startedAt"].as_i64().unwrap();
        let title: String =
            peer.0
                .query_row("SELECT title FROM room_threads WHERE id=?", [task], |r| {
                    r.get(0)
                })?;
        assert_eq!(title, routine_task_title("Review", started)?);
        peer.0
            .execute("UPDATE room_threads SET title='Custom' WHERE id=?", [task])?;
        stamp_task_start(&peer.0, Thread::Channel(task), turn.id())?;
        assert_eq!(
            peer.0
                .query_row("SELECT title FROM room_threads WHERE id=?", [task], |r| {
                    r.get::<_, String>(0)
                })?,
            "Custom"
        );
        drop(turn);
        drop(owner);
        peer.routine_tick(now + 3000)?;
        peer.routine_tick(now + 4000)?;
        let history = peer.routines()?;
        let runs = history["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0]["status"], "failed");
        assert_eq!(runs[0]["error"], "频道目标完成前，负责执行的进程已退出。");
        for (thread, expected) in [
            (Thread::Channel(task), 1),
            (Thread::Channel(room), 0),
            (Thread::Bot(bot), 0),
        ] {
            let scoped = peer.routine_history(HistoryFilter {
                thread: Some(thread.wire_id()),
                ..Default::default()
            })?;
            assert_eq!(scoped["runs"].as_array().unwrap().len(), expected);
        }
        let queued = peer.run_routine(1, now + 5000)?;
        let id = queued["id"].as_str().unwrap().parse()?;
        assert!(queued["threadId"].is_null());
        peer.routine_tick(now + 5000)?;
        let admitted = peer.routines()?;
        let Some(Thread::Channel(task)) =
            Thread::from_wire(admitted["runs"][0]["threadId"].as_str().unwrap())
        else {
            panic!("missing goal task");
        };
        assert!(crate::room_sends::pending(&peer.0, task)?);
        assert_eq!(
            peer.cancel_routine_run(id, now + 5100)?["goalStatus"],
            "stopped"
        );
        assert!(!crate::room_sends::pending(&peer.0, task)?);
        let count = peer.room_threads()?.len();
        let pending = peer.run_routine(1, now + 5500)?;
        let pending_id = pending["id"].as_str().unwrap().parse()?;
        assert!(peer.cancel_routine_run(pending_id, now + 5501)?["threadId"].is_null());
        peer.routine_tick(now + 5502)?;
        assert_eq!(peer.room_threads()?.len(), count);
        for deleted in [false, true] {
            let queued = peer.run_routine(1, now + 6000)?;
            if deleted {
                peer.remove_routine(1)?;
            } else {
                peer.save_routine(
                    Some(1),
                    RoutinePatch {
                        enabled: Some(false),
                        ..Default::default()
                    },
                    now + 6001,
                )?;
            }
            let reopened = Workspace::open(&path)?;
            let history = reopened.routine_history(HistoryFilter {
                thread: queued["threadId"].as_str().map(str::to_owned),
                ..Default::default()
            })?;
            let run = &history["runs"][0];
            assert_eq!(run["status"], "cancelled");
            assert_eq!(
                run["error"].as_str(),
                (!deleted).then_some("The routine was paused before this run started")
            );
            assert!(run["threadId"].is_null());
        }
        Ok(())
    }
    #[test]
    fn catch_up_is_idempotent_between_hosts_and_automation_has_its_own_provenance()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let d = tempfile::tempdir()?;
        let path = d.path().join("schedules.db");
        let mut db = Workspace::open(&path)?;
        let peer = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let now = 1_700_000_000_000;
        let first = now + 1000;
        let entry = db.save_routine(
            None,
            RoutinePatch {
                name: Some("Daily report".into()),
                prompt: Some("Read the draft".into()),
                bot_id: Some(bot.to_string()),
                schedule: Some(Schedule::Interval(IntervalPattern {
                    anchor_at: first,
                    every_minutes: 5,
                    ..Default::default()
                })),
                ..Default::default()
            },
            now,
        )?;
        assert_eq!(entry["nextRunAt"], first);
        let report_at = first + 3 * 300_000 + 100;
        let other = std::thread::spawn(move || peer.dispatch_routine(report_at));
        let claimed = db.dispatch_routine(report_at)?;
        assert_ne!(claimed, other.join().unwrap()?);
        let view = db.routines()?;
        let runs = view["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[1]["skippedCount"], 3);
        let t = Thread::from_wire(runs[0]["threadId"].as_str().unwrap()).unwrap();
        assert_eq!(
            db.task_settings(bot)?["threadId"],
            Thread::Bot(bot).wire_id()
        );
        assert_eq!(db.run_routine(1, report_at)?["status"], "queued");
        let QueueClaim::Started(turn) = db.claim_service_queue(t)? else {
            panic!("missing scheduled job")
        };
        assert_eq!(
            db.0.query_row(
                "SELECT count(*) FROM person_started_turns WHERE run=?",
                [turn.id()],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
        let anchor = db.latest_message(t)?;
        db.end_turn(turn, anchor, End::Completed, "Filed")?;
        let row: Value =
            db.0.query_row(&format!("{RUN} WHERE thread IS NOT NULL"), [], run_wire)?;
        assert_eq!(row["status"], "completed");
        assert_eq!(row["output"], "Filed");
        db.save_routine(
            Some(1),
            RoutinePatch {
                enabled: Some(false),
                ..Default::default()
            },
            report_at,
        )?;
        assert_eq!(db.next_routine_at()?, None);
        db.save_routine(
            Some(1),
            RoutinePatch {
                enabled: Some(true),
                ..Default::default()
            },
            report_at,
        )?;
        assert_eq!(db.next_routine_at()?, Some(first + 4 * 300_000));
        db.remove_routine(1)?;
        let once = db.save_routine(
            None,
            RoutinePatch {
                name: Some("Once".into()),
                prompt: Some("Say hello".into()),
                bot_id: Some(bot.to_string()),
                schedule: Some(Schedule::Once { at: first }),
                ..Default::default()
            },
            now,
        )?;
        assert!(db.dispatch_routine(first + CATCH_UP + 1)?);
        assert!(db.next_routine_at()?.is_none());
        assert!(
            db.routines()?["runs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["routineId"] == once["id"] && r["status"] == "missed")
        );
        Ok(())
    }
}
