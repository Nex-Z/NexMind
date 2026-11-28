use crate::Workspace;
use rusqlite::{Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params};

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='direct_reads')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    tx.execute_batch("CREATE TABLE direct_reads(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,
        unread INTEGER NOT NULL DEFAULT 0, cursor INTEGER REFERENCES messages(id) ON DELETE SET NULL, held INTEGER);
        INSERT INTO direct_reads(thread,unread,held)
        SELECT coalesce(s.thread,b.bot),1,coalesce((SELECT max(id) FROM dm_active WHERE bot=coalesce(s.thread,b.bot)),0)
        FROM bot_sidebar b LEFT JOIN task_selection s ON s.bot=b.bot WHERE b.unread;
        UPDATE bot_sidebar SET unread=0 WHERE unread;")
}

#[derive(Clone, Copy, PartialEq)]
pub enum ReadAction {
    Unread,
    Read,
    Seen,
}

/// Call after restoring the selected branch. Late replies on a sibling branch stay private to that branch.
pub(crate) fn incoming(conn: &Connection, thread: i64, msg: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO direct_reads(thread,unread) SELECT bot,1 FROM dm_active WHERE bot=? AND id=?
        ON CONFLICT(thread) DO UPDATE SET unread=1,held=NULL",
        params![thread, msg],
    )?;
    Ok(())
}

impl Workspace {
    pub fn direct_read(
        &self,
        bot: i64,
        thread: Option<i64>,
        action: ReadAction,
        displayed: Option<i64>,
    ) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let id = match thread {
            Some(id) => tx.query_row("SELECT id FROM visible_direct_threads WHERE bot=? AND id=?",params![bot,id],|r|r.get(0))?,
            None => tx.query_row("SELECT CASE WHEN ?2 AND f.archived IS NOT NULL THEN m.id ELSE coalesce(s.thread,m.bot) END
                FROM resolved_main_threads m LEFT JOIN task_selection s ON s.bot=m.bot LEFT JOIN task_flags f ON f.thread=coalesce(s.thread,m.bot) WHERE m.bot=?1",params![bot,action==ReadAction::Unread],|r|r.get(0))?,
        };
        let tail = crate::branches::leaf(&tx, id)?;
        if displayed.is_some() && displayed != tail {
            return Ok(());
        }
        let state: Option<(bool, Option<i64>, Option<i64>)> = tx
            .query_row(
                "SELECT unread,cursor,held FROM direct_reads WHERE thread=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let (unread, cursor, held) = state.unwrap_or_default();
        if action == ReadAction::Unread {
            let anchor = tail.unwrap_or(0);
            if !unread || held != Some(anchor) {
                tx.execute("INSERT INTO direct_reads(thread,unread,held) VALUES(?,1,?) ON CONFLICT(thread) DO UPDATE SET unread=1,held=excluded.held",params![id,anchor])?;
            }
        } else {
            if action == ReadAction::Seen
                && let Some(anchor) = held
            {
                let still_held:bool = tx.query_row("SELECT (?2=0 OR EXISTS(SELECT 1 FROM dm_active WHERE bot=?1 AND id=?2))
                    AND NOT EXISTS(SELECT 1 FROM dm_active p JOIN assistant_messages a ON a.message=p.id WHERE p.bot=?1 AND p.id>?2)",
                    params![id,anchor],|r|r.get(0))?;
                if still_held {
                    return Ok(());
                }
            }
            if unread || held.is_some() || cursor != tail {
                tx.execute("INSERT INTO direct_reads(thread,cursor) VALUES(?,?) ON CONFLICT(thread) DO UPDATE SET unread=0,held=NULL,cursor=excluded.cursor",params![id,tail])?;
            }
        }
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ReadAction::*;
    #[test]
    fn held_mark_follows_visible_replies_and_read_lines_survive_restart() -> Result<()> {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("reads.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let other = db.create_bot("Editor")?;
        let side = db.create_task(bot, "Side", false)?;
        db.mark_unread(bot, true)?;
        db.send(bot, "one")?;
        db.direct_read(bot, None, Seen, None)?;
        assert_eq!(db.task_settings(bot)?["tasks"][1]["heldUnread"], "");
        db.save_reply(bot, "two")?;
        db.direct_read(bot, None, Seen, Some(1))?;
        assert!(db.sidebar_flags()?[&bot].unread);
        db.save_reply(side, "side")?;
        db.direct_read(bot, None, Seen, Some(2))?;
        assert!(db.sidebar_flags()?[&bot].unread);
        assert!(db.direct_read(other, Some(side), Read, None).is_err());
        db.direct_read(bot, Some(side), Read, None)?;
        db.mark_unread(bot, true)?;
        db.send(bot, "another user line")?;
        db.direct_read(bot, None, Seen, None)?;
        let s = db.task_settings(bot)?;
        assert_eq!(s["tasks"][1]["heldUnread"], "dm-2");
        db.edit_bot_text(bot, 1, "revised")?;
        db.direct_read(bot, None, Seen, None)?;
        assert!(!db.sidebar_flags()?.get(&bot).is_some_and(|b| b.unread));
        db.save_anchored_reply(bot, Some(2), "late sibling")?;
        assert!(!db.direct_tasks()?.iter().any(|t| t.unread));
        db.mark_unread(bot, true)?;
        drop(db);
        let db = Workspace::open(&path)?;
        db.direct_read(bot, None, Seen, None)?;
        assert_eq!(db.task_settings(bot)?["tasks"][1]["heldUnread"], "dm-5");
        db.direct_read(bot, None, Read, None)?;
        assert_eq!(
            db.task_settings(bot)?["tasks"][1]["lastReadMessageId"],
            "dm-5"
        );
        Ok(())
    }
}
