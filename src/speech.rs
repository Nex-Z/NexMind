use crate::Workspace;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

#[path = "speech_delegation.rs"]
pub mod delegation;
#[path = "speech_webrtc.rs"]
pub mod webrtc;

#[cfg(windows)]
#[path = "speech_windows.rs"]
mod system;
#[cfg(not(windows))]
#[path = "speech_unix.rs"]
mod system;
pub type SpeechResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[derive(Debug, Clone, Serialize)]
pub struct Voice {
    pub id: String,
    pub label: String,
    pub description: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveCallRecord {
    pub call_id: String,
    pub bot_id: String,
    pub client: String,
    pub started_at: i64,
    pub ended_at: i64,
    pub seconds: u64,
    pub end_reason: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spoken: Vec<LiveSpokenLine>,
}

#[derive(Serialize)]
pub struct LiveSpokenLine {
    pub at: i64,
    pub text: String,
}

pub fn format_call_duration(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds / 60) % 60;
    let seconds = seconds % 60;
    if hours == 0 {
        format!("{minutes}:{seconds:02}")
    } else {
        format!("{hours}:{minutes:02}:{seconds:02}")
    }
}
pub fn voices() -> SpeechResult<Vec<Voice>> {
    system::voices()
}
pub fn play(text: &str, voice: Option<&str>, stop: &AtomicBool) -> SpeechResult<()> {
    static OUTPUT: Mutex<()> = Mutex::new(());
    let _exclusive = OUTPUT.lock().map_err(|_| "朗读设备不可用")?;
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let clean = spoken_text(text)?;
    if clean.is_empty() {
        return Err("消息中没有可朗读的文字".into());
    }
    system::speak(&clean, voice, stop, None)
}

