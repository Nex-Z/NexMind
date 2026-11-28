use crate::{Workspace, history::Thread};
use rusqlite::{Connection, OpenFlags, Result, params};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path, sync::LazyLock};

#[derive(Clone, Debug)]
pub struct FirstLine {
    pub text: String,
    pub clipped: bool,
    pub bot: Option<i64>,
    pub at: i64,
}
impl FirstLine {
    pub fn preview(&self) -> String {
        let mut text = self.text.clone();
        if self.bot.is_some() && text.contains('<') {
            static BLOCK: LazyLock<regex::Regex> = LazyLock::new(|| {
                regex::Regex::new(concat!(
                    r"(?ims)(?:^(?:The following is a|Notice: This is a)\s*)?(?:(?:The following is a|Notice: This is a)\s*<SYSTEM_(?:MESSAGE|NOTIFICATION)>[^\n]*\n*)?",
                    r"<SYSTEM_(?:MESSAGE|NOTIFICATION)>.*?(?:</SYSTEM_(?:MESSAGE|NOTIFICATION)>|\z)"
                )).unwrap()
            });
            static ORPHAN: LazyLock<regex::Regex> = LazyLock::new(|| {
                regex::Regex::new(r"(?i)</SYSTEM_(?:MESSAGE|NOTIFICATION)>").unwrap()
            });
            let cleaned = BLOCK.replace_all(&text, "");
            text = ORPHAN.replace_all(&cleaned, "").into_owned();
        } else if self.bot.is_none() {
            if text.contains("<!--omb-citation-v1:") {
                text = crate::replies::split_citations(&text).0.into_owned();
            }
            if text.contains("<attached-") {
                let ranges: Vec<_> = crate::attachment_drafts::attachment_lines(&text)
                    .into_iter()
                    .map(|(_, _, range)| range)
                    .collect();
                for range in ranges.into_iter().rev() {
                    text.replace_range(range, "");
                }
            }
        }
        let text = text.trim();
        if text.is_empty() {
            "附件".into()
        } else if self.clipped {
            format!("{text}…")
        } else {
            text.to_owned()
        }
    }
}
#[derive(Clone, Debug)]
pub struct Summary {
    pub id: i64,
    pub first: Option<FirstLine>,
    pub replies: usize,
    pub last_reply_at: Option<i64>,
    pub repliers: Vec<Option<i64>>,
}
fn speaker(bot: Option<i64>) -> Value {
    match bot {
        Some(id) => json!({"botId":id.to_string()}),
        None => json!({"person":{}}),
    }
}
impl Summary {
    pub fn wire(&self) -> Value {
        let first = self.first.as_ref().map(|f| {
            let mut item = json!({"text":f.text,"speaker":speaker(f.bot),"at":f.at});
            if f.clipped {
                item["clipped"] = json!(true);
            }
            item
        });
        json!({"threadId":Thread::Channel(self.id).wire_id(),"first":first,"replies":self.replies,
            "lastReplyAt":self.last_reply_at,"repliers":self.repliers.iter().map(|s|speaker(*s)).collect::<Vec<_>>()})
    }
}
fn first_line(text: String, bot: Option<i64>, at: i64) -> FirstLine {
    let mut units = 0;
    for (i, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > 400 {
            let mut text = text;
            text.truncate(i);
            return FirstLine {
                text,
                clipped: true,
                bot,
                at,
            };
        }
    }
    FirstLine {
        text,
        clipped: false,
        bot,
        at,
    }
}
/// Read all summaries in one WAL snapshot. Only the first 401 scalars of each
/// opening line enter Rust. Counting replies never reads their bodies.
pub fn read(path: &Path, room: i64, archived: bool) -> Result<Vec<Summary>> {
    let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tx = db.transaction()?;
    tx.query_row("SELECT id FROM channels WHERE id=?", [room], |_| Ok(()))?;
    let mut result = Vec::new();
    let mut index = HashMap::new();
    {
        let mut stmt=tx.prepare("SELECT t.id,m.id,substr(m.body,1,401),s.bot,coalesce(o.at_ms,0)
            FROM room_threads t LEFT JOIN channel_messages m ON m.id=(SELECT id FROM room_messages WHERE channel=t.id ORDER BY id LIMIT 1)
            LEFT JOIN channel_speakers s ON s.message=m.id LEFT JOIN message_order o ON o.room=m.id
            WHERE t.room=?1 AND (?2 OR t.archived IS NULL) ORDER BY coalesce(o.at_ms,0),t.created,t.id DESC")?;
        let mut rows = stmt.query(params![room, archived])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let first = if r.get::<_, Option<i64>>(1)?.is_some() {
                Some(first_line(r.get(2)?, r.get(3)?, r.get(4)?))
            } else {
                None
            };
            index.insert(id, result.len());
            result.push(Summary {
                id,
                first,
                replies: 0,
                last_reply_at: None,
                repliers: Vec::new(),
            });
        }
    }
    {
        let mut stmt=tx.prepare("WITH firsts AS MATERIALIZED (
            SELECT t.id,(SELECT id FROM room_messages WHERE channel=t.id ORDER BY id LIMIT 1) AS first
            FROM room_threads t WHERE t.room=?1 AND (?2 OR t.archived IS NULL))
            SELECT f.id,s.bot,count(*),max(coalesce(o.at_ms,0)) FROM firsts f JOIN room_messages m ON m.channel=f.id AND m.id>f.first
            LEFT JOIN channel_speakers s ON s.message=m.id LEFT JOIN message_order o ON o.room=m.id
            GROUP BY f.id,s.bot ORDER BY f.id,max(m.id) DESC")?;
        let mut rows = stmt.query(params![room, archived])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let summary = &mut result[index[&id]];
            summary.replies += r.get::<_, usize>(2)?;
            let last: i64 = r.get(3)?;
            summary.last_reply_at = Some(summary.last_reply_at.map_or(last, |old| old.max(last)));
            if summary.repliers.len() < 5 {
                summary.repliers.push(r.get(1)?);
            }
        }
    }
    tx.commit()?;
    Ok(result)
}
impl Workspace {
    pub fn start_feed_discussion(
        &self,
        room: i64,
        text: &str,
        scope: Option<&str>,
    ) -> std::result::Result<(i64, crate::decider::Plan), String> {
        self.start_feed_with_connection(room, text, scope, true)
    }

