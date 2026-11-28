use crate::{Workspace, history::Thread};
use rusqlite::{Transaction, blob::ZeroBlob, params};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

const FILE_LIMIT: u64 = 100 * 1024 * 1024;
const IMAGE_LIMIT: u64 = 10 * 1024 * 1024;

pub(crate) fn attachment_type(ext: &str) -> Option<(&str, &'static str)> {
    let ext = match ext {
        "jpeg" => "jpg",
        "oga" => "ogg",
        _ => ext,
    };
    let mime = match ext {
        "jpg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "opus" => "audio/opus",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        "rtf" => "application/rtf",
        "zip" => "application/zip",
        "rar" => "application/vnd.rar",
        "7z" => "application/x-7z-compressed",
        "tar" => "application/x-tar",
        "gz" => "application/gzip",
        "tgz" => "application/x-compressed-tar",
        "bz2" => "application/x-bzip2",
        "xz" => "application/x-xz",
        _ => return None,
    };
    Some((ext, mime))
}
pub(crate) fn initialize(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS draft_files(
        id INTEGER PRIMARY KEY AUTOINCREMENT, dm INTEGER REFERENCES direct_threads(id) ON DELETE CASCADE,
        room INTEGER REFERENCES room_threads(id) ON DELETE CASCADE, name TEXT NOT NULL, content BLOB NOT NULL,
        CHECK((dm IS NULL) <> (room IS NULL)));
        CREATE INDEX IF NOT EXISTS draft_files_dm ON draft_files(dm,id) WHERE dm IS NOT NULL;
        CREATE INDEX IF NOT EXISTS draft_files_room ON draft_files(room,id) WHERE room IS NOT NULL;
        CREATE TABLE IF NOT EXISTS sent_files(file INTEGER PRIMARY KEY REFERENCES draft_files(id) ON DELETE CASCADE,
            path TEXT NOT NULL UNIQUE);
        CREATE TABLE IF NOT EXISTS attached_file_calls(run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE, call TEXT NOT NULL, file INTEGER NOT NULL REFERENCES draft_files(id) ON DELETE CASCADE, dm INTEGER, PRIMARY KEY(run,call));
        CREATE TABLE IF NOT EXISTS draft_images(file INTEGER PRIMARY KEY REFERENCES draft_files(id) ON DELETE CASCADE, extension TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS queued_file_captions(line INTEGER PRIMARY KEY REFERENCES channel_queue(id) ON DELETE CASCADE,
            caption TEXT NOT NULL);")?;
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('attached_file_calls') WHERE name='room')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        tx.execute("ALTER TABLE attached_file_calls ADD COLUMN room INTEGER REFERENCES channel_messages(id) ON DELETE SET NULL",[])?;
    }
    tx.execute_batch("CREATE INDEX IF NOT EXISTS attachment_call_dm ON attached_file_calls(dm) WHERE dm IS NOT NULL;
        CREATE INDEX IF NOT EXISTS attachment_call_room ON attached_file_calls(room) WHERE room IS NOT NULL;")
}

#[derive(Debug, PartialEq)]
pub struct DraftFile {
    pub id: i64,
    pub name: String,
    pub bytes: u64,
}

/// A file selected in a chat that has no durable thread yet.
pub struct PendingFile {
    _directory: tempfile::TempDir,
    image_bytes: Option<u64>,
    pub path: std::path::PathBuf,
}

impl PendingFile {
    /// Returns the excluded filename when the draft has no room for this image.
    pub fn add_to(self, draft: &mut Vec<Self>) -> Result<(), String> {
        if let Some(bytes) = self.image_bytes {
            let images = draft.iter().filter_map(|file| file.image_bytes);
            if images.clone().count() >= 10 || images.sum::<u64>() + bytes > 4 * IMAGE_LIMIT {
                return Err(self
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned());
            }
        }
        draft.push(self);
        Ok(())
    }
    pub fn capture(path: &Path) -> io::Result<Self> {
        let mut source = File::open(path)?;
        let metadata = source.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::other("请选择普通文件"));
        }
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let image = matches!(ext.as_str(), "png" | "webp" | "gif" | "jpeg" | "jpg");
        if image && metadata.len() > IMAGE_LIMIT {
            return Err(io::Error::other("每张图片最多 10 MiB"));
        }
        if metadata.len() > FILE_LIMIT {
            return Err(io::Error::other("每个文件最多 100 MiB"));
        }
        let directory = tempfile::tempdir()?;
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::other("请选择文件"))?;
        let path = directory.path().join(name);
        let mut output = File::create_new(&path)?;
        let bytes = metadata.len();
        if io::copy(&mut source.by_ref().take(bytes), &mut output)? != bytes
            || source.read(&mut [0])? != 0
        {
            return Err(io::Error::other("文件大小已改变，请重新添加"));
        }
        Ok(Self {
            _directory: directory,
            image_bytes: image.then_some(bytes),
            path,
        })
    }
}
fn owner(thread: Thread) -> (&'static str, i64) {
    match thread {
        Thread::Bot(id) => ("dm", id),
        Thread::Channel(id) => ("room", id),
    }
}

