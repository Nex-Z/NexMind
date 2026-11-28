use crate::{Workspace, history::Thread};
use rusqlite::{OptionalExtension, Result, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cmp::Reverse;

const MISSING: &str = "No conversation of yours has that thread_id.";
pub(crate) fn clip(s: &str, units: usize) -> (&str, bool) {
    let mut used = 0;
    for (i, c) in s.char_indices() {
        used += c.len_utf16();
        if used > units {
            return (&s[..i], true);
        }
    }
    (s, false)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    scope: String,
    thread_id: Option<String>,
    query: Option<String>,
    limit: Option<usize>,
    before: Option<String>,
    message_id: Option<String>,
}
pub(crate) fn read_tool() -> Value {
    json!({"type":"function","function":{"name":"session_read","description":"Read another conversation belonging to this bot. Use its thread_id and optionally the previous page cursor in message_id.","parameters":{"type":"object","additionalProperties":false,"required":["scope","thread_id"],"properties":{"scope":{"type":"string","enum":["threads"]},"thread_id":{"type":"string"},"message_id":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":25}}}}})
}

impl Workspace {
    pub(crate) fn recall_threads(&self, run: i64, args: Value) -> Result<String> {
        let Ok(params) = serde_json::from_value::<Query>(args) else {
            return Ok("Invalid conversation lookup arguments.".into());
        };
        if params.scope != "threads" || params.query.as_ref().is_some_and(|s| s.len() > 2000) {
            return Ok("Use scope threads and a short query.".into());
        }
        let tx = self.0.unchecked_transaction()?;
        let (bot, current) = crate::memory_update::active(&tx, run)?;
        let notes = self.memory_enabled(bot)?;
        let limit = params.limit.unwrap_or(10).clamp(1, 25);
        let result = if let Some(raw) = params.thread_id {
            let Some(Thread::Bot(id)) = Thread::from_wire(&raw) else {
                return Ok(MISSING.into());
            };
            let title = tx
                .prepare_cached("SELECT name FROM visible_direct_threads WHERE id=? AND bot=?")?
                .query_row(params![id, bot], |r| r.get::<_, String>(0))
                .optional()?;
            let Some(title) = title.filter(|_| Thread::Bot(id) != current) else {
                return Ok(MISSING.into());
            };
            self.read_other_thread(
                bot,
                id,
                &title,
                params.before.or(params.message_id).as_deref(),
                limit,
                notes,
            )?
        } else {
            self.list_other_threads(
                bot,
                current,
                params.query.as_deref().unwrap_or(""),
                limit,
                notes,
            )?
        };
        tx.commit()?;
        Ok(result)
    }
    fn list_other_threads(
        &self,
        bot: i64,
        current: Thread,
        query: &str,
        limit: usize,
        notes: bool,
    ) -> Result<String> {
        let words = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        let today = chrono::Local::now().date_naive();
        let mut stmt=self.0.prepare_cached("SELECT t.id,t.name,times.updated,CASE WHEN ?2 THEN n.text ELSE NULL END FROM visible_direct_threads t JOIN task_times times ON times.thread=t.id LEFT JOIN thread_notes n ON n.thread=t.id WHERE t.bot=?1 ORDER BY times.updated DESC,t.id")?;
        let mut rows = stmt.query(params![bot, notes])?;
        let mut total = 0;
        let mut hits = Vec::new();
        while let Some(row) = rows.next()? {
            let thread = Thread::Bot(row.get(0)?);
            if thread == current {
                continue;
            }
            let title: String = row.get(1)?;
            let title_lower = title.to_lowercase();
            let text = row
                .get::<_, Option<String>>(3)?
                .map(|text| crate::thread_notes::load_with_limits(&text, today, 100, 12000))
                .unwrap_or_default();
            let folded = text.to_lowercase();
            if !words
                .iter()
                .all(|s| title_lower.contains(s) || folded.contains(s))
            {
                continue;
            }
            let rank = words.iter().filter(|s| title_lower.contains(*s)).count();
            let at: i64 = row.get(2)?;
            total += 1;
            let preview = clip(&text, 300)
                .0
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            hits.push((Reverse(rank), Reverse(at), thread.wire_id(), title, preview));
            hits.sort();
            hits.truncate(limit);
        }
        if hits.is_empty() {
            return Ok(
                "None of your other conversations matches the requested name or notes.".into(),
            );
        }
        let mut out = format!("Matching conversations: {total}\n");
        for (_, Reverse(at), id, title, preview) in hits {
            out.push_str(&format!("thread {id} · \"{title}\" · {at}\n"));
            if !preview.is_empty() {
                out.push_str(&format!("notes: {preview}\n"));
            }
        }
        Ok(out)
    }
    fn read_other_thread(
        &self,
        bot: i64,
        id: i64,
        title: &str,
        before: Option<&str>,
        limit: usize,
        notes: bool,
    ) -> Result<String> {
        let thread = Thread::Bot(id);
        let text = if notes {
            crate::thread_notes::load_with_limits(
                &self.thread_notes(bot, id)?.text,
                chrono::Local::now().date_naive(),
                100,
                12000,
            )
        } else {
            String::new()
        };
        let mut out = format!("thread {} · \"{title}\"\n", thread.wire_id());
        if !text.is_empty() {
            out.push_str(&format!("Conversation notes:\n{text}\n"));
        }
        let mut budget = 8000usize.saturating_sub(text.encode_utf16().count());
        let mut upper = None;
        if let Some(raw) = before {
            let Some(public) = thread.cursor(raw) else {
                return Ok(format!("{out}Unknown message cursor."));
            };
            let Some(local) = crate::forks::local_number(&self.0, thread, public).optional()?
            else {
                return Ok(format!("{out}Unknown message cursor."));
            };
            let valid:bool=self.0.query_row("SELECT EXISTS(SELECT 1 FROM active_messages m WHERE m.bot=? AND m.id=? AND trim(m.body)<>'' AND NOT EXISTS(SELECT 1 FROM dm_questions q WHERE q.message=m.id))",params![id,local],|r|r.get(0))?;
            if !valid {
                return Ok(format!("{out}Unknown message cursor."));
            }
            upper = Some(local);
        }
        let mut stmt=self.0.prepare_cached("SELECT m.id,substr(m.body,1,501),a.message IS NOT NULL,o.at_ms FROM active_messages m LEFT JOIN assistant_messages a ON a.message=m.id LEFT JOIN message_order o ON o.dm=m.id WHERE m.bot=?1 AND (?2 IS NULL OR m.id<?2) AND trim(m.body)<>'' AND NOT EXISTS(SELECT 1 FROM dm_questions q WHERE q.message=m.id) ORDER BY m.id DESC LIMIT ?3")?;
        let mut rows = stmt.query(params![id, upper, limit + 1])?;
        let mut shown = 0;
        let mut cursor = None;
        while let Some(r) = rows.next()? {
            if shown == limit || budget == 0 {
                if let Some(cursor) = cursor {
                    out.push_str(&format!("Earlier messages: use before {cursor}.\n"));
                }
                break;
            }
            let msg = thread.message_id(crate::forks::wire_number(&self.0, thread, r.get(0)?)?);
            let raw = r.get::<_, String>(1)?;
            let (line, more) = clip(raw.trim(), budget.min(500));
            let who = if r.get::<_, bool>(2)? {
                "bot"
            } else {
                "person"
            };
            let at = r
                .get::<_, Option<i64>>(3)?
                .map_or(String::new(), |n| format!(" · {n}"));
            out.push_str(&format!(
                "{msg} · {who}{at}: {line}{}\n",
                if more { "…" } else { "" }
            ));
            budget -= line.encode_utf16().count();
            cursor = Some(msg);
            shown += 1;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        jobs::{End, JobResult},
        room::Turn,
    };
    #[test]
    fn requested_recall_is_owned_paged_and_independent_of_the_current_transcript() -> JobResult<()>
    {
        let tmp = tempfile::tempdir()?;
        let mut db = Workspace::open(&tmp.path().join("recall.sqlite"))?;
        let bot = db.create_bot("Counsel")?;
        let stranger = db.create_bot("Other")?;
        let work = db.create_project_task(bot, "Acme NDA", false, None)?;
        let other = db.create_project_task(bot, "Lease", false, None)?;
        let ext = db.create_project_task(stranger, "Acme NDA private", false, None)?;
        db.write_thread_notes(bot, work, Some("The term is two years."), None)?;
        db.write_thread_notes(stranger, ext, Some("Stranger secret"), None)?;
        db.send(work, "first line")?;
        db.send(work, "next line")?;
        db.save_reply(work, "ack")?;
        let thread = Thread::Bot(other);
        let run = db.start_turn(thread, Turn::single(bot))?;
        let list = db.recall_memory(run.id(), json!({"scope":"threads","query":"ACME term"}))?;
        assert!(
            list.contains("Acme NDA") && list.contains("two years") && !list.contains("Stranger")
        );
        let target = Thread::Bot(work).wire_id();
        let read = db.recall_threads(
            run.id(),
            json!({"scope":"threads","thread_id":target,"limit":1}),
        )?;
        assert!(
            read.contains("ack") && read.contains("before dm-3") && !read.contains("first line")
        );
        let prior = db.recall_threads(
            run.id(),
            json!({"scope":"threads","thread_id":target,"message_id":"dm-3","limit":1}),
        )?;
        assert!(
            prior.contains("next line") && !prior.contains("ack") && prior.contains("before dm-2")
        );
        for bad in [
            thread.wire_id(),
            Thread::Bot(ext).wire_id(),
            "task-99999".into(),
        ] {
            assert_eq!(
                db.recall_threads(run.id(), json!({"thread_id":bad,"scope":"threads"}))?,
                MISSING
            );
        }
        assert!(!db.prompt(other)?.iter().any(|m| {
            m["content"]
                .as_str()
                .is_some_and(|s| s.contains("two years"))
        }));
        db.end_turn(run, None, End::Completed, "done")?;
        db.set_memory_enabled(bot, false)?;
        let run = db.start_turn(thread, Turn::single(bot))?;
        let disabled =
            db.recall_threads(run.id(), json!({"scope":"threads","thread_id":target}))?;
        assert!(disabled.contains("first line") && !disabled.contains("two years"));
        Ok(())
    }
}
