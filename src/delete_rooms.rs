use crate::{Workspace, delete_tasks::DeletedTasks, history::Thread};
use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};
use std::collections::HashSet;

impl Workspace {
    /// Refuse the entire request if its eligible subset would empty the room.
    pub fn delete_room_threads(
        &self,
        room: i64,
        ids: &[i64],
        closed_only: bool,
    ) -> Result<DeletedTasks> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        tx.query_row("SELECT id FROM channels WHERE id=?", [room], |_| Ok(()))?;
        let mut seen = HashSet::new();
        let mut deleted = vec![];
        let mut refused = vec![];
        for &id in ids.iter().filter(|n| seen.insert(**n)) {
            let flags = tx
                .query_row(
                    "SELECT closed IS NOT NULL,pinned FROM room_threads WHERE room=? AND id=?",
                    params![room, id],
                    |r| Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?)),
                )
                .optional()?;
            let reason = match flags {
                None => Some("not-found"),
                Some(_)
                    if self
                        .turn_running(Thread::Channel(id))
                        .map_err(|_| rusqlite::Error::InvalidQuery)? =>
                {
                    Some("busy")
                }
                Some((closed, pinned)) if closed_only && (!closed || pinned) => Some("not-closed"),
                _ => None,
            };
            if let Some(reason) = reason {
                refused.push((id, reason));
            } else {
                deleted.push(id);
            }
        }
        let count: usize = tx.query_row(
            "SELECT count(*) FROM room_threads WHERE room=?",
            [room],
            |r| r.get(0),
        )?;
        if count <= deleted.len() {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let previous = tx
            .query_row(
                "SELECT thread FROM room_thread_selection WHERE room=?",
                [room],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(room);
        for &id in &deleted {
            tx.execute("DELETE FROM room_thread_selection WHERE thread=?", [id])?;
            tx.execute(
                "DELETE FROM job_runs WHERE thread=?",
                [Thread::Channel(id).wire_id()],
            )?;
            tx.execute("DELETE FROM channel_speakers WHERE message IN (SELECT id FROM room_messages WHERE channel=?)",[id])?;
            tx.execute(
                "DELETE FROM channel_messages WHERE coalesce(task,channel)=?",
                [id],
            )?;
            tx.execute("DELETE FROM room_threads WHERE id=?", [id])?;
        }
        let selected = if deleted.contains(&previous) {
            let id = tx.query_row(
                "SELECT id FROM room_threads WHERE room=? ORDER BY created DESC,id LIMIT 1",
                [room],
                |r| r.get(0),
            )?;
            self.select_room_thread(room, id)?;
            id
        } else {
            previous
        };
        tx.commit()?;
        Ok(DeletedTasks {
            deleted,
            refused,
            selected,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        channel::Channel, forks::Anchor, jobs::End, room::Turn, room_threads::RoomThreadPatch,
    };
    #[test]
    fn closed_deletion_preserves_one_thread_and_snapshots()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("room.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Reply")?;
        let room = db.create_channel(&Channel {
            name: "Work".into(),
            instructions: "Brief".into(),
            folder: "".into(),
            members: vec![bot],
        })?;
        let main = Thread::Channel(room);
        db.send_channel(room, "root")?;
        db.save_room_reply(room, bot, "two")?;
        db.send_text(main, "three", Some(2))?;
        db.pin_message(main, 2)?;
        db.set_draft(main, "draft")?;
        db.enqueue_text(main, "queued", Some(1), &[bot])?;
        let copy = db.fork_room_thread(room, room, Anchor::Latest)?;
        db.patch_room_thread(
            room,
            room,
            RoomThreadPatch {
                pinned: Some(true),
                closed: Some(true),
                ..Default::default()
            },
        )?;
        let snapshot = db.stored_transcript(main)?.unwrap();
        assert_eq!(
            db.delete_room_threads(room, &[room, copy], true)?.refused,
            [(room, "not-closed"), (copy, "not-closed")]
        );
        db.patch_room_thread(
            room,
            room,
            RoomThreadPatch {
                pinned: Some(false),
                ..Default::default()
            },
        )?;
        let run = db.start_turn(main, Turn::single(bot))?;
        assert_eq!(
            db.delete_room_threads(room, &[room], true)?.refused,
            [(room, "busy")]
        );
        db.end_turn(run, None, End::Completed, "finished")?;
        assert!(db.delete_room_threads(room, &[room, copy], false).is_err());
        assert_eq!(db.recent_channel(room)?.len(), 4);
        // A posted reply reopens a completed discussion.
        db.patch_room_thread(
            room,
            room,
            RoomThreadPatch {
                closed: Some(true),
                ..Default::default()
            },
        )?;
        let out = db.delete_room_threads(room, &[room, room, copy, 999], true)?;
        assert_eq!(out.deleted, [room]);
        assert_eq!(out.refused, [(copy, "not-closed"), (999, "not-found")]);
        assert_eq!(out.selected, copy);
        assert!(db.start_turn(main, Turn::single(bot)).is_err());
        assert_eq!(
            db.room_settings(room)?["threadId"],
            Thread::Channel(copy).wire_id()
        );
        assert_eq!(db.channel(copy)?.members, [bot]);
        assert!(db.waiting_lines()?.is_empty());
        assert_eq!(db.recent_channel(copy)?.len(), 3);
        assert!(db.delete_room_threads(room, &[copy], false).is_err());
        let mut bytes = vec![];
        snapshot.write_download(&mut bytes, true)?;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes)?["messages"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        let later = db.create_room_thread(room, "later", false)?;
        assert!(later < copy);
        drop(db);
        let db = Workspace::open(&path)?;
        assert!(
            db.0.prepare("PRAGMA foreign_key_check")?
                .query([])?
                .next()?
                .is_none()
        );
        Ok(())
    }
}
