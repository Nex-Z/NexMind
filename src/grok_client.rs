use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::AsyncWriteExt,
    process::{Child, ChildStdin, ChildStdout},
};
use tokio_util::codec::{FramedRead, LinesCodec};

use crate::native_sessions::Engine;

pub struct Client {
    engine: Engine,
    child: Child,
    input: ChildStdin,
    output: FramedRead<ChildStdout, LinesCodec>,
    next_id: u64,
    context: Option<(i64, Option<i64>)>,
    pub initialization: Value,
}

impl Client {
    /// Opens the active branch, then binds the native session only after its
    /// prompt completes. An interrupted process leaves no resumable binding.
    pub async fn workspace_prompt<F: Future<Output = ()>>(
        &mut self,
        run: crate::person_messages::ToolRun,
        anchor: Option<i64>,
        model: &str,
        messages: &[Value],
        stop: impl std::future::Future<Output = ()>,
        text: impl FnMut(&str) -> F,
    ) -> Result<Value, String> {
        use crate::native_sessions::{save_session, take_session};
        let images = run.input_images(messages.last()).await?;
        if !images.is_empty() && !accepts_images(&self.initialization) {
            return Err("本机 Grok CLI 不支持图片输入，请升级 CLI 或移除图片后重试".into());
        }
        let engine = self.engine;
        let ticket = run.clone();
        let (folder, previous) =
            tokio::task::spawn_blocking(move || take_session(engine, &ticket, anchor))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
        let cwd = run
            .path
            .with_extension(match engine {
                Engine::Grok => "grok-work",
                Engine::Copilot => "copilot-work",
                Engine::Cursor => "cursor-work",
                Engine::OpenCode => "opencode-work",
                Engine::Claude => "claude-work",
            })
            .join(folder);
        tokio::fs::create_dir_all(&cwd)
            .await
            .map_err(|e| e.to_string())?;
        let (session, resumed) = match previous {
            Some(session) if self.load_session(&cwd, &session, model).await? => (session, true),
            _ => (self.open_session(&cwd, model).await?, false),
        };
        let mut content = prompt_content(messages, resumed, &self.initialization)?;
        content.extend(
            images
                .into_iter()
                .map(|(mime, data)| json!({"type":"image","mimeType":mime,"data":data})),
        );
        let content = Value::Array(content);
        let result = self.prompt(&session, content, stop, text).await?;
        if result["stopReason"] == "end_turn" {
            let context = self.context;
            tokio::task::spawn_blocking(move || save_session(engine, &run, &session, context))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
        } else if result["stopReason"] == "cancelled" {
            self.end_background_work(&session).await?;
        }
        Ok(result)
    }

    async fn end_background_work(&mut self, session: &str) -> Result<(), String> {
        let close = &self.initialization["agentCapabilities"]["sessionCapabilities"]["close"];
        if close.is_object() || close == true {
            for _ in 0..2 {
                let request = self.request("session/close", json!({"sessionId":session}));
                if matches!(
                    tokio::time::timeout(Duration::from_secs(10), request).await,
                    Ok(Ok(_))
                ) {
                    return Ok(());
                }
            }
        }
        if self.child.try_wait().map_err(|e| e.to_string())?.is_none() {
            self.child
                .kill()
                .await
                .map_err(|e| format!("无法结束 {} 后台工作：{e}", self.engine.name()))?;
        }
        Ok(())
    }

    pub async fn launch(path: &Path, cwd: &Path, model: &str) -> Result<Self, String> {
        let mut cmd = super::subscription_command(path);
        cmd.current_dir(cwd)
            .args(["--permission-mode", "default", "agent", "--no-leader"]);
        if !model.is_empty() {
            cmd.args(["-m", model]);
        }
        cmd.arg("stdio");
        let mut client = Self::initialize(cmd, Engine::Grok, "nexmind").await?;
        let methods = client.initialization["authMethods"].as_array();
        let method = ["cached_token", "grok.com"]
            .into_iter()
            .find(|id| methods.is_some_and(|rows| rows.iter().any(|row| row["id"] == *id)))
            .ok_or("Grok 未提供订阅登录方式，请先运行 grok login")?;
        client
            .setup_request("authenticate", json!({"methodId":method}))
            .await?;
        Ok(client)
    }

