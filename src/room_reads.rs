use crate::Workspace;
use rusqlite::{Connection, Result, TransactionBehavior, params};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(crate) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS room_reads(
        thread INTEGER PRIMARY KEY REFERENCES room_threads(id) ON DELETE CASCADE,
        unread INTEGER NOT NULL CHECK(unread IN (0,1)), cursor INTEGER);",
    )
}

// The cursor is a public message number. Forks can have different physical rows.
pub(crate) fn mark(db: &Connection, thread: i64, unread: bool) -> Result<()> {
    db.execute("INSERT INTO room_reads(thread,unread,cursor)
        VALUES(?1,?2,CASE WHEN NOT ?2 THEN (SELECT coalesce(i.original,m.id)
            FROM room_messages m LEFT JOIN room_imports i ON i.local=m.id
            WHERE m.channel=?1 ORDER BY m.id DESC LIMIT 1) END)
        ON CONFLICT(thread) DO UPDATE SET unread=excluded.unread,cursor=coalesce(excluded.cursor,room_reads.cursor)
        WHERE room_reads.unread<>excluded.unread OR (excluded.cursor IS NOT NULL AND excluded.cursor IS NOT room_reads.cursor)",
        params![thread,unread])?;
    Ok(())
}

pub enum ReadSelection {
    Active,
    One(i64),
    Many(BTreeSet<i64>),
}

impl Workspace {
    pub fn mark_room_reads(
        &mut self,
        room: i64,
        selection: ReadSelection,
        unread: bool,
    ) -> Result<Value> {
        let tx = rusqlite::Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        tx.query_row("SELECT id FROM channels WHERE id=?", [room], |_| Ok(()))?;
        let members = {
            let mut stmt = tx.prepare_cached("SELECT id FROM room_threads WHERE room=?")?;
            stmt.query_map([room], |r| r.get(0))?
                .collect::<Result<BTreeSet<i64>>>()?
        };
        let bulk = matches!(selection, ReadSelection::Many(_));
        let threads = match selection {
            ReadSelection::Active => vec![tx.query_row(
                "SELECT coalesce((SELECT thread FROM room_thread_selection WHERE room=?1),?1)",
                [room],
                |r| r.get(0),
            )?],
            ReadSelection::One(id) if members.contains(&id) => vec![id],
            ReadSelection::One(_) => return Err(rusqlite::Error::QueryReturnedNoRows),
            ReadSelection::Many(ids) => ids.intersection(&members).copied().collect(),
        };
        for id in &threads {
            mark(&tx, *id, unread)?;
        }
        let mut response = json!({"group":self.room_settings(room)?});
        if bulk {
            response["read"] = json!(threads.len());
        }
        tx.commit()?;
        Ok(response)
    }

    pub fn read_displayed_room_tail(&self, id: i64, last: i64) -> Result<Option<i64>> {
        use rusqlite::OptionalExtension;
        self.0.query_row("UPDATE room_reads SET unread=0,cursor=coalesce((SELECT original FROM room_imports WHERE local=?2),?2)
            WHERE thread=?1 AND unread AND ?2=(SELECT id FROM room_messages WHERE channel=?1 ORDER BY id DESC LIMIT 1)
            RETURNING cursor", params![id,last],|r|r.get(0)).optional()
    }
    pub fn read_room_thread(&self, id: i64) -> Result<()> {
        mark(&self.0, id, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{channel::Channel, forks::Anchor, history::Thread, jobs::End, room::Turn};

    #[test]
    fn independent_receipts_stay_with_the_displayed_page_and_survive_restart() -> Result<()> {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("reads.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let room = db.create_channel(&Channel {
            name: "Team".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![bot],
        })?;
        db.send_channel(room, "one")?;
        let fork = db.fork_room_thread(room, room, Anchor::Latest)?;
        assert_eq!(
            db.room_threads()?
                .into_iter()
                .find(|t| t.id == fork)
                .unwrap()
                .cursor,
            Some(1)
        );
        let run = db
            .start_turn(Thread::Channel(fork), Turn::single(bot))
            .unwrap();
        db.end_turn(run, None, End::Completed, "new reply")?;
        assert_eq!(db.read_displayed_room_tail(fork, 2)?, None);
        assert_eq!(db.room_settings(room)?["unread"], true);
        db.mark_room_reads(room, ReadSelection::Active, true)?;
        let v = db.mark_room_reads(room, ReadSelection::Many([fork, 299].into()), false)?;
        assert_eq!(v["read"], 1);
        assert_eq!(v["group"]["unread"], true);
        assert!(v["group"].get("lastReadMessageId").is_none());
        db.read_room_thread(room)?;
        drop(db);
        let db = Workspace::open(&path)?;
        let group = db.room_settings(room)?;
        assert_eq!(group["unread"], false);
        assert_eq!(group["lastReadMessageId"], "room-1");
        let copy = group["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["threadId"] == "roomtask-1")
            .unwrap();
        assert_eq!(copy["lastReadMessageId"], "room-3");
        Ok(())
    }
}
