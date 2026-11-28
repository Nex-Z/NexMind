use crate::{Workspace, history::Thread};
use rusqlite::{OptionalExtension, Result, params};

#[derive(Debug, PartialEq)]
pub struct PinnedMessage {
    pub id: i64,
    pub author: Option<String>,
    pub preview: String,
}

impl Thread {
    fn pins_table(self) -> &'static str {
        match self {
            Thread::Bot(_) => "bot_pins",
            Thread::Channel(_) => "channel_pins",
        }
    }
}

impl Workspace {
    pub fn pin_message(&self, thread: Thread, id: i64) -> Result<()> {
        let (messages, column, owner) = thread.storage();
        let pins = thread.pins_table();
        let changed = self.0.execute(
            &format!(
                "INSERT INTO {pins}(owner,message)
            SELECT {column},id FROM {messages} WHERE id=? AND {column}=?
            ON CONFLICT(owner) DO UPDATE SET message=excluded.message"
            ),
            params![id, owner],
        )?;
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    pub fn unpin_message(&self, thread: Thread, id: i64) -> Result<()> {
        let (_, _, owner) = thread.storage();
        let pins = thread.pins_table();
        self.0.execute(
            &format!("DELETE FROM {pins} WHERE owner=? AND message=?"),
            params![owner, id],
        )?;
        Ok(())
    }

    pub fn pinned_message(&self, thread: Thread) -> Result<Option<PinnedMessage>> {
        let (messages, column, owner) = thread.storage();
        let pins = thread.pins_table();
        let (author, join) = match thread {
            Thread::Bot(_) => (
                "CASE WHEN a.message IS NOT NULL THEN b.name END",
                "JOIN bots b ON b.id=m.owner LEFT JOIN assistant_messages a ON a.message=m.id",
            ),
            Thread::Channel(_) => ("a.name", "LEFT JOIN channel_speakers a ON a.message=m.id"),
        };
        self.0.query_row(&format!("SELECT m.id,{author},m.body FROM {pins} p JOIN {messages} m ON m.id=p.message AND m.{column}=p.owner {join} WHERE p.owner=?"),[owner],|r|Ok(PinnedMessage {
            id:r.get(0)?,author:r.get(1)?,preview:crate::replies::excerpt(r.get_ref(2)?.as_str()?,160),
        })).optional()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::Channel;
    #[test]
    fn replaces_one_pin_per_thread_and_keeps_author_across_restart() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pins.sqlite");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("A")?;
        let b = db.create_bot("B")?;
        let room = db.create_channel(&Channel {
            name: "Room".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![a, b],
        })?;
        let dm = Thread::Bot(a);
        let group = Thread::Channel(room);
        db.send(a, "old")?;
        db.save_reply(a, "Stored\nreply")?;
        db.send(b, "private")?;
        db.save_room_reply(room, b, "room reply")?;
        db.pin_message(dm, 1)?;
        db.pin_message(group, 1)?;
        db.pin_message(dm, 2)?;
        db.unpin_message(dm, 1)?;
        assert!(db.pin_message(dm, 3).is_err());
        drop(db);
        let db = Workspace::open(&path)?;
        let pin = db.pinned_message(dm)?.unwrap();
        assert_eq!(
            pin,
            PinnedMessage {
                id: 2,
                author: Some("A".into()),
                preview: "Stored reply".into()
            }
        );
        assert_eq!(
            db.pinned_message(group)?.unwrap().author.as_deref(),
            Some("B")
        );
        assert!(db.pinned_message(Thread::Bot(b))?.is_none());
        db.unpin_message(group, 1)?;
        assert!(db.pinned_message(group)?.is_none());
        Ok(())
    }
}
