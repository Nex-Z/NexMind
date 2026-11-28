use crate::{Workspace, history::Thread};
use rusqlite::{Connection, OptionalExtension, Result, Transaction, params};

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS task_origins(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,source INTEGER NOT NULL,anchor INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS imported_messages(local INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,thread INTEGER NOT NULL REFERENCES direct_threads(id),original INTEGER NOT NULL,UNIQUE(thread,original));")
}

pub(crate) fn wire_number(db: &Connection, t: Thread, physical: i64) -> Result<i64> {
    let table = match t {
        Thread::Bot(id) if id < 0 => "imported_messages",
        Thread::Channel(id) if id < 0 => "room_imports",
        _ => return Ok(physical),
    };
    Ok(db
        .prepare_cached(&format!("SELECT original FROM {table} WHERE local=?"))?
        .query_row([physical], |r| r.get(0))
        .optional()?
        .unwrap_or(physical))
}
pub(crate) fn local_number(db: &Connection, t: Thread, wire: i64) -> Result<i64> {
    let (messages, column, id) = t.storage();
    if id >= 0 {
        return Ok(wire);
    }
    let imports = match t {
        Thread::Bot(_) => "imported_messages",
        Thread::Channel(_) => "room_imports",
    };
    db.prepare_cached(&format!("SELECT local FROM {imports} WHERE thread=?1 AND original=?2 UNION ALL SELECT id FROM {messages} WHERE {column}=?1 AND id=?2 AND NOT EXISTS(SELECT 1 FROM {imports} WHERE local=?2)"))?
        .query_row(params![id,wire],|r|r.get(0))
}

pub enum Anchor {
    Latest,
    Message(i64),
    Branch(i64),
}

