use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};
use std::time::Duration;

#[path = "stdio_wait.rs"]
mod wait;
type Error = Box<dyn std::error::Error>;

fn fields(value: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|key| value.get(*key).map(|v| (key.to_string(), v.clone())))
            .collect(),
    )
}

fn project_task(task: &Value) -> Result<Value, Error> {
    let mut result = fields(
        task,
        &[
            "title",
            "createdAt",
            "busy",
            "waitingForTeammates",
            "activity",
            "working",
            "busyBotId",
            "modelSelection",
            "usage",
        ],
    );
    result["taskId"] = task["threadId"]
        .as_str()
        .ok_or("invalid task response")?
        .into();
    Ok(result)
}

fn project_message(msg: &Value) -> Value {
    let mut item = fields(
        msg,
        &[
            "id",
            "at",
            "role",
            "kind",
            "text",
            "from",
            "replyToId",
            "reactions",
            "steered",
            "queued",
            "widget",
            "app",
            "fromApp",
            "wait",
        ],
    );
    for (key, keys) in [
        (
            "card",
            &[
                "title",
                "subtitle",
                "options",
                "answered",
                "dismissed",
                "expired",
            ][..],
        ),
        ("tool", &["name", "ok", "spoken", "setup"][..]),
        (
            "connector",
            &[
                "slug",
                "label",
                "description",
                "status",
                "dismissed",
                "resumed",
            ][..],
        ),
        (
            "secret",
            &[
                "target",
                "label",
                "description",
                "placeholder",
                "helpUrl",
                "provided",
                "dismissed",
                "superseded",
                "resumed",
            ][..],
        ),
        (
            "signIn",
            &[
                "site",
                "url",
                "place",
                "reason",
                "done",
                "cancelled",
                "superseded",
                "answeredInChat",
                "resumed",
            ][..],
        ),
    ] {
        if msg[key].is_object() {
            item[key] = fields(&msg[key], keys);
        }
    }
    if msg["tool"]["terminal"] == true {
        item["tool"]["terminal"] = true.into();
    }
    if msg["kind"] == "screen" {
        item["hasImage"] =
            (msg["hasImage"] == true || msg["png"].as_str().is_some_and(|s| !s.is_empty())).into();
    }
    item
}

