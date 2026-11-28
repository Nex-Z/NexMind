use crate::{Workspace, history::Thread};
use rusqlite::{Result, Transaction, params};

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    for table in ["messages", "channel_messages"] {
        let has_column = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?) WHERE name='reply_to')",
            [table],
            |row| row.get::<_, bool>(0),
        )?;
        if !has_column {
            tx.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN reply_to INTEGER REFERENCES {table}(id) ON DELETE SET NULL"
            ))?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Quote {
    pub id: i64,
    pub author: Option<String>,
    pub excerpt: String,
}

pub(crate) fn split_citations(text: &str) -> (std::borrow::Cow<'_, str>, Vec<String>) {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use serde_json::Value;
    use std::sync::LazyLock;
    static MARKER: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"<!--omb-citation-v1:([A-Za-z0-9_-]+)-->").unwrap());
    let mut display = String::new();
    let mut notes = Vec::new();
    let mut cursor = 0;
    for marker in MARKER.captures_iter(text) {
        let span = marker.get(0).unwrap();
        if span.start() < cursor || marker[1].len() > 100_000 {
            continue;
        }
        let Ok(bytes) = URL_SAFE_NO_PAD.decode(&marker[1]) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        let source = &value["source"];
        let bounded = |v: &Value, min, max| {
            v.as_str()
                .is_some_and(|s| (min..=max).contains(&s.encode_utf16().count()))
        };
        let index = |v: &Value| {
            v.as_f64()
                .filter(|n| n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(n))
        };
        if value["kind"] != "citation"
            || value["version"].as_f64() != Some(1.0)
            || !bounded(&value["id"], 1, 200)
            || !bounded(&value["quote"], 1, 12_000)
            || value.get("comment").is_some_and(|v| !bounded(v, 0, 4_000))
            || !value["size"].as_f64().is_some_and(|n| n >= 0.0)
            || !matches!(source["ownerType"].as_str(), Some("bot" | "group"))
            || ["ownerId", "threadId", "messageId"]
                .iter()
                .any(|k| !bounded(&source[*k], 1, 200))
            || ["prefix", "suffix"]
                .iter()
                .any(|k| !bounded(&source[*k], 0, 64))
            || !index(&source["start"])
                .zip(index(&source["end"]))
                .is_some_and(|(a, b)| a <= b)
        {
            continue;
        }
        let quote = value["quote"].as_str().unwrap();
        let comment = value["comment"].as_str().unwrap_or_default();
        let mut fallback = format!("\n> Quoted message:\n> {}", quote.replace('\n', "\n> "));
        if !comment.is_empty() {
            fallback.push_str("\n\nComment:\n");
            fallback.push_str(comment);
        }
        if !text[span.end()..].starts_with(&fallback) {
            continue;
        }
        display.push_str(&text[cursor..span.start()]);
        cursor = span.end() + fallback.len();
        notes.push(if comment.is_empty() {
            quote.to_owned()
        } else {
            format!("{quote} — {comment}")
        });
    }
    if notes.is_empty() {
        return (text.into(), notes);
    }
    display.push_str(&text[cursor..]);
    (display.into(), notes)
}

fn citation_preview(text: &str) -> std::borrow::Cow<'_, str> {
    let (mut display, notes) = split_citations(text);
    for note in notes {
        display.to_mut().push(' ');
        display.to_mut().push_str(&note);
    }
    display
}

pub fn reply_snippet(text: &str, limit: usize) -> String {
    clean_snippet(&citation_preview(text), limit)
}

pub(crate) fn queued_label(text: &str) -> String {
    static TAG: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"<attached-(?:image|file)\s").unwrap());
    let preview = citation_preview(text);
    if matches!(preview, std::borrow::Cow::Owned(_)) || TAG.is_match(text) {
        clean_snippet(&preview, 500)
    } else {
        text.to_owned()
    }
}

fn replace_attachments<'a>(
    text: &'a str,
    image: &'static str,
    file: &'static str,
) -> std::borrow::Cow<'a, str> {
    use regex::{Captures, Regex};
    use std::sync::LazyLock;
    static ATTACHMENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"<attached-(image|file)\s+path="[^"]*"(?:\s+name="[^"]*")?\s*/>"#).unwrap()
    });
    ATTACHMENT.replace_all(
        text,
        |m: &Captures| if &m[1] == "image" { image } else { file },
    )
}

