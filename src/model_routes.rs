use super::ReplyError;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy, Default, PartialOrd, Ord, PartialEq, Eq, Debug)]
pub(super) enum Route {
    #[default]
    Chat,
    Responses,
    ReasoningOff,
}

#[derive(Clone, Default)]
pub(super) struct Routes(Arc<Mutex<HashMap<String, Route>>>);
impl Routes {
    pub fn get(&self, model: &str) -> Route {
        self.0
            .lock()
            .ok()
            .and_then(|m| m.get(model).copied())
            .unwrap_or_default()
    }
    pub fn advance(&self, model: &str, to: Route) -> Route {
        let Ok(mut map) = self.0.lock() else {
            return to;
        };
        // A long-running gateway can serve many transient model IDs. Dropping a
        // hint only means the next request negotiates it again.
        if map.len() >= 256 && !map.contains_key(model) {
            map.clear();
        }
        let value = map.entry(model.to_owned()).or_default();
        *value = (*value).max(to);
        *value
    }
}
pub(super) fn tool_route(base: &str) -> Route {
    let official = reqwest::Url::parse(base).is_ok_and(|u| {
        u.scheme() == "https"
            && u.path().trim_end_matches('/') == "/v1"
            && u.host_str()
                .is_some_and(|h| h == "api.openai.com" || h.ends_with(".api.openai.com"))
    });
    if official {
        Route::Responses
    } else {
        Route::ReasoningOff
    }
}
pub(super) async fn refusal(mut response: reqwest::Response) -> Result<String, ReplyError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len() + chunk.len() > 64 * 1024 {
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).to_lowercase())
}
pub(super) fn unavailable(status: u16, body: &str) -> bool {
    let error = serde_json::from_str::<Value>(body).ok();
    match status {
        404 | 405 => {
            error
                .as_ref()
                .and_then(|v| v.pointer("/error/code"))
                .and_then(Value::as_str)
                != Some("model_not_found")
        }
        401 | 403 => error
            .as_ref()
            .and_then(|v| v.pointer("/error/message"))
            .and_then(Value::as_str)
            .is_some_and(|m| m.contains("missing scope")),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ollama::{self, Provider},
        person_messages::ToolRun,
    };
    use axum::{Json, Router, http::StatusCode, response::IntoResponse, routing::post};
    use serde_json::json;
    #[tokio::test]
    async fn bounded_negotiation_keeps_tools_and_does_not_affect_plain_chat() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let trace = seen.clone();
        let chat = move |Json(body): Json<Value>| {
            let trace = trace.clone();
            async move {
                let tools = body["tools"].is_array();
                let off = body["reasoning_effort"] == "none";
                trace.lock().unwrap().push((tools, off));
                if tools && !off {
                    return (
                        StatusCode::BAD_REQUEST,
                        "Function tools with reasoning_effort require /v1/responses",
                    )
                        .into_response();
                }
                "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"},\"finish_reason\":\"stop\"}]}\n\n".into_response()
            }
        };
        let router = Router::new()
            .route("/v1/chat/completions", post(chat))
            .route("/v1/responses", post(|| async { StatusCode::NOT_FOUND }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let p = Provider::connect(Some(&url), None).unwrap();
        let invoke = |name: &str, tools: bool| {
            let (tx, mut rx) = tokio::sync::mpsc::channel(4);
            let p = p.clone();
            let name = name.to_owned();
            async move {
                let run = tools.then(|| ToolRun {
                    path: Default::default(),
                    run: 0,
                });
                ollama::stream(
                    p,
                    name,
                    vec![json!({"role":"user","content":"OK"})],
                    &tx,
                    None,
                    run,
                )
                .await
                .unwrap();
                assert!(matches!(rx.try_recv(),Ok(ollama::ReplyEvent::Text(text))if text=="OK"));
            }
        };
        invoke("one", true).await;
        invoke("one", true).await;
        invoke("one", false).await;
        p.routes.advance("two", Route::Responses);
        invoke("two", true).await;
        assert_eq!(
            *seen.lock().unwrap(),
            [
                (true, false),
                (true, true),
                (true, true),
                (false, false),
                (true, true)
            ]
        );
        assert_eq!(p.routes.get("one"), Route::ReasoningOff);
        server.abort();
    }
    #[test]
    fn chooses_the_official_route_only_for_its_api_and_classifies_scopes() {
        for url in [
            "https://api.openai.com/v1",
            "https://other.api.openai.com/v1/",
        ] {
            assert_eq!(tool_route(url), Route::Responses);
        }
        for url in [
            "https://foo.test/v1",
            "https://api.openai.com/foo/v1",
            "https://api.openai.com.example/v1",
        ] {
            assert_eq!(tool_route(url), Route::ReasoningOff);
        }
        assert!(unavailable(404, "not found"));
        assert!(!unavailable(404, r#"{"error":{"code":"model_not_found"}}"#));
        assert!(unavailable(
            403,
            r#"{"error":{"message":"missing scopes: api.responses.write"}}"#
        ));
        assert!(!unavailable(401, "invalid key"));
    }
}
