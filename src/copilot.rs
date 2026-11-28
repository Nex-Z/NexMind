pub const LOGIN_REQUIRED: &str =
    "GitHub Copilot 登录已失效或尚未登录。请在终端运行 copilot login，然后重试。";

use regex::Regex;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::LazyLock;

impl crate::Workspace {
    pub fn copilot_picker_cache(&self) -> rusqlite::Result<Vec<(String, String)>> {
        Ok(self.copilot_picker_entry()?.0)
    }

    pub fn copilot_picker_entry(&self) -> rusqlite::Result<(Vec<(String, String)>, bool)> {
        use rusqlite::OptionalExtension;
        let saved: Option<String> = self
            .0
            .query_row(
                "SELECT choices FROM engine_picker_cache WHERE instance=?",
                [INSTANCE],
                |row| row.get(0),
            )
            .optional()?;
        let raw: Value = saved
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let choices: Vec<(String, String)> =
            serde_json::from_value(raw.get("choices").unwrap_or(&raw).clone()).unwrap_or_default();
        let fresh = !choices.is_empty()
            && raw["build"] == env!("CARGO_PKG_VERSION")
            && raw["checked"]
                .as_i64()
                .and_then(|t| chrono::Utc::now().timestamp().checked_sub(t))
                .is_some_and(|age| (0..21600).contains(&age));
        Ok((choices, fresh))
    }

    pub fn save_copilot_picker(&self, choices: &[(String, String)]) -> rusqlite::Result<()> {
        let value = json!({"choices":choices,"checked":chrono::Utc::now().timestamp(),"build":env!("CARGO_PKG_VERSION")}).to_string();
        self.0.execute("INSERT INTO engine_picker_cache(instance,choices) VALUES(?1,?2)
            ON CONFLICT(instance) DO UPDATE SET choices=excluded.choices WHERE choices<>excluded.choices",
            (INSTANCE, value))?;
        Ok(())
    }
}

pub(crate) fn login_refused(error: &Value) -> bool {
    static MCP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bmcp\b").unwrap());
    static REFUSAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?ix)\b(?:auth(?:entication|orization)?\s+(?:is\s+)?required|",
        r"unauthenticated|unauthorized|authentication\s+failed|not\s+(?:logged|signed)\s?in|",
        r"(?:log|sign)\s?in\s+(?:is\s+)?required|(?:run|use)\s+.?copilot\s+login|",
        r"(?:invalid|expired|revoked)\s+(?:(?:github|copilot|oauth|access)\s+)?(?:token|credentials?)|",
        r"(?:no|missing)\s+(?:github|copilot|oauth|access)\s+(?:token|credentials?)|",
        r"(?:token|credentials?)\s+(?:(?:has|have)\s+)?expired|",
        r"(?:token|credentials?)\s+(?:(?:is|are)\s+)?(?:invalid|revoked)|bad\s+credentials)\b"
    )).unwrap()
    });
    error["code"] == -32000
        && error["message"]
            .as_str()
            .is_some_and(|text| !MCP.is_match(text) && REFUSAL.is_match(text))
}

fn catalog_from_session(session: &Value) -> Option<Value> {
    static MULTIPLIER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[0-9]+(?:\.[0-9]+)?x$").unwrap());
    let select = session["configOptions"]
        .as_array()?
        .iter()
        .find(|v| v["type"] == "select" && (v["id"] == "model" || v["category"] == "model"))?;
    let mut options = Vec::<Value>::new();
    for item in select["options"].as_array()? {
        let Some(id) = item["value"].as_str() else {
            continue;
        };
        if id.len() > 200
            || !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            || id.contains("..")
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" ._():[]{}=,@+/:-".contains(&b))
            || options.iter().any(|o| o["id"] == id)
        {
            continue;
        }
        let name=item["name"].as_str().filter(|s| !s.is_empty() && s.encode_utf16().count()<=200 &&
            !s.chars().any(|c| c.is_control() || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))).unwrap_or(id);
        let label = match item["_meta"]["copilotUsage"]
            .as_str()
            .filter(|s| MULTIPLIER.is_match(s))
        {
            Some(rate) => format!("{name} · {rate}"),
            None => name.to_owned(),
        };
        options.push(json!({"id":id,"label":label}));
    }
    let first = options.first()?["id"].as_str()?;
    let default = if options.iter().any(|o| o["id"] == "auto") {
        "auto"
    } else {
        select["currentValue"]
            .as_str()
            .filter(|id| options.iter().any(|o| o["id"] == *id))
            .unwrap_or(first)
    };
    Some(json!({"default":default,"options":options}))
}

