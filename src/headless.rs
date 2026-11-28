use nexmind::{
    Workspace,
    history::Thread,
    jobs::{End, QueueClaim, RunningTurn},
    ollama::{Provider, ReplyEvent},
};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, mpsc},
    task::JoinSet,
};

type Store = Arc<Mutex<Workspace>>;
type Error = Box<dyn std::error::Error + Send + Sync>;

async fn access<T: Send + 'static>(
    store: &Store,
    f: impl FnOnce(&mut Workspace) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let mut guard = store.clone().lock_owned().await;
    tokio::task::spawn_blocking(move || f(&mut guard)).await?
}

enum Engine {
    Http(Provider),
    Codex(nexmind::codex::CodexTurn),
    Claude,
    Grok,
    OpenCode,
    Copilot,
    Cursor,
}
struct Input {
    engine: Engine,
    model: String,
    history: Vec<Value>,
    anchor: Option<i64>,
    minutes: Option<u16>,
    path: Option<std::path::PathBuf>,
}

pub(super) async fn respond(
    store: Store,
    engines: Arc<crate::service_models::Engines>,
    thread: Thread,
    run: RunningTurn,
) -> Result<(), Error> {
    let speaker = run.speaker();
    let input = access(&store, move |db| {
        let (model_owner, history, anchor, minutes) = match thread {
            Thread::Bot(id) => {
                let (history, anchor) = db.prompt_at_leaf(id)?;
                (id, history, anchor, None)
            }
            Thread::Channel(id) => (
                speaker.bot,
                db.room_turn_prompt(id, speaker)?,
                None,
                Some(db.room_limit(id)?),
            ),
        };
        let engine = if let Some(cli) = db.codex_turn(thread, speaker.bot, anchor)? {
            Engine::Codex(cli)
        } else if db.local_cli_scope(model_owner)? == Some(nexmind::cursor::SCOPE) {
            Engine::Cursor
        } else if db.local_cli_scope(model_owner)? == Some(nexmind::copilot::SCOPE) {
            Engine::Copilot
        } else if db.local_cli_scope(model_owner)? == Some(nexmind::opencode::SCOPE) {
            Engine::OpenCode
        } else if db.uses_grok(model_owner)? {
            Engine::Grok
        } else if db.uses_claude(model_owner)? {
            Engine::Claude
        } else {
            Engine::Http(engines.provider(db.model_connection()?)?.as_ref().clone())
        };
        let scope = match &engine {
            Engine::OpenCode => nexmind::opencode::SCOPE,
            Engine::Copilot => nexmind::copilot::SCOPE,
            Engine::Cursor => nexmind::cursor::SCOPE,
            Engine::Grok => nexmind::grok::SCOPE,
            Engine::Claude => nexmind::claude::SCOPE,
            Engine::Codex(_) => nexmind::codex::SCOPE,
            Engine::Http(p) => p.scope(),
        };
        let model = db
            .scoped_model(model_owner, scope)?
            .ok_or("请先为机器人选择模型")?;
        Ok(Input {
            engine,
            model,
            history,
            anchor,
            minutes,
            path: db.search_path(),
        })
    })
    .await;
    let mut text = String::new();
    let mut reason = input.as_ref().err().map(ToString::to_string);
    let (anchor, end) = if let Ok(input) = input {
        let runtime = tokio::runtime::Handle::current();
        let tools = run.tools(input.path.clone());
        let source = match input.engine {
            Engine::Codex(cli) => {
                cli.start(&runtime, input.model, input.history, tools, input.minutes)
            }
            Engine::OpenCode => nexmind::opencode::start(
                &runtime,
                input.model,
                input.history,
                input.minutes,
                tools,
                input.anchor,
            ),
            Engine::Copilot => nexmind::copilot::start(
                &runtime,
                input.model,
                input.history,
                input.minutes,
                tools,
                input.anchor,
            ),
            Engine::Cursor => nexmind::cursor::start(
                &runtime,
                input.model,
                input.history,
                input.minutes,
                tools,
                input.anchor,
            ),
            Engine::Grok => nexmind::grok::start(
                &runtime,
                input.model,
                input.history,
                input.minutes,
                tools,
                input.anchor,
            ),
            Engine::Claude => nexmind::claude::start(
                &runtime,
                input.model,
                input.history,
                input.minutes,
                tools,
                input.anchor,
            ),
            Engine::Http(provider) => nexmind::ollama::start_conversation_reply(
                &runtime,
                provider,
                input.model,
                input.history,
                input.minutes,
                tools,
            ),
        };
        let run_id = run.id();
        let mut rx = nexmind::live_output::publish(
            &tokio::runtime::Handle::current(),
            input.path,
            run_id,
            source,
        );
        let mut check = tokio::time::interval(Duration::from_millis(350));
        check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let end = loop {
            let event = tokio::select! {
                biased;
                _=check.tick()=>{
                    if access(&store,move |db|Ok(db.stop_requested(run_id)?)).await? {break End::Stopped;}
                    continue;
                },
                event=rx.recv()=>event,
            };
            match event {
                Some(ReplyEvent::ReplaceText(body)) => text = body,
                Some(ReplyEvent::Text(chunk)) => text.push_str(&chunk),
                Some(ReplyEvent::End(Ok(()))) => break End::Completed,
                Some(ReplyEvent::End(Err(nexmind::ollama::ReplyError::Idle(n)))) => {
                    reason = Some(nexmind::ollama::ReplyError::Idle(n).to_string());
                    break End::TimedOut(n);
                }
                Some(ReplyEvent::End(Err(e))) => {
                    reason = Some(e.to_string());
                    break End::Failed;
                }
                None => {
                    reason = Some("回复通道已关闭".into());
                    break End::Failed;
                }
            }
        };
        (input.anchor, end)
    } else {
        (None, End::Failed)
    };
    access(&store, move |db| {
        db.settle_turn_with_reason(run, anchor, end, &text, reason.as_deref())?;
        Ok(())
    })
    .await
}

