use crate::{Workspace, history::Thread};
use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS check_backs(
        id INTEGER PRIMARY KEY AUTOINCREMENT, bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
        thread INTEGER NOT NULL REFERENCES direct_threads(id) ON DELETE CASCADE,
        run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,call_id TEXT NOT NULL,
        message INTEGER UNIQUE REFERENCES messages(id) ON DELETE CASCADE,
        note TEXT NOT NULL,condition TEXT NOT NULL,due INTEGER NOT NULL,wake INTEGER NOT NULL,
        started INTEGER,status TEXT NOT NULL DEFAULT 'pending', UNIQUE(run,call_id));
        CREATE TABLE IF NOT EXISTS check_back_deliveries(check_id INTEGER PRIMARY KEY REFERENCES check_backs(id) ON DELETE CASCADE,line INTEGER UNIQUE REFERENCES bot_queue(id) ON DELETE SET NULL,message INTEGER UNIQUE REFERENCES messages(id) ON DELETE SET NULL);
        CREATE INDEX IF NOT EXISTS pending_check_backs ON check_backs(wake) WHERE status='pending';
        CREATE INDEX IF NOT EXISTS thread_check_backs ON check_backs(bot,thread,status);")
}
pub(crate) fn schema() -> Value {
    json!({"type":"function","function":{"name":"check_back","description":"Come back once to this same private chat. Set when and note, optionally if. Use cancel with an id or all, or no arguments to list pending checks. End this turn after scheduling.","parameters":{"type":"object","additionalProperties":false,"properties":{"when":{"type":"string","description":"e.g. in 5 minutes or an exact date and time with timezone"},"note":{"type":"string","maxLength":1000},"if":{"type":"string","maxLength":500},"cancel":{"type":"string"}}}}})
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckBack {
    pub id: String,
    pub due_at: i64,
    pub note: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
}
impl Workspace {
    pub fn cancel_check_back(&self, id: i64) -> Result<bool> {
        Ok(self.0.execute("UPDATE check_backs SET status='cancelled' WHERE id=? AND status='pending' AND thread IN(SELECT id FROM visible_direct_threads)",[id])?==1)
    }
    pub(crate) fn check_back(
        &mut self,
        run: i64,
        call: &str,
        args: &Value,
        now: i64,
    ) -> Result<String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let source=tx.query_row("SELECT j.bot,j.thread,EXISTS(SELECT 1 FROM person_started_turns p WHERE p.run=j.id) FROM job_runs j WHERE j.id=? AND j.finished IS NULL AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=j.id)",[run],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,bool>(2)?))).optional()?;
        let Some((bot, wire, person)) = source else {
            return Ok("This turn has ended.".into());
        };
        let Some(Thread::Bot(thread)) = Thread::from_wire(&wire) else {
            return Ok("Check-backs are available in a private conversation.".into());
        };
        if !args.is_object()
            || args.as_object().unwrap().iter().any(|(k, v)| {
                !["when", "if", "note", "cancel"].contains(&k.as_str()) || !v.is_string()
            })
        {
            return Ok("Use when and note, cancel, or an empty object to list.".into());
        }
        if args.as_object().is_some_and(|a| a.is_empty()) {
            let list=tx.prepare("SELECT id,due,note FROM check_backs WHERE bot=? AND thread=? AND status='pending' ORDER BY due,id")?.query_map(params![bot,thread],|r|Ok(json!({"id":r.get::<_,i64>(0)?.to_string(),"dueAt":r.get::<_,i64>(1)?,"note":r.get::<_,String>(2)?})))?.collect::<Result<Vec<_>>>()?;
            return Ok(json!(list).to_string());
        };
        if !person {
            return Ok(
                "Only a person's own direct conversation may set or cancel a check-back.".into(),
            );
        }
        if let Some(cancel) = args["cancel"].as_str() {
            let n=tx.execute("UPDATE check_backs SET status='cancelled' WHERE bot=? AND thread=? AND status='pending' AND (?3='all' OR CAST(id AS TEXT)=?3)",params![bot,thread,cancel.trim()])?;
            tx.commit()?;
            return Ok(format!("Cancelled {n} check-backs in this conversation."));
        }
        let note = args["note"].as_str().unwrap_or("").trim();
        let condition = args["if"].as_str().unwrap_or("").trim();
        if note.is_empty()
            || note.encode_utf16().count() > 1000
            || condition.encode_utf16().count() > 500
        {
            return Ok("Provide a note up to 1000 characters and a condition up to 500.".into());
        }
        if let Some(id) = tx
            .query_row(
                "SELECT id FROM check_backs WHERE run=? AND call_id=?",
                params![run, call],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            return Ok(format!("Already scheduled: {id}."));
        }
        let Some(due) = check_time(args["when"].as_str().unwrap_or(""), now) else {
            return Ok("Use a future time such as in 5 minutes or an ISO date-time.".into());
        };
        if !(59_000..=90 * 86_400_000).contains(&due.saturating_sub(now)) {
            return Ok("Choose a time between one minute and 90 days.".into());
        }
        let (here,total):(i64,i64)=tx.query_row("SELECT count(*) FILTER(WHERE thread=?),count(*) FROM check_backs WHERE bot=? AND status='pending'",params![thread,bot],|r|Ok((r.get(0)?,r.get(1)?)))?;
        if here >= 10 || total >= 50 {
            return Ok("Too many pending check-backs. Cancel one first.".into());
        }
        let label = chrono::DateTime::from_timestamp_millis(due)
            .unwrap()
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M %:z")
            .to_string();
        let parent = crate::branches::leaf(&tx, thread)?;
        let message = crate::branches::insert_anchored_reply(
            &tx,
            thread,
            parent,
            &format!("回访 · {label}\n{note}"),
        )?;
        tx.execute("INSERT INTO check_backs(bot,thread,run,call_id,message,note,condition,due,wake) VALUES(?,?,?,?,?,?,?,?,?)",params![bot,thread,run,call,message,note,condition,due,due])?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(format!(
            "Scheduled check-back {id} for {label} in this chat. Tell the person briefly and end this turn."
        ))
    }
}