    pub async fn launch_copilot(path: &Path, cwd: &Path) -> Result<Self, String> {
        Self::copilot_client(path, cwd, "nexmind").await
    }

    pub(crate) async fn copilot_client(
        path: &Path,
        cwd: &Path,
        client_name: &str,
    ) -> Result<Self, String> {
        let mut cmd = tokio::process::Command::new(path);
        cmd.current_dir(cwd)
            .args(["--acp", "--stdio"])
            .env_remove("COPILOT_ALLOW_ALL")
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN");
        Self::initialize(cmd, Engine::Copilot, client_name).await
    }

    pub(crate) async fn launch_cursor(
        path: &Path,
        cwd: &Path,
        model: &str,
    ) -> Result<Self, String> {
        let mut cmd = tokio::process::Command::new(path);
        cmd.current_dir(cwd).arg("--approve-mcps");
        if !model.is_empty() {
            cmd.args(["--model", model]);
        }
        cmd.arg("acp");
        let mut client = Self::initialize(cmd, Engine::Cursor, "nexmind").await?;
        if !crate::cursor::has_credentials()
            && client.initialization["authMethods"]
                .as_array()
                .is_some_and(|m| m.iter().any(|v| v["id"] == "cursor_login"))
        {
            let _ = client
                .request("authenticate", json!({"methodId":"cursor_login"}))
                .await;
        }
        Ok(client)
    }

    pub(crate) async fn cursor_probe(path: &Path, cwd: &Path) -> Result<Self, String> {
        let mut cmd = tokio::process::Command::new(path);
        cmd.current_dir(cwd).arg("acp");
        Self::initialize(cmd, Engine::Cursor, "nexmind-model-discovery").await
    }

    pub async fn launch_opencode(path: &Path, cwd: &Path) -> Result<Self, String> {
        let mut cmd = tokio::process::Command::new(path);
        cmd.current_dir(cwd).arg("acp");
        Self::initialize(cmd, Engine::OpenCode, "nexmind").await
    }