const PROBE_CLIENT: &str = "nexmind-model-discovery";

async fn forget_probe(home: &Path, id: &str, cwd: &Path) -> std::io::Result<()> {
    use tokio::fs;
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Ok(());
    }
    let state = home.join("session-state");
    let dir = state.join(id);
    let path = match fs::canonicalize(&dir).await {
        Ok(path) => path,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if path != fs::canonicalize(&state).await?.join(id) {
        return Ok(());
    }
    let yaml = match fs::read_to_string(path.join("workspace.yaml")).await {
        Ok(yaml) => yaml,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    #[derive(serde::Deserialize)]
    struct Owner {
        cwd: std::path::PathBuf,
        client_name: String,
    }
    let Ok(owner) = serde_saphyr::from_str::<Owner>(&yaml) else {
        return Ok(());
    };
    if owner.client_name == PROBE_CLIENT
        && fs::canonicalize(owner.cwd).await.ok().as_ref() == Some(&fs::canonicalize(cwd).await?)
    {
        fs::remove_dir_all(path).await?;
    }
    Ok(())
}

/// A missing model selector leaves the caller's last successful catalog intact.
pub async fn discover(path: &Path) -> Result<Option<Value>, String> {
    let cwd = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut client =
        crate::grok::client::Client::copilot_client(path, cwd.path(), PROBE_CLIENT).await?;
    let session = client
        .request("session/new", json!({"cwd":cwd.path(),"mcpServers":[]}))
        .await?;
    let catalog = catalog_from_session(&session);
    let caps = &client.initialization["agentCapabilities"]["sessionCapabilities"];
    if let Some(id) = session["sessionId"].as_str()
        && caps["close"].is_object()
    {
        client
            .request("session/close", json!({"sessionId":id}))
            .await?;
    }
    client.disconnect().await?;
    let home = std::env::var_os("COPILOT_HOME")
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| directories::BaseDirs::new().map(|b| b.home_dir().join(".copilot")));
    if let (Some(home), Some(id)) = (home, session["sessionId"].as_str()) {
        forget_probe(&home, id, cwd.path())
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picker_retains_stale_choices_for_background_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = crate::Workspace::open(&dir.path().join("picker.db")).unwrap();
        let choices = vec![("auto".to_owned(), "Auto".to_owned())];
        workspace.save_copilot_picker(&choices).unwrap();
        assert_eq!(
            workspace.copilot_picker_entry().unwrap(),
            (choices.clone(), true)
        );
        let now = chrono::Utc::now().timestamp();
        for entry in [
            json!(choices),
            json!({"choices":choices,"build":"old","checked":now}),
            json!({"choices":choices,"build":env!("CARGO_PKG_VERSION"),"checked":now-21600}),
            json!({"choices":choices,"build":env!("CARGO_PKG_VERSION"),"checked":now+600}),
        ] {
            workspace
                .0
                .execute(
                    "UPDATE engine_picker_cache SET choices=? WHERE instance=?",
                    (entry.to_string(), INSTANCE),
                )
                .unwrap();
            assert_eq!(
                workspace.copilot_picker_entry().unwrap(),
                (choices.clone(), false)
            );
        }
    }
    #[test]
    fn picker_survives_restart_and_stays_in_its_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.sqlite");
        let choices = vec![
            ("auto".into(), "Auto".into()),
            ("second".into(), "Second".into()),
        ];
        let workspace = crate::Workspace::open(&path).unwrap();
        assert!(workspace.copilot_picker_cache().unwrap().is_empty());
        workspace.save_copilot_picker(&choices).unwrap();
        drop(workspace);
        assert_eq!(
            crate::Workspace::open(&path)
                .unwrap()
                .copilot_picker_cache()
                .unwrap(),
            choices
        );
        assert!(
            crate::Workspace::open(&dir.path().join("other.sqlite"))
                .unwrap()
                .copilot_picker_cache()
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn account_errors_require_matching_code_and_copilot_login_message() {
        for message in [
            "Your GitHub token has expired",
            "Bad credentials",
            "Invalid token",
            "Not signed in. Run copilot login.",
        ] {
            assert!(login_refused(&json!({"code":-32000,"message":message})));
            assert!(!login_refused(&json!({"code":-32603,"message":message})));
        }
        for message in [
            "MCP server returned 401 Unauthorized",
            "missing credentials",
            "context window token limit reached",
            "tool not authorized by policy",
        ] {
            assert!(!login_refused(&json!({"code":-32000,"message":message})));
        }
    }
    #[test]
    fn rates_and_auto_default() {
        let session = json!({"configOptions":[{"type":"select","category":"model","currentValue":"haiku","options":[
            {"value":"haiku","name":"Haiku","_meta":{"copilotUsage":"0.33x"}},
            {"value":"auto","name":"Auto","_meta":{"copilotUsage":"unknown"}},
            {"value":"../invalid","name":"ignored"}]}]});
        assert_eq!(
            catalog_from_session(&session).unwrap(),
            json!({"default":"auto","options":[
            {"id":"haiku","label":"Haiku · 0.33x"},{"id":"auto","label":"Auto"}]})
        );
    }
    #[tokio::test]
    #[ignore = "requires isolated Copilot 1.0.105 with no model selector"]
    async fn real_auto_only_catalog() {
        let path = std::env::var_os("NEXMIND_TEST_COPILOT").unwrap();
        assert!(discover(Path::new(&path)).await.unwrap().is_none());
    }

    #[tokio::test]
    #[ignore = "requires an isolated Copilot CLI without a model selector on PATH"]
    async fn real_refresh_preserves_previous_picker_options() {
        let previous = vec![("previous".into(), "Previous selection".into())];
        assert_eq!(refreshed_choices(previous.clone()).await.unwrap(), previous);
        assert_eq!(
            model_choices().await.unwrap(),
            vec![("auto".into(), "Auto".into())]
        );
    }
}

pub const SCOPE: &str = "cli:copilot";
pub const INSTANCE: &str = "githubCopilot";

pub fn executable() -> Result<std::path::PathBuf, String> {
    #[cfg(windows)]
    for prefix in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|dir| dir.is_absolute())
    {
        let native = prefix.join("copilot.exe");
        if native.is_file() {
            return Ok(native);
        }
        let Ok(shim) = std::fs::read_to_string(prefix.join("copilot.cmd")) else {
            continue;
        };
        if !shim
            .replace('\\', "/")
            .contains("node_modules/@github/copilot/npm-loader.js")
        {
            continue;
        }
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            _ => continue,
        };
        let modules = prefix.join("node_modules");
        for root in [modules.join("@github/copilot/node_modules"), modules] {
            let native = root.join(format!("@github/copilot-win32-{arch}/copilot.exe"));
            if native.is_file() {
                return Ok(native);
            }
        }
    }
    crate::local_cli::local_executable("copilot")
        .ok_or_else(|| "未找到 GitHub Copilot CLI，请检查本机路径".to_owned())
}

