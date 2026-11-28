use crate::local_cli::{local_executable, probe_output};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;
use tokio::process::Command;

fn auth_status(output: &[u8]) -> Option<bool> {
    let text = std::str::from_utf8(output).ok()?.trim();
    if let Ok(object) = serde_json::from_str::<Value>(text) {
        return [
            "/isAuthenticated",
            "/authenticated",
            "/loggedIn",
            "/logged_in",
            "/auth/isAuthenticated",
            "/auth/authenticated",
            "/status",
            "/auth/status",
        ]
        .iter()
        .filter_map(|key| object.pointer(key))
        .find_map(|v| {
            if let Some(flag) = v.as_bool() {
                return Some(flag);
            }
            match v.as_str()?.trim().to_ascii_lowercase().as_str() {
                "true" | "authenticated" | "logged_in" | "logged-in" | "yes" => Some(true),
                "false" | "unauthenticated" | "logged_out" | "logged-out" | "no" => Some(false),
                _ => None,
            }
        });
    }
    let text = text.to_ascii_lowercase();
    if [
        "not logged in",
        "not signed in",
        "not authenticated",
        "unauthenticated",
        "logged out",
    ]
    .iter()
    .any(|s| text.contains(s))
    {
        return Some(false);
    }
    [
        "login successful",
        "logged in",
        "signed in",
        "authenticated",
    ]
    .iter()
    .any(|s| text.contains(s))
    .then_some(true)
}

pub const INSTANCE: &str = "cursor";

pub fn executable() -> Option<std::path::PathBuf> {
    local_executable("cursor-agent")
}