    async fn initialize(
        mut cmd: tokio::process::Command,
        engine: Engine,
        client_name: &str,
    ) -> Result<Self, String> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env_remove("NEXMIND_MODEL_API_KEY")
            .env_remove("NEXMIND_MODEL_BASE_URL")
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("无法启动 {} CLI：{e}", engine.name()))?;
        let input = child.stdin.take().ok_or("ACP stdin 不可用")?;
        let output = FramedRead::new(
            child.stdout.take().ok_or("ACP stdout 不可用")?,
            LinesCodec::new_with_max_length(4 * 1024 * 1024),
        );
        let mut client = Self {
            engine,
            child,
            input,
            output,
            next_id: 1,
            context: None,
            initialization: Value::Null,
        };
        let mut capabilities =
            json!({"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false});
        if matches!(engine, Engine::Cursor) {
            capabilities["_meta"] = json!({"parameterizedModelPicker":true});
        }
        let init=client.request("initialize",json!({"protocolVersion":1,"_meta":{"clientType":"extension"},"clientInfo":{"name":client_name,"version":env!("CARGO_PKG_VERSION")},"clientCapabilities":capabilities})).await?;
        if init["protocolVersion"] != 1 {
            return Err("ACP 返回了不兼容的 ACP 协议版本".into());
        }
        client.initialization = init;
        Ok(client)
    }

    pub(crate) async fn disconnect(mut self) -> Result<(), String> {
        drop(self.input);
        match tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await {
            Ok(result) => result.map(|_| ()).map_err(|e| e.to_string()),
            Err(_) => self.child.kill().await.map_err(|e| e.to_string()),
        }
    }

    async fn write(&mut self, message: Value) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(&message).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        self.input
            .write_all(&bytes)
            .await
            .map_err(|e| format!("{} 写入失败：{e}", self.engine.name()))
    }

    async fn receive(&mut self) -> Result<Value, String> {
        match self.output.next().await {
            Some(Ok(line)) => serde_json::from_str(&line)
                .map_err(|e| format!("{} ACP 响应格式无效：{e}", self.engine.name())),
            Some(Err(e)) => Err(format!("{} ACP 读取失败：{e}", self.engine.name())),
            None => Err(format!(
                "{} CLI 已关闭输出（{}）",
                self.engine.name(),
                self.child
                    .try_wait()
                    .ok()
                    .flatten()
                    .map_or_else(|| "进程结束中".into(), |s| s.to_string())
            )),
        }
    }

    pub async fn open_session(&mut self, cwd: &Path, model: &str) -> Result<String, String> {
        let response = self
            .setup_request("session/new", json!({"cwd":cwd,"mcpServers":[]}))
            .await?;
        let session = response["sessionId"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("Grok 未返回会话编号")?;
        self.select_model(session, model, &response).await?;
        Ok(session.to_owned())
    }

    pub async fn load_session(
        &mut self,
        cwd: &Path,
        session: &str,
        model: &str,
    ) -> Result<bool, String> {
        let response = self
            .request_optional(
                "session/load",
                json!({"sessionId":session,"cwd":cwd,"mcpServers":[]}),
            )
            .await?;
        let Some(response) = response else {
            return Ok(false);
        };
        self.select_model(session, model, &response).await?;
        Ok(true)
    }

    async fn select_model(
        &mut self,
        session: &str,
        model: &str,
        response: &Value,
    ) -> Result<(), String> {
        if matches!(self.engine, Engine::Cursor) {
            return crate::cursor::configure_model(self, session, model, response).await;
        }
        if matches!(self.engine, Engine::Copilot) && model == "auto" {
            return Ok(());
        }
        if let Some(option) = response["configOptions"]
            .as_array()
            .and_then(|options| options.iter().find(|option| option["id"] == "model"))
        {
            if !model.is_empty() && option["currentValue"].as_str() != Some(model) {
                self.request(
                    "session/set_config_option",
                    json!({"sessionId":session,"configId":"model","value":model}),
                )
                .await?;
            }
            return Ok(());
        }
        if !model.is_empty() && response["models"]["currentModelId"].as_str() != Some(model) {
            self.request(
                "session/set_model",
                json!({"sessionId":session,"modelId":model}),
            )
            .await
            .map_err(|reason| {
                let available = response["models"]["availableModels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v["modelId"].as_str())
                    .collect::<Vec<_>>();
                if available.is_empty() {
                    format!("Grok 无法切换到模型 {model}：{reason}")
                } else {
                    format!(
                        "Grok 无法切换到模型 {model}：{reason}。会话提供的模型：{}",
                        available.join("、")
                    )
                }
            })?;
        }
        Ok(())
    }

    pub async fn prompt<F: Future<Output = ()>>(
        &mut self,
        session: &str,
        content: Value,
        stop: impl std::future::Future<Output = ()>,
        mut text: impl FnMut(&str) -> F,
    ) -> Result<Value, String> {
        use super::acp::{Event, Prompt};
        self.context = None;
        let id = self.next_id;
        self.next_id += 1;
        let name = format!("nexmind-prompt-{id}");
        let pending = Prompt {
            session,
            prompt: &name,
            request: id,
        };
        self.write(
            json!({"jsonrpc":"2.0","id":id,"method":"session/prompt","params":{
                "sessionId":session,"prompt":content,"_meta":{"promptId":name,"requestId":name}
            }}),
        )
        .await?;
        let mut cursor_error_chunk: Option<String> = None;
        let mut notice: Option<(tokio::time::Instant, Result<Value, String>)> = None;
        tokio::pin!(stop);
        let mut stopping = false;
        let mut stop_deadline = tokio::time::Instant::now();
        let result = loop {
            let receive = async {
                if let Some((deadline, _)) = &notice {
                    tokio::time::timeout_at(*deadline, self.receive())
                        .await
                        .ok()
                } else {
                    Some(self.receive().await)
                }
            };
            let msg = tokio::select! {
                _ = &mut stop, if !stopping => {
                    stopping = true;
                    stop_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                    let mut params = json!({"sessionId":session});
                    if matches!(self.engine, Engine::Grok) {
                        params["_meta"] = json!({"cancelTrigger":"ctrl_c"});
                    }
                    let cancel = json!({"jsonrpc":"2.0","method":"session/cancel","params":params});
                    if !matches!(tokio::time::timeout_at(stop_deadline, self.write(cancel)).await, Ok(Ok(()))) {
                        self.child.kill().await.map_err(|e| e.to_string())?;
                        return Err(format!("{} 停止请求超时，已终止 CLI",self.engine.name()));
                    }
                    continue;
                }
                _ = tokio::time::sleep_until(stop_deadline), if stopping => {
                    self.child.kill().await.map_err(|e| e.to_string())?;
                    return Err(format!("{} 未确认停止，已终止 CLI",self.engine.name()));
                }
                frame = receive => match frame {
                    Some(msg) => msg?,
                    None => break notice.take().expect("completion deadline").1,
                }
            };
            if msg.get("method").is_some()
                && let Some(peer_id) = msg.get("id")
            {
                self.write(json!({"jsonrpc":"2.0","id":peer_id,"error":{"code":-32601,"message":"Unsupported client method"}})).await?;
                continue;
            }
            let Some(event) = pending.read(&msg) else {
                continue;
            };
            match event {
                Event::Context(tokens, window) => self.context = Some((tokens, window)),
                Event::Text(chunk) => {
                    if let Some(previous) = cursor_error_chunk.take() {
                        text(&previous).await;
                    }
                    if matches!(self.engine, Engine::Cursor)
                        && crate::cursor::reply_failure(chunk).is_some()
                    {
                        cursor_error_chunk = Some(chunk.to_owned());
                    } else {
                        text(chunk).await;
                    }
                }
                Event::CompletionNotice(p) if notice.is_none() => {
                    let result = event.failure_message().map_or_else(
                        || {
                            Ok(json!({
                                "stopReason":p["stopReason"].as_str().unwrap_or("end_turn")
                            }))
                        },
                        Err,
                    );
                    notice = Some((tokio::time::Instant::now() + Duration::from_secs(2), result));
                }
                Event::CompletionNotice(_) => {}
                Event::Reply(reply) => {
                    break event
                        .failure_message()
                        .map_or_else(|| Ok(reply.clone()), Err);
                }
                Event::RpcError(error) => return Err(self.rpc_failure(error, "session/prompt")),
            }
        }?;
        if !stopping
            && result["stopReason"] != "cancelled"
            && let Some(reason) = cursor_error_chunk
                .as_deref()
                .and_then(crate::cursor::reply_failure)
        {
            return Err(crate::thread_notes::redact(reason)
                .chars()
                .take(1500)
                .collect());
        }
        Ok(result)
    }

    fn rpc_failure(&self, error: &Value, method: &str) -> String {
        if matches!(self.engine, Engine::Copilot) && crate::copilot::login_refused(error) {
            return crate::copilot::LOGIN_REQUIRED.into();
        }
        super::acp::rpc_failure(error, method)
    }

    async fn setup_request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match self.request(method, params.clone()).await {
            Err(reason) if retryable_setup(&reason) => self.request(method, params).await,
            outcome => outcome,
        }
    }

    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.request_optional(method, params)
            .await?
            .ok_or_else(|| "Grok 原生会话已不存在".into())
    }

    async fn request_optional(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Option<Value>, String> {
        let id = self.next_id;
        self.next_id += 1;
        tokio::time::timeout(Duration::from_secs(20),async{
            self.write(json!({"jsonrpc":"2.0","method":method,"id":id,"params":params})).await?;
            let mut replay_deadline = None;
            loop {
                let msg = match replay_deadline {
                    Some(deadline) => match tokio::time::timeout_at(deadline, self.receive()).await {
                        Ok(result) => result?,
                        Err(_) => return Ok(Some(json!({}))),
                    },
                    None => self.receive().await?,
                };
                if msg.get("method").is_some() {
                    if let Some(peer_id)=msg.get("id") {
                        self.write(json!({"jsonrpc":"2.0","id":peer_id,"error":{"code":-32601,"message":"Unsupported client method"}})).await?;
                    } else if method == "session/load" && msg["method"] == "session/update"
                        && msg["params"]["sessionId"] == params["sessionId"] {
                        replay_deadline = Some(tokio::time::Instant::now()+Duration::from_secs(2));
                    }
                    continue;
                }
                if msg["id"]!=id {continue;}
                if let Some(err)=msg.get("error") {
                    if method == "session/load" && let Some(id)=params["sessionId"].as_str()
                        && missing_session(err,id) {return Ok(None);}
                    return Err(self.rpc_failure(err, method));
                }
                return msg.get("result").cloned().map(Some).ok_or_else(||format!("{} ACP 响应缺少 result",self.engine.name()));
            }
        }).await.map_err(|_|format!("{} ACP {method} 超时",self.engine.name()))?
    }
}

