use crate::{Workspace, history::Thread, jobs::RunningTurn};
use rusqlite::{Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::path::PathBuf;

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS inbox_news(
        run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,call_id TEXT NOT NULL,thread TEXT NOT NULL,
        bot INTEGER NOT NULL REFERENCES bots(id),name TEXT NOT NULL,dm INTEGER UNIQUE REFERENCES messages(id) ON DELETE CASCADE,
        room INTEGER UNIQUE REFERENCES channel_messages(id) ON DELETE CASCADE,seen INTEGER NOT NULL DEFAULT 0,done INTEGER NOT NULL DEFAULT 0,
        at INTEGER NOT NULL DEFAULT(CAST(unixepoch('subsec')*1000 AS INTEGER)),PRIMARY KEY(run,call_id),CHECK((dm IS NULL) <> (room IS NULL)));
        CREATE INDEX IF NOT EXISTS inbox_news_time ON inbox_news(thread,at);
        CREATE VIEW IF NOT EXISTS visible_news AS
        SELECT 0 AS is_room,m.id AS message,m.bot AS thread,n.bot,n.name,t.name AS title,NULL AS room,m.body,n.at,n.seen,
            (n.done OR EXISTS(SELECT 1 FROM active_messages u WHERE u.bot=m.bot AND u.id>m.id AND NOT EXISTS(SELECT 1 FROM assistant_messages a WHERE a.message=u.id))) AS done
        FROM inbox_news n JOIN active_messages m ON m.id=n.dm JOIN visible_direct_threads t ON t.id=m.bot
        UNION ALL SELECT 1,m.id,m.channel,n.bot,n.name,c.name,c.id,m.body,n.at,n.seen,
            (n.done OR EXISTS(SELECT 1 FROM room_messages u WHERE u.channel=m.channel AND u.reply_to=m.id AND u.id>m.id AND NOT EXISTS(SELECT 1 FROM channel_speakers s WHERE s.message=u.id)))
        FROM inbox_news n JOIN room_messages m ON m.id=n.room JOIN room_threads t ON t.id=m.channel JOIN channels c ON c.id=t.room JOIN visible_bots b ON b.id=n.bot;
        CREATE VIEW IF NOT EXISTS inbox_order AS SELECT is_room,message,created AS at,0 AS done,1 AS counted FROM inbox_asks
        UNION ALL SELECT is_room,message,at,done,(NOT done AND NOT seen) FROM visible_news;")
}

