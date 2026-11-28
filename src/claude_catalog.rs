use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;
use tokio::io::AsyncReadExt;

pub async fn catalog(version: Option<&str>) -> Value {
    let home = directories::BaseDirs::new().map(|base| base.home_dir().to_owned());
    let configured = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|d| !d.is_empty())
        .map(std::path::PathBuf::from);
    let directory = configured
        .clone()
        .or_else(|| home.as_ref().map(|h| h.join(".claude")));
    let legacy = directory.as_ref().map(|d| d.join(".config.json"));
    let current = configured.or(home).map(|d| d.join(".claude.json"));
    let cloud = [
        "BEDROCK",
        "FOUNDRY",
        "ANTHROPIC_AWS",
        "ANTHROPIC_GOOGLE_CLOUD",
        "MANTLE",
        "VERTEX",
    ]
    .iter()
    .any(|name| std::env::var_os(format!("CLAUDE_CODE_USE_{name}")).is_some_and(|v| !v.is_empty()));
    let denied = if cloud {
        Default::default()
    } else {
        tokio::task::spawn_blocking(move || denied_models(legacy.as_deref(), current.as_deref()))
            .await
            .unwrap_or_default()
    };
    let mut bytes = Vec::new();
    if let Some(dir) = directory
        && let Ok(file) = tokio::fs::File::open(dir.join("settings.json")).await
        && file
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await
            .is_ok()
        && bytes.len() <= 4 * 1024 * 1024
        && let Ok(settings) = serde_json::from_slice(&bytes)
    {
        return build(&settings, version, &denied);
    }
    build(&Value::Null, version, &denied)
}
fn model_key(id: &str) -> String {
    let lower = id.trim().to_ascii_lowercase();
    let name = lower.trim_end_matches("[1m]");
    name.rsplit_once('-')
        .filter(|(_, date)| date.len() == 8 && date.bytes().all(|v| v.is_ascii_digit()))
        .map_or(name, |(model, _)| model)
        .to_owned()
}

fn denied_models(
    legacy: Option<&std::path::Path>,
    current: Option<&std::path::Path>,
) -> std::collections::HashSet<String> {
    use std::io::Read;
    #[derive(serde::Deserialize)]
    struct Account {
        #[serde(default, rename = "modelAccessCache")]
        access: Value,
    }
    type Saved = Option<(std::path::PathBuf, std::collections::HashSet<String>)>;
    static LAST: std::sync::Mutex<Saved> = std::sync::Mutex::new(None);
    let mut saved = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let mut denied = std::collections::HashSet::new();
    for path in [legacy, current].into_iter().flatten() {
        let Ok(meta) = std::fs::metadata(path) else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }
        if meta.len() > 32 * 1024 * 1024 {
            break;
        }
        let previous = || {
            saved
                .as_ref()
                .filter(|(p, _)| p == path)
                .map(|(_, set)| set.clone())
                .unwrap_or_default()
        };
        let Ok(file) = std::fs::File::open(path) else {
            return previous();
        };
        let reader = std::io::BufReader::new(file.take(32 * 1024 * 1024 + 1));
        let parsed = serde_json::from_reader::<_, Account>(reader);
        if parsed.as_ref().is_err_and(|e| e.is_io()) {
            return previous();
        }
        if let Ok(account) = parsed {
            for row in account.access.as_array().into_iter().flatten() {
                if row["entitled"] == false
                    && let Some(id) = row["apiName"].as_str()
                {
                    denied.insert(model_key(id));
                }
            }
        }
        *saved = Some((path.to_owned(), denied.clone()));
        return denied;
    }
    *saved = None;
    denied
}