pub(crate) fn model_excerpt(text: &str) -> String {
    excerpt(&replace_attachments(text, "[image]", "[file]"), 900)
}

fn clean_snippet(text: &str, limit: usize) -> String {
    use regex::Regex;
    use std::sync::LazyLock;
    static FORMATTING: LazyLock<[(Regex, &str); 5]> = LazyLock::new(|| {
        [
            (Regex::new(r"\[([^\]\n]+)\]\([^)\s]+\)").unwrap(), "$1"),
            (Regex::new(r"\*\*(\S(?:[^\n]*?\S)?)\*\*").unwrap(), "$1"),
            (Regex::new(r"__(\S(?:[^\n]*?\S)?)__").unwrap(), "$1"),
            (Regex::new(r"`([^`\n]+)`").unwrap(), "$1"),
            (Regex::new(r"(?m)^\s{0,3}(?:#{1,6}|>)\s+").unwrap(), ""),
        ]
    });
    let mut clean = replace_attachments(text, "[图片]", "[文件]");
    for (pattern, replacement) in FORMATTING.iter() {
        if let std::borrow::Cow::Owned(updated) = pattern.replace_all(&clean, *replacement) {
            clean = updated.into();
        }
    }
    excerpt(&clean, limit)
}

pub fn excerpt(text: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for word in text.split_whitespace() {
        for ch in (!out.is_empty())
            .then_some(' ')
            .into_iter()
            .chain(word.chars())
        {
            used += ch.len_utf16();
            if used > limit {
                while out.encode_utf16().count() >= limit && !out.is_empty() {
                    out.pop();
                }
                out.truncate(out.trim_end().len());
                out.push('…');
                return out;
            }
            out.push(ch);
        }
    }
    out
}

impl Workspace {
    pub fn send_text(&self, thread: Thread, text: &str, target: Option<i64>) -> Result<()> {
        insert_text(&self.0, thread, text, target)
    }
}