pub async fn snapshot(path: Option<&std::path::Path>) -> Value {
    static VERSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^\d{4}\.\d{1,2}\.\d{1,2}(?:-[0-9a-z]+)?$").unwrap());
    let Some(path) = path else {
        return json!({"state":"unavailable","reason":"未找到 Cursor Agent CLI"});
    };
    let version = probe_output(Command::new(&path), &["--version"], false)
        .await
        .and_then(|(ok, bytes)| ok.then(|| String::from_utf8(bytes).ok()).flatten())
        .map(|s| s.trim().to_owned())
        .filter(|s| VERSION.is_match(s));
    let Some(version) = version else {
        return json!({"state":"unavailable","reason":"无法识别 Cursor Agent CLI 版本"});
    };
    let mut authenticated = has_credentials();
    if !authenticated {
        for args in [&["status", "--format", "json"][..], &["status"][..]] {
            if let Some((true, bytes)) = probe_output(Command::new(&path), args, false).await
                && let Some(flag) = auth_status(&bytes)
            {
                authenticated = flag;
                break;
            }
        }
    }
    json!({"state":"available","version":version,"authenticated":authenticated})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_distinguishes_missing_information_and_explicit_logout() {
        for (text, want) in [
            (r#"{"auth":{"authenticated":"yes"}}"#, Some(true)),
            (
                r#"{"isAuthenticated":false,"status":"authenticated"}"#,
                Some(false),
            ),
            ("Not logged in", Some(false)),
            ("Login successful! Logged in", Some(true)),
            (r#"{"email":"authenticated@example.invalid"}"#, None),
            ("Cursor Agent CLI", None),
        ] {
            assert_eq!(auth_status(text.as_bytes()), want);
        }
    }
}

/// Live CLI options to merge into the packaged catalog when ACP discovery fails.
pub async fn text_models(path: &std::path::Path, packaged: &Value) -> Option<Value> {
    for args in [["models"], ["--list-models"]] {
        if let Some((true, bytes)) = probe_output(Command::new(path), &args, false).await
            && let Ok(text) = std::str::from_utf8(&bytes)
            && let Some(result) = parse_model_output(text, packaged)
        {
            return Some(result);
        }
    }
    None
}

fn valid_id(id: &str) -> bool {
    id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:+-".contains(&b))
}
fn append_model(options: &mut Vec<Value>, id: &str, label: &str) {
    if options.iter().any(|o| o["id"] == id) {
        return;
    }
    let label = if label.is_empty() {
        id.split(['-', '_', '.', '/'])
            .filter(|part| !part.is_empty())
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
    } else {
        label.to_owned()
    };
    options.push(json!({"id":id,"label":label}));
}

fn parse_json_models(value: &Value, packaged: &Value) -> Option<Value> {
    let rows = value.as_array().or_else(|| {
        ["models", "data", "modelIds"]
            .iter()
            .find_map(|key| value[key].as_array())
    })?;
    let mut options = packaged["options"].as_array().cloned().unwrap_or_default();
    let mut live = Vec::new();
    for row in rows {
        let id = row.as_str().or_else(|| {
            ["id", "modelId", "slug", "name"]
                .iter()
                .map(|key| &row[key])
                .find(|v| !v.is_null())
                .and_then(Value::as_str)
        });
        let Some(id) = id.filter(|id| valid_id(id)) else {
            continue;
        };
        let label = ["label", "displayName"]
            .iter()
            .filter_map(|key| row.get(*key)?.as_str())
            .find(|s| !s.is_empty())
            .or_else(|| row.get("name")?.as_str().filter(|s| *s != id))
            .unwrap_or("");
        live.push(id);
        append_model(&mut options, id, label.trim());
    }
    let selected = [&value["default"], &packaged["default"]]
        .iter()
        .filter_map(|v| v.as_str())
        .find(|id| live.contains(id))
        .or_else(|| live.first().copied())?;
    Some(json!({"default":selected,"options":options}))
}

fn parse_model_output(text: &str, packaged: &Value) -> Option<Value> {
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        return parse_json_models(&value, packaged);
    }
    parse_model_lines(text, packaged).or_else(|| {
        let start = text.find(['{', '['])?;
        let value = serde_json::Deserializer::from_str(&text[start..])
            .into_iter::<Value>()
            .next()?
            .ok()?;
        parse_json_models(&value, packaged)
    })
}

fn parse_model_lines(text: &str, packaged: &Value) -> Option<Value> {
    static HEADER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:available\s+)?models?\b").unwrap());
    static SEP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+[—–|:\-]\s+|\s{2,}").unwrap());
    let mut options = packaged["options"].as_array().cloned().unwrap_or_default();
    let mut live = Vec::new();
    let mut default = None;
    let mut current = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with('#') || HEADER.is_match(line) {
            continue;
        }
        let mut fields = SEP.split(
            line.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '*' | '•' | '-')),
        );
        let id = fields.next()?.trim();
        if !valid_id(id) {
            continue;
        }
        let raw = fields.collect::<Vec<_>>().join(" ");
        let mut label = raw.trim();
        for (marker, selected) in [("(default)", &mut default), ("(current)", &mut current)] {
            if label.to_ascii_lowercase().ends_with(marker) {
                *selected = Some(id);
                label = label[..label.len() - marker.len()].trim_end();
            }
        }
        live.push(id);
        append_model(&mut options, id, label);
    }
    let selected = default
        .or(current)
        .or_else(|| packaged["default"].as_str().filter(|id| live.contains(id)))
        .or_else(|| live.first().copied())?;
    Some(json!({"default":selected,"options":options}))
}

