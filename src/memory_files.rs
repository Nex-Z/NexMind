use crate::Workspace;
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use regex::Regex;
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::UNIX_EPOCH,
};

pub const INDEX: &str = "MEMORY.md";
pub const EDIT_BYTES: usize = 256 * 1024;
pub(crate) const BACKUP_TEXT_LIMIT: usize = 2_000_000;
pub fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

#[derive(Debug)]
pub enum Error {
    UpkeepDisabled,
    NotFound,
    Path,
    IndexDelete,
    Conflict(String),
    TooLarge,
    ReadLimit,
    Io(io::Error),
    Db(rusqlite::Error),
}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(e)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UpkeepDisabled => f.write_str("Switch on Memory upkeep for this bot first."),
            Self::NotFound => f.write_str("找不到该机器人或修改记录"),
            Self::Path => f.write_str("不是有效的记忆文件"),
            Self::IndexDelete => f.write_str("请清空 MEMORY.md 的内容以移除记忆"),
            Self::Conflict(_) => f.write_str("记忆文件已被修改，请重新载入"),
            Self::TooLarge => f.write_str("编辑内容超过 256 KiB"),
            Self::ReadLimit => f.write_str("记忆文件超过 2,000,000 个 UTF-16 单元"),
            Self::Io(e) => e.fmt(f),
            Self::Db(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn allowed(path: &str) -> bool {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_][\p{L}\p{N}_ .-]{0,199}\.md$").unwrap());
    if path == INDEX {
        return true;
    }
    let Some(name) = path
        .strip_prefix("memory/log/")
        .or_else(|| path.strip_prefix("memory/"))
    else {
        return false;
    };
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            });
    !device && NAME.is_match(name)
}
fn child(parent: &Dir, name: &str, create: bool) -> Result<Option<Dir>> {
    if create {
        let mut builder = cap_std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use cap_std::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        #[cfg(not(unix))]
        let _ = &mut builder;
        if let Err(e) = parent.create_dir_with(name, &builder)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
    }
    match parent.open_dir_nofollow(name) {
        Ok(dir) => Ok(Some(dir)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(Error::Path),
    }
}
pub(crate) fn contents(dir: Option<&Dir>, name: &str) -> Result<Option<String>> {
    let Some(dir) = dir else { return Ok(None) };
    match dir.symlink_metadata(name) {
        Ok(m) if !m.is_file() => return Err(Error::Path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        _ => (),
    }
    let mut opts = OpenOptions::new();
    opts.read(true).follow(FollowSymlinks::No);
    let f = dir.open_with(name, &opts)?;
    let meta = f.metadata()?;
    if !meta.is_file() {
        return Err(Error::Path);
    }
    // A BMP scalar can use three UTF-8 bytes per UTF-16 unit.
    let max_bytes = (BACKUP_TEXT_LIMIT * 3) as u64;
    if meta.len() > max_bytes {
        return Err(Error::ReadLimit);
    }
    let mut raw = Vec::with_capacity(meta.len() as usize);
    f.take(max_bytes + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > max_bytes {
        return Err(Error::ReadLimit);
    }
    let text = String::from_utf8(raw)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "记忆文件必须是 UTF-8"))?;
    if text.len() > BACKUP_TEXT_LIMIT && text.encode_utf16().count() > BACKUP_TEXT_LIMIT {
        return Err(Error::ReadLimit);
    }
    Ok(Some(text))
}
pub(crate) fn replace_file(directory: &Dir, leaf: &str, body: Option<&str>) -> Result<()> {
    if let Some(text) = body {
        let mut tmp = cap_tempfile::TempFile::new(directory)?;
        #[cfg(unix)]
        {
            use cap_std::fs::PermissionsExt;
            tmp.as_file()
                .set_permissions(cap_std::fs::Permissions::from_mode(0o600))?;
        }
        tmp.write_all(text.as_bytes())?;
        tmp.as_file().sync_all()?;
        tmp.replace(leaf)?;
    } else {
        directory.remove_file(leaf)?;
    }
    Ok(())
}
fn doc(path: &str, text: Option<&str>) -> Value {
    let body = text.unwrap_or("");
    json!({"path":path,"exists":text.is_some(),"text":body,"hash":hash(body)})
}
impl Workspace {
    pub(crate) fn memory_root(&self, bot: i64) -> Result<PathBuf> {
        if !self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM visible_bots WHERE id=?)",
            [bot],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(Error::NotFound);
        }
        self.bot_memory_path(bot)
    }
    fn bot_memory_path(&self, bot: i64) -> Result<PathBuf> {
        let db = self
            .search_path()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or(Error::Path)?;
        let folder = if db.file_name().and_then(|n| n.to_str()) == Some("workspace.sqlite3") {
            db.with_file_name("workspaces")
        } else {
            let mut name = db.file_name().ok_or(Error::Path)?.to_os_string();
            name.push(".workspaces");
            db.with_file_name(name)
        };
        let restored: Option<String> = self
            .0
            .prepare_cached("SELECT folder FROM restored_bots WHERE bot=?")?
            .query_row([bot], |r| r.get(0))
            .optional()?;
        if let Some(key) = restored {
            if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(Error::Path);
            }
            return Ok(folder.join(format!("restore-{key}")));
        }
        Ok(folder.join(bot.to_string()))
    }
    pub(crate) fn memory_dir(&self, bot: i64, sub: &str, create: bool) -> Result<Option<Dir>> {
        let root = self.memory_root(bot)?;
        self.flush_restored_memory(bot)?;
        Self::open_memory_dir(&root, sub, create)
    }
    pub(crate) fn backup_memory_dir(&self, bot: i64, sub: &str) -> Result<Option<Dir>> {
        let root = self.bot_memory_path(bot)?;
        Self::open_memory_dir(&root, sub, false)
    }
    pub(crate) fn open_memory_dir(root: &Path, sub: &str, create: bool) -> Result<Option<Dir>> {
        let base = root.parent().and_then(Path::parent).ok_or(Error::Path)?;
        let mut dir = Dir::open_ambient_dir(
            if base.as_os_str().is_empty() {
                Path::new(".")
            } else {
                base
            },
            cap_std::ambient_authority(),
        )?;
        let bot_key = root
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(Error::Path)?;
        for part in [
            root.parent()
                .and_then(Path::file_name)
                .and_then(|n| n.to_str())
                .ok_or(Error::Path)?,
            bot_key,
        ]
        .into_iter()
        .chain(sub.split('/').filter(|s| !s.is_empty()))
        {
            let Some(next) = child(&dir, part, create)? else {
                return Ok(None);
            };
            dir = next;
        }
        Ok(Some(dir))
    }
    pub(crate) fn memory_location<'a>(
        &self,
        bot: i64,
        path: &'a str,
        create: bool,
    ) -> Result<(Option<Dir>, &'a str)> {
        if !allowed(path) {
            return Err(Error::Path);
        }
        let (sub, name) = path.rsplit_once('/').unwrap_or(("", path));
        Ok((self.memory_dir(bot, sub, create)?, name))
    }
    pub fn memory_file(&self, bot: i64, name: &str) -> Result<Value> {
        let (dir, leaf) = self.memory_location(bot, name, false)?;
        Ok(doc(name, contents(dir.as_ref(), leaf)?.as_deref()))
    }
}

