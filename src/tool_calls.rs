use crate::{Workspace, ollama::ReplyError, person_messages::ToolRun};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) fn schema() -> Value {
    let mut schemas = vec![
        json!({"type":"function","function":{"name":"ask_user","description":"Ask the person to decide. Group related questions and wait for their answers.","parameters":{"type":"object","required":["questions"],"properties":{"questions":{"type":"array","minItems":1,"maxItems":6,"items":{"type":"object","required":["question"],"properties":{"question":{"type":"string"},"header":{"type":"string"},"multiSelect":{"type":"boolean"},"options":{"type":"array","maxItems":12,"items":{"type":"object","required":["label"],"properties":{"label":{"type":"string"},"description":{"type":"string"}}}}}}}}}}}),
        json!({"type":"function","function":{"name":"message_person","description":"Deliver a useful update to the local workspace owner's inbox. A response from the person returns to this conversation. Use only when a separate inbox message is useful.","parameters":{"type":"object","required":["message"],"properties":{"message":{"type":"string","minLength":1,"maxLength":2000},"to":{"type":"string","maxLength":254,"description":"Optional local person's name. This tool cannot contact bots or external people."}}}}}),
        json!({"type":"function","function":{"name":"skill_read","description":"Read an enabled skill belonging to the current bot.","parameters":{"type":"object","required":["name"],"properties":{"name":{"type":"string"}}}}}),
        json!({"type":"function","function":{"name":"read_file","description":"Read a conversation attachment up to 10 MiB using its exact attachment path. Use utf8 for text or base64 for binary data.","parameters":{"type":"object","required":["path"],"properties":{"path":{"type":"string"},"encoding":{"type":"string","enum":["utf8","base64"]}}}}}),
        json!({"type":"function","function":{"name":"attach_file","description":"Send a file from your bot workspace or an existing attachment from this conversation.","parameters":{"type":"object","required":["path"],"properties":{"path":{"type":"string"},"name":{"type":"string","description":"Optional display filename"}}}}}),
        json!({"type":"function","function":{"name":"share","description":"Export the current bot as a template, or its department if the bot is Chief of Staff. Use publish for its latest draft only when the person requests publication.","parameters":{"type":"object","additionalProperties":false,"properties":{"action":{"type":"string","enum":["export","publish"]},"department":{"type":"boolean"}},"required":["action"]}}}),
        crate::check_backs::schema(),
        crate::memory_update::tool(),
        crate::memory_recall::tool(),
        crate::thread_recall::read_tool(),
        crate::routines::trigger_info_schema(),
        crate::routines::trigger_schema(),
    ];
    schemas.extend(crate::peer_tasks::schemas());
    schemas.extend(crate::mcp::schemas());
    schemas.extend(crate::thread_tools::schemas());
    Value::Array(schemas)
}

#[derive(Default, Debug)]
pub(crate) struct Calls(BTreeMap<u64, Call>);
#[derive(Default, Debug)]
struct Call {
    id: String,
    name: String,
    args: String,
}

