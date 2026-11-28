use nexmind::{Workspace, history::Thread};
use serde_json::Value;
use std::{
    error::Error,
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Service {
    child: Child,
    url: String,
}

impl Service {
    fn start(dir: &Path) -> Result<Self, Box<dyn Error>> {
        let binary = std::env::var_os("NEXMIND_TEST_SERVICE_BIN")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_nexmind").into());
        let child = Command::new(binary)
            .env("NEXMIND_DATA_DIR", dir)
            .env("NEXMIND_WEBHOOK_PORT", "0")
            .stdout(Stdio::piped())
            .spawn()?;
        let mut service = Self {
            child,
            url: String::new(),
        };
        let out = service.child.stdout.take().unwrap();
        BufReader::new(out).read_line(&mut service.url)?;
        service.url = service.url.trim().to_owned();
        assert!(service.url.starts_with("http://127.0.0.1:"));
        println!("service PID {}", service.child.id());
        Ok(service)
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[tokio::test]
#[ignore = "timed live service soak; run explicitly with --ignored --nocapture"]
async fn concurrent_history_search_export_and_process_recovery() -> Result<(), Box<dyn Error>> {
    let seconds = std::env::var("NEXMIND_SOAK_SECS")
        .ok()
        .map(|v| v.parse::<u64>())
        .transpose()?
        .unwrap_or(180);
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("workspace.sqlite3");
    let mut store = Workspace::open(&file)?;
    let a = store.create_bot("Writer")?;
    let b = store.create_bot("Review")?;
    for n in 0..1200 {
        store.send(a, &format!("seed {n}"))?;
        store.send(b, &format!("private {n}"))?;
    }
    let thread = Thread::Bot(a).wire_id();
    let service = Service::start(dir.path())?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()?;
    let start = Instant::now();
    let mut rounds = 0;
    let mut exported = 0;
    while start.elapsed() < Duration::from_secs(seconds) || rounds == 0 {
        let text = format!("soak event {rounds:08}");
        store.send(a, &text)?;
        let (page, hits, health) = tokio::try_join!(
            client
                .get(format!(
                    "{}/api/threads/{thread}/messages?limit=1",
                    service.url
                ))
                .send(),
            client
                .get(format!("{}/api/search", service.url))
                .query(&[
                    ("threadId", thread.as_str()),
                    ("q", "soak event"),
                    ("limit", "3")
                ])
                .send(),
            client.get(format!("{}/api/health", service.url)).send(),
        )?;
        assert_eq!(
            page.error_for_status()?.json::<Value>().await?["messages"][0]["text"],
            text
        );
        assert_eq!(
            hits.error_for_status()?.json::<Value>().await?["hits"][0]["snippet"],
            text
        );
        assert_eq!(
            health.error_for_status()?.json::<Value>().await?["pid"],
            service.child.id()
        );
        if rounds % 20 == 0 {
            let r = client
                .get(format!(
                    "{}/api/threads/{thread}/export?format=json",
                    service.url
                ))
                .send()
                .await?
                .error_for_status()?
                .json::<Value>()
                .await?;
            let rows = r["messages"].as_array().unwrap();
            assert_eq!(rows.len(), 1201 + rounds);
            assert_eq!(rows.last().unwrap()["text"], text);
            assert!(
                !rows
                    .iter()
                    .any(|m| m["text"].as_str().unwrap().starts_with("private "))
            );
            exported += 1;
        }
        rounds += 1;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    store.enqueue_text(Thread::Bot(a), "recover after forced exit", None, &[])?;
    drop(service);
    drop(store);
    let restarted = Service::start(dir.path())?;
    let page = client
        .get(format!("{}/api/threads/{thread}/messages", restarted.url))
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(
        page["messages"].as_array().unwrap().last().unwrap()["text"],
        format!("soak event {:08}", rounds - 1)
    );
    let store = Workspace::open(&file)?;
    assert!(store.dispatch_bot_queue(a)?);
    assert!(!store.dispatch_bot_queue(a)?);
    println!(
        "{} seconds, {rounds} concurrent read rounds, {exported} complete exports; persisted queue dispatched once after restart",
        start.elapsed().as_secs()
    );
    Ok(())
}

#[tokio::test]
async fn queued_http_send_survives_service_restart_and_returns_one_reply()
-> Result<(), Box<dyn Error + Send + Sync>> {
    use axum::{Json, Router, routing::post};
    use nexmind::{connections::ModelConnection, jobs::End, room::Turn};
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| async move {
            assert_eq!(body["model"], "receipt-test");
            assert!(
                body["messages"].as_array().unwrap().last().unwrap()["content"]
                    .as_str()
                    .unwrap()
                    .contains("PINE")
            );
            count.fetch_add(1, Ordering::SeqCst);
            "data: {\"choices\":[{\"delta\":{\"content\":\"PINE\"}}]}\n\ndata: [DONE]\n\n"
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/v1", listener.local_addr()?);
    let model = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = tempfile::tempdir()?;
    let mut db = Workspace::open(&dir.path().join("workspace.sqlite3"))?;
    let bot = db.create_bot("Writer")?;
    let other = db.create_bot("Reviewer")?;
    let thread = db.create_task(bot, "Pines", true)?;
    let scope = Thread::Bot(thread);
    db.replace_model_connection(
        None,
        Some(&ModelConnection {
            endpoint: endpoint.clone(),
            credential: None,
        }),
    )?;
    db.set_scoped_model(bot, &endpoint, "receipt-test")?;
    db.send(thread, "Remember PINE")?;
    let lock = db.start_turn(scope, Turn::single(bot))?;

    let client = reqwest::Client::new();
    let service = Service::start(dir.path()).map_err(|e| e.to_string())?;
    let url = format!("{}/api/bots/{bot}/messages", service.url);
    let payload =
        json!({"text":"Repeat the quoted word","replyToId":"dm-1","sendId":"test_same_00000001"});
    let request = || client.post(&url).json(&payload).send();
    let (a, b) = tokio::try_join!(request(), request())?;
    assert_eq!(a.status(), 202);
    let receipt = a.json::<Value>().await?;
    assert_eq!(receipt, b.json::<Value>().await?);
    assert_eq!(receipt["threadId"], scope.wire_id());
    assert_eq!(
        client
            .post(&url)
            .json(&json!({"text":"other","sendId":payload["sendId"]}))
            .send()
            .await?
            .status(),
        409
    );
    let foreign = json!({"text":"wrong","threadId":scope.wire_id()});
    assert_eq!(
        client
            .post(format!("{}/api/bots/{other}/messages", service.url))
            .json(&foreign)
            .send()
            .await?
            .status(),
        404
    );
    let discard = client
        .post(&url)
        .json(&json!({"text":"cancel me"}))
        .send()
        .await?
        .json::<Value>()
        .await?;
    let line = discard["queueId"].as_str().unwrap();
    let cancel = format!("{}/api/bots/{bot}/queue/{line}", service.url);
    assert_eq!(
        client
            .delete(&cancel)
            .json(&json!({"threadId":Thread::Bot(bot).wire_id()}))
            .send()
            .await?
            .status(),
        404
    );
    assert_eq!(client.delete(&cancel).send().await?.status(), 200);
    assert_eq!(client.delete(&cancel).send().await?.status(), 404);
    drop(service);
    db.end_turn(lock, None, End::Stopped, "")?;
    let service = Service::start(dir.path()).map_err(|e| e.to_string())?;
    tokio::time::timeout(Duration::from_secs(8), async {
        while db
            .recent(thread)
            .unwrap()
            .last()
            .is_none_or(|s| s != "PINE")
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await?;
    let repeated = client
        .post(format!("{}/api/bots/{bot}/messages", service.url))
        .json(&payload)
        .send()
        .await?
        .json::<Value>()
        .await?;
    assert_eq!(repeated["message"]["sendId"], payload["sendId"]);
    assert_eq!(repeated["message"]["replyToId"], "dm-1");
    assert_eq!(
        db.recent(thread)?,
        ["Remember PINE", "Repeat the quoted word", "PINE"]
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    model.abort();
    Ok(())
}

#[tokio::test]
async fn shared_memory_edits_and_fragmented_inbox_delivery_cross_the_service_boundary()
-> Result<(), Box<dyn Error + Send + Sync>> {
    use axum::{Json, Router, routing::post};
    use nexmind::connections::ModelConnection;
    use serde_json::json;
    let app=Router::new().route("/v1/chat/completions",post(|Json(body):Json<Value>|async move{
        let messages=body["messages"].as_array().unwrap();
        if messages.last().unwrap()["role"]=="tool"{
            assert_eq!(messages.last().unwrap()["tool_call_id"],"call-cedar");
            assert!(messages.last().unwrap()["content"].as_str().unwrap().contains("Delivered"));
            return "data: {\"choices\":[{\"delta\":{\"content\":\"Posted\"},\"finish_reason\":\"stop\"}]}\n\n".to_owned();
        }
        assert!(messages.iter().any(|v|v["role"]=="system" && v["content"].as_str().unwrap().contains("CEDAR")));
        assert!(body["tools"].as_array().unwrap().iter().any(|v|v["function"]["name"]=="message_person"));
        [
          json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-cedar","type":"function","function":{"name":"message_","arguments":"{\"message\":"}}]}}]}),
          json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"person","arguments":"\"CEDAR ready\"}"}}]},"finish_reason":"tool_calls"}]})
        ].map(|v|format!("data: {v}\n\n")).join("")
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/v1", listener.local_addr()?);
    let model = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = tempfile::tempdir()?;
    let mut db = Workspace::open(&dir.path().join("workspace.sqlite3"))?;
    let bot = db.create_bot("Editor")?;
    db.replace_model_connection(
        None,
        Some(&ModelConnection {
            endpoint: endpoint.clone(),
            credential: None,
        }),
    )?;
    db.set_scoped_model(bot, &endpoint, "memory-test")?;
    let client = reqwest::Client::builder().no_proxy().build()?;
    let service = Service::start(dir.path()).map_err(|e| e.to_string())?;
    let api = format!("{}/api", service.url);
    let shared = format!("{api}/bots/{bot}/memory/file");
    let doc = client
        .get(&shared)
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    let save = json!({"text":"Our label is CEDAR","expectedHash":doc["hash"]});
    let saved = client
        .put(&shared)
        .json(&save)
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(saved["entry"]["kind"], "created");
    let stale = client.put(&shared).json(&save).send().await?;
    assert_eq!(stale.status(), 409);
    assert_eq!(stale.json::<Value>().await?["currentHash"], saved["hash"]);
    let sent = client
        .post(format!("{api}/bots/{bot}/messages"))
        .json(&json!({"text":"Send label","sendId":"native_memory_inbox_1"}))
        .send()
        .await?;
    assert_eq!(sent.status(), 202);
    tokio::time::timeout(Duration::from_secs(10), async {
        while db.recent(bot).unwrap().last().is_none_or(|s| s != "Posted") {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await?;
    let rows = client
        .get(format!("{api}/inbox"))
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    let items = rows["rows"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["text"], "CEDAR ready");
    let page = db
        .wire_page(Thread::Bot(bot), nexmind::pages::Cursor::Tail, 50)?
        .unwrap();
    let messages = page["messages"].as_array().unwrap();
    assert_eq!(messages[1]["id"], items[0]["id"]);
    assert_eq!(messages[1]["inbox"]["replies"], true);
    let done = client
        .post(format!(
            "{api}/inbox/{}/done",
            items[0]["id"].as_str().unwrap()
        ))
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(done["rows"][0]["tab"], "done");
    model.abort();
    Ok(())
}

#[tokio::test]
async fn cancelling_room_queue_checks_group_even_after_task_switch() -> Result<(), Box<dyn Error>> {
    use nexmind::channel::Channel;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("workspace.sqlite3");
    let mut db = Workspace::open(&file)?;
    let writer = db.create_bot("Writer")?;
    let room = |name: &str| Channel {
        name: name.into(),
        instructions: String::new(),
        folder: String::new(),
        members: vec![writer],
    };
    let work = db.create_channel(&room("Work"))?;
    let other = db.create_channel(&room("Other"))?;
    let sub = db.create_room_thread(work, "Archive", false)?;
    let remove = db.enqueue_room(sub, "cancel this", None)?;
    let keep = db.enqueue_room(other, "keep this", None)?;
    let service = Service::start(dir.path())?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()?;
    for (group, line, expected) in [
        (other, remove, 404),
        (work, keep, 404),
        (work, remove, 200),
        (work, remove, 404),
    ] {
        let response = client
            .delete(format!("{}/api/groups/{group}/queue/{line}", service.url))
            .send()
            .await?;
        assert_eq!(response.status().as_u16(), expected);
        if expected == 200 {
            assert_eq!(
                response.json::<Value>().await?,
                serde_json::json!({"ok":true})
            );
        }
    }
    drop(service);
    drop(db);
    let db = Workspace::open(&file)?;
    let waiting = db.waiting_lines()?;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[&Thread::Channel(other)][0].id, keep);
    assert!(db.history(Thread::Channel(sub), None)?.messages.is_empty());
    Ok(())
}

#[tokio::test]
async fn repeated_http_edit_keeps_one_branch_across_restart() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("workspace.sqlite3");
    let db = Workspace::open(&file)?;
    let bot = db.create_bot("Writer")?;
    db.send(bot, "original")?;
    let service = Service::start(dir.path())?;
    let client = reqwest::Client::builder().no_proxy().build()?;
    let post = |service: &Service, text: &str| {
        client
            .post(format!("{}/api/bots/{bot}/messages/dm-1/edit", service.url))
            .json(&serde_json::json!({"text":text,"sendId":"edit-retry-0000000001"}))
            .send()
    };
    let (first, second) = tokio::try_join!(post(&service, "edited"), post(&service, "edited"))?;
    assert_eq!(first.status(), 202);
    assert_eq!(second.status(), 202);
    let receipt = first.json::<Value>().await?;
    assert_eq!(receipt["message"]["sendId"], "edit-retry-0000000001");
    assert_eq!(second.json::<Value>().await?, receipt);
    assert_eq!(post(&service, "different").await?.status(), 409);
    drop(service);
    let service = Service::start(dir.path())?;
    let replay = post(&service, "edited").await?;
    assert_eq!(replay.status(), 202);
    assert_eq!(replay.json::<Value>().await?, receipt);
    let audit = rusqlite::Connection::open(file)?;
    assert_eq!(
        audit.query_row("SELECT count(*) FROM job_runs", [], |r| r.get::<_, i64>(0))?,
        1
    );
    assert_eq!(
        audit.query_row(
            "SELECT count(*) FROM messages WHERE body='edited'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    Ok(())
}

#[tokio::test]
async fn http_branch_switch_resolves_leaf_and_respects_active_turn() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("workspace.sqlite3");
    let mut desktop = Workspace::open(&file)?;
    let bot = desktop.create_bot("Writer")?;
    desktop.send(bot, "first")?;
    desktop.save_anchored_reply(bot, Some(1), "first answer")?;
    let other = desktop.edit_bot_text(bot, 1, "edited")?;
    desktop.save_anchored_reply(bot, Some(other), "second answer")?;
    let service = Service::start(dir.path())?;
    let client = reqwest::Client::builder().no_proxy().build()?;
    let select = |message: &str| {
        client
            .post(format!("{}/api/bots/{bot}/active-branch", service.url))
            .json(&serde_json::json!({"messageId":message}))
            .send()
    };
    let response = select("dm-1").await?;
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await?["activeLeafId"], "dm-2");
    assert_eq!(desktop.active_direct_leaf(bot)?, Some(2));
    assert_eq!(
        Workspace::open(&file)?.task_settings(bot)?["tasks"][0]["rewound"],
        true
    );
    let turn = desktop
        .start_turn(Thread::Bot(bot), nexmind::room::Turn::single(bot))
        .unwrap();
    assert!(
        desktop.task_settings(bot)?["tasks"][0]
            .get("rewound")
            .is_none()
    );
    assert_eq!(select("dm-3").await?.status(), 409);
    desktop.end_turn(turn, Some(2), nexmind::jobs::End::Failed, "")?;
    assert_eq!(select("dm-999").await?.status(), 404);
    assert_eq!(desktop.active_direct_leaf(bot)?, Some(2));
    assert_eq!(
        select("dm-3").await?.json::<Value>().await?["activeLeafId"],
        "dm-4"
    );
    assert_eq!(Workspace::open(&file)?.active_direct_leaf(bot)?, Some(4));
    Ok(())
}

