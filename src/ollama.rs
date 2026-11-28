use crate::Workspace;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::{collections::HashSet, time::Duration};

#[path = "responses.rs"]
pub(crate) mod responses;
#[path = "model_routes.rs"]
mod routes;
use routes::Route;
const ORIGIN: &str = "http://127.0.0.1:11434";

use futures_util::{StreamExt, TryStreamExt};
use tokio::sync::mpsc;
use tokio_util::{
    codec::{FramedRead, LinesCodec},
    io::StreamReader,
};

#[derive(Clone)]
pub struct Provider {
    pub(crate) client: reqwest::Client,
    base: String,
    compatible: bool,
    openrouter: bool,
    free_tier: std::sync::Arc<tokio::sync::OnceCell<bool>>,
    quick_catalog:
        std::sync::Arc<std::sync::Mutex<Option<(std::time::Instant, std::sync::Arc<Vec<Value>>)>>>,
    routes: routes::Routes,
}

impl Provider {
    pub fn configured() -> Result<Self, Box<dyn std::error::Error>> {
        let configured = std::env::var("NEXMIND_MODEL_BASE_URL").ok();
        Self::connect(
            configured.as_deref(),
            std::env::var("NEXMIND_MODEL_API_KEY").ok().as_deref(),
        )
    }
    pub fn canonical_base(origin: &str) -> Result<String, Box<dyn std::error::Error>> {
        let mut parsed = reqwest::Url::parse(origin.trim())?;
        let local = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        if !(parsed.scheme() == "https" || (local && parsed.scheme() == "http"))
            || !parsed.has_host()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return Err("请输入 HTTPS 服务地址或本机 HTTP 地址，密钥请填写在单独的输入框".into());
        }
        let path = parsed.path().trim_end_matches('/');
        if let Some(version) = path
            .strip_suffix("/chat/completions")
            .filter(|v| v.ends_with("/v1"))
        {
            parsed.set_path(&version.to_owned());
        } else if !path.ends_with("/v1") && !path.ends_with("/v1/responses") {
            parsed.set_path(&format!("{path}/v1"));
        }
        Ok(parsed.as_str().trim_end_matches('/').to_owned())
    }
    pub fn connect(
        endpoint: Option<&str>,
        key: Option<&str>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let base = Self::canonical_base(endpoint.unwrap_or(ORIGIN))?;
        let mut headers = reqwest::header::HeaderMap::new();
        if endpoint.is_some()
            && let Some(key) = key.filter(|k| !k.is_empty())
        {
            let mut value = reqwest::header::HeaderValue::from_str(&format!("Bearer {key}"))
                .map_err(|_| "模型密钥格式无效")?;
            value.set_sensitive(true);
            headers.insert(reqwest::header::AUTHORIZATION, value);
        }
        let openrouter = headers.contains_key(reqwest::header::AUTHORIZATION)
            && crate::connections::is_openrouter_endpoint(&base);
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .default_headers(headers)
            .connect_timeout(Duration::from_secs(5))
            .build()?;
        Ok(Self {
            client,
            base,
            compatible: endpoint.is_some(),
            openrouter,
            free_tier: Default::default(),
            quick_catalog: Default::default(),
            routes: Default::default(),
        })
    }

    pub fn supports_memory_model(&self) -> bool {
        self.openrouter
    }
    pub fn scope(&self) -> &str {
        &self.base
    }
    pub(crate) fn uses_responses(&self) -> bool {
        self.base.ends_with("/v1/responses")
    }
    pub(crate) fn completion_url(&self) -> String {
        if self.uses_responses() {
            self.base.clone()
        } else {
            format!("{}/chat/completions", self.base)
        }
    }
    pub fn label(&self) -> &'static str {
        if self.uses_responses() {
            "Responses API"
        } else if self.compatible {
            "Chat Completions"
        } else {
            "Ollama"
        }
    }
}

pub async fn discover(provider: Provider) -> Result<Vec<String>, String> {
    Ok(discover_catalog(provider).await?.0)
}

