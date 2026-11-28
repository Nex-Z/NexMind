use crate::{Workspace, history::Thread};
use rusqlite::{Connection, OpenFlags, Result, Transaction};
use std::path::PathBuf;

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='message_order')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    tx.execute_batch("CREATE TABLE message_order(seq INTEGER PRIMARY KEY, dm INTEGER UNIQUE REFERENCES messages(id) ON DELETE CASCADE, room INTEGER UNIQUE REFERENCES channel_messages(id) ON DELETE CASCADE,CHECK((dm IS NULL)!=(room IS NULL)));
        INSERT INTO message_order(dm,room) SELECT dm,room FROM (SELECT id AS n,id AS dm,NULL AS room FROM messages UNION ALL SELECT id,NULL,id FROM channel_messages) ORDER BY n,room IS NOT NULL;
        CREATE TRIGGER order_dm AFTER INSERT ON messages BEGIN INSERT INTO message_order(dm) VALUES(NEW.id); END;
        CREATE TRIGGER order_room AFTER INSERT ON channel_messages BEGIN INSERT INTO message_order(room) VALUES(NEW.id); END;")
}

pub struct Hit {
    pub thread: Thread,
    pub message: i64,
    pub name: String,
    pub task: Option<String>,
    pub snippet: String,
    pub matched: std::ops::Range<usize>,
    pub on_active_path: bool,
    /// UTF-8 byte range in the displayed excerpt.
    pub snippet_match: std::ops::Range<usize>,
    pub at: Option<i64>,
    assistant: bool,
    pub speaker: Option<String>,
}

impl Workspace {
    pub fn wire_search_hits(
        &self,
        scope: Option<Thread>,
        hits: Vec<Hit>,
    ) -> Result<Option<serde_json::Value>> {
        use serde_json::json;
        use std::collections::{BTreeMap, btree_map::Entry};
        let tx = self.0.unchecked_transaction()?;
        let mut names = BTreeMap::new();
        if let Some(thread) = scope {
            let Some(name) = self.visible_title(thread)? else {
                return Ok(None);
            };
            names.insert(thread, Some(name));
        }
        let mut rows = Vec::new();
        for h in hits {
            let entry = match names.entry(h.thread) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => e.insert(self.visible_title(h.thread)?),
            };
            if entry.is_none() {
                continue;
            }
            let start = h.snippet[..h.snippet_match.start].encode_utf16().count();
            let length = h.snippet[h.snippet_match.clone()].encode_utf16().count();
            let mut row = json!({"threadId":h.thread.wire_id(),"messageId":h.thread.message_id(self.public_message_number(h.thread,h.message)?),
                "name":h.name,"kind":"text","role":if h.assistant{"bot"}else{"user"},"onActivePath":self.on_active_path(h.thread,h.message)?,
                "snippet":h.snippet,"matchStart":start,"matchLength":length});
            if let Some(task) = h.task {
                row["task"] = json!(task);
            }
            if let Some(at) = h.at {
                row["at"] = json!(at);
            }
            if let Some(speaker) = h.speaker {
                row["from"] = json!(speaker);
            }
            match h.thread {
                Thread::Bot(id) => row["botId"] = json!(self.direct_owner(id)?.to_string()),
                Thread::Channel(id) => row["groupId"] = json!(self.room_owner(id)?.to_string()),
            }
            rows.push(row);
        }
        tx.commit()?;
        Ok(Some(json!({"hits":rows})))
    }

    pub fn search_path(&self) -> Option<PathBuf> {
        self.0.path().map(PathBuf::from)
    }
}

pub fn search(path: PathBuf, query: &str, canceled: impl Fn() -> bool) -> Result<Vec<Hit>> {
    scoped_search(path, query, None, 40, canceled)
}

pub(crate) fn match_span(text: &str, folded_needle: &str) -> Option<std::ops::Range<usize>> {
    let lower = text.to_lowercase();
    let pos = lower.find(folded_needle)?;
    if text.is_ascii() {
        return Some(pos..pos + folded_needle.len());
    }
    let mut folded = 0;
    let mut start = None;
    for (index, ch) in text.char_indices() {
        folded += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        if start.is_none() && pos < folded {
            start = Some(index);
        }
        if folded >= pos + folded_needle.len() {
            return Some(start?..index + ch.len_utf8());
        }
    }
    None
}

// Keep excerpts on scalar boundaries when the reference's UTF-16 window cuts a surrogate pair.
fn utf16_context(chars: impl Iterator<Item = (usize, char)>, limit: usize) -> Option<usize> {
    let mut count = 0;
    for (index, ch) in chars {
        count += ch.len_utf16();
        if count >= limit {
            return Some(index);
        }
    }
    None
}

