#[path = "grok_acp.rs"]
pub mod acp;
#[path = "grok_client.rs"]
pub mod client;
use crate::local_cli::{local_executable, probe_output};

fn subscription_command(path: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(path);
    command.env_remove("XAI_API_KEY");
    command
}
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

fn models_login(output: &[u8]) -> Option<bool> {
    use regex::bytes::Regex;
    static SIGNED_IN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\byou are (logged in|using XAI_API_KEY|authenticated via)\b").unwrap()
    });
    static SIGNED_OUT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(you are not authenticated|not logged in|token (is invalid or )?expired)\b",
        )
        .unwrap()
    });
    if SIGNED_IN.is_match(output) {
        Some(true)
    } else if SIGNED_OUT.is_match(output) {
        Some(false)
    } else {
        None
    }
}

async fn authenticated(path: &Path, home: &Path) -> bool {
    if tokio::fs::metadata(home.join("auth.json")).await.is_err() {
        return false;
    }
    for _ in 0..2 {
        let result = probe_output(subscription_command(path), &["models"], true).await;
        if result.and_then(|(_, bytes)| models_login(&bytes)) != Some(false) {
            return true;
        }
    }
    false
}

fn catalog(config: &str) -> Value {
    let mut options = vec![
        json!({"id":"grok-4.7","label":"Grok 4.7","contextWindow":500000}),
        json!({"id":"grok-4.6","label":"Grok 4.6"}),
        json!({"id":"grok-4.5","label":"Grok 4.5"}),
    ];
    let parsed = toml::from_str::<toml::Table>(config).unwrap_or_default();
    if let Some(models) = parsed.get("model").and_then(|v| v.as_table()) {
        for (id, row) in models {
            if !id.starts_with(|c: char| c.is_ascii_alphanumeric())
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                || options.iter().any(|r| r["id"] == id.as_str())
            {
                continue;
            }
            let name = row
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(id);
            options.push(json!({"id":id,"label":name,"custom":true}));
        }
    }
    let default = parsed
        .get("models")
        .and_then(|m| m.get("default"))
        .and_then(|v| v.as_str())
        .filter(|id| options.iter().any(|r| r["id"] == *id))
        .unwrap_or("grok-4.7");
    json!({"default":default,"options":options})
}