pub async fn model_choices() -> Result<Vec<(String, String)>, String> {
    refreshed_choices(Vec::new()).await
}

pub async fn refreshed_choices(
    previous: Vec<(String, String)>,
) -> Result<Vec<(String, String)>, String> {
    let choices = discovered_choices().await?;
    if choices.is_empty() {
        return Ok(if previous.is_empty() {
            vec![("auto".into(), "Auto".into())]
        } else {
            previous
        });
    }
    Ok(choices)
}

pub async fn discovered_choices() -> Result<Vec<(String, String)>, String> {
    let Some(catalog) = discover(&executable()?).await? else {
        return Ok(Vec::new());
    };
    Ok(catalog["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            Some((
                row["id"].as_str()?.to_owned(),
                row["label"].as_str()?.to_owned(),
            ))
        })
        .collect())
}

pub fn start(
    runtime: &tokio::runtime::Handle,
    model: String,
    messages: Vec<Value>,
    minutes: Option<u16>,
    run: Option<crate::person_messages::ToolRun>,
    anchor: Option<i64>,
) -> tokio::sync::mpsc::Receiver<crate::ollama::ReplyEvent> {
    crate::grok::start_acp(
        crate::grok::AcpEngine::Copilot,
        runtime,
        model,
        messages,
        minutes,
        run,
        anchor,
    )
}