#[cfg(test)]
mod model_tests {
    use super::*;
    #[test]
    fn json_models_accept_documented_shapes_and_prefer_live_default() {
        let packaged = json!({"default":"auto","options":[{"id":"auto","label":"Auto"}]});
        for payload in [
            json!(["a-b"]),
            json!({"data":[{"slug":"a-b"}]}),
            json!({"modelIds":["a-b"]}),
        ] {
            assert_eq!(
                parse_model_output(&payload.to_string(), &packaged).unwrap()["options"][1]["label"],
                "A B"
            );
        }
        let raw = r#"{"default":"foo","models":["auto",{"modelId":"foo","displayName":"Foo model"},"foo","bad id"]}"#;
        let result = parse_model_output(raw, &packaged).unwrap();
        assert_eq!(
            result,
            json!({"default":"foo","options":[{"id":"auto","label":"Auto"},{"id":"foo","label":"Foo model"}]})
        );
        assert_eq!(
            parse_model_output(r#"{"data":["bad/id"]}"#, &packaged),
            None
        );
    }
    #[test]
    fn parses_markers_and_preserves_packaged_labels() {
        let packaged = json!({"default":"auto","options":[{"id":"auto","label":"Auto"}]});
        let live = "Available models:\n• auto - Automatic (current)\n* x-y — Experimental (default)\nx-y - duplicate\ninvalid/id - invalid";
        assert_eq!(
            parse_model_lines(live, &packaged),
            Some(
                json!({"default":"x-y","options":[{"id":"auto","label":"Auto"},{"id":"x-y","label":"Experimental"}]})
            )
        );
        assert_eq!(
            parse_model_lines("Models:\n# none\ninvalid/id", &packaged),
            None
        );
        assert_eq!(
            parse_model_lines("x-y", &packaged).unwrap()["default"],
            "x-y"
        );
    }
}

fn session_catalog(session: &Value, packaged: &Value) -> Option<Value> {
    let mut discovered = Vec::new();
    let default = packaged["default"].as_str()?;
    let options = session["models"]["availableModels"].as_array()?;
    for entry in options {
        let Some(raw) = entry["modelId"].as_str() else {
            continue;
        };
        let base = raw.split('[').next()?.trim();
        let id = if base.eq_ignore_ascii_case("default") {
            default
        } else {
            base
        };
        if valid_id(id) {
            let label = entry["name"].as_str().unwrap_or("").trim();
            append_model(
                &mut discovered,
                id,
                if label.eq_ignore_ascii_case(id) {
                    ""
                } else {
                    label
                },
            );
        }
    }
    if discovered.is_empty() {
        return None;
    }
    let mut options: Vec<Value> = packaged["options"]
        .as_array()?
        .iter()
        .filter(|opt| {
            opt["id"].as_str().is_some_and(|id| {
                id == default
                    || discovered
                        .iter()
                        .any(|m| m["id"] == id.strip_suffix("-fast").unwrap_or(id))
            })
        })
        .cloned()
        .collect();
    for row in discovered {
        if !options.iter().any(|known| known["id"] == row["id"]) {
            options.push(row);
        }
    }
    Some(json!({"default":default,"options":options}))
}

/// Current Cursor models from the pinned OpenMausBot model manifest.
pub fn bundled_catalog() -> Value {
    json!({
        "default": "auto",
        "options": [
            {
                "id": "auto",
                "label": "Auto"
            },
            {
                "id": "composer-2.5",
                "label": "Composer 2.5"
            },
            {
                "id": "composer-2.5-fast",
                "label": "Composer 2.5 Fast"
            },
            {
                "id": "gpt-5.3-codex",
                "label": "Codex 5.3"
            },
            {
                "id": "claude-sonnet-5-thinking-high",
                "label": "Claude Sonnet 5 1M Thinking"
            }
        ]
    })
}

pub async fn discover_models(path: &std::path::Path) -> Value {
    let packaged = bundled_catalog();
    let probe = async {
        let dir = tempfile::tempdir().ok()?;
        let mut client = crate::grok::client::Client::cursor_probe(path, dir.path())
            .await
            .ok()?;
        let session = client
            .request("session/new", json!({"cwd":dir.path(),"mcpServers":[]}))
            .await
            .ok()?;
        let models = session_catalog(&session, &packaged);
        let _ = client.disconnect().await;
        models
    };
    if let Ok(Some(catalog)) = tokio::time::timeout(std::time::Duration::from_secs(15), probe).await
    {
        return catalog;
    }
    text_models(path, &packaged).await.unwrap_or(packaged)
}

#[cfg(test)]
mod session_models {
    use super::*;
    #[tokio::test]
    async fn missing_cli_falls_back_to_pinned_models() {
        let dir = tempfile::tempdir().unwrap();
        let result = discover_models(&dir.path().join("absent-cursor-agent")).await;
        assert_eq!(result["default"], "auto");
        assert_eq!(result["options"].as_array().unwrap().len(), 5);
        assert_eq!(
            result["options"][2],
            json!({"id":"composer-2.5-fast","label":"Composer 2.5 Fast"})
        );
        assert_eq!(result, bundled_catalog());
    }

