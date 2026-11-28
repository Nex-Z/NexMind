use nexmind::grok::client::Client;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+j1ioAAAAASUVORK5CYII=";
fn peer() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(
        &args[..5],
        ["--permission-mode", "default", "agent", "--no-leader", "-m"]
    );
    assert_eq!(args[6], "stdio");
    if args[5] == "exit" {
        return;
    }
    let input = std::io::stdin();
    let mut lines = input.lock().lines();
    let mut read = || serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap();
    let send = |v: Value| {
        println!("{v}");
        std::io::stdout().flush().unwrap();
    };
    let init = read();
    assert_eq!(init["method"], "initialize");
    assert_eq!(init["params"]["_meta"]["clientType"], "extension");
    assert_eq!(init["params"]["clientCapabilities"]["terminal"], false);
    send(json!({"jsonrpc":"2.0","method":"fs/read_text_file","id":1}));
    assert_eq!(read()["error"]["code"], -32601);
    let methods = match args[5].as_str() {
        "no-login" => json!([{"id":"another"}]),
        "auth-refused" => json!([{"id":"grok.com"}]),
        _ => json!([{"id":"grok.com"},{"id":"cached_token"}]),
    };
    send(
        json!({"jsonrpc":"2.0","id":init["id"],"result":{"protocolVersion":1,"authMethods":methods,"agentCapabilities":{"promptCapabilities":{"image":true},"sessionCapabilities":{"close":{}}}}}),
    );
    if args[5] == "no-login" {
        return;
    }
    let mut auth = read();
    assert_eq!(auth["method"], "authenticate");
    if args[5] == "setup-retry" {
        send(
            json!({"jsonrpc":"2.0","id":auth["id"],"error":{"message":"unexpected_eof_while_reading"}}),
        );
        let retry = read();
        assert_ne!(retry["id"], auth["id"]);
        assert_eq!(retry["method"], auth["method"]);
        assert_eq!(retry["params"], auth["params"]);
        auth = retry;
    }
    if args[5] == "auth-refused" {
        assert_eq!(auth["params"]["methodId"], "grok.com");
        send(
            json!({"jsonrpc":"2.0","id":auth["id"],"error":{"code":-32000,"message":"login expired"}}),
        );
        return;
    }
    assert_eq!(auth["params"]["methodId"], "cached_token");
    send(json!({"jsonrpc":"2.0","id":auth["id"],"result":{}}));
    let mut new = read();
    if args[5] == "setup-retry" {
        assert_eq!(new["method"], "session/new");
        send(json!({"jsonrpc":"2.0","id":new["id"],"error":{"message":"503 service unavailable"}}));
        let retry = read();
        assert_ne!(retry["id"], new["id"]);
        assert_eq!(retry["method"], new["method"]);
        assert_eq!(retry["params"], new["params"]);
        send(
            json!({"jsonrpc":"2.0","id":retry["id"],"result":{"sessionId":"recovered","models":{"currentModelId":"setup-retry"}}}),
        );
        return;
    }
    if args[5] == "workspace" || args[5] == "workspace-missing" {
        if args[5] == "workspace-missing" {
            assert_eq!(new["method"], "session/load");
            send(
                json!({"jsonrpc":"2.0","id":new["id"],"error":{"code":-32602,"message":"Invalid params","data":{"sessionId":"persistent-session"}}}),
            );
            new = read();
            assert_eq!(new["method"], "session/new");
        }
        let fresh = new["method"] == "session/new";
        if !fresh {
            assert_eq!(new["method"], "session/load");
            assert_eq!(new["params"]["sessionId"], "persistent-session");
        }
        send(
            json!({"jsonrpc":"2.0","id":new["id"],"result":{"sessionId":"persistent-session","models":{"currentModelId":"workspace"}}}),
        );
        let prompt = read();
        let body = prompt["params"]["prompt"][0]["text"].as_str().unwrap();
        let blocks = prompt["params"]["prompt"].as_array().unwrap();
        if body.contains("inspect picture") {
            assert_eq!(blocks.len(), 2);
            assert_eq!(blocks[1]["type"], "image");
            assert_eq!(blocks[1]["mimeType"], "image/png");
            assert_eq!(blocks[1]["data"], PNG);
        } else {
            assert_eq!(blocks.len(), 1);
        }
        for (session, usage) in [
            ("persistent-session", json!({"used":32,"size":100})),
            (
                "persistent-session",
                json!({"usage":{"used":61,"size":128}}),
            ),
            ("persistent-session", json!({"used":"invalid","size":0})),
            ("other-session", json!({"used":99,"size":100})),
        ] {
            let mut update = usage;
            update["sessionUpdate"] = json!("usage_update");
            send(
                json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,"update":update}}),
            );
        }
        let reason = if body.ends_with("interrupt") {
            let cancel = read();
            assert_eq!(cancel["method"], "session/cancel");
            "cancelled"
        } else {
            "end_turn"
        };
        send(
            json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"stopReason":reason,"fresh":fresh,"body":body}}),
        );
        if reason == "cancelled" {
            let close = read();
            assert_eq!(close["method"], "session/close");
            send(json!({"jsonrpc":"2.0","id":close["id"],"error":{"message":"busy"}}));
            let retry = read();
            assert_eq!(retry["method"], "session/close");
            assert_eq!(retry["params"]["sessionId"], "persistent-session");
            std::fs::write("closed-after-stop", "ok").unwrap();
            send(json!({"jsonrpc":"2.0","id":retry["id"],"result":{}}));
        }
        return;
    }
    if args[5].starts_with("load-") {
        assert_eq!(new["method"], "session/load");
        assert_eq!(new["params"]["sessionId"], "saved-session");
        assert_eq!(
            new["params"]["cwd"],
            json!(std::env::current_dir().unwrap())
        );
        if args[5] == "load-unsupported" {
            send(
                json!({"jsonrpc":"2.0","id":new["id"],"error":{"code":-32601,"message":"session/load unsupported"}}),
            );
            return;
        }
        send(
            json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"saved-session","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"old reply"}}}}),
        );
        let switch = read();
        assert_eq!(switch["method"], "session/set_model");
        assert_eq!(switch["params"]["sessionId"], "saved-session");
        send(json!({"jsonrpc":"2.0","id":new["id"],"result":{}}));
        send(json!({"jsonrpc":"2.0","id":switch["id"],"result":{}}));
        let prompt = read();
        assert_eq!(prompt["params"]["sessionId"], "saved-session");
        send(json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"stopReason":"end_turn"}}));
        return;
    }
    assert_eq!(new["method"], "session/new");
    let current = if args[5] == "already-selected" {
        "already-selected"
    } else {
        "default-model"
    };
    send(
        json!({"jsonrpc":"2.0","id":new["id"],"result":{"sessionId":"fixture-session","models":{"currentModelId":current,"availableModels":[{"modelId":"fixture"}]}}}),
    );
    if args[5] == "already-selected" {
        let close = read();
        assert_eq!(close["method"], "session/close");
        send(json!({"jsonrpc":"2.0","id":close["id"],"result":{}}));
        return;
    }
    let switch = read();
    assert_eq!(switch["method"], "session/set_model");
    assert_eq!(switch["params"]["sessionId"], "fixture-session");
    assert_eq!(switch["params"]["modelId"], args[5]);
    if args[5] == "unavailable" {
        send(
            json!({"jsonrpc":"2.0","id":switch["id"],"error":{"code":-32602,"message":"unknown model id"}}),
        );
        return;
    }
    send(json!({"jsonrpc":"2.0","id":switch["id"],"result":{}}));
    let first = read();
    let tag = &first["params"]["_meta"]["promptId"];
    assert_eq!(first["params"]["_meta"]["requestId"], *tag);
    let chunk = |session: &str, text: &str| json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}}});
    for (session, prompt) in [
        ("other", tag.clone()),
        ("fixture-session", json!("task-completed-other")),
    ] {
        send(
            json!({"jsonrpc":"2.0","method":"_x.ai/session/prompt_complete",
            "params":{"sessionId":session,"promptId":prompt,"stopReason":"error","agentResult":"foreign completion"}}),
        );
    }
    // A wrongly accepted notification would expire the prompt before the text arrives.
    std::thread::sleep(std::time::Duration::from_millis(2250));
    send(chunk("other", "discard"));
    send(chunk("fixture-session", "first"));
    send(
        json!({"jsonrpc":"2.0","method":"_x.ai/session/prompt_complete","params":{"sessionId":"fixture-session","promptId":tag,"stopReason":"end_turn"}}),
    );
    let second = read();
    assert_ne!(second["params"]["_meta"]["promptId"], *tag);
    send(json!({"jsonrpc":"2.0","id":first["id"],"result":{"stopReason":"error"}}));
    send(chunk("fixture-session", "second"));
    send(
        json!({"jsonrpc":"2.0","method":"x.ai/session/prompt_complete","params":{"sessionId":"fixture-session","stopReason":"end_turn"}}),
    );
    send(
        json!({"jsonrpc":"2.0","id":second["id"],"result":{"stopReason":"end_turn","usage":{"outputTokens":7}}}),
    );
    for (reason, detail) in [
        ("error", "503 Service Unavailable"),
        ("rate_limit", ""),
        (
            "error",
            "Authentication is temporarily unavailable, you are still signed in",
        ),
    ] {
        let request = read();
        assert_eq!(request["method"], "session/prompt");
        send(
            json!({"jsonrpc":"2.0","method":"_x.ai/session/prompt_complete","params":{
            "sessionId":"fixture-session","promptId":request["params"]["_meta"]["promptId"],
            "stopReason":reason,"agentResult":detail}}),
        );
    }
    let interrupted = read();
    send(chunk("fixture-session", "partial"));
    let cancel = read();
    assert_eq!(cancel["method"], "session/cancel");
    assert_eq!(cancel["params"]["sessionId"], "fixture-session");
    assert_eq!(cancel["params"]["_meta"]["cancelTrigger"], "ctrl_c");
    assert!(cancel.get("id").is_none());
    send(json!({"jsonrpc":"2.0","id":interrupted["id"],"result":{"stopReason":"cancelled"}}));
    let next = read();
    send(chunk("fixture-session", "after stop"));
    send(json!({"jsonrpc":"2.0","id":next["id"],"result":{"stopReason":"end_turn"}}));
    let _outstanding = read();
    send(chunk("fixture-session", "hung"));
    assert_eq!(read()["method"], "session/cancel");
    std::thread::sleep(std::time::Duration::from_secs(60));
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    if std::env::args().nth(1).as_deref() == Some("--permission-mode") {
        peer();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    let mut recovered = Client::launch(&exe, dir.path(), "setup-retry")
        .await
        .unwrap();
    assert_eq!(
        recovered
            .open_session(dir.path(), "setup-retry")
            .await
            .unwrap(),
        "recovered"
    );
    for (mode, reason) in [
        ("no-login", "grok login"),
        ("auth-refused", "login expired"),
    ] {
        assert!(
            Client::launch(&exe, dir.path(), mode)
                .await
                .err()
                .unwrap()
                .contains(reason)
        );
    }
    let file = dir.path().join("workspace.sqlite3");
    let bot = nexmind::Workspace::open(&file)
        .unwrap()
        .create_bot("Grok")
        .unwrap();
    {
        let db = nexmind::Workspace::open(&file).unwrap();
        db.select_local_cli(bot, Some(nexmind::grok::SCOPE))
            .unwrap();
    }
    {
        let mut db = nexmind::Workspace::open(&file).unwrap();
        let task = db.create_task(bot, "branch editing", false).unwrap();
        assert_eq!(
            db.local_cli_scope(task).unwrap(),
            Some(nexmind::grok::SCOPE)
        );
        db.select_local_cli(task, None).unwrap();
        assert_eq!(db.local_cli_scope(task).unwrap(), None);
        assert!(db.uses_grok(bot).unwrap());
        db.select_local_cli(task, Some(nexmind::codex::SCOPE))
            .unwrap();
        assert_eq!(
            db.local_cli_scope(task).unwrap(),
            Some(nexmind::codex::SCOPE)
        );
        assert!(db.uses_grok(bot).unwrap());
        db.select_local_cli(task, Some(nexmind::grok::SCOPE))
            .unwrap();
        assert!(db.uses_grok(bot).unwrap());
        assert!(!db.uses_codex(bot).unwrap());
        db.select_local_cli(bot, Some(nexmind::claude::SCOPE))
            .unwrap();
        assert!(!db.uses_grok(bot).unwrap());
        assert!(db.uses_claude(bot).unwrap());
        assert!(db.select_local_cli(bot, Some("unknown")).is_err());
        assert!(db.uses_claude(bot).unwrap());
        db.select_local_cli(bot, Some(nexmind::grok::SCOPE))
            .unwrap();
        assert!(!db.uses_claude(bot).unwrap());
    }
    let mut second_message = None;
    for (input, fresh) in [
        ("first turn", true),
        ("old branch", false),
        ("new branch", true),
        ("interrupt", false),
        ("after stop", true),
        ("after native history removal", true),
        ("inspect picture", false),
    ] {
        let mut db = nexmind::Workspace::open(&file).unwrap();
        if input == "inspect picture" {
            let thread = nexmind::history::Thread::Bot(bot);
            let picture = dir.path().join("source.png");
            use base64::Engine;
            std::fs::write(
                &picture,
                base64::engine::general_purpose::STANDARD
                    .decode(PNG)
                    .unwrap(),
            )
            .unwrap();
            let file = db.stage_draft_file(thread, &picture).unwrap();
            std::fs::remove_file(picture).unwrap();
            db.enqueue_file_draft(bot, input, None, &[file]).unwrap();
            assert!(db.dispatch_bot_queue(bot).unwrap());
        } else if input == "new branch" {
            db.edit_bot_text(bot, second_message.unwrap(), input)
                .unwrap();
        } else {
            db.send(bot, input).unwrap();
        }
        let (messages, anchor) = db.prompt_at_leaf(bot).unwrap();
        if input == "old branch" {
            second_message = anchor;
        }
        let job = db
            .start_turn(
                nexmind::history::Thread::Bot(bot),
                nexmind::room::Turn::single(bot),
            )
            .unwrap();
        let mode = if input == "after native history removal" {
            "workspace-missing"
        } else {
            "workspace"
        };
        let mut client = Client::launch(&exe, dir.path(), mode).await.unwrap();
        let result = client
            .workspace_prompt(
                job.tools(Some(file.clone())).unwrap(),
                anchor,
                "workspace",
                &messages,
                async {
                    if input != "interrupt" {
                        std::future::pending::<()>().await;
                    }
                },
                |_| std::future::ready(()),
            )
            .await
            .unwrap();
        assert_eq!(result["fresh"], fresh);
        let body = result["body"].as_str().unwrap();
        assert!(body.contains(input));
        if input == "new branch" || input == "after stop" {
            assert!(body.contains("first turn") && !body.contains("old branch"));
        }
        if !fresh {
            assert!(!body.contains("first turn"));
        }
        let end = if input == "interrupt" {
            assert_eq!(result["stopReason"], "cancelled");
            nexmind::jobs::End::Stopped
        } else {
            nexmind::jobs::End::Completed
        };
        db.end_turn(job, anchor, end, "reply").unwrap();
        if input != "interrupt" {
            assert_eq!(db.context_reading(bot).unwrap(), Some((61, Some(128))));
        }
    }
    assert!(dir.path().join("closed-after-stop").is_file());
    let mut loaded = Client::launch(&exe, dir.path(), "load-quiet")
        .await
        .unwrap();
    loaded
        .load_session(dir.path(), "saved-session", "load-quiet")
        .await
        .unwrap();
    let result = loaded
        .prompt(
            "saved-session",
            json!([{"type":"text","text":"continue"}]),
            std::future::pending(),
            |_| -> std::future::Ready<()> { panic!("replayed text leaked into prompt") },
        )
        .await
        .unwrap();
    assert_eq!(result["stopReason"], "end_turn");
    let mut unsupported = Client::launch(&exe, dir.path(), "load-unsupported")
        .await
        .unwrap();
    assert!(
        unsupported
            .load_session(dir.path(), "saved-session", "load-unsupported")
            .await
            .unwrap_err()
            .contains("unsupported")
    );
    let mut c = Client::launch(&exe, dir.path(), "fixture").await.unwrap();
    assert_eq!(
        c.open_session(dir.path(), "fixture").await.unwrap(),
        "fixture-session"
    );
    let mut selected = Client::launch(&exe, dir.path(), "already-selected")
        .await
        .unwrap();
    let session = selected
        .open_session(dir.path(), "already-selected")
        .await
        .unwrap();
    selected
        .request("session/close", json!({"sessionId":session}))
        .await
        .unwrap();
    let mut unavailable = Client::launch(&exe, dir.path(), "unavailable")
        .await
        .unwrap();
    let error = unavailable
        .open_session(dir.path(), "unavailable")
        .await
        .unwrap_err();
    assert!(error.contains("unknown model id") && error.contains("fixture"));
    for expected in ["first", "second"] {
        let mut output = String::new();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(8),
            c.prompt(
                "fixture-session",
                json!([{"type":"text","text":expected}]),
                std::future::pending(),
                |s| {
                    output.push_str(s);
                    std::future::ready(())
                },
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(output, expected);
        assert_eq!(result["stopReason"], "end_turn");
        if expected == "second" {
            assert_eq!(result["usage"]["outputTokens"], 7);
        }
    }
    for expected in ["503 Service Unavailable", "用量限制", "账号仍已登录"] {
        let error = tokio::time::timeout(
            std::time::Duration::from_secs(8),
            c.prompt(
                "fixture-session",
                json!([{"type":"text","text":"test failure"}]),
                std::future::pending(),
                |_| std::future::ready(()),
            ),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut tx = Some(tx);
    let stopped = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        c.prompt(
            "fixture-session",
            json!([{"type":"text","text":"interrupt"}]),
            async { rx.await.unwrap() },
            |s| {
                assert_eq!(s, "partial");
                tx.take().unwrap().send(()).unwrap();
                std::future::ready(())
            },
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(stopped["stopReason"], "cancelled");
    let mut after = String::new();
    let resumed = c
        .prompt(
            "fixture-session",
            json!([{"type":"text","text":"continue"}]),
            std::future::pending(),
            |s| {
                after.push_str(s);
                std::future::ready(())
            },
        )
        .await
        .unwrap();
    assert_eq!(after, "after stop");
    assert_eq!(resumed["stopReason"], "end_turn");
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut tx = Some(tx);
    let failed = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        c.prompt(
            "fixture-session",
            json!([{"type":"text","text":"unresponsive"}]),
            async { rx.await.unwrap() },
            |_| {
                tx.take().unwrap().send(()).unwrap();
                std::future::ready(())
            },
        ),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert!(failed.contains("已终止 CLI"));
    assert!(
        Client::launch(&exe, dir.path(), "exit")
            .await
            .err()
            .unwrap()
            .contains("已关闭输出")
    );
    println!(
        "Grok ACP initialization, streaming, completion, cancel, continuation and unresponsive process termination passed."
    );
}
