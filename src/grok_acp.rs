use serde_json::Value;

/// Reads a single outstanding prompt on a Grok ACP session. Keep the RPC
/// reply distinct from the earlier completion signal: it can carry usage.
pub struct Prompt<'a> {
    pub session: &'a str,
    pub prompt: &'a str,
    pub request: u64,
}

#[derive(Debug, PartialEq)]
pub enum Event<'a> {
    Text(&'a str),
    Context(i64, Option<i64>),
    CompletionNotice(&'a Value),
    Reply(&'a Value),
    RpcError(&'a Value),
}

impl Event<'_> {
    /// The provider's diagnostic may be on the completion notification even
    /// when the peer never sends a JSON-RPC response.
    pub fn failure_message(&self) -> Option<String> {
        let (detail, limit) = match self {
            Self::Text(_) | Self::Context(..) => return None,
            Self::RpcError(e) => return Some(rpc_failure(e, "session/prompt")),
            Self::CompletionNotice(p) | Self::Reply(p) => {
                let reason = p["stopReason"].as_str()?;
                if !matches!(reason, "error" | "rate_limit") {
                    return None;
                }
                (
                    p["agentResult"].as_str().or_else(|| p["error"].as_str()),
                    reason == "rate_limit",
                )
            }
        };
        let detail = detail.unwrap_or("").trim();
        let lower = detail.to_ascii_lowercase();
        if lower.contains("authentication is temporarily unavailable")
            && lower.contains("still signed in")
        {
            return Some("Grok 暂时无法确认登录状态，账号仍已登录，请稍后重试".into());
        }
        if !detail.is_empty() {
            return Some(display_detail(detail));
        }
        Some(
            if limit {
                "Grok 账号已达到用量限制"
            } else {
                "Grok 回合执行失败"
            }
            .into(),
        )
    }
}

fn display_detail(detail: &str) -> String {
    let mut units = 0;
    crate::thread_notes::redact(detail)
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= 1500
        })
        .collect()
}

