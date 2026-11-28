use crate::{Workspace, history::Thread};
use rusqlite::{Error, OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='room_threads')",
        [],
        |r| r.get(0),
    )?;
    if !exists {
        tx.execute_batch(include_str!("room_threads.sql"))?;
    }
    tx.execute_batch("CREATE TRIGGER IF NOT EXISTS reopen_conversation_on_room_message AFTER INSERT ON channel_messages BEGIN
        UPDATE room_threads SET closed=NULL WHERE id=coalesce(NEW.task,NEW.channel) AND closed IS NOT NULL; END;")
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoomThread {
    pub id: i64,
    pub room: i64,
    pub title: String,
    pub selected: bool,
    pub pinned: bool,
    pub archived: Option<f64>,
    pub closed: Option<i64>,
    pub unread: bool,
    pub needs_answer: bool,
    pub tail: Option<i64>,
    pub limit: Option<u16>,
    pub cursor: Option<i64>,
    origin: Option<(i64, i64)>,
    created: i64,
    updated: i64,
}
impl RoomThread {
    pub fn wire(&self) -> Value {
        let mut v = json!({"threadId":Thread::Channel(self.id).wire_id(),"title":self.title,"createdAt":self.created,"updatedAt":self.updated});
        if let Some((source, anchor)) = self.origin {
            v["origin"] = json!({"threadId":Thread::Channel(source).wire_id(),"messageId":Thread::Channel(source).message_id(anchor)});
        }
        if let Some(cursor) = self.cursor {
            v["lastReadMessageId"] = json!(Thread::Channel(self.id).message_id(cursor));
        }
        v["unread"] = json!(self.unread);
        if let Some(minutes) = self.limit {
            v["turnTimeoutMinutes"] = json!(minutes);
        }
        if self.pinned {
            v["pinned"] = json!(true);
        }
        if let Some(at) = self.archived {
            v["archivedAt"] = json!(at);
        }
        if let Some(at) = self.closed {
            v["closedAt"] = json!(at);
            v["closedBy"] = json!({"kind":"person","id":"owner","name":"User"});
        }
        v
    }
}

#[derive(Default)]
pub struct RoomThreadPatch {
    pub limit: Option<Option<u16>>,
    pub title: Option<String>,
    pub pinned: Option<bool>,
    pub archived: Option<Option<f64>>,
    pub closed: Option<bool>,
}

impl Workspace {
    pub fn room_owner(&self, thread: i64) -> Result<i64> {
        self.0
            .query_row("SELECT room FROM room_threads WHERE id=?", [thread], |r| {
                r.get(0)
            })
    }
    pub fn room_threads(&self) -> Result<Vec<RoomThread>> {
        self.room_thread_list(None)
    }
    fn room_thread_list(&self, room: Option<i64>) -> Result<Vec<RoomThread>> {
        let mut rows=self.0.prepare_cached("WITH asking AS MATERIALIZED (SELECT DISTINCT m.channel FROM room_questions q CROSS JOIN room_messages m ON m.id=q.message WHERE q.state='open' AND q.copied=0)
            SELECT t.id,t.room,n.name,t.id=coalesce(s.thread,t.room),
            t.pinned,t.archived,t.closed,t.created,t.updated,f.source,f.anchor,coalesce(r.unread,0),coalesce(r.cursor,f.anchor),
            (SELECT id FROM room_messages m WHERE m.channel=t.id ORDER BY id DESC LIMIT 1),l.minutes,
            asking.channel IS NOT NULL
            FROM room_threads t JOIN named_room_threads n ON n.id=t.id
            LEFT JOIN asking ON asking.channel=t.id LEFT JOIN room_task_limits l ON l.thread=t.id LEFT JOIN room_reads r ON r.thread=t.id
            LEFT JOIN room_origins f ON f.thread=t.id LEFT JOIN room_thread_selection s ON s.room=t.room
            WHERE (?1 IS NULL OR t.room=?1) ORDER BY t.room,t.pinned DESC,t.updated DESC,t.id")?;
        rows.query_map([room], |r| {
            Ok(RoomThread {
                id: r.get(0)?,
                room: r.get(1)?,
                title: r.get(2)?,
                selected: r.get(3)?,
                pinned: r.get(4)?,
                archived: r.get(5)?,
                closed: r.get(6)?,
                created: r.get(7)?,
                updated: r.get(8)?,
                origin: r.get::<_, Option<i64>>(9)?.zip(r.get(10)?),
                unread: r.get(11)?,
                cursor: r.get(12)?,
                tail: r.get(13)?,
                limit: r.get(14)?,
                needs_answer: r.get(15)?,
            })
        })?
        .collect()
    }
    pub fn create_room_thread(&mut self, room: i64, title: &str, activate: bool) -> Result<i64> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = insert_room_thread(&tx, room, title)?;
        if activate {
            select(&tx, room, id)?;
        }
        tx.commit()?;
        Ok(id)
    }
    pub fn select_room_thread(&self, room: i64, id: i64) -> Result<()> {
        select(&self.0, room, id)
    }
    pub fn patch_room_thread(&mut self, room: i64, id: i64, patch: RoomThreadPatch) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let title: String = tx.query_row(
            "SELECT name FROM named_room_threads WHERE room=? AND id=?",
            params![room, id],
            |r| r.get(0),
        )?;
        if let Some(request) = patch.title.filter(|v| *v != title) {
            if self
                .turn_running(Thread::Channel(id))
                .map_err(|_| Error::InvalidQuery)?
            {
                return Err(Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                    None,
                ));
            }
            tx.execute(
                "UPDATE room_threads SET title=? WHERE id=?",
                params![room_title(&request), id],
            )?;
        }
        if let Some(minutes) = patch.limit {
            crate::turn_limits::set_override(&tx, id, minutes)?;
        }
        if let Some(value) = patch.closed {
            tx.execute("UPDATE room_threads SET closed=CASE WHEN ? THEN coalesce(closed,CAST(unixepoch('subsec')*1000 AS INTEGER)) END WHERE id=?",params![value,id])?;
        }
        if let Some(value) = patch.pinned {
            tx.execute(
                "UPDATE room_threads SET pinned=? WHERE id=?",
                params![value, id],
            )?;
        }
        if let Some(value) = patch.archived {
            if value.is_some_and(|n| !n.is_finite() || n < 0.) {
                return Err(Error::InvalidQuery);
            }
            tx.execute(
                "UPDATE room_threads SET archived=? WHERE id=?",
                params![value, id],
            )?;
        }
        tx.commit()
    }
    pub fn room_settings(&self, room: i64) -> Result<Value> {
        let c = self.channel_record(room)?;
        let threads = self.room_thread_list(Some(room))?;
        let active = threads
            .iter()
            .find(|t| t.selected)
            .ok_or(Error::QueryReturnedNoRows)?;
        let mut group = json!({"id":room.to_string(),"name":c.name,"threadId":Thread::Channel(active.id).wire_id(),
            "memberIds":c.members.iter().map(i64::to_string).collect::<Vec<_>>(),"bulletin":c.instructions,"cwd":c.folder,
            "unread":threads.iter().any(|t|t.unread),"tasks":threads.iter().map(RoomThread::wire).collect::<Vec<_>>() });
        let section: Option<String> = self.0.query_row("SELECT d.section FROM departments d JOIN department_rooms m ON m.team=d.id WHERE m.channel=?", [room],|r|r.get(0)).optional()?;
        if let Some(section) = section {
            group["section"] = json!(section);
        }
        let holds = self.group_hold_info(room)?;
        if !holds.is_empty() {
            group["holds"] = Value::Object(holds);
        }
        if let Some(cursor) = active.cursor {
            group["lastReadMessageId"] = json!(Thread::Channel(active.id).message_id(cursor));
        }
        Ok(group)
    }
    pub fn switch_room_response(&self, room: i64, id: i64, size: Option<usize>) -> Result<Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        select(&tx, room, id)?;
        crate::room_reads::mark(&tx, id, false)?;
        let mut group = self.room_settings(room)?;
        self.room_activity(&mut group, &self.live_runs()?)?;
        if size != Some(0) {
            let thread = Thread::Channel(id);
            let count = match size {
                Some(n) => n.min(200),
                None => tx.query_row(
                    "SELECT count(*) FROM room_messages WHERE channel=?",
                    [id],
                    |r| r.get(0),
                )?,
            };
            let page = self.read_page(thread, None, count, false)?;
            group["activeLeafId"] = json!(
                page.messages
                    .last()
                    .map(|m| self.public_message_number(thread, m.id))
                    .transpose()?
                    .map(|n| thread.message_id(n))
            );
            group["hasMore"] = json!(page.earlier.is_some());
            group["messages"] = json!(
                page.messages
                    .into_iter()
                    .map(|m| crate::pages::message(&tx, thread, m))
                    .collect::<Result<Vec<_>>>()?
            );
        }
        tx.commit()?;
        Ok(json!({"group":group}))
    }
}
pub(crate) fn insert_room_thread(tx: &Transaction, room: i64, title: &str) -> Result<i64> {
    tx.query_row("SELECT id FROM channels WHERE id=?", [room], |_| Ok(()))?;
    let id: i64 = tx.query_row(
        "UPDATE room_thread_sequence SET last=last+1 RETURNING -last",
        [],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO room_threads(id,room,title) VALUES(?,?,?)",
        params![id, room, room_title(title)],
    )?;
    Ok(id)
}
fn room_title(value: &str) -> String {
    if value.trim().is_empty() {
        "New task".into()
    } else {
        crate::tasks::task_title(value)
    }
}
pub(crate) fn select(db: &rusqlite::Connection, room: i64, id: i64) -> Result<()> {
    if db.execute("INSERT INTO room_thread_selection(room,thread) SELECT room,id FROM room_threads WHERE room=? AND id=? ON CONFLICT(room) DO UPDATE SET thread=excluded.thread",params![room,id])?==0{ return Err(Error::QueryReturnedNoRows); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        channel::Channel,
        jobs::End,
        room::{Policy, Turn},
    };
    #[test]
    fn mcp_channel_activity_tracks_unselected_work() -> crate::jobs::JobResult<()> {
        let tmp = tempfile::tempdir()?;
        let mut db = Workspace::open(&tmp.path().join("room.db"))?;
        let bot = db.create_bot("Editor")?;
        let room = db.create_channel(&Channel {
            name: "Desk".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![bot],
        })?;
        let thread = db.create_room_thread(room, "Review", false)?;
        let run = db.start_turn(Thread::Channel(thread), Turn::single(bot))?;
        let list = db.mcp_channel_list()?;
        let channel = &list["channels"][0];
        assert_eq!(channel["working"], true);
        assert_eq!(channel["busyBotId"], bot.to_string());
        let work = channel["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["working"] == true)
            .unwrap();
        assert_eq!(work["active"], false);
        assert_eq!(work["taskId"], Thread::Channel(thread).wire_id());
        let working = Thread::Channel(thread);
        assert_eq!(
            db.switch_room_response(room, thread, Some(0))?["group"]["threadId"],
            working.wire_id()
        );
        assert_eq!(
            db.switch_room_response(room, room, Some(0))?["group"]["threadId"],
            Thread::Channel(room).wire_id()
        );
        assert!(db.turn_running(working)?);
        db.end_turn(run, None, End::Completed, "Done")?;
        assert_eq!(db.mcp_channel_list()?["channels"][0]["working"], false);
        Ok(())
    }

    #[test]
    fn room_tasks_share_members_and_isolate_context_receipts_and_queue()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("room.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("W")?;
        let other = db.create_bot("R")?;
        let channel = Channel {
            name: "Review".into(),
            instructions: "Be brief".into(),
            folder: "".into(),
            members: vec![bot, other],
        };
        let room = db.create_channel(&channel)?;
        let peer = db.create_channel(&channel)?;
        db.send_channel(room, "standing")?;
        let id = db.create_room_thread(room, "", false)?;
        let thread = Thread::Channel(id);
        assert_eq!(Thread::from_wire(&thread.wire_id()), Some(thread));
        assert!(db.select_room_thread(peer, id).is_err());
        assert_eq!(
            db.room_settings(room)?["threadId"],
            Thread::Channel(room).wire_id()
        );
        db.update_channel(id, "Shared", "", &[bot, other], Policy::Everyone)?;
        db.set_turns_per_member(id, 2)?;
        db.set_draft(thread, "new-topic")?;
        db.submit_draft(thread, "new-topic", None)?;
        assert!(db.send_text(thread, "wrong quote", Some(1)).is_err());
        assert_eq!(db.room_responders(id, "@R please")?, [other]);
        db.enqueue_text(thread, "@R follow up", Some(2), &[other])?;
        db.set_room_hold(id, other, true)?;
        db.note_missed(id, other)?;
        assert!(db.missed_context(room, other)?.is_empty());
        db.set_room_hold(id, other, false)?;
        let batch = db.dispatch_waiting(id).map_err(|e| e.to_string())?.unwrap();
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].bot, other);
        let run = db.start_turn(thread, Turn::single(other))?;
        let patch = RoomThreadPatch {
            title: Some("illegal".into()),
            closed: Some(true),
            ..Default::default()
        };
        assert!(db.patch_room_thread(room, id, patch).is_err());
        db.end_turn(run, None, End::Completed, "room result")?;
        db.pin_message(thread, 4)?;
        let prompt = db.room_turn_prompt(id, Turn::single(bot))?;
        assert!(prompt[0]["content"].as_str().unwrap().contains("Shared"));
        assert!(!prompt.iter().any(|m| m["content"] == "standing"));
        assert_eq!(db.recent_channel(room)?, ["standing"]);
        let hits = crate::search::search(path.clone(), "room result", || false)?;
        let found = db.wire_search_hits(None, hits)?.unwrap();
        assert_eq!(found["hits"][0]["groupId"], room.to_string());
        assert_eq!(found["hits"][0]["threadId"], thread.wire_id());
        db.patch_room_thread(
            room,
            id,
            RoomThreadPatch {
                closed: Some(true),
                pinned: Some(true),
                archived: Some(Some(0.)),
                ..Default::default()
            },
        )?;
        let first = db.switch_room_response(room, id, Some(2))?;
        assert_eq!(first["group"]["messages"].as_array().unwrap().len(), 2);
        assert_eq!(first["group"]["hasMore"], true);
        db.set_draft(thread, "later")?;
        drop(db);
        let mut db = Workspace::open(&path)?;
        assert_eq!(db.draft(thread)?, "later");
        let settings = db.switch_room_response(room, id, Some(0))?;
        assert!(settings["group"].get("messages").is_none());
        let task = &settings["group"]["tasks"][0];
        assert_eq!(task["closedBy"]["id"], "owner");
        assert_eq!(task["title"], "new-topic");
        let stamp = task["closedAt"].clone();
        db.patch_room_thread(
            room,
            id,
            RoomThreadPatch {
                closed: Some(true),
                ..Default::default()
            },
        )?;
        assert_eq!(db.room_settings(room)?["tasks"][0]["closedAt"], stamp);
        db.patch_room_thread(
            room,
            id,
            RoomThreadPatch {
                closed: Some(false),
                ..Default::default()
            },
        )?;
        let full = db.switch_room_response(room, id, None)?;
        assert!(full["group"]["tasks"][0].get("closedBy").is_none());
        assert_eq!(full["group"]["tasks"][0]["archivedAt"], 0.);
        assert_eq!(full["group"]["messages"].as_array().unwrap().len(), 3);
        let mut transcript = Vec::new();
        db.stored_transcript(thread)?
            .unwrap()
            .write_download(&mut transcript, true)?;
        assert_eq!(
            serde_json::from_slice::<Value>(&transcript)?["messages"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert!(
            db.0.prepare("PRAGMA foreign_key_check")?
                .query([])?
                .next()?
                .is_none()
        );
        Ok(())
    }
}

impl Workspace {
    fn room_activity(
        &self,
        settings: &mut Value,
        live: &std::collections::HashMap<Thread, i64>,
    ) -> Result<()> {
        let active = settings["threadId"].clone();
        let mut busy_bot = None;
        for task in settings["tasks"]
            .as_array_mut()
            .ok_or(Error::InvalidQuery)?
        {
            let thread = task["threadId"]
                .as_str()
                .and_then(Thread::from_wire)
                .ok_or(Error::InvalidQuery)?;
            let speaker = match live.get(&thread) {
                Some(run) => self
                    .0
                    .query_row("SELECT bot FROM job_runs WHERE id=?", [run], |r| {
                        r.get::<_, i64>(0)
                    })
                    .optional()?
                    .map(|bot| bot.to_string()),
                None => None,
            };
            if speaker.is_some() && (busy_bot.is_none() || task["threadId"] == active) {
                busy_bot.clone_from(&speaker);
            }
            task["working"] = speaker.is_some().into();
            task["busyBotId"] = json!(speaker);
        }
        settings["working"] = busy_bot.is_some().into();
        settings["busyBotId"] = json!(busy_bot);
        Ok(())
    }
    pub fn mcp_channel_list(&self) -> Result<Value> {
        let live = self.live_runs()?;
        let mut channels = Vec::new();
        for (id, _) in self.channels()? {
            channels.push(self.mcp_channel(id, &live)?);
        }
        Ok(json!({"channels":channels}))
    }
    pub(crate) fn mcp_channel(
        &self,
        id: i64,
        live: &std::collections::HashMap<Thread, i64>,
    ) -> Result<Value> {
        let channel = self.channel_record(id)?;
        let mut settings = self.room_settings(id)?;
        let mut tasks = Vec::new();
        self.room_activity(&mut settings, live)?;
        for task in settings["tasks"].as_array().ok_or(Error::InvalidQuery)? {
            tasks.push(json!({"taskId":task["threadId"],"title":task["title"],"createdAt":task["createdAt"],
                    "active":task["threadId"]==settings["threadId"],"working":task["working"],"busyBotId":task["busyBotId"]}));
        }
        Ok(
            json!({"id":id.to_string(),"name":channel.name,"memberIds":settings["memberIds"],
                "bulletin":channel.instructions,"defaultResponder":self.room_policy(id)?.wire(&channel.members),
                "section":settings["section"],"directMessage":false,"working":settings["working"],"busyBotId":settings["busyBotId"],
                "activeTaskId":settings["threadId"],"tasks":tasks}),
        )
    }
}
