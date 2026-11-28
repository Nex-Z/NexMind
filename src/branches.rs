use crate::{Workspace, history::Thread};
use rusqlite::{Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params};

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    let ready: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='dm_edges')",
        [],
        |r| r.get(0),
    )?;
    if ready {
        return Ok(());
    }
    tx.execute_batch("CREATE TABLE dm_edges(message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE, bot INTEGER NOT NULL REFERENCES bots(id), parent INTEGER REFERENCES messages(id), CHECK(parent IS NULL OR parent<message));
        CREATE INDEX dm_children ON dm_edges(bot,parent,message);
        CREATE TABLE dm_active(bot INTEGER NOT NULL REFERENCES bots(id), id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE, PRIMARY KEY(bot,id)) WITHOUT ROWID;
        INSERT INTO dm_edges(message,bot,parent) SELECT id,bot,lag(id) OVER(PARTITION BY bot ORDER BY id) FROM messages;
        INSERT INTO dm_active SELECT bot,id FROM messages;
        CREATE VIEW active_messages AS SELECT m.* FROM dm_active a JOIN messages m ON m.id=a.id AND m.bot=a.bot;
        CREATE TRIGGER append_dm_path AFTER INSERT ON messages BEGIN
            INSERT INTO dm_edges(message,bot,parent) VALUES(NEW.id,NEW.bot,(SELECT max(id) FROM dm_active WHERE bot=NEW.bot));
            INSERT INTO dm_active(bot,id) VALUES(NEW.bot,NEW.id);
        END;")
}

pub(crate) fn select_path(tx: &Transaction<'_>, bot: i64, leaf: Option<i64>) -> Result<()> {
    tx.execute("DELETE FROM dm_active WHERE bot=?", [bot])?;
    tx.execute(
        "WITH RECURSIVE path(id) AS (SELECT ?2 WHERE ?2 IS NOT NULL UNION ALL
        SELECT e.parent FROM dm_edges e JOIN path ON e.message=path.id WHERE e.parent IS NOT NULL)
        INSERT INTO dm_active(bot,id) SELECT ?1,id FROM path",
        params![bot, leaf],
    )?;
    Ok(())
}

pub(crate) fn leaf(conn: &Connection, bot: i64) -> Result<Option<i64>> {
    conn.query_row("SELECT max(id) FROM dm_active WHERE bot=?", [bot], |r| {
        r.get(0)
    })
}