pub(super) fn rpc_failure(error: &Value, method: &str) -> String {
    let data = &error["data"];
    let detail = data
        .as_str()
        .or_else(|| data["details"].as_str())
        .or_else(|| data["message"].as_str())
        .or_else(|| data["error"]["message"].as_str());
    let message = error["message"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(if error["code"] == -32003 {
            "Grok 账号已达到用量限制"
        } else {
            "Grok ACP 请求失败"
        });
    let mut diagnostic = message.to_owned();
    if let Some(detail) = detail.filter(|d| !d.is_empty() && *d != message) {
        diagnostic.push_str(": ");
        diagnostic.push_str(detail);
    }
    let lower = diagnostic.to_ascii_lowercase();
    if lower.contains("authentication is temporarily unavailable")
        && lower.contains("still signed in")
    {
        return "Grok 暂时无法确认登录状态，账号仍已登录，请稍后重试".into();
    }
    let mut context = vec![method.to_owned()];
    if let Some(service) = data["service"].as_str() {
        context.push(format!("service: {service}"));
    }
    if let Some(name) = data["errorName"].as_str() {
        context.push(name.to_owned());
    }
    display_detail(&format!("{diagnostic} ({})", context.join(", ")))
}

impl Prompt<'_> {
    pub fn read<'a>(&self, message: &'a Value) -> Option<Event<'a>> {
        if let Some(method) = message["method"].as_str() {
            let p = &message["params"];
            if p["sessionId"].as_str() != Some(self.session) {
                return None;
            }
            return match method {
                "_x.ai/session/prompt_complete" | "x.ai/session/prompt_complete" => {
                    let id = p["promptId"].as_str().filter(|s| !s.trim().is_empty());
                    if id.is_some_and(|id| id != self.prompt) {
                        return None;
                    }
                    Some(Event::CompletionNotice(p))
                }
                "session/update" if p["update"]["sessionUpdate"] == "usage_update" => {
                    let update = &p["update"];
                    let positive = |key: &str| {
                        let direct = &update[key];
                        let value = if direct.is_null() {
                            &update["usage"][key]
                        } else {
                            direct
                        };
                        value.as_i64().filter(|n| *n > 0)
                    };
                    positive("used").map(|used| Event::Context(used, positive("size")))
                }
                "session/update"
                    if p["update"]["sessionUpdate"] == "agent_message_chunk"
                        && p["update"]["content"]["type"] == "text" =>
                {
                    p["update"]["content"]["text"].as_str().map(Event::Text)
                }
                _ => None,
            };
        }
        if message["id"].as_u64() != Some(self.request) {
            return None;
        }
        if let Some(err) = message.get("error") {
            return Some(Event::RpcError(err));
        }
        message.get("result").map(Event::Reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn acp_context_requires_positive_used_and_preserves_unknown_window() {
        let prompt = Prompt {
            session: "active",
            prompt: "prompt",
            request: 1,
        };
        for (fields, expected) in [
            (json!({"used":40}), Some(Event::Context(40, None))),
            (
                json!({"used":42,"size":"100"}),
                Some(Event::Context(42, None)),
            ),
            (
                json!({"used":null,"usage":{"used":60,"size":120}}),
                Some(Event::Context(60, Some(120))),
            ),
            (json!({"used":0,"usage":{"used":99}}), None),
            (json!({"inputTokens":99,"outputTokens":1}), None),
        ] {
            let mut update = fields;
            update["sessionUpdate"] = json!("usage_update");
            let frame =
                json!({"method":"session/update","params":{"sessionId":"active","update":update}});
            assert_eq!(prompt.read(&frame), expected);
        }
    }
    #[test]
    fn rpc_diagnostics_preserve_actionable_fields_and_bound_redacted_text() {
        let error = json!({"message":"Invalid request","data":{"error":{"message":"API key=secret123456 unavailable"},"service":"session","internal":"private-dump"}});
        let detail = rpc_failure(&error, "session/load");
        assert!(
            detail.contains("Invalid request")
                && detail.contains("unavailable")
                && detail.contains("session/load")
                && detail.contains("service: session")
        );
        assert!(!detail.contains("secret123456") && !detail.contains("private-dump"));
        let long = json!({"message":"🐭".repeat(1000)});
        assert_eq!(
            rpc_failure(&long, "authenticate").encode_utf16().count(),
            1500
        );
    }
    #[test]
    fn preserves_service_errors_and_transient_auth_state() {
        let limit = json!({"stopReason":"rate_limit"});
        assert_eq!(
            Event::Reply(&limit).failure_message().as_deref(),
            Some("Grok 账号已达到用量限制")
        );
        let server = json!({"stopReason":"rate_limit","agentResult":"503 Service Unavailable"});
        assert_eq!(
            Event::CompletionNotice(&server)
                .failure_message()
                .as_deref(),
            Some("503 Service Unavailable")
        );
        let auth = json!({"message":"401 Authentication is temporarily unavailable. You are still signed in."});
        assert!(
            Event::RpcError(&auth)
                .failure_message()
                .unwrap()
                .contains("仍已登录")
        );
    }
    #[test]
    fn routes_only_the_outstanding_prompt() {
        let prompt = Prompt {
            session: "one",
            prompt: "second",
            request: 4,
        };
        let mut notice = json!({"method":"_x.ai/session/prompt_complete","params":{"sessionId":"other","promptId":"second","agentResult":"API error 400","stopReason":"error"}});
        assert_eq!(prompt.read(&notice), None);
        notice["params"]["sessionId"] = json!("one");
        notice["params"]["promptId"] = json!("task-completed-one");
        assert_eq!(prompt.read(&notice), None);
        notice["params"]["promptId"] = Value::Null;
        assert_eq!(
            prompt.read(&notice),
            Some(Event::CompletionNotice(&notice["params"]))
        );
        let reply = json!({"id":4,"result":{"stopReason":"end_turn","usage":{"outputTokens":7}}});
        assert_eq!(prompt.read(&reply), Some(Event::Reply(&reply["result"])));
        assert_eq!(prompt.read(&json!({"id":3,"error":{"code":-32003}})), None);
        let delta = json!({"method":"session/update","params":{"sessionId":"one","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hello"}}}});
        assert_eq!(prompt.read(&delta), Some(Event::Text("hello")));
    }
}
