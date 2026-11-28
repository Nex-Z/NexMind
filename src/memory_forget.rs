use crate::{
    Workspace, about_me,
    history::Thread,
    memory_files::{self, INDEX},
    memory_update,
};
use regex::Regex;
use rusqlite::{Connection, Result, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::Value;
use std::sync::LazyLock;

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS forgotten_passages(id INTEGER PRIMARY KEY,passage TEXT NOT NULL UNIQUE);
        CREATE TABLE IF NOT EXISTS memory_forget_files(id INTEGER PRIMARY KEY REFERENCES memory_changes(id) ON DELETE CASCADE,
            body TEXT NOT NULL,run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,call TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS memory_restatements(id INTEGER PRIMARY KEY REFERENCES memory_changes(id) ON DELETE CASCADE,fact TEXT NOT NULL);")
}
fn fold(s: &str) -> String {
    icu_normalizer::ComposingNormalizer::new_nfkc()
        .normalize(s)
        .to_lowercase()
        .replace(['‘', '’', 'ʼ'], "'")
        .replace(['“', '”'], "\"")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
struct Passage(String);
impl Passage {
    fn new(s: &str) -> Option<Self> {
        let key = fold(s);
        (key.chars().filter(|c| c.is_alphanumeric()).take(3).count() == 3).then_some(Self(key))
    }
    fn matches(&self, raw: &str) -> bool {
        let text = fold(raw);
        text.match_indices(&self.0).any(|(i, word)| {
            !text[..i]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
                && !text[i + word.len()..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric)
        })
    }
}
pub(crate) fn restated(db: &Connection, text: &str) -> Result<()> {
    let forgotten = db
        .prepare_cached("SELECT id,passage FROM forgotten_passages")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>>>()?;
    let mut changed = false;
    for (id, passage) in forgotten {
        if Passage(passage).matches(text) {
            db.execute("DELETE FROM forgotten_passages WHERE id=?", [id])?;
            changed = true;
        }
    }
    if changed {
        db.execute(
            "DELETE FROM removed_preferences WHERE key=?",
            [about_me::identity(text)],
        )?;
    }
    Ok(())
}
fn without_mentions(raw: &str, passage: &Passage) -> (String, usize) {
    static MARKS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?: · (?:updated|confirmed|until|expired|superseded|moved) \d{4}-\d\d-\d\d)+$")
            .unwrap()
    });
    let lines: Vec<_> = raw.split('\n').collect();
    let mut kept = Vec::new();
    let mut i = 0;
    let mut removed = 0;
    let mut frontmatter = lines[0].trim() == "---";
    while i < lines.len() {
        let line = lines[i];
        if frontmatter || line.trim_start().starts_with('#') {
            if i > 0 && line.trim() == "---" {
                frontmatter = false;
            }
            kept.push(line);
            i += 1;
            continue;
        }
        let (end, fact) = if let Some(entry) = crate::memory_entries::entry(&lines, i) {
            let mut fact = MARKS.replace(entry.body, "").replace("~~", "");
            for detail in &lines[i + 1..entry.end] {
                fact.push(' ');
                fact.push_str(detail);
            }
            (entry.end, fact)
        } else {
            (i + 1, line.replace("~~", ""))
        };
        if passage.matches(&fact) {
            removed += 1;
        } else {
            kept.extend_from_slice(&lines[i..end]);
        }
        i = end;
    }
    (kept.join("\n"), removed)
}
fn forget_profile(db: &Connection, p: &Passage) -> Result<usize> {
    let current = about_me::about(db)?;
    let mut count = 0;
    let next = current
        .split('\n')
        .filter(|line| {
            let remove = p.matches(&about_me::LEARNED.replace(line, ""));
            if remove {
                count += 1;
            }
            !remove
        })
        .collect::<Vec<_>>()
        .join("\n");
    if next != current {
        about_me::write(db, &next)?;
    }
    let rows = db
        .prepare_cached("SELECT id,fact FROM learned_facts")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>>>()?;
    for (id, fact) in rows {
        if p.matches(&fact) {
            db.execute("DELETE FROM learned_facts WHERE id=?", [id])?;
            db.execute(
                "INSERT OR REPLACE INTO removed_preferences(key) VALUES(?)",
                [about_me::identity(&fact)],
            )?;
        }
    }
    db.execute("DELETE FROM removed_preferences WHERE id IN (SELECT id FROM removed_preferences ORDER BY id DESC LIMIT -1 OFFSET 500)",[])?;
    db.execute(
        "INSERT OR REPLACE INTO forgotten_passages(passage) VALUES(?)",
        [&p.0],
    )?;
    db.execute("DELETE FROM forgotten_passages WHERE id IN (SELECT id FROM forgotten_passages ORDER BY id DESC LIMIT -1 OFFSET 200)",[])?;
    Ok(count)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: String,
    old_text: String,
    scope: Option<String>,
}