#[tokio::test]
async fn fresh_start_keeps_visible_history_and_scopes_prompt_to_branch()
-> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("workspace.sqlite3");
    let mut db = Workspace::open(&file)?;
    let bot = db.create_bot("Writer")?;
    let service = Service::start(dir.path())?;
    let client = reqwest::Client::builder().no_proxy().build()?;
    let fresh = || {
        client
            .post(format!("{}/api/bots/{bot}/start-fresh", service.url))
            .json(&serde_json::json!({}))
            .send()
    };
    assert!(fresh().await?.error_for_status()?.json::<Value>().await?["message"].is_null());
    db.send(bot, "original memory")?;
    let original = db.active_direct_leaf(bot)?.unwrap();
    let edited = db.edit_bot_text(bot, original, "alternative memory")?;
    let run = db
        .start_turn(Thread::Bot(bot), nexmind::room::Turn::single(bot))
        .unwrap();
    assert_eq!(fresh().await?.status(), 409);
    db.end_turn(run, Some(edited), nexmind::jobs::End::Completed, "answer")?;
    let divider = fresh().await?.error_for_status()?.json::<Value>().await?;
    assert_eq!(divider["message"]["compaction"]["fresh"], true);
    assert!(fresh().await?.json::<Value>().await?["message"].is_null());
    drop(db);
    let mut db = Workspace::open(&file)?;
    db.send(bot, "after divider")?;
    let prompt = db.prompt(bot)?;
    assert_eq!(prompt.iter().filter(|m| m["role"] != "system").count(), 1);
    assert_eq!(prompt.last().unwrap()["content"], "after divider");
    assert!(
        db.history(Thread::Bot(bot), None)?
            .messages
            .iter()
            .any(|m| m.text == "alternative memory")
    );
    db.switch_version(bot, original)?;
    assert_eq!(
        db.prompt(bot)?.last().unwrap()["content"],
        "original memory"
    );
    Ok(())
}