impl Workspace {
    pub(crate) fn tick_check_back(&self, now: i64) -> Result<()> {
        let next=self.0.prepare_cached("SELECT id,bot,thread FROM check_backs WHERE status='pending' AND wake<=? ORDER BY wake,id LIMIT 1")?.query_row([now],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?))).optional()?;
        let Some((id, bot, thread)) = next else {
            return Ok(());
        };
        // A stale job from a stopped desktop must not keep this check pending.
        let running = self
            .0
            .prepare_cached("SELECT thread FROM job_runs WHERE bot=? AND finished IS NULL")?
            .query_map([bot], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>>>()?;
        for wire in running {
            if let Some(owner) = Thread::from_wire(&wire) {
                self.turn_running(owner)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
            }
        }
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let record=tx.query_row("SELECT due,note,condition FROM check_backs WHERE id=? AND status='pending' AND wake<=?",params![id,now],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional()?;
        let Some((due, note, condition)) = record else {
            return Ok(());
        };
        if !tx.query_row("SELECT EXISTS(SELECT 1 FROM visible_direct_threads WHERE bot=? AND id=?)",params![bot,thread],|r|r.get::<_,bool>(0))?{
            tx.execute("UPDATE check_backs SET status='dropped' WHERE id=?",[id])?;
        }else if tx.query_row("SELECT EXISTS(SELECT 1 FROM job_runs WHERE bot=? AND finished IS NULL) OR EXISTS(SELECT 1 FROM bot_queue WHERE bot=?)",params![bot,thread],|r|r.get::<_,bool>(0))?{
            tx.execute("UPDATE check_backs SET wake=? WHERE id=?",params![now+15000,id])?;
        }else{
            let mut prompt=format!("[Check back] Carry on the person's earlier request here. What to check: {note}.");
            if !condition.is_empty(){prompt.push_str(&format!(" Only if: {condition}. If this does not hold, say nothing was needed."));}
            if now-due>120_000{prompt.push_str(" This check is running once, late, after downtime.");}
            let queued=crate::queue::enqueue(&tx,Thread::Bot(thread),&prompt,None,&[])?;
            tx.execute("INSERT INTO direct_sends(thread,send_id,line) VALUES(?,NULL,?)",params![thread,queued])?;
            tx.execute("INSERT INTO check_back_deliveries(check_id,line) VALUES(?,?)",params![id,queued])?;
            tx.execute("UPDATE check_backs SET status='started',started=? WHERE id=?",params![now,id])?;
        }
        tx.commit()
    }
}

fn check_time(text: &str, now: i64) -> Option<i64> {
    check_time_in(text, now, &chrono::Local)
}