impl Workspace {
    pub(crate) fn list_memory_files(&self, bot: i64, sub: &str) -> Result<Vec<Value>> {
        let Some(dir) = self.memory_dir(bot, sub, false)? else {
            return Ok(vec![]);
        };
        let mut rows = vec![];
        for entry in dir.entries()? {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let path = format!("{sub}/{name}");
            if !allowed(&path) || !entry.file_type()?.is_file() {
                continue;
            }
            let m = entry.metadata()?;
            let at = m
                .modified()?
                .into_std()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            rows.push(json!({"name":name,"path":path,"modifiedAt":at,"bytes":m.len()}));
        }
        rows.sort_by(|a, b| {
            b["modifiedAt"]
                .as_u64()
                .cmp(&a["modifiedAt"].as_u64())
                .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
        });
        Ok(rows)
    }

    pub fn memory_overview(&self, bot: i64) -> Result<Value> {
        let root = self.memory_root(bot)?;
        let doc = self.memory_file(bot, INDEX)?;
        let text = doc["text"].as_str().unwrap_or("");
        let lines = if text.is_empty() {
            0
        } else {
            text.split('\n').count()
        };
        let loaded = crate::thread_notes::bounded_prefix(text, 200, 24000);
        let truncated = loaded.len() != text.len();
        Ok(
            json!({"botId":bot.to_string(),"workspacePath":root,"text":text,"truncated":truncated,
            "index":{"lines":lines,"bytes":text.len(),"maxLines":200,"maxBytes":24000,
                "loadedLines":if loaded.is_empty(){0}else{loaded.split('\n').count()},"loadedBytes":loaded.len(),"truncated":truncated,"hash":doc["hash"]},
            "topics":self.list_memory_files(bot,"memory")?,"logs":self.list_memory_files(bot,"memory/log")?}),
        )
    }

