use super::{Provider, ReplyError, ReplyEvent};
use crate::{idle_clock::IdleClock, person_messages::ToolRun, tool_calls::Calls};
use futures_util::{StreamExt, TryStreamExt};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_util::{
    codec::{FramedRead, LinesCodec},
    io::StreamReader,
};

pub(crate) fn request(model: &str, messages: &[Value], stream: bool) -> Value {
    let mut input = Vec::new();
    let mut instructions = Vec::new();
    for m in messages {
        if m["role"] == "system" {
            if let Some(s) = m["content"].as_str() {
                instructions.push(s);
            }
        } else if m["role"] == "tool" {
            input.push(json!({"type":"function_call_output","call_id":m["tool_call_id"],"output":m["content"]}));
        } else {
            if !m["content"].is_null() {
                let content = if let Some(parts) = m["content"].as_array() {
                    Value::Array(parts.iter().filter_map(|part|match part["type"].as_str()?{
                        "image_url"=>Some(json!({"type":"input_image","image_url":part["image_url"]["url"],"detail":"auto"})),
                        "text"=>Some(json!({"type":"input_text","text":part["text"]})),_=>None
                    }).collect())
                } else {
                    m["content"].clone()
                };
                input.push(json!({"role":m["role"],"content":content}));
            }
            for c in m["tool_calls"].as_array().into_iter().flatten() {
                input.push(json!({"type":"function_call","call_id":c["id"],"name":c["function"]["name"],"arguments":c["function"]["arguments"]}));
            }
        }
    }
    let mut body = json!({"model":model,"input":input,"stream":stream,"store":false});
    if !instructions.is_empty() {
        body["instructions"] = json!(instructions.join("\n\n"));
    }
    body
}
pub(crate) fn item_text(item: &Value) -> String {
    item["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["text"].as_str().or_else(|| p["refusal"].as_str()))
        .collect()
}

struct Round {
    usage: Option<u64>,
    text: String,
    calls: Calls,
    output: Vec<Value>,
}

async fn send_text(
    sender: &mpsc::Sender<ReplyEvent>,
    clock: Option<&IdleClock>,
    text: &str,
    prefix: &mut String,
    total: &mut usize,
) -> Result<(), ReplyError> {
    if text.is_empty() {
        return Ok(());
    }
    *total += text.len();
    if *total > 4 * 1024 * 1024 {
        return Err("回复超过大小限制".into());
    }
    if let Some(c) = clock
        && !c.progressed()
    {
        return Err(ReplyError::Idle(c.minutes()));
    }
    prefix.push_str(text);
    sender
        .send(ReplyEvent::Text(text.to_owned()))
        .await
        .map_err(|_| "回复已停止".into())
}
async fn read(
    reader: impl tokio::io::AsyncRead + Unpin,
    sender: &mpsc::Sender<ReplyEvent>,
    clock: Option<&IdleClock>,
    total: &mut usize,
) -> Result<Round, ReplyError> {
    let mut lines = FramedRead::new(reader, LinesCodec::new_with_max_length(16 * 1024 * 1024));
    let mut items = BTreeMap::new();
    let mut item_bytes = 0;
    let mut emitted = HashSet::new();
    let mut last = None;
    let mut prefix = String::new();
    while let Some(line) = lines.next().await {
        let line = line.map_err(|e| e.to_string())?;
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        let event: Value = serde_json::from_str(data).map_err(|_| "Responses 返回无效的流事件")?;
        let pos = event["output_index"].as_u64().unwrap_or(0);
        match event["type"].as_str() {
            Some("response.output_text.delta" | "response.refusal.delta") => {
                let delta = event["delta"]
                    .as_str()
                    .ok_or("Responses 文本片段格式错误")?;
                if !delta.is_empty() {
                    if last.is_some_and(|n| n != pos) {
                        send_text(sender, clock, "\n\n", &mut prefix, total).await?;
                    }
                    last = Some(pos);
                    emitted.insert(pos);
                    if emitted.len() > 256 {
                        return Err("Responses 输出项过多".into());
                    }
                    send_text(sender, clock, delta, &mut prefix, total).await?;
                }
            }
            Some("response.output_item.done") => {
                item_bytes += data.len();
                if item_bytes > 16 * 1024 * 1024 || items.len() >= 256 {
                    return Err("Responses 输出项超过大小限制".into());
                }
                let item = &event["item"];
                if item["type"] == "message" && !emitted.contains(&pos) {
                    let text = item_text(item);
                    if !text.is_empty() {
                        if last.is_some_and(|n| n != pos) {
                            send_text(sender, clock, "\n\n", &mut prefix, total).await?;
                        }
                        last = Some(pos);
                        emitted.insert(pos);
                        send_text(sender, clock, &text, &mut prefix, total).await?;
                    }
                }
                items.insert(pos, item.clone());
            }
            Some("response.completed") => {
                if let Some(output) = event["response"]["output"].as_array() {
                    if output.len() > 256 {
                        return Err("Responses 输出项过多".into());
                    }
                    for (i, item) in output.iter().enumerate() {
                        items.insert(i as u64, item.clone());
                    }
                }
                let mut calls = Calls::default();
                let mut count = 0;
                for (&i, item) in &items {
                    if item["type"] == "function_call" {
                        calls.collect(&json!([{"index":count,"id":item["call_id"],"function":{"name":item["name"],"arguments":item["arguments"]}}]))?;
                        count += 1;
                    } else if item["type"] == "message" && !emitted.contains(&i) {
                        let text = item_text(item);
                        if !prefix.is_empty() && !text.is_empty() {
                            send_text(sender, clock, "\n\n", &mut prefix, total).await?;
                        }
                        send_text(sender, clock, &text, &mut prefix, total).await?;
                    }
                }
                if prefix.is_empty() && calls.empty() {
                    return Err("模型未返回文本".into());
                }
                return Ok(Round {
                    usage: super::context_tokens(
                        &event["response"]["usage"],
                        "input_tokens",
                        "output_tokens",
                    ),
                    text: prefix,
                    calls,
                    output: items.into_values().collect(),
                });
            }
            Some("response.failed" | "error" | "response.incomplete") => {
                let reason = event
                    .pointer("/response/error/message")
                    .or(event.get("message"))
                    .or(event.pointer("/response/incomplete_details/reason"))
                    .and_then(Value::as_str)
                    .unwrap_or("回复未完成");
                return Err(format!("Responses 请求失败：{reason}").into());
            }
            _ => {}
        }
    }
    Err("回复连接提前关闭".into())
}

pub(super) enum Outcome {
    Complete,
    Unavailable,
}
pub(super) async fn stream(
    provider: &Provider,
    model: &str,
    messages: &[Value],
    sender: &mpsc::Sender<ReplyEvent>,
    clock: Option<&IdleClock>,
    run: Option<&ToolRun>,
) -> Result<Outcome, ReplyError> {
    let mut body = request(model, messages, true);
    if run.is_some() {
        let defs = crate::tool_calls::schema();
        let tools: Vec<_> = defs
            .as_array()
            .into_iter()
            .flatten()
            .map(|d| {
                let mut f = d["function"].clone();
                f["type"] = json!("function");
                f["strict"] = json!(false);
                f
            })
            .collect();
        body["tools"] = json!(tools);
        body["include"] = json!(["reasoning.encrypted_content"]);
    }
    let mut total = 0;
    let mut replay_bytes = 0;
    let url = if provider.uses_responses() {
        provider.scope().to_owned()
    } else {
        format!("{}/responses", provider.scope())
    };
    for turn in 0..=12 {
        let mut req = provider.client.post(&url).json(&body);
        if clock.is_none() {
            req = req.timeout(Duration::from_secs(180));
        }
        let response = req.send().await.map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        if turn == 0 && !provider.uses_responses() && matches!(status, 401 | 403 | 404 | 405) {
            let body = super::routes::refusal(response).await?;
            if super::routes::unavailable(status, &body) {
                return Ok(Outcome::Unavailable);
            }
            return Err(format!("模型服务返回 HTTP {status}").into());
        }
        let response = ReplyError::check_status(response, &model).await?;
        let reader = StreamReader::new(response.bytes_stream().map_err(std::io::Error::other));
        let round = read(reader, sender, clock, &mut total).await?;
        if let (Some(ticket), Some(tokens)) = (run, round.usage) {
            ticket.save_context_usage(tokens).await?;
        }
        if round.calls.empty() {
            return Ok(Outcome::Complete);
        }
        if turn == 12 {
            return Err("连续工具调用超过上限".into());
        }
        let run = run.ok_or("当前对话没有启用模型工具")?;
        replay_bytes += serde_json::to_vec(&round.output)
            .map_err(|e| e.to_string())?
            .len();
        if replay_bytes > 16 * 1024 * 1024 {
            return Err("Responses 工具上下文超过大小限制".into());
        }
        let mut answered = Vec::new();
        round.calls.respond(run, &mut answered, round.text).await?;
        let input = body["input"]
            .as_array_mut()
            .ok_or("无效的 Responses 输入")?;
        input.extend(round.output);
        for m in answered.iter().filter(|m| m["role"] == "tool") {
            input.push(json!({"type":"function_call_output","call_id":m["tool_call_id"],"output":m["content"]}));
        }
        if let Some(c) = clock
            && !c.progressed()
        {
            return Err(ReplyError::Idle(c.minutes()));
        }
    }
    Err("连续工具调用超过上限".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn text_and_tool_items_are_consumed_once_and_incomplete_calls_are_refused() {
        let call =
            json!({"type":"function_call","call_id":"abc","name":"list_threads","arguments":"{}"});
        let answer =
            json!({"id":"msg1","type":"message","content":[{"type":"output_text","text":"yes"}]});
        let events = [
            json!({"type":"response.output_text.delta","output_index":0,"delta":"yes"}),
            json!({"type":"response.output_item.done","output_index":1,"item":call}),
            json!({"type":"response.completed","response":{"output":[answer,call]}}),
        ];
        let wire = events
            .iter()
            .map(|v| format!("data: {v}\r\n\r\n"))
            .collect::<String>();
        let (tx, mut rx) = mpsc::channel(4);
        let mut count = 0;
        let result = read(wire.as_bytes(), &tx, None, &mut count).await.unwrap();
        assert_eq!(result.text, "yes");
        assert!(!result.calls.empty());
        assert_eq!(result.output.len(), 2);
        assert!(matches!(rx.try_recv(),Ok(ReplyEvent::Text(t))if t=="yes"));
        assert!(rx.try_recv().is_err());
        let wire = format!("data: {}\n", events[1]);
        assert!(read(wire.as_bytes(), &tx, None, &mut count).await.is_err());
        let fail = "data: {\"type\":\"response.incomplete\",\"response\":{\"incomplete_details\":{\"reason\":\"max_output_tokens\"}}}\n";
        assert!(
            read(fail.as_bytes(), &tx, None, &mut count)
                .await
                .err()
                .unwrap()
                .to_string()
                .contains("max_output_tokens")
        );
        let messages = [
            json!({"role":"system","content":"help"}),
            json!({"role":"user","content":"hello"}),
            json!({"role":"tool","tool_call_id":"abc","content":"result"}),
        ];
        let body = request("model", &messages, true);
        assert_eq!(body["instructions"], "help");
        assert_eq!(body["store"], false);
        assert_eq!(body["input"][1]["call_id"], "abc");
    }
}
