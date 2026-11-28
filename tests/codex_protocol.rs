use nexmind::{Workspace, codex, history::Thread, jobs::End, ollama::ReplyEvent, room::Turn};
use serde_json::{Value, json};
use std::{
    env,
    io::{self, BufRead, Write},
    path::Path,
    time::Duration,
};
type Error = Box<dyn std::error::Error + Send + Sync>;

fn frame(value: Value) -> io::Result<()> {
    let out = io::stdout();
    let mut out = out.lock();
    serde_json::to_writer(&mut out, &value)?;
    out.write_all(b"\n")?;
    out.flush()
}

fn simulate() -> Result<(), Error> {
    let mut lines = io::stdin().lock().lines();
    while let Some(line) = lines.next() {
        let request: Value = serde_json::from_str(&line?)?;
        let method = request["method"].as_str().unwrap_or("");
        let p = &request["params"];
        if Path::new("verify-ask").exists()
            && matches!(method, "thread/start" | "thread/resume" | "turn/start")
        {
            let restricted = env::args().any(|arg| arg == "features.shell_tool=false");
            if method == "thread/resume" || !restricted {
                assert!(p.get("environments").is_none());
            } else {
                assert_eq!(p["environments"], json!([]));
            }
            assert_eq!(p["approvalPolicy"], "on-request");
            assert_eq!(p["approvalsReviewer"], "user");
            if method == "turn/start" {
                assert_eq!(p["sandboxPolicy"], json!({"type":"readOnly"}));
            } else {
                assert_eq!(p["sandbox"], "workspace-write");
            }
        }
        if method == "thread/start" && Path::new("verify-ask").exists() {
            for (action, result) in [
                (
                    "item/commandExecution/requestApproval",
                    json!({"decision":"decline"}),
                ),
                (
                    "item/fileChange/requestApproval",
                    json!({"decision":"decline"}),
                ),
                ("execCommandApproval", json!({"decision":"denied"})),
                ("applyPatchApproval", json!({"decision":"denied"})),
                (
                    "item/permissions/requestApproval",
                    json!({"permissions":{},"scope":"turn"}),
                ),
                ("mcpServer/elicitation/request", json!({"action":"decline"})),
            ] {
                frame(json!({"id":"pending","method":action,"params":{}}))?;
                let response: Value =
                    serde_json::from_str(&lines.next().ok_or("missing denial")??)?;
                assert_eq!(response, json!({"id":"pending","result":result}));
            }
        }
        let result = match method {
            "initialize" => json!({}),
            "initialized" => continue,
            "account/read" if Path::new("quick-route").exists() => {
                json!({"account":{"type":"apiKey"}})
            }
            "model/list" if Path::new("quick-route").exists() => {
                json!({"data":[{"model":"example"},{"model":"example-mini","displayName":"Example Mini"}]})
            }
            "turn/start" if Path::new("quick-route").exists() => {
                use std::io::Write;
                let mut log = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open("chosen")?;
                writeln!(log, "{}", p["model"].as_str().unwrap_or("example"))?;
                if p["model"] == "example-mini" && Path::new("reject-quick").exists() {
                    assert!(p.get("effort").is_none());
                    frame(
                        json!({"id":request["id"],"error":{"message":"unknown model example-mini"}}),
                    )?;
                } else {
                    frame(json!({"id":request["id"],"result":{"turn":{"id":"retried"}}}))?;
                    frame(
                        json!({"method":"item/agentMessage/delta","params":{"threadId":"native-one","turnId":"retried","itemId":"answer","delta":"Ready"}}),
                    )?;
                    frame(
                        json!({"method":"turn/completed","params":{"threadId":"native-one","turn":{"id":"retried","status":"completed"}}}),
                    )?;
                }
                continue;
            }
            "account/read" => json!({"account":{"type":"chatgpt"},"requiresOpenaiAuth":true}),
            "model/list" if p["cursor"].is_null() => {
                json!({"data":[{"model":"example"}],"nextCursor":"page2"})
            }
            "model/list" => json!({"data":[{"model":"second"}],"nextCursor":null}),
            "thread/start" => json!({"thread":{"id":"native-one"},"sandbox":{"type":"readOnly"}}),
            "thread/resume" => {
                assert_eq!(p["threadId"], "native-one");
                std::fs::write("resumed", "yes")?;
                json!({"thread":{"id":"native-one"},"sandbox":{"type":"readOnly"}})
            }
            "turn/start" => {
                let event = |thread: &str, method: &str, extra: Value| {
                    let mut fields = json!({"threadId":thread,"turnId":"turn1","itemId":"item1"});
                    fields
                        .as_object_mut()
                        .unwrap()
                        .extend(extra.as_object().unwrap().clone());
                    json!({"method":method,"params":fields})
                };
                frame(event(
                    "foreign",
                    "item/agentMessage/delta",
                    json!({"delta":"foreign"}),
                ))?;
                frame(event(
                    "native-one",
                    "item/agentMessage/delta",
                    json!({"delta":"A"}),
                ))?;
                if p["input"][0]["text"] == "interrupt" && Path::new("verify-ask").exists() {
                    assert_eq!(p["environments"], json!([]));
                    frame(
                        json!({"id":"unexpected-command","method":"item/commandExecution/requestApproval","params":{"threadId":"native-one","turnId":"turn1","command":"echo demo"}}),
                    )?;
                }
                if p["input"][0]["text"] == "first" && Path::new("verify-ask").exists() {
                    frame(
                        json!({"id":501,"method":"item/commandExecution/requestApproval","params":{"threadId":"native-one","turnId":"turn1","command":"echo demo"}}),
                    )?;
                }
                frame(json!({"id":request["id"],"result":{"turn":{"id":"turn1"}}}))?;
                if p["input"][0]["text"] == "first" && Path::new("verify-ask").exists() {
                    for (id, decision) in [(501, "decline"), (502, "accept")] {
                        if id != 501 {
                            frame(
                                json!({"id":id,"method":"item/commandExecution/requestApproval","params":{"threadId":"native-one","turnId":"turn1","command":"echo demo"}}),
                            )?;
                        }
                        let response: Value =
                            serde_json::from_str(&lines.next().ok_or("missing user decision")??)?;
                        assert_eq!(response, json!({"id":id,"result":{"decision":decision}}));
                    }
                }
                if p["input"][0]["text"]
                    .as_str()
                    .is_some_and(|s| s.contains("crash-after-delta"))
                    && !Path::new("crash-replayed").exists()
                {
                    std::fs::write("crash-replayed", "yes")?;
                    std::process::exit(23);
                }
                if p["input"][0]["text"] == "interrupt" {
                    if Path::new("verify-ask").exists() {
                        let response: Value = serde_json::from_str(
                            &lines.next().ok_or("missing restricted denial")??,
                        )?;
                        assert_eq!(
                            response,
                            json!({"id":"unexpected-command","result":{"decision":"decline"}})
                        );
                        std::fs::write("restricted-denied", "yes")?;
                    }
                    continue;
                }
                frame(event(
                    "native-one",
                    "item/agentMessage/delta",
                    json!({"delta":"B"}),
                ))?;
                if p["input"][0]["text"] == "first" {
                    frame(event(
                        "native-one",
                        "item/agentMessage/delta",
                        json!({"itemId":"item2","delta":"!"}),
                    ))?;
                    frame(event(
                        "native-one",
                        "item/completed",
                        json!({"item":{"id":"item1","type":"agentMessage","text":"Corrected"}}),
                    ))?;
                }
                for _ in 0..2 {
                    frame(event(
                        "native-one",
                        "item/completed",
                        json!({"item":{"id":"item1","type":"agentMessage","text":"AB完成"}}),
                    ))?;
                }
                frame(event(
                    "native-one",
                    "item/agentMessage/delta",
                    json!({"delta":"late"}),
                ))?;
                for (thread, turn, tokens) in [
                    ("native-one", "turn1", 125),
                    ("foreign", "turn1", 700),
                    ("native-one", "other", 800),
                ] {
                    frame(event(
                        thread,
                        "thread/tokenUsage/updated",
                        json!({"turnId":turn,
                        "tokenUsage":{"total":{"inputTokens":9999},"last":{"inputTokens":tokens,"cachedInputTokens":30},
                                      "modelContextWindow":1000}}),
                    ))?;
                }
                frame(event(
                    "native-one",
                    "turn/completed",
                    json!({"turn":{"id":"turn1","status":"completed"}}),
                ))?;
                continue;
            }
            "turn/interrupt" => {
                assert_eq!(p["threadId"], "native-one");
                assert_eq!(p["turnId"], "turn1");
                std::fs::write("interrupted", "yes")?;
                json!({})
            }
            _ => return Err("unexpected protocol request".into()),
        };
        frame(json!({"id":request["id"],"result":result}))?;
    }
    Ok(())
}

