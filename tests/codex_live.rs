use nexmind::{Workspace, codex, history::Thread, jobs::End, ollama::ReplyEvent, room::Turn};
use std::time::Duration;
type Error = Box<dyn std::error::Error + Send + Sync>;

#[tokio::test]
#[ignore = "requires an authenticated local Codex CLI and consumes model usage"]
async fn native_codex_two_turns_across_restart() -> Result<(), Error> {
    assert!(std::env::var_os("NEXMIND_MODEL_BASE_URL").is_none());
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("workspace.sqlite3");
    let models = codex::models(String::new()).await?;
    let model = std::env::var("NEXMIND_TEST_CODEX_MODEL")
        .ok()
        .or_else(|| models.first().cloned())
        .ok_or("No accessible model")?;
    assert!(models.contains(&model));
    println!(
        "CLI model list returned {} entries, using {}",
        models.len(),
        model
    );
    let db = Workspace::open(&path)?;
    let bot = db.create_bot("Writer")?;
    db.select_codex(bot, true)?;
    db.set_scoped_model(bot, codex::SCOPE, &model)?;
    db.set_simple_approval(bot, None, "ask", true)?;
    let challenge: String = rusqlite::Connection::open(&path)?.query_row(
        "SELECT 'PEARL-' || upper(hex(randomblob(6)))",
        [],
        |r| r.get(0),
    )?;
    drop(db);
    let mut session = String::new();
    let first = format!("Remember the code {challenge}. Reply with just the code.");
    for prompt in [
        first.as_str(),
        "Repeat the entire code from my previous message, including the hyphen and every digit or letter after it. Reply only with that code.",
    ] {
        let mut db = Workspace::open(&path)?;
        db.send(bot, prompt)?;
        let run = db.start_turn(Thread::Bot(bot), Turn::single(bot))?;
        let (messages, anchor) = db.prompt_at_leaf(bot)?;
        let turn = db.codex_turn(Thread::Bot(bot), bot, anchor)?.unwrap();
        let mut rx = turn.start(
            &tokio::runtime::Handle::current(),
            model.clone(),
            messages,
            run.tools(Some(path.clone())),
            None,
        );
        let mut text = String::new();
        let mut chunks = 0;
        tokio::time::timeout(Duration::from_secs(150), async {
            loop {
                match rx.recv().await.ok_or("Missing end event")? {
                    ReplyEvent::ReplaceText(body) => text = body,
                    ReplyEvent::Text(part) => {
                        chunks += 1;
                        text += &part;
                    }
                    ReplyEvent::End(result) => return result.map_err(|e| e.to_string()),
                }
            }
        })
        .await??;
        assert_eq!(text.trim(), challenge, "Unexpected reply");
        db.end_turn(run, anchor, End::Completed, &text)?;
        let con = rusqlite::Connection::open(&path)?;
        let current: String =
            con.query_row("SELECT session FROM codex_sessions", [], |r| r.get(0))?;
        if !session.is_empty() {
            assert_eq!(session, current);
        }
        session = current;
        println!("Completed reply in {chunks} content deltas; persisted native thread verified");
    }
    Ok(())
}

#[cfg(feature = "desktop")]
#[tokio::test]
#[ignore = "requires an authenticated local vision-capable Codex CLI"]
async fn native_codex_reads_only_the_attached_picture() -> Result<(), Error> {
    verify_picture(None).await
}

#[cfg(feature = "desktop")]
#[tokio::test]
#[ignore = "requires a configured vision-capable HTTP model"]
async fn http_provider_reads_only_the_attached_picture() -> Result<(), Error> {
    let provider = nexmind::ollama::Provider::configured().map_err(|e| e.to_string())?;
    verify_picture(Some(provider)).await
}

#[cfg(feature = "desktop")]
async fn verify_picture(provider: Option<nexmind::ollama::Provider>) -> Result<(), Error> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("workspace.sqlite3");
    let mut db = Workspace::open(&path)?;
    let bot = db.create_bot("Writer")?;
    let thread = Thread::Bot(bot);
    if provider.is_none() {
        db.select_codex(bot, true)?;
    }
    let palette = [
        ("RED", [255u8, 0, 0]),
        ("GREEN", [0, 160, 0]),
        ("BLUE", [0, 0, 255]),
        ("YELLOW", [255, 255, 0]),
    ];
    let challenge = uuid::Uuid::new_v4();
    let colors: Vec<_> = challenge.as_bytes()[..6]
        .iter()
        .map(|n| palette[usize::from(*n) % 4])
        .collect();
    let picture = dir.path().join("picture.png");
    image::RgbImage::from_fn(600, 100, |x, _| {
        if x % 100 < 3 {
            image::Rgb([255; 3])
        } else {
            image::Rgb(colors[x as usize / 100].1)
        }
    })
    .save(&picture)?;
    db.stage_draft_file(thread, &picture)?;
    std::fs::remove_file(picture)?;
    let caption = "Read the six colored panels in the attached image, from left to right. Reply only with six space-separated color names, each RED, GREEN, BLUE or YELLOW. Repeated colors are possible.";
    let files = db.draft_files(thread)?;
    db.enqueue_file_draft(bot, caption, None, &files)?;
    assert!(db.dispatch_bot_queue(bot)?);
    let run = if provider.is_some() {
        let (messages, leaf) = db.prompt_at_leaf(bot)?;
        let body = messages
            .last()
            .and_then(|m| m["content"].as_str())
            .ok_or("missing picture message")?;
        let edited = format!("{body}\n\nRespond with the colors only.");
        let leaf = leaf.ok_or("missing active leaf")?;
        db.start_edited_turn(bot, leaf, leaf, &edited)?
    } else {
        db.start_turn(thread, Turn::single(bot))?
    };
    let (messages, anchor) = db.prompt_at_leaf(bot)?;
    let runtime = tokio::runtime::Handle::current();
    let tools = run.tools(Some(path));
    let mut rx = match provider {
        Some(provider) => nexmind::ollama::start_conversation_reply(
            &runtime,
            provider,
            std::env::var("NEXMIND_TEST_HTTP_MODEL")?,
            messages,
            None,
            tools,
        ),
        None => db.codex_turn(thread, bot, anchor)?.unwrap().start(
            &runtime,
            std::env::var("NEXMIND_TEST_CODEX_MODEL")?,
            messages,
            tools,
            None,
        ),
    };
    let mut text = String::new();
    tokio::time::timeout(Duration::from_secs(150), async {
        loop {
            match rx.recv().await.ok_or("missing completion")? {
                ReplyEvent::Text(part) => text += &part,
                ReplyEvent::ReplaceText(body) => text = body,
                ReplyEvent::End(result) => return result.map_err(|e| e.to_string()),
            }
        }
    })
    .await??;
    let expected = colors.iter().map(|c| c.0).collect::<Vec<_>>().join(" ");
    assert_eq!(text.trim().to_ascii_uppercase(), expected);
    println!("Verified six panels: {expected}");
    db.end_turn(run, anchor, End::Completed, &text)?;
    Ok(())
}