pub async fn discover_catalog(provider: Provider) -> Result<(Vec<String>, Option<String>), String> {
    let url = if provider.compatible {
        format!(
            "{}/models",
            provider
                .base
                .strip_suffix("/responses")
                .unwrap_or(&provider.base)
        )
    } else {
        format!("{ORIGIN}/api/tags")
    };
    let tier = async {
        if !provider.supports_memory_model()
            || provider.base.trim_end_matches("/responses") != "https://openrouter.ai/api/v1"
        {
            return false;
        }
        provider
            .free_tier
            .get_or_try_init(|| async {
                let data =
                    fetch_json(&provider, "https://openrouter.ai/api/v1/key", 64 * 1024).await?;
                data["data"]["is_free_tier"]
                    .as_bool()
                    .ok_or_else(|| "无法识别 OpenRouter 账户类型".to_owned())
            })
            .await
            .copied()
            .unwrap_or(false)
    };
    let (catalog, free) = tokio::join!(fetch_json(&provider, &url, 4 * 1024 * 1024), tier);
    let payload = catalog?;
    let (ids, default) = if provider.compatible {
        compatible_catalog(
            payload["data"]
                .as_array()
                .ok_or("模型服务返回了无效的模型列表")?,
            free,
        )
    } else {
        let ids = chat_models(&payload)?;
        let default = ids.first().cloned();
        (ids, default)
    };
    let metadata: std::collections::HashMap<_, _> = payload["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row["id"].as_str()?, row)))
        .collect();
    let options=ids.iter().map(|id| {
        let row=metadata.get(id.as_str()).copied().unwrap_or(&Value::Null);
        json!({"id":id,"provider":row["provider"].as_str().or_else(||id.split_once('/').map(|(vendor,_)|vendor)),
               "contextWindow": row["context_length"].as_u64().or(row["contextWindow"].as_u64()), "custom":row["custom"]==true})
    }).collect();
    if let Ok(mut cache) = provider.quick_catalog.lock() {
        *cache = Some((std::time::Instant::now(), std::sync::Arc::new(options)));
    }
    Ok((ids, default))
}
impl Provider {
    async fn quick_options(&self) -> Option<std::sync::Arc<Vec<Value>>> {
        if let Some(options) = self
            .quick_catalog
            .lock()
            .ok()?
            .as_ref()
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(30))
            .map(|(_, options)| options.clone())
        {
            return Some(options);
        }
        discover_catalog(self.clone()).await.ok()?;
        self.quick_catalog
            .lock()
            .ok()?
            .as_ref()
            .map(|(_, options)| options.clone())
    }
}

fn compatible_catalog(rows: &[Value], free_tier: bool) -> (Vec<String>, Option<String>) {
    let mut free = Vec::new();
    let mut other = Vec::new();
    for row in rows {
        let Some(id) = row["id"].as_str().filter(|id| !id.is_empty()) else {
            continue;
        };
        if free_tier
            && id.ends_with(":free")
            && row["supported_parameters"]
                .as_array()
                .is_some_and(|args| args.iter().any(|arg| arg == "tools"))
        {
            free.push(id.to_owned());
        } else {
            other.push(id.to_owned());
        }
    }
    let preferred = [
        "nvidia/nemotron-3-super-120b-a12b:free",
        "google/gemma-4-31b-it:free",
        "poolside/laguna-s-2.1:free",
        "nvidia/nemotron-3.5-lightning:free",
    ]
    .into_iter()
    .find(|id| free.iter().any(|name| name == id))
    .map(str::to_owned);
    free.extend(other);
    let default = preferred.or_else(|| free.first().cloned());
    (free, default)
}

async fn fetch_json(provider: &Provider, url: &str, limit: usize) -> Result<Value, String> {
    let response = provider
        .client
        .get(url)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?;
    bounded_json(response, limit).await
}

async fn bounded_json(mut response: reqwest::Response, limit: usize) -> Result<Value, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len() + chunk.len() > limit {
            return Err("模型服务响应过大".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}
pub(crate) async fn fallback_memory_text(
    provider: &Provider,
    model: &str,
    prompt: &str,
) -> Result<(String, String), &'static str> {
    let responses = provider.uses_responses();
    let body = if responses {
        json!({"model":model, "input":prompt, "stream":false})
    } else {
        json!({"model":model,"messages":[{"role":"user","content":prompt}],"stream":false})
    };
    let response = provider
        .client
        .post(provider.completion_url())
        .json(&body)
        .send()
        .await
        .map_err(|_| "request")?;
    let response = ReplyError::check_status(response, model)
        .await
        .map_err(|e| e.memory_failure())?;
    let result = bounded_json(response, 512 * 1024)
        .await
        .map_err(|_| "request")?;
    if let Some(error) = ReplyError::completion_error(&result) {
        return Err(error.memory_failure());
    }
    let text = if responses {
        if result["status"] != "completed" {
            return Err("request");
        }
        result["output"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| item["type"] == "message")
            .filter_map(|item| item["content"].as_array())
            .flatten()
            .filter(|part| part["type"] == "output_text")
            .filter_map(|part| part["text"].as_str())
            .collect::<String>()
    } else {
        result
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    if text.is_empty() || text.len() > 256 * 1024 {
        return Err("request");
    }
    Ok((
        text,
        result["model"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(model)
            .to_owned(),
    ))
}
fn chat_models(payload: &Value) -> Result<Vec<String>, String> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for entry in payload["models"]
        .as_array()
        .ok_or("Ollama 返回了无效的模型列表")?
    {
        let Some(name) = ["name", "model"]
            .iter()
            .find_map(|key| entry[key].as_str().map(str::trim).filter(|s| !s.is_empty()))
        else {
            continue;
        };
        let generated = name
            .rsplit_once("-omb-")
            .and_then(|(_, s)| s.strip_suffix('k'))
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()));
        let details = &entry["details"];
        let families: Vec<_> = details["family"]
            .as_str()
            .into_iter()
            .chain(
                details["families"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str),
            )
            .collect();
        let lower = name.to_ascii_lowercase();
        let embedding = if families.is_empty() {
            lower.contains("embed")
                || lower.contains("minilm")
                || lower.split(['/', ':', '-']).any(|s| s == "bge")
        } else {
            families
                .iter()
                .any(|s| s.to_ascii_lowercase().ends_with("bert"))
        };
        if !generated && !embedding && seen.insert(name) {
            result.push(name.to_owned());
        }
    }
    Ok(result)
}