pub(crate) fn initialize(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS bot_voices(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,voice TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS live_preferences(id INTEGER PRIMARY KEY CHECK(id=1), settings TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS live_credential(id INTEGER PRIMARY KEY CHECK(id=1), target TEXT NOT NULL, sealed BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS live_delegations(
            thread INTEGER NOT NULL REFERENCES direct_threads(id) ON DELETE CASCADE,
            call_id TEXT NOT NULL,
            delegation TEXT NOT NULL,
            line INTEGER UNIQUE REFERENCES bot_queue(id) ON DELETE SET NULL,
            PRIMARY KEY(call_id,delegation)
        );
        CREATE INDEX IF NOT EXISTS live_pending_delegations ON live_delegations(thread) WHERE line IS NOT NULL")
}
fn live_endpoint(raw: &str, azure: bool) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    if azure {
        return url.scheme() == "https"
            && [
                ".openai.azure.com",
                ".services.ai.azure.com",
                ".cognitiveservices.azure.com",
                ".openai.azure.us",
                ".openai.azure.cn",
                ".azure-api.net",
            ]
            .iter()
            .any(|suffix| host.ends_with(suffix) && host.len() > suffix.len());
    }
    url.query().unwrap_or("").is_empty()
        && url.fragment().unwrap_or("").is_empty()
        && (url.scheme() == "https"
            || url.scheme() == "http" && matches!(host, "127.0.0.1" | "localhost" | "[::1]"))
}

pub fn live_endpoint_field(key: &str, text: &str) -> Result<serde_json::Value, &'static str> {
    if text.is_empty() {
        return Ok(serde_json::Value::Null);
    }
    let ok = if key.ends_with("Endpoint") {
        text.encode_utf16().count() <= 300 && live_endpoint(text, key == "azureEndpoint")
    } else {
        text.len() <= 64
            && text.as_bytes()[0].is_ascii_alphanumeric()
            && text.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || b"_.-".contains(&b)
                    || key == "customModel" && b":/".contains(&b)
            })
    };
    if !ok {
        return Err(match key {
            "azureEndpoint" => {
                "The Azure endpoint must be the https address of an Azure OpenAI resource, like https://my-resource.openai.azure.com."
            }
            "customEndpoint" => {
                "The custom endpoint must be an https address, like https://gateway.example.com/v1, or http only on this computer (127.0.0.1 or localhost)."
            }
            "azureDeployment" => {
                "The Azure deployment name may use letters, digits, '-', '_' and '.', up to 64 characters."
            }
            _ => {
                "The model may use letters, digits, '-', '_', '.', ':' and '/', up to 64 characters."
            }
        });
    }
    Ok(serde_json::json!(text))
}
fn key_target(settings: &serde_json::Value) -> Option<String> {
    let provider = settings["provider"].as_str().unwrap_or("openai");
    let field = match provider {
        "azure" => "azureEndpoint",
        "custom" => "customEndpoint",
        _ => return Some("openai".into()),
    };
    let url = reqwest::Url::parse(settings[field].as_str()?).ok()?;
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{provider}:{host}:{port}"),
        None => format!("{provider}:{host}"),
    })
}
impl Workspace {
    pub fn enqueue_live_delegation(
        &mut self,
        thread: crate::history::Thread,
        call_id: &str,
        delegation: &str,
        text: &str,
    ) -> rusqlite::Result<bool> {
        use crate::history::Thread;
        let Thread::Bot(id) = thread else {
            return Err(rusqlite::Error::InvalidQuery);
        };
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.query_row(
            "SELECT 1 FROM visible_direct_threads WHERE id=?",
            [id],
            |_| Ok(()),
        )?;
        let inserted = tx.execute(
            "INSERT INTO live_delegations(thread,call_id,delegation) VALUES(?,?,?) ON CONFLICT DO NOTHING",
            params![id, call_id, delegation],
        )?;
        if inserted == 0 {
            return Ok(false);
        }
        let line = crate::queue::enqueue(&tx, thread, text, None, &[])?;
        tx.execute(
            "UPDATE live_delegations SET line=? WHERE call_id=? AND delegation=?",
            params![line, call_id, delegation],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn record_live_call(
        &mut self,
        bot: i64,
        thread: i64,
        record: &LiveCallRecord,
    ) -> rusqlite::Result<()> {
        use crate::history::Thread;
        let name = self.bot_profile(bot)?.name;
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let exists = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM visible_direct_threads WHERE id=? AND bot=?)",
            params![thread, bot],
            |row| row.get::<_, bool>(0),
        )?;
        let recorded = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM direct_messages m JOIN restored_messages r ON r.dm=m.id
             WHERE m.bot=? AND json_extract(r.metadata,'$.call.callId')=?)",
            params![thread, record.call_id],
            |row| row.get::<_, bool>(0),
        )?;
        if exists && !recorded {
            let label = format!("与 {name} 通话 · {}", format_call_duration(record.seconds));
            crate::replies::insert_text(&tx, Thread::Bot(thread), &label, None)?;
            let message = tx.last_insert_rowid();
            tx.execute("INSERT INTO assistant_messages VALUES(?)", [message])?;
            let metadata = serde_json::json!({"kind":"call","call":record});
            tx.execute(
                "INSERT INTO restored_messages(dm,assistant,record,metadata) VALUES(?,1,1,?)",
                params![message, metadata.to_string()],
            )?;
        }
        tx.commit()
    }

    pub fn live_idle_minutes(&self) -> rusqlite::Result<u64> {
        Ok(Self::read_live_preferences(&self.0)?["idleMinutes"]
            .as_u64()
            .unwrap_or(5)
            .clamp(1, 60))
    }

    fn bound_live_key(&self, settings: &serde_json::Value) -> rusqlite::Result<Option<String>> {
        let Some(target) = key_target(settings) else {
            return Ok(None);
        };
        let sealed = self
            .0
            .query_row(
                "SELECT sealed FROM live_credential WHERE id=1 AND target=?",
                [&target],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()?;
        Ok(sealed.and_then(|mut sealed| self.open_live_key(&target, &mut sealed).ok()))
    }

    pub fn live_preferences(&self) -> rusqlite::Result<serde_json::Value> {
        let mut result = Self::read_live_preferences(&self.0)?;
        if !matches!(
            result["provider"].as_str(),
            Some("fish" | "elevenlabs" | "gemini")
        ) && self.bound_live_key(&result)?.is_some()
        {
            result["configured"] = true.into();
            result["keySource"] = "live".into();
        }
        Ok(result)
    }
    fn read_live_preferences(db: &rusqlite::Connection) -> rusqlite::Result<serde_json::Value> {
        let data: String = db.query_row(
            "SELECT coalesce((SELECT settings FROM live_preferences WHERE id=1),'{}')",
            [],
            |r| r.get(0),
        )?;
        let settings: serde_json::Value =
            serde_json::from_str(&data).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let mut result = serde_json::json!({
            "configured": false,
            "voice": settings["voice"].as_str().unwrap_or(""),
            "idleMinutes": settings["idleMinutes"].as_u64().unwrap_or(5),
            "readTypedReplies": settings["readTypedReplies"].as_bool().unwrap_or(true)
        });
        for field in [
            "provider",
            "azureEndpoint",
            "azureDeployment",
            "customEndpoint",
            "customModel",
            "geminiVoice",
        ] {
            if let Some(value) = settings[field].as_str().filter(|s| !s.is_empty())
                && !(field == "provider" && value == "openai")
            {
                result[field] = value.into();
            }
        }
        Ok(result)
    }
    pub fn save_live_preferences(
        &mut self,
        patch: &serde_json::Value,
        key: Option<&str>,
    ) -> rusqlite::Result<serde_json::Value> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        self.write_live_preferences(&tx, patch, key)?;
        let result = self.live_preferences()?;
        tx.commit()?;
        Ok(result)
    }

    fn write_live_preferences(
        &self,
        tx: &rusqlite::Transaction,
        patch: &serde_json::Value,
        key: Option<&str>,
    ) -> rusqlite::Result<()> {
        tx.execute("INSERT INTO live_preferences VALUES(1,?) ON CONFLICT(id) DO UPDATE SET settings=json_patch(settings,excluded.settings)", [patch.to_string()])?;
        let target = key_target(&Self::read_live_preferences(&tx)?);
        tx.execute(
            "DELETE FROM live_credential WHERE target IS NOT ? OR ?",
            params![target, key.is_some()],
        )?;
        if let Some(value) = key.map(str::trim).filter(|value| !value.is_empty()) {
            let target = target.ok_or_else(|| {
                rusqlite::Error::InvalidParameterName("Save the Live endpoint first.".into())
            })?;
            let sealed = self
                .seal_live_key(&target, value.trim())
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
            tx.execute(
                "INSERT INTO live_credential VALUES(1,?,?)",
                params![target, sealed],
            )?;
        }
        Ok(())
    }

    pub fn workspace_config(&self) -> rusqlite::Result<serde_json::Value> {
        Ok(
            serde_json::json!({"profile":{"aboutMe":self.about_me()?},"rooms":{"turnTimeoutMinutes":self.default_room_limit()?},"live":self.live_preferences()?}),
        )
    }

    pub fn update_workspace_config(
        &self,
        about: Option<&str>,
        minutes: Option<u16>,
        live: Option<(serde_json::Value, Option<String>)>,
    ) -> rusqlite::Result<serde_json::Value> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if let Some(text) = about {
            if text.encode_utf16().count() > 24000 {
                return Err(rusqlite::Error::InvalidQuery);
            }
            crate::about_me::write(&tx, &crate::thread_notes::redact(text))?;
        }
        if let Some(minutes) = minutes {
            self.set_default_room_limit(minutes)?;
        }
        if let Some((patch, key)) = live {
            self.write_live_preferences(&tx, &patch, key.as_deref())?;
        }
        let config = self.workspace_config()?;
        tx.commit()?;
        Ok(config)
    }
    pub fn voice(&self, bot: i64) -> rusqlite::Result<Option<String>> {
        self.0
            .prepare_cached("SELECT voice FROM bot_voices WHERE bot=?")?
            .query_row([bot], |r| r.get(0))
            .optional()
    }
    pub fn set_voice(&self, bot: i64, voice: &str) -> rusqlite::Result<()> {
        if voice.encode_utf16().count() > 200 || voice.chars().any(char::is_control) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let tx = self.0.unchecked_transaction()?;
        tx.query_row("SELECT id FROM visible_bots WHERE id=?", [bot], |_| Ok(()))?;
        if voice.trim().is_empty() {
            tx.execute("DELETE FROM bot_voices WHERE bot=?", [bot])?;
        } else {
            tx.execute("INSERT INTO bot_voices VALUES(?,?) ON CONFLICT(bot) DO UPDATE SET voice=excluded.voice",params![bot,voice.trim()])?;
        }
        tx.commit()
    }
}

