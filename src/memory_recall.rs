use crate::{Workspace, memory_update::active};
use rusqlite::{Transaction, params};
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) fn initialize(tx: &Transaction) -> rusqlite::Result<()> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='memory_recall_fts')",
        [],
        |r| r.get(0),
    )?;
    if exists {
        return Ok(());
    }
    tx.execute_batch("CREATE VIRTUAL TABLE memory_recall_fts USING fts5(body,content='memory_baseline',content_rowid='rowid',tokenize='trigram');
        CREATE TRIGGER memory_recall_insert AFTER INSERT ON memory_baseline BEGIN
        INSERT INTO memory_recall_fts(rowid,body) VALUES(NEW.rowid,NEW.body); END;
        CREATE TRIGGER memory_recall_delete AFTER DELETE ON memory_baseline BEGIN
        INSERT INTO memory_recall_fts(memory_recall_fts,rowid,body) VALUES('delete',OLD.rowid,OLD.body); END;
        CREATE TRIGGER memory_recall_change AFTER UPDATE OF body ON memory_baseline WHEN OLD.body<>NEW.body BEGIN
        INSERT INTO memory_recall_fts(memory_recall_fts,rowid,body) VALUES('delete',OLD.rowid,OLD.body);
        INSERT INTO memory_recall_fts(rowid,body) VALUES(NEW.rowid,NEW.body); END;
        INSERT INTO memory_recall_fts(memory_recall_fts) VALUES('rebuild');")
}
pub(crate) fn tool() -> Value {
    json!({"type":"function","function":{"name":"session_search","description":"Search the bot's own durable memory, topics, dated logs and archived facts for a user request. Returns excerpts with their source file. Search words must all appear. Use scope threads to find the bot's other conversations by title or notes, or to read one using thread_id and an optional before cursor.","parameters":{"type":"object","required":["scope"],"additionalProperties":false,"properties":{"scope":{"type":"string","enum":["memory","threads"]},"query":{"type":"string","maxLength":500},"thread_id":{"type":"string"},"before":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":25}}}}})
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    scope: String,
    query: String,
    limit: Option<usize>,
}

impl Workspace {
    pub(crate) fn recall_memory(&self, run: i64, args: Value) -> rusqlite::Result<String> {
        if args["scope"] == "threads" {
            return self.recall_threads(run, args);
        }
        let (bot, thread) = active(&self.0, run)?;
        if !self.memory_enabled(bot)? {
            return Ok("Memory is disabled for this bot.".into());
        }
        let Ok(args) = serde_json::from_value::<Query>(args) else {
            return Ok("Invalid session_search arguments.".into());
        };
        if args.scope != "memory" || args.query.len() > 2000 {
            return Ok("Use scope memory and a short query.".into());
        }
        let words = args
            .query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        if words.is_empty() {
            return Ok("Enter at least one search word.".into());
        }
        if let Err(e) = self.observe_memory(bot, Some(thread)) {
            return Ok(e.to_string());
        }
        let mut result = String::new();
        let limit = args.limit.unwrap_or(12).clamp(1, 25);
        let search = words
            .iter()
            .filter(|w| w.chars().count() >= 3)
            .map(|w| format!("\"{w}\""))
            .collect::<Vec<_>>()
            .join(" AND ");
        let mut stmt=self.0.prepare_cached(if search.is_empty(){
            "SELECT path,body FROM memory_baseline WHERE bot=?1 ORDER BY stamp DESC,path"
        }else{
            "SELECT b.path,b.body FROM memory_recall_fts f JOIN memory_baseline b ON b.rowid=f.rowid WHERE b.bot=?1 AND memory_recall_fts MATCH ?2 ORDER BY rank,b.path"
        })?;
        let mut rows = if search.is_empty() {
            stmt.query([bot])?
        } else {
            stmt.query(params![bot, search])?
        };
        let today = chrono::Local::now().date_naive();
        let mut count = 0;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            let raw: String = row.get(1)?;
            let text = if path == crate::memory_archive::PATH || path.starts_with("memory/log/") {
                raw
            } else {
                crate::thread_notes::visible_notes(&raw, today, true)
            };
            let lower = text.to_lowercase();
            if !words.iter().all(|word| lower.contains(word)) {
                continue;
            }
            let Some(span) = crate::search::match_span(&text, &words[0]) else {
                continue;
            };
            let start = text[..span.start]
                .char_indices()
                .rev()
                .nth(64)
                .map_or(0, |(i, _)| i);
            let end = text[span.end..]
                .char_indices()
                .nth(220)
                .map_or(text.len(), |(i, _)| span.end + i);
            let snippet = text[start..end]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            result.push_str(&format!("[{path}] {snippet}\n"));
            count += 1;
            if count == limit {
                break;
            }
        }
        Ok(if count == 0 {
            "No matching memory files were found.".into()
        } else {
            format!("Earlier notes from this bot:\n{result}")
        })
    }
}
