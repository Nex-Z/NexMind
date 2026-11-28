use crate::{
    Workspace,
    forks::{Anchor, local_number, wire_number},
    history::Thread,
};
use rusqlite::{Result, Transaction, params};

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS room_origins(thread INTEGER PRIMARY KEY REFERENCES room_threads(id) ON DELETE CASCADE,source INTEGER NOT NULL,anchor INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS room_imports(local INTEGER PRIMARY KEY REFERENCES channel_messages(id) ON DELETE CASCADE,thread INTEGER NOT NULL REFERENCES room_threads(id),original INTEGER NOT NULL,UNIQUE(thread,original));")
}
impl Workspace {
    pub fn fork_room_thread(&mut self, room: i64, source: i64, anchor: Anchor) -> Result<i64> {
        let thread = Thread::Channel(source);
        let tx = self.branch_change(thread)?;
        tx.query_row(
            "SELECT id FROM room_threads WHERE room=? AND id=?",
            params![room, source],
            |_| Ok(()),
        )?;
        let last = match anchor {
            Anchor::Message(n) => local_number(&tx, thread, n)?,
            Anchor::Latest => tx.query_row(
                "SELECT id FROM room_messages WHERE channel=? ORDER BY id DESC LIMIT 1",
                [source],
                |r| r.get(0),
            )?,
            Anchor::Branch(_) => return Err(rusqlite::Error::InvalidQuery),
        };
        let body: String = tx.query_row(
            "SELECT body FROM room_messages WHERE channel=? AND id=?",
            params![source, last],
            |r| r.get(0),
        )?;
        let target =
            crate::room_threads::insert_room_thread(&tx, room, &crate::tasks::first_title(&body))?;
        tx.execute(
            "INSERT INTO room_origins(thread,source,anchor) VALUES(?,?,?)",
            params![target, source, wire_number(&tx, thread, last)?],
        )?;
        tx.execute_batch("CREATE TEMP TABLE room_copy(source INTEGER PRIMARY KEY,copied INTEGER NOT NULL UNIQUE)")?;
        tx.execute("INSERT INTO room_copy SELECT id,(SELECT coalesce(max(id),0) FROM channel_messages)+row_number() OVER(ORDER BY id) FROM room_messages WHERE channel=? AND id<=?",params![source,last])?;
        tx.execute("INSERT INTO channel_messages(id,channel,task,body,reply_to) SELECT p.copied,?1,?2,m.body,q.copied FROM room_copy p JOIN channel_messages m ON m.id=p.source LEFT JOIN room_copy q ON q.source=m.reply_to ORDER BY p.source",params![room,target])?;
        tx.execute("INSERT INTO room_imports SELECT p.copied,?1,coalesce(i.original,p.source) FROM room_copy p LEFT JOIN room_imports i ON i.local=p.source",[target])?;
        tx.execute_batch("INSERT INTO room_questions(message,request,suggestion,answer,state,copied,created,question_request)
            SELECT p.copied,q.request,q.suggestion,q.answer,q.state,1,q.created,q.question_request FROM room_copy p JOIN room_questions q ON q.message=p.source;
            INSERT INTO message_reactions(room,emoji,at) SELECT p.copied,r.emoji,r.at FROM room_copy p JOIN message_reactions r ON r.room=p.source WHERE r.emoji IS NOT NULL;
            INSERT INTO routine_card_copies(room,card,undone)
            SELECT p.copied,c.card,c.undone FROM room_copy p JOIN routine_actions c ON c.room=p.source
            UNION ALL SELECT p.copied,c.card,c.undone FROM room_copy p JOIN routine_card_copies c ON c.room=p.source;
            INSERT INTO room_api_messages SELECT p.copied FROM room_copy p JOIN room_api_messages a ON a.message=p.source;
            INSERT INTO channel_speakers(message,bot,name) SELECT p.copied,s.bot,s.name FROM room_copy p JOIN channel_speakers s ON s.message=p.source;
            INSERT INTO channel_routes(message,probability) SELECT p.copied,r.probability FROM room_copy p JOIN channel_routes r ON r.message=p.source;
            UPDATE message_order AS o SET at_ms=s.at_ms FROM room_copy p JOIN message_order s ON s.room=p.source WHERE o.room=p.copied;
            DROP TABLE temp.room_copy;")?;
        tx.commit()?;
        Ok(target)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{channel::Channel, jobs::End, pages::Cursor, room::Turn};
    #[test]
    fn room_fork_preserves_participants_public_ids_and_snapshots()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copy.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Review")?;
        let room = db.create_channel(&Channel {
            name: "R".into(),
            instructions: "Respond".into(),
            folder: "".into(),
            members: vec![bot],
        })?;
        let src = db.create_room_thread(room, "first", true)?;
        let thread = Thread::Channel(src);
        db.send_channel(src, "line one")?;
        db.save_turn(
            src,
            Workspace::round_for(&[bot], 1, Some(0.8))[0],
            "answer two",
        )?;
        db.send_text(thread, "reference to answer", Some(2))?;
        db.send_channel(src, "tail excluded")?;
        let run = db.start_turn(thread, Turn::single(bot))?;
        assert!(db.fork_room_thread(room, src, Anchor::Latest).is_err());
        db.end_turn(run, None, End::Stopped, "")?;
        let copy = db.fork_room_thread(room, src, Anchor::Message(3))?;
        let nested = db.fork_room_thread(room, copy, Anchor::Latest)?;
        for id in [copy, nested] {
            let ct = Thread::Channel(id);
            let page = db.wire_page(ct, Cursor::Around(2), 3)?.unwrap();
            assert_eq!(page["messages"][1]["from"]["botId"], bot.to_string());
            assert_eq!(page["messages"][1]["routedBy"]["probability"], 0.8);
            assert_eq!(page["messages"][2]["replyToId"], "room-2");
            assert_eq!(page["activeLeafId"], "room-3");
            assert_eq!(db.recent_channel(id)?.len(), 3);
            assert_eq!(
                db.switch_room_response(room, id, Some(1))?["group"]["activeLeafId"],
                "room-3"
            );
            let mut bytes = vec![];
            db.stored_transcript(ct)?
                .unwrap()
                .write_download(&mut bytes, true)?;
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&bytes)?["messages"],
                page["messages"]
            );
        }
        assert_eq!(db.recent_channel(src)?.len(), 4);
        let tasks = db.room_settings(room)?;
        let origin = &tasks["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["threadId"] == Thread::Channel(nested).wire_id())
            .unwrap()["origin"];
        assert_eq!(origin["threadId"], Thread::Channel(copy).wire_id());
        assert_eq!(origin["messageId"], "room-3");
        Ok(())
    }
}