fn accepts_images(init: &Value) -> bool {
    let meta = &init["_meta"];
    let known_shell = meta["grokShell"] == true
        && meta["agentVersion"]
            .as_str()
            .and_then(|s| s.strip_prefix("1.0."))
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|patch| patch >= 25);
    init["agentCapabilities"]["promptCapabilities"]["image"] == true || known_shell
}

fn prompt_content(messages: &[Value], resumed: bool, init: &Value) -> Result<Vec<Value>, String> {
    let accepts_images = accepts_images(init);
    let mut images = Vec::new();
    let mut blocks = Vec::new();
    for (i, message) in messages.iter().enumerate() {
        let role = message["role"].as_str().ok_or("Grok 消息缺少角色")?;
        if resumed && role != "system" && i + 1 != messages.len() {
            continue;
        }
        let body = if let Some(body) = message["content"].as_str() {
            body.to_owned()
        } else {
            let parts = message["content"]
                .as_array()
                .ok_or("Grok 消息内容格式无效")?;
            let mut lines = Vec::new();
            for part in parts {
                match part["type"].as_str() {
                    Some("text") => lines.push(part["text"].as_str().ok_or("Grok 文本内容无效")?),
                    Some("image_url")
                        if accepts_images && i + 1 == messages.len() && role == "user" =>
                    {
                        let url = part["image_url"]["url"]
                            .as_str()
                            .ok_or("Grok 图片内容无效")?;
                        let (mime, data) = url
                            .strip_prefix("data:")
                            .and_then(|s| s.split_once(";base64,"))
                            .ok_or("Grok 图片需要本地图片数据")?;
                        if !mime.starts_with("image/") || data.is_empty() {
                            return Err("Grok 图片内容无效".into());
                        }
                        images.push(json!({"type":"image","mimeType":mime,"data":data}));
                    }
                    Some("image_url") if i + 1 == messages.len() && role == "user" => {
                        return Err(
                            "本机 Grok CLI 不支持图片输入，请升级 CLI 或移除图片后重试".into()
                        );
                    }
                    Some("image_url") => {}
                    _ => return Err("Grok 不支持该消息内容".into()),
                }
            }
            lines.join("\n")
        };
        blocks.push(match role {
            "system" => body.to_owned(),
            "user" if i + 1 == messages.len() => body.to_owned(),
            _ => format!("{role}: {body}"),
        });
    }
    let mut content = vec![json!({"type":"text","text":blocks.join("\n\n")})];
    content.extend(images);
    Ok(content)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grok_images_follow_handshake_and_current_turn() {
        let message = |caption: &str, data: &str| json!({"role":"user","content":[{"type":"text","text":caption},{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{data}")}}]});
        let messages = [message("old", "b2xk"), message("new", "bmV3")];
        for (init, has_image) in [
            (
                json!({"agentCapabilities":{"promptCapabilities":{"image":true}}}),
                true,
            ),
            (
                json!({"_meta":{"grokShell":true,"agentVersion":"1.0.25"}}),
                true,
            ),
            (
                json!({"_meta":{"grokShell":true,"agentVersion":"1.0.24"}}),
                false,
            ),
            (
                json!({"_meta":{"grokShell":true,"agentVersion":"1.1.0"}}),
                false,
            ),
            (json!({"_meta":{"agentVersion":"1.0.41"}}), false),
        ] {
            let result = prompt_content(&messages, false, &init);
            if !has_image {
                assert!(result.unwrap_err().contains("移除图片"));
                continue;
            }
            let blocks = result.unwrap();
            assert_eq!(blocks[0]["text"], "user: old\n\nnew");
            assert_eq!(blocks.len(), if has_image { 2 } else { 1 });
            if has_image {
                assert_eq!(
                    blocks[1],
                    json!({"type":"image","mimeType":"image/png","data":"bmV3"})
                );
            }
        }
    }
}
fn retryable_setup(reason: &str) -> bool {
    use regex::Regex;
    use std::sync::LazyLock;
    static TERMINAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(40[0-4]|422|timed out|timeout|unauthorized|forbidden|not logged in|logged out|login expired|authentication required|invalid api key|usage limit|quota|billing|subscription|unknown model|unsupported model|invalid (params|request)|malformed|interrupted|cancelled by user|certificate[ _]verify[ _]failed)\b").unwrap()
    });
    static TRANSIENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(429|5[0-9]{2}|rate.?limit|too many requests|overloaded|capacity|internal server error|internal service failure|ServiceUnavailableError|bad gateway|service unavailable|econnreset|econnrefused|epipe|eai_again|unexpected_eof_while_reading|connection reset|connection refused|socket hang up|network error|fetch failed)\b").unwrap()
    });
    !TERMINAL.is_match(reason) && TRANSIENT.is_match(reason)
}
fn missing_session(error: &Value, session: &str) -> bool {
    use regex::Regex;
    use std::sync::LazyLock;
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)^\s*(?:invalid params:\s*)?session\s+"([^"]+)"\s+not found\b(?:\s*\(session/(?:load|resume)\))?[\s.]*$"#).unwrap()
    });
    error["code"] == -32602
        && (error["data"].as_object().is_some_and(|d| {
            d.len() == 1 && d.get("sessionId").and_then(Value::as_str) == Some(session)
        }) || error["message"]
            .as_str()
            .and_then(|m| NAMED.captures(m))
            .is_some_and(|c| &c[1] == session))
}