#[derive(Debug)]
pub enum ReplyError {
    Http {
        status: u16,
        model_unavailable: bool,
        named_refusal: bool,
    },
    Completion {
        status: u16,
        message: String,
    },
    Provider(String),
    Idle(u16),
}
impl From<String> for ReplyError {
    fn from(s: String) -> Self {
        Self::Provider(s)
    }
}
impl From<&str> for ReplyError {
    fn from(s: &str) -> Self {
        Self::Provider(s.into())
    }
}
impl std::fmt::Display for ReplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http { status, .. } => write!(f, "模型服务返回 HTTP {status}"),
            Self::Completion { message: s, .. } | Self::Provider(s) => f.write_str(s),
            Self::Idle(n) => write!(f, "回复已停止，连续 {n} 分钟没有新进展"),
        }
    }
}
impl ReplyError {
    async fn check_status(
        response: reqwest::Response,
        model: &str,
    ) -> Result<reqwest::Response, Self> {
        if response.error_for_status_ref().is_ok() {
            return Ok(response);
        }
        let status = response.status().as_u16();
        let body = if matches!(status, 400 | 404) {
            routes::refusal(response).await?
        } else {
            String::new()
        };
        Err(Self::http(status, &body, model))
    }
    fn http(status: u16, body: &str, model: &str) -> Self {
        let parsed = serde_json::from_str::<Value>(body).unwrap_or(Value::Null);
        let error = &parsed["error"];
        let message = error["message"]
            .as_str()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_ascii_lowercase();
        let model_unavailable = matches!(status, 400 | 404)
            && (matches!(
                error["code"].as_str(),
                Some("model_not_found" | "model_unavailable")
            ) || (status == 404
                && (message == "no endpoints for this model found"
                    || message
                        == format!("no endpoints found for {}", model.to_ascii_lowercase()))));
        Self::Http {
            status,
            model_unavailable,
            named_refusal: crate::turn_route::refusal_names_model(
                &format!("{status} {body}"),
                &model.to_ascii_lowercase(),
            ),
        }
    }
    fn completion_error(event: &Value) -> Option<Self> {
        let error = event.get("error").filter(|e| !e.is_null())?;
        let message = error
            .as_str()
            .or_else(|| error["message"].as_str())
            .unwrap_or("模型服务返回错误")
            .to_owned();
        let code = &error["code"];
        let status = if code == "rate_limit_exceeded" {
            Some(429)
        } else {
            code.as_u64().and_then(|n| u16::try_from(n).ok())
        };
        Some(match status {
            Some(status) => Self::Completion { status, message },
            None => Self::Provider(message),
        })
    }
    pub(crate) fn memory_failure(&self) -> &'static str {
        match self {
            Self::Http {
                model_unavailable: true,
                ..
            } => "unavailable",
            Self::Http { status: 401, .. } | Self::Completion { status: 401, .. } => {
                "authentication"
            }
            Self::Http { status: 402, .. } | Self::Completion { status: 402, .. } => "credits",
            Self::Http { status: 403, .. } | Self::Completion { status: 403, .. } => "forbidden",
            Self::Http { status: 429, .. } | Self::Completion { status: 429, .. } => "rateLimit",
            Self::Http { status: 408, .. }
            | Self::Completion { status: 408, .. }
            | Self::Idle(_) => "timeout",
            _ => "request",
        }
    }
}
pub enum ReplyEvent {
    ReplaceText(String),
    Text(String),
    End(Result<(), ReplyError>),
}

