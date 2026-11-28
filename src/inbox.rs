use crate::{Workspace, history::Thread, questions::Question};
use rusqlite::{Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS seen_asks(dm INTEGER UNIQUE REFERENCES dm_questions(message) ON DELETE CASCADE,
        room INTEGER UNIQUE REFERENCES room_questions(message) ON DELETE CASCADE,CHECK((dm IS NULL) <> (room IS NULL)));
        CREATE TABLE IF NOT EXISTS sidebar_attention(id INTEGER PRIMARY KEY CHECK(id=1));
        CREATE VIEW IF NOT EXISTS inbox_asks AS
        SELECT 0 AS is_room,m.id AS message,m.bot AS thread,t.bot AS author,t.bot_name AS name,t.name AS title,NULL AS room,m.body,q.request,q.suggestion,q.created,
        NOT EXISTS(SELECT 1 FROM seen_asks s WHERE s.dm=m.id) AS unread
        FROM dm_questions q JOIN active_messages m ON m.id=q.message JOIN visible_direct_threads t ON t.id=m.bot WHERE q.copied=0 AND q.state='open' AND NOT EXISTS(SELECT 1 FROM active_messages u WHERE u.bot=m.bot AND u.id>m.id AND NOT EXISTS(SELECT 1 FROM assistant_messages s WHERE s.message=u.id))
        UNION ALL SELECT 1,m.id,m.channel,s.bot,b.name,c.name,c.id,m.body,q.request,q.suggestion,q.created,NOT EXISTS(SELECT 1 FROM seen_asks v WHERE v.room=m.id)
        FROM room_questions q JOIN room_messages m ON m.id=q.message JOIN room_threads t ON t.id=m.channel JOIN channels c ON c.id=t.room
        JOIN channel_speakers s ON s.message=m.id JOIN visible_bots b ON b.id=s.bot JOIN channel_members u ON u.channel=c.id AND u.bot=b.id
        WHERE q.copied=0 AND q.state='open' AND NOT EXISTS(SELECT 1 FROM room_messages u WHERE u.channel=m.channel AND u.id>m.id AND u.reply_to=m.id AND NOT EXISTS(SELECT 1 FROM channel_speakers s WHERE s.message=u.id));")
}