impl Workspace {
    pub(crate) fn read_attachment(
        &self,
        run: i64,
        path: &str,
        encoding: &str,
    ) -> rusqlite::Result<String> {
        use base64::Engine;
        const READ_LIMIT: usize = 10 * 1024 * 1024;
        if !matches!(encoding, "utf8" | "base64") {
            return Ok("encoding must be utf8 or base64.".into());
        }
        use rusqlite::OptionalExtension;
        let wire: String = self.0.query_row("SELECT r.thread FROM job_runs r JOIN visible_bots b ON b.id=r.bot WHERE r.id=? AND r.finished IS NULL AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=r.id)", [run], |r| r.get(0))?;
        let thread = Thread::from_wire(&wire).ok_or(rusqlite::Error::InvalidQuery)?;
        let (column, owner) = owner(thread);
        let query = format!(
            "SELECT CASE WHEN length(d.content)<=?3 THEN d.content END FROM draft_files d JOIN sent_files s ON s.file=d.id WHERE d.{column}=?1 AND s.path=?2"
        );
        let result = self
            .0
            .query_row(&query, params![owner, path, READ_LIMIT], |row| {
                row.get::<_, Option<Vec<u8>>>(0)
            })
            .optional()?;
        Ok(match result {
            None => "Attachment unavailable in this conversation.".into(),
            Some(None) => "Attachment exceeds the read limit of 10 MiB.".into(),
            Some(Some(bytes)) if encoding == "base64" => {
                base64::engine::general_purpose::STANDARD.encode(bytes)
            }
            Some(Some(bytes)) => String::from_utf8(bytes).unwrap_or_else(|_| {
                "Attachment is not plain text. Read it with encoding base64.".into()
            }),
        })
    }
    pub(crate) fn attach_sent_file(
        &mut self,
        run: i64,
        call: &str,
        path: &str,
        requested_name: Option<&str>,
    ) -> rusqlite::Result<String> {
        use rusqlite::OptionalExtension;
        let tx = Transaction::new_unchecked(&self.0, rusqlite::TransactionBehavior::Immediate)?;
        let (wire,bot): (String,i64) = tx.query_row("SELECT r.thread,r.bot FROM job_runs r JOIN visible_bots b ON b.id=r.bot
            WHERE r.id=?1 AND r.finished IS NULL AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=?1)",[run],|r| Ok((r.get(0)?,r.get(1)?)))?;
        let thread = Thread::from_wire(&wire).ok_or(rusqlite::Error::InvalidQuery)?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM attached_file_calls WHERE run=? AND call=?)",
            params![run, call],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok("File already sent.".into());
        }
        let (column, key) = owner(thread);
        let query = format!("SELECT f.id,f.name,i.file IS NOT NULL FROM sent_files s JOIN draft_files f ON f.id=s.file
            LEFT JOIN draft_images i ON i.file=f.id WHERE s.path=? AND f.{column}=?");
        let saved = tx
            .query_row(&query, params![path, key], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, bool>(2)?,
                ))
            })
            .optional()?;
        let imported = saved.is_none();
        let (file, name, image, stored_path) = match saved {
            Some((id, name, image)) => (id, name, image, path.to_owned()),
            None => match self.import_workspace_file(&tx, thread, bot, path) {
                Ok(file) => file,
                Err(reason) => return Ok(reason),
            },
        };
        let path = stored_path.as_str();
        let display = requested_name
            .unwrap_or("")
            .trim()
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(&name);
        let (file, path) = if display == name {
            (file, stored_path)
        } else if imported {
            tx.execute(
                "UPDATE draft_files SET name=? WHERE id=?",
                params![display, file],
            )?;
            (file, stored_path)
        } else {
            copy_sent_file_record(&tx, thread, file, path, display)?
        };
        let (dm, room) = crate::person_messages::insert_tool_message(
            &tx,
            thread,
            bot,
            &file_tag(&path, display, image),
        )?;
        tx.execute(
            "INSERT INTO attached_file_calls(run,call,file,dm,room) VALUES(?,?,?,?,?)",
            params![run, call, file, dm, room],
        )?;
        tx.commit()?;
        Ok("File sent.".into())
    }
}

impl Workspace {
    fn import_workspace_file(
        &self,
        tx: &Transaction,
        thread: Thread,
        bot: i64,
        input: &str,
    ) -> Result<(i64, String, bool, String), String> {
        use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
        use std::path::Component;
        let unavailable = || "File unavailable in this conversation.".to_owned();
        let root = self.memory_root(bot).map_err(|_| unavailable())?;
        let input = if input.starts_with("file:") {
            reqwest::Url::parse(input)
                .ok()
                .and_then(|u| u.to_file_path().ok())
                .ok_or_else(unavailable)?
        } else {
            Path::new(input).to_owned()
        };
        let relative = if input.is_absolute() {
            input.strip_prefix(&root).map_err(|_| unavailable())?
        } else {
            &input
        };
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(unavailable());
        }
        let name = relative
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(unavailable)?;
        let ext = relative
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let sub = relative
            .parent()
            .and_then(Path::to_str)
            .unwrap_or("")
            .replace(std::path::MAIN_SEPARATOR, "/");
        let dir = Self::open_memory_dir(&root, &sub, false)
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
        let mut opts = cap_std::fs::OpenOptions::new();
        opts.read(true).follow(FollowSymlinks::No);
        if !dir.symlink_metadata(name).is_ok_and(|m| m.is_file()) {
            return Err(unavailable());
        }
        let mut source = dir.open_with(name, &opts).map_err(|_| unavailable())?;
        let meta = source.metadata().map_err(|_| unavailable())?;
        if !meta.is_file() {
            return Err(unavailable());
        }
        let (ext, mime) = attachment_type(&ext).ok_or("Unsupported attachment type.")?;
        let image = mime.starts_with("image/");
        let bytes = meta.len();
        if bytes > if image { IMAGE_LIMIT } else { FILE_LIMIT } {
            return Err("Attachment exceeds size limit.".into());
        }
        let (column, key) = owner(thread);
        let failure = |e: rusqlite::Error| e.to_string();
        tx.execute(
            &format!("INSERT INTO draft_files({column},name,content) VALUES(?,?,?)"),
            params![key, name, ZeroBlob(bytes as i32)],
        )
        .map_err(failure)?;
        let id = tx.last_insert_rowid();
        let mut blob = tx
            .blob_open("main", "draft_files", "content", id, false)
            .map_err(failure)?;
        if io::copy(&mut source.by_ref().take(bytes), &mut blob).map_err(|e| e.to_string())?
            != bytes
            || source.read(&mut [0]).map_err(|e| e.to_string())? != 0
        {
            return Err("File size changed while attaching.".into());
        }
        blob.close().map_err(failure)?;
        if image {
            tx.execute("INSERT INTO draft_images VALUES(?,?)", params![id, ext])
                .map_err(failure)?;
        }
        let path = format!("attachments/{}.{ext}", uuid::Uuid::new_v4());
        tx.execute("INSERT INTO sent_files VALUES(?,?)", params![id, path])
            .map_err(failure)?;
        Ok((id, name.to_owned(), image, path))
    }
}
pub(crate) fn report_files(
    tx: &Transaction,
    run: i64,
    destination: i64,
    text: &str,
) -> rusqlite::Result<String> {
    let mut stmt = tx.prepare(
        "SELECT f.id,f.name,s.path,i.file IS NOT NULL
        FROM routine_runs r JOIN attached_file_calls a ON a.run=r.job
        JOIN draft_files f ON f.id=a.file AND f.dm=r.thread JOIN sent_files s ON s.file=f.id
        LEFT JOIN draft_images i ON i.file=f.id WHERE r.id=? ORDER BY a.rowid",
    )?;
    let files = stmt.query_map([run], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, bool>(3)?,
        ))
    })?;
    let mut body = text.to_owned();
    for file in files {
        let (id, name, path, image) = file?;
        let (_, path) = copy_sent_file_record(tx, Thread::Bot(destination), id, &path, &name)?;
        body.push_str("\n\n");
        body.push_str(&file_tag(&path, &name, image));
    }
    Ok(body)
}