#[derive(Clone)]
pub struct ToolRun {
    pub(crate) path: PathBuf,
    pub(crate) run: i64,
}
impl RunningTurn {
    pub fn tools(&self, path: Option<PathBuf>) -> Option<ToolRun> {
        path.filter(|p| !p.as_os_str().is_empty())
            .map(|path| ToolRun { path, run: self.id })
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct News {
    pub thread: Thread,
    pub message: i64,
    pub author: i64,
    pub name: String,
    pub title: String,
    pub group: Option<i64>,
    pub text: String,
    pub at: i64,
    pub seen: bool,
    pub done: bool,
}
impl News {
    pub fn id(&self) -> String {
        self.thread.message_id(self.message)
    }
    pub fn wire(&self) -> Value {
        let id = self.id();
        let mut origin = json!({"botId":self.author.to_string(),"threadId":self.thread.wire_id(),"title":self.title,"messageId":id});
        if let Some(group) = self.group {
            origin["groupId"] = json!(group.to_string());
        }
        json!({"id":id,"kind":"message","tab":if self.done{"done"}else{"info"},"from":{"botId":self.author.to_string(),"name":self.name},"origin":origin,
            "text":self.text,"at":self.at,"unread":!self.seen,"replies":true})
    }
}

pub(crate) fn insert_tool_message(
    tx: &Transaction,
    thread: Thread,
    bot: i64,
    text: &str,
) -> Result<(Option<i64>, Option<i64>)> {
    let (dm, room) = match thread {
        Thread::Bot(id) => {
            tx.query_row(
                "SELECT 1 FROM visible_direct_threads WHERE id=? AND bot=?",
                params![id, bot],
                |_| Ok(()),
            )?;
            crate::replies::insert_text(tx, thread, text, None)?;
            let msg = tx.last_insert_rowid();
            tx.execute("INSERT INTO assistant_messages VALUES(?)", [msg])?;
            (Some(msg), None)
        }
        Thread::Channel(id) => {
            tx.query_row("SELECT 1 FROM room_threads r JOIN channel_members m ON m.channel=r.room WHERE r.id=? AND m.bot=?",params![id,bot],|_|Ok(()))?;
            (
                None,
                Some(crate::room::insert_room_reply(
                    tx,
                    id,
                    crate::room::Turn::single(bot),
                    text,
                )?),
            )
        }
    };
    match thread {
        Thread::Bot(id) => {
            crate::direct_reads::incoming(tx, id, dm.ok_or(rusqlite::Error::InvalidQuery)?)?
        }
        Thread::Channel(id) => crate::room_reads::mark(tx, id, true)?,
    }
    Ok((dm, room))
}

impl Workspace {
    pub(crate) fn deliver_to_person(
        &mut self,
        run: i64,
        call: &str,
        to: &str,
        text: &str,
    ) -> Result<String> {
        let text = text.trim();
        if text.is_empty() || text.encode_utf16().count() > 2000 || to.encode_utf16().count() > 254
        {
            return Ok("Provide a message of 1 to 2000 characters.".into());
        }
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let (raw,bot,name):(String,i64,String)=tx.query_row("SELECT r.thread,r.bot,b.name FROM job_runs r JOIN visible_bots b ON b.id=r.bot
            WHERE r.id=?1 AND r.finished IS NULL AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=?1)",[run],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        let thread = Thread::from_wire(&raw).ok_or(rusqlite::Error::InvalidQuery)?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM inbox_news WHERE run=? AND call_id=?)",
            params![run, call],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok("Delivered to the local user's inbox.".into());
        }
        if !to.trim().is_empty() && tx.query_row("SELECT EXISTS(SELECT 1 FROM visible_bots WHERE name=? COLLATE NOCASE OR cast(id as text)=?)",params![to.trim(),to.trim()],|r|r.get::<_,bool>(0))?{
            return Ok("That recipient is a bot. This inbox belongs to the person at this workspace.".into());
        }
        let recent:i64=tx.query_row("SELECT count(*) FROM inbox_news WHERE thread=? AND at>unixepoch('subsec')*1000-3600000",[&raw],|r|r.get(0))?;
        if recent >= 10 {
            return Ok("This conversation has reached ten inbox messages in one hour. Put the news in your reply.".into());
        }
        let (dm, room) = insert_tool_message(&tx, thread, bot, text)?;
        tx.execute(
            "INSERT INTO inbox_news(run,call_id,thread,bot,name,dm,room) VALUES(?,?,?,?,?,?,?)",
            params![run, call, raw, bot, name, dm, room],
        )?;
        tx.commit()?;
        Ok(
            "Delivered to the local user's inbox. Their reply will return to this conversation."
                .into(),
        )
    }
}

impl Workspace {
    pub(crate) fn inbox_news(&self) -> Result<Vec<News>> {
        self.0.prepare_cached("SELECT is_room,message,thread,bot,name,title,room,body,at,seen,done FROM visible_news ORDER BY done,at DESC,message DESC,is_room LIMIT 200")?
            .query_map([],|r|{
                let id=r.get(2)?;
                Ok(News{thread:if r.get::<_,bool>(0)? {Thread::Channel(id)}else{Thread::Bot(id)},
                    message:r.get(1)?,author:r.get(3)?,name:r.get(4)?,title:r.get(5)?,group:r.get(6)?,text:r.get(7)?,at:r.get(8)?,seen:r.get(9)?,done:r.get(10)?})
            })?.collect()
    }

    pub fn reply_to_news(&mut self, thread: Thread, message: i64, text: &str) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err(rusqlite::Error::InvalidParameterName("请输入回复".into()));
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (room, thread_id) = match thread {
            Thread::Bot(id) => (false, id),
            Thread::Channel(id) => (true, id),
        };
        tx.query_row(
            "SELECT 1 FROM visible_news WHERE is_room=? AND thread=? AND message=?",
            params![room, thread_id, message],
            |_| Ok(()),
        )?;
        match thread {
            Thread::Bot(_) => {
                crate::queue::enqueue(&tx, thread, text, Some(message), &[])?;
            }
            Thread::Channel(id) => {
                crate::room_questions::enqueue(&tx, id, message, text)?;
            }
        }
        let key = if room { "room" } else { "dm" };
        tx.execute(
            &format!("UPDATE inbox_news SET seen=1 WHERE {key}=?"),
            [message],
        )?;
        tx.commit()
    }

