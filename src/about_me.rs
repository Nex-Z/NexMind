use crate::{Workspace, history::Thread, memory_update};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::sync::LazyLock;

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS personal_profile(id INTEGER PRIMARY KEY CHECK(id=1),about TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS learned_facts(id INTEGER PRIMARY KEY AUTOINCREMENT,bot INTEGER NOT NULL,name TEXT NOT NULL,fact TEXT NOT NULL,line TEXT NOT NULL,at INTEGER NOT NULL DEFAULT(CAST(unixepoch('subsec')*1000 AS INTEGER)));
      CREATE TABLE IF NOT EXISTS removed_preferences(id INTEGER PRIMARY KEY,key TEXT NOT NULL UNIQUE);
      CREATE TABLE IF NOT EXISTS person_started_turns(run INTEGER PRIMARY KEY REFERENCES job_runs(id) ON DELETE CASCADE);")
}
pub(crate) fn record_origin(tx: &Transaction, run: i64, thread: Thread) -> Result<()> {
    let owned:bool=match thread {
        Thread::Bot(id)=>tx.query_row("SELECT EXISTS(SELECT 1 FROM dm_active a WHERE a.id=(SELECT max(id) FROM dm_active WHERE bot=?) AND NOT EXISTS(SELECT 1 FROM assistant_messages b WHERE b.message=a.id) AND NOT EXISTS(SELECT 1 FROM check_back_deliveries d WHERE d.message=a.id))",[id],|r|r.get(0))?,
        Thread::Channel(id)=>tx.query_row("SELECT EXISTS(SELECT 1 FROM room_messages m WHERE m.id=(SELECT max(id) FROM room_messages WHERE channel=?1) AND
            (NOT EXISTS(SELECT 1 FROM channel_speakers s WHERE s.message=m.id) OR EXISTS(SELECT 1 FROM job_runs r JOIN person_started_turns p ON p.run=r.id WHERE r.room=m.id AND r.thread=?2)))",params![id,thread.wire_id()],|r|r.get(0))?
    };
    if owned {
        tx.execute("INSERT INTO person_started_turns VALUES(?)", [run])?;
    }
    Ok(())
}
pub(crate) fn about(db: &Connection) -> Result<String> {
    Ok(db
        .query_row("SELECT about FROM personal_profile WHERE id=1", [], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
        .unwrap_or_default())
}
pub(crate) fn write(db: &Connection, text: &str) -> Result<()> {
    db.execute("INSERT INTO personal_profile VALUES(1,?) ON CONFLICT(id) DO UPDATE SET about=excluded.about",[text])?;
    Ok(())
}
pub(crate) static LEARNED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*-\s*\d{4}-\d\d-\d\d · learned by [^·\n]* · ").unwrap());
pub(crate) fn identity(text: &str) -> String {
    fact_identity(&LEARNED.replace(text, ""))
}
pub(crate) fn fact_identity(text: &str) -> String {
    static BULLET: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*(?:[-*•]|\d+[.)])\s+").unwrap());
    let trimmed = BULLET.replace(text, "");
    let normalized = icu_normalizer::ComposingNormalizer::new_nfc().normalize(&trimmed);
    let flat = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.strip_suffix('.')
        .unwrap_or(&flat)
        .trim_end()
        .to_owned()
}
impl Workspace {
    pub fn about_me(&self) -> Result<String> {
        about(&self.0)
    }
    pub fn save_about_me(&self, text: &str, expected: Option<&str>) -> Result<Option<String>> {
        if text.encode_utf16().count() > 24000 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        if let Some(old) = expected
            && old != about(&tx)?
        {
            return Ok(None);
        }
        let clean = crate::thread_notes::redact(text);
        write(&tx, &clean)?;
        tx.commit()?;
        Ok(Some(clean))
    }
    pub fn learned_facts(&self) -> Result<Vec<Value>> {
        self.0.prepare_cached("SELECT id,bot,name,fact,line,at FROM learned_facts ORDER BY id DESC LIMIT 200")?.query_map([],|r|Ok(json!({
            "id":r.get::<_,i64>(0)?.to_string(),"botId":r.get::<_,i64>(1)?.to_string(),"botName":r.get::<_,String>(2)?,
            "text":r.get::<_,String>(3)?,"line":r.get::<_,String>(4)?,"at":r.get::<_,i64>(5)?})))?.collect()
    }
    pub fn remove_learned(&self, id: i64) -> Result<Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let (fact, line): (String, String) = tx.query_row(
            "SELECT fact,line FROM learned_facts WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let current = about(&tx)?;
        let mut lines: Vec<_> = current.split('\n').collect();
        if let Some(i) = lines.iter().position(|s| *s == line) {
            lines.remove(i);
            write(&tx, &lines.join("\n"))?;
        }
        tx.execute("DELETE FROM learned_facts WHERE id=?", [id])?;
        tx.execute(
            "INSERT OR REPLACE INTO removed_preferences(key) VALUES(?)",
            [identity(&fact)],
        )?;
        tx.execute("DELETE FROM removed_preferences WHERE id IN (SELECT id FROM removed_preferences ORDER BY id DESC LIMIT -1 OFFSET 500)",[])?;
        let response = json!({"ok":true,"aboutMe":about(&tx)?,"learned":self.learned_facts()?});
        tx.commit()?;
        Ok(response)
    }