fn check_time_in<T: chrono::TimeZone>(text: &str, now: i64, zone: &T) -> Option<i64> {
    use chrono::{Datelike, Days, NaiveDate, NaiveTime};
    let normalized = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let lower = normalized.strip_suffix(['.', '!']).unwrap_or(&normalized);
    static EXACT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^([0-9]{4}-[0-9]{2}-[0-9]{2})[t ]([0-9]{2}:[0-9]{2})(?::([0-9]{2})(?:[.][0-9]+)?)?(z|[+-][0-9]{2}:?[0-9]{2})?$").unwrap()
    });
    if let Some(parts) = EXACT.captures(lower) {
        let date = NaiveDate::parse_from_str(&parts[1], "%Y-%m-%d").ok()?;
        let seconds = parts.get(3).map_or("00", |s| s.as_str());
        if seconds.parse::<u32>().ok()? > 59 {
            return None;
        }
        if let Some(offset) = parts.get(4) {
            let stamp = format!(
                "{}T{}:{}{}",
                &parts[1],
                &parts[2],
                seconds,
                offset.as_str().replace('z', "+0000")
            );
            return chrono::DateTime::parse_from_str(&stamp, "%Y-%m-%dT%H:%M:%S%z")
                .ok()
                .map(|d| d.timestamp_millis());
        }
        return crate::routines::wall_time(
            zone,
            date.and_time(NaiveTime::parse_from_str(&parts[2], "%H:%M").ok()?),
        );
    }
    if let Some(span) = lower
        .strip_prefix("in ")
        .or_else(|| lower.strip_prefix("after "))
        .or_else(|| lower.strip_suffix(" from now"))
    {
        let words = span
            .trim_end_matches(" from now")
            .replace("half an hour", "30 minutes")
            .replace("half a hour", "30 minutes")
            .replace(" and ", " ")
            .replace(',', " ");
        static PART: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"^(\d+(?:\.\d+)?|an?)\s*([a-z]+)\s*").unwrap()
        });
        let mut rest = words.trim();
        let mut total = 0.;
        while !rest.is_empty() {
            let m = PART.captures(rest)?;
            let n = match &m[1] {
                "a" | "an" => 1.,
                s => s.parse::<f64>().ok()?,
            };
            let unit = match &m[2] {
                "s" | "sec" | "secs" | "second" | "seconds" => 1000,
                "m" | "min" | "mins" | "minute" | "minutes" => 60_000,
                "h" | "hr" | "hrs" | "hour" | "hours" => 3_600_000,
                "d" | "day" | "days" => 86_400_000,
                "w" | "wk" | "wks" | "week" | "weeks" => 604_800_000,
                _ => return None,
            };
            total += n * f64::from(unit);
            rest = &rest[m.get(0)?.end()..];
        }
        return (total > 0.0)
            .then(|| now.checked_add(total.round() as i64))
            .flatten();
    }
    let today = chrono::DateTime::from_timestamp_millis(now)?
        .with_timezone(zone)
        .date_naive();
    let words = lower
        .strip_prefix("at ")
        .unwrap_or(lower)
        .replace(" at ", " ")
        .replace(" am", "am")
        .replace(" pm", "pm")
        .replace(" a.m.", "am")
        .replace(" p.m.", "pm");
    let words = words.replace("a.m.", "am").replace("p.m.", "pm");
    let special = match words.as_str() {
        "this afternoon" => Some("afternoon"),
        "this evening" => Some("evening"),
        "this morning" => Some("morning"),
        _ => None,
    };
    let (day, time) = if let Some(clock) = special {
        ("today", clock_time(clock)?)
    } else if let Some(time) = clock_time(&words) {
        ("", time)
    } else if let Some((day, time)) = words
        .rsplit_once(' ')
        .and_then(|(d, t)| Some((d, clock_time(t)?)))
    {
        (day, time)
    } else if let Some((time, day)) = words
        .split_once(' ')
        .and_then(|(t, d)| Some((clock_time(t)?, d)))
    {
        (day, time)
    } else {
        (words.as_str(), NaiveTime::from_hms_opt(9, 0, 0)?)
    };
    let mut date = today;
    let mut roll = 0;
    match day {
        "" => roll = 1,
        "today" => {}
        "tomorrow" => date = date.checked_add_days(Days::new(1))?,
        d => {
            if let Ok(fixed) = NaiveDate::parse_from_str(d, "%Y-%m-%d") {
                date = fixed;
            } else {
                let named = ["next ", "this ", "on "]
                    .iter()
                    .find_map(|prefix| d.strip_prefix(prefix))
                    .unwrap_or(d);
                let weekday = match named {
                    "mon" | "monday" => 0,
                    "tue" | "tues" | "tuesday" => 1,
                    "wed" | "wednesday" => 2,
                    "thu" | "thur" | "thurs" | "thursday" => 3,
                    "fri" | "friday" => 4,
                    "sat" | "saturday" => 5,
                    "sun" | "sunday" => 6,
                    _ => return None,
                };
                let mut delta = (weekday + 7 - today.weekday().num_days_from_monday()) % 7;
                if delta == 0 && d.starts_with("next ") {
                    delta = 7;
                }
                date = date.checked_add_days(Days::new(delta.into()))?;
                roll = 7;
            }
        }
    }
    let at = crate::routines::wall_time(zone, date.and_time(time))?;
    if at <= now && roll > 0 {
        return crate::routines::wall_time(
            zone,
            date.checked_add_days(Days::new(roll))?.and_time(time),
        );
    }
    Some(at)
}