async fn verify() -> Result<(), Error> {
    let path = env::current_exe()?.to_string_lossy().to_string();
    assert_eq!(codex::models(path.clone()).await?, ["example", "second"]);
    let temp = tempfile::tempdir()?;
    let file = temp.path().join("test.db");
    assert!(codex::executable(temp.path().join("missing").to_str().unwrap()).is_err());
    let mut db = Workspace::open(&file)?;
    let bot = db.create_bot("A")?;
    let other = db.create_bot("B")?;
    db.set_codex_path(&path)?;
    db.select_codex(bot, true)?;
    db.set_simple_approval(bot, None, "ask", true)?;
    let cwd = temp.path().join("codex-chats").join(format!("bot-{bot}"));
    std::fs::create_dir_all(&cwd)?;
    std::fs::write(cwd.join("verify-ask"), "")?;
    assert!(!db.uses_codex(other)?);
    let thread = Thread::Bot(bot);
    for msg in ["first", "interrupt"] {
        if msg == "first" {
            db.enqueue_desktop_draft(bot, msg, None, &[])?;
            assert!(db.dispatch_bot_queue(bot)?);
        } else {
            db.send(bot, msg)?;
        }
        let (history, anchor) = db.prompt_at_leaf(bot)?;
        let turn = db.codex_turn(thread, bot, anchor)?.unwrap();
        let job = db.start_turn(thread, Turn::single(bot))?;
        let mut rx = turn.start(
            &tokio::runtime::Handle::current(),
            "example".into(),
            history,
            job.tools(Some(file.clone())),
            None,
        );
        assert!(matches!(rx.recv().await, Some(ReplyEvent::Text(s)) if s=="A"));
        if msg == "first" {
            for allow in [false, true] {
                let key = tokio::time::timeout(Duration::from_secs(8), async {
                    loop {
                        if let Some((key, command)) = db
                            .pending_codex_commands(thread)
                            .unwrap()
                            .into_iter()
                            .next()
                        {
                            assert_eq!(command, "echo demo");
                            break key;
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                })
                .await?;
                assert!(db.decide_codex_approval(thread, &key, allow)?);
            }
            assert!(matches!(rx.recv().await, Some(ReplyEvent::Text(s)) if s=="B"));
            assert!(matches!(rx.recv().await, Some(ReplyEvent::Text(s)) if s=="!"));
            let Some(ReplyEvent::ReplaceText(final_text)) = rx.recv().await else {
                panic!("missing correction")
            };
            assert_eq!(final_text, "Corrected!");
            assert!(matches!(rx.recv().await, Some(ReplyEvent::End(Ok(())))));
            db.end_turn(job, anchor, End::Completed, &final_text)?;
            assert!(Workspace::open(&file)?.recent(bot)?.contains(&final_text));
            assert_eq!(
                Workspace::open(&file)?.context_reading(bot)?,
                Some((125, Some(1000)))
            );
            assert_eq!(db.context_reading(other)?, None);
        } else {
            wait_file(&cwd.join("restricted-denied")).await?;
            assert!(db.pending_codex_commands(thread)?.is_empty());
            drop(rx);
            let cwd = temp.path().join(format!("codex-chats/bot-{bot}"));
            wait_file(&cwd.join("interrupted")).await?;
            assert!(cwd.join("resumed").is_file());
            db.end_turn(job, anchor, End::Stopped, "A")?;
        }
    }
    db.send(bot, "crash-after-delta")?;
    for retry in [false, true] {
        let (history, anchor) = db.prompt_at_leaf(bot)?;
        assert_eq!(history.last().unwrap()["content"], "crash-after-delta");
        let turn = db.codex_turn(thread, bot, anchor)?.unwrap();
        let job = db.start_turn(thread, Turn::single(bot))?;
        let mut rx = turn.start(
            &tokio::runtime::Handle::current(),
            "example".into(),
            history,
            job.tools(Some(file.clone())),
            None,
        );
        assert!(matches!(rx.recv().await, Some(ReplyEvent::Text(s)) if s == "A"));
        if retry {
            assert!(matches!(rx.recv().await, Some(ReplyEvent::Text(s)) if s == "B"));
            assert!(matches!(rx.recv().await, Some(ReplyEvent::Text(s)) if s=="完成"));
            assert!(matches!(rx.recv().await, Some(ReplyEvent::End(Ok(())))));
            db.end_turn(job, anchor, End::Completed, "AB完成")?;
            assert!(db.codex_retries()?.is_empty());
        } else {
            assert!(matches!(rx.recv().await, Some(ReplyEvent::End(Err(_)))));
            db.end_turn(job, anchor, End::Failed, "A")?;
            drop(db);
            db = Workspace::open(&file)?;
            let failures = db.codex_retries()?;
            assert_eq!(failures.len(), 1);
            assert_eq!((failures[0].0, failures[0].1), (thread, bot));
            assert!(failures[0].2.contains("异常退出"));
            assert_eq!(db.prompt_at_leaf(bot)?.1, anchor);
        }
    }
    db.select_codex(other, true)?;
    db.set_conversational_replies(other, true)?;
    let quick_folder = temp.path().join("codex-chats").join(format!("bot-{other}"));
    std::fs::create_dir_all(&quick_folder)?;
    std::fs::write(quick_folder.join("quick-route"), "")?;
    for text in ["Hi", "Hello", "Hello again"] {
        if text == "Hello" {
            std::fs::write(quick_folder.join("reject-quick"), "")?;
        }
        db.enqueue_desktop_draft(other, text, None, &[])?;
        assert!(db.dispatch_bot_queue(other)?);
        let peer = Thread::Bot(other);
        let (history, anchor) = db.prompt_at_leaf(other)?;
        let turn = db.codex_turn(peer, other, anchor)?.unwrap();
        let job = db.start_turn(peer, Turn::single(other))?;
        let mut rx = turn.start(
            &tokio::runtime::Handle::current(),
            "example".into(),
            history,
            job.tools(Some(file.clone())),
            None,
        );
        assert!(matches!(rx.recv().await,Some(ReplyEvent::Text(s)) if s=="Ready"));
        assert!(matches!(rx.recv().await, Some(ReplyEvent::End(Ok(())))));
        db.end_turn(job, anchor, End::Completed, "Ready")?;
        let page = db
            .wire_page(peer, nexmind::pages::Cursor::Tail, 8)?
            .unwrap();
        let user = page["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["text"] == text)
            .unwrap();
        assert_eq!(
            user["quickModel"].as_str(),
            (text == "Hi").then_some("Example Mini")
        );
        drop(db);
        db = Workspace::open(&file)?;
    }
    assert_eq!(
        std::fs::read_to_string(quick_folder.join("chosen"))?
            .lines()
            .collect::<Vec<_>>(),
        ["example-mini", "example-mini", "example", "example"]
    );
    db.start_fresh(bot, Some(bot))?;
    assert_eq!(db.context_reading(bot)?, None);
    println!(
        "Codex NDJSON: pagination, early delta, foreign thread, completed-item deduplication, resume, interrupt and per-bot isolation passed."
    );
    Ok(())
}
async fn wait_file(path: &Path) -> Result<(), Error> {
    tokio::time::timeout(Duration::from_secs(8), async {
        while !path.is_file() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    Ok(())
}
fn main() -> Result<(), Error> {
    if env::args().nth(1).as_deref() == Some("app-server") {
        simulate()
    } else {
        tokio::runtime::Runtime::new()?.block_on(verify())
    }
}