impl Workspace {
    pub(crate) fn versions(
        &self,
        bot: i64,
        id: i64,
        parent: Option<i64>,
    ) -> Result<crate::history::Versions> {
        self.0
            .prepare_cached(
                "SELECT max(CASE WHEN message<?2 THEN message END),
            min(CASE WHEN message>?2 THEN message END), count(*) FILTER(WHERE message<=?2),count(*)
            FROM dm_edges WHERE bot=?1 AND parent IS ?3",
            )?
            .query_row(params![bot, id, parent], |r| {
                Ok(crate::history::Versions {
                    previous: r.get(0)?,
                    next: r.get(1)?,
                    index: r.get(2)?,
                    count: r.get(3)?,
                })
            })
    }
    pub(crate) fn branch_change(&mut self, thread: Thread) -> Result<Transaction<'_>> {
        let busy = || {
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                Some("当前回复结束后即可切换或编辑版本".into()),
            )
        };
        if self.turn_running(thread).map_err(|_| busy())? {
            return Err(busy());
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM job_runs WHERE thread=? AND finished IS NULL)",
            [thread.wire_id()],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(busy());
        }
        Ok(tx)
    }
    pub fn edit_bot_text(&mut self, bot: i64, source: i64, text: &str) -> Result<i64> {
        if text.trim().is_empty() {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let tx = self.branch_change(Thread::Bot(bot))?;
        let new = edit_in(&tx, bot, source, text)?;
        tx.commit()?;
        Ok(new)
    }

    pub fn active_direct_leaf(&self, bot: i64) -> Result<Option<i64>> {
        leaf(&self.0, bot)
    }

    pub fn start_edited_turn(
        &mut self,
        id: i64,
        source: i64,
        expected_leaf: i64,
        text: &str,
    ) -> crate::jobs::JobResult<crate::jobs::RunningTurn> {
        if text.trim().is_empty() {
            return Err("编辑的消息不能为空".into());
        }
        let thread = Thread::Bot(id);
        let lock = self.run_lock(thread)?.ok_or("此会话正在回复")?;
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        if leaf(&tx, id)? != Some(expected_leaf) {
            return Err("会话已经更新，请重新打开要编辑的消息".into());
        }
        let owner = self.direct_owner(id)?;
        let edited = edit_in(&tx, id, source, text)?;
        tx.execute(
            "INSERT INTO desktop_message_edits(message) VALUES(?)",
            [edited],
        )?;
        let run = crate::jobs::record_start(&tx, thread, crate::room::Turn::single(owner), lock)?;
        tx.commit()?;
        Ok(run)
    }

    pub fn prompt_at_leaf(&self, bot: i64) -> Result<(Vec<serde_json::Value>, Option<i64>)> {
        let tx = self.0.unchecked_transaction()?;
        let anchor = leaf(&tx, bot)?;
        let prompt = self.prompt(bot)?;
        tx.commit()?;
        Ok((prompt, anchor))
    }

    pub fn save_anchored_reply(&mut self, bot: i64, parent: Option<i64>, text: &str) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_anchored_reply(&tx, bot, parent, text)?;
        tx.commit()
    }

    pub fn switch_version(&mut self, bot: i64, version: i64) -> Result<i64> {
        let tx = self.branch_change(Thread::Bot(bot))?;
        let tip = switch_path(&tx, bot, version)?;
        tx.commit()?;
        Ok(tip)
    }

    pub fn switch_wire_version(
        &mut self,
        owner: i64,
        task: Option<i64>,
        wire: i64,
    ) -> Result<String> {
        let id = self.direct_send_thread(owner, task)?;
        let thread = Thread::Bot(id);
        let tx = self.branch_change(thread)?;
        let version = crate::forks::local_number(&tx, thread, wire)?;
        let tip = switch_path(&tx, id, version)?;
        let result = thread.message_id(crate::forks::wire_number(&tx, thread, tip)?);
        tx.commit()?;
        Ok(result)
    }

    pub fn start_fresh(&mut self, owner: i64, task: Option<i64>) -> Result<serde_json::Value> {
        use serde_json::{Value, json};
        let id = self.direct_send_thread(owner, task)?;
        let thread = Thread::Bot(id);
        let tx = self.branch_change(thread)?;
        tx.execute("INSERT OR IGNORE INTO rewound_threads VALUES(?)", [id])?;
        let previous = leaf(&tx, id)?;
        let mut divider = Value::Null;
        if let Some(last) = previous {
            let already_fresh: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM restored_messages WHERE dm=? AND
                 json_extract(metadata,'$.kind')='compaction' AND json_extract(metadata,'$.compaction.fresh')=1)",
                [last], |r| r.get(0),
            )?;
            if !already_fresh {
                let folded = thread.message_id(crate::forks::wire_number(&tx, thread, last)?);
                let compaction = json!({"summary":"","firstKeptId":"","foldedThroughId":folded,
                    "tokensBefore":0,"by":"person","fresh":true});
                crate::replies::insert_text(&tx, thread, "已开始新的上下文", None)?;
                let message = tx.last_insert_rowid();
                tx.execute("INSERT INTO assistant_messages VALUES(?)", [message])?;
                tx.execute(
                    "INSERT INTO restored_messages(dm,assistant,record,metadata) VALUES(?,1,0,?)",
                    params![
                        message,
                        json!({"kind":"compaction","compaction":compaction}).to_string()
                    ],
                )?;
                divider = json!({"id":thread.message_id(message),"role":"bot","kind":"compaction",
                    "parentId":folded,"compaction":compaction});
            }
        }
        tx.commit()?;
        Ok(json!({"ok":true,"message":divider,"threadId":thread.wire_id()}))
    }

    pub fn on_active_path(&self, thread: Thread, message: i64) -> Result<bool> {
        match thread {
            Thread::Bot(bot) => self.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM dm_active WHERE bot=? AND id=?)",
                params![bot, message],
                |r| r.get(0),
            ),
            Thread::Channel(_) => Ok(true),
        }
    }
}

