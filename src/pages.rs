use crate::{
    Workspace,
    history::{Thread, TranscriptMessage},
};
use rusqlite::{OptionalExtension, Result, params};
use serde_json::{Value, json};

impl Thread {
    pub fn wire_id(self) -> String {
        match self {
            Self::Bot(id) if id < 0 => format!("task-{}", id.unsigned_abs()),
            Self::Bot(id) => format!("bot-{id}"),
            Self::Channel(id) if id < 0 => format!("roomtask-{}", id.unsigned_abs()),
            Self::Channel(id) => format!("channel-{id}"),
        }
    }
    pub fn from_wire(value: &str) -> Option<Self> {
        let (kind, num) = value.split_once('-')?;
        let id = num.parse::<i64>().ok().filter(|id| *id > 0)?;
        match kind {
            "task" => Some(Self::Bot(-id)),
            "bot" => Some(Self::Bot(id)),
            "roomtask" => Some(Self::Channel(-id)),
            "channel" => Some(Self::Channel(id)),
            _ => None,
        }
    }
    fn prefix(self) -> &'static str {
        match self {
            Self::Bot(_) => "dm-",
            Self::Channel(_) => "room-",
        }
    }
    pub(crate) fn message_id(self, id: i64) -> String {
        format!("{}{id}", self.prefix())
    }
    pub fn cursor(self, value: &str) -> Option<i64> {
        value
            .strip_prefix(self.prefix())?
            .parse()
            .ok()
            .filter(|id| *id > 0)
    }
}

#[derive(Clone, Copy)]
pub enum Cursor {
    Tail,
    Before(i64),
    Around(i64),
}