    pub fn start_feed_with_connection(
        &self,
        room: i64,
        text: &str,
        scope: Option<&str>,
        http_ready: bool,
    ) -> std::result::Result<(i64, crate::decider::Plan), String> {
        let tx =
            rusqlite::Transaction::new_unchecked(&self.0, rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| e.to_string())?;
        let id =
            crate::room_threads::insert_room_thread(&tx, room, &crate::tasks::first_title(text))
                .map_err(|e| e.to_string())?;
        crate::holds::apply_message_holds(&tx, room, text, &[]).map_err(|e| e.to_string())?;
        let plan = self.plan_round(id, text, None, &[], scope)?;
        if !http_ready {
            if plan.decision.is_some() {
                return Err("请先恢复频道决策模型的连接".into());
            }
            for turn in &plan.turns {
                if self
                    .local_cli_scope(turn.bot)
                    .map_err(|e| e.to_string())?
                    .is_none()
                {
                    return Err("请先在工作区的模型连接中恢复凭据".into());
                }
            }
        }
        crate::replies::insert_text(&tx, Thread::Channel(id), text, None)
            .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM room_feed_drafts WHERE room=? AND body=?",
            params![room, text],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((id, plan))
    }
    pub fn feed_draft(&self, room: i64) -> Result<String> {
        self.0.query_row("SELECT coalesce(d.body,'') FROM channels c LEFT JOIN room_feed_drafts d ON d.room=c.id WHERE c.id=?",[room],|r|r.get(0))
    }
    pub fn set_feed_draft(&self, room: i64, body: &str) -> Result<()> {
        if body.is_empty() {
            self.0
                .execute("DELETE FROM room_feed_drafts WHERE room=?", [room])?;
        } else {
            self.0.execute("INSERT INTO room_feed_drafts(room,body) VALUES(?,?) ON CONFLICT(room) DO UPDATE SET body=excluded.body",params![room,body])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{channel::Channel, room_threads::RoomThreadPatch};
    #[test]
    fn citation_previews_match_reference_at_utf16_boundary() {
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../tests/fixtures/feed-citation-boundaries.json"
        ))
        .unwrap();
        for case in cases {
            let body = case["text"].as_str().unwrap();
            let first = first_line(body.to_owned(), None, 0);
            assert_eq!(first.text.encode_utf16().count(), 400);
            assert_eq!(
                first.preview(),
                case["preview"].as_str().unwrap(),
                "{}",
                case["name"]
            );
        }
    }
    #[test]
    fn preview_filters_runtime_notifications_only_for_bot_messages() {
        let text = "Before\nNotice: This is a <SYSTEM_MESSAGE> dispatch\n<system_notification>internal\nnotice</system_notification>After</SYSTEM_MESSAGE>";
        assert_eq!(
            first_line(text.into(), Some(7), 0).preview(),
            "Before\nAfter"
        );
        assert_eq!(first_line(text.into(), None, 0).preview(), text);
        let truncated = format!("Visible <SYSTEM_MESSAGE>{}", "x".repeat(500));
        assert_eq!(first_line(truncated, Some(7), 0).preview(), "Visible…");
        assert_eq!(
            first_line("<SYSTEM_MESSAGE>unfinished".into(), Some(7), 0).preview(),
            "附件"
        );
    }
    #[test]
    fn previews_hide_file_metadata_but_preserve_code_examples() {
        let tag = r#"<attached-image path="attachments/a.png" />"#;
        let preview = |s: &str| first_line(s.into(), None, 0).preview();
        assert_eq!(preview(tag), "附件");
        assert_eq!(preview(&format!("  Caption\n\n{tag}")), "Caption");
        let example = format!("```\n{tag}\n```");
        assert_eq!(preview(&example), example);
        let long = "🐱".repeat(201);
        assert_eq!(
            first_line(long, None, 0).preview(),
            format!("{}…", "🐱".repeat(200))
        );
    }
    #[test]
    fn feed_counts_lines_distinct_repliers_and_starts_without_switching()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("feed.db");
        let mut db = Workspace::open(&path)?;
        let members = (0..7)
            .map(|i| db.create_bot(&format!("Member {i}")))
            .collect::<Result<Vec<_>>>()?;
        let room = db.create_channel(&Channel {
            name: "Feed".into(),
            instructions: String::new(),
            folder: String::new(),
            members: members.clone(),
        })?;
        let opening = "📌".repeat(201);
        db.set_feed_draft(room, &opening)?;
        let (thread, plan) = db.start_feed_discussion(room, &opening, None)?;
        assert!(!plan.turns.is_empty());
        assert_eq!(db.feed_draft(room)?, "");
        assert_eq!(
            db.room_settings(room)?["threadId"],
            Thread::Channel(room).wire_id()
        );
        for &bot in &members {
            db.save_room_reply(thread, bot, "a reply")?;
        }
        db.send_channel(thread, "a second question")?;
        db.save_room_reply(thread, members[0], "one more")?;
        let all = read(&path, room, false)?;
        let blank = all.iter().find(|s| s.id == room).unwrap().wire();
        assert!(blank["first"].is_null() && blank["lastReplyAt"].is_null());
        let row = all.iter().find(|s| s.id == thread).unwrap().wire();
        assert_eq!(row["first"]["text"], "📌".repeat(200));
        assert_eq!(row["first"]["clipped"], true);
        assert_eq!(row["first"]["speaker"], json!({"person":{}}));
        assert_eq!(row["replies"], 9);
        assert_eq!(row["repliers"].as_array().unwrap().len(), 5);
        assert_eq!(row["repliers"][0], speaker(Some(members[0])));
        assert_eq!(row["repliers"][1], speaker(None));
        assert_eq!(row["repliers"][2], speaker(Some(members[6])));
        assert!(row["lastReplyAt"].is_i64());
        db.patch_room_thread(
            room,
            thread,
            RoomThreadPatch {
                archived: Some(Some(0.)),
                ..Default::default()
            },
        )?;
        assert_eq!(read(&path, room, false)?.len(), 1);
        assert_eq!(read(&path, room, true)?.len(), 2);
        db.set_feed_draft(room, "unsent")?;
        assert!(db.start_feed_discussion(room, "   ", None).is_err());
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.feed_draft(room)?, "unsent");
        assert_eq!(db.room_threads()?.len(), 2);
        Ok(())
    }
}