fn switch_path(tx: &Transaction<'_>, bot: i64, version: i64) -> Result<i64> {
    tx.query_row("SELECT 1 FROM dm_edges e JOIN visible_direct_threads b ON b.id=e.bot WHERE e.bot=? AND e.message=?", params![bot,version], |_|Ok(()))?;
    let mut tip = version;
    {
        let mut next=tx.prepare_cached("SELECT e.message FROM dm_edges e LEFT JOIN message_order o ON o.dm=e.message WHERE e.bot=? AND e.parent=? ORDER BY coalesce(o.at_ms,0) DESC,e.message DESC LIMIT 1")?;
        while let Some(child) = next.query_row(params![bot, tip], |r| r.get(0)).optional()? {
            tip = child;
        }
    }
    select_path(tx, bot, Some(tip))?;
    tx.execute(
        "INSERT OR IGNORE INTO rewound_threads(thread) VALUES(?)",
        [bot],
    )?;
    Ok(tip)
}

pub(crate) fn insert_anchored_reply(
    tx: &Transaction<'_>,
    bot: i64,
    parent: Option<i64>,
    text: &str,
) -> Result<i64> {
    let current = leaf(tx, bot)?;
    if current != parent {
        if let Some(id) = parent {
            tx.query_row(
                "SELECT 1 FROM dm_edges WHERE bot=? AND message=?",
                params![bot, id],
                |_| Ok(()),
            )?;
        }
        select_path(tx, bot, parent)?;
    }
    crate::replies::insert_text(tx, Thread::Bot(bot), text, None)?;
    tx.execute(
        "INSERT INTO assistant_messages(message) VALUES(?)",
        [tx.last_insert_rowid()],
    )?;
    let message = tx.last_insert_rowid();
    if current != parent {
        select_path(tx, bot, current)?;
    }
    let delegated: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM peer_jobs WHERE target=? AND status='running')",
        [bot],
        |r| r.get(0),
    )?;
    if !delegated {
        crate::direct_reads::incoming(tx, bot, message)?;
    }
    Ok(message)
}

