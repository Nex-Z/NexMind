use crate::{Workspace, history::Thread};
use chrono::{DateTime, Local};
use rusqlite::{Connection, OpenFlags, Result, Transaction, params};
use std::{
    error::Error,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    let has_time = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('message_order') WHERE name='at_ms')",
        [],
        |r| r.get::<_, bool>(0),
    )?;
    if !has_time {
        tx.execute_batch("ALTER TABLE message_order ADD COLUMN at_ms INTEGER;
            CREATE TRIGGER record_message_time AFTER INSERT ON message_order
            WHEN NEW.at_ms IS NULL BEGIN
            UPDATE message_order SET at_ms=CAST(unixepoch('subsec') * 1000 AS INTEGER) WHERE seq=NEW.seq;
            END;")?;
    }
    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS order_by_time ON message_order(at_ms DESC,seq DESC)",
    )?;
    Ok(())
}

pub struct Transcript {
    thread: Thread,
    title: String,
    bot_name: Option<String>,
    last: i64,
    database: PathBuf,
    reader: Workspace,
    exported: DateTime<Local>,
    live: Option<(String, String)>,
}

impl Workspace {
    pub fn stored_transcript(&self, thread: Thread) -> Result<Option<Transcript>> {
        self.capture(thread, None, None)
    }
    pub fn transcript(
        &self,
        thread: Thread,
        title: String,
        live: Option<(String, String)>,
    ) -> Result<Transcript> {
        self.capture(thread, Some(title), live)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)
    }
    fn capture(
        &self,
        thread: Thread,
        title: Option<String>,
        live: Option<(String, String)>,
    ) -> Result<Option<Transcript>> {
        let database: PathBuf = self.0.path().ok_or(rusqlite::Error::InvalidQuery)?.into();
        let snapshot = Workspace(Connection::open_with_flags(
            &database,
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?);
        snapshot.0.execute_batch("BEGIN")?;
        let Some(name) = snapshot.visible_title(thread)? else {
            return Ok(None);
        };
        let title = title.unwrap_or(name);
        let (table, column, id) = thread.history_storage(true);
        let last = snapshot.0.query_row(
            &format!("SELECT coalesce(max(id),0) FROM {table} WHERE {column}=?"),
            [id],
            |r| r.get(0),
        )?;
        let bot_name = match thread {
            Thread::Bot(id) => Some(snapshot.bot_profile(snapshot.direct_owner(id)?)?.name),
            Thread::Channel(_) => None,
        };
        Ok(Some(Transcript {
            reader: snapshot,
            bot_name,
            thread,
            title,
            last,
            database,
            exported: Local::now(),
            live,
        }))
    }
}

fn label(s: &str) -> String {
    let mut value = String::new();
    for c in s.chars() {
        if "\\`*_[]<>".contains(c) {
            value.push('\\');
        }
        value.push(if c == '\n' || c == '\r' { ' ' } else { c });
    }
    value
}

// Only the last top-level fenced block can swallow the next speaker heading.
fn unfinished_fence(text: &str) -> Option<&str> {
    if !text.contains("```") && !text.contains("~~~") {
        return None;
    }
    let tree = markdown::to_mdast(text, &markdown::ParseOptions::default()).ok()?;
    let markdown::mdast::Node::Code(code) = tree.children()?.last()? else {
        return None;
    };
    let position = code.position.as_ref()?;
    let block = text.get(position.start.offset..position.end.offset)?;
    let mut lines = block.split(['\r', '\n']);
    let opening = lines.next()?;
    let first = opening.trim_start_matches(' ');
    if opening.len() - first.len() > 3 {
        return None;
    }
    let kind = first.chars().next()?;
    if !matches!(kind, '`' | '~') {
        return None;
    }
    let count = first.chars().take_while(|&c| c == kind).count();
    if count < 3 {
        return None;
    }
    let fence = &first[..count];
    if let Some(line) = lines.filter(|line| !line.is_empty()).last() {
        let tail = line.trim_end_matches([' ', '\t']);
        let trimmed = tail.trim_start_matches(' ');
        if tail.len() - trimmed.len() > 3 {
            return Some(fence);
        }
        let tail = trimmed;
        if tail.starts_with(fence) && tail.chars().all(|c| c == kind) {
            return None;
        }
    }
    Some(fence)
}