async fn stream(
    provider: Provider,
    model: String,
    mut messages: Vec<Value>,
    sender: &mpsc::Sender<ReplyEvent>,
    clock: Option<&crate::idle_clock::IdleClock>,
    run: Option<crate::person_messages::ToolRun>,
) -> Result<(), ReplyError> {
    if let (Some(run), Some(message)) = (&run, messages.last_mut()) {
        let images = run.read_turn_images(Some(message), true).await?;
        if !images.is_empty() {
            let mut parts = vec![json!({"type":"text","text":message["content"].take()})];
            parts.extend(images.into_iter().map(|(mime, data)| {
                json!({"type":"image_url","image_url":{"url":format!("data:{mime};base64,{data}")}})
            }));
            message["content"] = Value::Array(parts);
        }
    }
    if provider.uses_responses() {
        return responses::stream(&provider, &model, &messages, sender, clock, run.as_ref())
            .await
            .map(|_| ());
    }
    let mut tools_enabled = run.is_some();
    let mut route = if tools_enabled {
        provider.routes.get(&model)
    } else {
        Route::Chat
    };
    let mut total = 0;
    let mut rounds = 0;
    loop {
        if route == Route::Responses {
            match responses::stream(&provider, &model, &messages, sender, clock, run.as_ref())
                .await?
            {
                responses::Outcome::Complete => return Ok(()),
                responses::Outcome::Unavailable => {
                    route = provider.routes.advance(&model, Route::ReasoningOff)
                }
            }
        }
        let mut payload = json!({"model":model,"messages":messages,"stream":true,"stream_options":{"include_usage":true}});
        if route == Route::ReasoningOff {
            payload["reasoning_effort"] = json!("none");
        }
        if tools_enabled {
            payload["tools"] = crate::tool_calls::schema();
        }
        let mut request = provider
            .client
            .post(format!("{}/chat/completions", provider.base));
        if clock.is_none() {
            request = request.timeout(Duration::from_secs(180));
        }
        let response = request
            .json(&payload)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if rounds == 0 && tools_enabled && matches!(response.status().as_u16(), 400 | 422) {
            let status = response.status();
            let description = routes::refusal(response).await?;
            let needs_change =
                description.contains("v1/responses") && description.contains("reasoning_effort");
            if route == Route::Chat && needs_change {
                route = provider
                    .routes
                    .advance(&model, routes::tool_route(&provider.base));
                continue;
            }
            if route == Route::ReasoningOff
                && (needs_change
                    || description.contains("reasoning_effort")
                    || description.contains("reasoning.effort")
                    || description.contains("'none'"))
            {
                return Err("此端点拒绝了带工具的模型请求，请更换模型或端点".into());
            }
            if description.contains("tool")
                && [
                    "not support",
                    "unsupported",
                    "not allowed",
                    "unknown",
                    "unrecognized",
                    "not available",
                ]
                .iter()
                .any(|s| description.contains(s))
            {
                tools_enabled = false;
                continue;
            }
            return Err(format!("模型服务返回 {status}").into());
        }
        let response = ReplyError::check_status(response, &model).await?;
        let reader = StreamReader::new(response.bytes_stream().map_err(std::io::Error::other));
        let (calls, prefix, usage) = read_events(
            reader,
            sender,
            clock,
            model.starts_with("workbuddy/"),
            &mut total,
        )
        .await?;
        if let (Some(run), Some(tokens)) = (&run, usage) {
            run.save_context_usage(tokens).await?;
        }
        if calls.empty() {
            return Ok(());
        }
        let run = run
            .as_ref()
            .filter(|_| tools_enabled)
            .ok_or("当前对话没有启用模型工具")?;
        rounds += 1;
        if rounds > 12 {
            return Err("连续工具调用超过上限".into());
        }
        calls.respond(run, &mut messages, prefix).await?;
        if let Some(clock) = clock
            && !clock.progressed()
        {
            return Err(ReplyError::Idle(clock.minutes()));
        }
    }
}

fn context_tokens(usage: &Value, input: &str, output: &str) -> Option<u64> {
    usage[input]
        .as_u64()
        .and_then(|n| n.checked_add(usage[output].as_u64()?))
        .or_else(|| usage["total_tokens"].as_u64())
        .filter(|n| *n <= i64::MAX as u64)
}