impl Workspace {
    /// Copies only the selected ancestry. The source selection and any
    /// alternate versions remain independently usable after the transaction.
    pub fn fork_task(&mut self, bot: i64, source: i64, anchor: Anchor) -> Result<i64> {
        if self.direct_owner(source)? != bot {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        let tx = self.branch_change(Thread::Bot(source))?;
        tx.query_row(
            "SELECT 1 FROM visible_direct_threads WHERE id=? AND bot=?",
            params![source, bot],
            |_| Ok(()),
        )?;
        let t = Thread::Bot(source);
        let leaf = match anchor {
            Anchor::Latest => {
                crate::branches::leaf(&tx, source)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?
            }
            Anchor::Message(wire) => {
                let id = local_number(&tx, t, wire)?;
                tx.query_row(
                    "SELECT id FROM dm_active WHERE bot=? AND id=?",
                    params![source, id],
                    |r| r.get(0),
                )?
            }
            Anchor::Branch(wire) => local_number(&tx, t, wire)?,
        };
        let body: String = tx.query_row(
            "SELECT body FROM direct_messages WHERE bot=? AND id=?",
            params![source, leaf],
            |r| r.get(0),
        )?;
        let title = crate::tasks::first_title(&body);
        let target = crate::tasks::insert_task(&tx, bot, &title)?;
        tx.execute(
            "INSERT INTO task_projects SELECT ?,project FROM task_projects WHERE thread=?",
            params![target, source],
        )?;
        tx.execute(
            "INSERT INTO task_origins(thread,source,anchor) VALUES(?,?,?)",
            params![target, source, wire_number(&tx, t, leaf)?],
        )?;
        tx.execute("INSERT INTO task_models(thread,endpoint,model) SELECT ?,endpoint,model FROM task_models WHERE thread=?",params![target,source])?;
        tx.execute_batch("CREATE TEMP TABLE IF NOT EXISTS fork_path(source INTEGER PRIMARY KEY,copied INTEGER NOT NULL UNIQUE); DELETE FROM fork_path;")?;
        tx.execute("WITH RECURSIVE path(id) AS (SELECT ? UNION ALL SELECT e.parent FROM dm_edges e JOIN path p ON p.id=e.message WHERE e.parent IS NOT NULL)
            INSERT INTO fork_path SELECT id,(SELECT coalesce(max(id),0) FROM messages)+row_number() OVER(ORDER BY id) FROM path",[leaf])?;
        tx.execute("INSERT INTO messages(id,bot,task,body,reply_to) SELECT p.copied,?1,?2,m.body,q.copied FROM fork_path p JOIN messages m ON m.id=p.source LEFT JOIN fork_path q ON q.source=m.reply_to ORDER BY p.source",params![bot,target])?;
        tx.execute("INSERT INTO imported_messages(local,thread,original) SELECT p.copied,?,coalesce(i.original,p.source) FROM fork_path p LEFT JOIN imported_messages i ON i.local=p.source",[target])?;
        tx.execute_batch("INSERT INTO dm_questions(message,request,suggestion,answer,state,copied,created,question_request)
            SELECT p.copied,q.request,q.suggestion,q.answer,q.state,1,q.created,q.question_request FROM fork_path p JOIN dm_questions q ON q.message=p.source;
            INSERT INTO message_reactions(dm,emoji,at) SELECT p.copied,r.emoji,r.at FROM fork_path p JOIN message_reactions r ON r.dm=p.source WHERE r.emoji IS NOT NULL;
            INSERT INTO routine_card_copies(dm,card,undone)
            SELECT p.copied,c.card,c.undone FROM fork_path p JOIN routine_actions c ON c.dm=p.source
            UNION ALL SELECT p.copied,c.card,c.undone FROM fork_path p JOIN routine_card_copies c ON c.dm=p.source;
            INSERT INTO assistant_messages SELECT p.copied FROM fork_path p JOIN assistant_messages a ON a.message=p.source;
            INSERT INTO bot_batch_sizes SELECT p.copied,s.size FROM fork_path p JOIN bot_batch_sizes s ON s.last_message=p.source;
            UPDATE message_order AS o SET at_ms=src.at_ms FROM fork_path p JOIN message_order src ON src.dm=p.source WHERE o.dm=p.copied;
            DROP TABLE temp.fork_path;")?;
        tx.commit()?;
        Ok(target)
    }
    pub fn public_message_number(&self, t: Thread, id: i64) -> Result<i64> {
        wire_number(&self.0, t, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{jobs::End, pages::Cursor, room::Turn};
    #[test]
    fn forks_preserve_wire_identifiers_and_leave_source_selection_untouched()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("fork.sqlite");
        let mut db = Workspace::open(&file)?;
        let bot = db.create_bot("Iris")?;
        let other = db.create_bot("Other")?;
        let src = db.create_task(bot, "Root", true)?;
        let t = Thread::Bot(src);
        db.send(src, "First")?;
        db.save_reply(src, "Second")?;
        db.send_text(t, "Third", Some(2))?;
        db.save_reply(src, "Fourth")?;
        db.set_scoped_model(src, "test", "alternate")?;
        let alternate = db.edit_bot_text(src, 1, "Alternate")?;
        let alt = db.fork_task(bot, src, Anchor::Latest)?;
        assert_eq!(db.recent(alt)?, ["Alternate"]);
        assert!(db.fork_task(bot, src, Anchor::Message(2)).is_err());
        assert!(db.fork_task(other, src, Anchor::Branch(2)).is_err());
        assert!(db.fork_task(bot, src, Anchor::Branch(999_999)).is_err());
        let copy = db.fork_task(bot, src, Anchor::Branch(3))?;
        let ct = Thread::Bot(copy);
        assert_eq!(db.recent(copy)?, ["First", "Second", "Third"]);
        assert_eq!(db.scoped_model(copy, "test")?.as_deref(), Some("alternate"));
        let fork = db.wire_page(ct, Cursor::Around(2), 6)?.unwrap();
        assert_eq!(fork["activeLeafId"], "dm-3");
        assert_eq!(fork["messages"][2]["id"], "dm-3");
        assert_eq!(fork["messages"][2]["replyToId"], "dm-2");
        assert_eq!(fork["messages"][2]["parentId"], "dm-2");
        assert_eq!(db.task_settings(bot)?["threadId"], t.wire_id());
        let settings = db.task_settings(bot)?;
        let task = settings["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["threadId"] == ct.wire_id())
            .unwrap();
        assert_eq!(task["origin"]["threadId"], t.wire_id());
        assert_eq!(task["origin"]["messageId"], "dm-3");
        let physical = db.history(ct, None)?.messages[1].id;
        assert_ne!(physical, 2);
        assert!(db.wire_page(ct, Cursor::Around(physical), 6).is_err());
        let nested = db.fork_task(bot, copy, Anchor::Message(2))?;
        let nested_t = Thread::Bot(nested);
        let mut output = Vec::new();
        db.stored_transcript(nested_t)?
            .unwrap()
            .write_download(&mut output, true)?;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&output)?["messages"][1]["id"],
            "dm-2"
        );
        let busy = db.start_turn(ct, Turn::single(bot))?;
        let count = db.direct_tasks()?.len();
        assert!(db.fork_task(bot, copy, Anchor::Latest).is_err());
        assert_eq!(db.direct_tasks()?.len(), count);
        db.end_turn(busy, None, End::Stopped, "")?;
        db.send(copy, "Independent")?;
        db.switch_version(src, 1)?;
        assert_eq!(db.recent(src)?, ["First", "Second", "Third", "Fourth"]);
        db.switch_version(src, alternate)?;
        drop(db);
        let db = Workspace::open(&file)?;
        assert_eq!(db.recent(src)?, ["Alternate"]);
        assert_eq!(db.recent(nested)?, ["First", "Second"]);
        let hits = crate::search::scoped_search(file, "Second", Some(ct), 10, || false)?;
        assert_eq!(
            db.wire_search_hits(Some(ct), hits)?.unwrap()["hits"][0]["messageId"],
            "dm-2"
        );
        Ok(())
    }
}