fn copy_sent_file_record(
    tx: &Transaction,
    destination: Thread,
    file: i64,
    path: &str,
    display: &str,
) -> rusqlite::Result<(i64, String)> {
    let (column, key) = owner(destination);
    tx.execute(&format!("INSERT INTO draft_files({column},name,content) SELECT ?,?,content FROM draft_files WHERE id=?"),
        params![key,display,file])?;
    let copy = tx.last_insert_rowid();
    tx.execute("INSERT INTO draft_images(file,extension) SELECT ?,extension FROM draft_images WHERE file=?",params![copy,file])?;
    let ext = path.rsplit_once('.').map_or("bin", |(_, ext)| ext);
    let new_path = format!("attachments/{}.{ext}", uuid::Uuid::new_v4());
    tx.execute(
        "INSERT INTO sent_files(file,path) VALUES(?,?)",
        params![copy, new_path],
    )?;
    Ok((copy, new_path))
}
impl crate::person_messages::ToolRun {
    pub(crate) async fn input_images(
        &self,
        message: Option<&serde_json::Value>,
    ) -> Result<Vec<(&'static str, String)>, String> {
        self.read_turn_images(message, false).await
    }

    pub(crate) async fn read_turn_images(
        &self,
        message: Option<&serde_json::Value>,
        http_images: bool,
    ) -> Result<Vec<(&'static str, String)>, String> {
        let Some(body) = message
            .filter(|m| m["role"] == "user")
            .and_then(|m| m["content"].as_str())
            .filter(|s| s.contains("<attached-image"))
        else {
            return Ok(Vec::new());
        };
        let run = self.clone();
        let body = body.to_owned();
        tokio::task::spawn_blocking(move || {
            use base64::Engine;
            let db = Workspace(
                rusqlite::Connection::open_with_flags(
                    &run.path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )
                .map_err(|e| e.to_string())?,
            );
            let wire: String =
                db.0.query_row(
                    "SELECT thread FROM job_runs WHERE id=? AND finished IS NULL",
                    [run.run],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            let thread = Thread::from_wire(&wire).ok_or("无效的会话标识")?;
            let mut result = Vec::new();
            let mut total = 0;
            let mut url_bytes = 0;
            let mut seen = std::collections::HashSet::new();
            for (path, image, _) in attachment_lines(&body) {
                if !image {
                    continue;
                }
                if !seen.insert(path) {
                    continue;
                }
                use rusqlite::OptionalExtension;
                let Some(bytes) = db
                    .sent_image(thread, path)
                    .optional()
                    .map_err(|e| e.to_string())?
                else {
                    continue;
                };
                total += bytes.len();
                if result.len() >= 10 || total > 40 * 1024 * 1024 {
                    return Err("本回合图片超出容量限制".into());
                }
                let mime = match path.rsplit('.').next() {
                    Some("jpg") => "image/jpeg",
                    Some("png") => "image/png",
                    Some("gif") => "image/gif",
                    Some("webp") => "image/webp",
                    _ => return Err("无法识别图片格式".into()),
                };
                if http_images {
                    validate_chat_image(mime, &bytes)?;
                    url_bytes += "data:;base64,".len() + mime.len() + bytes.len().div_ceil(3) * 4;
                    if url_bytes > 32 * 1024 * 1024 {
                        return Err("本回合图片编码后超过 32 MiB，请减少图片后重试".into());
                    }
                }
                result.push((
                    mime,
                    base64::engine::general_purpose::STANDARD.encode(bytes),
                ));
            }
            Ok(result)
        })
        .await
        .map_err(|e| e.to_string())?
    }
}
pub(crate) fn attachment_lines(text: &str) -> Vec<(&str, bool, std::ops::Range<usize>)> {
    use markdown::mdast::Node;
    use std::sync::LazyLock;
    static TAG: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r#"^<attached-(image|file)[\t ]+path="(attachments/[^"\r\n]+)"(?:[\t ]+name="[^"\r\n]*")?[\t ]*/>$"#
    ).unwrap()
    });
    let Ok(root) = markdown::to_mdast(text, &markdown::ParseOptions::default()) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    let mut pending = vec![&root];
    while let Some(node) = pending.pop() {
        if let Node::Html(html) = node {
            let Some(pos) = &html.position else { continue };
            let before = &text[..pos.start.offset];
            let after = &text[pos.end.offset..];
            if before.rsplit('\n').next().unwrap_or("").trim().is_empty()
                && after.split('\n').next().unwrap_or("").trim().is_empty()
                && let Some(captures) = TAG.captures(&text[pos.start.offset..pos.end.offset])
            {
                let start = before.rfind('\n').map_or(0, |at| at + 1);
                let end = after
                    .find('\n')
                    .map_or(text.len(), |at| pos.end.offset + at + 1);
                paths.push((
                    captures.get(2).unwrap().as_str(),
                    &captures[1] == "image",
                    start..end,
                ));
            }
        } else if let Some(children) = node.children() {
            pending.extend(children.iter().rev());
        }
    }
    paths
}
fn validate_chat_image(mime: &str, bytes: &[u8]) -> Result<(), String> {
    let valid = match mime {
        "image/png" => {
            bytes.len() >= 33
                && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                && &bytes[12..16] == b"IHDR"
        }
        "image/jpeg" => bytes.len() >= 4 && bytes.starts_with(&[0xff, 0xd8, 0xff]),
        "image/gif" => {
            bytes.len() >= 13 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"))
        }
        "image/webp" => bytes.len() >= 16 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP",
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(format!("图片内容与 {mime} 格式不符，请重新选择图片"))
    }
}
impl Workspace {
    pub fn open_read_only(database: &Path) -> rusqlite::Result<Self> {
        rusqlite::Connection::open_with_flags(database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map(Self)
    }
    pub fn read_sent_image(
        database: &Path,
        thread: Thread,
        reference: &str,
    ) -> rusqlite::Result<Vec<u8>> {
        Self::open_read_only(database)?.sent_image(thread, reference)
    }
    fn sent_image(&self, thread: Thread, reference: &str) -> rusqlite::Result<Vec<u8>> {
        let (column, key) = owner(thread);
        self.0.query_row(&format!("SELECT content FROM sent_files s JOIN draft_files d ON d.id=s.file
            JOIN draft_images i ON i.file=d.id WHERE {column}=? AND s.path=? AND length(content)<=?"),
            params![key,reference,IMAGE_LIMIT], |row| row.get(0))
    }
    pub fn transcript_files<'a>(
        &self,
        thread: Thread,
        text: &'a str,
    ) -> rusqlite::Result<(std::borrow::Cow<'a, str>, Vec<(String, String, bool)>)> {
        self.split_transcript_files(thread, text, true)
    }
    pub(crate) fn split_transcript_files<'a>(
        &self,
        thread: Thread,
        text: &'a str,
        trim: bool,
    ) -> rusqlite::Result<(std::borrow::Cow<'a, str>, Vec<(String, String, bool)>)> {
        split_files(&self.0, thread, text, trim)
    }
    pub fn preview_sent_text(
        database: &Path,
        thread: Thread,
        path: &str,
    ) -> Result<String, String> {
        use rusqlite::OptionalExtension;
        let db = Self::open_read_only(database).map_err(|e| e.to_string())?;
        let (column, key) = owner(thread);
        let bytes =
            db.0.query_row(
                &format!(
                    "SELECT CASE WHEN length(content)<=26214400 THEN content END
            FROM draft_files JOIN sent_files ON file=id WHERE {column}=? AND path=?"
                ),
                params![key, path],
                |r| r.get::<_, Option<Vec<u8>>>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or("当前会话中的附件已不可用")?
            .ok_or("文件超过 25 MiB 预览上限")?;
        if bytes.contains(&0) {
            return Err("无法读取文件的文本编码".into());
        }
        match String::from_utf8(bytes) {
            Ok(mut text) => {
                if text.starts_with('\u{feff}') {
                    text.drain(..3);
                }
                Ok(text)
            }
            Err(error) => Ok(encoding_rs::WINDOWS_1252
                .decode_without_bom_handling(error.as_bytes())
                .0
                .into_owned()),
        }
    }
    pub fn copy_sent_file(
        &self,
        thread: Thread,
        path: &str,
        output: &mut impl io::Write,
    ) -> Result<u64, Box<dyn std::error::Error + Send + Sync>> {
        let (column, key) = owner(thread);
        use rusqlite::OptionalExtension;
        let id = self.0.query_row(&format!("SELECT file FROM sent_files JOIN draft_files ON id=file WHERE {column}=? AND path=?"),
            params![key,path], |row| row.get(0)).optional()?.ok_or("当前会话中的附件已不可用")?;
        let mut bytes = self
            .0
            .blob_open("main", "draft_files", "content", id, true)?;
        Ok(io::copy(&mut bytes, output)?)
    }
    pub fn stage_draft_file(
        &mut self,
        thread: Thread,
        path: &Path,
    ) -> Result<DraftFile, Box<dyn std::error::Error + Send + Sync>> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let file = Self::stage_file_in(&tx, thread, path)?;
        tx.commit()?;
        Ok(file)
    }