pub(crate) fn message(
    db: &rusqlite::Connection,
    thread: Thread,
    mut m: TranscriptMessage,
) -> Result<Value> {
    let number = |id| crate::forks::wire_number(db, thread, id);
    let send_id: Option<String> = if matches!(thread, Thread::Bot(_)) && !m.assistant {
        db.prepare_cached("SELECT send_id FROM direct_sends WHERE message=?")?
            .query_row([m.id], |r| r.get(0))
            .optional()?
            .flatten()
    } else {
        None
    };
    let send_id = if m.via_api && !m.assistant {
        db.prepare_cached("SELECT send_id FROM room_sends WHERE message=?")?
            .query_row([m.id], |r| r.get(0))
            .optional()?
            .flatten()
    } else {
        send_id
    };
    let physical = m.id;
    m.id = number(m.id)?;
    m.parent = m.parent.map(number).transpose()?;
    if let Some(q) = &mut m.quote {
        q.id = number(q.id)?;
    }
    let mut row = json!({"id":thread.message_id(m.id),"kind":"text","role":if m.assistant{"bot"}else{"user"},
        "text":m.text,"parentId":m.parent.map(|p|thread.message_id(p))});
    if let Some(label) = m.quick_model {
        row["quickModel"] = json!(label);
    }
    if m.assistant {
        if matches!(thread, Thread::Bot(_)) {
            let report = db.prepare_cached(
                "SELECT coalesce(s.webhook,cast(r.routine AS TEXT)),r.id,r.name,r.trigger,r.thread,r.scheduled,r.status,r.output,p.question,EXISTS(SELECT 1 FROM attached_file_calls WHERE run=r.job)
                 FROM (SELECT run,NULL AS question FROM routine_reports WHERE message=?1
                     UNION ALL SELECT w.run,c.question FROM routine_question_copies c JOIN routine_waits w ON w.question=c.question WHERE c.message=?1) p
                 JOIN routine_runs r ON r.id=p.run
                 LEFT JOIN webhook_run_sources s ON s.run=r.id
                 WHERE r.thread IS NOT NULL AND (s.webhook IS NOT NULL OR r.routine IS NOT NULL)"
            )?.query_row([physical], |r| {
                let name: String = r.get(2)?;
                let mut metadata = json!({"routineId":r.get::<_,String>(0)?,"runId":r.get::<_,i64>(1)?.to_string(),
                    "name":name,"trigger":r.get::<_,String>(3)?,"executionThreadId":Thread::Bot(r.get(4)?).wire_id(),
                    "scheduledFor":r.get::<_,i64>(5)?});
                if let Some(question) = r.get::<_,Option<i64>>(8)? {
                    metadata["needsYou"] = json!(true);
                    metadata["copyOf"] = json!(Thread::Bot(r.get(4)?).message_id(question));
                } else if r.get::<_,String>(6)? == "failed" {
                    metadata["failed"] = json!(true);
                } else if crate::routines::quiet_report(&r.get::<_,Option<String>>(7)?.unwrap_or_default(),r.get(9)?) {
                    metadata["recovered"] = json!(true);
                }
                Ok((name,metadata))
            }).optional()?;
            if let Some((name, metadata)) = report {
                if let Some(text) = m.text.strip_prefix(&format!("{name}\n\n")) {
                    row["text"] = json!(text);
                }
                row["automation"] = metadata;
            }
        }
        let column = match thread {
            Thread::Bot(_) => "dm",
            Thread::Channel(_) => "room",
        };
        let turn = db.prepare_cached(&format!("SELECT j.id,0 FROM attached_file_calls a JOIN job_runs j ON j.id=a.run
                WHERE a.{column}=?1 AND j.thread=?2 UNION ALL
                SELECT id,1 FROM job_runs WHERE {column}=?1 AND thread=?2 AND finished IS NOT NULL LIMIT 1"))?
            .query_row(rusqlite::params![physical,thread.wire_id()], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,bool>(1)?))).optional()?;
        if let Some((id, terminal)) = turn {
            if terminal {
                row["turnId"] = json!(id.to_string());
                row["turnTerminal"] = json!(true);
            } else {
                row["sentInTurn"] = json!(id.to_string());
            }
        }
        if let Some((bot, name, at)) = db
            .prepare_cached(&format!(
                "SELECT bot,name,at FROM inbox_news WHERE {column}=?"
            ))?
            .query_row([physical], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .optional()?
        {
            row["inbox"] = json!({"kind":"message","from":{"botId":bot.to_string(),"name":name},"replies":true});
            row["at"] = json!(at);
        }
    }
    if let Some(text) = row["text"].as_str().filter(|s| s.contains("<attached-")) {
        let (caption, files) = crate::attachment_drafts::split_files(db, thread, text, true)?;
        if !files.is_empty() {
            let attachments: Vec<_> = files.into_iter().map(|(path,name,image)| {
                let ext = std::path::Path::new(&path).extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
                let mime = crate::attachment_drafts::attachment_type(&ext).map(|(_, mime)| mime)
                    .or_else(|| mime_guess::from_path(&path).first_raw()).unwrap_or("application/octet-stream");
                json!({"kind":if image {"image"} else {"file"},"path":path,"name":name,"mime":mime})
            }).collect();
            row["text"] = json!(caption.into_owned());
            row["attachments"] = json!(attachments);
        }
    }
    if !m.mcp_activity.is_empty() {
        row["mcpActivity"] = json!(m.mcp_activity);
    }
    if let Some(check) = m.check_back {
        row["checkBack"] = json!(check);
    }
    if m.via_api {
        row["via"] = json!("api");
    }
    if let Some(id) = send_id {
        row["sendId"] = json!(id);
    }
    if let Some(r) = m.reaction {
        row["reactions"] = json!([r.wire()]);
    }
    if let Some(card) = m.routine_card {
        row["kind"] = json!("options");
        row["card"] = card;
    }
    if let Some(q) = m.question {
        row["kind"] = json!("options");
        row["card"] = q.wire(&m.text);
    }
    if let Some(p) = m.probability {
        row["routedBy"] = json!({"provider":"custom","probability":p});
    }
    if let Some(at) = m.at_ms {
        row["at"] = json!(at);
    }
    if let (Some(bot), Some(name)) = (m.speaker_id, m.speaker) {
        row["from"] = json!({"botId":bot.to_string(),"name":name});
    }
    if let Some(quote) = m.quote {
        row["replyToId"] = json!(thread.message_id(quote.id));
    }
    if let Some(Value::Object(fields)) = m.restored {
        row.as_object_mut().unwrap().extend(fields);
    }
    if m.server_card {
        row["serverCard"] = json!(true);
    }
    Ok(row)
}

pub(crate) fn message_rows(
    db: &rusqlite::Connection,
    thread: Thread,
    rows: Vec<TranscriptMessage>,
) -> Result<Vec<Value>> {
    let mut messages = Vec::with_capacity(rows.len());
    for m in rows {
        let saved = m.saved_notes;
        let idle = m.idle_stop;
        let row = message(db, thread, m)?;
        let notice = saved.then(|| json!({"kind":"tool","role":"bot","parentId":row["id"],
                "tool":{"name":"notice: Saved to this thread","nameCode":"chat.notice.savedToThread","ok":true}}));
        let idle_notice = idle.then(|| json!({"kind":"activity","role":"bot","parentId":row["id"],"tool":{"name":"Nothing is running.","nameCode":"server.stop.nothingRunning","ok":true}}));
        messages.push(row);
        messages.extend(idle_notice);
        messages.extend(notice);
    }
    Ok(messages)
}

impl Workspace {
    pub fn visible_title(&self, thread: Thread) -> Result<Option<String>> {
        let (table, id) = match thread {
            Thread::Bot(id) => ("visible_direct_threads", id),
            Thread::Channel(id) => ("named_room_threads", id),
        };
        self.0
            .query_row(&format!("SELECT name FROM {table} WHERE id=?"), [id], |r| {
                r.get(0)
            })
            .optional()
    }

    pub fn wire_page(&self, thread: Thread, cursor: Cursor, size: usize) -> Result<Option<Value>> {
        // The leaf and the visible page must refer to the same committed history.
        let tx = self.0.unchecked_transaction()?;
        let (table, column, id) = thread.storage();
        if self.visible_title(thread)?.is_none() {
            return Ok(None);
        }
        let last: Option<i64> = if let Thread::Bot(bot) = thread {
            crate::branches::leaf(&tx, bot)?
        } else {
            tx.query_row(
                &format!("SELECT max(id) FROM {table} WHERE {column}=?"),
                [id],
                |r| r.get(0),
            )?
        };
        let cursor = match cursor {
            Cursor::Tail => cursor,
            Cursor::Before(n) => Cursor::Before(crate::forks::local_number(&tx, thread, n)?),
            Cursor::Around(n) => Cursor::Around(crate::forks::local_number(&tx, thread, n)?),
        };
        let size = size.min(200);
        let (rows, more) = if size == 0 {
            let more = match cursor {
                Cursor::Tail => last.is_some(),
                Cursor::Before(target) | Cursor::Around(target) => {
                    tx.query_row(
                        &format!("SELECT 1 FROM {table} WHERE {column}=? AND id=?"),
                        params![id, target],
                        |_| Ok(()),
                    )?;
                    matches!(cursor, Cursor::Around(_))
                        || tx.query_row(
                            &format!(
                                "SELECT EXISTS(SELECT 1 FROM {table} WHERE {column}=? AND id<?)"
                            ),
                            params![id, target],
                            |r| r.get(0),
                        )?
                }
            };
            (Vec::new(), more)
        } else {
            let page = match cursor {
                Cursor::Tail => self.read_page(thread, None, size, false)?,
                Cursor::Before(id) => self.read_page(thread, Some(id), size, false)?,
                Cursor::Around(id) => self.around_sized(thread, id, size, false)?.0,
            };
            (page.messages, page.earlier.is_some())
        };
        let messages = message_rows(&tx, thread, rows)?;
        let last = last
            .map(|n| crate::forks::wire_number(&tx, thread, n))
            .transpose()?;
        tx.commit()?;
        Ok(Some(json!({"messages":messages,
            "hasMore":more,"activeLeafId":last.map(|id|thread.message_id(id))})))
    }
}
