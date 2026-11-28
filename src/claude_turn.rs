use crate::{
    idle_clock::IdleClock,
    ollama::{ReplyError, ReplyEvent},
};
use futures_util::StreamExt;
use serde_json::Value;
use std::process::Stdio;
use tokio::{io::AsyncWriteExt, process::Command, runtime::Handle, sync::mpsc};
use tokio_util::codec::{FramedRead, LinesCodec};

use crate::native_sessions::{Engine, save_session, take_session};
use crate::person_messages::ToolRun;

pub fn start(
    runtime: &Handle,
    model: String,
    messages: Vec<Value>,
    minutes: Option<u16>,
    run: Option<ToolRun>,
    anchor: Option<i64>,
) -> mpsc::Receiver<ReplyEvent> {
    let (sender, rx) = mpsc::channel(16);
    runtime.spawn(async move{
        let clock=minutes.map(IdleClock::new);
        let outcome=tokio::select!{
            _=sender.closed()=>return,
            _=async{match &clock{Some(c)=>c.expired().await,None=>std::future::pending().await}}=>Err(ReplyError::Idle(minutes.unwrap_or_default())),
            r=stream(model,messages,&sender,clock.as_ref(),run,anchor)=>r.map_err(ReplyError::Provider),
        };
        let _=sender.send(ReplyEvent::End(outcome)).await;
    });
    rx
}
async fn stream(
    model: String,
    messages: Vec<Value>,
    out: &mpsc::Sender<ReplyEvent>,
    clock: Option<&IdleClock>,
    run: Option<ToolRun>,
    anchor: Option<i64>,
) -> Result<(), String> {
    let cli = super::executable().ok_or("未找到 Claude Code，请检查本机路径")?;
    let run = run.ok_or("Claude 会话需要本地工作区")?;
    let version = super::output(&cli, &["--version"])
        .await
        .and_then(|(ok, bytes)| ok.then(|| String::from_utf8_lossy(&bytes).into_owned()));
    if let Some(version) = version.as_deref().and_then(super::models::triple)
        && version < [2, 1, 257]
    {
        let [major, minor, patch] = version;
        return Err(format!(
            "Claude Code {major}.{minor}.{patch} 不支持此回合所需的 --restricted，请升级至 2.1.257 或更高版本后重试"
        ));
    }
    let ticket = run.clone();
    let selected_model = model.clone();
    let (folder, resume, mut effort) =
        tokio::task::spawn_blocking(move || -> rusqlite::Result<_> {
            let db = rusqlite::Connection::open_with_flags(
                &ticket.path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            let (wire, bot): (String, i64) = db.query_row(
                "SELECT thread,bot FROM job_runs WHERE id=?",
                [ticket.run],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let thread =
                crate::history::Thread::from_wire(&wire).ok_or(rusqlite::Error::InvalidQuery)?;
            let effort = crate::bot::model_effort(&db, thread, bot, super::SCOPE)?
                .filter(|(chosen, _)| chosen == &selected_model)
                .map(|(_, level)| level);
            let (folder, resume) = take_session(Engine::Claude, &ticket, anchor)?;
            Ok((folder, resume, effort))
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let cwd = run.path.with_extension("claude-work").join(folder);
    tokio::fs::create_dir_all(&cwd)
        .await
        .map_err(|e| e.to_string())?;
    let mut quick = None;
    if let Some(text) = messages.last().and_then(|m| m["content"].as_str()) {
        let worker = run.clone();
        let text = text.to_owned();
        if let Some((message, refused, context)) =
            tokio::task::spawn_blocking(move || worker.quick_candidate(super::SCOPE, &text))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?
        {
            let catalog = super::models::catalog(version.as_deref()).await;
            if effort.is_some()
                && let Some(options) = catalog["options"].as_array()
                && crate::turn_route::alternate_model(&model, options, &refused, 0).is_none()
            {
                effort = Some("low".to_owned());
            }
            if let Some(options) = catalog["options"].as_array()
                && let Some(option) =
                    crate::turn_route::alternate_model(&model, options, &refused, context)
                && let Some(id) = option["id"].as_str()
            {
                let selected = id.to_owned();
                let label = option["label"].as_str().unwrap_or(id).to_owned();
                let worker = run.clone();
                if tokio::task::spawn_blocking(move || {
                    worker.arm_quick(message, super::SCOPE, &selected, &label)
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?
                {
                    quick = Some(id.to_owned());
                }
            }
        }
    }
    loop {
        let selected = quick.as_deref().unwrap_or(&model);
        let level = if quick.is_some() {
            None
        } else {
            effort.as_deref()
        };
        let result = attempt(
            &cli,
            &cwd,
            resume.as_deref(),
            selected,
            level,
            &messages,
            out,
            clock,
            run.clone(),
        )
        .await;
        if let (Some(_), Err(reason)) = (quick.take(), &result)
            && !out.is_closed()
        {
            let reason = reason.clone();
            let worker = run.clone();
            if tokio::task::spawn_blocking(move || worker.fallback_quick(&reason))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?
                && !out.is_closed()
            {
                continue;
            }
        }
        return result;
    }
}
async fn attempt(
    cli: &std::path::Path,
    cwd: &std::path::Path,
    resume: Option<&str>,
    model: &str,
    effort: Option<&str>,
    messages: &[Value],
    out: &mpsc::Sender<ReplyEvent>,
    clock: Option<&IdleClock>,
    run: ToolRun,
) -> Result<(), String> {
    let temporary = tempfile::tempdir().map_err(|e| e.to_string())?;
    let (instructions, history): (Vec<_>, Vec<_>) =
        messages.iter().partition(|m| m["role"] == "system");
    let mut cmd = Command::new(cli);
    cmd.current_dir(&cwd).args([
        "-p",
        "--restricted",
        "--strict-mcp-config",
        "--tools",
        "",
        "--setting-sources",
        "",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--model",
        &model,
    ]);
    if let Some(level) = effort {
        cmd.arg("--effort").arg(level);
    }
    if let Some(id) = &resume {
        cmd.arg("--resume").arg(id);
    }
    if !instructions.is_empty() {
        let file = temporary.path().join("instructions.txt");
        let content = instructions
            .iter()
            .filter_map(|m| m["content"].as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        tokio::fs::write(&file, content)
            .await
            .map_err(|e| e.to_string())?;
        cmd.arg("--append-system-prompt-file").arg(file);
    }
    let images = run.input_images(history.last().copied()).await?;
    let prompt = if resume.is_some() {
        let last = history.last().ok_or("缺少本轮输入")?;
        last["content"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| last["content"].to_string())
    } else if history.len() == 1 && history[0]["content"].is_string() {
        history[0]["content"].as_str().unwrap().to_owned()
    } else {
        format!(
            "Continue this conversation by answering the last user message. Transcript:\n{}",
            serde_json::to_string(&history).map_err(|e| e.to_string())?
        )
    };
    let prompt = if images.is_empty() {
        prompt
    } else {
        cmd.args(["--input-format", "stream-json"]);
        image_prompt(&prompt, images)?
    };
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env_remove("NEXMIND_MODEL_API_KEY")
        .env_remove("NEXMIND_MODEL_BASE_URL")
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd.spawn().map_err(|_| "无法启动 Claude Code")?;
    let mut stdin = child.stdin.take().ok_or("Claude Code 输入通道不可用")?;
    stdin
        .write_all(prompt.as_bytes())
        .await
        .map_err(|_| "Claude Code 输入已断开")?;
    drop(stdin);
    let mut lines = FramedRead::new(
        child.stdout.take().ok_or("Claude Code 输出通道不可用")?,
        LinesCodec::new_with_max_length(8 * 1024 * 1024),
    );
    let mut received = 0;
    let mut usage = CallUsage::default();
    let mut window = None;
    let mut complete = false;
    let mut session = None;
    while let Some(line) = lines.next().await {
        let frame: Value = serde_json::from_str(&line.map_err(|_| "Claude Code 输出中断")?)
            .map_err(|_| "Claude Code 事件格式无效")?;
        if frame["parent_tool_use_id"].is_string() {
            continue;
        }
        usage.observe(&frame);
        let text = match frame["type"].as_str() {
            Some("stream_event")
                if frame["event"]["type"] == "content_block_delta"
                    && frame["event"]["delta"]["type"] == "text_delta" =>
            {
                frame["event"]["delta"]["text"].as_str()
            }
            Some("result") => {
                let body = frame["result"].as_str().unwrap_or("");
                if frame["is_error"] == true || frame["subtype"] != "success" {
                    return Err(if body.to_lowercase().contains("not logged in") {
                        "Claude Code 尚未登录，请运行 claude auth login 后重试".into()
                    } else {
                        format!(
                            "Claude Code 回合失败：{}",
                            body.chars().take(360).collect::<String>()
                        )
                    });
                }
                let id = frame["session_id"]
                    .as_str()
                    .filter(|id| {
                        id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
                    })
                    .ok_or("Claude Code 缺少会话编号")?;
                window = frame["modelUsage"]
                    .get(model)
                    .and_then(|m| m["contextWindow"].as_i64())
                    .filter(|n| *n > 0);
                session = Some(id.to_owned());
                complete = true;
                if received == 0 { Some(body) } else { None }
            }
            _ => None,
        };
        if let Some(s) = text.filter(|s| !s.is_empty()) {
            received += s.len();
            if received > 4 * 1024 * 1024 {
                return Err("Claude Code 回复超过大小限制".into());
            }
            if let Some(c) = clock {
                c.progressed();
            }
            out.send(ReplyEvent::Text(s.into()))
                .await
                .map_err(|_| "回合已关闭")?;
        }
        if complete {
            break;
        }
    }
    if !complete || !child.wait().await.is_ok_and(|s| s.success()) {
        return Err("Claude Code 在回合结束前退出，请重试".into());
    }
    let session = session.ok_or("Claude Code 未返回会话编号")?;
    tokio::task::spawn_blocking(move || {
        save_session(
            Engine::Claude,
            &run,
            &session,
            usage.tokens().map(|n| (n, window)),
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Default)]
struct CallUsage {
    counts: [i64; 3],
    streamed: bool,
}

impl CallUsage {
    fn observe(&mut self, frame: &Value) {
        let event = &frame["event"];
        let usage = match (frame["type"].as_str(), event["type"].as_str()) {
            (Some("stream_event"), Some("message_start")) => {
                self.counts = [0; 3];
                self.streamed = true;
                &event["message"]["usage"]
            }
            (Some("stream_event"), Some("message_delta")) if self.streamed => &event["usage"],
            (Some("assistant"), _) if !self.streamed => {
                self.counts = [0; 3];
                &frame["message"]["usage"]
            }
            _ => return,
        };
        for (count, key) in self.counts.iter_mut().zip([
            "input_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
        ]) {
            if let Some(value) = usage[key].as_i64().filter(|v| *v >= 0) {
                *count = value;
            }
        }
    }

    fn tokens(&self) -> Option<i64> {
        self.counts
            .iter()
            .try_fold(0i64, |total, &n| total.checked_add(n))
            .filter(|n| *n > 0)
    }
}

fn image_prompt(prompt: &str, images: Vec<(&str, String)>) -> Result<String, String> {
    use serde_json::json;
    let mut content: Vec<_> = images
        .into_iter()
        .map(|(mime, data)| {
            json!({
                "type":"image","source":{"type":"base64","media_type":mime,"data":data}
            })
        })
        .collect();
    content.push(json!({"type":"text","text":prompt}));
    let mut line =
        serde_json::to_string(&json!({"type":"user","message":{"role":"user","content":content}}))
            .map_err(|e| e.to_string())?;
    line.push('\n');
    Ok(line)
}

#[cfg(test)]
mod usage_tests {
    use super::CallUsage;
    use serde_json::json;

    #[test]
    fn image_input_is_one_user_frame_with_images_before_the_prompt() {
        let line = super::image_prompt(
            "compare\nboth",
            vec![("image/png", "AA==".into()), ("image/jpeg", "AQ==".into())],
        )
        .unwrap();
        assert_eq!(line.lines().count(), 1);
        assert!(line.ends_with('\n'));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&line).unwrap(),
            json!({
                "type":"user","message":{"role":"user","content":[
                    {"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}},
                    {"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"AQ=="}},
                    {"type":"text","text":"compare\nboth"}
                ]}
            })
        );
    }

    #[test]
    fn counts_latest_call_and_keeps_fields_omitted_by_delta() {
        let mut usage = CallUsage::default();
        usage.observe(&json!({"type":"assistant","message":{"usage":{"input_tokens":11}}}));
        assert_eq!(usage.tokens(), Some(11));
        usage.observe(&json!({"type":"stream_event","event":{"type":"message_start","message":{
            "usage":{"input_tokens":5,"cache_read_input_tokens":10,"cache_creation_input_tokens":15}
        }}}));
        usage.observe(
            &json!({"type":"stream_event","event":{"type":"message_delta","usage":{
                "input_tokens":null,"cache_read_input_tokens":20,"output_tokens":300
            }}}),
        );
        usage.observe(&json!({"type":"assistant","message":{"usage":{"input_tokens":5}}}));
        assert_eq!(usage.tokens(), Some(40));
        usage.observe(
            &json!({"type":"stream_event","event":{"type":"message_start",
            "message":{"usage":{"input_tokens":7}}}}),
        );
        assert_eq!(usage.tokens(), Some(7));
    }
}
