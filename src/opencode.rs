use crate::{grok::client::Client, local_cli::local_executable};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};

pub const INSTANCE: &str = "opencodeGo";
pub const SCOPE: &str = "cli:opencode";

pub(crate) fn executable() -> Result<PathBuf, String> {
    #[cfg(not(windows))]
    let path = local_executable("opencode");
    #[cfg(windows)]
    let path = {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let default_prefix = std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("npm"));
        std::env::split_paths(&path)
            .chain(default_prefix.clone())
            .filter(|dir| dir.is_absolute())
            .find_map(|dir| {
                let exe = dir.join("opencode.exe");
                if exe.is_file() {
                    return Some(exe);
                }
                let shim = std::fs::read_to_string(dir.join("opencode.cmd"))
                    .ok()?
                    .replace('\\', "/");
                ["@opencode/cli", "opencode-ai"].iter().find_map(|package| {
                    let target = format!("node_modules/{package}/bin/opencode.exe");
                    let exe = dir.join(&target);
                    (shim.contains(&target) && exe.is_file()).then_some(exe)
                })
            })
            .or_else(|| local_executable("opencode"))
            .or_else(|| {
                default_prefix
                    .map(|dir| dir.join("node_modules/opencode-ai/bin/opencode.exe"))
                    .filter(|exe| exe.is_absolute() && exe.is_file())
            })
    };
    path.ok_or_else(|| "未找到 OpenCode CLI，请检查本机安装路径".to_owned())
}

#[derive(serde::Serialize, Debug)]
pub struct ModelOption {
    pub id: String,
    pub label: String,
}

fn title(id: &str) -> String {
    id.split(['-', '_', '.'])
        .filter(|s| !s.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .unwrap()
                .to_uppercase()
                .chain(chars)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn collect_models(options: &Value, models: &mut Vec<ModelOption>) {
    for entry in options.as_array().into_iter().flatten() {
        let Some(id) = entry["value"].as_str() else {
            collect_models(&entry["options"], models);
            continue;
        };
        let Some((provider, slug)) = id.split_once('/') else {
            continue;
        };
        if provider.is_empty()
            || slug.is_empty()
            || id.chars().any(|c| c.is_whitespace() || c < ' ')
            || models.iter().any(|m| m.id == id)
        {
            continue;
        }
        let provider = match provider {
            "opencode" => "Zen".into(),
            "opencode-go" => "Go".into(),
            "openrouter" => "OpenRouter".into(),
            other => title(other),
        };
        let raw = entry["name"].as_str().unwrap_or("").trim();
        let name = raw.split_once('/').map_or(raw, |(_, name)| name).trim();
        let name = if name.is_empty() {
            title(slug)
        } else {
            name.to_owned()
        };
        models.push(ModelOption {
            id: id.into(),
            label: format!("{provider} · {name}"),
        });
    }
}

pub async fn models() -> Result<Vec<String>, String> {
    Ok(catalog().await?.1.into_iter().map(|m| m.id).collect())
}

async fn discovery_directory() -> Result<PathBuf, String> {
    let root = crate::Workspace::local_directory()
        .map_err(|e| e.to_string())?
        .join("providers/opencode");
    let directory = root.join("discovery");
    if directory.join(".git/HEAD").is_file() {
        return Ok(directory);
    }
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let stage = tempfile::tempdir_in(&root).map_err(|e| e.to_string())?;
    for args in [
        &["init", "--quiet", "--template="][..],
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "--no-verify",
            "-m",
            "NexMind model discovery",
        ],
    ] {
        let mut git = tokio::process::Command::new("git");
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                git.env_remove(key);
            }
        }
        git.current_dir(stage.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .args([
                "-c",
                "user.name=NexMind",
                "-c",
                "user.email=discovery@nexmind.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=.git/no-hooks",
                "-c",
                "core.fsmonitor=false",
            ]);
        if !crate::local_cli::probe_output(git, args, false)
            .await
            .is_some_and(|(ok, _)| ok)
        {
            // Older installations may have OpenCode without Git.
            return Ok(directory);
        }
    }
    if let Err(e) = std::fs::rename(stage.path().join(".git"), directory.join(".git")) {
        if !directory.join(".git/HEAD").is_file() {
            return Err(e.to_string());
        }
    }
    Ok(directory)
}