    pub(crate) fn stage_file_in(
        tx: &Transaction,
        thread: Thread,
        path: &Path,
    ) -> Result<DraftFile, Box<dyn std::error::Error + Send + Sync>> {
        let name = path
            .file_name()
            .ok_or("请选择文件")?
            .to_string_lossy()
            .into_owned();
        let mut source = File::open(path)?;
        let metadata = source.metadata()?;
        if !metadata.is_file() {
            return Err("请选择普通文件".into());
        }
        let bytes = metadata.len();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let image = match ext.as_str() {
            "png" | "webp" | "gif" => Some(ext.as_str()),
            "jpeg" | "jpg" => Some("jpg"),
            _ => None,
        };
        if image.is_some() && bytes > IMAGE_LIMIT {
            return Err("每张图片最多 10 MiB".into());
        }
        if bytes > FILE_LIMIT {
            return Err("每个文件最多 100 MiB".into());
        }
        let (column, key) = owner(thread);
        if image.is_some() {
            let (count,total):(u64,u64) = tx.query_row(&format!("SELECT count(*),coalesce(sum(length(content)),0) FROM draft_files d JOIN draft_images i ON i.file=d.id WHERE {column}=? AND d.id NOT IN (SELECT file FROM sent_files)"),[key],|r|Ok((r.get(0)?,r.get(1)?)))?;
            if count >= 10 || total + bytes > 4 * IMAGE_LIMIT {
                return Err("每条消息最多 10 张图片，共计 40 MiB".into());
            }
        }
        tx.execute(
            &format!("INSERT INTO draft_files({column},name,content) VALUES(?,?,?)"),
            params![key, name, ZeroBlob(bytes as i32)],
        )?;
        let id = tx.last_insert_rowid();
        if let Some(ext) = image {
            tx.execute("INSERT INTO draft_images VALUES(?,?)", params![id, ext])?;
        }
        {
            let mut blob = tx.blob_open("main", "draft_files", "content", id, false)?;
            if io::copy(&mut source.by_ref().take(bytes), &mut blob)? != bytes
                || source.read(&mut [0])? != 0
            {
                return Err("文件大小已改变，请重新添加".into());
            }
            blob.close()?;
        }
        Ok(DraftFile { id, name, bytes })
    }