    #[test]
    fn keeps_only_offered_bases_and_packaged_fast_variants() {
        let packaged = json!({"default":"auto","options":[{"id":"auto","label":"Auto"},{"id":"foo-fast","label":"Foo Fast"},{"id":"missing","label":"Missing"}]});
        let session = json!({"models":{"availableModels":[{"modelId":"default[]","name":"Auto"},{"modelId":"foo[fast=true]","name":"Foo"},{"modelId":"foo[fast=false]","name":"Foo"}]}});
        assert_eq!(
            session_catalog(&session, &packaged).unwrap()["options"],
            json!([{"id":"auto","label":"Auto"},{"id":"foo-fast","label":"Foo Fast"},{"id":"foo","label":"Foo"}])
        );
        assert!(session_catalog(&json!({"models":{"availableModels":[]}}), &packaged).is_none());
    }
}

fn model_parameter<'a>(id: &'a str, key: &str) -> Option<&'a str> {
    let (_, params) = id.trim_end().strip_suffix(']')?.split_once('[')?;
    params
        .split(',')
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
}

fn resolve_model<'a>(rows: &'a Value, wanted: &str) -> Option<&'a str> {
    let wanted = wanted.trim().to_ascii_lowercase();
    let rows = rows.as_array()?;
    let ids = rows
        .iter()
        .filter_map(|row| row["modelId"].as_str())
        .filter(|id| !id.is_empty());
    let base = |id: &str, stem: &str| {
        id.split('[')
            .next()
            .unwrap_or(id)
            .trim()
            .eq_ignore_ascii_case(stem)
    };
    let fast =
        |id: &str| model_parameter(id, "fast").is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let (stem, wants_fast) = wanted
        .strip_suffix("-fast")
        .map_or((wanted.as_str(), false), |s| (s, true));
    ids.clone()
        .find(|id| id.eq_ignore_ascii_case(&wanted))
        .or_else(|| ids.clone().find(|id| base(id, &wanted) && !fast(id)))
        .or_else(|| ids.clone().find(|id| base(id, &wanted)))
        .or_else(|| {
            ids.clone()
                .find(|id| wants_fast && base(id, stem) && fast(id))
        })
        .or_else(|| {
            let (stem, effort) = stem.rsplit_once('-')?;
            if !matches!(
                effort,
                "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
            ) {
                return None;
            }
            ids.clone().find(|id| {
                base(id, stem)
                    && fast(id) == wants_fast
                    && ["reasoning_effort", "effort", "reasoning"]
                        .iter()
                        .find_map(|key| model_parameter(id, key))
                        .is_some_and(|v| v.eq_ignore_ascii_case(effort))
            })
        })
        .or_else(|| {
            rows.iter()
                .find(|r| {
                    r["name"]
                        .as_str()
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case(&wanted))
                })
                .and_then(|r| r["modelId"].as_str())
        })
        .or_else(|| {
            ids.clone()
                .find(|id| matches!(wanted.as_str(), "auto" | "default") && base(id, "default"))
        })
}