pub(crate) fn edit_in(tx: &Transaction, bot: i64, source: i64, text: &str) -> Result<i64> {
    let (parent, quote): (Option<i64>, Option<i64>) = tx.query_row(
            "SELECT e.parent,m.reply_to FROM direct_messages m JOIN dm_edges e ON e.message=m.id
             JOIN visible_direct_threads b ON b.id=m.bot LEFT JOIN assistant_messages a ON a.message=m.id
             WHERE m.bot=? AND m.id=? AND a.message IS NULL",
            params![bot, source],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
    select_path(tx, bot, parent)?;
    crate::replies::insert_text(tx, Thread::Bot(bot), text.trim(), quote)?;
    let new = tx.last_insert_rowid();
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::Cursor;

    #[test]
    fn edited_turn_claims_once_and_rejects_a_stale_dialog() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("edit.sqlite");
        let mut db = Workspace::open(&path)?;
        let mut second = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        db.send(bot, "first")?;
        let original = db.active_direct_leaf(bot)?.unwrap();
        let run = db.start_edited_turn(bot, original, original, "changed")?;
        let edited = db.active_direct_leaf(bot)?.unwrap();
        let provenance: (i64, i64) = db.0.query_row(
            "SELECT (SELECT message FROM desktop_message_edits),
                    (SELECT count(*) FROM desktop_draft_messages WHERE message=?)",
            [edited],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(provenance, (edited, 0));
        assert!(
            second
                .start_edited_turn(bot, original, original, "changed")
                .is_err()
        );
        db.end_turn(run, Some(edited), crate::jobs::End::Completed, "answer")?;
        assert!(
            second
                .start_edited_turn(bot, original, original, "changed")
                .is_err()
        );
        let counts: (i64, i64) = db.0.query_row(
            "SELECT (SELECT count(*) FROM job_runs),(SELECT count(*) FROM messages)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(counts, (1, 3));
        Ok(())
    }

    #[test]
    fn migrated_paths_edit_switch_export_and_isolate_slow_replies() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("branches.sqlite");
        let old = Connection::open(&path)?;
        old.execute_batch(
            "CREATE TABLE bots(id INTEGER PRIMARY KEY,name TEXT NOT NULL);
            INSERT INTO bots VALUES(1,'Writer'),(2,'Reviewer');
            CREATE TABLE messages(id INTEGER PRIMARY KEY,bot INTEGER NOT NULL,body TEXT NOT NULL);
            INSERT INTO messages VALUES(1,1,'original'),(2,2,'other'),(3,1,'original answer');
            CREATE TABLE assistant_messages(message INTEGER PRIMARY KEY REFERENCES messages(id));
            INSERT INTO assistant_messages VALUES(3);",
        )?;
        drop(old);
        let mut db = Workspace::open(&path)?;
        let thread = Thread::Bot(1);
        db.send_text(thread, "follow up", Some(1))?;
        let followup = leaf(&db.0, 1)?.unwrap();
        let snapshot = db.stored_transcript(thread)?.unwrap();
        assert!(db.edit_bot_text(2, 1, "foreign").is_err());
        assert!(db.edit_bot_text(1, 3, "assistant").is_err());
        assert!(db.edit_bot_text(1, 1, "  ").is_err());
        let edit = db.edit_bot_text(1, 1, "edited")?;
        assert_eq!(db.recent(1)?, ["edited"]);
        let (prompt, anchor) = db.prompt_at_leaf(1)?;
        assert_eq!(prompt.len(), 1);
        assert_eq!(prompt[0]["content"], "edited");
        db.save_anchored_reply(1, anchor, "new answer")?;
        let mut export = vec![];
        snapshot.write_download(&mut export, true).unwrap();
        let old: serde_json::Value = serde_json::from_slice(&export).unwrap();
        assert_eq!(old["messages"].as_array().unwrap().len(), 3);
        assert_eq!(old["messages"][2]["replyToId"], "dm-1");
        assert_eq!(db.switch_version(1, 1)?, followup);
        db.save_anchored_reply(1, anchor, "late answer to edited")?;
        assert_eq!(db.recent(1)?, ["original", "original answer", "follow up"]);
        let versions = &db.history(thread, None)?.messages[0].versions;
        assert_eq!(
            (versions.count, versions.index, versions.next),
            (2, 1, Some(edit))
        );
        let wire = db.wire_page(thread, Cursor::Tail, 50)?.unwrap();
        assert_eq!(wire["activeLeafId"], thread.message_id(followup));
        assert_eq!(wire["messages"].as_array().unwrap().len(), 6);
        let hits = crate::search::search(path.clone(), "edited", || false)?;
        assert!(!hits.is_empty() && hits.iter().all(|h| !h.on_active_path));
        let found = db.wire_search_hits(None, hits)?.unwrap();
        assert!(
            found["hits"]
                .as_array()
                .unwrap()
                .iter()
                .all(|h| h["onActivePath"] == false)
        );
        drop(db);
        let mut db = Workspace::open(&path)?;
        assert_eq!(db.recent(1)?, ["original", "original answer", "follow up"]);
        db.switch_version(1, edit)?;
        assert!(
            crate::search::search(path.clone(), "late answer to edited", || false)?
                .first()
                .is_some_and(|h| h.on_active_path)
        );
        assert_eq!(db.recent(1)?, ["edited", "late answer to edited"]);
        let cloned = db.edit_bot_text(1, followup, "amend quote")?;
        let page = db.history(thread, None)?;
        let msg = page.messages.last().unwrap();
        assert_eq!(msg.id, cloned);
        assert_eq!(msg.parent, Some(3));
        assert_eq!(msg.quote.as_ref().unwrap().id, 1);
        assert_eq!(db.recent(2)?, ["other"]);
        Ok(())
    }
}
