use crate::{Workspace, history::Thread};
use rusqlite::{Result, Transaction, TransactionBehavior, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS thread_notes(
        thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,text TEXT NOT NULL);")
}
#[derive(Clone, Serialize)]
pub struct Document {
    pub path: String,
    pub text: String,
    pub hash: String,
    pub exists: bool,
    pub scoped: bool,
}
pub enum Saved {
    Document(Document),
    Conflict(Document),
    TooLarge,
}

fn read(db: &rusqlite::Connection, bot: i64, thread: i64) -> Result<Document> {
    let (text,scoped):(Option<String>,bool)=db.query_row("SELECT n.text,t.id IS NOT coalesce(
      (SELECT t2.id FROM bot_main_threads m JOIN direct_threads t2 ON t2.id=m.choice
        LEFT JOIN task_flags f ON f.thread=t2.id WHERE m.bot=t.bot AND f.archived IS NULL
        AND NOT EXISTS(SELECT 1 FROM routine_runs r WHERE r.thread=t2.id)),
      (SELECT t3.id FROM direct_threads t3 JOIN task_times c ON c.thread=t3.id WHERE t3.bot=t.bot
        AND NOT EXISTS(SELECT 1 FROM routine_runs r WHERE r.thread=t3.id) ORDER BY c.created,t3.id DESC LIMIT 1))
      FROM visible_direct_threads t LEFT JOIN thread_notes n ON n.thread=t.id WHERE t.id=? AND t.bot=?",params![thread,bot],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let exists = text.is_some();
    let text = text.unwrap_or_default();
    let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
    Ok(Document {
        path: format!("memory/threads/{}.md", Thread::Bot(thread).wire_id()),
        text,
        hash,
        exists,
        scoped,
    })
}
pub(crate) fn redact(text: &str) -> String {
    static PEM: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)",
        )
        .unwrap()
    });
    let redact = |capture: &regex::Captures| {
        format!("«redacted {} chars»", capture[0].encode_utf16().count())
    };
    let text = PEM.replace_all(text, redact);
    static TOKENS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?ix)
        \b(?:sk-|(?:sk|rk)_(?:live|test)_|xai-|gsk_|csk-|hf_|pypi-AgE|gh[opusr]_|github_pat_|gl(?:pat|dt|rt|rtr)-|xox[abposr]-|xapp-|whsec_|bak_|ntn_|pplx-|npm_|om[dg]_|AIza)[a-z0-9_.-]{8,}
        | \b(?:AKIA|ASIA)[0-9A-Z]{16}\b | \bSG\.[a-z0-9_-]+\.[a-z0-9_-]+
        | \bLLM\|\d+\|[a-z0-9_-]+ | \beyJ[a-z0-9_-]+\.[a-z0-9_-]+\.[a-z0-9_-]+").expect("credential token patterns")
    });
    static ASSIGNED: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"(?ix)
        (?P<label>
            \bBearer\s+
            | \b(?:[\w-]*[_-])?(?:api[_-]?keys?|keys?|secrets?|tokens?|passwords?|passwd|authorization|auth[_-]?tokens?|access[_-]?keys?)["']?\s*[:=]\s*["']?
            | --(?:token|password|passwd|api-key|secret|access-key|auth-token)(?:=|\s+)["']?
        )(?P<value>[A-Za-z0-9._~+/=-]{8,})"#).expect("labelled credential patterns")
    });
    static BASIC: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r#"(?i)(\bAuthorization["']?\s*[:=]\s*["']?Basic\s+)([a-z0-9+/]{4,}={0,2})"#,
        )
        .unwrap()
    });
    let text = TOKENS.replace_all(&text, redact);
    let text = BASIC.replace_all(&text, |c: &regex::Captures| {
        format!("{}«redacted {} chars»", &c[1], c[2].len())
    });
    let text = ASSIGNED.replace_all(&text, |c: &regex::Captures| {
        format!(
            "{}«redacted {} chars»",
            &c["label"],
            c["value"].encode_utf16().count()
        )
    });
    static URL: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?P<label>[a-zA-Z][a-zA-Z0-9+.-]*://[^\s/:@]+:)(?P<pass>[^\s/@]+)@")
            .unwrap()
    });
    let text = URL.replace_all(&text, |c: &regex::Captures| {
        format!(
            "{}«redacted {} chars»@",
            &c["label"],
            c["pass"].encode_utf16().count()
        )
    });
    if let Ok(key) = std::env::var("NEXMIND_MODEL_API_KEY")
        && !key.is_empty()
    {
        return text.replace(
            &key,
            &format!("«redacted {} chars»", key.encode_utf16().count()),
        );
    }
    text.into_owned()
}
impl Workspace {
    pub fn thread_notes(&self, bot: i64, thread: i64) -> Result<Document> {
        read(&self.0, bot, thread)
    }
    pub fn write_thread_notes(
        &self,
        bot: i64,
        thread: i64,
        text: Option<&str>,
        expected: Option<&str>,
    ) -> Result<Saved> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let current = read(&tx, bot, thread)?;
        let clean = text.map(redact);
        if clean.as_ref().is_some_and(|t| t.len() > 256 * 1024) {
            return Ok(Saved::TooLarge);
        }
        if expected.is_some_and(|hash| hash != current.hash) {
            return Ok(Saved::Conflict(current));
        }
        if let Some(text) = clean {
            tx.execute("INSERT INTO thread_notes(thread,text) VALUES(?,?) ON CONFLICT(thread) DO UPDATE SET text=excluded.text WHERE text<>excluded.text",params![thread,text])?;
        } else {
            tx.execute("DELETE FROM thread_notes WHERE thread=?", [thread])?;
        }
        let doc = read(&tx, bot, thread)?;
        tx.commit()?;
        Ok(Saved::Document(doc))
    }

    pub(crate) fn notes_prompt(&self, thread: i64) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        let text = self
            .0
            .prepare_cached("SELECT text FROM thread_notes WHERE thread=?")?
            .query_row([thread], |r| r.get::<_, String>(0))
            .optional()?;
        let Some(raw) = text else { return Ok(None) };
        let loaded = loaded_notes(&raw, chrono::Local::now().date_naive());
        Ok((!loaded.is_empty())
            .then(|| format!("Notes for this conversation, saved by its participants:\n{loaded}")))
    }
}

