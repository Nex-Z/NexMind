use crate::{Workspace, history::Thread, memory_files::INDEX};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::LazyLock;

pub(crate) fn initialize(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS memory_tool_receipts(run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,
        call TEXT NOT NULL,response TEXT NOT NULL,PRIMARY KEY(run,call));
        CREATE TABLE IF NOT EXISTS pending_memory_tools(change INTEGER PRIMARY KEY REFERENCES memory_changes(id) ON DELETE CASCADE,
        run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,call TEXT NOT NULL,response TEXT NOT NULL,UNIQUE(run,call));
        CREATE TABLE IF NOT EXISTS thread_save_notices(run INTEGER PRIMARY KEY REFERENCES job_runs(id) ON DELETE CASCADE, display INTEGER REFERENCES messages(id) ON DELETE CASCADE);
        CREATE INDEX IF NOT EXISTS saved_note_by_display ON thread_save_notices(display);")
}
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Append,
    Replace,
    Remove,
    Supersede,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    action: Action,
    text: Option<String>,
    old_text: Option<String>,
    until: Option<String>,
    scope: Option<String>,
}
pub fn tool() -> Value {
    json!({"type":"function","function":{"name":"memory_update","description":"Save a verified fact when requested. Ancillary direct conversations default to their own notes. Use everywhere for information shared across this bot's conversations. Changing an existing fact requires a unique exact passage. For a changed fact use supersede to keep the earlier record. Use prefer with text for a standing personal preference requested by the workspace owner, available to all their bots. Use forget with old_text for a specific passage the person requests to forget from their notes. To include the current private notes in forget, omit scope or use thread.","parameters":{"type":"object","additionalProperties":false,"required":["action"],"properties":{
        "action":{"type":"string","enum":["append","replace","remove","supersede","prefer","forget"]},"text":{"type":"string","maxLength":1000},"old_text":{"type":"string"},"scope":{"type":"string","enum":["thread","everywhere"]},"until":{"type":"string","description":"Optional last day YYYY-MM-DD, for append or supersede."}
    }}}})
}
static DATE_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^- \d{4}-\d\d-\d\d · (?:from [^·\n]* · )?").unwrap());
static MARKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?: · (?:updated|confirmed|until|expired|superseded|moved) \d{4}-\d\d-\d\d)+$")
        .unwrap()
});
static BULLET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[-*•]|\d+[.)])\s+").unwrap());
fn normalized(s: &str) -> String {
    let s = BULLET.replace(s.trim(), "");
    if s.contains("```") {
        s.replace('\n', "\n  ")
    } else {
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}
impl Change {
    fn validate(&self) -> Result<(), &'static str> {
        let has_text = self.text.as_deref().is_some_and(|s| !s.trim().is_empty());
        let has_old = self
            .old_text
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        if (self.action != Action::Remove) != has_text
            || (self.action == Action::Remove && self.text.is_some())
            || (self.action != Action::Append) != has_old
            || (self.action == Action::Append && self.old_text.is_some())
        {
            return Err(
                "Append needs text. Replace and supersede need old_text and text. Remove needs only old_text.",
            );
        }
        if self
            .text
            .as_ref()
            .is_some_and(|s| s.encode_utf16().count() > 1000 || s.split('\n').count() > 20)
        {
            return Err("Keep one fact within 1,000 characters and 20 lines.");
        }
        if let Some(day) = &self.until {
            if !matches!(self.action, Action::Append | Action::Supersede)
                || chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
                    .ok()
                    .is_none_or(|d| d.to_string() != *day)
            {
                return Err("until must be a valid YYYY-MM-DD date for append or supersede.");
            }
        }
        if self
            .scope
            .as_deref()
            .is_some_and(|s| !matches!(s, "thread" | "everywhere"))
        {
            return Err("Unknown memory scope.");
        }
        Ok(())
    }
    fn edit(&self, current: &str, source: &str, today: &str) -> Result<String, &'static str> {
        self.validate()?;
        let source = source
            .replace('·', "-")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(80)
            .collect::<String>();
        let text = self
            .text
            .as_deref()
            .map(crate::thread_notes::redact)
            .unwrap_or_default();
        let append = |base: &str| {
            static UNTIL: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r" · until \d{4}-\d\d-\d\d$").unwrap());
            let fact = normalized(&text);
            format!(
                "{}{}- {today} · {}{}{}\n",
                base,
                if base.is_empty() || base.ends_with('\n') {
                    ""
                } else {
                    "\n"
                },
                if source.is_empty() {
                    String::new()
                } else {
                    format!("from {source} · ")
                },
                UNTIL.replace(&fact, ""),
                self.until
                    .as_ref()
                    .map(|d| format!(" · until {d}"))
                    .unwrap_or_default()
            )
        };
        if self.action == Action::Append {
            return Ok(append(current));
        }
        let old = self.old_text.as_deref().unwrap();
        let at = current
            .find(old)
            .ok_or("old_text must match one unique passage. Re-read the notes.")?;
        if current[at + old.chars().next().unwrap().len_utf8()..].contains(old) {
            return Err("old_text must match one unique passage. Re-read the notes.");
        }
        let start = current[..at].rfind('\n').map_or(0, |p| p + 1);
        let stop = at + old.len();
        let end = current[stop..]
            .find('\n')
            .map_or(current.len(), |p| stop + p);
        let line = &current[start..end];
        let prefix = (!old.contains('\n'))
            .then(|| DATE_PREFIX.find(line))
            .flatten()
            .map(|m| m.as_str());
        let replace_line = |line: &str| format!("{}{line}{}", &current[..start], &current[end..]);
        match self.action {
            Action::Remove => {
                let mut changed = current.to_owned();
                changed.replace_range(at..stop, "");
                let remaining = format!("{}{}", &current[start..at], &current[stop..end]);
                if prefix.is_some_and(|p| {
                    remaining.strip_prefix(p).is_some_and(|rest| {
                        MARKS.replace(rest, "").replace("~~", "").trim().is_empty()
                    })
                }) {
                    changed = current.to_owned();
                    changed.replace_range(start..(end + usize::from(end < current.len())), "");
                } else if start == at && changed[at..].starts_with('\n') {
                    changed.remove(at);
                }
                Ok(changed)
            }
            Action::Replace => {
                if let Some(prefix) = prefix {
                    let swapped = format!(
                        "{}{}{}",
                        &current[start..at],
                        DATE_PREFIX.replace(&text, ""),
                        &current[stop..end]
                    );
                    let body = DATE_PREFIX.replace(&swapped, "");
                    static UPDATED: LazyLock<Regex> =
                        LazyLock::new(|| Regex::new(r" · updated \d{4}-\d\d-\d\d$").unwrap());
                    Ok(replace_line(&format!(
                        "{prefix}{} · updated {today}",
                        UPDATED.replace(&body, "")
                    )))
                } else {
                    let mut changed = current.to_owned();
                    changed.replace_range(at..stop, &text);
                    Ok(changed)
                }
            }
            Action::Supersede => {
                if old.contains('\n') {
                    return Err("Supersede must target one entry line.");
                }
                let body = prefix
                    .and_then(|p| line.strip_prefix(p))
                    .unwrap_or(line)
                    .trim();
                if body.starts_with("~~") {
                    return Err("This entry is already superseded.");
                }
                let body = MARKS.replace(body, "");
                let body = BULLET.replace(&body, "");
                let prefix = prefix.unwrap_or(if line.starts_with("- ") { "- " } else { "" });
                Ok(append(&replace_line(&format!(
                    "{prefix}~~{body}~~ · superseded {today}"
                ))))
            }
            Action::Append => unreachable!(),
        }
    }
}