pub(crate) fn insert_text(
    conn: &rusqlite::Connection,
    thread: Thread,
    text: &str,
    target: Option<i64>,
) -> Result<()> {
    let (_, _, owner) = thread.storage();
    if let Thread::Bot(id) = thread {
        let count=conn.execute("INSERT INTO messages(bot,task,body,reply_to) SELECT bot,CASE WHEN id<0 THEN id END,?2,?3 FROM direct_threads WHERE id=?1 AND (?3 IS NULL OR EXISTS(SELECT 1 FROM direct_messages WHERE bot=?1 AND id=?3))",params![id,text,target])?;
        return if count == 1 {
            Ok(())
        } else {
            Err(rusqlite::Error::QueryReturnedNoRows)
        };
    }
    let count = conn.execute(
        "INSERT INTO channel_messages(channel,task,body,reply_to)
         SELECT room,CASE WHEN id<0 THEN id END,?2,?3 FROM room_threads WHERE id=?1 AND
         (?3 IS NULL OR EXISTS(SELECT 1 FROM room_messages WHERE channel=?1 AND id=?3))",
        params![owner, text, target],
    )?;
    if count == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{channel::Channel, room::Policy};

    #[test]
    fn citation_preview_requires_matching_fallback_and_valid_source() {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        let mut note = serde_json::json!({"kind":"citation","version":1,"id":"c1","quote":"一\n二","comment":"why?","size":10,
            "source":{"ownerType":"bot","ownerId":"bot","threadId":"dm","messageId":"msg","start":0,"end":3,"prefix":"","suffix":""}});
        let wire = |v: &serde_json::Value| {
            format!(
                "<!--omb-citation-v1:{}-->\n> Quoted message:\n> 一\n> 二\n\nComment:\nwhy?",
                URL_SAFE_NO_PAD.encode(v.to_string())
            )
        };
        let valid = wire(&note);
        assert_eq!(
            reply_snippet(&format!("before {valid} after"), 160),
            "before after 一 二 — why?"
        );
        let changed = valid.replace("> 二", "> 三");
        assert_eq!(citation_preview(&changed), changed);
        note["source"]["end"] = serde_json::json!(-1);
        let invalid = wire(&note);
        assert_eq!(citation_preview(&invalid), invalid);
    }
    #[test]
    fn reply_preview_collapses_markup_and_attachment_paths_before_truncation() {
        let body = "## Plan\nOnly **reply** and `copy`, see [the PR](https://example.com/pr)\n<attached-image path=\"/private/photo.png\" name=\"photo.png\" /> <attached-file path=\"/private/file\" />";
        assert_eq!(
            reply_snippet(body, 160),
            "Plan Only reply and copy, see the PR [图片] [文件]"
        );
        assert_eq!(
            reply_snippet("2 * 3 and snake_case", 160),
            "2 * 3 and snake_case"
        );
        assert_eq!(
            reply_snippet("<attached-image path=\"/private/long\" /> abc", 5),
            "[图片]…"
        );
    }

    #[test]
    fn imported_quote_names_the_recorded_speaker_after_restart() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("messages.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        db.save_reply(bot, "Archived answer")?;
        let target = db.active_direct_leaf(bot)?.unwrap();
        db.0.execute(
            "INSERT INTO restored_messages(dm,assistant,record,metadata) VALUES(?,1,0,?)",
            params![target, r#"{"from":{"name":"Scout"}}"#],
        )?;
        db.send_text(Thread::Bot(bot), "Clarify", Some(target))?;
        drop(db);
        let db = Workspace::open(&path)?;
        let page = db.history(Thread::Bot(bot), None)?;
        assert_eq!(page.messages[0].speaker.as_deref(), Some("Scout"));
        let reply = page.messages.last().unwrap();
        assert_eq!(
            reply.quote.as_ref().unwrap().author.as_deref(),
            Some("Scout")
        );
        assert!(reply.model_text(true).contains("earlier message by Scout"));
        Ok(())
    }

    #[test]
    fn quotes_survive_reopen_and_cross_thread_targets_are_rejected() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("messages.db");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("Writer")?;
        let b = db.create_bot("Reader")?;
        let room = db.create_channel(&Channel {
            name: "Desk".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![a, b],
        })?;
        db.save_reply(
            a,
            "The word is **IVORY**. <attached-image path=\"attachments/private.png\" />",
        )?;
        db.save_room_reply(
            room,
            b,
            "The word is **JADE**. <attached-image path=\"attachments/private.png\" />",
        )?;
        for i in 0..55 {
            db.send(a, &i.to_string())?;
            db.send_channel(room, &i.to_string())?;
        }
        assert!(db.send_text(Thread::Bot(b), "wrong", Some(1)).is_err());
        assert!(db.recent(b)?.is_empty());
        db.send_text(Thread::Bot(a), "Repeat it", Some(1))?;
        db.send_text(Thread::Channel(room), "Repeat it", Some(1))?;
        drop(db);
        let db = Workspace::open(&path)?;
        for (thread, name, word) in [
            (Thread::Bot(a), "Writer", "IVORY"),
            (Thread::Channel(room), "Reader", "JADE"),
        ] {
            let page = db.history(thread, None)?;
            let last = page.messages.last().unwrap();
            assert_eq!(last.text, "Repeat it");
            let quote = last.quote.as_ref().unwrap();
            assert_eq!(quote.id, 1);
            assert_eq!(quote.author.as_deref(), Some(name));
            assert_eq!(quote.excerpt, format!("The word is {word}. [图片]"));
            let (older, index) = db.around(thread, quote.id)?;
            assert!(older.messages[index].text.contains(word));
            let prompt = match thread {
                Thread::Bot(id) => db.prompt(id)?,
                Thread::Channel(id) => db.room_prompt(id, a)?,
            };
            assert!(
                prompt.last().unwrap()["content"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("The word is **{word}**. [image]"))
            );
        }
        Ok(())
    }

    #[test]
    fn quoted_member_routes_auto_after_mentions_and_before_fallback() -> Result<()> {
        let mut db = Workspace::open(std::path::Path::new(":memory:"))?;
        let a = db.create_bot("A")?;
        let b = db.create_bot("B")?;
        let room = db.create_channel(&Channel {
            name: "Work".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![a, b],
        })?;
        db.save_room_reply(room, b, "hello")?;
        db.update_channel(room, "", "", &[a, b], Policy::Auto(Some(a)))?;
        let who =
            |db: &Workspace, text: &str| db.room_reply_round(room, text, Some(1)).unwrap()[0].bot;
        assert_eq!(who(&db, "thanks"), b);
        assert_eq!(who(&db, "@A thanks"), a);
        db.update_channel(room, "", "", &[a, b], Policy::Member(a))?;
        assert_eq!(who(&db, "thanks"), a);
        db.update_channel(room, "", "", &[a], Policy::Auto(Some(a)))?;
        assert_eq!(who(&db, "thanks"), a);
        Ok(())
    }
}
