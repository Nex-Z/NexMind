use crate::Workspace;
use reqwest::{StatusCode, Url, redirect::Policy};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{client::IntoClientRequest, protocol::WebSocketConfig},
};

const MAX_SDP_BYTES: usize = 64 * 1024;
const MAX_RESPONSE_BYTES: usize = 512 * 1024;

pub struct LiveWebRtc {
    session_url: Url,
    azure: bool,
    model: String,
    voice: String,
    key: String,
}

#[derive(Debug)]
pub struct LiveOfferError {
    pub status: u16,
    pub message: &'static str,
}

pub struct LiveAnswer {
    pub session_id: String,
    pub sdp: String,
}

pub type SidebandSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Default)]
pub struct SpokenTranscript {
    lines: Vec<(super::LiveSpokenLine, Option<f64>)>,
    bytes: usize,
}

impl SpokenTranscript {
    pub fn append(&mut self, text: &str, at: i64, start: Option<f64>, end: Option<f64>) {
        // Keep the raw pending transcript in memory only, with a per-call bound.
        if text.is_empty() || text.len() > 128 * 1024 - self.bytes {
            return;
        }
        let timing = start
            .zip(end)
            .filter(|(start, end)| start.is_finite() && end.is_finite() && start <= end);
        if let Some((line, last_end)) = self.lines.last_mut()
            && (timing.is_none()
                || timing
                    .zip(*last_end)
                    .is_some_and(|((start, _), last)| start <= last + 1000.))
        {
            line.text.push_str(text);
            if let Some((_, end)) = timing {
                *last_end = Some(last_end.map_or(end, |last| last.max(end)));
            }
        } else if self.lines.len() < 2_000 {
            self.lines.push((
                super::LiveSpokenLine {
                    at,
                    text: text.to_owned(),
                },
                timing.map(|(_, end)| end),
            ));
        } else {
            return;
        }
        self.bytes += text.len();
    }
}

impl Workspace {
    pub fn live_webrtc(&self) -> Result<LiveWebRtc, LiveOfferError> {
        let settings = Self::read_live_preferences(&self.0)
            .map_err(|_| failure(500, "读取实时通话设置失败"))?;
        let provider = settings["provider"].as_str().unwrap_or("openai");
        let (session_url, model_field) = match provider {
            "openai" => (
                Url::parse("https://api.openai.com/v1/live/sessions").unwrap(),
                "",
            ),
            "azure" => (session_url(&settings, true)?, "azureDeployment"),
            "custom" => (session_url(&settings, false)?, "customModel"),
            _ => return Err(failure(422, "当前提供商使用独立的实时通话传输")),
        };
        let key = self
            .bound_live_key(&settings)
            .map_err(|_| failure(500, "读取实时通话密钥失败"))?
            .filter(|key| !key.is_empty())
            .ok_or_else(|| failure(409, "请先为当前实时通话提供商保存密钥"))?;
        Ok(LiveWebRtc {
            session_url,
            azure: provider == "azure",
            model: settings[model_field]
                .as_str()
                .unwrap_or("gpt-live-1")
                .to_owned(),
            voice: settings["voice"]
                .as_str()
                .filter(|voice| !voice.is_empty())
                .unwrap_or("marin")
                .to_owned(),
            key,
        })
    }
}