pub fn scoped_search(
    path: PathBuf,
    query: &str,
    scope: Option<Thread>,
    limit: usize,
    canceled: impl Fn() -> bool,
) -> Result<Vec<Hit>> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(vec![]);
    }
    let snippet_needle = needle.split_whitespace().collect::<Vec<_>>().join(" ");
    let db = Workspace(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?);
    let (sql,value)=match scope {
        Some(Thread::Bot(id))=>("SELECT m.bot,NULL,m.id,b.bot_name,m.body,o.at_ms,a.message IS NOT NULL,NULL,t.title FROM direct_messages m JOIN visible_direct_threads b ON b.id=m.bot JOIN direct_threads t ON t.id=m.bot LEFT JOIN message_order o ON o.dm=m.id LEFT JOIN assistant_messages a ON a.message=m.id WHERE m.bot=? ORDER BY o.at_ms DESC,m.id DESC",Some(id)),
        Some(Thread::Channel(id))=>("SELECT NULL,m.channel,m.id,c.name,m.body,o.at_ms,a.message IS NOT NULL,a.name,t.title FROM room_messages m JOIN named_room_threads g ON g.id=m.channel JOIN room_threads t ON t.id=m.channel JOIN channels c ON c.id=t.room LEFT JOIN message_order o ON o.room=m.id LEFT JOIN channel_speakers a ON a.message=m.id WHERE m.channel=? ORDER BY o.at_ms DESC,m.id DESC",Some(id)),
        None=>("SELECT m.bot,c.channel,coalesce(m.id,c.id),coalesce(b.bot_name,ch.name),coalesce(m.body,c.body),o.at_ms,(a.message IS NOT NULL OR s.message IS NOT NULL),s.name,coalesce(dt.title,rt.title)
        FROM message_order o LEFT JOIN direct_messages m ON m.id=o.dm LEFT JOIN visible_direct_threads b ON b.id=m.bot LEFT JOIN assistant_messages a ON a.message=o.dm
        LEFT JOIN room_messages c ON c.id=o.room LEFT JOIN named_room_threads g ON g.id=c.channel LEFT JOIN channel_speakers s ON s.message=o.room
        LEFT JOIN direct_threads dt ON dt.id=b.id LEFT JOIN room_threads rt ON rt.id=g.id LEFT JOIN channels ch ON ch.id=rt.room
        WHERE b.id IS NOT NULL OR g.id IS NOT NULL ORDER BY o.at_ms DESC,o.seq DESC",None),
    };
    let mut statement = db.0.prepare(sql)?;
    let mut rows = statement.query(rusqlite::params_from_iter(value))?;
    let mut hits = vec![];
    while !canceled() && hits.len() < limit.min(100) {
        let Some(row) = rows.next()? else { break };
        let body: String = row.get(4)?;
        let Some(matched) = match_span(&body, &needle) else {
            continue;
        };
        let start = utf16_context(body[..matched.start].char_indices().rev(), 60).unwrap_or(0);
        let stop = utf16_context(
            body[matched.end..]
                .char_indices()
                .map(|(i, c)| (i + c.len_utf8(), c)),
            90,
        )
        .map_or(body.len(), |next| matched.end + next);
        let mut snippet = body[start..stop]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if start > 0 {
            snippet.insert(0, '…');
        }
        if stop < body.len() {
            snippet.push('…');
        }
        let thread = match row.get::<_, Option<i64>>(0)? {
            Some(id) => Thread::Bot(id),
            None => Thread::Channel(row.get(1)?),
        };
        let snippet_match = match_span(&snippet, &snippet_needle).unwrap_or(0..0);
        let message = row.get(2)?;
        hits.push(Hit {
            thread,
            message,
            on_active_path: db.on_active_path(thread, message)?,
            name: row.get(3)?,
            task: row.get(8)?,
            snippet,
            matched,
            snippet_match,
            at: row.get(5)?,
            assistant: row.get(6)?,
            speaker: row.get(7)?,
        });
    }
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::Channel;

    #[test]
    fn sidebar_limit_keeps_latest_matches_when_timestamps_tie() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("limit.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let channel = db.create_channel(&Channel {
            name: "Work".into(),
            members: vec![bot],
            instructions: String::new(),
            folder: String::new(),
        })?;
        for index in 1..=45 {
            let text = format!("Report {index:02}");
            if index % 2 == 0 {
                db.send_channel(channel, &text)?;
            } else {
                db.send(bot, &text)?;
            }
        }
        db.0.execute("UPDATE message_order SET at_ms=1750000000000", [])?;
        let matches = search(path, "report", || false)?;
        let excerpts: Vec<_> = matches.into_iter().map(|hit| hit.snippet).collect();
        assert_eq!(
            excerpts,
            (6..=45)
                .rev()
                .map(|n| format!("Report {n:02}"))
                .collect::<Vec<_>>()
        );
        Ok(())
    }

    #[test]
    fn search_preserves_literal_unicode_and_cross_thread_order() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let room = db.create_channel(&Channel {
            name: "Work".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![bot],
        })?;
        let marker = "École İ %_\\";
        db.send(bot, &format!("{} {marker}", "前".repeat(120)))?;
        db.send_channel(room, marker)?;
        db.send(bot, "École i decoy")?;
        let hits = search(path.clone(), "école i\u{307} %_\\", || false)?;
        assert_eq!(hits.len(), 2);
        assert!(hits[0].thread == Thread::Channel(room));
        assert!(hits[1].thread == Thread::Bot(bot));
        assert!(hits[1].snippet.starts_with('…'));
        assert!(hits[1].snippet.ends_with(marker));
        assert_eq!(&hits[1].snippet[hits[1].snippet_match.clone()], marker);
        db.send(bot, &format!("{}🪴  摘要 🐾", "前".repeat(80)))?;
        let emoji = search(path.clone(), "摘要 🐾", || false)?;
        let hit = &emoji[0];
        assert!(hit.snippet.starts_with('…'));
        assert_eq!(&hit.snippet[hit.snippet_match.clone()], "摘要 🐾");
        let offset = hit.snippet[..hit.snippet_match.start]
            .encode_utf16()
            .count();
        let wire = db.wire_search_hits(None, emoji)?.unwrap();
        assert_eq!(wire["hits"][0]["matchStart"], offset);
        assert_eq!(wire["hits"][0]["matchLength"], 5);
        db.save_room_reply(room, bot, "Review complete")?;
        let replies = search(path.clone(), "Review complete", || false)?;
        assert_eq!(replies[0].speaker.as_deref(), Some("Writer"));
        assert_eq!(replies[0].name, "Work");
        assert!(replies[0].at.is_some());
        let task = db.create_task(bot, "Proofread", false)?;
        db.send_text(Thread::Bot(task), "same paragraph", None)?;
        db.send(bot, "same paragraph")?;
        let result = db
            .wire_search_hits(None, search(path.clone(), "same paragraph", || false)?)?
            .unwrap();
        let rows = result["hits"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row["name"] == "Writer"));
        assert!(rows.iter().any(|row| row["task"] == "Proofread"));
        assert!(rows.iter().any(|row| row.get("task").is_none()));
        let draft = db.create_room_thread(room, "Draft", false)?;
        let publish = db.create_room_thread(room, "Publish", false)?;
        for thread in [draft, publish] {
            db.save_room_reply(thread, bot, "Review the paragraph")?;
        }
        for (scope, count) in [(None, 2), (Some(Thread::Channel(publish)), 1)] {
            let hits = scoped_search(path.clone(), "Review the paragraph", scope, 40, || false)?;
            let wire = db.wire_search_hits(scope, hits)?.unwrap();
            let rows = wire["hits"].as_array().unwrap();
            assert_eq!(rows.len(), count);
            assert!(
                rows.iter()
                    .all(|r| r["name"] == "Work" && r["from"] == "Writer")
            );
            assert!(
                rows.iter().any(|r| r["task"] == "Publish"
                    && r["threadId"] == Thread::Channel(publish).wire_id())
            );
        }
        let private = scoped_search(path.clone(), "école", Some(Thread::Bot(bot)), 1, || false)?;
        assert_eq!(private.len(), 1);
        assert_eq!(private[0].snippet, "École i decoy");
        assert_eq!(
            scoped_search(
                path.clone(),
                "école",
                Some(Thread::Channel(room)),
                100,
                || false
            )?
            .len(),
            1
        );
        assert!(search(path, "école", || true)?.is_empty());
        Ok(())
    }

    #[test]
    fn located_window_fills_both_edges_and_rejects_wrong_thread() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.db");
        let db = Workspace::open(&path)?;
        let a = db.create_bot("A")?;
        let b = db.create_bot("B")?;
        for i in 1..=120 {
            db.send(a, &i.to_string())?;
        }
        for (id, expected_index, start, end) in
            [(1, 0, 1, 50), (65, 24, 41, 90), (120, 49, 71, 120)]
        {
            let (page, index) = db.around(Thread::Bot(a), id)?;
            assert_eq!(index, expected_index);
            assert_eq!(page.messages.first().unwrap().id, start);
            assert_eq!(page.messages.last().unwrap().id, end);
        }
        assert!(db.around(Thread::Bot(b), 65).is_err());
        Ok(())
    }
}
