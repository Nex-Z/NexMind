use crate::{
    Workspace,
    history::{self, Thread},
    team_backup::{BackupResult, Budget},
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

fn append_card(body: &mut String, card: Value) {
    for line in [card["title"].as_str(), card["subtitle"].as_str()]
        .into_iter()
        .flatten()
        .chain(
            card["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
        .chain(
            card["answeredText"]
                .as_str()
                .or_else(|| card["answered"].as_str()),
        )
    {
        if !line.is_empty() && line != body {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(line);
        }
    }
}

fn transcript(db: &Connection, t: Thread, budget: &mut Budget) -> BackupResult<Vec<Value>> {
    let (_, _, id) = t.storage();
    let mut stmt = db.prepare_cached(&history::history_sql(
        t,
        false,
        "",
        "ORDER BY m.id LIMIT 100001",
    ))?;
    let mut rows = stmt.query([id])?;
    let mut messages = Vec::new();
    while let Some(row) = rows.next()? {
        if messages.len() == 100000 {
            return Err("一个会话最多可备份 100000 条消息".into());
        }
        let m = history::read_message(row)?;
        let mut text = m.text;
        let server_card = m.server_card || m.routine_card.is_some();
        if let Some(q) = m.question {
            let card = q.wire(&text);
            append_card(&mut text, card);
        }
        if let Some(card) = m.routine_card {
            append_card(&mut text, card);
        }
        if m.saved_notes {
            text.push_str("\n[Saved to this thread]");
        }

        if text.encode_utf16().count() > 2_000_000 {
            return Err("一条消息超出备份文本长度".into());
        }
        let mut entry = json!({"id":t.message_id(m.id),"at":m.at_ms.unwrap_or(0),"text":text,
            "role":if m.assistant{"bot"}else{"user"},"parentId":m.parent.map(|id|t.message_id(id))});
        if let Some(q) = m.quote {
            entry["replyToId"] = json!(t.message_id(q.id));
        }
        if let (Some(bot), Some(name)) = (m.speaker_id, m.speaker) {
            entry["from"] = json!({"botId":bot.to_string(),"name":name,"color":"blue"});
        }
        if let Some(Value::Object(fields)) = m.restored {
            entry.as_object_mut().unwrap().extend(fields);
        }
        if m.via_api {
            entry["via"] = json!("api");
        }
        if server_card {
            entry["serverCard"] = json!(true);
        }
        budget.count(&entry)?;
        messages.push(entry);
        if m.idle_stop {
            if messages.len() >= 100000 {
                return Err("会话超出备份上限".into());
            }
            let activity = json!({"id":format!("activity-{}",m.id),"at":m.at_ms.unwrap_or(0),"role":"bot","text":"[Nothing is running.]","serverCard":true,"parentId":t.message_id(m.id)});
            budget.count(&activity)?;
            messages.push(activity);
        }
    }
    Ok(messages)
}

impl Workspace {
    pub(crate) fn backup_tasks(
        &self,
        owner: Thread,
        budget: &mut Budget,
    ) -> BackupResult<(String, Vec<Value>)> {
        let (id,is_room,sql)=match owner {
            Thread::Bot(id)=>(id,false,"SELECT t.id,coalesce(t.title,'Conversation'),n.created,t.id=coalesce(s.thread,t.bot),coalesce(f.pinned,0),NULL,c.actor,c.name,c.at,o.sender,o.name,o.at,o.standing
              FROM direct_threads t JOIN task_times n ON n.thread=t.id LEFT JOIN task_selection s ON s.bot=t.bot LEFT JOIN task_flags f ON f.thread=t.id
              LEFT JOIN peer_thread_openers o ON o.target=t.id LEFT JOIN thread_closures c ON c.thread=t.id WHERE t.bot=? ORDER BY t.id<0,t.id DESC LIMIT 10001"),
            Thread::Channel(id)=>(id,true,"SELECT t.id,coalesce(t.title,c.name),t.created,t.id=coalesce(s.thread,t.room),t.pinned,l.minutes,NULL,NULL,NULL,NULL,NULL,NULL,NULL
              FROM room_threads t JOIN channels c ON c.id=t.room LEFT JOIN room_thread_selection s ON s.room=t.room
              LEFT JOIN room_task_limits l ON l.thread=t.id WHERE t.room=? ORDER BY t.id<0,t.id DESC LIMIT 10001")
        };
        let mut stmt = self.0.prepare_cached(sql)?;
        let mut rows = stmt.query(params![id])?;
        let mut selected = None;
        let mut tasks = Vec::new();
        while let Some(r) = rows.next()? {
            if tasks.len() == 10000 {
                return Err("每位成员或频道最多可备份 10000 个会话".into());
            }
            let tid = r.get(0)?;
            let t = if is_room {
                Thread::Channel(tid)
            } else {
                Thread::Bot(tid)
            };
            if r.get::<_, bool>(3)? {
                selected = Some(t.wire_id());
            }
            let messages = transcript(&self.0, t, budget)?;
            let leaf = if is_room {
                messages.last().map(|m| m["id"].clone())
            } else {
                crate::branches::leaf(&self.0, tid)?.map(|n| json!(t.message_id(n)))
            };
            let mut task = json!({"key":t.wire_id(),"title":r.get::<_,String>(1)?,"createdAt":r.get::<_,i64>(2)?,"activeLeafId":leaf});
            if r.get::<_, bool>(4)? {
                task["pinned"] = json!(true);
            }
            if let Some(m) = r.get::<_, Option<i64>>(5)? {
                task["turnTimeoutMinutes"] = json!(m);
            }
            if let Some(closer) = r.get::<_, Option<i64>>(6)? {
                task["closedBy"] = json!({"botId":closer.to_string(),"name":r.get::<_,String>(7)?,"at":r.get::<_,i64>(8)?});
            }
            let column = if is_room { "room" } else { "dm" };
            use rusqlite::OptionalExtension;
            if let Some(raw) = self
                .0
                .prepare_cached(&format!(
                    "SELECT metadata FROM restored_tasks WHERE {column}=?"
                ))?
                .query_row([tid], |r| r.get::<_, String>(0))
                .optional()?
            {
                let fields: serde_json::Map<String, Value> = serde_json::from_str(&raw)?;
                task.as_object_mut().unwrap().extend(fields);
            }
            if let Some(sender) = r.get::<_, Option<i64>>(9)? {
                let mut opener = json!({"botId":sender.to_string(),"name":r.get::<_,String>(10)?,"at":r.get::<_,i64>(11)?});
                if r.get::<_, bool>(12)? {
                    opener["kind"] = json!("work");
                }
                task["openedBy"] = opener;
            }
            budget.count(&task)?;
            task["messages"] = Value::Array(messages);
            tasks.push(task);
        }
        Ok((selected.ok_or("当前会话不存在")?, tasks))
    }
}