fn session_url(settings: &Value, azure: bool) -> Result<Url, LiveOfferError> {
    let field = if azure {
        "azureEndpoint"
    } else {
        "customEndpoint"
    };
    let endpoint = settings[field]
        .as_str()
        .filter(|raw| super::live_endpoint(raw, azure))
        .ok_or_else(|| failure(409, "请先保存有效的实时通话端点"))?;
    let mut url = Url::parse(endpoint).map_err(|_| failure(409, "实时通话端点无效"))?;
    let path = url.path().trim_end_matches('/');
    let lower = path.to_ascii_lowercase();
    let normalized = if azure {
        let root = lower
            .match_indices("/openai")
            .find(|(i, _)| matches!(lower.as_bytes().get(i + 7), None | Some(b'/')))
            .map_or(path, |(i, _)| &path[..i]);
        format!("{root}/openai/v1/live/sessions")
    } else if lower.ends_with("/live/sessions") {
        let root = &path[..path.len() - "/live/sessions".len()];
        live_path(root)
    } else {
        live_path(path)
    };
    url.set_path(&normalized);
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

fn live_path(root: &str) -> String {
    if root.to_ascii_lowercase().ends_with("/v1") {
        format!("{root}/live/sessions")
    } else {
        format!("{root}/v1/live/sessions")
    }
}

fn failure(status: u16, message: &'static str) -> LiveOfferError {
    LiveOfferError { status, message }
}

impl LiveWebRtc {
    pub fn redact_spoken(&self, transcript: SpokenTranscript) -> Vec<super::LiveSpokenLine> {
        let mut lines: Vec<_> = transcript.lines.into_iter().map(|(line, _)| line).collect();
        if let Some(first) = lines.first() {
            let joined: String = lines.iter().map(|line| line.text.as_str()).collect();
            let across_lines = joined.matches(&self.key).count()
                > lines
                    .iter()
                    .map(|line| line.text.matches(&self.key).count())
                    .sum::<usize>();
            if across_lines {
                // A credential split over pauses must be redacted before storage.
                lines = vec![super::LiveSpokenLine {
                    at: first.at,
                    text: joined,
                }];
            }
        }
        lines
            .into_iter()
            .filter_map(|line| {
                let text = crate::thread_notes::redact(&line.text.replace(&self.key, "[已隐藏]"));
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                (!text.is_empty()).then_some(super::LiveSpokenLine { at: line.at, text })
            })
            .collect()
    }

    pub fn voice(&self) -> &str {
        &self.voice
    }

    pub async fn exchange_offer(
        &self,
        sdp: &str,
        instructions: &str,
        input: &[Value],
    ) -> Result<LiveAnswer, LiveOfferError> {
        if sdp.trim().is_empty() || sdp.len() > MAX_SDP_BYTES {
            return Err(failure(400, "实时通话连接提议无效"));
        }
        let mut session = json!({
            "model": self.model,
            "instructions": instructions,
            "delegation": {"type": "client"},
            "audio": {"output": {"voice": self.voice}},
        });
        if !input.is_empty() {
            session["input"] = json!(input);
        }
        if !self.azure {
            session["client"] = json!({"data_channel": {
                "allowed_client_events": ["session.close"],
                "allowed_server_events": [
                    {"type": "session.started"},
                    {"type": "session.input_transcript.delta"},
                    {"type": "session.output_transcript.delta"},
                    {"type": "session.closed"},
                    {"type": "error"},
                    {"type": "info"}
                ]
            }});
        }
        let client = reqwest::Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|_| failure(502, "无法初始化实时通话连接"))?;
        let request = client.post(self.session_url.clone()).json(&json!({
            "session": session,
            "transport": {"type": "webrtc", "sdp": sdp}
        }));
        let request = if self.azure {
            request.header("api-key", &self.key)
        } else {
            request.bearer_auth(&self.key)
        };
        let mut response = request.send().await.map_err(|error| {
            if error.is_timeout() {
                failure(502, "实时通话端点响应超时")
            } else {
                failure(502, "无法连接实时通话端点")
            }
        })?;
        match response.status() {
            StatusCode::TOO_MANY_REQUESTS => {
                return Err(failure(429, "实时通话提供商限流或配额不足"));
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(failure(502, "实时通话提供商拒绝了凭据或访问权限"));
            }
            status if !status.is_success() => {
                return Err(failure(502, "实时通话提供商拒绝建立会话"));
            }
            _ => {}
        }
        let invalid = || failure(502, "实时通话端点返回了无效的连接应答");
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| invalid())? {
            if chunk.len() > MAX_RESPONSE_BYTES - body.len() {
                return Err(invalid());
            }
            body.extend_from_slice(&chunk);
        }
        let payload: Value = serde_json::from_slice(&body).map_err(|_| invalid())?;
        let session_id = payload["session"]["id"]
            .as_str()
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(invalid)?;
        let answer = payload["transport"]["sdp"]
            .as_str()
            .filter(|answer| !answer.trim().is_empty() && answer.len() <= MAX_SDP_BYTES)
            .ok_or_else(invalid)?;
        Ok(LiveAnswer {
            session_id: session_id.to_owned(),
            sdp: answer.to_owned(),
        })
    }

    pub async fn attach(&self, session_id: &str) -> Result<SidebandSocket, LiveOfferError> {
        let invalid = || failure(502, "实时通话侧带连接无效");
        if session_id.is_empty() || session_id.len() > 200 || matches!(session_id, "." | "..") {
            return Err(invalid());
        }
        let mut url = self.session_url.clone();
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        url.set_scheme(scheme).map_err(|_| invalid())?;
        url.path_segments_mut()
            .map_err(|_| invalid())?
            .push(session_id)
            .push("attach");
        let mut request = url.as_str().into_client_request().map_err(|_| invalid())?;
        let (header, value) = if self.azure {
            ("api-key", self.key.clone())
        } else {
            ("authorization", format!("Bearer {}", self.key))
        };
        let value = value.parse().map_err(|_| invalid())?;
        request.headers_mut().insert(header, value);
        let config = WebSocketConfig::default()
            .read_buffer_size(16 * 1024)
            .write_buffer_size(16 * 1024)
            .max_frame_size(Some(128 * 1024))
            .max_message_size(Some(128 * 1024));
        let (socket, _) = tokio::time::timeout(
            Duration::from_secs(8),
            connect_async_with_config(request, Some(config), false),
        )
        .await
        .map_err(|_| failure(502, "实时通话侧带连接超时"))?
        .map_err(|_| failure(502, "无法连接实时通话侧带"))?;
        Ok(socket)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, http::HeaderMap, response::Redirect, routing::post};

    #[tokio::test]
    async fn exchanges_a_bound_custom_offer_and_refuses_redirects() {
        let app = Router::new()
            .route("/gateway/v1/live/sessions", post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(headers["authorization"], "Bearer isolated-test-key");
                assert_eq!(body["session"]["model"], "speech/model:1");
                assert_eq!(body["session"]["audio"]["output"]["voice"], "cedar");
                assert_eq!(body["session"]["client"]["data_channel"]["allowed_client_events"], json!(["session.close"]));
                assert_eq!(body["transport"], json!({"type": "webrtc", "sdp": "sample offer"}));
                Json(json!({"session": {"id": "live-test"}, "transport": {"sdp": "sample answer"}}))
            }))
            .route("/redirect/v1/live/sessions", post(|| async { Redirect::temporary("/unexpected") }))
            .route("/unexpected", post(|| async {
                Json(json!({"session": {"id": "redirected"}, "transport": {"sdp": "unexpected answer"}}))
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = tempfile::tempdir().unwrap();
        let mut db = Workspace::open(&dir.path().join("test.sqlite")).unwrap();
        db.save_live_preferences(
            &json!({
                "provider": "custom",
                "customEndpoint": format!("http://{addr}/gateway/v1/live/sessions/"),
                "customModel": "speech/model:1",
                "voice": "cedar",
            }),
            Some("isolated-test-key"),
        )
        .unwrap();
        let answer = db
            .live_webrtc()
            .unwrap()
            .exchange_offer("sample offer", "Instructions", &[])
            .await
            .unwrap();
        assert_eq!(answer.session_id, "live-test");
        assert_eq!(answer.sdp, "sample answer");
        db.save_live_preferences(
            &json!({"customEndpoint": format!("http://{addr}/redirect")}),
            None,
        )
        .unwrap();
        assert!(matches!(
            db.live_webrtc()
                .unwrap()
                .exchange_offer("sample offer", "", &[])
                .await,
            Err(LiveOfferError { status: 502, .. })
        ));
        db.save_live_preferences(
            &json!({"customEndpoint": "https://other.example.org"}),
            None,
        )
        .unwrap();
        assert!(matches!(
            db.live_webrtc(),
            Err(LiveOfferError { status: 409, .. })
        ));
        server.abort();
    }

    #[test]
    fn uses_the_azure_resource_root_even_for_a_full_endpoint() {
        let settings =
            json!({"azureEndpoint": "https://resource.openai.azure.com/prefix/OpenAI/v1/?old=1"});
        assert_eq!(
            session_url(&settings, true).unwrap().as_str(),
            "https://resource.openai.azure.com/prefix/openai/v1/live/sessions"
        );
    }
}