pub fn spoken_text(input: &str) -> SpeechResult<String> {
    use markdown::mdast::Node;
    use regex::Regex;
    use std::sync::LazyLock;
    static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://\S+").unwrap());
    static PATH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:[\w.@-]+/)+([\w.-]+\.\w{1,6})\b").unwrap());
    if input.len() > 2_000_000 {
        return Err("朗读内容超出大小限制".into());
    }
    let source = crate::thread_notes::redact(input);
    let tree =
        markdown::to_mdast(&source, &markdown::ParseOptions::gfm()).map_err(|e| e.to_string())?;
    let mut text = String::new();
    let mut stack = vec![(&tree, false)];
    while let Some((node, closing)) = stack.pop() {
        if closing {
            if stack.is_empty() && !matches!(node, Node::Heading(_)) {
                continue;
            }
            let tail = text.trim_end();
            if !tail.is_empty()
                && !tail.ends_with('.')
                && (!matches!(node, Node::Heading(_)) || !tail.ends_with(['!', '?', ':', ';']))
            {
                text.push('.');
            }
            if matches!(node, Node::Heading(_))
                && let Some(pos) = node.position()
                && let Some(rule) = source
                    .get(pos.start.offset..pos.end.offset)
                    .and_then(|s| s.lines().nth(1))
                && !rule.trim().is_empty()
                && rule.trim().bytes().all(|b| b == b'=')
            {
                text.push(' ');
                text.push_str(rule.trim());
                if !stack.is_empty() {
                    text.push('.');
                }
            }
            text.push(' ');
            continue;
        }
        match node {
            Node::Text(t) => text.push_str(&t.value),
            Node::InlineCode(c) if c.value.encode_utf16().count() <= 40 => text.push_str(&c.value),
            Node::InlineCode(_) => text.push_str(" that snippet "),
            Node::Code(c) => {
                let lang = match c.lang.as_deref().unwrap_or("").to_lowercase().as_str() {
                    "rs" => "Rust",
                    "js" | "jsx" => "JavaScript",
                    "ts" | "tsx" => "TypeScript",
                    "py" => "Python",
                    "sh" | "bash" | "zsh" => "shell",
                    "json" => "JSON",
                    "yml" | "yaml" => "YAML",
                    "sql" => "SQL",
                    "go" => "Go",
                    "swift" => "Swift",
                    "diff" => "diff",
                    _ => "",
                };
                if lang.is_empty() {
                    text.push_str(" (a code block) ");
                } else {
                    text.push_str(&format!(" (a {lang} code block) "));
                }
            }
            Node::Image(i) => {
                if i.alt.is_empty() {
                    text.push_str(" (an image) ");
                } else {
                    text.push_str(&format!(" (image: {}) ", i.alt));
                }
            }
            Node::Html(_) | Node::Definition(_) | Node::ThematicBreak(_) => text.push(' '),
            Node::Break(_) => text.push_str(". "),
            _ => {
                if let Some(children) = node.children() {
                    if matches!(
                        node,
                        Node::Heading(_) | Node::Paragraph(_) | Node::TableRow(_)
                    ) {
                        stack.push((node, true));
                    }
                    if matches!(node, Node::TableCell(_)) && !text.ends_with(' ') {
                        text.push(' ');
                    }
                    stack.extend(children.iter().rev().map(|child| (child, false)));
                }
            }
        }
    }
    static CHECKBOX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[ xX]\]\s*").unwrap());
    let text = CHECKBOX.replace_all(&text, "");
    let text = URL.replace_all(&text, "a link");
    let text = PATH.replace_all(&text, "$1");
    let clean:String=text.chars().filter(|&c|!matches!(c as u32,0x1f000..=0x1faff|0x2600..=0x27bf|0xfe00..=0xfe0f|0x2190..=0x21ff|0x2b00..=0x2bff)).collect();
    Ok(if clean.chars().any(char::is_alphanumeric) {
        clean.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        String::new()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn markdown_spoken_as_visible_words_and_secrets_are_masked() -> SpeechResult<()> {
        for (input, output) in [
            (
                "See [the README](https://example.test/readme) for more",
                "See the README for more",
            ),
            (
                "I changed server/drivers/acp/core.ts today",
                "I changed core.ts today",
            ),
            ("Open my_config_file.json.", "Open my_config_file.json."),
            ("Go to https://example.test/page now", "Go to a link now"),
            (
                "**Done** ✅ — [x] shipped the _thing_",
                "Done — shipped the thing",
            ),
            ("Use `build_app` here", "Use build_app here"),
            ("✅", ""),
        ] {
            assert_eq!(spoken_text(input)?, output, "{input}");
        }
        let code = spoken_text("Working\n\n```rs\nfn secret_function(){}")?;
        assert!(code.contains("Rust code block") && !code.contains("secret_function"));
        let token = "sk-abcdefghijklmnopqrstuvwxyz1234567890";
        assert!(!spoken_text(token)?.contains(token));
        Ok(())
    }
    #[test]
    fn per_speaker_voices_survive_reopen_and_clear() -> SpeechResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("voices.db");
        let db = Workspace::open(&path)?;
        let a = db.create_bot("Review")?;
        let b = db.create_bot("Writer")?;
        db.set_voice(a, "Token A")?;
        db.set_voice(b, "Token B")?;
        assert!(db.set_voice(a, &"a".repeat(201)).is_err());
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.task_settings(a)?["voice"], "Token A");
        db.set_voice(a, "")?;
        assert_eq!(db.voice(a)?, None);
        assert_eq!(db.voice(b)?.as_deref(), Some("Token B"));
        Ok(())
    }
}

pub fn utterances(text: &str) -> SpeechResult<Vec<String>> {
    Ok(crate::utterances::split(&spoken_text(text)?))
}

pub fn synthesize(text: &str, voice: Option<&str>, stop: &AtomicBool) -> SpeechResult<Vec<u8>> {
    use std::io::Read;
    if text.trim().is_empty() || text.encode_utf16().count() > 500 {
        return Err("朗读片段长度应为 1 至 500 个字符".into());
    }
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("speech.wav");
    system::speak(&crate::thread_notes::redact(text), voice, stop, Some(&file))?;
    if stop.load(Ordering::Acquire) {
        return Err("已停止朗读".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(file)?
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 16 * 1024 * 1024
        || !bytes.starts_with(b"RIFF")
        || bytes.get(8..12) != Some(b"WAVE")
    {
        return Err("系统未生成有效的 WAV 音频".into());
    }
    Ok(bytes)
}