fn append(target: &mut String, fragment: &Value, limit: usize) -> Result<(), ReplyError> {
    if !fragment.is_null() {
        let part = fragment.as_str().ok_or("模型工具片段格式错误")?;
        if target.len() + part.len() > limit {
            return Err("模型工具调用超过大小限制".into());
        }
        target.push_str(part);
    }
    Ok(())
}
impl Calls {
    pub fn collect(&mut self, delta: &Value) -> Result<(), ReplyError> {
        let entries = delta.as_array().ok_or("模型工具调用格式错误")?;
        for d in entries {
            let index = d["index"]
                .as_u64()
                .filter(|v| *v < 16)
                .ok_or("模型工具编号超出范围")?;
            let call = self.0.entry(index).or_default();
            append(&mut call.id, &d["id"], 512)?;
            append(&mut call.name, &d["function"]["name"], 256)?;
            append(&mut call.args, &d["function"]["arguments"], 16 * 1024)?;
        }
        Ok(())
    }
    pub fn empty(&self) -> bool {
        self.0.is_empty()
    }
    pub async fn respond(
        self,
        run: &ToolRun,
        messages: &mut Vec<Value>,
        prefix: String,
    ) -> Result<(), ReplyError> {
        if self
            .0
            .values()
            .any(|c| c.id.is_empty() || c.name.is_empty())
        {
            return Err("模型工具调用缺少编号或名称".into());
        }
        let instructions:Vec<_>=self.0.values().map(|c|json!({"id":c.id,"type":"function","function":{"name":c.name,"arguments":c.args}})).collect();
        messages.push(json!({"role":"assistant","content":if prefix.is_empty(){Value::Null}else{json!(prefix)},"tool_calls":instructions}));
        for call in self.0.into_values() {
            let args = serde_json::from_str::<Value>(&call.args).ok();
            let id = call.id.clone();
            let name = call.name;
            let run = run.clone();
            if name == "ask_user" {
                let args = args.unwrap_or(Value::Null);
                let result = if crate::questions::parse_ask_questions(&args).is_empty() {
                    "Invalid ask_user arguments. Supply one to six questions with question text."
                        .to_owned()
                } else {
                    wait_for_person(run, id, args).await?
                };
                messages.push(json!({"role":"tool","tool_call_id":call.id,"content":result}));
                continue;
            }
            if name == "mcp_call_tool" {
                let result = crate::mcp::call(run, id, args.unwrap_or(Value::Null)).await?;
                messages.push(json!({"role":"tool","tool_call_id":call.id,"content":result}));
                continue;
            }
            let result = tokio::task::spawn_blocking(move || -> rusqlite::Result<String> {
                let db = rusqlite::Connection::open_with_flags(
                    run.path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
                )?;
                db.pragma_update(None, "foreign_keys", true)?;
                let mut workspace = Workspace(db);
                match (name.as_str(), args) {
                    ("share", Some(a)) => workspace.share_bot_turn(run.run, &id, &a),
                    ("read_file", Some(a)) if a["path"].is_string() => workspace.read_attachment(
                        run.run,
                        a["path"].as_str().unwrap(),
                        a.get("encoding")
                            .map_or("utf8", |v| v.as_str().unwrap_or("")),
                    ),
                    ("attach_file", Some(a))
                        if a["path"].is_string() && a.get("name").is_none_or(Value::is_string) =>
                    {
                        workspace.attach_sent_file(
                            run.run,
                            &id,
                            a["path"].as_str().unwrap(),
                            a["name"].as_str(),
                        )
                    }
                    ("coordinate_bots" | "list_bots", Some(a)) => {
                        workspace.coordinate(run.run, &id, &name, a)
                    }
                    ("check_back", Some(a)) => workspace.check_back(
                        run.run,
                        &id,
                        &a,
                        chrono::Utc::now().timestamp_millis(),
                    ),
                    ("trigger" | "create_trigger", Some(a)) => {
                        workspace.create_trigger(run.run, &id, &name, &a)
                    }
                    ("trigger_info" | "list_triggers", Some(a)) => {
                        workspace.trigger_info(run.run, &a)
                    }
                    (
                        "list_threads" | "rename_thread" | "set_main_thread" | "close_thread",
                        Some(a),
                    ) if a.is_object() => workspace.organize_thread(run.run, &id, &name, &a),
                    ("session_read", Some(args)) if args["thread_id"].is_string() => {
                        workspace.recall_threads(run.run, args)
                    }
                    ("mcp_list_tools", Some(a)) if a.is_object() => {
                        workspace.list_run_mcp(run.run, &a)
                    }
                    ("skill_read", Some(a)) if a["name"].is_string() => {
                        workspace.read_run_skill(run.run, a["name"].as_str().unwrap())
                    }
                    ("session_search", Some(args)) => workspace.recall_memory(run.run, args),
                    ("memory_update", Some(args)) => workspace.model_memory(run.run, &id, args),
                    ("message_person", Some(a))
                        if a["message"].is_string()
                            && (a.get("to").is_none() || a["to"].is_string()) =>
                    {
                        workspace.deliver_to_person(
                            run.run,
                            &id,
                            a["to"].as_str().unwrap_or(""),
                            a["message"].as_str().unwrap(),
                        )
                    }
                    _ => Ok("Invalid tool name or arguments. Check the tool definition.".into()),
                }
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            messages.push(json!({"role":"tool","tool_call_id":call.id,"content":result}));
        }
        Ok(())
    }
}

async fn wait_for_person(run: ToolRun, id: String, args: Value) -> Result<String, ReplyError> {
    let job = run.run;
    let path = run.path;
    let (db, request) = tokio::task::spawn_blocking(move || -> rusqlite::Result<_> {
        let db = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        )?;
        db.pragma_update(None, "foreign_keys", true)?;
        let mut workspace = Workspace(db);
        let request = workspace.open_run_question(job, &id, &args)?;
        Ok((workspace.0, request))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let mut state = (db, request);
    loop {
        let (next,answer)=tokio::task::spawn_blocking(move || -> rusqlite::Result<_>{
            crate::questions::receive_typed_answer(&mut state.0,job,&state.1)?;
            let answer:Option<String>=state.0.query_row("SELECT coalesce(d.answer,r.answer) FROM provider_questions p JOIN job_runs j ON j.id=p.run LEFT JOIN dm_questions d ON d.message=p.dm LEFT JOIN room_questions r ON r.message=p.room WHERE p.run=? AND coalesce(d.request,r.request)=? AND j.finished IS NULL AND NOT EXISTS(SELECT 1 FROM run_stops s WHERE s.run=j.id)",rusqlite::params![job,state.1],|r|r.get(0))?;
            Ok((state,answer))
        }).await.map_err(|e|e.to_string())?.map_err(|e|e.to_string())?;
        if let Some(answer) = answer {
            return Ok(answer);
        }
        state = next;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history::Thread, jobs::End, room::Turn};

    #[tokio::test]
    async fn ask_user_returns_the_persons_answer_on_the_original_call() -> crate::jobs::JobResult<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("asks.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let thread = Thread::Bot(bot);
        let turn = db.start_turn(thread, Turn::single(bot))?;
        let run = turn.tools(Some(path)).unwrap();
        let mut calls = Calls::default();
        calls.collect(&json!([{"index":0,"id":"ask-1","function":{"name":"ask_user","arguments":json!({"questions":[{"question":"Which day?","options":["Mon","Tue"]}]}).to_string()}}])).unwrap();
        let pending = tokio::spawn(async move {
            let mut messages = Vec::new();
            calls
                .respond(&run, &mut messages, String::new())
                .await
                .unwrap();
            messages
        });
        let ask = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if let Some(ask) = db.inbox_asks().unwrap().pop() {
                    break ask;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await?;
        let answer = "The user answered your questions.\n\nQ: Which day?\nA: Tue";
        assert_eq!(
            db.answer_question(thread, &ask.request, answer)?["queued"],
            false
        );
        let messages = tokio::time::timeout(std::time::Duration::from_secs(5), pending).await??;
        assert_eq!(
            messages.last().unwrap(),
            &json!({"role":"tool","tool_call_id":"ask-1","content":answer})
        );
        db.end_turn(turn, None, End::Completed, "Tuesday confirmed")?;
        let page = db.history(thread, None)?;
        let texts: Vec<_> = page.messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["Which day?", answer, "Tuesday confirmed"]);
        Ok(())
    }
}