fn loaded_notes(raw: &str, today: chrono::NaiveDate) -> String {
    load_with_limits(raw, today, 100, 12000)
}
pub(crate) fn load_with_limits(
    raw: &str,
    today: chrono::NaiveDate,
    lines_limit: usize,
    bytes_limit: usize,
) -> String {
    if !raw.contains(" · until ") && !raw.contains('\r') {
        return bounded_prefix(raw.trim(), lines_limit, bytes_limit).to_owned();
    }
    let text = visible_notes(raw, today, false);
    bounded_prefix(text.trim(), lines_limit, bytes_limit).to_owned()
}

pub(crate) fn bounded_prefix(text: &str, lines: usize, bytes: usize) -> &str {
    if lines == 0 {
        return "";
    }
    let prefix = &text[..text.floor_char_boundary(bytes.min(text.len()))];
    let end = prefix
        .match_indices('\n')
        .nth(lines - 1)
        .map_or(prefix.len(), |(at, _)| at);
    &prefix[..end]
}

pub(crate) fn visible_notes(raw: &str, today: chrono::NaiveDate, hide_superseded: bool) -> String {
    static UNTIL: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r" · until (\d{4}-\d{2}-\d{2})(?: · |$)").unwrap());
    let lines: Vec<_> = raw.lines().collect();
    let mut kept = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(entry) = crate::memory_entries::entry(&lines, i) else {
            kept.push(lines[i]);
            i += 1;
            continue;
        };
        let struck = entry.body.starts_with("~~");
        let expired = !struck
            && UNTIL
                .captures(entry.body)
                .and_then(|c| chrono::NaiveDate::parse_from_str(&c[1], "%Y-%m-%d").ok())
                .is_some_and(|end| end < today);
        if !expired && !(hide_superseded && struck) {
            kept.extend_from_slice(&lines[i..entry.end]);
        }
        i = entry.end;
    }
    kept.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versioned_private_notes_follow_their_thread_across_clients() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.sqlite");
        let mut db = Workspace::open(&path)?;
        let other = Workspace::open(&path)?;
        let primary = db.create_bot("Editor")?;
        let second = db.create_bot("Other")?;
        let task = db.create_project_task(primary, "Report", false, None)?;
        let original = db.thread_notes(primary, task)?;
        assert!(original.scoped && !original.exists);
        assert_eq!(
            original.hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert!(!db.thread_notes(primary, primary)?.scoped);
        assert!(db.thread_notes(second, task).is_err());
        let Saved::Document(saved) = db.write_thread_notes(
            primary,
            task,
            Some("Cedar\napi_key=example_secret_123"),
            Some(&original.hash),
        )?
        else {
            panic!()
        };
        assert!(saved.exists && !saved.text.contains("example_secret"));
        assert!(
            matches!(other.write_thread_notes(primary,task,Some("conflict"),Some(&original.hash))?,Saved::Conflict(current) if current.hash==saved.hash)
        );
        assert!(
            other
                .prompt(task)?
                .iter()
                .any(|m| m["content"].as_str().is_some_and(|s| s.contains("Cedar")))
        );
        assert!(
            !other
                .prompt(primary)?
                .iter()
                .any(|m| m["content"].as_str().is_some_and(|s| s.contains("Cedar")))
        );
        db.set_main_thread(primary, Some(task))?;
        assert!(
            !other.thread_notes(primary, task)?.scoped
                && other.thread_notes(primary, primary)?.scoped
        );
        assert!(matches!(
            other.write_thread_notes(primary, task, Some(&"界".repeat(90000)), None)?,
            Saved::TooLarge
        ));
        assert!(
            matches!(db.write_thread_notes(primary,task,None,None)?,Saved::Document(doc) if !doc.exists)
        );
        assert!(other.notes_prompt(task)?.is_none());
        db.write_thread_notes(primary, task, Some("Delete with this conversation"), None)?;
        db.delete_tasks(primary, &[task], false)?;
        assert!(other.thread_notes(primary, task).is_err());
        assert!(other.notes_prompt(task)?.is_none());
        Ok(())
    }
    #[test]
    fn oldest_automation_thread_never_becomes_the_memory_home() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory-home.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let run = db.create_task(bot, "Webhook", true)?;
        db.0.execute(
            "INSERT INTO routine_runs(bot,name,prompt,trigger,scheduled,created,status,thread)
            VALUES(?,'Door','Review','webhook',1,1,'completed',?)",
            params![bot, run],
        )?;
        db.delete_tasks(bot, &[bot], false)?;
        assert!(db.thread_notes(bot, run)?.scoped);
        let personal = db.create_task(bot, "Notes", false)?;
        db.update_task(
            bot,
            personal,
            crate::task_state::TaskPatch {
                archived: Some(Some(1.)),
                ..Default::default()
            },
        )?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert!(db.thread_notes(bot, run)?.scoped);
        assert!(!db.thread_notes(bot, personal)?.scoped);
        Ok(())
    }

    #[test]
    fn writing_notes_preserves_prose_around_redacted_credentials() {
        let note = "Basic configuration, Authorization: Basic QUJDREVGRw==.
api_key=some_token123
See https://person:oldpass123@localhost.";
        let clean = redact(note);
        assert!(clean.starts_with("Basic configuration, Authorization: Basic «redacted 12 chars»"));
        assert!(clean.contains("api_key=«redacted 13 chars»"));
        assert!(clean.contains("https://person:«redacted 10 chars»@localhost."));
        assert_eq!(redact(&clean), clean);
    }
    #[test]
    fn loading_omits_expired_entries_and_limits_the_prompt_at_character_boundaries() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 1, 10).unwrap();
        let note = "- 2026-01-01 · Old · until 2026-01-09\n  details\n- 2026-01-01 · Today · until 2026-01-10\nHandwritten";
        assert_eq!(
            loaded_notes(note, today),
            "- 2026-01-01 · Today · until 2026-01-10\nHandwritten"
        );
        assert_eq!(loaded_notes(&"x\n".repeat(130), today).lines().count(), 100);
        assert_eq!(
            loaded_notes(&format!("a{}", "界".repeat(5000)), today).len(),
            11998
        );
    }
}
