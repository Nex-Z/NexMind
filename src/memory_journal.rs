use crate::{
    Workspace,
    memory_files::{Error, Result, hash},
    thread_notes::redact,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

pub fn initialize(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS memory_changes(
        id INTEGER PRIMARY KEY AUTOINCREMENT,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
        path TEXT NOT NULL,prior TEXT,previous_hash TEXT,after_hash TEXT,actor TEXT NOT NULL,via TEXT NOT NULL,
        diff TEXT NOT NULL,added INTEGER NOT NULL,removed INTEGER NOT NULL,revertible INTEGER NOT NULL,
        at INTEGER NOT NULL DEFAULT(CAST(unixepoch('subsec')*1000 AS INTEGER)),pending INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS memory_recent ON memory_changes(bot,pending,id);
        CREATE TABLE IF NOT EXISTS memory_baseline(bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,path TEXT NOT NULL,hash TEXT NOT NULL,body TEXT NOT NULL,bytes INTEGER,stamp INTEGER,PRIMARY KEY(bot,path));
        CREATE TABLE IF NOT EXISTS memory_change_threads(id INTEGER PRIMARY KEY REFERENCES memory_changes(id) ON DELETE CASCADE,thread TEXT NOT NULL);")
}
fn delta(before: &str, after: &str, path: &str) -> (String, usize, usize) {
    let mut diff = format!("--- a/{path}\n+++ b/{path}\n");
    let (mut added, mut removed) = (0, 0);
    if before.len().saturating_add(after.len()) <= 512 * 1024
        && before.lines().count().saturating_mul(after.lines().count()) <= 4_000_000
    {
        let edits = similar::TextDiff::from_lines(before, after);
        for op in edits.ops() {
            use similar::DiffTag::*;
            match op.tag() {
                Insert => added += op.new_range().len(),
                Delete => removed += op.old_range().len(),
                Replace => {
                    added += op.new_range().len();
                    removed += op.old_range().len();
                }
                Equal => (),
            }
        }
        diff.push_str(&edits.unified_diff().context_radius(2).to_string());
    } else {
        for (sign, text) in [('-', before), ('+', after)] {
            for line in text.lines() {
                if sign == '-' {
                    removed += 1;
                } else {
                    added += 1;
                }
                if diff.len() < 32000 {
                    diff.push(sign);
                    diff.push_str(line);
                    diff.push('\n');
                }
            }
        }
    }
    (redact(&diff).chars().take(8000).collect(), added, removed)
}
// Write the journal intent before replacing the file. A later reader settles an
// interrupted change against the contents actually present after the restart.
pub fn stage(
    db: &Connection,
    bot: i64,
    path: &str,
    before: Option<&str>,
    after: Option<&str>,
    via: &str,
) -> Result<i64> {
    let prior = before.map(redact);
    let safe = prior.as_deref() == before;
    let (diff, added, removed) = delta(prior.as_deref().unwrap_or(""), after.unwrap_or(""), path);
    db.execute("INSERT INTO memory_changes(bot,path,prior,previous_hash,after_hash,actor,via,diff,added,removed,revertible,pending) VALUES(?,?,?,?,?,'person',?,?,?,?,?,1)",
        params![bot,path,prior,before.map(hash),after.map(hash),via,diff,added,removed,safe])?;
    Ok(db.last_insert_rowid())
}
pub fn finish(db: &Connection, bot: i64, id: i64, after: Option<&str>) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "UPDATE memory_changes SET pending=0 WHERE id=? AND bot=?",
        params![id, bot],
    )?;
    let path: String = tx.query_row(
        "SELECT path FROM memory_changes WHERE bot=? AND id=?",
        params![bot, id],
        |r| r.get(0),
    )?;
    if let Some(fact) = tx
        .prepare_cached("SELECT fact FROM memory_restatements WHERE id=?")?
        .query_row([id], |r| r.get::<_, String>(0))
        .optional()?
    {
        crate::memory_forget::restated(&tx, &fact)?;
        tx.execute("DELETE FROM memory_restatements WHERE id=?", [id])?;
    }
    tx.execute("DELETE FROM memory_forget_files WHERE id=?", [id])?;
    tx.execute("DELETE FROM memory_archive_transfers WHERE idx=?", [id])?;
    tx.execute("INSERT OR IGNORE INTO memory_tool_receipts SELECT run,call,response FROM pending_memory_tools WHERE change=?", [id])?;
    tx.execute("DELETE FROM pending_memory_tools WHERE change=?", [id])?;
    baseline(&tx, bot, &path, after)?;
    tx.execute("DELETE FROM memory_changes WHERE bot=?1 AND pending=0 AND id<=
       (SELECT id FROM memory_changes WHERE bot=?1 AND pending=0 ORDER BY id DESC LIMIT 1 OFFSET 500)",[bot])?;
    tx.commit()?;
    Ok(())
}
pub fn baseline(db: &Connection, bot: i64, path: &str, after: Option<&str>) -> Result<()> {
    if let Some(text) = after {
        db.execute("INSERT INTO memory_baseline(bot,path,hash,body) VALUES(?,?,?,?) ON CONFLICT(bot,path) DO UPDATE SET hash=excluded.hash,body=excluded.body,stamp=NULL,bytes=NULL",
            params![bot,path,hash(text),redact(text)])?;
    } else {
        db.execute(
            "DELETE FROM memory_baseline WHERE bot=? AND path=?",
            params![bot, path],
        )?;
    }
    Ok(())
}
pub fn list(db: &Connection, bot: i64, limit: usize) -> Result<Vec<Value>> {
    Ok(db.prepare_cached("SELECT id,path,previous_hash,after_hash,actor,via,diff,added,removed,revertible,at,(SELECT thread FROM memory_change_threads t WHERE t.id=memory_changes.id) FROM memory_changes WHERE bot=? AND pending=0 ORDER BY id DESC LIMIT ?")?
        .query_map(params![bot,limit],|r|{
            let prev=r.get::<_,Option<String>>(2)?;let after=r.get::<_,Option<String>>(3)?;
            let mut value=json!({"id":r.get::<_,i64>(0)?.to_string(),"botId":bot.to_string(),"path":r.get::<_,String>(1)?,
                "kind":if prev.is_none(){"created"}else if after.is_none(){"deleted"}else{"edited"},
                "beforeHash":prev,"afterHash":after,"actor":r.get::<_,String>(4)?,"via":r.get::<_,String>(5)?,
                "diff":r.get::<_,String>(6)?,"added":r.get::<_,usize>(7)?,"removed":r.get::<_,usize>(8)?,
                "canRevert":r.get::<_,bool>(9)?,"at":r.get::<_,i64>(10)?});
            if let Some(thread)=r.get::<_,Option<String>>(11)?{
                value["threadId"]=json!(thread);
                if let Some(crate::history::Thread::Bot(id))=crate::history::Thread::from_wire(&thread)
                    && let Some(title)=db.prepare_cached("SELECT name FROM visible_direct_threads WHERE id=?")?.query_row([id],|r|r.get::<_,String>(0)).optional()?{
                    value["threadTitle"]=json!(title);
                }
            }
            if value["canRevert"]==false {value["revertUnavailableReason"]=json!("原文中含有已屏蔽的凭据");}
            Ok(value)
        })?.collect::<rusqlite::Result<Vec<_>>>()?)
}
impl Workspace {
    pub fn revert_memory(&self, bot: i64, id: i64) -> Result<Value> {
        let (path,prior,can):(String,Option<String>,bool)=self.0.query_row("SELECT path,prior,revertible FROM memory_changes WHERE bot=? AND id=? AND pending=0",params![bot,id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(Error::NotFound)?;
        if !can {
            return Err(Error::Path);
        }
        let content = if path == crate::memory_files::INDEX {
            Some(prior.as_deref().unwrap_or(""))
        } else {
            prior.as_deref()
        };
        self.write_memory(bot, &path, content, None, "revert")
    }
}