#[derive(Clone, PartialEq, Eq)]
pub struct Ask {
    pub thread: Thread,
    pub message: i64,
    pub author: i64,
    pub name: String,
    pub title: String,
    pub room: Option<i64>,
    pub text: String,
    pub request: String,
    pub suggestion: Option<String>,
    pub question_request: Option<Value>,
    pub at: i64,
    pub unread: bool,
}
impl Ask {
    pub fn question(&self) -> Question {
        Question {
            request: self.request.clone(),
            suggestion: self.suggestion.clone(),
            question_request: self.question_request.clone(),
            state: "open".into(),
            answer: None,
            copied: false,
        }
    }
    pub fn id(&self) -> String {
        self.thread.message_id(self.message)
    }
    fn wire(&self) -> Value {
        let id = self.id();
        let mut origin = json!({"botId":self.author.to_string(),"threadId":self.thread.wire_id(),"title":self.title,"messageId":id});
        if let Some(room) = self.room {
            origin["groupId"] = json!(room.to_string());
        }
        json!({"id":id,"kind":"ask","tab":"needs-you","from":{"botId":self.author.to_string(),"name":self.name},
            "origin":origin,"text":self.text.chars().take(4000).collect::<String>(),"at":self.at,"unread":self.unread,"card":self.question().wire(&self.text)})
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum InboxRow {
    Ask(Ask),
    News(crate::person_messages::News),
}
impl InboxRow {
    pub fn id(&self) -> String {
        match self {
            Self::Ask(a) => a.id(),
            Self::News(n) => n.id(),
        }
    }
    pub fn done(&self) -> bool {
        matches!(self,Self::News(n) if n.done)
    }

    fn order(&self) -> (bool, std::cmp::Reverse<i64>, std::cmp::Reverse<i64>, bool) {
        let (done, at, message, thread) = match self {
            Self::Ask(a) => (false, a.at, a.message, a.thread),
            Self::News(n) => (n.done, n.at, n.message, n.thread),
        };
        (
            done,
            std::cmp::Reverse(at),
            std::cmp::Reverse(message),
            matches!(thread, Thread::Channel(_)),
        )
    }
    pub fn counted(&self) -> bool {
        match self {
            Self::Ask(_) => true,
            Self::News(n) => !n.seen && !n.done,
        }
    }
    fn wire(&self) -> Value {
        match self {
            Self::Ask(a) => a.wire(),
            Self::News(n) => n.wire(),
        }
    }
}
impl Workspace {
    pub fn inbox_rows(&self) -> Result<Vec<InboxRow>> {
        let mut rows: Vec<_> = self
            .inbox_asks()?
            .into_iter()
            .map(InboxRow::Ask)
            .chain(self.inbox_news()?.into_iter().map(InboxRow::News))
            .collect();
        rows.sort_by_key(InboxRow::order);
        rows.truncate(200);
        Ok(rows)
    }
    pub fn inbox_asks(&self) -> Result<Vec<Ask>> {
        self.0.prepare_cached("SELECT is_room,message,thread,author,name,title,room,body,request,suggestion,created,unread, CASE WHEN is_room THEN (SELECT question_request FROM room_questions q WHERE q.message=inbox_asks.message) ELSE (SELECT question_request FROM dm_questions q WHERE q.message=inbox_asks.message) END
            FROM inbox_asks ORDER BY created DESC,message DESC,is_room LIMIT 200")?.query_map([],|r|{
            let id=r.get(2)?;
            Ok(Ask{thread:if r.get::<_,bool>(0)? {Thread::Channel(id)}else{Thread::Bot(id)},message:r.get(1)?,author:r.get(3)?,
                name:r.get(4)?,title:r.get(5)?,room:r.get(6)?,text:r.get(7)?,request:r.get(8)?,suggestion:r.get(9)?,at:r.get(10)?,unread:r.get(11)?,question_request:r.get::<_,Option<String>>(12)?.map(|s|serde_json::from_str(&s).map_err(|_|rusqlite::Error::InvalidQuery)).transpose()?})
        })?.collect()
    }
    pub fn inbox_count(&self) -> Result<u32> {
        self.0.query_row(
            "SELECT coalesce(sum(counted),0) FROM (SELECT counted FROM inbox_order ORDER BY done,at DESC,message DESC,is_room LIMIT 200)",
            [],
            |r| r.get(0),
        )
    }
    pub fn inbox_view(&self) -> Result<Value> {
        Ok(
            json!({"botId":null,"threadId":null,"anchor":null,"rows":self.inbox_rows()?.iter().map(InboxRow::wire).collect::<Vec<_>>()}),
        )
    }
    pub fn inbox_mark(&self, raw: &str, action: &str) -> Result<Option<Value>> {
        let (room, num) = raw
            .strip_prefix("room-")
            .map(|n| (true, n))
            .or_else(|| raw.strip_prefix("dm-").map(|n| (false, n)))
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let id = num
            .parse::<i64>()
            .ok()
            .filter(|i| i.to_string() == num)
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let key = if room { "room" } else { "dm" };
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM visible_news WHERE is_room=? AND message=?)",
            params![room, id],
            |r| r.get::<_, bool>(0),
        )? {
            let update = match action {
                "done" => "done=1,seen=1",
                "read" => "seen=1",
                "unread" => "seen=0",
                _ => return Err(rusqlite::Error::QueryReturnedNoRows),
            };
            tx.execute(
                &format!("UPDATE inbox_news SET {update} WHERE {key}=?"),
                [id],
            )?;
            let view = self.inbox_view()?;
            tx.commit()?;
            return Ok(Some(view));
        }
        tx.query_row(
            "SELECT 1 FROM inbox_asks WHERE is_room=? AND message=?",
            params![room, id],
            |_| Ok(()),
        )?;
        match action {
            "done" => return Ok(None),
            "read" => {
                tx.execute(
                    &format!("INSERT OR IGNORE INTO seen_asks({key}) VALUES(?)"),
                    [id],
                )?;
            }
            "unread" => {
                tx.execute(&format!("DELETE FROM seen_asks WHERE {key}=?"), [id])?;
            }
            _ => return Err(rusqlite::Error::QueryReturnedNoRows),
        }
        let view = self.inbox_view()?;
        tx.commit()?;
        Ok(Some(view))
    }
    pub fn read_all_asks(&self) -> Result<Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        tx.execute("INSERT OR IGNORE INTO seen_asks(dm,room) SELECT CASE WHEN NOT is_room THEN message END,CASE WHEN is_room THEN message END FROM inbox_asks WHERE unread",[])?;
        tx.execute("UPDATE inbox_news SET seen=1 WHERE NOT seen AND (dm IN (SELECT message FROM visible_news WHERE NOT is_room) OR room IN (SELECT message FROM visible_news WHERE is_room))",[])?;
        let result = self.inbox_view()?;
        tx.commit()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{channel::Channel, forks::Anchor, jobs::End, room::Turn};
    #[test]
    fn inbox_counts_unanswered_even_when_read_and_follows_the_original_card()
    -> crate::jobs::JobResult<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("inbox.sqlite");
        let mut db = Workspace::open(&path)?;
        let b = db.create_bot("Writer")?;
        assert_eq!(db.inbox_count()?, 0);
        let other = db.create_bot("Review")?;
        let room = db.create_channel(&Channel {
            name: "Work".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![b, other],
        })?;
        db.send(b, "Report")?;
        db.send_channel(room, "Book review")?;
        for (thread, bot) in [(Thread::Bot(b), b), (Thread::Channel(room), other)] {
            let run = db.start_turn(thread, Turn::single(bot))?;
            db.end_turn(
                run,
                db.latest_message(thread)?,
                End::Completed,
                "NEEDS INPUT: When?\nDefault: May",
            )?;
        }
        db.fork_task(b, b, Anchor::Latest)?;
        assert_eq!(db.inbox_count()?, 2);
        let rows = db.inbox_asks()?;
        let dm = rows.iter().find(|r| r.thread == Thread::Bot(b)).unwrap();
        let group = rows
            .iter()
            .find(|r| r.thread == Thread::Channel(room))
            .unwrap();
        assert_eq!(group.name, "Review");
        assert!(db.inbox_mark(&dm.id(), "done")?.is_none());
        db.read_all_asks()?;
        let reader = Workspace::open(&path)?;
        assert_eq!(reader.inbox_count()?, 2);
        assert!(reader.inbox_asks()?.iter().all(|r| !r.unread));
        reader.inbox_mark(&group.id(), "unread")?;
        db.send_channel(room, "A different topic")?;
        assert_eq!(reader.inbox_count()?, 2);
        db.answer_question(group.thread, &group.request, "June")?;
        assert_eq!(reader.inbox_count()?, 1);
        assert!(reader.inbox_mark(&group.id(), "read").is_err());
        db.send(b, "New question instead")?;
        assert_eq!(reader.inbox_count()?, 0);
        assert_eq!(
            reader.inbox_view()?,
            json!({"botId":null,"threadId":null,"rows":[],"anchor":null})
        );
        Ok(())
    }
}