    pub fn draft_files(&self, thread: Thread) -> rusqlite::Result<Vec<DraftFile>> {
        let (column, key) = owner(thread);
        let mut stmt = self.0.prepare_cached(&format!(
            "SELECT id,name,length(content) FROM draft_files WHERE {column}=? AND id NOT IN (SELECT file FROM sent_files) ORDER BY id"
        ))?;
        stmt.query_map([key], |r| {
            Ok(DraftFile {
                id: r.get(0)?,
                name: r.get(1)?,
                bytes: r.get(2)?,
            })
        })?
        .collect()
    }

    pub fn remove_draft_file(&self, thread: Thread, id: i64) -> rusqlite::Result<bool> {
        let (column, key) = owner(thread);
        Ok(self.0.execute(
            &format!("DELETE FROM draft_files WHERE {column}=? AND id=? AND id NOT IN (SELECT file FROM sent_files)"),
            [key, id],
        )? == 1)
    }

    pub fn enqueue_file_draft(
        &mut self,
        bot_thread: i64,
        text: &str,
        reply: Option<i64>,
        files: &[DraftFile],
    ) -> rusqlite::Result<i64> {
        self.enqueue_direct_draft(bot_thread, text, reply, files, false)
    }

    pub fn enqueue_desktop_draft(
        &mut self,
        bot_thread: i64,
        text: &str,
        reply: Option<i64>,
        files: &[DraftFile],
    ) -> rusqlite::Result<i64> {
        self.enqueue_direct_draft(bot_thread, text, reply, files, true)
    }

    fn enqueue_direct_draft(
        &mut self,
        bot_thread: i64,
        text: &str,
        reply: Option<i64>,
        files: &[DraftFile],
        desktop: bool,
    ) -> rusqlite::Result<i64> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let line = Self::enqueue_direct_draft_in(&tx, bot_thread, text, reply, files, desktop)?;
        tx.commit()?;
        Ok(line)
    }

    pub(crate) fn enqueue_direct_draft_in(
        tx: &Transaction,
        bot_thread: i64,
        text: &str,
        reply: Option<i64>,
        files: &[DraftFile],
        desktop: bool,
    ) -> rusqlite::Result<i64> {
        let body = if desktop && files.is_empty() {
            text.to_owned()
        } else {
            compose_files(tx, Thread::Bot(bot_thread), text, files)?
        };
        let line = crate::queue::enqueue(tx, Thread::Bot(bot_thread), &body, reply, &[])?;
        if desktop {
            tx.execute("INSERT INTO desktop_draft_lines VALUES(?)", [line])?;
        }
        tx.execute(
            "DELETE FROM bot_drafts WHERE owner=? AND body=?",
            params![bot_thread, text],
        )?;
        Ok(line)
    }
}

pub(crate) fn compose_files(
    tx: &Transaction,
    thread: Thread,
    text: &str,
    files: &[DraftFile],
) -> rusqlite::Result<String> {
    let (column, key) = owner(thread);
    let mut parts = Vec::new();
    if !text.trim().is_empty() {
        parts.push(text.trim().to_owned());
    }
    for file in files {
        let extension = Path::new(&file.name)
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
            .unwrap_or("bin");
        use rusqlite::OptionalExtension;
        let image: Option<String> = tx
            .query_row(
                "SELECT extension FROM draft_images WHERE file=?",
                [file.id],
                |r| r.get(0),
            )
            .optional()?;
        let extension = image.as_deref().unwrap_or(extension);
        let path = format!("attachments/{}.{extension}", uuid::Uuid::new_v4());
        let inserted = tx.execute(&format!("INSERT INTO sent_files(file,path) SELECT id,? FROM draft_files WHERE {column}=? AND id=? AND name=?"),
                params![path,key,file.id,file.name])?;
        if inserted != 1 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        parts.push(file_tag(&path, &file.name, image.is_some()));
    }
    Ok(parts.join("\n\n"))
}

pub(crate) fn split_files<'a>(
    db: &rusqlite::Connection,
    thread: Thread,
    text: &'a str,
    trim: bool,
) -> rusqlite::Result<(std::borrow::Cow<'a, str>, Vec<(String, String, bool)>)> {
    use rusqlite::OptionalExtension;
    let mut files = Vec::new();
    if !text.contains("<attached-") {
        return Ok((text.into(), files));
    }
    let (column, key) = owner(thread);
    let mut display = String::new();
    let mut cursor = 0;
    let mut query = db.prepare_cached(&format!("SELECT name,extension IS NOT NULL FROM sent_files s JOIN draft_files ON id=s.file LEFT JOIN draft_images i ON i.file=id WHERE {column}=? AND path=?"))?;
    for (path, image, range) in attachment_lines(text) {
        let record = query
            .query_row(params![key, path], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
            })
            .optional()?;
        if let Some((name, stored_image)) = record
            && image == stored_image
        {
            display.push_str(&text[cursor..range.start]);
            cursor = range.end;
            files.push((path.to_owned(), name, image));
        }
    }
    if files.is_empty() {
        return Ok((text.into(), files));
    }
    display.push_str(&text[cursor..]);
    Ok((
        if trim {
            display.trim().to_owned()
        } else {
            display
        }
        .into(),
        files,
    ))
}