const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

fn track_probe(
    cwd: &std::path::Path,
    id: &str,
) -> rusqlite::Result<(rusqlite::Connection, Vec<String>)> {
    let db = rusqlite::Connection::open(cwd.join(".nexmind-probes.sqlite3"))?;
    db.busy_timeout(Duration::from_millis(200))?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS probes(id TEXT PRIMARY KEY, opened INTEGER NOT NULL)",
    )?;
    db.execute("INSERT OR REPLACE INTO probes VALUES(?,unixepoch())", [id])?;
    let abandoned = db
        .prepare("SELECT id FROM probes WHERE id<>?1 AND opened<unixepoch()-?2 ORDER BY opened,id")?
        .query_map(rusqlite::params![id, 2 * PROBE_TIMEOUT.as_secs()], |r| {
            r.get(0)
        })?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok((db, abandoned))
}

pub async fn catalog() -> Result<(String, Vec<ModelOption>), String> {
    let exe = executable()?;
    let cwd = discovery_directory().await?;
    tokio::time::timeout(PROBE_TIMEOUT, async {
        let mut client = Client::launch_opencode(&exe, &cwd).await?;
        let response = client
            .request("session/new", json!({"cwd":cwd,"mcpServers":[]}))
            .await?;
        let delete = &client.initialization["agentCapabilities"]["sessionCapabilities"]["delete"];
        if (delete.is_object() || delete == true)
            && let Some(id) = response["sessionId"].as_str().filter(|id| !id.is_empty())
        {
            let ledger = track_probe(&cwd, id).ok();
            let _ = tokio::time::timeout(Duration::from_secs(2), async move {
                let abandoned = ledger
                    .as_ref()
                    .map(|(_, ids)| ids.as_slice())
                    .unwrap_or_default();
                for session in std::iter::once(id).chain(abandoned.iter().map(String::as_str)) {
                    if client
                        .request("session/delete", json!({"sessionId":session}))
                        .await
                        .is_ok()
                        && let Some((db, _)) = &ledger
                    {
                        let _ = db.execute("DELETE FROM probes WHERE id=?", [session]);
                    }
                }
            })
            .await;
        }
        let mut ids = Vec::new();
        let mut current = None;
        if let Some(option) = response["configOptions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|o| o["id"] == "model" && o["type"] == "select")
        {
            current = option["currentValue"].as_str();
            collect_models(&option["options"], &mut ids);
        }
        if ids.is_empty() {
            return Err("OpenCode 未提供可选模型，请检查 CLI 提供商配置".into());
        }
        let default = current
            .filter(|id| ids.iter().any(|known| known.id == *id))
            .unwrap_or(&ids[0].id);
        Ok((default.to_owned(), ids))
    })
    .await
    .map_err(|_| "OpenCode 模型检测超时".to_owned())?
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
        crate::grok::AcpEngine::OpenCode,
        runtime,
        model,
        messages,
        minutes,
        run,
        anchor,
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn grouped_models_keep_selectable_ids_and_provider_names() {
        let options = serde_json::json!([{"options":[
            {"value":"opencode/big-pickle", "name":"OpenCode Zen/Big Pickle"},
            {"value":"openrouter/vendor/model", "name":"Model"},
            {"value":"openrouter/vendor/model"}, {"value":"bad/id with spaces"}
        ]}]);
        let mut models = Vec::new();
        super::collect_models(&options, &mut models);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].label, "Zen · Big Pickle");
        assert_eq!(models[1].id, "openrouter/vendor/model");
        assert_eq!(models[1].label, "OpenRouter · Model");
    }

    #[tokio::test]
    #[ignore = "requires local OpenCode and a configured test model"]
    async fn discovers_configured_model() {
        let expected = std::env::var("NEXMIND_TEST_OPENCODE_MODEL").unwrap();
        assert!(super::models().await.unwrap().contains(&expected));
    }
}