pub(crate) struct ToolEdit<'a> {
    pub run: i64,
    pub call: &'a str,
    pub thread: Thread,
    pub response: &'a str,
    pub moved: &'a str,
    pub restated: Option<&'a str>,
}
pub(crate) fn active(db: &Connection, run: i64) -> rusqlite::Result<(i64, Thread)> {
    let (bot,raw):(i64,String)=db.query_row("SELECT r.bot,r.thread FROM job_runs r JOIN visible_bots b ON b.id=r.bot
        WHERE r.id=? AND r.finished IS NULL AND NOT EXISTS(SELECT 1 FROM run_stops s WHERE s.run=r.id)",[run],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let thread = Thread::from_wire(&raw).ok_or(rusqlite::Error::InvalidQuery)?;
    match thread{
        Thread::Bot(id)=>db.query_row("SELECT 1 FROM visible_direct_threads WHERE id=? AND bot=?",params![id,bot],|_|Ok(()))?,
        Thread::Channel(id)=>db.query_row("SELECT 1 FROM room_threads t JOIN channel_members m ON m.channel=t.room WHERE t.id=? AND m.bot=?",params![id,bot],|_|Ok(()))?
    }
    Ok((bot, thread))
}
pub(crate) fn received(db: &Connection, run: i64, call: &str) -> rusqlite::Result<Option<String>> {
    db.query_row(
        "SELECT response FROM memory_tool_receipts WHERE run=? AND call=?",
        params![run, call],
        |r| r.get(0),
    )
    .optional()
}
impl Workspace {
    pub(crate) fn model_memory(
        &self,
        run: i64,
        call: &str,
        args: Value,
    ) -> rusqlite::Result<String> {
        let (bot, thread) = active(&self.0, run)?;
        if !self.memory_enabled(bot)? {
            return Ok("Memory is disabled for this bot.".into());
        }
        if args["action"] == "forget" {
            return Ok(self
                .forget(run, call, args)
                .unwrap_or_else(|e| e.to_string()));
        }
        if args["action"] == "prefer" {
            return self.save_preference(run, call, &args);
        }
        let change: Change = match serde_json::from_value(args) {
            Ok(v) => v,
            Err(_) => return Ok("Invalid memory_update arguments.".into()),
        };
        if let Err(reason) = change.validate() {
            return Ok(reason.into());
        }
        let restated = matches!(change.action, Action::Append | Action::Supersede)
            .then(|| change.text.as_deref().map(crate::thread_notes::redact))
            .flatten();
        let pending: bool = self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM pending_memory_tools WHERE run=? AND call=?)",
            params![run, call],
            |r| r.get(0),
        )?;
        if pending {
            match self.lock_memory(bot) {
                Ok(guard) => drop(guard),
                Err(e) => return Ok(e.to_string()),
            }
        }
        if let Some(result) = received(&self.0, run, call)? {
            return Ok(result);
        }
        let title = self
            .visible_title(thread)?
            .unwrap_or_else(|| thread.wire_id());
        let today = chrono::Local::now().date_naive().to_string();
        if let Thread::Bot(id) = thread {
            let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
            active(&tx, run)?;
            if let Some(result) = received(&tx, run, call)? {
                return Ok(result);
            }
            let notes = self.thread_notes(bot, id)?;
            let use_private = notes.scoped
                && change.scope.as_deref() != Some("everywhere")
                && (change.scope.as_deref() == Some("thread")
                    || change
                        .old_text
                        .as_deref()
                        .is_none_or(|old| notes.text.contains(old)));
            if use_private {
                let next = match change.edit(&notes.text, &title, &today) {
                    Ok(next) => next,
                    Err(message) => return Ok(message.into()),
                };
                let next = crate::thread_notes::redact(&next);
                if next.len() > 256 * 1024 {
                    return Ok("Conversation notes exceed 256 KiB.".into());
                }
                tx.execute("INSERT INTO thread_notes(thread,text) VALUES(?,?) ON CONFLICT(thread) DO UPDATE SET text=excluded.text",params![id,next])?;
                let result = if next.len() > 12000 || next.lines().count() > 100 {
                    "Saved to this conversation's notes. Only the first 100 lines / 12,000 bytes load automatically."
                } else {
                    "Saved to this conversation's notes."
                };
                tx.execute(
                    "INSERT INTO memory_tool_receipts VALUES(?,?,?)",
                    params![run, call, result],
                )?;
                tx.execute(
                    "INSERT OR IGNORE INTO thread_save_notices(run) VALUES(?)",
                    [run],
                )?;
                if let Some(fact) = restated.as_deref() {
                    crate::memory_forget::restated(&tx, fact)?;
                }
                tx.commit()?;
                return Ok(result.into());
            }
        }
        let current = match self.memory_file(bot, INDEX) {
            Ok(doc) => doc,
            Err(e) => return Ok(e.to_string()),
        };
        let next = match change.edit(current["text"].as_str().unwrap_or(""), &title, &today) {
            Ok(next) => next,
            Err(message) => return Ok(message.into()),
        };
        let protected_line = match change.action {
            Action::Append | Action::Supersede => {
                let marker = format!("- {today} · ");
                next.lines().rev().find(|line| line.starts_with(&marker))
            }
            Action::Replace => change.old_text.as_deref().and_then(|old| {
                let raw = current["text"].as_str()?;
                let pos = raw.find(old)?;
                next.lines()
                    .nth(raw[..pos].bytes().filter(|b| *b == b'\n').count())
            }),
            Action::Remove => None,
        }
        .map(str::to_owned);
        let plan = crate::memory_archive::plan(next, &today, protected_line.as_deref());
        let result = if !plan.moved.is_empty() {
            "Memory updated. Older entries moved to memory/archive.md."
        } else if crate::memory_archive::over_budget(&plan.text) {
            "Memory updated. The index exceeds the 200-line or 24,000-byte automatic loading limit."
        } else {
            "Memory updated."
        };
        let tool = ToolEdit {
            run,
            call,
            thread,
            response: result,
            moved: &plan.moved,
            restated: restated.as_deref(),
        };
        match self.save_memory(
            bot,
            INDEX,
            Some(&plan.text),
            current["hash"].as_str(),
            "tool",
            Some(&tool),
            tool.moved,
        ) {
            Ok(_) => Ok(result.into()),
            Err(crate::memory_files::Error::Conflict(_)) => {
                Ok("Memory changed. Re-read the notes and retry only your change.".into())
            }
            Err(e) => Ok(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        jobs::{End, JobResult},
        pages::Cursor,
        room::Turn,
    };

    #[test]
    fn scoped_calls_replay_once_and_show_one_notice_below_the_completed_reply() -> JobResult<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("qa.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Counsel")?;
        let peer = db.create_bot("Writer")?;
        let task = db.create_project_task(bot, "Agreement", false, None)?;
        let thread = Thread::Bot(task);
        let run = db.start_turn(thread, Turn::single(bot))?;
        let id = run.id();
        let append = json!({"action":"append","text":"Acme term: two years"});
        assert!(
            db.model_memory(id, "a", append.clone())?
                .starts_with("Saved to")
        );
        assert!(
            Workspace::open(&path)?
                .model_memory(id, "a", append)?
                .starts_with("Saved to")
        );
        let notes = db.thread_notes(bot, task)?.text;
        assert_eq!(notes.matches("two years").count(), 1);
        assert!(db.thread_notes(peer, task).is_err());
        assert!(!db.memory_file(bot, INDEX)?["exists"].as_bool().unwrap());
        assert!(
            db.model_memory(
                id,
                "b",
                json!({"action":"replace","old_text":"two years","text":"three years"})
            )?
            .starts_with("Saved")
        );
        db.model_memory(id,"c",json!({"action":"supersede","old_text":"three years","text":"five years","until":"2000-01-01"}))?;
        let notes = db.thread_notes(bot, task)?.text;
        assert!(notes.contains("~~Acme term: three years~~ · superseded"));
        assert!(notes.contains("five years · until 2000-01-01"));
        assert!(!db.notes_prompt(task)?.unwrap().contains("five years"));
        db.model_memory(id, "d", json!({"action":"remove","old_text":"five years"}))?;
        assert_eq!(db.thread_notes(bot, task)?.text.lines().count(), 1);
        let global =
            json!({"scope":"everywhere","action":"append","text":"All invoices are in INR."});
        for _ in 0..2 {
            assert_eq!(db.model_memory(id, "e", global.clone())?, "Memory updated.");
        }
        let history = db.memory_journal(bot, 20)?;
        assert_eq!(history.len(), 1);
        assert_eq!(history[0]["via"], "tool");
        assert_eq!(history[0]["actor"], "bot");
        assert_eq!(history[0]["threadTitle"], "Agreement");
        db.model_memory(
            id,
            "f",
            json!({"action":"replace","old_text":"INR","text":"HKD"}),
        )?;
        assert!(
            db.memory_file(bot, INDEX)?["text"]
                .as_str()
                .unwrap()
                .contains("HKD")
        );
        let missing = json!({"scope":"thread","action":"remove","old_text":"HKD"});
        assert!(
            db.model_memory(id, "g", missing)?
                .contains("unique passage")
        );
        db.end_turn(run, None, End::Completed, "Updated.")?;
        let rows = db.wire_page(thread, Cursor::Tail, 50)?.unwrap()["messages"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["text"], "Updated.");
        assert_eq!(rows[1]["tool"]["nameCode"], "chat.notice.savedToThread");
        assert!(
            !db.prompt(task)?
                .iter()
                .any(|m| m["content"].as_str() == Some("Saved to this thread"))
        );
        let main = Thread::Bot(bot);
        let run = db.start_turn(main, Turn::single(bot))?;
        assert_eq!(
            db.model_memory(
                run.id(),
                "main",
                json!({"action":"append","text":"Prefer concise replies."})
            )?,
            "Memory updated."
        );
        db.stop_run(main, run.id())?;
        assert!(
            db.model_memory(
                run.id(),
                "stopped",
                json!({"action":"append","text":"wrong"})
            )
            .is_err()
        );
        db.end_turn(run, None, End::Stopped, "")?;
        assert!(db.thread_notes(bot, bot)?.text.is_empty());
        Ok(())
    }

    #[test]
    fn edits_reject_bad_dates_arguments_and_ambiguous_unicode_passages() {
        let attempt = |args: Value| {
            serde_json::from_value::<Change>(args)
                .unwrap()
                .edit("哈哈哈", "客户", "2026-01-01")
        };
        assert!(attempt(json!({"action":"remove","old_text":"哈哈"})).is_err());
        assert!(attempt(json!({"action":"append","text":"过期","until":"2025-02-29"})).is_err());
        assert!(attempt(json!({"action":"replace","text":"新"})).is_err());
        assert!(attempt(json!({"action":"append","text":"新","scope":"other"})).is_err());
        assert!(attempt(json!({"action":"append","text":"🔷".repeat(501)})).is_err());
    }
}