    pub(crate) fn lock_memory(&self, bot: i64) -> Result<std::fs::File> {
        let dir = self.memory_dir(bot, "", true)?.ok_or(Error::Path)?;
        let mut opts = OpenOptions::new();
        opts.create(true).write(true).follow(FollowSymlinks::No);
        let lock = dir.open_with(".nexmind-memory-lock", &opts)?.into_std();
        lock.lock()?;
        self.recover_archives(bot)?;
        self.recover_forgotten(bot)?;
        let mut q = self.0.prepare(
            "SELECT id,path,after_hash FROM memory_changes WHERE bot=? AND pending=1 ORDER BY id",
        )?;
        let pending = q
            .query_map([bot], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(q);
        for (id, path, after) in pending {
            let (dir, leaf) = self.memory_location(bot, &path, false)?;
            let current = contents(dir.as_ref(), leaf)?;
            if current.as_deref().map(hash) == after {
                crate::memory_journal::finish(&self.0, bot, id, current.as_deref())?;
            } else {
                self.0
                    .execute("DELETE FROM memory_changes WHERE id=? AND pending=1", [id])?;
            }
        }
        Ok(lock)
    }

    pub fn memory_journal(&self, bot: i64, limit: usize) -> Result<Vec<Value>> {
        if !self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM job_runs WHERE bot=? AND finished IS NULL)",
            [bot],
            |r| r.get::<_, bool>(0),
        )? {
            self.observe_memory(bot, None)?;
        }
        let _lock = self.lock_memory(bot)?;
        crate::memory_journal::list(&self.0, bot, limit.clamp(1, 200))
    }
    pub fn write_memory(
        &self,
        bot: i64,
        path: &str,
        body: Option<&str>,
        expected: Option<&str>,
        via: &str,
    ) -> Result<Value> {
        self.save_memory(bot, path, body, expected, via, None, "")
    }
    pub(crate) fn save_memory(
        &self,
        bot: i64,
        path: &str,
        body: Option<&str>,
        expected: Option<&str>,
        via: &str,
        tool: Option<&crate::memory_update::ToolEdit<'_>>,
        moved: &str,
    ) -> Result<Value> {
        if !allowed(path) {
            return Err(Error::Path);
        }
        if path == INDEX && body.is_none() {
            return Err(Error::IndexDelete);
        }
        let after = body.map(crate::thread_notes::redact);
        if after.as_ref().is_some_and(|t| t.len() > EDIT_BYTES) {
            return Err(Error::TooLarge);
        }
        let _lock = self.lock_memory(bot)?;
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if let Some(tool) = tool {
            crate::memory_update::active(&tx, tool.run)?;
            if crate::memory_update::received(&tx, tool.run, tool.call)?.is_some() {
                return Ok(json!({"ok":true}));
            }
        }
        let (dir, leaf) = self.memory_location(bot, path, after.is_some())?;
        let before = contents(dir.as_ref(), leaf)?;
        if expected.is_some_and(|h| h != hash(before.as_deref().unwrap_or(""))) {
            return Err(Error::Conflict(before.unwrap_or_default()));
        }
        let mut entry = Value::Null;
        if before != after {
            let archive = if moved.is_empty() {
                None
            } else {
                Some(self.stage_archive(&tx, bot, moved, tool.map(|t| t.thread), via)?)
            };
            let id = crate::memory_journal::stage(
                &tx,
                bot,
                path,
                before.as_deref(),
                after.as_deref(),
                via,
            )?;
            if via == "tidy" {
                tx.execute("UPDATE memory_changes SET actor='upkeep' WHERE id=?", [id])?;
            }
            if let Some((archive_id, _)) = &archive {
                tx.execute(
                    "INSERT INTO memory_archive_transfers VALUES(?,?,?)",
                    rusqlite::params![id, archive_id, after.as_deref()],
                )?;
            }
            if let Some(tool) = tool {
                if let Some(fact) = tool.restated {
                    tx.execute(
                        "INSERT INTO memory_restatements VALUES(?,?)",
                        rusqlite::params![id, fact],
                    )?;
                }
                tx.execute("UPDATE memory_changes SET actor='bot' WHERE id=?", [id])?;
                tx.execute(
                    "INSERT INTO memory_change_threads VALUES(?,?)",
                    rusqlite::params![id, tool.thread.wire_id()],
                )?;
                tx.execute(
                    "INSERT INTO pending_memory_tools VALUES(?,?,?,?)",
                    rusqlite::params![id, tool.run, tool.call, tool.response],
                )?;
            }
            tx.commit()?;
            let directory = dir.as_ref().ok_or(Error::Path)?;
            if let Some((archive_id, archive_body)) = archive {
                let (dir, leaf) = self.memory_location(bot, crate::memory_archive::PATH, true)?;
                replace_file(dir.as_ref().ok_or(Error::Path)?, leaf, Some(&archive_body))?;
                crate::memory_journal::finish(&self.0, bot, archive_id, Some(&archive_body))?;
            }
            replace_file(directory, leaf, after.as_deref())?;
            crate::memory_journal::finish(&self.0, bot, id, after.as_deref())?;
            entry = crate::memory_journal::list(&self.0, bot, 1)?
                .into_iter()
                .next()
                .unwrap_or(Value::Null);
        } else {
            if let Some(tool) = tool {
                tx.execute(
                    "INSERT INTO memory_tool_receipts VALUES(?,?,?)",
                    rusqlite::params![tool.run, tool.call, tool.response],
                )?;
                if let Some(fact) = tool.restated {
                    crate::memory_forget::restated(&tx, fact)?;
                }
            }
            tx.commit()?;
        }
        let mut response = doc(path, after.as_deref());
        response["ok"] = json!(true);
        response["entry"] = entry;
        response["overview"] = self.memory_overview(bot)?;
        Ok(response)
    }
    pub(crate) fn shared_notes_prompt(&self, bot: i64) -> rusqlite::Result<Option<String>> {
        if self.search_path().is_none_or(|p| p.as_os_str().is_empty()) {
            return Ok(None);
        }
        let _ = self.observe_memory(bot, None);
        let doc = self
            .memory_file(bot, INDEX)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        let notes = crate::thread_notes::load_with_limits(
            doc["text"].as_str().unwrap_or(""),
            chrono::Local::now().date_naive(),
            200,
            24000,
        );
        Ok((!notes.is_empty())
            .then(|| format!("Durable notes for this bot across conversations:\n{notes}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn files_resolve_inside_their_owner_and_shared_notes_are_loaded_into_prompts()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("workspace.sqlite");
        let mut db = Workspace::open(&db_path)?;
        let owner = db.create_bot("A")?;
        let peer = db.create_bot("B")?;
        let task = db.create_project_task(owner, "Another thread", false, None)?;
        let root = db.memory_root(owner)?;
        assert!(!db.memory_file(owner, INDEX)?["exists"].as_bool().unwrap());
        let saved = db.write_memory(owner, INDEX, Some("Catalog: Teak"), Some(&hash("")), "ui")?;
        assert_eq!(saved["entry"]["kind"], "created");
        assert_eq!(std::fs::read_to_string(root.join(INDEX))?, "Catalog: Teak");
        let second = Workspace::open(&db_path)?;
        for id in [owner, task, peer] {
            let sees = second
                .prompt(id)?
                .iter()
                .any(|m| m["content"].as_str().is_some_and(|s| s.contains("Teak")));
            assert_eq!(sees, id != peer);
        }
        for path in [
            "other",
            "memory/threads/task-1.md",
            "../MEMORY.md",
            "memory/../MEMORY.md",
            "memory/con.md",
            "memory/unsafe:x.md",
        ] {
            assert!(matches!(
                db.write_memory(owner, path, Some("x"), None, "ui"),
                Err(Error::Path)
            ));
        }
        let topic = "memory/交付计划.md";
        let log = "memory/log/2026-01-01.md";
        db.write_memory(owner, topic, Some("Monday"), None, "ui")?;
        db.write_memory(owner, log, Some("Shipped"), None, "ui")?;
        assert!(
            matches!(second.write_memory(owner,topic,Some("Tuesday"),Some(&hash("")),"ui"),Err(Error::Conflict(now)) if now=="Monday")
        );
        let overview = db.memory_overview(owner)?;
        assert_eq!(overview["topics"][0]["path"], topic);
        assert_eq!(overview["logs"][0]["path"], log);
        assert_eq!(db.memory_journal(owner, 100)?.len(), 3);
        let removed = db.write_memory(owner, topic, None, None, "ui")?;
        let change = removed["entry"]["id"].as_str().unwrap().parse()?;
        assert_eq!(second.revert_memory(owner, change)?["text"], "Monday");
        assert!(second.revert_memory(peer, change).is_err());
        assert!(matches!(
            db.write_memory(owner, INDEX, None, None, "ui"),
            Err(Error::IndexDelete)
        ));
        assert!(matches!(
            db.write_memory(owner, INDEX, Some(&"界".repeat(100000)), None, "ui"),
            Err(Error::TooLarge)
        ));
        Ok(())
    }
    #[test]
    fn interrupted_audit_only_exposes_replacements_that_reached_the_filesystem()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let db = Workspace::open(&dir.path().join("app.sqlite"))?;
        let bot = db.create_bot("A")?;
        let root = db.memory_root(bot)?;
        let doc = db.write_memory(bot, INDEX, Some("first"), None, "ui")?;
        assert_eq!(doc["entry"]["added"], 1);
        crate::memory_journal::stage(&db.0, bot, INDEX, Some("first"), Some("second"), "ui")?;
        assert_eq!(db.memory_journal(bot, 20)?.len(), 1);
        crate::memory_journal::stage(&db.0, bot, INDEX, Some("first"), Some("second"), "ui")?;
        std::fs::write(root.join(INDEX), "second")?;
        let recovered = db.memory_journal(bot, 20)?;
        assert_eq!(recovered.len(), 2);
        assert_eq!(recovered[0]["afterHash"], hash("second"));
        Ok(())
    }
    #[test]
    fn disk_changes_are_attributed_at_turn_boundaries_and_remain_separate_from_private_notes()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        use crate::{history::Thread, jobs::End, room::Turn};
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("app.sqlite"))?;
        let bot = db.create_bot("Editor")?;
        let root = db.memory_root(bot)?;
        db.write_memory(bot, INDEX, Some("original"), None, "ui")?;
        db.write_thread_notes(bot, bot, Some("private"), None)?;
        std::fs::write(root.join(INDEX), "changed outside of a turn")?;
        let thread = Thread::Bot(bot);
        let run = db.start_turn(thread, Turn::single(bot))?;
        db.prompt(bot)?;
        std::fs::create_dir(root.join("memory"))?;
        std::fs::write(root.join("memory/Client.md"), "created during turn")?;
        db.end_turn(run, None, End::Completed, "finished")?;
        let rows = db.memory_journal(bot, 20)?;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["via"], "turn");
        assert_eq!(rows[0]["actor"], "bot");
        assert_eq!(rows[0]["threadId"], thread.wire_id());
        assert_eq!(rows[1]["via"], "disk");
        assert_eq!(rows[1]["actor"], "person");
        assert!(
            rows.iter()
                .all(|v| !v["path"].as_str().unwrap().contains("threads/")
                    && v.get("prior").is_none())
        );
        std::fs::remove_file(root.join("memory/Client.md"))?;
        assert_eq!(db.memory_journal(bot, 20)?[0]["kind"], "deleted");
        Ok(())
    }
    #[cfg(unix)]
    #[test]
    fn linked_documents_and_folders_are_rejected()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let db = Workspace::open(&dir.path().join("app.sqlite"))?;
        let bot = db.create_bot("A")?;
        db.write_memory(bot, INDEX, Some("first"), None, "ui")?;
        let root = db.memory_root(bot)?;
        let other = dir.path().join("elsewhere");
        std::fs::create_dir(&other)?;
        std::fs::write(other.join("x.md"), "outside")?;
        std::os::unix::fs::symlink(&other, root.join("memory"))?;
        assert!(db.memory_file(bot, "memory/x.md").is_err());
        assert!(
            db.write_memory(bot, "memory/x.md", Some("changed"), None, "ui")
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(other.join("x.md"))?, "outside");
        Ok(())
    }
}