fn inline_code(option: &str) -> String {
    let width = option.split(|c| c != '`').map(str::len).max().unwrap_or(0) + 1;
    let fence = "`".repeat(width);
    let pad = if option.starts_with([' ', '`']) || option.ends_with([' ', '`']) {
        " "
    } else {
        ""
    };
    format!(
        "{fence}{pad}{}{pad}{fence}",
        option.replace("\r\n", " ").replace(['\r', '\n'], " ")
    )
}

fn export_details(meta: Option<&serde_json::Value>) -> Vec<String> {
    let mut details = Vec::new();
    let Some(meta) = meta else { return details };
    if let Some(items) = meta["attachments"].as_array() {
        for item in items {
            let name = item["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    item["path"]
                        .as_str()
                        .filter(|s| !s.starts_with("data:"))
                        .and_then(|s| s.split(['?', '#']).next())
                })
                .and_then(|s| s.rsplit(['/', '\\']).next())
                .filter(|s| !s.is_empty())
                .unwrap_or("attachment");
            details.push(format!("📎 _Attachment:_ {}", inline_code(name)));
        }
    }
    if meta["kind"] == "activity" {
        let tool = &meta["tool"];
        if let Some(name) = tool["spoken"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or(tool["name"].as_str())
        {
            let icon = if tool["ok"] == false { "❌" } else { "🔧" };
            details.push(format!("> {icon} _Used tool:_ {}", inline_code(name)));
        }
    }
    if meta["kind"] == "screen"
        && (meta["hasImage"] == true || meta["png"].as_str().is_some_and(|s| !s.is_empty()))
    {
        details.push("📷 _Screen capture (image not included in Markdown export)._".to_owned());
    }
    details
}

fn message(
    out: &mut impl Write,
    author: &str,
    at: Option<DateTime<Local>>,
    body: &str,
) -> io::Result<()> {
    write_message(out, author, at, body, None, &[])
}

fn write_message(
    out: &mut impl Write,
    author: &str,
    at: Option<DateTime<Local>>,
    body: &str,
    card: Option<&serde_json::Value>,
    details: &[String],
) -> io::Result<()> {
    write!(out, "\n\n### **{}**", label(author))?;
    if let Some(at) = at {
        write!(out, " _({})_", at.format("%-I:%M %p"))?;
    }
    write!(out, "\n\n{body}")?;
    if let Some(fence) = unfinished_fence(body) {
        if !body.ends_with(['\n', '\r']) {
            writeln!(out)?;
        }
        write!(out, "{fence}")?;
    }
    for (index, detail) in details.iter().enumerate() {
        if index > 0 || !body.trim().is_empty() {
            write!(out, "\n\n")?;
        }
        write!(out, "{detail}")?;
    }
    if let Some(card) = card {
        if !body.trim().is_empty() || !details.is_empty() {
            write!(out, "\n\n")?;
        }
        write!(
            out,
            "> 📋 **{}**",
            label(card["title"].as_str().unwrap_or_default())
        )?;
        if let Some(s) = card["subtitle"].as_str().filter(|s| !s.is_empty()) {
            write!(out, "\n> {}", label(s))?;
        }
        if let Some(values) = card["options"].as_array() {
            let mut options = values.iter().filter_map(|v| v.as_str()).peekable();
            if options.peek().is_some() {
                write!(out, "\n> Options: ")?;
            }
            while let Some(option) = options.next() {
                write!(out, "{}", inline_code(option))?;
                if options.peek().is_some() {
                    write!(out, ", ")?;
                }
            }
        }
        if let Some(answer) = card["answered"].as_str().filter(|s| !s.is_empty()) {
            write!(out, "\n> Selected: **{}**", label(answer))?;
        }
    }
    write!(out, "\n\n---")
}