    pub fn seen_thread_news(&self, thread: Thread) -> Result<()> {
        self.0.execute(
            "UPDATE inbox_news SET seen=1 WHERE thread=? AND NOT seen",
            [thread.wire_id()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        channel::Channel,
        jobs::{End, QueueClaim},
        pages::Cursor,
        room::Turn,
        room_questions::AnswerClaim,
    };
    #[test]
    fn delivery_survives_reopen_and_preserves_speaker_branch_and_read_state()
    -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.sqlite");
        let mut db = Workspace::open(&path)?;
        let alice = db.create_bot("Editor")?;
        let bob = db.create_bot("Writer")?;
        let room = db.create_channel(&Channel {
            name: "Review".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![alice, bob],
        })?;
        for thread in [Thread::Bot(bob), Thread::Channel(room)] {
            if matches!(thread, Thread::Bot(_)) {
                db.enqueue_text(thread, "Send me the news", None, &[])?;
            }
            let run = match thread {
                Thread::Bot(id) => match db.claim_direct_queue(id)? {
                    QueueClaim::Started(r) => r,
                    _ => panic!("no sender"),
                },
                Thread::Channel(id) => {
                    db.send_channel(id, "Report")?;
                    db.start_turn(thread, Turn::single(bob))?
                }
            };
            let anchor = db.latest_message(thread)?;
            let mut writer = Workspace::open(&path)?;
            assert!(
                writer
                    .deliver_to_person(run.id, "bot", "Editor", "body")?
                    .contains("bot")
            );
            assert!(
                writer
                    .deliver_to_person(run.id, "post", "", "The report is ready")?
                    .contains("Delivered")
            );
            writer.deliver_to_person(run.id, "post", "", "The report is ready")?;
            db.end_turn(run, anchor, End::Completed, "Posted")?;
            let n = db
                .inbox_news()?
                .into_iter()
                .find(|n| n.thread == thread)
                .unwrap();
            let page = db.wire_page(thread, Cursor::Tail, 50)?.unwrap();
            let messages = page["messages"].as_array().unwrap();
            assert_eq!(messages[messages.len() - 2]["id"], n.id());
            assert_eq!(
                messages[messages.len() - 2]["inbox"]["from"]["name"],
                "Writer"
            );
            assert_eq!(messages.last().unwrap()["text"], "Posted");
            assert_eq!(db.inbox_count()?, 1);
            writer.inbox_mark(&n.id(), "read")?;
            assert_eq!(db.inbox_count()?, 0);
            writer.inbox_mark(&n.id(), "unread")?;
            assert_eq!(db.inbox_count()?, 1);
            if let Thread::Channel(id) = thread {
                db.send_channel(id, "An unrelated conversation")?;
                assert_eq!(db.inbox_count()?, 1);
            }
            db.reply_to_news(thread, n.message, "Maple")?;
            let run = match thread {
                Thread::Bot(id) => match db.claim_direct_queue(id)? {
                    QueueClaim::Started(r) => r,
                    _ => panic!("no reply"),
                },
                Thread::Channel(id) => match db.claim_room_answer(id)? {
                    AnswerClaim::Started(r) => r,
                    _ => panic!("no room reply"),
                },
            };
            assert_eq!(run.speaker().bot, bob);
            assert!(
                writer
                    .inbox_news()?
                    .iter()
                    .find(|r| r.thread == thread)
                    .unwrap()
                    .done
            );
            let page = db.wire_page(thread, Cursor::Tail, 50)?.unwrap();
            assert_eq!(
                page["messages"].as_array().unwrap().last().unwrap()["replyToId"],
                n.id()
            );
            db.end_turn(
                run,
                db.latest_message(thread)?,
                End::Completed,
                "Confirmed Maple",
            )?;
        }
        assert_eq!(db.inbox_count()?, 0);
        Ok(())
    }
    #[test]
    fn rolling_limit_belongs_to_the_conversation_and_idempotency_precedes_quota()
    -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("inbox.sqlite"))?;
        let bot = db.create_bot("Sender")?;
        let thread = Thread::Bot(bot);
        let run = db.start_turn(thread, Turn::single(bot))?;
        for i in 0..10 {
            assert!(
                db.deliver_to_person(run.id, &i.to_string(), "", "Message")?
                    .contains("Delivered")
            );
        }
        assert!(
            db.deliver_to_person(run.id, "0", "", "Message")?
                .contains("Delivered")
        );
        assert!(
            db.deliver_to_person(run.id, "11", "", "Excess")?
                .contains("ten")
        );
        let row = db.inbox_news()?.pop().unwrap();
        db.inbox_mark(&row.id(), "done")?;
        assert_eq!(db.inbox_count()?, 9);
        db.0.execute("UPDATE inbox_news SET at=at-3600001 WHERE call_id='0'", [])?;
        assert!(
            db.deliver_to_person(run.id, "11", "", "Later")?
                .contains("Delivered")
        );
        assert_eq!(db.inbox_count()?, 10);
        db.0.execute("INSERT INTO run_stops(run) VALUES(?)", [run.id])?;
        assert!(
            db.deliver_to_person(run.id, "12", "", "After stop")
                .is_err()
        );
        Ok(())
    }
}