pub(super) type Wake = mpsc::Sender<Option<tokio::sync::oneshot::Sender<()>>>;
pub(super) fn start(store: Store, engines: Arc<crate::service_models::Engines>) -> Wake {
    let (wake, mut changes) = mpsc::channel(16);
    tokio::spawn(async move {
        let mut active = JoinSet::new();
        let mut acknowledge: Option<tokio::sync::oneshot::Sender<()>> = None;
        loop {
            let due = access(&store, |db| {
                Ok(db.routine_tick(chrono::Utc::now().timestamp_millis())?)
            })
            .await
            .unwrap_or(Duration::from_secs(5));
            let mut retry = false;
            if active.len() < 4 {
                match access(&store, |db| Ok(db.pending_api_threads()?)).await {
                    Ok(pending) => {
                        for id in pending {
                            if active.len() == 4 {
                                break;
                            }
                            use nexmind::room_sends::RoomWork;
                            let pools = engines.clone();
                            let work = access(&store, move |db| {
                                let provider = match id {
                                    Thread::Bot(_) => None,
                                    Thread::Channel(_) => {
                                        pools.provider(db.model_connection()?).ok()
                                    }
                                };
                                let work = match id {
                                    Thread::Bot(thread) => {
                                        RoomWork::Claim(db.claim_api_queue(thread)?)
                                    }
                                    Thread::Channel(thread) => db.claim_room_work(
                                        thread,
                                        provider.as_ref().map(|p| p.scope()),
                                    )?,
                                };
                                Ok((work, provider))
                            })
                            .await;
                            match work {
                                Ok((RoomWork::Choose(decision), provider)) => {
                                    let store = store.clone();
                                    active.spawn(async move {
                                        let resolved = decision
                                            .resolve(provider.map(|p| p.as_ref().clone()))
                                            .await;
                                        access(&store, move |db| {
                                            Ok(db.finish_room_decision(resolved)?)
                                        })
                                        .await
                                    });
                                }
                                Ok((RoomWork::Claim(QueueClaim::Started(run)), _)) => {
                                    active.spawn(respond(store.clone(), engines.clone(), id, run));
                                }
                                Ok((RoomWork::Claim(QueueClaim::Empty | QueueClaim::Busy), _))
                                | Err(_) => retry = true,
                            }
                        }
                    }
                    Err(_) => retry = true,
                }
            }
            if let Some(send) = acknowledge.take() {
                let _ = send.send(());
            }
            tokio::select! {
                changed=changes.recv()=>match changed{Some(ack)=>acknowledge=ack,None=>break},
                result=active.join_next(), if !active.is_empty()=> {
                    if !matches!(result,Some(Ok(Ok(())))){eprintln!("会话运行结束时未能保存结果");}
                },
                _=tokio::time::sleep(if retry {due.min(Duration::from_millis(750))}else{due})=>{}
            }
        }
    });
    wake
}