impl Transcript {
    // The selected leaf fixes this export even if the desktop switches versions before saving.
    fn snapshot_query(&self, query: String) -> String {
        if matches!(self.thread, Thread::Bot(_)) {
            format!(
                "WITH RECURSIVE ancestry(id) AS (SELECT ?2 UNION ALL SELECT e.parent FROM dm_edges e JOIN ancestry a ON e.message=a.id WHERE e.parent IS NOT NULL) {query}"
            )
        } else {
            query
        }
    }
    fn snapshot_filter(&self) -> &'static str {
        match self.thread {
            Thread::Bot(_) => "AND m.id IN (SELECT id FROM ancestry)",
            Thread::Channel(_) => "AND m.id<=?2",
        }
    }
    pub fn download_name(&self, json: bool) -> String {
        let clean: String = self
            .title
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' '))
            .collect();
        let base = if clean.trim().is_empty() {
            "conversation"
        } else {
            clean.trim()
        };
        format!(
            "{}.{}",
            &base[..base.len().min(60)],
            if json { "json" } else { "md" }
        )
    }

    pub fn write_download(
        &self,
        mut out: impl Write,
        json: bool,
    ) -> std::result::Result<(), Box<dyn Error + Send + Sync>> {
        let db = &self.reader.0;
        let (_, _, owner) = self.thread.storage();
        let sql = self.snapshot_query(crate::history::history_sql(
            self.thread,
            false,
            self.snapshot_filter(),
            "ORDER BY m.id",
        ));
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query(params![owner, self.last])?;
        if json {
            write!(
                out,
                "{{\n  \"name\": {},\n  \"threadId\": {},\n  \"messages\": [",
                serde_json::to_string(&self.title)?,
                serde_json::to_string(&self.thread.wire_id())?
            )?;
        } else {
            writeln!(out, "# {}", self.title)?;
        }
        let mut first = true;
        while let Some(row) = rows.next()? {
            let message = crate::history::read_message(row)?;
            if json {
                if !first {
                    write!(out, ",")?;
                }
                write!(out, "\n    ")?;
                serde_json::to_writer(&mut out, &crate::pages::message(db, self.thread, message)?)?;
            } else {
                let who = if message.assistant {
                    message
                        .speaker
                        .as_deref()
                        .or(self.bot_name.as_deref())
                        .unwrap_or(&self.title)
                } else {
                    "User"
                };
                write!(out, "\n**{who}:**\n\n{}", message.text)?;
                if let Some(fence) = unfinished_fence(&message.text) {
                    if !message.text.ends_with(['\n', '\r']) {
                        writeln!(out)?;
                    }
                    write!(out, "{fence}")?;
                }
                writeln!(out)?;
            }
            first = false;
        }
        if json {
            write!(out, "\n  ]\n}}")?;
        }
        out.flush()?;
        Ok(())
    }

    pub fn filename(&self) -> String {
        let slug = self
            .title
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("-")
            .to_ascii_lowercase();
        let slug = slug
            .get(..slug.len().min(120))
            .unwrap_or("")
            .trim_end_matches('-');
        let slug = if slug.is_empty() {
            "conversation"
        } else {
            slug
        };
        format!("{slug}-transcript-{}.md", self.exported.format("%Y-%m-%d"))
    }

    pub fn write_to(
        &self,
        mut out: impl Write,
    ) -> std::result::Result<(), Box<dyn Error + Send + Sync>> {
        let db = &self.reader.0;
        let (_, _, owner) = self.thread.storage();
        let title = match self.thread {
            Thread::Bot(_) => "Thread with",
            Thread::Channel(_) => "Group:",
        };
        writeln!(out, "# {title} {}", label(&self.title))?;
        write!(
            out,
            "_Exported on {}_\n\n---",
            self.exported.format("%B %-d, %Y at %-I:%M %p")
        )?;
        let sql = self.snapshot_query(crate::history::history_sql(
            self.thread,
            false,
            self.snapshot_filter(),
            "ORDER BY m.id",
        ));
        let mut statement = db.prepare(&sql)?;
        let mut rows = statement.query(params![owner, self.last])?;
        let mut empty = true;
        while let Some(row) = rows.next()? {
            let m = crate::history::read_message(row)?;
            let at = m
                .at_ms
                .and_then(DateTime::from_timestamp_millis)
                .map(|d| d.with_timezone(&Local));
            let author = if m.assistant {
                m.speaker
                    .as_deref()
                    .or(self.bot_name.as_deref())
                    .unwrap_or("Assistant")
            } else {
                "User"
            };
            let card = m
                .restored
                .as_ref()
                .and_then(|meta| meta.get("card"))
                .cloned()
                .or_else(|| m.question.as_ref().map(|q| q.wire(&m.text)))
                .or(m.routine_card);
            let (body, mut files) = if m.assistant {
                (std::borrow::Cow::Borrowed(m.text.as_str()), Vec::new())
            } else {
                self.reader
                    .split_transcript_files(self.thread, &m.text, false)?
            };
            files.sort_by_key(|(_, _, image)| !image);
            let mut details: Vec<_> = files
                .into_iter()
                .map(|(_, name, _)| format!("📎 _Attachment:_ {}", inline_code(&name)))
                .collect();
            details.extend(export_details(m.restored.as_ref()));
            details.extend(
                m.mcp_activity
                    .iter()
                    .map(|name| format!("> 🔧 _Used tool:_ {}", inline_code(name))),
            );
            if body.trim().is_empty() && card.is_none() && details.is_empty() {
                continue;
            }
            write_message(&mut out, author, at, &body, card.as_ref(), &details)?;
            empty = false;
        }
        if let Some((author, body)) = &self.live {
            message(&mut out, author, Some(self.exported), body)?;
            empty = false;
        }
        if empty {
            write!(out, "\n\n_No messages in this conversation yet._")?;
        }
        out.flush()?;
        Ok(())
    }

    pub fn save(&self, path: &Path) -> std::result::Result<(), Box<dyn Error + Send + Sync>> {
        atomic_file(&self.database, path, |file| {
            self.write_to(io::BufWriter::new(file))
        })
    }
    pub fn stage_file(self) -> std::result::Result<StagedTranscript, Box<dyn Error + Send + Sync>> {
        use std::io::Seek;
        let mut file = tempfile::tempfile()?;
        self.write_to(io::BufWriter::new(&mut file))?;
        file.rewind()?;
        Ok(StagedTranscript {
            file,
            database: self.database,
        })
    }
}
pub struct StagedTranscript {
    file: std::fs::File,
    database: PathBuf,
}
impl StagedTranscript {
    pub fn save(mut self, path: &Path) -> std::result::Result<(), Box<dyn Error + Send + Sync>> {
        atomic_file(&self.database, path, |file| {
            io::copy(&mut self.file, file)?;
            Ok(())
        })
    }
}
pub(crate) fn atomic_file(
    database: &Path,
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::result::Result<(), Box<dyn Error + Send + Sync>>,
) -> std::result::Result<(), Box<dyn Error + Send + Sync>> {
    let db = database.canonicalize()?;
    let existing = path.canonicalize().ok();
    if let Some(target) = existing
        && ["", "-wal", "-shm", "-journal"].iter().any(|suffix| {
            let mut candidate = db.as_os_str().to_owned();
            candidate.push(suffix);
            Path::new(&candidate) == target
        })
    {
        return Err("无法覆盖正在使用的工作区数据库".into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(
        path.parent()
            .ok_or_else(|| io::Error::other("没有目标目录"))?,
    )?;
    write(tmp.as_file_mut())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::Channel;

    #[test]
    fn full_snapshot_streams_to_file_without_later_rows_or_other_threads()
    -> std::result::Result<(), Box<dyn Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("db.sqlite");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("A")?;
        let room = db.create_channel(&Channel {
            name: "Plan".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![a],
        })?;
        db.send(a, "private")?;
        for n in 0..110 {
            db.send_channel(room, &format!("log-{n:03}"))?;
        }
        db.save_room_reply(room, a, "~~~rs\nlet a=1;")?;
        db.0.execute(
            "INSERT INTO room_questions(message,request,suggestion,answer,state)
             SELECT max(id),'local-question','a`b','yes','answered' FROM channel_messages",
            [],
        )?;
        let export = db.transcript(
            Thread::Channel(room),
            "Plan".into(),
            Some(("A".into(), "still writing".into())),
        )?;
        db.send_channel(room, "future")?;
        assert!(export.filename().starts_with("plan-transcript-"));
        let out = dir.path().join("plan.md");
        export.save(&out)?;
        let s = std::fs::read_to_string(out)?;
        assert!(s.starts_with("# Group: Plan\n"));
        assert!(s.contains("**A** _("));
        assert!(s.contains("let a=1;\n~~~\n\n> 📋 **Your bot has a question**"));
        assert!(s.contains("> Options: ``a`b``\n> Selected: **answer**"));
        assert!(s.contains("still writing"));
        assert!(s.find("log-000") < s.find("log-109"));
        assert_eq!(s.matches("log-").count(), 110);
        assert!(!s.contains("future") && !s.contains("private"));
        assert!(export.save(&path).is_err());
        Ok(())
    }

    #[test]
    fn edited_branch_exports_attachment_names_and_keeps_fenced_examples()
    -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("workspace.db"))?;
        let bot = db.create_bot("Writer")?;
        let thread = Thread::Bot(bot);
        let mut files = Vec::new();
        for name in ["review.txt", "photo.png"] {
            let path = dir.path().join(name);
            std::fs::write(&path, b"fixture")?;
            files.push(db.stage_draft_file(thread, &path)?);
        }
        db.enqueue_file_draft(bot, "first version", None, &files)?;
        assert!(db.dispatch_bot_queue(bot)?);
        let (messages, leaf) = db.prompt_at_leaf(bot)?;
        let body = messages.last().unwrap()["content"].as_str().unwrap();
        let example = "```xml\n<attached-image path=\"/example.png\" />\n```";
        let edited = format!(
            "{}\n\n{example}",
            body.replace("first version", "current version")
        );
        db.edit_bot_text(bot, leaf.unwrap(), &edited)?;
        let export = db.stored_transcript(thread)?.unwrap();
        db.edit_bot_text(bot, leaf.unwrap(), "later version")?;
        let mut bytes = Vec::new();
        export.write_to(&mut bytes)?;
        let result = String::from_utf8(bytes)?;
        assert!(result.contains("current version") && result.contains(example));
        assert!(!result.contains("first version") && !result.contains("later version"));
        assert!(result.contains("📎 _Attachment:_ `photo.png`\n\n📎 _Attachment:_ `review.txt`"));
        assert!(!result.contains("attachments/"));
        Ok(())
    }
    #[test]
    fn restored_media_exports_display_names_and_activity_without_storage_data() {
        let meta = serde_json::json!({"kind":"activity","tool":{"ok":false,"spoken":"Read file"},
            "attachments":[{"path":"https://host/private/image.png?auth=secret"},
            {"path":"data:image/png;base64,secret"},{"name":"a`b","path":"C:/private/data"}]});
        assert_eq!(
            export_details(Some(&meta)),
            [
                "📎 _Attachment:_ `image.png`",
                "📎 _Attachment:_ `attachment`",
                "📎 _Attachment:_ ``a`b``",
                "> ❌ _Used tool:_ `Read file`",
            ]
        );
        let screen = serde_json::json!({"kind":"screen","png":"secret"});
        assert_eq!(
            export_details(Some(&screen)),
            ["📷 _Screen capture (image not included in Markdown export)._"]
        );
    }

    #[test]
    fn only_unfinished_top_level_fences_receive_a_closer() {
        for (body, fence) in [
            ("~~~~md\n~~~", "~~~~"),
            ("文字\n\n```js\nbody", "```"),
            ("~~~\rbody\r", "~~~"),
            ("```\n    ```", "```"),
        ] {
            assert_eq!(unfinished_fence(body), Some(fence), "{body:?}");
        }
        for body in [
            "~~~\rbody\r~~~\r",
            "    ```\n    data",
            "> ```\n> quote",
            "~~~\r\nline\r\n~~~  \r\n",
            "<pre>\n~~~\n</pre>",
        ] {
            assert_eq!(unfinished_fence(body), None, "{body:?}");
        }
    }
}