pub(super) fn triple(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split_whitespace().next()?.split('.');
    Some([
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ])
}
fn build(
    settings: &Value,
    version: Option<&str>,
    denied: &std::collections::HashSet<String>,
) -> Value {
    static SOURCE: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("claude_models.json")).expect("bundled Claude catalog")
    });
    static ID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i-u)^[a-z0-9][a-z0-9._:/-]*(?:\[1m\])?$").unwrap());
    static OFFICIAL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^claude-[a-z0-9.-]+(?:\[1m\])?$").unwrap());
    let mut rows = Vec::new();
    for model in SOURCE["models"].as_array().expect("bundled model entries") {
        let mut row = json!({"id":model["id"],"label":model["name"]});
        for key in ["contextWindow", "variants"] {
            if let Some(v) = model.get(key) {
                row[key] = v.clone();
            }
        }
        if let Some(floor) = model["minCliVersion"].as_str()
            && let Some((have, need)) = version.and_then(triple).zip(triple(floor))
            && have < need
        {
            row["needsCliUpdate"] = json!(floor);
        }
        rows.push(row);
    }
    let mut add = |id: &str, label: &str, custom: bool| {
        if !ID.is_match(id) || rows.iter().any(|r| r["id"] == id) {
            return;
        }
        let mut row = json!({"id":id,"label":if label.is_empty(){id}else{label}});
        if custom {
            row["custom"] = json!(true);
        }
        rows.push(row);
    };
    for field in ["availableModels", "customModels", "extraModels"] {
        for item in settings[field].as_array().into_iter().flatten() {
            let id = item.as_str().or_else(|| {
                ["id", "model", "slug"]
                    .iter()
                    .find_map(|k| item[k].as_str())
            });
            if let Some(id) = id {
                let label = ["name", "displayName", "label"]
                    .iter()
                    .find_map(|k| item[k].as_str())
                    .unwrap_or(id);
                add(id, label, field != "extraModels" || !OFFICIAL.is_match(id));
            }
        }
    }
    let env = |name: &str| {
        settings["env"]
            .get(name)
            .filter(|v| !v.is_null())
            .map(|v| v.as_str().unwrap_or("").to_owned())
            .or_else(|| std::env::var(name).ok())
            .unwrap_or_default()
    };
    add(&env("ANTHROPIC_MODEL"), "", true);
    add(
        env("ANTHROPIC_CUSTOM_MODEL_OPTION").trim(),
        env("ANTHROPIC_CUSTOM_MODEL_OPTION_NAME").trim(),
        true,
    );
    for tier in ["OPUS", "SONNET", "HAIKU"] {
        let id = env(&format!("ANTHROPIC_DEFAULT_{tier}_MODEL"));
        if !OFFICIAL.is_match(id.trim()) {
            add(id.trim(), "", true);
        }
    }
    for row in &mut rows {
        if row["custom"] != true
            && row["id"]
                .as_str()
                .is_some_and(|id| denied.contains(&model_key(id)))
        {
            row["orgBlocked"] = json!(true);
        }
    }
    let default = &SOURCE["default"];
    let chosen = if rows
        .iter()
        .any(|r| &r["id"] == default && r["needsCliUpdate"].is_null() && r["orgBlocked"] != true)
    {
        default
    } else {
        rows.iter()
            .find(|r| {
                r["needsCliUpdate"].is_null() && r["orgBlocked"] != true && r["custom"] != true
            })
            .map(|r| &r["id"])
            .unwrap_or(default)
    };
    json!({"default":chosen,"options":rows})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_denied_official_options_change_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join(".config.json");
        let current = dir.path().join(".claude.json");
        std::fs::write(&current,r#"{"modelAccessCache":[{"apiName":"Claude-Sonnet-5-20261120[1m]","entitled":false},{"apiName":"local-reader","entitled":false},{"apiName":"claude-opus-5","entitled":"false"}]}"#).unwrap();
        let deny = denied_models(Some(&legacy), Some(&current));
        let catalog = build(&json!({"customModels":["local-reader"]}), None, &deny);
        assert_ne!(catalog["default"], "claude-sonnet-5");
        let marked: Vec<_> = catalog["options"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["orgBlocked"] == true)
            .collect();
        assert!(marked.iter().any(|r| r["id"] == "claude-sonnet-5"));
        assert!(
            marked
                .iter()
                .all(|r| model_key(r["id"].as_str().unwrap()) == "claude-sonnet-5")
        );
        std::fs::write(&legacy, "{}").unwrap();
        assert!(denied_models(Some(&legacy), Some(&current)).is_empty());
    }
    #[test]
    fn cli_version_controls_update_hint_and_duplicates_keep_the_official_label() {
        let settings = json!({"availableModels":[{"model":"local-reader","displayName":"Reader"},"claude-fable-5-2","bad id"]});
        let catalog = build(
            &settings,
            Some("2.1.320 (Claude Code)"),
            &Default::default(),
        );
        let rows = catalog["options"].as_array().unwrap();
        let fable: Vec<_> = rows
            .iter()
            .filter(|row| row["id"] == "claude-fable-5-2")
            .collect();
        assert_eq!(fable.len(), 1);
        assert_eq!(fable[0]["needsCliUpdate"], "2.1.321");
        assert_eq!(fable[0]["label"], "Claude Fable 5.2");
        assert!(
            rows.iter()
                .any(|r| r["id"] == "local-reader" && r["custom"] == true)
        );
        assert!(rows.iter().all(|r| r["id"] != "bad id"));
    }
}