#[cfg(test)]
mod opencode_live {
    use super::*;

    #[tokio::test]
    #[ignore = "requires an isolated configured OpenCode CLI"]
    async fn real_turn() {
        let executable = std::env::var_os("NEXMIND_TEST_OPENCODE").unwrap();
        let model = std::env::var("NEXMIND_TEST_OPENCODE_MODEL").unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let mut client = Client::launch_opencode(Path::new(&executable), cwd.path())
            .await
            .unwrap();
        let session = client.open_session(cwd.path(), &model).await.unwrap();
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let content =
            json!([{"type":"text","text":format!("Reply only with this exact token: {nonce}")}]);
        assert_eq!(
            turn_text(&mut client, &session, content).await.trim(),
            nonce
        );
        client.child.kill().await.unwrap();
        drop(client);
        let mut resumed = Client::launch_opencode(Path::new(&executable), cwd.path())
            .await
            .unwrap();
        assert!(
            resumed
                .load_session(cwd.path(), &session, &model)
                .await
                .unwrap()
        );
        let recall =
            json!([{"type":"text","text":"Repeat only the exact token from the previous turn."}]);
        assert_eq!(
            turn_text(&mut resumed, &session, recall).await.trim(),
            nonce
        );
    }

    #[tokio::test]
    #[ignore = "requires an isolated configured OpenCode CLI"]
    async fn cancel_after_first_text() {
        let exe = std::env::var_os("NEXMIND_TEST_OPENCODE").unwrap();
        let model = std::env::var("NEXMIND_TEST_OPENCODE_MODEL").unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let mut client = Client::launch_opencode(Path::new(&exe), cwd.path())
            .await
            .unwrap();
        let session = client.open_session(cwd.path(), &model).await.unwrap();
        let (stop, signal) = tokio::sync::oneshot::channel();
        let mut stop = Some(stop);
        let content = json!([{"type":"text","text":"Count from 1 to 1000, spelling each number out in English on its own line."}]);
        let result = tokio::time::timeout(
            Duration::from_secs(90),
            client.prompt(
                &session,
                content,
                async {
                    let _ = signal.await;
                },
                |chunk| {
                    if !chunk.is_empty()
                        && let Some(stop) = stop.take()
                    {
                        stop.send(()).unwrap();
                    }
                    std::future::ready(())
                },
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(stop.is_none());
        assert_eq!(result["stopReason"], "cancelled");
        client.end_background_work(&session).await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires an available Copilot CLI with model access"]
    async fn copilot_auto_real_turn() {
        let exe = std::env::var_os("NEXMIND_TEST_COPILOT").unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let mut client = Client::launch_copilot(Path::new(&exe), cwd.path())
            .await
            .unwrap();
        let session = client.open_session(cwd.path(), "auto").await.unwrap();
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let content =
            json!([{"type":"text","text":format!("Reply only with this exact token: {nonce}")}]);
        assert_eq!(
            turn_text(&mut client, &session, content).await.trim(),
            nonce
        );
        client.child.kill().await.unwrap();
        drop(client);
        let mut restored = Client::launch_copilot(Path::new(&exe), cwd.path())
            .await
            .unwrap();
        assert!(
            restored
                .load_session(cwd.path(), &session, "auto")
                .await
                .unwrap()
        );
        let recall =
            json!([{"type":"text","text":"Repeat only the exact token from the preceding turn."}]);
        assert_eq!(
            turn_text(&mut restored, &session, recall).await.trim(),
            nonce
        );
    }

    #[tokio::test]
    #[ignore = "requires a local Copilot CLI"]
    async fn copilot_exit_identifies_the_failed_engine() {
        let executable = std::env::var_os("NEXMIND_TEST_COPILOT").unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let mut client = Client::launch_copilot(Path::new(&executable), cwd.path())
            .await
            .unwrap();
        client.child.kill().await.unwrap();
        let reason = client.receive().await.unwrap_err();
        assert!(reason.contains("GitHub Copilot CLI 已关闭输出"), "{reason}");
        let mut retry = Client::launch_copilot(Path::new(&executable), cwd.path())
            .await
            .unwrap();
        assert!(
            !retry
                .open_session(cwd.path(), "auto")
                .await
                .unwrap()
                .is_empty()
        );
    }

    async fn turn_text(client: &mut Client, session: &str, content: Value) -> String {
        let mut reply = String::new();
        let result = tokio::time::timeout(
            Duration::from_secs(90),
            client.prompt(session, content, std::future::pending(), |chunk| {
                reply.push_str(chunk);
                std::future::ready(())
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result["stopReason"], "end_turn");
        reply
    }
}