    pub(crate) fn save_preference(&self, run: i64, call: &str, args: &Value) -> Result<String> {
        let text = args["text"]
            .as_str()
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if text.is_empty()
            || text.encode_utf16().count() > 300
            || args.as_object().is_none_or(|o| {
                o.keys()
                    .any(|k| !matches!(k.as_str(), "scope" | "action" | "text"))
            })
        {
            return Ok(
                "Prefer needs one standing preference in text, at most 300 characters.".into(),
            );
        }
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let (bot, _) = memory_update::active(&tx, run)?;
        if let Some(result) = memory_update::received(&tx, run, call)? {
            return Ok(result);
        }
        let user_started: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM person_started_turns WHERE run=?)",
            [run],
            |r| r.get(0),
        )?;
        if !user_started {
            return Ok(
                "Only a conversation started by the person can save a personal preference.".into(),
            );
        }
        let text = crate::thread_notes::redact(&text);
        crate::memory_forget::restated(&tx, &text)?;
        let current = about(&tx)?;
        let key = identity(&text);
        let removed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM removed_preferences WHERE key=?)",
            [&key],
            |r| r.get(0),
        )?;
        let result = if key.is_empty()
            || removed
            || current.lines().any(|line| identity(line) == key)
        {
            "Already known or previously removed. No preference added."
        } else {
            let name: String =
                tx.query_row("SELECT name FROM visible_bots WHERE id=?", [bot], |r| {
                    r.get(0)
                })?;
            let source = name
                .replace('·', "-")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(60)
                .collect::<String>();
            let line = format!(
                "- {} · learned by {source} · {text}",
                chrono::Local::now().date_naive()
            );
            let next = if current.trim_end().is_empty() {
                line.clone()
            } else {
                format!("{}\n{line}", current.trim_end())
            };
            if next.encode_utf16().count() > 24000 {
                return Ok("About me is full. The preference could not be saved.".into());
            }
            write(&tx, &next)?;
            tx.execute(
                "INSERT INTO learned_facts(bot,name,fact,line) VALUES(?,?,?,?)",
                params![bot, name, text, line],
            )?;
            tx.execute("DELETE FROM learned_facts WHERE id IN (SELECT id FROM learned_facts ORDER BY id DESC LIMIT -1 OFFSET 200)",[])?;
            "Saved in the person's About me, available across bots."
        };
        tx.execute(
            "INSERT INTO memory_tool_receipts VALUES(?,?,?)",
            params![run, call, result],
        )?;
        tx.commit()?;
        Ok(result.into())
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
    fn preferences_are_tied_to_a_person_started_turn_and_can_be_removed_once() -> JobResult<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("profile.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Review")?;
        let other = db.create_bot("Writer")?;
        db.save_about_me("Handwritten.", None)?;
        let pref = json!({"action":"prefer","text":"I prefer café tables."});
        let run = db.start_turn(Thread::Bot(bot), Turn::single(bot))?;
        assert!(
            db.model_memory(run.id(), "a", pref.clone())?
                .contains("started by the person")
        );
        db.end_turn(run, None, End::Completed, "")?;
        db.send(bot, "Please save my standing preference.")?;
        let run = db.start_turn(Thread::Bot(bot), Turn::single(bot))?;
        let ok = db.model_memory(run.id(), "b", pref.clone())?;
        assert!(ok.contains("Saved in"));
        assert_eq!(db.model_memory(run.id(), "b", pref.clone())?, ok);
        let facts = db.learned_facts()?;
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0]["botName"], "Review");
        assert!(db.prompt(other)?.iter().any(|s| {
            s["content"]
                .as_str()
                .is_some_and(|s| s.contains("café tables"))
        }));
        assert!(
            !db.memory_file(bot, crate::memory_files::INDEX)?["exists"]
                .as_bool()
                .unwrap()
        );
        assert!(db.save_about_me("stale", Some("Handwritten."))?.is_none());
        let id = facts[0]["id"].as_str().unwrap().parse()?;
        let reopened = Workspace::open(&path)?;
        assert_eq!(reopened.remove_learned(id)?["aboutMe"], "Handwritten.");
        assert!(reopened.remove_learned(id).is_err());
        assert!(
            db.model_memory(
                run.id(),
                "c",
                json!({"action":"prefer","text":"I prefer cafe\u{301} tables"})
            )?
            .starts_with("Already known")
        );
        assert!(db.learned_facts()?.is_empty());
        db.end_turn(run, None, End::Completed, "done")?;
        Ok(())
    }
}