fn clock_time(text: &str) -> Option<chrono::NaiveTime> {
    let named = match text {
        "noon" | "midday" => Some(12),
        "midnight" => Some(0),
        "morning" => Some(9),
        "afternoon" => Some(14),
        "evening" => Some(18),
        "tonight" => Some(20),
        _ => None,
    };
    if let Some(hour) = named {
        return chrono::NaiveTime::from_hms_opt(hour, 0, 0);
    }
    let (clock, offset) = if let Some(t) = text.strip_suffix("am") {
        (t, Some(0))
    } else if let Some(t) = text.strip_suffix("pm") {
        (t, Some(12))
    } else {
        (text, None)
    };
    let (h, m) = clock.split_once(':').unwrap_or((clock, "00"));
    if !(1..=2).contains(&h.len())
        || m.len() != 2
        || !h.bytes().chain(m.bytes()).all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let mut hour = h.parse::<u32>().ok()?;
    if let Some(offset) = offset {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + offset;
    }
    chrono::NaiveTime::from_hms_opt(hour, m.parse().ok()?, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{End, QueueClaim};
    #[test]
    fn reference_times_match_across_three_zones() {
        #[derive(serde::Deserialize)]
        struct Cases {
            now: i64,
            cases: Vec<(String, String, Option<i64>)>,
        }
        let fixture: Cases =
            serde_json::from_str(include_str!("../tests/fixtures/check-back-time.json")).unwrap();
        for (zone, when, expected) in fixture.cases {
            let tz: chrono_tz::Tz = zone.parse().unwrap();
            assert_eq!(
                check_time_in(&when, fixture.now, &tz),
                expected,
                "{when} in {zone}"
            );
        }
    }
    #[test]
    fn cancelled_busy_and_recovered_checks_are_never_dispatched_twice() -> crate::jobs::JobResult<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("checks.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Garden")?;
        let thread = Thread::Bot(bot);
        db.enqueue_text(thread, "Check later", None, &[])?;
        let QueueClaim::Started(run) = db.claim_direct_queue(bot)? else {
            panic!("missing initial turn")
        };
        let now = 1_700_000_000_000;
        let args = json!({"when":"in 5 minutes","note":"Read the plant label"});
        assert!(
            db.check_back(run.id(), "one", &args, now)?
                .starts_with("Scheduled")
        );
        assert!(
            db.check_back(run.id(), "one", &args, now)?
                .starts_with("Already")
        );
        db.check_back(run.id(), "two", &args, now)?;
        assert!(db.cancel_check_back(2)?);
        assert!(!db.cancel_check_back(2)?);
        db.tick_check_back(now + 300_000)?;
        assert!(db.waiting_lines()?.is_empty());
        db.end_turn(run, db.latest_message(thread)?, End::Completed, "Scheduled")?;
        drop(db);
        let mut db = Workspace::open(&path)?;
        db.tick_check_back(now + 600_000)?;
        let peer = Workspace::open(&path)?;
        peer.tick_check_back(now + 600_000)?;
        assert_eq!(db.waiting_lines()?[&thread].len(), 1);
        let QueueClaim::Started(run) = db.claim_direct_queue(bot)? else {
            panic!("missing check")
        };
        assert!(
            db.check_back(run.id(), "loop", &args, now)?
                .contains("Only a person's")
        );
        drop(run);
        assert!(!peer.turn_running(thread)?);
        peer.tick_check_back(now + 700_000)?;
        assert!(peer.waiting_lines()?.is_empty());
        Ok(())
    }
}