fn fast_confirmed(response: &Value, value: &str) -> bool {
    response["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| o["id"] == "fast")
        .is_some_and(|o| o["currentValue"].as_str() == Some(value))
}

pub(crate) async fn configure_model(
    client: &mut crate::grok::client::Client,
    session: &str,
    model: &str,
    response: &Value,
) -> Result<(), String> {
    if model.is_empty() {
        return Ok(());
    }
    let separate = response["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|o| o["id"] == "fast");
    let wants_fast = model.to_ascii_lowercase().ends_with("-fast");
    let wanted = if separate && wants_fast {
        &model[..model.len() - 5]
    } else {
        model
    };
    let models = &response["models"];
    let id = resolve_model(&models["availableModels"], wanted).unwrap_or(wanted);
    if models["currentModelId"] != id {
        client
            .request(
                "session/set_model",
                json!({"sessionId":session,"modelId":id}),
            )
            .await?;
    }
    if separate {
        let value = if wants_fast { "true" } else { "false" };
        let reply = client
            .request(
                "session/set_config_option",
                json!({"sessionId":session,"configId":"fast","value":value}),
            )
            .await?;
        if !fast_confirmed(&reply, value) {
            return Err(format!(
                "Cursor 未确认 Fast={value}，回合未发送。请检查 cursor-agent 版本。"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod model_selection {
    use super::*;
    #[test]
    fn matches_billing_mode_effort_and_confirms_echo() {
        let rows = json!([{"modelId":"x[fast=true,effort=high]"},{"modelId":"x[fast=false,effort=low]"},{"modelId":"default[]"}]);
        assert_eq!(resolve_model(&rows, "x"), Some("x[fast=false,effort=low]"));
        assert_eq!(
            resolve_model(&rows, "x-high-fast"),
            Some("x[fast=true,effort=high]")
        );
        assert_eq!(resolve_model(&rows, "auto"), Some("default[]"));
        let reply = json!({"configOptions":[{"id":"fast","currentValue":"true"}]});
        assert!(fast_confirmed(&reply, "true"));
        assert!(!fast_confirmed(&reply, "false"));
        assert!(!fast_confirmed(&json!({}), "true"));
    }
}

pub const SCOPE: &str = "cli:cursor";
pub(crate) fn has_credentials() -> bool {
    ["CURSOR_API_KEY", "CURSOR_AUTH_TOKEN"]
        .iter()
        .any(|key| std::env::var(key).is_ok_and(|v| !v.trim().is_empty()))
}
pub async fn model_choices() -> Result<Vec<(String, String)>, String> {
    let path = executable().ok_or("未找到 Cursor Agent CLI")?;
    let status = snapshot(Some(&path)).await;
    if status["state"] != "available" {
        return Err(status["reason"].as_str().unwrap_or("Cursor 不可用").into());
    }
    if status["authenticated"] != true {
        return Err("请先使用 cursor-agent login 登录 Cursor".into());
    }
    let catalog = discover_models(&path).await;
    Ok(catalog["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| Some((o["id"].as_str()?.into(), o["label"].as_str()?.into())))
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
        crate::grok::AcpEngine::Cursor,
        runtime,
        model,
        messages,
        minutes,
        run,
        anchor,
    )
}

/// Cursor may return end_turn after reporting a backend error in its final text chunk.
pub(crate) fn reply_failure(chunk: &str) -> Option<&str> {
    let message = chunk.trim_end().strip_prefix("\n\nError: ")?;
    if message.contains('\n') {
        return None;
    }
    let detail = message
        .strip_prefix("RetriableError: ")
        .or_else(|| message.strip_prefix("NonRetriableError: "))
        .unwrap_or(message)
        .trim();
    (!detail.is_empty()).then_some(detail)
}

#[cfg(test)]
mod reply_errors {
    use super::*;
    #[test]
    fn identifies_standalone_error_chunks_and_preserves_quoted_logs() {
        assert_eq!(
            reply_failure("\n\nError: RetriableError: [unavailable] HTTP 503"),
            Some("[unavailable] HTTP 503")
        );
        assert_eq!(
            reply_failure("\n\nError: NonRetriableError: unavailable\n"),
            Some("unavailable")
        );
        for text in [
            "Error: an example",
            "The log ended with:\n\nError: example",
            "\n\nError: example\n\nIt recovered.",
            "\n\nError: ",
        ] {
            assert_eq!(reply_failure(text), None);
        }
    }
}