async fn read_events(
    reader: impl tokio::io::AsyncRead + Unpin,
    sender: &mpsc::Sender<ReplyEvent>,
    clock: Option<&crate::idle_clock::IdleClock>,
    workbuddy: bool,
    total: &mut usize,
) -> Result<(crate::tool_calls::Calls, String, Option<u64>), ReplyError> {
    let mut lines = FramedRead::new(reader, LinesCodec::new_with_max_length(1024 * 1024));
    let mut calls = crate::tool_calls::Calls::default();
    let mut usage = None;
    let mut tools_finished = false;
    let mut prefix = String::new();
    let mut filter = crate::model_text::ModelText::new(workbuddy);
    let mut finished = false;
    let mut usage_deadline = None;
    loop {
        let line = match usage_deadline {
            Some(deadline) => tokio::time::timeout_at(deadline, lines.next())
                .await
                .ok()
                .flatten(),
            None => lines.next().await,
        };
        let Some(line) = line else { break };
        if finished {
            // A terminal choice has settled. Only collect usage from trailing metadata.
            let Ok(line) = line else { break };
            if let Some(data) = line.strip_prefix("data:").map(str::trim) {
                if data == "[DONE]" {
                    break;
                }
                if let Ok(event) = serde_json::from_str::<Value>(data)
                    && let Some(tokens) =
                        context_tokens(&event["usage"], "prompt_tokens", "completion_tokens")
                {
                    usage = Some(tokens);
                    break;
                }
            }
            continue;
        }
        let line = line.map_err(|e| e.to_string())?;
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data == "[DONE]" {
            finished = true;
            break;
        }
        let event: Value = serde_json::from_str(data).map_err(|e| e.to_string())?;
        if let Some(error) = ReplyError::completion_error(&event) {
            return Err(error);
        }
        usage = context_tokens(&event["usage"], "prompt_tokens", "completion_tokens").or(usage);
        if let Some(delta) = event.pointer("/choices/0/delta/tool_calls") {
            calls.collect(delta)?;
        }
        if let Some(text) = event
            .pointer("/choices/0/delta/content")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            *total += text.len();
            if *total > 4 * 1024 * 1024 {
                return Err("回复超过大小限制".into());
            }
            if let Some(text) = filter.push(text).filter(|s| !s.is_empty()) {
                if let Some(c) = clock
                    && !c.progressed()
                {
                    return Err(ReplyError::Idle(c.minutes()));
                }
                prefix.push_str(&text);
                sender
                    .send(ReplyEvent::Text(text))
                    .await
                    .map_err(|_| "回复已停止")?;
            }
        }
        if event
            .pointer("/choices/0/finish_reason")
            .is_some_and(Value::is_string)
        {
            tools_finished = event["choices"][0]["finish_reason"] == "tool_calls";
            finished = true;
            if usage.is_some() {
                break;
            }
            // Some compatible servers finish the text before their final usage-only frame.
            usage_deadline
                .get_or_insert_with(|| tokio::time::Instant::now() + Duration::from_secs(1));
        }
    }
    if !finished {
        return Err("回复连接提前关闭".into());
    }
    if let Some(rest) = filter.finish() {
        prefix.push_str(&rest);
        sender
            .send(ReplyEvent::Text(rest))
            .await
            .map_err(|_| "回复已停止")?;
    }
    if tools_finished == calls.empty() {
        return Err("模型工具调用未完整结束".into());
    }
    if prefix.is_empty() && calls.empty() {
        return Err("模型未返回文本".into());
    }
    Ok((calls, prefix, usage))
}