impl Workspace {
    // All affected documents are prepared in one transaction while holding the
    // bot's file lock. The next writer finishes a batch interrupted between files.
    pub(crate) fn forget(&self, run: i64, call: &str, args: Value) -> memory_files::Result<String> {
        let Ok(raw) = serde_json::from_value::<Request>(args) else {
            return Ok("Forget needs old_text naming the passage.".into());
        };
        if raw.action != "forget"
            || raw.old_text.encode_utf16().count() > 1000
            || raw
                .scope
                .as_deref()
                .is_some_and(|s| !matches!(s, "thread" | "everywhere"))
        {
            return Ok("Invalid passage or scope for forget.".into());
        }
        let Some(p) = Passage::new(&crate::thread_notes::redact(&raw.old_text)) else {
            return Ok("Use a passage with at least three letters or digits.".into());
        };
        let (bot, thread) = memory_update::active(&self.0, run)?;
        let _lock = self.lock_memory(bot)?;
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        memory_update::active(&tx, run)?;
        if let Some(result) = memory_update::received(&tx, run, call)? {
            return Ok(result);
        }
        let mut paths = vec![INDEX.to_owned()];
        paths.extend(
            self.list_memory_files(bot, "memory")?
                .into_iter()
                .filter_map(|f| f["path"].as_str().map(str::to_owned)),
        );
        let mut count = 0;
        for path in paths {
            let (dir, leaf) = self.memory_location(bot, &path, false)?;
            let Some(prior) = memory_files::contents(dir.as_ref(), leaf)? else {
                continue;
            };
            let (next, n) = without_mentions(&prior, &p);
            if n == 0 {
                continue;
            }
            let next = crate::thread_notes::redact(&next);
            let id =
                crate::memory_journal::stage(&tx, bot, &path, Some(&prior), Some(&next), "tool")?;
            tx.execute("UPDATE memory_changes SET actor='bot' WHERE id=?", [id])?;
            tx.execute(
                "INSERT INTO memory_change_threads VALUES(?,?)",
                params![id, thread.wire_id()],
            )?;
            tx.execute(
                "INSERT INTO memory_forget_files VALUES(?,?,?,?)",
                params![id, next, run, call],
            )?;
            count += n;
        }
        let mut profile = 0;
        if let Thread::Bot(id) = thread {
            let doc = self.thread_notes(bot, id)?;
            if doc.scoped && doc.exists && raw.scope.as_deref() != Some("everywhere") {
                let (text, n) = without_mentions(&doc.text, &p);
                if n > 0 {
                    tx.execute(
                        "UPDATE thread_notes SET text=? WHERE thread=?",
                        params![text, id],
                    )?;
                    count += n;
                }
            }
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM person_started_turns WHERE run=?)",
                [run],
                |r| r.get::<_, bool>(0),
            )? {
                profile = forget_profile(&tx, &p)?;
            }
        }
        let result = format!("Removed {count} matching note entries and {profile} About me lines.");
        tx.execute(
            "INSERT INTO memory_tool_receipts VALUES(?,?,?)",
            params![run, call, result],
        )?;
        tx.commit()?;
        self.recover_forgotten(bot)?;
        Ok(memory_update::received(&self.0, run, call)?.unwrap_or(result))
    }
    pub(crate) fn recover_forgotten(&self, bot: i64) -> memory_files::Result<()> {
        loop {
            use rusqlite::OptionalExtension;
            let next=self.0.prepare_cached("SELECT c.id,c.path,c.previous_hash,c.after_hash,f.body,f.run,f.call FROM memory_forget_files f JOIN memory_changes c ON c.id=f.id WHERE c.bot=? ORDER BY c.id LIMIT 1")?
                .query_row([bot],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,i64>(5)?,r.get::<_,String>(6)?))).optional()?;
            let Some((id, path, before, after, body, run, call)) = next else {
                break;
            };
            let (dir, leaf) = self.memory_location(bot, &path, false)?;
            let hash = memory_files::contents(dir.as_ref(), leaf)?
                .as_deref()
                .map(memory_files::hash);
            if hash.as_ref() == Some(&before) {
                memory_files::replace_file(
                    dir.as_ref().ok_or(memory_files::Error::Path)?,
                    leaf,
                    Some(&body),
                )?;
            } else if hash.as_ref() != Some(&after) {
                let tx = self.0.unchecked_transaction()?;
                tx.execute("UPDATE memory_tool_receipts SET response=response||' An externally changed file was preserved: '||? WHERE run=? AND call=?",params![path,run,call])?;
                tx.execute("DELETE FROM memory_changes WHERE id=?", [id])?;
                tx.commit()?;
                continue;
            }
            crate::memory_journal::finish(&self.0, bot, id, Some(&body))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        jobs::{End, JobResult},
        room::Turn,
    };
    use serde_json::json;
    #[test]
    fn mention_matching_keeps_source_headings_metadata_and_nonmatching_words() {
        let p = Passage::new("Oak Street").unwrap();
        let note = "---\nalias: Oak Street\n---\n# Oak Street\n- 2025-01-02 · from Oak Street · tea\n  with milk\n- 2025-01-02 · Address:\n  14 Ｏａｋ\n  Street\n- on Oak Street\n";
        let (kept, n) = without_mentions(note, &p);
        assert_eq!(n, 2);
        assert_eq!(
            kept,
            "---\nalias: Oak Street\n---\n# Oak Street\n- 2025-01-02 · from Oak Street · tea\n  with milk\n"
        );
        let ist = Passage::new("IST").unwrap();
        assert!(!ist.matches("dentist"));
        assert!(ist.matches("(IST)"));
        assert!(Passage::new("ab").is_none());
    }

    #[test]
    fn forget_updates_only_owned_layers_and_explicit_restatement_clears_the_matching_block()
    -> JobResult<()> {
        let d = tempfile::tempdir()?;
        let path = d.path().join("forget.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("A")?;
        let second = db.create_bot("Other")?;
        let task = db.create_project_task(bot, "Work", false, None)?;
        let sibling = db.create_project_task(bot, "Elsewhere", false, None)?;
        let fact = "I prefer linen.";
        let other = "Handwritten.";
        db.save_about_me(other, None)?;
        for name in [
            INDEX,
            "memory/Topic.md",
            "memory/archive.md",
            "memory/log/2026-01-01.md",
        ] {
            db.write_memory(
                bot,
                name,
                Some(&format!("# Linen\n{fact}\nUnrelated.\n")),
                None,
                "ui",
            )?;
        }
        db.write_thread_notes(bot, task, Some(fact), None)?;
        db.write_thread_notes(bot, sibling, Some(fact), None)?;
        db.write_memory(second, INDEX, Some(fact), None, "ui")?;
        db.send(task, "Remember my preference")?;
        let run = db.start_turn(Thread::Bot(task), Turn::single(bot))?;
        let pref = json!({"action":"prefer","text":fact});
        assert!(
            db.model_memory(run.id(), "p", pref.clone())?
                .starts_with("Saved")
        );
        let forget = json!({"action":"forget","old_text":"LINEN"});
        let ack = db.model_memory(run.id(), "f", forget.clone())?;
        assert_eq!(ack, "Removed 4 matching note entries and 1 About me lines.");
        let reopen = Workspace::open(&path)?;
        assert_eq!(reopen.model_memory(run.id(), "f", forget)?, ack);
        assert_eq!(db.about_me()?, other);
        assert!(db.learned_facts()?.is_empty());
        for path in [INDEX, "memory/Topic.md", "memory/archive.md"] {
            assert_eq!(db.memory_file(bot, path)?["text"], "# Linen\nUnrelated.\n");
        }
        assert!(
            db.memory_file(bot, "memory/log/2026-01-01.md")?["text"]
                .as_str()
                .unwrap()
                .contains(fact)
        );
        assert_eq!(db.thread_notes(bot, task)?.text, "");
        assert_eq!(db.thread_notes(bot, sibling)?.text, fact);
        assert_eq!(db.memory_file(second, INDEX)?["text"], fact);
        db.model_memory(
            run.id(),
            "bad",
            json!({"action":"supersede","old_text":"not present","text":fact}),
        )?;
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM forgotten_passages", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
        db.model_memory(
            run.id(),
            "new",
            json!({"scope":"everywhere","action":"append","text":fact}),
        )?;
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM forgotten_passages", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        assert!(
            db.model_memory(run.id(), "restored", pref)?
                .starts_with("Saved")
        );
        db.end_turn(run, None, End::Completed, "Done")?;
        Ok(())
    }
}
