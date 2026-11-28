use crate::{
    Workspace,
    history::{Page, Thread, TranscriptMessage},
};
use rusqlite::{Error, OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::collections::HashMap;

pub const CHOICES: [&str; 6] = ["👍", "👎", "❤️", "😂", "🎉", "👀"];
pub fn normalize(raw: &str) -> Option<&'static str> {
    if raw.encode_utf16().count() > 64 {
        return None;
    }
    let bare: String = raw
        .trim()
        .chars()
        .filter(|c| !matches!(c, '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}'))
        .collect();
    if let Some(i) = ["👍", "👎", "❤", "😂", "🎉", "👀"]
        .iter()
        .position(|s| *s == bare)
    {
        return Some(CHOICES[i]);
    }
    let name = bare.strip_prefix(':').unwrap_or(&bare);
    let name = name.strip_suffix(':').unwrap_or(name).to_ascii_lowercase();
    let name = if let Some((key, tone)) = name.split_once("::skin-tone-") {
        if !matches!(tone, "2" | "3" | "4" | "5" | "6") {
            return None;
        }
        key
    } else {
        &name
    };
    let i = match name {
        "+1" | "thumbsup" => 0,
        "-1" | "thumbsdown" => 1,
        "heart" => 2,
        "joy" => 3,
        "tada" => 4,
        "eyes" => 5,
        _ => return None,
    };
    Some(CHOICES[i])
}
#[derive(Clone, PartialEq, Eq)]
pub struct Reaction {
    pub emoji: String,
    pub at: i64,
}
impl Reaction {
    pub fn wire(&self) -> Value {
        json!({"emoji":self.emoji,"by":"user","at":self.at})
    }
}
pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS message_reactions(
        id INTEGER PRIMARY KEY,dm INTEGER UNIQUE REFERENCES messages(id) ON DELETE CASCADE,room INTEGER UNIQUE REFERENCES channel_messages(id) ON DELETE CASCADE,
        emoji TEXT,at INTEGER NOT NULL,CHECK((dm IS NULL)<>(room IS NULL)));
        CREATE TABLE IF NOT EXISTS reaction_answers(
        id INTEGER PRIMARY KEY,reaction INTEGER NOT NULL REFERENCES message_reactions(id) ON DELETE CASCADE,emoji TEXT NOT NULL,
        dm_line INTEGER UNIQUE REFERENCES bot_queue(id) ON DELETE SET NULL,room_line INTEGER UNIQUE REFERENCES channel_queue(id) ON DELETE SET NULL);
        CREATE TABLE IF NOT EXISTS reaction_started(receipt INTEGER PRIMARY KEY REFERENCES reaction_answers(id) ON DELETE CASCADE);
        CREATE INDEX IF NOT EXISTS recent_reaction_answers ON reaction_answers(reaction,id DESC);
        CREATE TABLE IF NOT EXISTS room_reaction_notes(reaction INTEGER PRIMARY KEY REFERENCES message_reactions(id) ON DELETE CASCADE,
        room INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE, bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
        at INTEGER NOT NULL,job INTEGER REFERENCES job_runs(id) ON DELETE CASCADE);
        CREATE INDEX IF NOT EXISTS pending_room_feelings ON room_reaction_notes(room,bot,at DESC);
        CREATE TRIGGER IF NOT EXISTS finish_room_feelings AFTER UPDATE OF finished ON job_runs WHEN NEW.finished IS NOT NULL AND OLD.finished IS NULL
        BEGIN DELETE FROM room_reaction_notes WHERE job=NEW.id; END;")
}
fn column(thread: Thread) -> &'static str {
    match thread {
        Thread::Bot(_) => "dm",
        Thread::Channel(_) => "room",
    }
}
fn question_reply(suggestion: Option<&str>, yes: bool) -> Option<String> {
    let Some(label) = suggestion else {
        return Some(if yes { "Yes" } else { "No" }.into());
    };
    let text = label.trim().to_ascii_lowercase();
    let allowed: &[&str] = if yes {
        &[
            "yes",
            "yeah",
            "yep",
            "yup",
            "sure",
            "ok",
            "okay",
            "go ahead",
            "do it",
            "allow",
            "approve",
            "approved",
            "fine",
            "please do",
        ]
    } else {
        &[
            "no", "nope", "don't", "dont", "do not", "stop", "deny", "denied", "cancel", "never",
            "skip it",
        ]
    };
    allowed
        .iter()
        .any(|p| {
            text.strip_prefix(p).is_some_and(|s| {
                s.chars()
                    .next()
                    .is_none_or(|c| !c.is_alphanumeric() && c != '_')
            })
        })
        .then(|| label.to_owned())
}
fn withdraw(tx: &Transaction, id: i64) -> Result<()> {
    let mut query=tx.prepare_cached("SELECT id,dm_line,room_line FROM reaction_answers WHERE reaction=? AND (dm_line IS NOT NULL OR room_line IS NOT NULL)")?;
    let queued = query
        .query_map([id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, Option<i64>>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>>>()?;
    for (receipt, dm, room) in queued {
        tx.execute("DELETE FROM reaction_answers WHERE id=?", [receipt])?;
        if let Some(line) = dm {
            tx.execute("DELETE FROM bot_queue WHERE id=?", [line])?;
        }
        if let Some(line) = room {
            tx.execute("DELETE FROM channel_queue WHERE id=?", [line])?;
        }
    }
    Ok(())
}
fn deliver(
    tx: &Transaction,
    thread: Thread,
    m: &TranscriptMessage,
    id: i64,
    r: &Reaction,
    service: bool,
) -> Result<&'static str> {
    if !m.assistant {
        return Ok("none");
    }
    let yes = r.emoji == "👍";
    if !yes && r.emoji != "👎" {
        return Ok("noted");
    }
    if let Some(q) = &m.question {
        if !matches!(thread, Thread::Bot(_)) || !q.open() {
            return Ok("none");
        }
        let Some(answer) = question_reply(q.suggestion.as_deref(), yes) else {
            return Ok("none");
        };
        let v = crate::questions::answer_in_transaction(tx, thread, &q.request, &answer, service)?;
        return Ok(if v["outcome"] == "answered" {
            "answered"
        } else {
            "none"
        });
    }
    if m.routine_card.is_some() || m.text.trim().is_empty() {
        return Ok("none");
    }
    if !yes
        && !tx.query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM inbox_news WHERE {}=?)",
                column(thread)
            ),
            [m.id],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Ok("noted");
    }
    let sent: Option<String> = tx
        .query_row(
            "SELECT emoji FROM reaction_answers WHERE reaction=? AND id IN(SELECT receipt FROM reaction_started) ORDER BY id DESC LIMIT 1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    if sent.as_deref() == Some(&r.emoji) {
        return Ok("none");
    }
    let (dm, room) = match thread {
        Thread::Bot(t) => {
            let line = crate::queue::enqueue(tx, thread, &r.emoji, Some(m.id), &[])?;
            if service {
                tx.execute(
                    "INSERT INTO direct_sends(thread,send_id,requested_reply,line) VALUES(?,?,?,?)",
                    params![
                        t,
                        format!("reaction-{id}-{}", r.at),
                        crate::forks::wire_number(tx, thread, m.id)?,
                        line
                    ],
                )?;
            }
            (Some(line), None)
        }
        Thread::Channel(t) => {
            let line = crate::room_questions::enqueue(tx, t, m.id, &r.emoji)?;
            if service {
                tx.execute("INSERT INTO service_room_answers(line) VALUES(?)", [line])?;
            }
            (None, Some(line))
        }
    };
    tx.execute(
        "INSERT INTO reaction_answers(reaction,emoji,dm_line,room_line) VALUES(?,?,?,?)",
        params![id, r.emoji, dm, room],
    )?;
    Ok("queued")
}
impl Workspace {
    pub fn react(
        &self,
        thread: Thread,
        number: i64,
        emoji: &str,
        on: Option<bool>,
        service: bool,
    ) -> Result<Value> {
        let emoji = normalize(emoji).ok_or(Error::InvalidQuery)?;
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        if self.visible_title(thread)?.is_none() {
            return Err(Error::QueryReturnedNoRows);
        }
        let physical = crate::forks::local_number(&tx, thread, number)?;
        let (mut page, index) = self.around_sized(thread, physical, 1, false)?;
        let mut msg = page.messages.remove(index);
        let previous = msg.reaction.as_ref().map(|r| r.emoji.as_str());
        let next = if on == Some(true) || (on.is_none() && previous != Some(emoji)) {
            Some(emoji)
        } else {
            previous.filter(|s| *s != emoji)
        };
        let mut delivery = "none";
        if next != previous {
            let field = column(thread);
            let now = chrono::Utc::now().timestamp_millis();
            let (id,at)=tx.query_row(&format!("INSERT INTO message_reactions({field},emoji,at) VALUES(?,?,?)
                ON CONFLICT({field}) DO UPDATE SET emoji=excluded.emoji,at=max(message_reactions.at+1,excluded.at) RETURNING id,at"),params![physical,next,now],|r|Ok((r.get(0)?,r.get(1)?)))?;
            withdraw(&tx, id)?;
            msg.reaction = next.map(|s| Reaction {
                emoji: s.to_owned(),
                at,
            });
            if let (Thread::Channel(t), Some(speaker)) = (thread, msg.speaker_id) {
                tx.execute("DELETE FROM room_reaction_notes WHERE reaction=?", [id])?;
                if let Some(r) = feeling(&msg) {
                    let room = self.room_owner(t)?;
                    tx.execute(
                        "INSERT INTO room_reaction_notes(reaction,room,bot,at) VALUES(?,?,?,?)",
                        params![id, room, speaker, r.at],
                    )?;
                    tx.execute("DELETE FROM room_reaction_notes WHERE reaction IN(SELECT reaction FROM room_reaction_notes WHERE room=? AND bot=? AND job IS NULL ORDER BY at DESC,reaction DESC LIMIT -1 OFFSET 20)",params![room,speaker])?;
                }
            }
            if let Some(r) = &msg.reaction {
                delivery = deliver(&tx, thread, &msg, id, r, service)?;
            }
            if delivery == "answered" {
                let (mut page, index) = self.around_sized(thread, physical, 1, false)?;
                msg = page.messages.remove(index);
            }
        }
        let row = crate::pages::message(&tx, thread, msg)?;
        tx.commit()?;
        Ok(json!({"message":row,"delivery":delivery}))
    }
    pub fn reaction_delivery(&self, thread: Thread, number: i64, at: i64) -> Result<String> {
        let id = crate::forks::local_number(&self.0, thread, number)?;
        self.0.query_row(&format!("SELECT CASE WHEN r.at<>? OR r.emoji IS NULL THEN 'none' WHEN s.receipt IS NOT NULL THEN 'started'
            WHEN a.dm_line IS NOT NULL OR a.room_line IS NOT NULL THEN 'queued' ELSE 'none' END
            FROM message_reactions r LEFT JOIN reaction_answers a ON a.id=(SELECT id FROM reaction_answers WHERE reaction=r.id AND emoji=r.emoji ORDER BY id DESC LIMIT 1)
            LEFT JOIN reaction_started s ON s.receipt=a.id WHERE r.{}=?",column(thread)),params![at,id],|r|r.get(0)).optional().map(|v|v.unwrap_or_else(||"none".into()))
    }
    pub fn refresh_reactions(&self, thread: Thread, page: &mut Page) -> Result<bool> {
        if page.messages.is_empty() {
            return Ok(false);
        }
        let key = column(thread);
        let ids: Vec<i64> = page.messages.iter().map(|m| m.id).collect();
        let mut current=self.0.prepare_cached(&format!("SELECT {key},emoji,at FROM message_reactions WHERE {key} IN(SELECT value FROM json_each(?)) AND emoji IS NOT NULL"))?
            .query_map([json!(ids).to_string()],|r|Ok((r.get::<_,i64>(0)?,Reaction{emoji:r.get(1)?,at:r.get(2)?})))?.collect::<Result<HashMap<_,_>>>()?;
        let mut changed = false;
        for m in &mut page.messages {
            let reaction = current.remove(&m.id);
            if m.reaction != reaction {
                m.reaction = reaction;
                changed = true;
            }
        }
        Ok(changed)
    }
}
pub(crate) fn feeling(m: &TranscriptMessage) -> Option<&Reaction> {
    m.reaction.as_ref().filter(|r| {
        m.assistant
            && r.emoji != "👍"
            && (r.emoji != "👎" || (m.question.is_none() && m.routine_card.is_none()))
    })
}
pub(crate) fn direct_notes(rows: &[TranscriptMessage], start: usize) -> String {
    let before = &rows[..start];
    let since = before
        .iter()
        .rev()
        .find(|m| !m.assistant)
        .and_then(|m| m.at_ms)
        .unwrap_or(0);
    before
        .iter()
        .filter_map(|m| {
            let r = feeling(m).filter(|r| r.at > since)?;
            Some(format!(
                "(The workspace owner reacted {} to your message {}.)",
                r.emoji,
                json!(crate::replies::excerpt(&m.text, 160))
            ))
        })
        .collect::<Vec<_>>()
        .join("\n")
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        forks::Anchor,
        jobs::{End, QueueClaim},
        room::Turn,
    };
    #[test]
    fn visible_reaction_dedup_withdrawal_and_fork()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let d = tempfile::tempdir()?;
        let path = d.path().join("reactions.db");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("Review")?;
        let b = db.create_bot("Writer")?;
        let t = Thread::Bot(a);
        db.send(a, "Question")?;
        db.save_reply(a, "Answer")?;
        let id = db.latest_message(t)?.unwrap();
        assert!(db.react(Thread::Bot(b), id, "eyes", None, true).is_err());
        let r = db.react(t, id, ":heart:", None, true)?;
        assert_eq!(r["message"]["reactions"][0]["emoji"], "❤️");
        assert_eq!(r["delivery"], "noted");
        assert_eq!(
            db.react(t, id, "🎉", Some(false), true)?["message"],
            r["message"]
        );
        assert_eq!(db.react(t, id, "❤", Some(true), true)?["delivery"], "none");
        let mut visible = db.history(t, None)?;
        assert_eq!(
            db.react(t, id, "👍🏽", Some(true), true)?["delivery"],
            "queued"
        );
        assert!(db.refresh_reactions(t, &mut visible)?);
        assert_eq!(db.pending_api_threads()?, vec![t]);
        assert_eq!(normalize("::heart::"), None);
        let cleared = db.react(t, id, "+1", Some(false), true)?;
        assert!(cleared["message"].get("reactions").is_none());
        assert!(db.pending_api_threads()?.is_empty());
        assert_eq!(
            db.react(t, id, "thumbsup", Some(true), true)?["delivery"],
            "queued"
        );
        let QueueClaim::Started(job) = db.claim_service_queue(t)? else {
            panic!("reaction reply should be ready")
        };
        let page = db.history(t, None)?;
        let reply = page.messages.last().unwrap();
        assert_eq!(reply.text, "👍");
        assert_eq!(reply.quote.as_ref().unwrap().id, id);
        db.end_turn(job, db.latest_message(t)?, End::Completed, "Accepted")?;
        db.react(t, id, "💔", None, true).unwrap_err();
        db.react(t, id, "👍", None, true)?;
        assert_eq!(db.react(t, id, "👍", None, true)?["delivery"], "none");
        let fork = db.fork_task(a, a, Anchor::Latest)?;
        let ft = Thread::Bot(fork);
        assert_eq!(db.react(ft, id, "eyes", None, true)?["delivery"], "noted");
        assert_eq!(
            Workspace::open(&path)?
                .around(t, id)?
                .0
                .messages
                .iter()
                .find(|m| m.id == id)
                .unwrap()
                .reaction
                .as_ref()
                .unwrap()
                .emoji,
            "👍"
        );
        let job = db.start_turn(t, Turn::single(a))?;
        db.end_turn(
            job,
            db.latest_message(t)?,
            End::Completed,
            "NEEDS INPUT: Continue?\nDefault: Yes, please",
        )?;
        let ask = db.latest_message(t)?.unwrap();
        assert_eq!(
            db.react(t, ask, "👎", Some(true), true)?["delivery"],
            "none"
        );
        let answered = db.react(t, ask, "👍", Some(true), true)?;
        assert_eq!(
            answered["message"]["card"]["answeredText"], "Yes, please",
            "{answered}"
        );
        Ok(())
    }
    #[test]
    fn quiet_room_feedback_and_reply_target_the_speaker()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let d = tempfile::tempdir()?;
        let mut db = Workspace::open(&d.path().join("room.db"))?;
        let a = db.create_bot("One")?;
        let b = db.create_bot("Two")?;
        let room = db.create_channel(&crate::channel::Channel {
            name: "Kitchen".into(),
            members: vec![a, b],
            folder: String::new(),
            instructions: String::new(),
        })?;
        let t = Thread::Channel(room);
        db.send_channel(room, "Hello")?;
        let user = db.latest_message(t)?.unwrap();
        assert_eq!(db.react(t, user, "eyes", None, true)?["delivery"], "none");
        db.save_room_reply(room, b, "Ready")?;
        let id = db.latest_message(t)?.unwrap();
        assert_eq!(
            db.react(t, id, ":thumbsdown::skin-tone-4:", None, true)?["delivery"],
            "noted"
        );
        let second = db.create_room_thread(room, "Other discussion", false)?;
        for (speaker, expect) in [(a, false), (b, true), (b, false)] {
            let turn = Turn::single(speaker);
            let run = db.start_turn(Thread::Channel(second), turn)?;
            let notes = json!(db.room_turn_prompt(second, turn)?).to_string();
            assert_eq!(
                notes.contains("reacted 👎 to your message"),
                expect,
                "{notes}"
            );
            db.end_turn(run, None, End::Completed, "")?;
        }
        assert_eq!(db.react(t, id, "👍", None, true)?["delivery"], "queued");
        assert_eq!(
            db.0.query_row("SELECT bot FROM channel_answer_queue", [], |r| r
                .get::<_, i64>(0))?,
            b
        );
        db.react(t, id, "👍", None, true)?;
        assert!(db.pending_api_threads()?.is_empty());
        Ok(())
    }
}