fn file_tag(path: &str, name: &str, image: bool) -> String {
    let name = name
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\t', "&#9;")
        .replace('\r', "&#13;")
        .replace('\n', "&#10;");
    let kind = if image { "image" } else { "file" };
    format!(r#"<attached-{kind} path="{path}" name="{name}" />"#)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_image_quotas_release_after_removal_and_allow_other_files() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("slide.PNG");
        File::create(&path)?;
        let mut draft = Vec::new();
        for _ in 0..10 {
            PendingFile::capture(&path)?.add_to(&mut draft).unwrap();
        }
        assert_eq!(
            PendingFile::capture(&path)?.add_to(&mut draft),
            Err("slide.PNG".into())
        );
        let text = dir.path().join("notes.txt");
        File::create(&text)?;
        PendingFile::capture(&text)?.add_to(&mut draft).unwrap();
        draft.remove(0);
        PendingFile::capture(&path)?.add_to(&mut draft).unwrap();
        draft.clear();
        File::create(&path)?.set_len(IMAGE_LIMIT)?;
        for _ in 0..4 {
            PendingFile::capture(&path)?.add_to(&mut draft).unwrap();
        }
        File::create(&path)?.set_len(1)?;
        assert!(PendingFile::capture(&path)?.add_to(&mut draft).is_err());
        Ok(())
    }
    #[test]
    fn read_file_only_reads_sent_content_in_the_running_conversation() -> crate::jobs::JobResult<()>
    {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("db"))?;
        let bot = db.create_bot("Reader")?;
        let other = db.create_bot("Other")?;
        let run = db.start_turn(Thread::Bot(bot), crate::room::Turn::single(bot))?;
        for (owner, path) in [
            (bot, "attachments/own.txt"),
            (other, "attachments/foreign.txt"),
        ] {
            let file = db.0.query_row(
                "INSERT INTO draft_files(dm,name,content) VALUES(?,'proof.txt',?) RETURNING id",
                params![owner, b"sample"],
                |r| r.get::<_, i64>(0),
            )?;
            db.0.execute(
                "INSERT INTO sent_files(file,path) VALUES(?,?)",
                params![file, path],
            )?;
        }
        assert_eq!(
            db.read_attachment(run.id(), "attachments/own.txt", "utf8")?,
            "sample"
        );
        let path = "attachments/own.txt";
        db.0.execute("UPDATE draft_files SET content=x'00FF' WHERE dm=?", [bot])?;
        assert!(
            db.read_attachment(run.id(), path, "utf8")?
                .contains("encoding base64")
        );
        assert_eq!(db.read_attachment(run.id(), path, "base64")?, "AP8=");
        for len in [10 * 1024 * 1024, 10 * 1024 * 1024 + 1] {
            db.0.execute(
                "UPDATE draft_files SET content=zeroblob(?) WHERE dm=?",
                params![len, bot],
            )?;
            let result = db.read_attachment(run.id(), path, "utf8")?;
            if len == 10 * 1024 * 1024 {
                assert_eq!(result.len(), len);
            } else {
                assert!(result.contains("exceeds"));
            }
        }
        for path in ["attachments/foreign.txt", "../proof.txt"] {
            assert_eq!(
                db.read_attachment(run.id(), path, "utf8")?,
                "Attachment unavailable in this conversation."
            );
        }
        Ok(())
    }
    #[test]
    fn markdown_preview_decodes_saved_bytes_in_their_own_thread() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let database = dir.path().join("notes.db");
        let db = Workspace::open(&database)?;
        let bot = db.create_bot("Writer")?;
        let other = Thread::Bot(db.create_bot("Other")?);
        let thread = Thread::Bot(bot);
        let path = "attachments/sample.md";
        db.0.execute(
            "INSERT INTO draft_files(dm,name,content) VALUES(?,'sample.md',X'')",
            [bot],
        )?;
        let file = db.0.last_insert_rowid();
        db.0.execute(
            "INSERT INTO sent_files(file,path) VALUES(?,?)",
            params![file, path],
        )?;
        for (bytes, expected) in [
            (&b"\xef\xbb\xbfhello"[..], Some("hello")),
            ("中文".as_bytes(), Some("中文")),
            (&b"\x93caf\xe9\x94 \x80"[..], Some("“café” €")),
            (&b"A\0B"[..], None),
            (&b"\xff\xfeA\0"[..], None),
        ] {
            db.0.execute(
                "UPDATE draft_files SET content=? WHERE id=?",
                params![bytes, file],
            )?;
            assert_eq!(
                Workspace::preview_sent_text(&database, thread, path)
                    .ok()
                    .as_deref(),
                expected
            );
            assert!(Workspace::preview_sent_text(&database, other, path).is_err());
        }
        Ok(())
    }
    #[test]
    fn workspace_media_alias_and_import_limits() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("db"))?;
        let bot = db.create_bot("Reporter")?;
        let thread = Thread::Bot(bot);
        let run = db.start_turn(thread, crate::room::Turn::single(bot))?;
        let root = db.memory_root(bot)?;
        std::fs::create_dir_all(&root)?;
        for (name, limit) in [("large.png", IMAGE_LIMIT), ("large.pdf", FILE_LIMIT)] {
            File::create(root.join(name))?.set_len(limit + 1)?;
            assert_eq!(
                db.attach_sent_file(run.id(), name, name, None)?,
                "Attachment exceeds size limit."
            );
        }
        for (name, ext, mime) in [
            ("voice.OGA", "ogg", "audio/ogg"),
            ("archive.tgz", "tgz", "application/x-compressed-tar"),
            ("recording.opus", "opus", "audio/opus"),
            ("archive.rar", "rar", "application/vnd.rar"),
        ] {
            std::fs::write(root.join(name), b"fixture")?;
            let alias = format!("sent-{name}");
            assert_eq!(
                db.attach_sent_file(run.id(), name, name, Some(&alias))?,
                "File sent."
            );
            let page = db
                .wire_page(thread, crate::pages::Cursor::Tail, 1)?
                .unwrap();
            let item = &page["messages"][0]["attachments"][0];
            assert_eq!(item["name"], alias);
            assert_eq!(item["mime"], mime);
            assert!(item["path"].as_str().unwrap().ends_with(&format!(".{ext}")));
        }
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM draft_files", [], |r| r
                .get::<_, i64>(0))?,
            4
        );
        Ok(())
    }
    #[test]
    fn edited_turn_reads_standalone_image_tags_in_document_order() {
        let body = "改写\n\n<attached-image\tpath=\"attachments/a.png\" />\n\n更多文字\n\n<attached-image path=\"attachments/b.jpg\" name=\"new\" />\n\n尾注\n\n`<attached-image path=\"attachments/code\" />`\n\n正文 <attached-image path=\"attachments/inline\" />\n\n```\n<attached-image path=\"attachments/fenced\" />\n```";
        assert_eq!(
            attachment_lines(body)
                .into_iter()
                .map(|(path, _, _)| path)
                .collect::<Vec<_>>(),
            ["attachments/a.png", "attachments/b.jpg"]
        );
    }
    #[tokio::test]
    async fn mismatched_http_image_stays_in_history_without_contacting_provider()
    -> crate::jobs::JobResult<()> {
        use crate::{ollama, room::Turn};
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("workspace.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let thread = Thread::Bot(bot);
        let photo = tmp.path().join("photo.png");
        std::fs::write(&photo, b"this file is not a PNG")?;
        let file = db.stage_draft_file(thread, &photo)?;
        db.enqueue_file_draft(bot, "inspect", None, &[file])?;
        assert!(db.dispatch_bot_queue(bot)?);
        let job = db.start_turn(thread, Turn::single(bot))?;
        let (messages, _) = db.prompt_at_leaf(bot)?;
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}", socket.local_addr()?);
        let provider =
            ollama::Provider::connect(Some(&endpoint), None).map_err(|e| e.to_string())?;
        let mut events = ollama::start_conversation_reply(
            &tokio::runtime::Handle::current(),
            provider,
            "model".into(),
            messages,
            None,
            job.tools(Some(path.clone())),
        );
        match tokio::time::timeout(std::time::Duration::from_secs(5), events.recv()).await? {
            Some(ollama::ReplyEvent::End(Err(e))) => assert!(e.to_string().contains("image/png")),
            _ => panic!("expected a format error"),
        }
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), socket.accept())
                .await
                .is_err()
        );
        drop(db);
        let db = Workspace::open(&path)?;
        let (messages, _) = db.prompt_at_leaf(bot)?;
        let body = messages.last().unwrap()["content"].as_str().unwrap();
        let (caption, files) = db.transcript_files(thread, body)?;
        assert_eq!(caption, "inspect");
        assert_eq!(files.len(), 1);
        Ok(())
    }
    #[test]
    fn image_slots_are_scoped_and_released_after_send() -> crate::jobs::JobResult<()> {
        let tmp = tempfile::tempdir()?;
        let db_path = tmp.path().join("images.db");
        let mut db = Workspace::open(&db_path)?;
        let bot = db.create_bot("Writer")?;
        let thread = Thread::Bot(bot);
        let src = tmp.path().join("Photo.JPEG");
        std::fs::write(&src, [0xff, 0xd8, 0xff, 0xd9])?;
        for _ in 0..10 {
            db.stage_draft_file(thread, &src)?;
        }
        assert!(db.stage_draft_file(thread, &src).is_err());
        let files = db.draft_files(thread)?;
        let line = db.enqueue_file_draft(bot, "photos", None, &files)?;
        let body: String =
            db.0.query_row("SELECT body FROM bot_queue WHERE id=?", [line], |r| {
                r.get(0)
            })?;
        assert_eq!(body.matches("<attached-image ").count(), 10);
        assert_eq!(body.matches(".jpg\"").count(), 10);
        drop(db);
        let mut db = Workspace::open(&db_path)?;
        let (caption, cards) = db.transcript_files(thread, &body)?;
        assert_eq!(caption, "photos");
        assert_eq!(cards.len(), 10);
        let edited = format!("{body}\n\n编辑后的尾注");
        let (display, edited_cards) = db.transcript_files(thread, &edited)?;
        assert_eq!(edited_cards, cards);
        assert!(display.starts_with("photos") && display.ends_with("编辑后的尾注"));
        assert!(!display.contains("<attached-image"));
        db.stage_draft_file(thread, &src)?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&src)?
            .set_len(IMAGE_LIMIT + 1)?;
        assert!(db.stage_draft_file(thread, &src).is_err());
        assert_eq!(db.draft_files(thread)?.len(), 1);
        // Pre-image-support rows keep their original file tag on reopening.
        db.0.execute("DELETE FROM draft_images WHERE file IN (SELECT id FROM draft_files WHERE id NOT IN (SELECT file FROM sent_files))",[])?;
        let legacy = db.draft_files(thread)?;
        let line = db.enqueue_file_draft(bot, "legacy", None, &legacy)?;
        let body: String =
            db.0.query_row("SELECT body FROM bot_queue WHERE id=?", [line], |r| {
                r.get(0)
            })?;
        assert!(body.contains("<attached-file "));
        for _ in 0..4 {
            db.0.execute(
                "INSERT INTO draft_files(dm,name,content) VALUES(?,'full.png',zeroblob(?))",
                params![bot, IMAGE_LIMIT],
            )?;
            db.0.execute(
                "INSERT INTO draft_images VALUES(last_insert_rowid(),'png')",
                [],
            )?;
        }
        std::fs::write(&src, [0xff])?;
        assert!(db.stage_draft_file(thread, &src).is_err());
        assert_eq!(db.draft_files(thread)?.len(), 4);
        Ok(())
    }
    #[test]
    fn room_files_keep_thread_reply_and_queue_recipient() -> crate::jobs::JobResult<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("workspace.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let room = db.create_channel(&crate::channel::Channel {
            name: "Team".into(),
            members: vec![bot],
            instructions: String::new(),
            folder: String::new(),
        })?;
        let thread = db.create_room_thread(room, "Review", true)?;
        let owner = Thread::Channel(thread);
        let src = tmp.path().join("review.txt");
        std::fs::write(&src, b"review")?;
        let upload = db.stage_draft_file(owner, &src)?;
        assert!(
            db.accept_room_files(
                room,
                "",
                None,
                &[],
                false,
                None,
                std::slice::from_ref(&upload)
            )
            .is_err()
        );
        assert!(
            db.accept_room_files(thread, "", None, &[], false, None, &[upload])?
                .is_some()
        );
        let (target, body): (i64, String) = db.0.query_row(
            "SELECT id,body FROM room_messages WHERE channel=?",
            [thread],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert!(body.starts_with("<attached-file "));
        db.stage_draft_file(owner, &src)?;
        let files = db.draft_files(owner)?;
        db.set_draft(owner, "@Writer review")?;
        assert!(
            db.accept_room_files(
                thread,
                "@Writer review",
                Some(-999),
                &[bot],
                true,
                None,
                &files
            )
            .is_err()
        );
        assert_eq!(db.draft_files(owner)?, files);
        assert!(
            db.accept_room_files(
                thread,
                "@Writer review",
                Some(target),
                &[bot],
                true,
                None,
                &files
            )?
            .is_none()
        );
        drop(db);
        let db = Workspace::open(&path)?;
        let (reply,pick,body):(i64,i64,String)=db.0.query_row("SELECT reply_to,m.bot,q.body FROM channel_queue q JOIN queue_mentions m ON m.line=q.id WHERE q.channel=?",[thread],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        assert_eq!((reply, pick), (target, bot));
        assert!(body.starts_with("@Writer review\n\n<attached-file "));
        assert!(db.draft_files(owner)?.is_empty() && db.draft(owner)?.is_empty());
        let plan = db
            .dispatch_planned(thread, None)
            .map_err(|e| e.to_string())?
            .unwrap();
        assert_eq!(plan.turns.first().unwrap().bot, bot);
        let delivered: String = db.0.query_row(
            "SELECT body FROM room_messages WHERE channel=? AND reply_to=?",
            params![thread, target],
            |r| r.get(0),
        )?;
        assert_eq!(delivered, body);
        Ok(())
    }
    #[test]
    fn send_rolls_back_on_invalid_reply_and_keeps_references_after_restart()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let thread = Thread::Bot(bot);
        let source = tmp.path().join("A&B.txt");
        std::fs::write(&source, b"proof")?;
        db.stage_draft_file(thread, &source)?;
        db.set_draft(thread, "caption")?;
        let files = db.draft_files(thread)?;
        assert!(
            db.enqueue_file_draft(bot, "caption", Some(981), &files)
                .is_err()
        );
        assert_eq!(db.draft_files(thread)?, files);
        assert_eq!(db.draft(thread)?, "caption");
        let line = db.enqueue_file_draft(bot, "caption", None, &files)?;
        drop(db);
        let db = Workspace::open(&path)?;
        let body: String =
            db.0.query_row("SELECT body FROM bot_queue WHERE id=?", [line], |r| {
                r.get(0)
            })?;
        let reference = body
            .strip_prefix("caption\n\n<attached-file path=\"")
            .unwrap()
            .strip_suffix("\" name=\"A&amp;B.txt\" />")
            .unwrap();
        assert!(db.draft(thread)?.is_empty() && db.draft_files(thread)?.is_empty());
        let (caption, cards) = db.transcript_files(thread, &body)?;
        assert_eq!(caption, "caption");
        assert_eq!(cards, [(reference.to_owned(), "A&B.txt".to_owned(), false)]);
        assert!(db.dispatch_bot_queue(bot)?);
        let page = db
            .wire_page(thread, crate::pages::Cursor::Tail, 5)?
            .unwrap();
        let sent = page["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(sent["text"], "caption");
        assert_eq!(db.sidebar_preview(thread)?.as_deref(), Some("caption"));
        assert_eq!(
            sent["attachments"][0],
            serde_json::json!({"kind":"file","name":"A&B.txt","path":reference,"mime":"text/plain"})
        );
        let example = format!("~~~xml\n{body}");
        assert!(db.transcript_files(thread, &example)?.1.is_empty());
        assert!(
            db.transcript_files(Thread::Channel(bot), &body)?
                .1
                .is_empty()
        );
        let mut saved = Vec::new();
        db.copy_sent_file(thread, reference, &mut saved)?;
        assert_eq!(saved, b"proof");
        assert!(
            db.copy_sent_file(Thread::Channel(bot), reference, &mut saved)
                .is_err()
        );
        Ok(())
    }
    #[test]
    fn committed_files_survive_source_removal_and_belong_to_one_thread()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("workspace.db");
        let mut db = Workspace::open(&path)?;
        let a = Thread::Bot(db.create_bot("A")?);
        let b = Thread::Bot(db.create_bot("B")?);
        let source = tmp.path().join("notes.txt");
        std::fs::write(&source, b"draft bytes")?;
        let file = db.stage_draft_file(a, &source)?;
        std::fs::remove_file(source)?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(
            db.draft_files(a)?,
            [DraftFile {
                id: file.id,
                name: "notes.txt".into(),
                bytes: 11
            }]
        );
        let body: Vec<u8> = db.0.query_row(
            "SELECT content FROM draft_files WHERE id=?",
            [file.id],
            |r| r.get(0),
        )?;
        assert_eq!(body, b"draft bytes");
        assert!(db.draft_files(b)?.is_empty());
        assert!(!db.remove_draft_file(b, file.id)?);
        assert!(db.remove_draft_file(a, file.id)?);
        assert!(db.draft_files(a)?.is_empty());
        Ok(())
    }
}