impl Workspace {
    // External editors use the same Markdown files. The previous observed hash and
    // redacted body survive restarts so a changed file can be described accurately.
    pub(crate) fn observe_memory(
        &self,
        bot: i64,
        thread: Option<crate::history::Thread>,
    ) -> Result<()> {
        use rusqlite::params;
        use std::collections::BTreeMap;
        if self.search_path().is_none_or(|p| p.as_os_str().is_empty())
            || self.memory_dir(bot, "", false)?.is_none()
        {
            return Ok(());
        }
        let _lock = self.lock_memory(bot)?;
        let mut known = self
            .0
            .prepare_cached("SELECT path,hash,bytes,stamp FROM memory_baseline WHERE bot=?")?
            .query_map([bot], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<u64>>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                    ),
                ))
            })?
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
        let mut names = vec![INDEX.to_owned()];
        for sub in ["memory", "memory/log"] {
            for f in self.list_memory_files(bot, sub)? {
                if let Some(path) = f["path"].as_str() {
                    names.push(path.to_owned());
                }
            }
        }
        for path in names {
            let (dir, leaf) = self.memory_location(bot, &path, false)?;
            let Some(dir) = dir else { continue };
            let meta = match dir.symlink_metadata(leaf) {
                Ok(m) if m.is_file() => m,
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            let stamp = meta
                .modified()?
                .into_std()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .min(i64::MAX as u128) as i64;
            let prev = known.remove(&path);
            if prev
                .as_ref()
                .is_some_and(|p| p.1 == Some(meta.len()) && p.2 == Some(stamp))
            {
                continue;
            }
            let Some(current) = contents(Some(&dir), leaf)? else {
                continue;
            };
            if !prev.as_ref().is_some_and(|p| p.0 == hash(&current)) {
                if prev.is_some() || thread.is_some() {
                    let old = prev
                        .as_ref()
                        .map(|_| self.baseline_text(bot, &path))
                        .transpose()?;
                    self.observed_change(
                        bot,
                        &path,
                        prev.as_ref()
                            .zip(old.as_deref())
                            .map(|(p, text)| (p.0.as_str(), text)),
                        Some(&current),
                        thread,
                    )?;
                } else {
                    crate::memory_journal::baseline(&self.0, bot, &path, Some(&current))?;
                }
            }
            self.0.execute(
                "UPDATE memory_baseline SET bytes=?,stamp=? WHERE bot=? AND path=?",
                params![meta.len(), stamp, bot, path],
            )?;
        }
        for (path, (hash, _, _)) in known {
            let old = self.baseline_text(bot, &path)?;
            self.observed_change(bot, &path, Some((&hash, &old)), None, thread)?;
        }
        Ok(())
    }
    fn baseline_text(&self, bot: i64, path: &str) -> rusqlite::Result<String> {
        self.0
            .prepare_cached("SELECT body FROM memory_baseline WHERE bot=? AND path=?")?
            .query_row(rusqlite::params![bot, path], |r| r.get(0))
    }
    fn observed_change(
        &self,
        bot: i64,
        path: &str,
        prev: Option<(&str, &str)>,
        now: Option<&str>,
        thread: Option<crate::history::Thread>,
    ) -> Result<()> {
        use rusqlite::params;
        let via = if thread.is_some() { "turn" } else { "disk" };
        let tx = self.0.unchecked_transaction()?;
        let id = crate::memory_journal::stage(&tx, bot, path, prev.map(|p| p.1), now, via)?;
        if let Some((old_hash, body)) = prev {
            tx.execute(
                "UPDATE memory_changes SET previous_hash=?,revertible=? WHERE id=?",
                params![old_hash, hash(body) == old_hash, id],
            )?;
        }
        if let Some(thread) = thread {
            tx.execute("UPDATE memory_changes SET actor='bot' WHERE id=?", [id])?;
            tx.execute(
                "INSERT INTO memory_change_threads VALUES(?,?)",
                params![id, thread.wire_id()],
            )?;
        }
        tx.commit()?;
        crate::memory_journal::finish(&self.0, bot, id, now)
    }
}