async fn call_tool(client: &reqwest::Client, name: &str, args: &Value) -> Result<Value, Error> {
    let port: u16 = std::env::var("NEXMIND_PORT")
        .map_err(|_| "请将 NEXMIND_PORT 设为 NexMind 服务启动时显示的端口")?
        .parse()?;
    let response = client
        .get(format!("http://127.0.0.1:{port}/api/health"))
        .send()
        .await?
        .error_for_status()?;
    let status: Value = response.json().await?;
    if status["app"] != "nexmind" {
        return Err("该端口并非 NexMind 服务".into());
    }
    if name == "update_channel" {
        let id = args["channel_id"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .parse::<i64>()?;
        let response = client
            .patch(format!("http://127.0.0.1:{port}/api/mcp/channels/{id}"))
            .json(args)
            .send()
            .await?;
        if let Err(status) = response.error_for_status_ref() {
            if let Ok(body) = response.json::<Value>().await
                && let Some(reason) = body["error"].as_str()
            {
                return Err(reason.into());
            }
            return Err(status.into());
        }
        return Ok(response.json().await?);
    }
    if name == "create_channel" {
        return Ok(client
            .post(format!("http://127.0.0.1:{port}/api/mcp/channels"))
            .json(args)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?);
    }
    if matches!(name, "create_bot" | "update_bot_profile" | "set_bot_model") {
        let request = if name == "create_bot" {
            client.post(format!("http://127.0.0.1:{port}/api/bots"))
        } else {
            let id = args["bot_id"]
                .as_str()
                .ok_or("missing bot_id")?
                .trim()
                .parse::<i64>()?;
            let mut url = reqwest::Url::parse(&format!("http://127.0.0.1:{port}/api/bots/{id}"))?;
            if let Some(task) = args["task_id"].as_str() {
                url.path_segments_mut()
                    .map_err(|_| "invalid task URL")?
                    .extend(["tasks", task]);
            }
            client.patch(url)
        };
        let mut patch = args.clone();
        let fields = patch.as_object_mut().ok_or("invalid patch")?;
        fields.remove("bot_id");
        fields.remove("task_id");
        if name != "update_bot_profile"
            && ["instance_id", "model", "effort"]
                .iter()
                .any(|k| fields.contains_key(*k))
        {
            let mut selection = json!({});
            for (key, wire) in [
                ("instance_id", "instanceId"),
                ("model", "model"),
                ("effort", "effort"),
            ] {
                if key == "effort" && !fields.contains_key(key) {
                    continue;
                }
                let value = fields
                    .remove(key)
                    .ok_or("instance_id and model must be provided together")?;
                let text = value
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or("empty model selection field")?;
                selection[wire] = json!(text);
            }
            fields.insert("modelSelection".into(), selection);
            fields.insert("requireAvailableModel".into(), json!(true));
        }
        if fields.is_empty() {
            return Err("provide at least one profile field".into());
        }
        for key in ["name", "section"] {
            if let Some(text) = fields.get(key).and_then(Value::as_str) {
                let text = text.trim();
                if text.is_empty() {
                    return Err(format!("empty {key}").into());
                }
                fields.insert(key.into(), json!(text));
            }
        }
        let reply: Value = request
            .json(&patch)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if name == "set_bot_model" && args["task_id"].is_string() {
            let mut task = project_task(&reply["task"])?;
            task["active"] = (reply["task"]["threadId"] == reply["bot"]["threadId"]).into();
            return Ok(json!({"success":true,"botId":args["bot_id"],"task":task}));
        }
        let raw = &reply["bot"];
        let mut bot = self::fields(
            raw,
            &["id", "name", "title", "description", "modelSelection"],
        );
        let tasks = raw["tasks"].as_array().ok_or("invalid bot tasks")?;
        let mut projected = Vec::new();
        for task in tasks {
            let mut item = project_task(task)?;
            item["active"] = (task["threadId"] == raw["threadId"]).into();
            projected.push(item);
        }
        let busy = tasks.iter().any(|t| t["busy"] == true);
        bot["section"] = raw["section"].clone();
        bot["chiefOfStaff"] = (raw["chiefOfStaff"] == true).into();
        bot["unread"] = tasks.iter().any(|t| t["unread"] == true).into();
        bot["busy"] = busy.into();
        bot["activity"] = json!(if busy { "working" } else { "idle" });
        bot["waitingForTeammates"] = (raw["waitingForTeammates"] == true).into();
        bot["activeTaskId"] = raw["threadId"].clone();
        bot["tasks"] = projected.into();
        return Ok(json!({"success":true,"bot":bot}));
    }
    if matches!(name, "create_task" | "rename_task" | "switch_task") {
        let kind = args["target_type"].as_str().ok_or("missing target type")?;
        let resource = match kind {
            "bot" => "bots",
            "channel" => "groups",
            _ => return Err("unknown target type".into()),
        };
        let id = |key: &str| -> Result<&str, Error> {
            let value = args[key].as_str().unwrap_or_default().trim();
            if value.is_empty()
                || !value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            {
                return Err(format!("invalid {key}").into());
            }
            Ok(value)
        };
        let owner = id("target_id")?;
        let route = format!("http://127.0.0.1:{port}/api/{resource}/{owner}/tasks");
        let mut body = json!({});
        if let Some(title) = args["title"].as_str() {
            let title = title.trim();
            if title.is_empty() || title.encode_utf16().count() > 80 {
                return Err("title must contain 1 to 80 characters".into());
            }
            body["title"] = title.into();
        }
        let request = if name == "create_task" {
            client.post(route)
        } else if name == "switch_task" {
            client.post(format!("{route}/{}?messages=0", id("task_id")?))
        } else {
            client.patch(format!("{route}/{}", id("task_id")?))
        };
        let page: Value = request
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if name == "switch_task" {
            let raw = &page[if kind == "bot" { "bot" } else { "group" }];
            let mut target = fields(
                raw,
                &[
                    "id",
                    "name",
                    "title",
                    "description",
                    "section",
                    "chiefOfStaff",
                    "modelSelection",
                    "busy",
                    "waitingForTeammates",
                    "activity",
                    "unread",
                    "memberIds",
                    "bulletin",
                    "defaultResponder",
                    "working",
                    "busyBotId",
                ],
            );
            target["activeTaskId"] = raw["threadId"].clone();
            if kind == "channel" {
                target["directMessage"] = (raw["dm"] == true).into();
            }
            let mut tasks = Vec::new();
            for task in raw["tasks"].as_array().ok_or("invalid task list")? {
                let mut item = project_task(task)?;
                item["active"] = (task["threadId"] == raw["threadId"]).into();
                tasks.push(item);
            }
            target["tasks"] = tasks.into();
            return Ok(
                json!({"success":true,"targetType":kind,"targetId":owner,"taskId":id("task_id")?,"target":target}),
            );
        }
        let task = &page["task"];
        let mut result = project_task(task)?;
        if name == "create_task" {
            let target = if kind == "bot" { "bot" } else { "group" };
            result["active"] = (page[target]["threadId"]
                .as_str()
                .unwrap_or(result["taskId"].as_str().unwrap())
                == result["taskId"])
                .into();
        }
        return Ok(json!({"success":true,"targetType":kind,"targetId":owner,"task":result}));
    }
    if name == "search_messages" {
        let query = args["query"].as_str().unwrap_or_default().trim();
        if query.is_empty() || query.encode_utf16().count() > 500 {
            return Err("query must contain 1 to 500 characters".into());
        }
        let mut request = client
            .get(format!("http://127.0.0.1:{port}/api/search"))
            .query(&[
                ("q", query),
                ("limit", &args["limit"].as_u64().unwrap_or(40).to_string()),
            ]);
        if let Some(task) = args["task_id"].as_str() {
            let task = task.trim();
            if task.is_empty()
                || !task
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            {
                return Err("invalid task_id".into());
            }
            request = request.query(&[("threadId", task)]);
        }
        let page: Value = request.send().await?.error_for_status()?.json().await?;
        return Ok(json!({"hits":page["hits"].as_array().ok_or("invalid search results")?}));
    }
    if name == "list_available_models" {
        let catalog: Value = client
            .get(format!("http://127.0.0.1:{port}/api/instances"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let mut instances = Vec::new();
        for instance in catalog["instances"]
            .as_array()
            .ok_or("模型实例清单格式无效")?
        {
            let mut item = json!({"snapshot":{"state":instance["snapshot"]["state"]}});
            for key in [
                "instanceId",
                "driverKind",
                "displayName",
                "models",
                "capabilities",
                "access",
            ] {
                if let Some(value) = instance.get(key) {
                    item[key] = value.clone();
                }
            }
            instances.push(item);
        }
        return Ok(json!({"instances":instances}));
    }
    if matches!(
        name,
        "get_bot_messages"
            | "get_channel_messages"
            | "edit_bot_message"
            | "interrupt_conversation"
            | "wait_for_conversation"
            | "send_bot_message"
            | "send_channel_message"
    ) {
        let (kind, resource, id_key) = if matches!(
            name,
            "get_bot_messages" | "send_bot_message" | "edit_bot_message"
        ) {
            ("bot", "bots", "bot_id")
        } else {
            ("channel", "channels", "channel_id")
        };
        let waiting = name == "wait_for_conversation";
        let (kind, resource, id_key) = if waiting || name == "interrupt_conversation" {
            if args["target_type"] == "bot" {
                ("bot", "bots", "target_id")
            } else {
                ("channel", "channels", "target_id")
            }
        } else {
            (kind, resource, id_key)
        };
        let id = args[id_key].as_str().ok_or("missing owner ID")?;
        let fleet: Value = client
            .get(format!("http://127.0.0.1:{port}/api/mcp/fleet/{resource}"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let owner = fleet[resource]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["id"] == id))
            .ok_or("unknown conversation owner")?;
        let task = args
            .get("task_id")
            .unwrap_or(&owner["activeTaskId"])
            .as_str()
            .ok_or("invalid task")?;
        if !owner["tasks"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["taskId"] == task))
        {
            return Err("task does not belong to conversation owner".into());
        }
        if name == "interrupt_conversation" {
            client
                .post(format!(
                    "http://127.0.0.1:{port}/api/mcp/interrupt/{kind}/{id}/{task}"
                ))
                .send()
                .await?
                .error_for_status()?;
            return Ok(json!({"success":true,"targetType":kind,"targetId":id,"taskId":task}));
        }
        if name == "edit_bot_message" {
            let explicit = args.get("task_id").is_some();
            let busy = if explicit {
                owner["tasks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["taskId"] == task && t["busy"] == true)
            } else {
                owner["busy"] == true
            };
            if busy {
                return Err("Interrupt the task or let it finish before editing a message".into());
            }
            let message = args["message_id"].as_str().unwrap_or_default().trim();
            if message.is_empty()
                || !message
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            {
                return Err("invalid message_id".into());
            }
            let text = args["text"].as_str().unwrap_or_default().trim();
            if text.is_empty() {
                return Err("text is required".into());
            }
            let mut body = json!({"text":text});
            if explicit {
                body["threadId"] = task.into();
            }
            let receipt: Value = client
                .post(format!(
                    "http://127.0.0.1:{port}/api/bots/{id}/messages/{message}/edit"
                ))
                .json(&body)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            return Ok(json!({"success":true,"botId":id,"message":receipt["message"]}));
        }
        if matches!(name, "send_bot_message" | "send_channel_message") {
            let text = args["text"].as_str().unwrap_or_default().trim();
            if text.is_empty() || text.encode_utf16().count() > 100_000 {
                return Err("text must contain 1 to 100000 characters".into());
            }
            if kind == "bot" {
                let channels: Value = client
                    .get(format!("http://127.0.0.1:{port}/api/mcp/fleet/channels"))
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await?;
                for channel in channels["channels"]
                    .as_array()
                    .ok_or("invalid channel inventory")?
                {
                    if channel["busyBotId"] == id
                        || channel["tasks"]
                            .as_array()
                            .is_some_and(|tasks| tasks.iter().any(|t| t["busyBotId"] == id))
                    {
                        return Err(format!("Bot is working in channel {}", channel["id"]).into());
                    }
                }
            }
            let mut body = json!({"text":text,"threadId":task});
            if let Some(items) = args["mentions"].as_array() {
                let mut ids = Vec::new();
                for item in items {
                    let id = item.as_str().unwrap_or_default().trim();
                    if id.is_empty() {
                        return Err("invalid mention".into());
                    }
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                if ids.is_empty() {
                    return Err("empty mentions".into());
                }
                body["mentions"] = json!(ids);
            }
            let path = if kind == "bot" { "bots" } else { "groups" };
            if let Some(send_id) = args["send_id"].as_str() {
                body["sendId"] = send_id.trim().into();
            }
            let receipt: Value = client
                .post(format!("http://127.0.0.1:{port}/api/{path}/{id}/messages"))
                .json(&body)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let owner_key = if kind == "bot" { "botId" } else { "channelId" };
            let mut result = json!({"success":true,(owner_key):id,"taskId":task});
            if let Some(message_id) = receipt["message"]["id"].as_str() {
                result["messageId"] = message_id.into();
                if let Some(at) = receipt["message"].get("at") {
                    result["at"] = at.clone();
                }
            }
            if receipt["queued"] == true {
                result["queued"] = true.into();
                if let Some(queue_id) = receipt.get("queueId") {
                    result["queueId"] = queue_id.clone();
                }
            }
            if receipt["steered"] == true {
                result["steered"] = true.into();
            }
            return Ok(result);
        }
        let outcome = if waiting {
            Some(
                wait::job(
                    client,
                    &format!("http://127.0.0.1:{port}/api/threads/{task}/job"),
                    args,
                )
                .await?,
            )
        } else {
            None
        };
        let limit = args["limit"]
            .as_u64()
            .filter(|n| *n > 0)
            .unwrap_or(if waiting { 10 } else { 30 })
            .min(200);
        let page: Value = client
            .get(format!(
                "http://127.0.0.1:{port}/api/threads/{task}/messages?limit={limit}"
            ))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let messages: Vec<_> = page["messages"]
            .as_array()
            .ok_or("invalid message page")?
            .iter()
            .map(project_message)
            .collect();
        if let Some((job, expired)) = outcome {
            let status = wait::status(
                &job,
                expired,
                page["messages"].as_array().ok_or("invalid messages")?,
            );
            let state = match status {
                "needs-user" => "needs-input",
                "timed-out" => "timed-out",
                "failed" | "stalled"
                    if matches!(job["state"].as_str(), Some("idle" | "completed")) =>
                {
                    status
                }
                _ => job["state"].as_str().ok_or("invalid job state")?,
            };
            let latest: Value = client
                .get(format!("http://127.0.0.1:{port}/api/mcp/fleet/{resource}"))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let target = latest[resource]
                .as_array()
                .and_then(|rows| rows.iter().find(|v| v["id"] == id))
                .unwrap_or(owner);
            return Ok(
                json!({"status":status,"state":state,"targetType":kind,"targetId":id,"taskId":task,"target":target,"messages":messages,"hasMore":page["hasMore"],"job":job}),
            );
        }
        return Ok(
            json!({(kind):owner,"taskId":task,"messages":messages,"hasMore":page["hasMore"]}),
        );
    }
    if matches!(name, "list_bots" | "list_channels") {
        let resource = if name == "list_channels" {
            "channels"
        } else {
            "bots"
        };
        return Ok(client
            .get(format!("http://127.0.0.1:{port}/api/mcp/fleet/{resource}"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?);
    }
    Ok(
        json!({"status":"connected","endpoint":format!("http://127.0.0.1:{port}"),"app":"nexmind","packaged":status["static"]==true}),
    )
}

async fn dispatch(request: Value, client: &reqwest::Client) -> Option<Value> {
    if !request.is_object()
        || request["jsonrpc"] != "2.0"
        || request
            .get("id")
            .is_some_and(|v| !v.is_number() && !v.is_string())
    {
        return Some(
            json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Invalid Request"}}),
        );
    }
    let id = request.get("id")?.clone();
    let error =
        |code, message| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}});
    if request["jsonrpc"] != "2.0" || !request["method"].is_string() {
        return Some(error(-32600, "Invalid Request"));
    }
    let params = &request["params"];
    let result = match request["method"].as_str()? {
        "initialize" => {
            if !params["protocolVersion"].is_string()
                || !params["capabilities"].is_object()
                || !params["clientInfo"]["name"].is_string()
                || !params["clientInfo"]["version"].is_string()
            {
                return Some(error(
                    -32602,
                    "protocolVersion, capabilities and clientInfo name/version are required",
                ));
            }
            let version = match params["protocolVersion"].as_str() {
                Some(v @ ("2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25")) => v,
                _ => "2025-11-25",
            };
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"nexmind","version":env!("CARGO_PKG_VERSION")}})
        }
        "notifications/initialized" => return None,
        "ping" => json!({}),
        "tools/list" => {
            let mut tools = Vec::from([("get_system_health","Read the running NexMind service identity and health."),
                ("list_channels","List channels with their members, tasks and running responders."),
                ("list_available_models","List configured model instances and capabilities without executable paths."),
                ("list_bots","List bots with their active task and current activity without reading transcripts.")].map(|(name,description)|
                json!({"name":name,"description":description,"annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false},
                    "inputSchema":{"type":"object","properties":{},"additionalProperties":false}})));
            for (name, key) in [
                ("get_bot_messages", "bot_id"),
                ("get_channel_messages", "channel_id"),
            ] {
                tools.push(json!({"name":name,"description":"Read messages from the active or specified task.","annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false},"inputSchema":{"type":"object","properties":{(key):{"type":"string"},"task_id":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":200}},"required":[key],"additionalProperties":false}}));
            }
            tools.push(json!({"name":"search_messages","description":"Search local transcripts, optionally within one task.","annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"query":{"type":"string"},"task_id":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":100}},"required":["query"],"additionalProperties":false}}));
            tools.push(json!({"name":"rename_task","description":"Rename an existing bot or channel task.","annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"target_type":{"type":"string","enum":["bot","channel"]},"target_id":{"type":"string"},"task_id":{"type":"string"},"title":{"type":"string"}},"required":["target_type","target_id","task_id","title"],"additionalProperties":false}}));
            tools.push(json!({"name":"create_task","description":"Create and activate a task for a bot or channel.","annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"target_type":{"type":"string","enum":["bot","channel"]},"target_id":{"type":"string"},"title":{"type":"string"}},"required":["target_type","target_id"],"additionalProperties":false}}));
            tools.push(json!({"name":"switch_task","description":"Select an existing bot or channel task.","annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"target_type":{"type":"string","enum":["bot","channel"]},"target_id":{"type":"string"},"task_id":{"type":"string"}},"required":["target_type","target_id","task_id"],"additionalProperties":false}}));
            tools.push(json!({"name":"wait_for_conversation","description":"Wait for a conversation or its dependent jobs to settle.","annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"target_type":{"type":"string","enum":["bot","channel"]},"target_id":{"type":"string"},"task_id":{"type":"string"},"scope":{"type":"string","enum":["job","turn"]},"timeout_seconds":{"type":"integer","minimum":1,"maximum":120},"since_ms":{"type":"integer","minimum":0},"after_version":{"type":"string"}},"required":["target_type","target_id"],"additionalProperties":false}}));
            tools.push(json!({"name":"update_bot_profile","description":"Update bot name, title, description or sidebar section.","annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"bot_id":{"type":"string"},"name":{"type":"string"},"title":{"type":"string"},"description":{"type":"string"},"section":{"type":["string","null"]}},"required":["bot_id"],"additionalProperties":false}}));
            tools.push(json!({"name":"send_bot_message","description":"Send to an owned task without changing the selected task. The bot may use external tools.","annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":false,"openWorldHint":true},"inputSchema":{"type":"object","properties":{"bot_id":{"type":"string"},"task_id":{"type":"string"},"text":{"type":"string"},"send_id":{"type":"string"}},"required":["bot_id","text"],"additionalProperties":false}}));
            tools.push(json!({"name":"send_channel_message","description":"Send to an owned channel task, optionally disambiguating mentioned members.","annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":false,"openWorldHint":true},"inputSchema":{"type":"object","properties":{"channel_id":{"type":"string"},"task_id":{"type":"string"},"text":{"type":"string"},"send_id":{"type":"string"},"mentions":{"type":"array","items":{"type":"string"},"maxItems":20}},"required":["channel_id","text"],"additionalProperties":false}}));
            tools.push(json!({"name":"edit_bot_message","description":"Edit a user message and generate a reply on a new branch.","annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"bot_id":{"type":"string"},"message_id":{"type":"string"},"task_id":{"type":"string"},"text":{"type":"string"}},"required":["bot_id","message_id","text"],"additionalProperties":false}}));
            tools.push(json!({"name":"interrupt_conversation","description":"Interrupt a single bot or channel task.","annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"target_type":{"type":"string","enum":["bot","channel"]},"target_id":{"type":"string"},"task_id":{"type":"string"}},"required":["target_type","target_id"],"additionalProperties":false}}));
            tools.push(json!({"name":"set_bot_model","description":"Change the model of an idle bot or a selected task.","annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"bot_id":{"type":"string"},"task_id":{"type":"string"},"instance_id":{"type":"string"},"model":{"type":"string"},"effort":{"type":"string"}},"required":["bot_id","instance_id","model"],"additionalProperties":false}}));
            tools.push(json!({"name":"create_bot","description":"Create a bot with a name, profile and optional sidebar section.","annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"name":{"type":"string","minLength":1,"maxLength":100},"title":{"type":"string","maxLength":200},"description":{"type":"string","maxLength":4000},"section":{"type":"string","minLength":1,"maxLength":60},"model":{"type":"string"},"instance_id":{"type":"string"},"effort":{"type":"string"}},"required":["name"],"additionalProperties":false}}));
            let simple = |kind: &str| json!({"type":"object","properties":{"kind":{"const":kind}},"required":["kind"],"additionalProperties":false});
            tools.push(json!({"name":"create_channel","description":"Create a channel from existing bots.","annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"name":{"type":"string"},"member_ids":{"type":"array","items":{"type":"string"},"minItems":1,"uniqueItems":true},"section":{"type":"string"},"bulletin":{"type":"string"},"default_responder":{"oneOf":[simple("everyone"),simple("mentions"),{"type":"object","properties":{"kind":{"const":"member"},"bot_id":{"type":"string"}},"required":["kind","bot_id"],"additionalProperties":false}]}},"required":["name","member_ids"],"additionalProperties":false}}));
            tools.push(json!({"name":"update_channel","description":"Update selected channel settings.","annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"channel_id":{"type":"string"},"name":{"type":"string"},"member_ids":{"type":"array","items":{"type":"string"},"minItems":1,"uniqueItems":true},"section":{"type":["string","null"]},"bulletin":{"type":"string"},"default_responder":{"oneOf":[simple("everyone"),simple("mentions"),{"type":"object","properties":{"kind":{"const":"member"},"bot_id":{"type":"string"}},"required":["kind","bot_id"],"additionalProperties":false}]}},"required":["channel_id"],"additionalProperties":false}}));
            json!({"tools":tools})
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            if matches!(name, "create_channel" | "update_channel") {
                let a = &params["arguments"];
                if (name == "create_channel"
                    && (!a["name"].is_string()
                        || !a["member_ids"].is_array()
                        || a.get("channel_id").is_some()))
                    || (name == "update_channel"
                        && (!a["channel_id"].is_string()
                            || a.as_object().is_none_or(|o| o.len() < 2)))
                    || !a.as_object().is_some_and(|m| {
                        m.keys().all(|k| {
                            matches!(
                                k.as_str(),
                                "name"
                                    | "channel_id"
                                    | "member_ids"
                                    | "section"
                                    | "bulletin"
                                    | "default_responder"
                            )
                        })
                    })
                    || a.get("default_responder").is_some_and(|r| {
                        !r.as_object()
                            .is_some_and(|o| o.len() == if r["kind"] == "member" { 2 } else { 1 })
                    })
                {
                    return Some(error(-32602, "Invalid arguments"));
                }
            } else if name == "interrupt_conversation" {
                let args = &params["arguments"];
                if !matches!(args["target_type"].as_str(), Some("bot" | "channel"))
                    || !args["target_id"].is_string()
                    || !args.as_object().is_some_and(|m| {
                        m.iter().all(|(k, v)| {
                            matches!(k.as_str(), "target_type" | "target_id" | "task_id")
                                && v.is_string()
                        })
                    })
                {
                    return Some(error(-32602, "Invalid arguments"));
                }
            } else if name == "edit_bot_message" {
                let args = &params["arguments"];
                if !["bot_id", "message_id", "text"]
                    .iter()
                    .all(|k| args[*k].is_string())
                    || !args.as_object().is_some_and(|m| {
                        m.iter().all(|(k, v)| {
                            matches!(k.as_str(), "bot_id" | "task_id" | "message_id" | "text")
                                && v.is_string()
                        })
                    })
                {
                    return Some(error(-32602, "Invalid arguments"));
                }
            } else if matches!(name, "send_bot_message" | "send_channel_message") {
                let args = &params["arguments"];
                let key = if name == "send_bot_message" {
                    "bot_id"
                } else {
                    "channel_id"
                };
                if !args[key].is_string()
                    || !args["text"].is_string()
                    || !args.as_object().is_some_and(|m| {
                        m.iter().all(|(k, v)| {
                            ((k == key || matches!(k.as_str(), "text" | "task_id" | "send_id"))
                                && v.is_string())
                                || (key == "channel_id"
                                    && k == "mentions"
                                    && v.as_array().is_some_and(|a| {
                                        a.len() <= 20 && a.iter().all(Value::is_string)
                                    }))
                        })
                    })
                {
                    return Some(error(-32602, "Invalid arguments"));
                }
            } else if name == "set_bot_model" {
                let a = &params["arguments"];
                if !["bot_id", "instance_id", "model"]
                    .iter()
                    .all(|k| a[*k].is_string())
                    || !a.as_object().is_some_and(|o| {
                        o.iter().all(|(k, v)| {
                            matches!(
                                k.as_str(),
                                "bot_id" | "task_id" | "instance_id" | "model" | "effort"
                            ) && v.is_string()
                        })
                    })
                {
                    return Some(error(-32602, "Invalid arguments"));
                }
            } else if name == "create_bot" {
                let a = &params["arguments"];
                if !a["name"].is_string()
                    || !a.as_object().is_some_and(|fields| {
                        fields.iter().all(|(k, v)| {
                            matches!(
                                k.as_str(),
                                "name"
                                    | "title"
                                    | "description"
                                    | "section"
                                    | "instance_id"
                                    | "model"
                                    | "effort"
                            ) && v.is_string()
                        })
                    })
                {
                    return Some(error(-32602, "Invalid arguments"));
                }
            } else if name == "update_bot_profile" {
                let a = &params["arguments"];
                if !a["bot_id"].is_string()
                    || !a.as_object().is_some_and(|o| {
                        o.iter().all(|(k, v)| match k.as_str() {
                            "bot_id" | "name" | "description" | "title" => v.is_string(),
                            "section" => v.is_null() || v.is_string(),
                            _ => false,
                        })
                    })
                {
                    return Some(error(-32602, "Invalid arguments"));
                }
            } else if name == "wait_for_conversation" {
                let args = &params["arguments"];
                if !args["target_id"].is_string()
                    || !matches!(args["target_type"].as_str(), Some("bot" | "channel"))
                    || !args.as_object().is_some_and(|o| {
                        o.iter().all(|(k, v)| match k.as_str() {
                            "target_id" | "target_type" | "task_id" | "after_version" => {
                                v.as_str().is_some_and(|s| !s.trim().is_empty())
                            }
                            "scope" => matches!(v.as_str(), Some("job" | "turn")),
                            "timeout_seconds" => v.as_u64().is_some_and(|n| (1..=120).contains(&n)),
                            "since_ms" => v.is_u64(),
                            _ => false,
                        })
                    })
                {
                    return Some(error(-32602, "Invalid arguments"));
                }
            } else if name == "create_task" {
                let args = &params["arguments"];
                if !matches!(args["target_type"].as_str(), Some("bot" | "channel"))
                    || !args["target_id"].is_string()
                    || !args.as_object().is_some_and(|obj| {
                        obj.iter().all(|(k, v)| {
                            matches!(k.as_str(), "target_type" | "target_id" | "title")
                                && v.is_string()
                        })
                    })
                {
                    return Some(error(-32602, "Invalid arguments"));
                }
            } else if matches!(name, "rename_task" | "switch_task") {
                let required: &[&str] = if name == "switch_task" {
                    &["target_type", "target_id", "task_id"]
                } else {
                    &["target_type", "target_id", "task_id", "title"]
                };
                let args = &params["arguments"];
                if !args.as_object().is_some_and(|obj| {
                    obj.len() == required.len() && required.iter().all(|k| args[*k].is_string())
                }) || !matches!(args["target_type"].as_str(), Some("bot" | "channel"))
                {
                    return Some(error(-32602, "Invalid arguments"));
                }
            } else if matches!(
                name,
                "get_bot_messages" | "get_channel_messages" | "search_messages"
            ) {
                let (key, maximum) = match name {
                    "search_messages" => ("query", 100),
                    "get_bot_messages" => ("bot_id", 200),
                    _ => ("channel_id", 200),
                };
                let args = &params["arguments"];
                if !args[key].is_string()
                    || !args.as_object().is_some_and(|map| {
                        map.iter().all(|(k, v)| {
                            (k == key || k == "task_id") && v.is_string()
                                || k == "limit"
                                    && v.as_u64().is_some_and(|n| (1..=maximum).contains(&n))
                        })
                    })
                {
                    return Some(error(-32602, "Invalid arguments"));
                }
            } else if !matches!(
                name,
                "get_system_health" | "list_bots" | "list_channels" | "list_available_models"
            ) || params
                .get("arguments")
                .is_some_and(|v| !v.as_object().is_some_and(|a| a.is_empty()))
            {
                return Some(error(-32602, "Unknown tool or invalid arguments"));
            }
            match call_tool(client, name, &params["arguments"]).await {
                Ok(value) => {
                    json!({"content":[{"type":"text","text":value.to_string()}],"structuredContent":value,"isError":false})
                }
                Err(e) => json!({"content":[{"type":"text","text":e.to_string()}],"isError":true}),
            }
        }
        _ => return Some(error(-32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

pub(super) async fn serve() -> Result<(), Error> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()?;
    use futures_util::{
        StreamExt,
        future::{AbortHandle, Abortable},
        stream::FuturesUnordered,
    };
    let (sender, mut input) = tokio::sync::mpsc::channel(1);
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        loop {
            let mut line = Vec::new();
            let frame = match stdin
                .by_ref()
                .take(1024 * 1024 + 1)
                .read_until(b'\n', &mut line)
            {
                Ok(0) => break,
                Ok(_) if line.len() > 1024 * 1024 => Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "MCP request exceeds 1 MiB",
                )),
                Ok(_) => Ok(line),
                Err(err) => Err(err),
            };
            let failed = frame.is_err();
            if sender.blocking_send(frame).is_err() || failed {
                break;
            }
        }
    });
    let mut active = std::collections::HashMap::<String, AbortHandle>::new();
    let mut pending = FuturesUnordered::new();
    let mut output = std::io::stdout().lock();
    let mut closed = false;
    loop {
        let response = tokio::select! {
            Some((key,response))=pending.next(), if !pending.is_empty()=>{
                active.remove(&key);
                response
            }
            line=input.recv(), if !closed=>{
                let Some(line)=line else {
                    closed=true;
                    for handle in active.values(){handle.abort();}
                    if pending.is_empty(){return Ok(());}
                    continue;
                };
                let line=line?;
                if line.iter().all(u8::is_ascii_whitespace){continue;}
                match serde_json::from_slice::<Value>(&line) {
                    Ok(req) if req["method"]=="notifications/cancelled" && req["jsonrpc"]=="2.0"=>{
                        if let Some(handle)=active.get(&req["params"]["requestId"].to_string()){handle.abort();}
                        None
                    }
                    Ok(req) if req["method"]=="tools/call" && req.get("id").is_some()=>{
                        let id=req["id"].clone();
                        let key=id.to_string();
                        if active.contains_key(&key) || active.len()>=128 {
                            Some(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32600,"message":"Duplicate ID or too many active requests"}}))
                        } else {
                            let (handle,registration)=AbortHandle::new_pair();
                            active.insert(key.clone(),handle);
                            let client=&client;
                            pending.push(async move {
                                let response=Abortable::new(dispatch(req,client),registration).await.unwrap_or_else(|_|Some(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32800,"message":"Request cancelled"}})));
                                (key,response)
                            });
                            None
                        }
                    }
                    Ok(req)=>dispatch(req,&client).await,
                    Err(_)=>Some(json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}})),
                }
            }
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut output, &response)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
        if closed && pending.is_empty() {
            return Ok(());
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_projection_preserves_card_state_and_omits_private_payloads() {
        let message = json!({"id":"example","kind":"screen","png":"pixels","secret":{"label":"token","provided":true,"value":"private"},"tool":{"name":"read","terminal":true,"arguments":"private"},"card":{"title":"Choose","answered":true,"internal":"private"}});
        assert_eq!(
            project_message(&message),
            json!({"id":"example","kind":"screen","hasImage":true,"secret":{"label":"token","provided":true},"tool":{"name":"read","terminal":true},"card":{"title":"Choose","answered":true}})
        );
    }

    #[tokio::test]
    async fn model_inventory_is_read_only_and_rejects_refresh() {
        let client = reqwest::Client::new();
        let list = dispatch(
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
            &client,
        )
        .await
        .unwrap();
        let tool = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "list_available_models")
            .unwrap();
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        let rejected = dispatch(
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"list_available_models","arguments":{"fresh":true}}}),
            &client,
        )
        .await
        .unwrap();
        assert_eq!(rejected["error"]["code"], -32602);
    }
}