pub fn start_reply(
    runtime: &tokio::runtime::Handle,
    provider: Provider,
    model: String,
    messages: Vec<Value>,
) -> mpsc::Receiver<ReplyEvent> {
    start_timed_reply(runtime, provider, model, messages, None)
}
pub fn start_timed_reply(
    runtime: &tokio::runtime::Handle,
    provider: Provider,
    model: String,
    messages: Vec<Value>,
    minutes: Option<u16>,
) -> mpsc::Receiver<ReplyEvent> {
    start_conversation_reply(runtime, provider, model, messages, minutes, None)
}
async fn routed_stream(
    provider: Provider,
    model: String,
    messages: Vec<Value>,
    sender: &mpsc::Sender<ReplyEvent>,
    clock: Option<&crate::idle_clock::IdleClock>,
    run: Option<crate::person_messages::ToolRun>,
) -> Result<(), ReplyError> {
    if let Some(ticket) = run.as_ref()
        && let Some(text) = messages
            .last()
            .filter(|m| m["role"] == "user")
            .and_then(|m| m["content"].as_str())
    {
        let scope = provider.scope().to_owned();
        let worker = ticket.clone();
        let text = text.to_owned();
        let candidate = tokio::task::spawn_blocking(move || worker.quick_candidate(&scope, &text))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        if let Some((message, refused, context_tokens)) = candidate
            && let Some(options) = provider.quick_options().await
        {
            if let Some(fast) =
                crate::turn_route::alternate_model(&model, &options, &refused, context_tokens)
                    .and_then(|o| o["id"].as_str())
            {
                let worker = ticket.clone();
                let scope = provider.scope().to_owned();
                let selected = fast.to_owned();
                let armed = tokio::task::spawn_blocking(move || {
                    worker.arm_quick(message, &scope, &selected, &selected)
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
                if armed {
                    let result = stream(
                        provider.clone(),
                        fast.to_owned(),
                        messages.clone(),
                        sender,
                        clock,
                        run.clone(),
                    )
                    .await;
                    let reason = match &result {
                        Err(ReplyError::Http {
                            named_refusal: true,
                            status,
                            ..
                        }) => format!("{status} {fast}"),
                        Err(
                            ReplyError::Completion { message, .. } | ReplyError::Provider(message),
                        ) => message.clone(),
                        _ => return result,
                    };
                    let worker = ticket.clone();
                    if !tokio::task::spawn_blocking(move || worker.fallback_quick(&reason))
                        .await
                        .map_err(|e| e.to_string())?
                        .map_err(|e| e.to_string())?
                    {
                        return result;
                    }
                }
            }
        }
    }
    stream(provider, model, messages, sender, clock, run).await
}
pub fn start_conversation_reply(
    runtime: &tokio::runtime::Handle,
    provider: Provider,
    model: String,
    messages: Vec<Value>,
    minutes: Option<u16>,
    run: Option<crate::person_messages::ToolRun>,
) -> mpsc::Receiver<ReplyEvent> {
    let (sender, receiver) = mpsc::channel(16);
    runtime.spawn(async move {
        let clock=minutes.map(crate::idle_clock::IdleClock::new);
        let result=tokio::select! {
            biased;
            _=sender.closed()=>return,
            minutes=async {
                match &clock { Some(c)=>{c.expired().await;c.minutes()},None=>std::future::pending().await }
            }=>Err(ReplyError::Idle(minutes)),
            result=routed_stream(provider,model,messages,&sender,clock.as_ref(),run)=>result,
        };
        let _=sender.send(ReplyEvent::End(result)).await;
    });
    receiver
}
impl Workspace {
    pub fn bot_model(&self, id: i64) -> rusqlite::Result<Option<String>> {
        self.0
            .query_row("SELECT model FROM bot_models WHERE bot=?", [id], |r| {
                r.get(0)
            })
            .optional()
    }
    pub fn set_bot_model(&self, id: i64, model: &str) -> rusqlite::Result<()> {
        self.0.execute("INSERT INTO bot_models(bot,model) VALUES(?,?) ON CONFLICT(bot) DO UPDATE SET model=excluded.model",params![id,model])?;
        Ok(())
    }
    pub fn scoped_model(&self, id: i64, scope: &str) -> rusqlite::Result<Option<String>> {
        if id < 0 {
            if let Some(model) = self
                .0
                .query_row(
                    "SELECT model FROM task_models WHERE thread=? AND endpoint=?",
                    params![id, scope],
                    |r| r.get(0),
                )
                .optional()?
            {
                return Ok(Some(model));
            }
            return self.scoped_model(self.direct_owner(id)?, scope);
        }
        if scope == "http://127.0.0.1:11434/v1" {
            return self.bot_model(id);
        }
        self.0
            .query_row(
                "SELECT model FROM provider_models WHERE bot=? AND endpoint=?",
                params![id, scope],
                |r| r.get(0),
            )
            .optional()
    }
    pub fn set_scoped_model(&self, id: i64, scope: &str, model: &str) -> rusqlite::Result<()> {
        if id < 0 {
            self.0.execute("INSERT INTO task_models(thread,endpoint,model) VALUES(?,?,?) ON CONFLICT(thread,endpoint) DO UPDATE SET model=excluded.model",params![id,scope,model])?;
            return Ok(());
        }
        if scope == "http://127.0.0.1:11434/v1" {
            return self.set_bot_model(id, model);
        }
        self.0.execute("INSERT INTO provider_models(bot,endpoint,model) VALUES(?,?,?) ON CONFLICT(bot,endpoint) DO UPDATE SET model=excluded.model",params![id,scope,model])?;
        Ok(())
    }
    pub fn prompt(&self, id: i64) -> rusqlite::Result<Vec<Value>> {
        let batch: usize = self.0.query_row("SELECT coalesce((SELECT size FROM bot_batch_sizes WHERE last_message=(SELECT max(id) FROM dm_active WHERE bot=?)),1)", [id], |r| r.get(0))?;
        let mut page = self.history_sized(
            crate::history::Thread::Bot(id),
            None,
            crate::history::PAGE_SIZE.max(batch),
        )?;
        if let Some(last) = page.messages.iter().rposition(|m| m.is_fresh_start()) {
            page.messages.drain(..=last);
        }
        let mut messages = Vec::new();
        let owner = self.direct_owner(id)?;
        let profile = self.bot_profile(owner)?;
        if !profile.soul.trim().is_empty() {
            messages.push(json!({"role":"system","content":profile.soul}));
        }
        self.append_reply_style(owner, &mut messages)?;
        if self.0.query_row("SELECT EXISTS(SELECT 1 FROM routine_runs r JOIN routine_solo_goal_runs g ON g.run=r.id WHERE r.thread=? AND r.status='running')",
            [id], |row| row.get::<_,bool>(0))? {
            messages.push(json!({"role":"system","content":format!("Your coordinator ID is {owner}.")}));
            messages.push(json!({"role":"system","content":r#"You coordinate this one-on-one goal. Work on the user's goal and write your reply for the user. Then append your decision on its own line as <openmaus-goal>{"status":"completed","detail":"result"}</openmaus-goal>. Put the actual result in detail. If human input is necessary use status "needs-input" and put the question in detail. If the goal cannot proceed use "blocked" and explain why in detail. If you need another work step, use status "continue", next set to your coordinator ID, and instruction containing the specific next step. The control envelope is separate from the user-visible answer."#}));
        }
        if let Some(brief) = self.section_context_prompt(owner)? {
            messages.push(brief);
        }
        let about = self.about_me()?;
        if !about.trim().is_empty() {
            messages.push(json!({"role":"system","content":format!("About the workspace owner, in their profile:\n{about}")}));
        }
        if self.memory_enabled(owner)? {
            if let Some(notes) = self.shared_notes_prompt(owner)? {
                messages.push(json!({"role":"system","content":notes}));
            }
            if self.thread_notes(owner, id)?.scoped {
                messages.push(json!({"role":"system","content":r#"This conversation's notes are private to this conversation. Use memory_update for a requested fact. Use scope "everywhere" for facts the person wants available across conversations."#}));
            }
            if let Some(notes) = self.notes_prompt(id)? {
                messages.push(json!({"role":"system","content":notes}));
            }
        }
        let split = if batch > 1 {
            page.messages.len().saturating_sub(batch)
        } else {
            page.messages.len()
        };
        let (earlier, latest_batch) = page.messages.split_at(split);
        if page.messages.last().is_some_and(|m| !m.assistant) {
            let start = page.messages.len().saturating_sub(batch.max(1));
            let job = page.messages[start..]
                .iter()
                .map(|m| m.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if let Some(skill) = self.skill_prompt(owner, &job)? {
                messages.push(skill);
            }
            if let Some(book) = self.playbook_prompt(owner, &job)? {
                messages.push(book);
            }
        }
        for (i, message) in earlier.iter().enumerate() {
            messages.push(json!({
                "role": if message.assistant && !message.server_card { "assistant" } else { "user" },
                "content": message.model_text(i + 1 == page.messages.len())
            }));
        }
        if !latest_batch.is_empty() {
            let content = latest_batch
                .iter()
                .map(|m| m.model_text(true))
                .collect::<Vec<_>>()
                .join("\n\n");
            messages.push(json!({"role":"user","content":content}));
        }
        if let Some(last) = messages.last_mut().filter(|m| m["role"] == "user") {
            let start = page.messages.len().saturating_sub(batch.max(1));
            let notes = crate::reactions::direct_notes(&page.messages, start);
            if !notes.is_empty() {
                last["content"] = json!(format!(
                    "{notes}\n\n{}",
                    last["content"].as_str().unwrap_or_default()
                ));
            }
        }
        Ok(messages)
    }
    pub fn save_reply(&mut self, id: i64, body: &str) -> rusqlite::Result<()> {
        let tx = self.0.transaction()?;
        crate::replies::insert_text(&tx, crate::history::Thread::Bot(id), body, None)?;
        tx.execute(
            "INSERT INTO assistant_messages(message) VALUES(?)",
            [tx.last_insert_rowid()],
        )?;
        crate::direct_reads::incoming(&tx, id, tx.last_insert_rowid())?;
        tx.commit()
    }
}
#[cfg(test)]
mod tool_stream_tests {
    use super::*;
    #[tokio::test]
    async fn only_complete_tool_calls_are_dispatched() {
        let frames=[
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","function":{"name":"message_","arguments":"{"}}]}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"person","arguments":"}"}}]}}]})
        ].map(|v|format!("data: {v}\n")).join("");
        let (tx, _) = mpsc::channel(2);
        for (ending, valid) in [
            ("", false),
            ("data: [DONE]\n", false),
            (
                "data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\n",
                false,
            ),
            (
                "data: {\"choices\":[{\"finish_reason\":\"tool_calls\"}]}\n",
                true,
            ),
        ] {
            let data = format!("{frames}{ending}");
            let result = read_events(data.as_bytes(), &tx, None, true, &mut 0).await;
            assert_eq!(result.is_ok(), valid);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn streamed_refusal_reports_rate_limit_without_retrying_model() {
        let (tx, _) = mpsc::channel(1);
        for (code, expected) in [
            (json!("rate_limit_exceeded"), "rateLimit"),
            (json!(402), "credits"),
            (json!(404), "request"),
        ] {
            let event = format!(
                "data: {}\n\ndata: [DONE]\n",
                json!({"error":{"code":code,"message":"upstream refusal"}})
            );
            let Err(error) = read_events(event.as_bytes(), &tx, None, false, &mut 0).await else {
                panic!("unexpected success")
            };
            assert_eq!(error.memory_failure(), expected);
            assert_eq!(error.to_string(), "upstream refusal");
        }
    }
    #[test]
    fn free_tier_default_is_independent_of_catalog_order() {
        let rows = [
            json!({"id":"paid"}),
            json!({"id":"text-only:free"}),
            json!({"id":"other:free","supported_parameters":["tools"]}),
            json!({"id":"google/gemma-4-31b-it:free","supported_parameters":["tools"]}),
        ];
        let (ids, default) = compatible_catalog(&rows, true);
        assert_eq!(
            ids,
            [
                "other:free",
                "google/gemma-4-31b-it:free",
                "paid",
                "text-only:free"
            ]
        );
        assert_eq!(default.as_deref(), Some("google/gemma-4-31b-it:free"));
        assert_eq!(compatible_catalog(&rows, false).1.as_deref(), Some("paid"));
    }
    #[test]
    fn explicit_model_failures_preserve_provider_policy() {
        for (status, code, message, expected) in [
            (400, "model_not_found", "", "unavailable"),
            (404, "", "No endpoints found for vendor/M.", "unavailable"),
            (404, "", "No endpoints found for another/model", "request"),
            (
                404,
                "",
                "No endpoints match your privacy settings",
                "request",
            ),
            (401, "model_unavailable", "", "authentication"),
            (402, "", "", "credits"),
            (403, "", "", "forbidden"),
            (429, "", "", "rateLimit"),
            (408, "", "", "timeout"),
        ] {
            let body = json!({"error":{"code":code,"message":message}}).to_string();
            assert_eq!(
                ReplyError::http(status, &body, "vendor/m").memory_failure(),
                expected
            );
        }
    }
    #[tokio::test]
    async fn streaming_emits_ordered_text_and_requires_completion() {
        let partial = "data: {\"choices\":[{\"delta\":{\"content\":\"第一\"}}]}\r\n\r\n";
        let second = "data: {\"choices\":[{\"delta\":{\"content\":\"段\"}}]}\n\n";
        for terminal in [
            "data: [DONE]\n\n",
            "data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\n\n",
            "",
        ] {
            let full = format!(": keepalive\n\n{partial}{second}{terminal}");
            let (tx, mut rx) = mpsc::channel(4);
            let result = read_events(full.as_bytes(), &tx, None, false, &mut 0).await;
            assert_eq!(result.is_ok(), !terminal.is_empty());
            for expected in ["第一", "段"] {
                assert!(matches!(rx.recv().await,Some(ReplyEvent::Text(t)) if t==expected));
            }
        }
    }
    #[test]
    fn compatible_models_are_scoped_to_their_endpoint() -> rusqlite::Result<()> {
        let db = Workspace::open(std::path::Path::new(":memory:"))?;
        let bot = db.create_bot("A")?;
        let ollama = "http://127.0.0.1:11434/v1";
        let gateway = "http://127.0.0.1:3425/v1";
        db.set_scoped_model(bot, ollama, "llama")?;
        assert_eq!(db.scoped_model(bot, gateway)?, None);
        db.set_scoped_model(bot, gateway, "workbuddy/example")?;
        assert_eq!(db.scoped_model(bot, ollama)?.as_deref(), Some("llama"));
        assert_eq!(
            db.scoped_model(bot, gateway)?.as_deref(),
            Some("workbuddy/example")
        );
        Ok(())
    }
    #[tokio::test]
    async fn terminal_usage_cannot_append_another_choice() {
        let data = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"yes\"},\"finish_reason\":\"stop\"}]}\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"extra\"}}]}\n",
            "data: {\"usage\":{\"prompt_tokens\":40,\"completion_tokens\":2}}\n"
        );
        let (tx, _rx) = mpsc::channel(4);
        let (_, text, usage) = read_events(data.as_bytes(), &tx, None, false, &mut 0)
            .await
            .unwrap();
        assert_eq!(text, "yes");
        assert_eq!(usage, Some(42));
    }

    #[test]
    fn catalog_hides_embeddings_and_internal_aliases() {
        let payload = json!({"models":[{"model":"llama"},{"name":"llama"},{"name":"bge-large"},{"name":"special","details":{"families":["bert"]}},{"name":"llama:latest-omb-16k"}]});
        assert_eq!(chat_models(&payload).unwrap(), ["llama"]);
        assert!(chat_models(&json!({})).is_err());
    }
    #[test]
    fn conversation_restores_model_and_sender_roles() -> rusqlite::Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.db");
        let mut db = Workspace::open(&path)?;
        let id = db.create_bot("Helper")?;
        let other = db.create_bot("Second")?;
        db.set_bot_model(id, "first")?;
        db.send(id, "hi")?;
        db.save_reply(id, "hello")?;
        db.set_bot_model(id, "second")?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.bot_model(id)?.as_deref(), Some("second"));
        assert_eq!(db.bot_model(other)?, None);
        assert_eq!(
            db.prompt(id)?,
            [
                json!({"role":"user","content":"hi"}),
                json!({"role":"assistant","content":"hello"})
            ]
        );
        Ok(())
    }
}
