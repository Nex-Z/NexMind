use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    process::{Child, ChildStdin, ChildStdout, Command},
    time::timeout,
};
use tokio_util::codec::{FramedRead, LinesCodec};

pub(super) struct Rpc {
    child: Child,
    input: ChildStdin,
    lines: FramedRead<ChildStdout, LinesCodec>,
    sequence: u64,
    pub(super) chatgpt_account: bool,
}

pub fn executable(explicit: &str) -> Result<PathBuf, String> {
    let configured = explicit.trim();
    let allowed = |path: &Path| {
        path.is_absolute()
            && path.is_file()
            && (!cfg!(windows)
                || path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe")))
    };
    if !configured.is_empty() {
        return allowed(Path::new(configured))
            .then(|| PathBuf::from(configured))
            .ok_or_else(|| "Codex CLI 路径无效，请选择本机可执行文件".into());
    }
    let name = if cfg!(windows) { "codex.exe" } else { "codex" };
    for dir in std::env::var_os("PATH")
        .into_iter()
        .flat_map(|v| std::env::split_paths(&v).collect::<Vec<_>>())
    {
        let direct = dir.join(name);
        if allowed(&direct) {
            return Ok(direct);
        }
        #[cfg(windows)]
        {
            let arch = if std::env::consts::ARCH == "aarch64" {
                ("arm64", "aarch64")
            } else {
                ("x64", "x86_64")
            };
            let packaged = dir.join(format!("node_modules/@openai/codex/node_modules/@openai/codex-win32-{}/vendor/{}-pc-windows-msvc/bin/codex.exe",arch.0,arch.1));
            if allowed(&packaged) {
                return Ok(packaged);
            }
        }
    }
    Err("未找到 Codex CLI，请安装 codex 或指定可执行文件路径".into())
}

impl Rpc {
    pub(super) async fn open(path: &Path, cwd: &Path, desktop_shell: bool) -> Result<Self, String> {
        let mut command = Command::new(path);
        command.current_dir(cwd).arg("app-server");
        if !desktop_shell {
            command.args([
                "-c",
                "features.shell_tool=false",
                "-c",
                "features.unified_exec=false",
            ]);
        }
        command
            .args([
                "-c",
                "features.view_image=false",
                "-c",
                "features.apps=false",
                "-c",
                "web_search=\"disabled\"",
            ])
            .env_remove("NEXMIND_MODEL_API_KEY")
            .env_remove("NEXMIND_MODEL_BASE_URL")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        let mut child = command
            .spawn()
            .map_err(|_| "无法启动 Codex CLI，请检查可执行文件及执行权限")?;
        let input = child.stdin.take().ok_or("Codex 输入通道未就绪")?;
        let output = child.stdout.take().ok_or("Codex 输出通道未就绪")?;
        let mut rpc = Self {
            child,
            input,
            // A userMessage notification can echo up to 40 MiB of base64-encoded turn images.
            lines: FramedRead::new(output, LinesCodec::new_with_max_length(64 * 1024 * 1024)),
            sequence: 0,
            chatgpt_account: false,
        };
        rpc.call("initialize",json!({"clientInfo":{"name":"nexmind","title":"NexMind","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}})).await?;
        rpc.write(json!({"method":"initialized","params":{}}))
            .await?;
        let account = rpc
            .call("account/read", json!({"refreshToken":false}))
            .await?;
        if account["account"].is_null() && account["requiresOpenaiAuth"] != false {
            return Err("Codex 尚未登录或登录已失效，请运行 codex login 后重试".into());
        }
        rpc.chatgpt_account = account
            .pointer("/account/type")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.to_ascii_lowercase().contains("chatgpt"));
        Ok(rpc)
    }
    async fn write(&mut self, value: Value) -> Result<(), String> {
        let mut line = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        line.push(b'\n');
        self.input
            .write_all(&line)
            .await
            .map_err(|_| "Codex CLI 已断开，请重试".to_string())
    }
    pub(super) async fn next(&mut self) -> Result<Value, String> {
        let line = self
            .lines
            .next()
            .await
            .ok_or("Codex CLI 异常退出，请检查程序后重试")?
            .map_err(|_| "Codex CLI 返回了过长或损坏的数据")?;
        serde_json::from_str(&line).map_err(|_| "Codex CLI 返回了无效的协议消息".into())
    }
    pub(super) async fn request(&mut self, method: &str, params: Value) -> Result<u64, String> {
        self.sequence += 1;
        self.write(json!({"id":self.sequence,"method":method,"params":params}))
            .await?;
        Ok(self.sequence)
    }
    pub(super) async fn command_decision(&mut self, id: Value, allow: bool) -> Result<(), String> {
        self.write(json!({"id":id,"result":{"decision":if allow {"accept"} else {"decline"}}}))
            .await
    }
    pub(super) async fn decline(&mut self, event: &Value) -> Result<(), String> {
        let (Some(id), Some(method)) = (event.get("id"), event["method"].as_str()) else {
            return Ok(());
        };
        let result = match method {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => json!({"decision":"decline"}),
            "execCommandApproval" | "applyPatchApproval" => json!({"decision":"denied"}),
            "item/permissions/requestApproval" => json!({"permissions":{},"scope":"turn"}),
            "mcpServer/elicitation/request" => json!({"action":"decline"}),
            _ => return self.write(json!({"id":id,"error":{"code":-32601,"message":format!("Unsupported server request: {method}")}})).await,
        };
        self.write(json!({"id":id,"result":result})).await?;
        Ok(())
    }
    pub(super) async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.request(method, params).await?;
        timeout(Duration::from_secs(90), async {
            loop {
                let event = self.next().await?;
                if event["id"] == id && event.get("method").is_none() {
                    return result(event, method);
                }
                self.decline(&event).await?;
            }
        })
        .await
        .map_err(|_| format!("Codex 未响应 {method}，请重试"))?
    }
    pub(super) async fn close(mut self) {
        let _ = self.input.shutdown().await;
        if timeout(Duration::from_secs(1), self.child.wait())
            .await
            .is_err()
        {
            let _ = self.child.kill().await;
        }
    }
}

pub(super) fn result(mut event: Value, method: &str) -> Result<Value, String> {
    if event.get("error").is_some() {
        let detail = event["error"].to_string().to_lowercase();
        if [
            "401",
            "unauthorized",
            "authentication",
            "sign in",
            "login",
            "token expired",
        ]
        .iter()
        .any(|s| detail.contains(s))
        {
            return Err("Codex 登录已失效，请运行 codex login 后重试".into());
        }
        return Err(format!(
            "Codex 拒绝了 {method}（{}），请检查模型和 CLI 配置",
            event["error"]["code"]
        ));
    }
    event
        .get_mut("result")
        .map(Value::take)
        .ok_or_else(|| "Codex CLI 缺少响应结果".into())
}