impl Workspace {
    pub(crate) fn flush_restored_memory(&self, bot: i64) -> Result<()> {
        if !self
            .0
            .prepare_cached("SELECT 1 FROM restore_memory WHERE bot=? LIMIT 1")?
            .exists([bot])?
        {
            return Ok(());
        }
        let tx = if self.0.is_autocommit() {
            Some(rusqlite::Transaction::new_unchecked(
                &self.0,
                rusqlite::TransactionBehavior::Immediate,
            )?)
        } else {
            None
        };
        let root = self.bot_memory_path(bot)?;
        {
            let mut stmt = self
                .0
                .prepare_cached("SELECT path,body FROM restore_memory WHERE bot=? ORDER BY path")?;
            let mut rows = stmt.query([bot])?;
            while let Some(r) = rows.next()? {
                let path: String = r.get(0)?;
                if !allowed(&path) {
                    return Err(Error::Path);
                }
                let (sub, leaf) = path.rsplit_once('/').unwrap_or(("", &path));
                let dir = Self::open_memory_dir(&root, sub, true)?.ok_or(Error::Path)?;
                let text: String = r.get(1)?;
                if let Some(existing) = contents(Some(&dir), leaf)? {
                    if existing != text {
                        return Err(Error::Io(io::Error::other(
                            "恢复目标已被修改，已保留现有文件和待恢复内容",
                        )));
                    }
                } else {
                    replace_file(&dir, leaf, Some(&text))?;
                }
            }
        }
        self.0
            .execute("DELETE FROM restore_memory WHERE bot=?", [bot])?;
        if let Some(tx) = tx {
            tx.commit()?;
        }
        Ok(())
    }
}