fn home() -> Option<PathBuf> {
    std::env::var_os("GROK_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| directories::BaseDirs::new().map(|b| b.home_dir().join(".grok")))
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct ProbeKey {
    executable: Option<PathBuf>,
    home: Option<PathBuf>,
    auth: Option<(u64, Option<std::time::SystemTime>)>,
    config: Option<(u64, Option<std::time::SystemTime>)>,
}

pub async fn probe_key() -> ProbeKey {
    let home = home();
    async fn stamp(
        home: Option<&Path>,
        file: &str,
    ) -> Option<(u64, Option<std::time::SystemTime>)> {
        let info = tokio::fs::metadata(home?.join(file)).await.ok()?;
        Some((info.len(), info.modified().ok()))
    }
    let (auth, config) = tokio::join!(
        stamp(home.as_deref(), "auth.json"),
        stamp(home.as_deref(), "config.toml")
    );
    ProbeKey {
        executable: local_executable("grok"),
        home,
        auth,
        config,
    }
}

pub async fn describe(key: &ProbeKey) -> Value {
    let home = &key.home;
    let mut config = String::new();
    if let Some(dir) = home {
        use tokio::io::AsyncReadExt;
        if let Ok(file) = tokio::fs::File::open(dir.join("config.toml")).await {
            if file
                .take(1024 * 1024 + 1)
                .read_to_string(&mut config)
                .await
                .is_err()
                || config.len() > 1024 * 1024
            {
                config.clear();
            }
        }
    }
    let mut snapshot =
        json!({"state":"unavailable","reason":"未找到 Grok Build CLI，请检查本机 grok 路径"});
    if let Some(path) = &key.executable {
        snapshot = json!({"state":"unavailable","reason":"Grok Build CLI 版本检测失败或超时"});
        if let Some((true, bytes)) =
            probe_output(subscription_command(path), &["--version"], false).await
            && let Ok(version) = std::str::from_utf8(&bytes)
            && !version.trim().is_empty()
            && version.trim().len() < 256
            && !version.trim().chars().any(char::is_control)
        {
            snapshot = json!({"state":"available","version":version.trim()});
            if let Some(dir) = home {
                snapshot["authenticated"] = json!(authenticated(&path, &dir).await);
            }
        }
    }
    json!({"instanceId":"grok","driverKind":"grokAgent","displayName":"Grok","snapshot":snapshot,"models":catalog(&config)})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_merges_valid_unique_models_and_resolves_default() {
        let c = catalog(
            "[models]\ndefault='my-1'\n[model.my-1]\nname='Mine'\n[model.'invalid/name']\n[model.'grok-4.7']\nname='override'",
        );
        assert_eq!(c["default"], "my-1");
        assert_eq!(c["options"].as_array().unwrap().len(), 4);
        assert_eq!(
            c["options"][3],
            json!({"id":"my-1","label":"Mine","custom":true})
        );
        assert_eq!(catalog("[models]\ndefault='absent'")["default"], "grok-4.7");
    }
}

pub const SCOPE: &str = "cli:grok";

pub fn start(
    runtime: &tokio::runtime::Handle,
    model: String,
    messages: Vec<Value>,
    minutes: Option<u16>,
    run: Option<crate::person_messages::ToolRun>,
    anchor: Option<i64>,
) -> tokio::sync::mpsc::Receiver<crate::ollama::ReplyEvent> {
    start_acp(
        AcpEngine::Grok,
        runtime,
        model,
        messages,
        minutes,
        run,
        anchor,
    )
}

pub(crate) enum AcpEngine {
    Grok,
    OpenCode,
    Copilot,
    Cursor,
}

pub(crate) fn start_acp(
    kind: AcpEngine,
    runtime: &tokio::runtime::Handle,
    model: String,
    messages: Vec<Value>,
    minutes: Option<u16>,
    run: Option<crate::person_messages::ToolRun>,
    anchor: Option<i64>,
) -> tokio::sync::mpsc::Receiver<crate::ollama::ReplyEvent> {
    use crate::{
        idle_clock::IdleClock,
        ollama::{ReplyError, ReplyEvent},
    };
    let (out, rx) = tokio::sync::mpsc::channel(16);
    runtime.spawn(async move {
        let clock = minutes.map(IdleClock::new);
        let work = async {
            let (engine,folder,path) = match kind {
                AcpEngine::Copilot => ("GitHub Copilot","copilot-work",crate::copilot::executable()?),
                AcpEngine::Cursor => ("Cursor","cursor-work",crate::cursor::executable().ok_or("未找到 Cursor Agent CLI")?),
                AcpEngine::OpenCode => ("OpenCode","opencode-work",crate::opencode::executable()?),
                AcpEngine::Grok => ("Grok","grok-work",local_executable("grok").ok_or("未找到 Grok Build CLI，请检查本机路径")?),
            };
            let run = run.ok_or_else(|| format!("{engine} 会话需要本地工作区"))?;
            let cwd = run.path.with_extension(folder);
            tokio::fs::create_dir_all(&cwd).await.map_err(|e| e.to_string())?;
            let mut client = match kind {
                AcpEngine::Copilot => client::Client::launch_copilot(&path,&cwd).await?,
                AcpEngine::Cursor => client::Client::launch_cursor(&path,&cwd,&model).await?,
                AcpEngine::OpenCode => client::Client::launch_opencode(&path,&cwd).await?,
                AcpEngine::Grok => client::Client::launch(&path,&cwd,&model).await?,
            };
            let result = client.workspace_prompt(run, anchor, &model, &messages, out.closed(), |chunk| {
                if let Some(clock) = &clock { clock.progressed(); }
                let event = out.send(ReplyEvent::Text(chunk.to_owned()));
                async move { let _ = event.await; }
            }).await?;
            match result["stopReason"].as_str() {
                Some("end_turn") => Ok(()),
                reason => Err(format!("{engine} 回合结束：{}", reason.unwrap_or("未知原因"))),
            }
        };
        let outcome = tokio::select! {
            result = work => result.map_err(ReplyError::Provider),
            _ = async { match &clock { Some(c) => c.expired().await, None => std::future::pending().await } } => Err(ReplyError::Idle(minutes.unwrap_or_default())),
        };
        let _ = out.send(ReplyEvent::End(outcome)).await;
    });
    rx
}
