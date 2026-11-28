use crate::{Workspace, history::Thread, memory_files};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::Path,
};

pub const MAX_BYTES: usize = 50 * 1024 * 1024;
pub type BackupResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub(crate) fn portable_memory(text: &str) -> BackupResult<String> {
    let cleaned = crate::thread_notes::redact(text);
    if cleaned.len() > memory_files::BACKUP_TEXT_LIMIT
        && cleaned.encode_utf16().count() > memory_files::BACKUP_TEXT_LIMIT
    {
        return Err("脱敏后的记忆文件超过 v1 备份上限".into());
    }
    Ok(cleaned)
}
#[derive(Default)]
pub(crate) struct Budget(usize);
impl Write for Budget {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        if self.0 > MAX_BYTES {
            Err(io::Error::other("团队备份超出 50 MiB"))
        } else {
            Ok(buf.len())
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Budget {
    pub(crate) fn count(&mut self, item: &Value) -> BackupResult<()> {
        serde_json::to_writer(self, item)?;
        Ok(())
    }
}

fn checked_name(name: &str) -> BackupResult<&str> {
    let name = name.trim();
    if name.is_empty() || name.encode_utf16().count() > 200 {
        return Err("备份名称须为 1 到 200 个字符".into());
    }
    Ok(name)
}

impl Workspace {
    pub fn backup_at(path: &Path, name: &str) -> BackupResult<Vec<u8>> {
        let db = Self(Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?);
        db.0.busy_timeout(std::time::Duration::from_secs(5))?;
        let tx = db.0.unchecked_transaction()?;
        let data = db.backup_document(checked_name(name)?)?;
        tx.commit()?;
        let bytes = serde_json::to_vec(&data)?;
        if bytes.len() > MAX_BYTES {
            return Err("团队备份超出 50 MiB".into());
        }
        Ok(bytes)
    }
    pub fn save_team_backup(database: &Path, path: &Path, name: &str) -> BackupResult<()> {
        let bytes = Self::backup_at(database, name)?;
        crate::export::atomic_file(database, path, |file| Ok(file.write_all(&bytes)?))
    }
    fn backup_document(&self, name: &str) -> BackupResult<Value> {
        let mut budget = Budget::default();
        let mut bots = Vec::new();
        let mut stmt=self.0.prepare_cached("SELECT b.id,b.name,d.section,coalesce(m.chief,0),a.bot IS NOT NULL,src.color FROM bots b JOIN bot_colors src ON src.bot=b.id LEFT JOIN department_bots m ON m.bot=b.id LEFT JOIN departments d ON d.id=m.team LEFT JOIN archived_bots a ON a.bot=b.id ORDER BY b.id LIMIT 201")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            if bots.len() >= 200 {
                return Err("备份最多支持 200 个机器人".into());
            }
            let id = r.get(0)?;
            let p = self.bot_profile(id)?;
            let hidden = r.get::<_, bool>(4)?;
            let mut bot = json!({"key":id.to_string(),"name":checked_name(&p.name)?,"title":p.title,"description":p.description,"soul":p.soul,
                "color":r.get::<_,String>(5)?,"chiefOfStaff":!hidden&&r.get::<_,bool>(3)?,"hidden":hidden,"playbooks":self.backup_playbooks(id)?});
            if let Some(section) = r.get::<_, Option<String>>(2)? {
                bot["section"] = json!(section);
            }
            if let Some(raw) = self
                .0
                .prepare_cached("SELECT appearance FROM bot_appearance WHERE bot=?")?
                .query_row([id], |r| r.get::<_, String>(0))
                .optional()?
            {
                let fields: serde_json::Map<String, Value> = serde_json::from_str(&raw)?;
                bot.as_object_mut().unwrap().extend(fields);
            }
            budget.count(&bot)?;
            if let Some(memory) = self.backup_memory(id, &mut budget)? {
                bot["memory"] = memory;
            }
            let (active, tasks) = self.backup_tasks(Thread::Bot(id), &mut budget)?;
            bot["activeTask"] = json!(active);
            bot["tasks"] = Value::Array(tasks);
            bots.push(bot);
        }
        if bots.is_empty() {
            return Err("请先创建机器人".into());
        }
        let mut groups = Vec::new();
        for (id, name) in self.channels()? {
            if groups.len() >= 2000 {
                return Err("备份最多支持 2000 个频道".into());
            }
            let c = self.channel_record(id)?;
            let responder = self.room_policy(id)?.wire(&c.members);
            if c.instructions.encode_utf16().count() > 200000 {
                return Err("频道公告超出备份上限".into());
            }
            let mut group = json!({"key":id.to_string(),"name":checked_name(&name)?,"dm":false,"bulletin":c.instructions,"defaultResponder":responder,
                "memberIds":c.members.iter().map(i64::to_string).collect::<Vec<_>>()});
            if let Some(s)=self.0.query_row("SELECT d.section FROM department_rooms r JOIN departments d ON d.id=r.team WHERE r.channel=?",[id],|r|r.get::<_,String>(0)).optional()?{
                group["section"]=json!(s);
            }
            budget.count(&group)?;
            let (active, tasks) = self.backup_tasks(Thread::Channel(id), &mut budget)?;
            group["activeTask"] = json!(active);
            group["tasks"] = Value::Array(tasks);
            groups.push(group);
        }
        let mut routines = Vec::new();
        let mut warnings = Vec::new();
        let mut defs = self.0.prepare_cached(crate::routines::ROUTINE)?;
        for row in defs.query_map([], crate::routines::wire)? {
            let record = row?;
            if let Some(group) = record["groupId"].as_str()
                && !groups.iter().any(|g| {
                    g["key"] == group
                        && g["memberIds"]
                            .as_array()
                            .is_some_and(|m| m.contains(&record["botId"]))
                })
            {
                let warning = format!(
                    "例程「{}」的目标频道或负责人已移除，未包含在备份中",
                    record["name"].as_str().unwrap_or("")
                );
                budget.count(&json!(warning))?;
                warnings.push(warning);
                continue;
            }
            let mut schedule = record["schedule"].clone();
            crate::backup_file::project_interval(&mut schedule);
            if schedule["type"] == "cron" {
                return Err(format!(
                    "例程「{}」的计划无法用 v1 备份格式表示",
                    record["name"].as_str().unwrap_or("")
                )
                .into());
            }
            if routines.len() >= 2000 {
                return Err("备份最多支持 2000 个例程".into());
            }
            let mut routine = json!({"name":record["name"],"prompt":record["prompt"],"botId":record["botId"],"target":record["target"],"runOn":"maus","durationMinutes":record["durationMinutes"],"schedule":schedule});
            if let Some(group) = record.get("groupId") {
                routine["groupId"] = group.clone();
            }
            if let Some((duration, timeout)) = self
                .0
                .prepare_cached("SELECT duration,timeout FROM restored_routines WHERE id=?")?
                .query_row([record["id"].as_str()], |r| {
                    Ok((r.get::<_, f64>(0)?, r.get::<_, Option<i64>>(1)?))
                })
                .optional()?
            {
                routine["durationMinutes"] = json!(duration);
                if let Some(minutes) = timeout {
                    routine["timeoutMinutes"] = json!(minutes);
                }
            }
            budget.count(&routine)?;
            routines.push(routine);
        }
        let mut document = json!({"format":"openmaus.backup","version":1,"name":name,"exportedAt":chrono::Utc::now().timestamp_millis(),"warnings":warnings});
        document["bots"] = Value::Array(bots);
        document["groups"] = Value::Array(groups);
        document["routines"] = Value::Array(routines);
        Ok(document)
    }

    fn backup_playbooks(&self, bot: i64) -> BackupResult<Vec<Value>> {
        let mut rows=self.0.prepare_cached("SELECT key,name,summary,triggers,instructions FROM assigned_playbooks WHERE bot=? ORDER BY position LIMIT 201")?;
        let mut books = Vec::new();
        for row in rows.query_map([bot], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })? {
            if books.len() >= 200 {
                return Err("备份最多支持每个机器人 200 本手册".into());
            }
            let (key, name, summary, triggers, instructions) = row?;
            let triggers: Vec<String> = serde_json::from_str(&triggers)?;
            books.push(json!({"key":key,"name":name,"summary":summary,"triggers":triggers,"instructions":instructions}));
        }
        Ok(books)
    }
    fn backup_memory(&self, bot: i64, budget: &mut Budget) -> BackupResult<Option<Value>> {
        use std::sync::LazyLock;
        static TOPIC: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"^[a-zA-Z0-9_][a-zA-Z0-9_ .-]{0,199}\.md$").unwrap()
        });
        static DAY: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}\.md$").unwrap());
        let mut pending = self
            .0
            .prepare_cached("SELECT path,body FROM restore_memory WHERE bot=? ORDER BY path")?;
        let mut rows = pending.query([bot])?;
        let mut staged = json!({"file":"","topics":[],"logs":[]});
        let mut found = false;
        while let Some(r) = rows.next()? {
            found = true;
            let path: String = r.get(0)?;
            let text = portable_memory(&r.get::<_, String>(1)?)?;
            if path == memory_files::INDEX {
                let file = json!(text);
                budget.count(&file)?;
                staged["file"] = file;
            } else {
                let (dir, name) = path.rsplit_once('/').ok_or("记忆文件名无效")?;
                let doc = json!({"name":name,"text":text});
                budget.count(&doc)?;
                staged[if dir == "memory/log" {
                    "logs"
                } else {
                    "topics"
                }]
                .as_array_mut()
                .unwrap()
                .push(doc);
            }
        }
        if found {
            return Ok(Some(staged));
        }
        let root = self.backup_memory_dir(bot, "")?;
        let file = portable_memory(
            &memory_files::contents(root.as_ref(), memory_files::INDEX)?.unwrap_or_default(),
        )?;
        let mut memory = json!({"file":file});
        budget.count(&memory)?;
        let mut present = !file.is_empty();
        for (sub, field, re, limit) in [
            ("memory", "topics", &*TOPIC, 1000),
            ("memory/log", "logs", &*DAY, 10000),
        ] {
            let mut docs = Vec::new();
            if let Some(dir) = self.backup_memory_dir(bot, sub)? {
                for entry in dir.entries()? {
                    let entry = entry?;
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if !entry.file_type()?.is_file()
                        || !memory_files::allowed(&format!("{sub}/{name}"))
                    {
                        continue;
                    }
                    if !re.is_match(&name) {
                        return Err(format!("记忆文件「{name}」的名称与 v1 备份格式不兼容").into());
                    }
                    if docs.len() >= limit {
                        return Err("记忆文件数量超出备份上限".into());
                    }
                    if let Some(text) = memory_files::contents(Some(&dir), &name)? {
                        let doc = json!({"name":name,"text":portable_memory(&text)?});
                        budget.count(&doc)?;
                        docs.push(doc);
                    }
                }
            }
            present |= !docs.is_empty();
            docs.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
            memory[field] = Value::Array(docs);
        }
        Ok(present.then_some(memory))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::Channel;
    #[test]
    fn full_graph_keeps_branches_sources_and_archived_memory_without_local_settings()
    -> BackupResult<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("workspace.sqlite3");
        let mut db = Workspace::open(&path)?;
        assert!(Workspace::backup_at(&path, "Team").is_err());
        let id = db.create_bot("A")?;
        let hidden = db.create_bot("B")?;
        db.send(id, "root")?;
        db.save_anchored_reply(id, Some(1), "first")?;
        let version = db.edit_bot_text(id, 1, "edited")?;
        db.save_anchored_reply(id, Some(version), "second")?;
        let t = db.create_task(id, "Selected", true)?;
        db.send_text(Thread::Bot(t), "quoted", None)?;
        let quote = db.latest_message(Thread::Bot(t))?;
        db.send_text(Thread::Bot(t), "reply", quote)?;
        db.write_memory(
            hidden,
            "memory/topic.md",
            Some("archive note. sk-abcdefghijklmnopqrstuvwxyz1234567890"),
            None,
            "api",
        )?;
        db.archive_bot(hidden).map_err(|e| e.to_string())?;
        let r = db.create_channel(&Channel {
            name: "Desk".into(),
            instructions: "Room bulletin".into(),
            folder: "PRIVATE_PATH".into(),
            members: vec![id, hidden],
        })?;
        let rt = db.create_room_thread(r, "Room side task", true)?;
        db.send_channel(rt, "room source")?;
        db.save_room_reply(rt, id, "answer")?;
        let bytes = Workspace::backup_at(&path, "Private snapshot")?;
        let raw = std::str::from_utf8(&bytes)?;
        assert!(
            !raw.contains("PRIVATE_PATH") && !raw.contains("abcdefghijklmnopqrstuvwxyz1234567890")
        );
        let doc: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(doc["bots"][0]["activeTask"], Thread::Bot(t).wire_id());
        assert_eq!(
            doc["bots"][0]["tasks"][0]["messages"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
        assert_eq!(
            doc["bots"][0]["tasks"][1]["messages"][1]["replyToId"],
            Thread::Bot(t).message_id(quote.unwrap())
        );
        assert_eq!(doc["bots"][1]["hidden"], true);
        assert!(
            doc["bots"][1]["memory"]["topics"][0]["text"]
                .as_str()
                .unwrap()
                .contains("archive note")
        );
        assert_eq!(
            doc["groups"][0]["activeTask"],
            Thread::Channel(rt).wire_id()
        );
        assert_eq!(
            doc["groups"][0]["tasks"][1]["messages"][1]["from"]["name"],
            "A"
        );
        assert_eq!(doc["groups"][0]["memberIds"].as_array().unwrap().len(), 2);
        let old = temp.path().join("old.json");
        std::fs::write(&old, "previous")?;
        assert!(Workspace::save_team_backup(&path, &old, &"N".repeat(201)).is_err());
        assert_eq!(std::fs::read_to_string(old)?, "previous");
        assert!(Workspace::save_team_backup(&path, &path, "Test").is_err());
        Ok(())
    }
}
