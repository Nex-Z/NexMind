#[path = "claude_turn.rs"]
mod turn;
pub use turn::start;
pub const SCOPE: &str = "cli:claude";
#[path = "claude_catalog.rs"]
mod models;
use crate::local_cli::{local_executable, probe_output};
pub use models::catalog;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::process::Command;

pub fn executable() -> Option<PathBuf> {
    let direct = local_executable("claude");
    #[cfg(windows)]
    if direct.is_none() {
        let path = std::env::var_os("PATH")?;
        let platform = match std::env::consts::ARCH {
            "x86_64" => "claude-code-win32-x64",
            "aarch64" => "claude-code-win32-arm64",
            _ => return None,
        };
        for prefix in std::env::split_paths(&path).filter(|p| p.is_absolute()) {
            let package = prefix.join("node_modules/@anthropic-ai/claude-code");
            for candidate in [
                package.join("bin/claude.exe"),
                package
                    .join("node_modules/@anthropic-ai")
                    .join(platform)
                    .join("claude.exe"),
            ] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    direct
}

pub(crate) async fn output(path: &Path, args: &[&str]) -> Option<(bool, Vec<u8>)> {
    probe_output(Command::new(path), args, false).await
}

pub async fn snapshot(path: Option<&Path>) -> Value {
    let Some(path) = path else {
        return json!({"state":"unavailable","reason":"未找到 Claude Code，请安装 claude 并检查本机路径"});
    };
    let version = output(path, &["--version"]).await.and_then(|(ok, bytes)| {
        if ok {
            String::from_utf8(bytes).ok()
        } else {
            None
        }
    });
    let Some(version) = version
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty() && v.len() < 256 && !v.chars().any(char::is_control))
    else {
        return json!({"state":"unavailable","reason":"Claude Code 版本检测失败或超时"});
    };
    let mut result = json!({"state":"available","version":version});
    if let Some((_, data)) = output(path, &["auth", "status", "--json"]).await
        && let Ok(status) = serde_json::from_slice::<Value>(&data)
        && let Some(logged) = status["loggedIn"].as_bool()
    {
        result["authenticated"] = json!(logged);
    }
    result
}

pub async fn model_choices() -> Result<Vec<(String, String)>, String> {
    let path = executable();
    let status = snapshot(path.as_deref()).await;
    if status["state"] != "available" {
        return Err(status["reason"]
            .as_str()
            .unwrap_or("Claude Code 不可用")
            .to_owned());
    }
    let models = catalog(status["version"].as_str()).await;
    selectable_models(&models, status["authenticated"].as_bool())
}

fn selectable_models(
    models: &Value,
    authenticated: Option<bool>,
) -> Result<Vec<(String, String)>, String> {
    let sign_in_required = authenticated == Some(false);
    let choices: Vec<_> = models["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| !sign_in_required || row["custom"] == true)
        .filter(|row| row["orgBlocked"] != true && row["needsCliUpdate"].is_null())
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            Some((
                id.to_owned(),
                row["label"].as_str().unwrap_or(id).to_owned(),
            ))
        })
        .collect();
    if sign_in_required && choices.is_empty() {
        return Err("请先登录 Claude Code，再查看官方模型".to_owned());
    }
    Ok(choices)
}

#[cfg(test)]
mod picker_tests {
    use super::*;

    #[test]
    fn sign_in_gates_official_models_and_preserves_custom_choices() {
        let models = json!({"options":[
            {"id":"opus","label":"Opus"},
            {"id":"private","custom":true,"label":"团队模型"},
            {"id":"blocked","custom":true,"orgBlocked":true}
        ]});
        for auth in [None, Some(true)] {
            assert_eq!(selectable_models(&models, auth).unwrap().len(), 2);
        }
        assert_eq!(
            selectable_models(&models, Some(false)).unwrap(),
            vec![("private".to_owned(), "团队模型".to_owned())]
        );
        let official = json!({"options":[{"id":"opus"}]});
        assert!(
            selectable_models(&official, Some(false))
                .unwrap_err()
                .contains("登录")
        );
    }
}
