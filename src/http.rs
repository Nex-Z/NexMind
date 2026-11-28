#[path = "http_inbox.rs"]
mod inbox;
#[path = "http_instances.rs"]
mod instances;
#[path = "http_jobs.rs"]
mod jobs;
#[path = "http_memory.rs"]
mod memory;
#[path = "http_notes.rs"]
mod notes;
#[path = "http_plugins.rs"]
mod plugins;
#[path = "http_projects.rs"]
mod projects;
#[path = "http_room_threads.rs"]
mod rooms;
#[path = "http_routines.rs"]
mod routines;
#[path = "http_sends.rs"]
mod sends;
#[path = "http_speech.rs"]
mod speech;
#[path = "http_live.rs"]
mod live;
#[path = "http_tasks.rs"]
mod tasks;
#[path = "http_teams.rs"]
mod teams;
#[path = "http_webhooks.rs"]
mod webhooks;
use axum::{
    Json, Router,
    extract::Request,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
};
use nexmind::{
    Workspace,
    history::{PAGE_SIZE, Thread},
    pages::Cursor,
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::Mutex;

#[derive(Clone)]
struct LocalState {
    ingress_port: Option<u16>,
    store: Arc<Mutex<Workspace>>,
    read_jobs: Arc<tokio::sync::Semaphore>,
    speech_jobs: Arc<tokio::sync::Semaphore>,
    live_call: live::Slot,
    engines: Arc<crate::service_models::Engines>,
    direct_wake: crate::headless::Wake,
    watch_jobs: Arc<Mutex<Option<tokio::sync::watch::Sender<()>>>>,
}

type HttpError = (StatusCode, Json<Value>);
fn error(status: StatusCode, message: &str) -> HttpError {
    (status, Json(json!({"error":message})))
}

fn local_request(headers: &HeaderMap, port: u16) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let allowed = host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}");
    allowed
        && headers
            .get(header::ORIGIN)
            .is_none_or(|v| v.as_bytes() == format!("http://{host}").as_bytes())
}

async fn local_access(
    State(port): State<u16>,
    req: Request,
    next: Next,
) -> Result<Response, HttpError> {
    let headers = req.headers();
    if !local_request(headers, port) {
        return Err(error(StatusCode::FORBIDDEN, "local requests only"));
    }
    if headers.contains_key("sec-fetch-site")
        || headers.contains_key("sec-fetch-dest")
        || (headers.contains_key(header::ORIGIN)
            && headers
                .get(header::UPGRADE)
                .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"websocket")))
    {
        return Err(error(
            StatusCode::UNAUTHORIZED,
            "local browser has no session",
        ));
    }
    Ok(next.run(req).await)
}

#[cfg(test)]
pub(super) fn routes(store: Workspace, port: u16) -> Router {
    service_routes(store, port, None).0
}

pub(super) fn service_routes(
    store: Workspace,
    port: u16,
    ingress_port: Option<u16>,
) -> (Router, Router) {
    let store = Arc::new(Mutex::new(store));
    let engines = Arc::new(crate::service_models::Engines::default());
    let direct_wake = crate::headless::start(store.clone(), engines.clone());
    let state = LocalState {
        ingress_port,
        store,
        engines,
        direct_wake,
        read_jobs: Arc::new(tokio::sync::Semaphore::new(2)),
        speech_jobs: Arc::new(tokio::sync::Semaphore::new(2)),
        live_call: Default::default(),
        watch_jobs: Default::default(),
    };
    let ingress = webhooks::router(state.clone());
    let control = Router::new()
        .route(
            "/api/teams/export",
            axum::routing::post(teams::export_backup),
        )
        .route(
            "/api/teams/import",
            axum::routing::post(teams::import).layer(axum::extract::DefaultBodyLimit::max(
                nexmind::team_backup::MAX_BYTES,
            )),
        )
        .route("/api/share/export", axum::routing::post(teams::export_bot))
        .route("/api/share/library", get(teams::local_library))
        .route(
            "/api/share/library/{slug}",
            axum::routing::delete(teams::local_library),
        )
        .route(
            "/api/share/{id}/library",
            axum::routing::post(teams::add_to_library),
        )
        .route(
            "/api/share/{id}",
            get(teams::draft).delete(teams::delete_draft),
        )
        .route(
            "/api/share/{id}/publish-repo",
            axum::routing::post(teams::publish_repo),
        )
        .route(
            "/api/share/{id}/publish",
            axum::routing::post(teams::publish_draft),
        )
        .route(
            "/api/share/{id}/save",
            axum::routing::post(teams::save_draft_folder),
        )
        .route("/api/share/{id}/download", get(teams::download_draft))
        .route(
            "/api/share/import",
            axum::routing::post(teams::share)
                .layer(axum::extract::DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route(
            "/api/section-context",
            get(teams::brief).put(teams::save_brief),
        )
        .route(
            "/api/sidebar-sections",
            get(teams::departments)
                .patch(teams::rename)
                .post(teams::assign)
                .put(teams::edit_members)
                .delete(teams::delete_department),
        )
        .route("/api/bots/{bot}/skills", get(plugins::skills))
        .route(
            "/api/bots/{bot}/skill-template",
            axum::routing::post(plugins::install),
        )
        .route(
            "/api/bots/{bot}/skills/{name}",
            get(plugins::skill)
                .patch(plugins::switch)
                .delete(plugins::remove),
        )
        .route("/api/mcp/servers", get(plugins::servers).post(plugins::add))
        .route(
            "/api/mcp/servers/{name}",
            axum::routing::delete(plugins::remove_server),
        )
        .route(
            "/api/mcp/servers/{name}/test",
            axum::routing::post(plugins::probe),
        )
        .route(
            "/api/bots/{bot}/mcp-servers",
            get(plugins::access).patch(plugins::grant),
        )
        .route("/api/instances", get(instances::list))
        .route(
            "/api/mcp/channels/{id}",
            axum::routing::patch(rooms::patch_mcp_channel),
        )
        .route(
            "/api/mcp/channels",
            axum::routing::post(rooms::create_mcp_channel),
        )
        .route("/api/mcp/fleet/bots", get(tasks::mcp_bots))
        .route(
            "/api/mcp/fleet/channels",
            get(|State(state): State<LocalState>| {
                tasks::database(state, |db| db.mcp_channel_list())
            }),
        )
        .route("/api/health/engines", get(instances::health))
        .route(
            "/api/instances/{id}/refresh-models",
            axum::routing::post(instances::refresh),
        )
        .route(
            "/api/routine-runs/{id}/cancel",
            axum::routing::post(routines::cancel),
        )
        .route(
            "/api/routine-runs/seen-all",
            axum::routing::post(routines::see_all),
        )
        .route(
            "/api/check-backs/{id}/cancel",
            axum::routing::post(routines::cancel_check),
        )
        .route("/api/routines", get(routines::list).post(routines::create))
        .route("/api/webhooks", get(webhooks::list).post(webhooks::create))
        .route(
            "/api/webhooks/{id}/test",
            axum::routing::post(webhooks::test),
        )
        .route("/api/webhooks/{id}/address", get(webhooks::address))
        .route(
            "/api/webhooks/{id}/rotate",
            axum::routing::post(webhooks::rotate),
        )
        .route(
            "/api/webhooks/{id}",
            axum::routing::patch(routines::update_webhook).delete(routines::delete_webhook),
        )
        .route(
            "/api/routines/{id}",
            axum::routing::patch(routines::update).delete(routines::delete),
        )
        .route("/api/routines/{id}/run", axum::routing::post(routines::run))
        .route(
            "/api/routine-runs/{id}/seen",
            axum::routing::post(routines::seen),
        )
        .route(
            "/api/stop-line",
            axum::routing::post(sends::stop_line).layer(axum::extract::DefaultBodyLimit::max(8192)),
        )
        .route(
            "/api/mcp/interrupt/{kind}/{owner}/{thread}",
            axum::routing::post(sends::interrupt_owned),
        )
        .route("/api/turns/stop", axum::routing::post(sends::stop_turns))
        .route("/api/bots/{bot}/memory/mine", get(memory::no_member_layer))
        .route(
            "/api/bots/{bot}/memory/mine/file",
            get(memory::no_member_layer)
                .put(memory::no_member_layer)
                .delete(memory::no_member_layer),
        )
        .route(
            "/api/bots/{bot}/memory/team",
            get(memory::no_team_session).post(memory::no_team_session),
        )
        .route(
            "/api/bots/{bot}/memory/team/{entry}",
            axum::routing::delete(memory::no_team_session),
        )
        .route(
            "/api/bots/{bot}/memory/thread/{thread}",
            get(notes::read).put(notes::write).delete(notes::clear),
        )
        .route(
            "/api/bots/{bot}/memory",
            get(memory::overview).put(memory::legacy),
        )
        .route(
            "/api/bots/{bot}/memory/file",
            get(memory::read).put(memory::write).delete(memory::remove),
        )
        .route("/api/profile/learned", get(memory::learned))
        .route("/api/bots/{bot}/soul", get(memory::soul))
        .route("/api/bots/{bot}/soul/apply-file", post(memory::apply_soul))
        .route(
            "/api/bots/{bot}/soul/discard-file",
            post(memory::discard_soul),
        )
        .route("/api/bots/{bot}/memory/upkeep", get(memory::upkeep))
        .route(
            "/api/bots/{bot}/memory/tidy",
            axum::routing::post(memory::tidy),
        )
        .route(
            "/api/profile/learned/{id}/remove",
            axum::routing::post(memory::remove_learned),
        )
        .route("/api/bots/{bot}/memory/journal", get(memory::journal))
        .route(
            "/api/bots/{bot}/memory/journal/{id}/revert",
            axum::routing::post(memory::revert),
        )
        .route(
            "/api/bots/{bot}/memory/open",
            axum::routing::post(memory::open_location),
        )
        .route("/api/inbox", get(inbox::view))
        .route("/api/inbox/count", get(inbox::count))
        .route("/api/inbox/read-all", axum::routing::post(inbox::read_all))
        .route("/api/inbox/{id}/{action}", axum::routing::post(inbox::mark))
        .route("/api/bots/{bot}/respond", axum::routing::post(bot_response))
        .route("/api/bots/{bot}/read", axum::routing::post(tasks::read))
        .route("/api/bots", axum::routing::post(tasks::create_bot))
        .route("/api/bots/{bot}", axum::routing::patch(tasks::main_thread))
        .route(
            "/api/bots/{bot}/start-fresh",
            axum::routing::post(sends::start_fresh),
        )
        .route(
            "/api/bots/{bot}/active-branch",
            axum::routing::post(sends::active_branch),
        )
        .route(
            "/api/bots/{bot}/messages/{message}/edit",
            axum::routing::post(sends::edit),
        )
        .route("/api/bots/{bot}/messages", axum::routing::post(sends::send))
        .route(
            "/api/bots/{bot}/queue/{line}",
            axum::routing::delete(sends::cancel),
        )
        .route(
            "/api/config",
            get(rooms::config)
                .put(rooms::update_config)
                .patch(rooms::update_config),
        )
        .route(
            "/api/threads/{thread}/respond",
            axum::routing::post(respond),
        )
        .route("/api/threads/{thread}/undo", axum::routing::post(undo))
        .route("/api/search", get(search))
        .route(
            "/api/groups/{room}/tasks/delete",
            axum::routing::post(rooms::bulk_delete),
        )
        .route(
            "/api/groups/{room}/tasks/{thread}/forks",
            axum::routing::post(rooms::fork),
        )
        .route(
            "/api/groups/{room}/queue/{line}",
            axum::routing::delete(sends::cancel_room),
        )
        .route(
            "/api/groups/{room}/messages",
            axum::routing::post(sends::room),
        )
        .route("/api/groups/{room}/holds", axum::routing::post(rooms::hold))
        .route("/api/groups/{room}/read", axum::routing::post(rooms::read))
        .route(
            "/api/groups/{room}",
            axum::routing::patch(rooms::mark_active),
        )
        .route("/api/groups/{room}/threads/summary", get(rooms::summary))
        .route(
            "/api/groups/{room}/tasks",
            axum::routing::post(rooms::create),
        )
        .route(
            "/api/groups/{room}/tasks/{thread}",
            axum::routing::post(rooms::switch)
                .patch(rooms::update)
                .delete(rooms::remove),
        )
        .route(
            "/api/bots/{bot}/tasks/delete",
            axum::routing::post(tasks::bulk_delete),
        )
        .route(
            "/api/bots/{bot}/projects",
            axum::routing::post(projects::create),
        )
        .route(
            "/api/bots/{bot}/projects/order",
            axum::routing::patch(projects::reorder),
        )
        .route(
            "/api/bots/{bot}/projects/{id}",
            axum::routing::patch(projects::update).delete(projects::remove),
        )
        .route(
            "/api/bots/{bot}/tasks/{thread}/forks",
            axum::routing::post(tasks::fork),
        )
        .route("/api/bots/{bot}/tasks", axum::routing::post(tasks::create))
        .route(
            "/api/bots/{bot}/tasks/{thread}",
            axum::routing::post(tasks::switch)
                .patch(tasks::update)
                .delete(tasks::remove),
        )
        .route("/api/bots/order", axum::routing::put(reorder_bots))
        .route("/api/threads/{thread}/job", get(jobs::job))
        .route("/api/threads/{thread}/messages", get(messages))
        .route(
            "/api/threads/{thread}/messages/{message}/reactions",
            axum::routing::post(react),
        )
        .route("/api/threads/{thread}/export", get(download))
        .route(
            "/api/edition",
            get(|| async { Json(json!({"edition":"oss","features":[]})) }),
        )
        .route("/api/tts/prepare", axum::routing::post(speech::prepare))
        .route("/api/tts/voices", get(speech::voices))
        .route(
            "/api/live/settings",
            axum::routing::patch(speech::save_live_settings),
        )
        .route("/api/tts/speak", axum::routing::post(speech::speak))
        .route("/api/live/session", axum::routing::post(live::start))
        .route("/api/live/call", get(live::current))
        .route("/api/live/call/end", axum::routing::post(live::end))
        .route_layer(middleware::from_fn_with_state(port, local_access))
        .with_state(state);
    (control, ingress)
}

async fn reorder_bots(
    State(state): State<LocalState>,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    use nexmind::bot_order::OrderError;
    let invalid = || {
        error(
            StatusCode::BAD_REQUEST,
            "botIds must be a non-empty array of distinct bot ids",
        )
    };
    let Json(body) = body.map_err(|_| invalid())?;
    let obj = body
        .as_object()
        .filter(|m| m.len() == 1)
        .ok_or_else(invalid)?;
    let rows = obj
        .get("botIds")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    let mut ids = Vec::with_capacity(rows.len());
    for row in rows {
        let id = row.as_str().filter(|v| !v.is_empty()).ok_or_else(invalid)?;
        let num = id
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0 && n.to_string() == id)
            .ok_or_else(|| error(StatusCode::BAD_REQUEST, &format!("unknown bot: {id}")))?;
        ids.push(num);
    }
    let mut db = state.store.lock_owned().await;
    let ordered = tokio::task::spawn_blocking(move || db.reorder_bots(&ids))
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "unable to reorder bots"))?
        .map_err(|e| match e {
            OrderError::Storage(_) => {
                error(StatusCode::INTERNAL_SERVER_ERROR, "unable to reorder bots")
            }
            _ => error(StatusCode::BAD_REQUEST, &e.to_string()),
        })?;
    Ok(Json(
        json!({"botIds":ordered.iter().map(i64::to_string).collect::<Vec<_>>()}),
    ))
}

async fn bot_response(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    let thread = body
        .get("threadId")
        .map(|v| v.as_str().ok_or_else(|| tasks::invalid("invalid threadId")))
        .transpose()?;
    let thread = sends::direct(thread)?;
    let Json(owner) =
        tasks::database(state.clone(), move |db| db.direct_send_thread(bot, thread)).await?;
    respond(State(state), Path(Thread::Bot(owner).wire_id()), Json(body)).await
}

async fn react(
    State(state): State<LocalState>,
    Path((raw, id)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    let thread = Thread::from_wire(&raw)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such conversation"))?;
    let number = thread
        .cursor(&id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such message"))?;
    let emoji = body["emoji"]
        .as_str()
        .and_then(nexmind::reactions::normalize)
        .ok_or_else(|| tasks::invalid("unknown emoji"))?;
    let on = body
        .get("on")
        .map(|v| {
            v.as_bool()
                .ok_or_else(|| tasks::invalid("on must be true or false"))
        })
        .transpose()?;
    let wake = state.direct_wake.clone();
    let mut result = tasks::database(state.clone(), move |db| {
        db.react(thread, number, emoji, on, true)
    })
    .await?;
    if result.0["delivery"] == "queued"
        && let Some(at) = result.0["message"]["reactions"][0]["at"].as_i64()
    {
        let (send, ack) = tokio::sync::oneshot::channel();
        if wake.try_send(Some(send)).is_ok()
            && matches!(
                tokio::time::timeout(std::time::Duration::from_secs(1), ack).await,
                Ok(Ok(()))
            )
        {
            let Json(delivery) =
                tasks::database(state, move |db| db.reaction_delivery(thread, number, at)).await?;
            result.0["delivery"] = json!(delivery);
        }
    } else if result.0["delivery"] == "answered" {
        let _ = wake.try_send(None);
    }
    Ok(result)
}
async fn undo(
    State(state): State<LocalState>,
    Path(raw): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    let thread = Thread::from_wire(&raw)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such conversation"))?;
    let request = body["requestId"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| tasks::invalid("missing requestId"))?
        .to_owned();
    let Json(result) =
        tasks::database(state, move |db| db.undo_routine_action(thread, &request)).await?;
    if result["stale"] == true {
        return Err(error(
            StatusCode::CONFLICT,
            "the routine was already removed",
        ));
    }
    Ok(Json(result))
}
async fn respond(
    State(state): State<LocalState>,
    Path(raw): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    let thread = Thread::from_wire(&raw)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such conversation"))?;
    if matches!(body["behavior"].as_str(), Some("allow" | "deny")) {
        let request = body["requestId"]
            .as_str()
            .ok_or_else(|| tasks::invalid("missing requestId"))?
            .to_owned();
        let allow = body["behavior"] == "allow";
        let Json(applied) = tasks::database(state, move |db| {
            db.decide_codex_approval(thread, &request, allow)
        })
        .await?;
        return if applied {
            Ok(Json(json!({"ok":true})))
        } else {
            Err(error(
                StatusCode::CONFLICT,
                "approval is no longer available",
            ))
        };
    }
    if body["behavior"] != "answer" {
        return Err(tasks::invalid("question requires an answer"));
    }
    let request = body["requestId"]
        .as_str()
        .ok_or_else(|| tasks::invalid("missing requestId"))?
        .to_owned();
    if body["dismiss"] == true || body["message"] == nexmind::questions::DISMISS_MESSAGE {
        let Json(closed) =
            tasks::database(state, move |db| db.dismiss_question(thread, &request)).await?;
        return if closed {
            Ok(Json(json!({"ok":true,"dismissed":true})))
        } else {
            Err(error(
                StatusCode::CONFLICT,
                "answer this question before dismissing it",
            ))
        };
    }
    let answer = body["message"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| tasks::invalid("a question answer is required"))?
        .to_owned();
    let wake = state.direct_wake.clone();
    let response = tasks::database(state, move |db| {
        db.answer_via_service(thread, &request, &answer)
    })
    .await?;
    if response.0["queued"] == true {
        let _ = wake.try_send(None);
    }
    Ok(response)
}

async fn search(
    State(state): State<LocalState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<([(header::HeaderName, &'static str); 1], Json<Value>), HttpError> {
    let missing = || error(StatusCode::NOT_FOUND, "no such conversation");
    let failed = || {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to search conversations",
        )
    };
    let scope = query
        .get("threadId")
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(|v| Thread::from_wire(v).ok_or_else(missing))
        .transpose()?;
    let limit = query
        .get("limit")
        .filter(|v| !v.is_empty())
        .map_or(40, |v| {
            v.trim().parse::<f64>().unwrap_or(1.).max(1.).min(100.) as usize
        });
    let text = query.get("q").cloned().unwrap_or_default();
    let permit = state
        .read_jobs
        .acquire_owned()
        .await
        .map_err(|_| failed())?;
    let path = state.store.lock().await.search_path().ok_or_else(failed)?;
    let (cancel, receiver) = tokio::sync::oneshot::channel::<()>();
    let hits = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        nexmind::search::scoped_search(path, &text, scope, limit, || cancel.is_closed())
    })
    .await
    .map_err(|_| failed())?
    .map_err(|_| failed())?;
    drop(receiver);
    let db = state.store.lock_owned().await;
    let result = tokio::task::spawn_blocking(move || db.wire_search_hits(scope, hits))
        .await
        .map_err(|_| failed())?
        .map_err(|_| failed())?
        .ok_or_else(missing)?;
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(result)))
}

async fn download(
    State(state): State<LocalState>,
    Path(raw): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, HttpError> {
    use std::io::{BufWriter, Seek};
    use tokio_util::io::ReaderStream;
    let missing = || error(StatusCode::NOT_FOUND, "no such conversation");
    let internal = || {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to export conversation",
        )
    };
    let thread = Thread::from_wire(&raw).ok_or_else(missing)?;
    let permit = state
        .read_jobs
        .acquire_owned()
        .await
        .map_err(|_| internal())?;
    let db = state.store.lock_owned().await;
    let snapshot = tokio::task::spawn_blocking(move || db.stored_transcript(thread))
        .await
        .map_err(|_| internal())?
        .map_err(|_| internal())?
        .ok_or_else(missing)?;
    let json = match query
        .get("format")
        .map(String::as_str)
        .unwrap_or("markdown")
    {
        "markdown" => false,
        "json" => true,
        _ => {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "format must be markdown or json",
            ));
        }
    };
    let filename = snapshot.download_name(json);
    let file = tokio::task::spawn_blocking(
        move || -> Result<_, Box<dyn std::error::Error + Send + Sync>> {
            let _permit = permit;
            let mut file = tempfile::tempfile()?;
            snapshot.write_download(BufWriter::new(&mut file), json)?;
            file.rewind()?;
            Ok(file)
        },
    )
    .await
    .map_err(|_| internal())?
    .map_err(|_| internal())?;
    let stream = ReaderStream::new(tokio::fs::File::from_std(file));
    Response::builder()
        .header(
            header::CONTENT_TYPE,
            if json {
                "application/json"
            } else {
                "text/markdown; charset=utf-8"
            },
        )
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{filename}\""),
        )
        .header(header::CACHE_CONTROL, "private, no-store")
        .body(axum::body::Body::from_stream(stream))
        .map_err(|_| internal())
}

async fn messages(
    State(state): State<LocalState>,
    Path(raw): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<([(header::HeaderName, &'static str); 1], Json<Value>), HttpError> {
    let missing_message = || error(StatusCode::NOT_FOUND, "no such message");
    let missing_thread = || error(StatusCode::NOT_FOUND, "no such conversation");
    let thread = Thread::from_wire(&raw).ok_or_else(missing_thread)?;
    let size = match query.get("limit").map(|v| v.trim()) {
        Some("") => 0,
        Some(raw) => raw
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0. && n.fract() == 0.)
            .map(|n| n.min(200.) as usize)
            .ok_or_else(|| {
                error(
                    StatusCode::BAD_REQUEST,
                    "limit must be a non-negative whole number",
                )
            })?,
        None => PAGE_SIZE,
    };
    let cursor = match (
        query.get("before").filter(|s| !s.is_empty()),
        query.get("around").filter(|s| !s.is_empty()),
    ) {
        (Some(_), Some(_)) => {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "before and around cannot be combined",
            ));
        }
        (Some(s), None) => Cursor::Before(thread.cursor(s).ok_or_else(missing_message)?),
        (None, Some(s)) => Cursor::Around(thread.cursor(s).ok_or_else(missing_message)?),
        (None, None) => Cursor::Tail,
    };
    let db = state.store.lock_owned().await;
    let internal = || {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to read conversation",
        )
    };
    let result = tokio::task::spawn_blocking(move || db.wire_page(thread, cursor, size))
        .await
        .map_err(|_| internal())?;
    let value = match result {
        Ok(Some(page)) => page,
        Ok(None) => return Err(missing_thread()),
        Err(rusqlite::Error::QueryReturnedNoRows) => return Err(missing_message()),
        Err(_) => return Err(internal()),
    };
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(value)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexmind::channel::Channel;

    #[tokio::test]
    async fn delete_webhook_through_local_management_listener()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.sqlite3");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let (hook, secret) =
            db.create_webhook(json!({"botId":bot.to_string(),"name":"Door","prompt":""}))?;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let app = routes(Workspace::open(&path)?, addr.port());
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let url = format!(
            "http://{addr}/api/webhooks/{}",
            hook["id"].as_str().unwrap()
        );
        let client = reqwest::Client::builder().no_proxy().build()?;
        let reply = client
            .patch(&url)
            .json(&json!({"name":"Doorbell","payloadFilter":{"action":"open"}}))
            .send()
            .await?;
        assert_eq!(reply.status(), 200);
        assert_eq!(
            reply.json::<Value>().await?["webhook"]["endpointId"],
            hook["endpointId"]
        );
        let reply = client
            .patch(&url)
            .json(&json!({"name":"Front door","id":"different"}))
            .send()
            .await?;
        let updated = reply.json::<Value>().await?;
        assert_eq!(
            updated["webhook"]["payloadFilter"],
            json!({"action":"open"})
        );
        assert_eq!(updated["webhook"]["id"], hook["id"]);
        assert_eq!(
            client
                .patch(&url)
                .json(&json!({"name":"bad","maxPendingRuns":51}))
                .send()
                .await?
                .status(),
            400
        );
        assert_eq!(db.webhook_definitions()?[0]["name"], "Front door");
        let cleared = client
            .patch(&url)
            .json(&json!({"payloadFilter":null}))
            .send()
            .await?
            .json::<Value>()
            .await?;
        assert!(cleared["webhook"].get("payloadFilter").is_none());
        assert_eq!(
            client
                .delete(&url)
                .header("sec-fetch-site", "cross-site")
                .send()
                .await?
                .status(),
            401
        );
        assert!(db.authorize_webhook(hook["endpointId"].as_str().unwrap(), &secret)?);
        let reply = client.delete(&url).send().await?;
        assert_eq!(reply.status(), 200);
        assert_eq!(reply.json::<Value>().await?, json!({"ok":true}));
        assert!(!db.authorize_webhook(hook["endpointId"].as_str().unwrap(), &secret)?);
        assert_eq!(client.delete(&url).send().await?.status(), 404);
        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn answered_card_is_thread_scoped_and_idempotent_through_http()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("questions.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        db.create_bot("Reviewer")?;
        let thread = Thread::Bot(bot);
        db.send(bot, "prepare report")?;
        let run = db.start_turn(thread, nexmind::room::Turn::single(bot))?;
        db.end_turn(
            run,
            Some(1),
            nexmind::jobs::End::Completed,
            "NEEDS INPUT: Which month?",
        )?;
        let request = db
            .history(thread, None)?
            .messages
            .pop()
            .unwrap()
            .question
            .unwrap()
            .request;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let app = routes(Workspace::open(&path)?, addr.port());
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let client = reqwest::Client::builder().no_proxy().build()?;
        let base = format!("http://{addr}/api/threads/bot-{bot}/respond");
        let payload = json!({"requestId":request,"behavior":"answer","message":"May"});
        let dismiss = json!({"requestId":request,"behavior":"answer","dismiss":true});
        assert_eq!(
            client.post(&base).json(&dismiss).send().await?.status(),
            409
        );
        assert_eq!(
            client
                .post(format!("http://{addr}/api/threads/bot-2/respond"))
                .json(&payload)
                .send()
                .await?
                .status(),
            404
        );
        assert_eq!(
            client
                .post(&base)
                .json(&json!({"requestId":request,"behavior":"answer","message":" "}))
                .send()
                .await?
                .status(),
            400
        );
        assert_eq!(
            db.job_view(thread, "all", 0, true)?.unwrap()["state"],
            "needs-input"
        );
        let (a, b) = tokio::join!(
            client.post(&base).json(&payload).send(),
            client.post(&base).json(&payload).send()
        );
        let results = [a?.json::<Value>().await?, b?.json::<Value>().await?];
        assert!(results.iter().all(|v| v["outcome"] == "answered"));
        assert_eq!(
            results.iter().filter(|v| v.get("queued").is_some()).count(),
            1
        );
        assert_eq!(
            db.job_view(thread, "all", 0, true)?.unwrap()["needsInput"],
            json!([])
        );
        assert_eq!(client.post(&base).json(&json!({"requestId":request,"behavior":"answer","message":nexmind::questions::DISMISS_MESSAGE})).send().await?.json::<Value>().await?["dismissed"],true);
        assert_eq!(
            client.post(&base).json(&dismiss).send().await?.status(),
            409
        );
        let wire = db.wire_page(thread, Cursor::Tail, 10)?.unwrap();
        assert_eq!(wire["messages"][1]["card"]["answeredText"], "May");
        assert_eq!(wire["messages"][1]["card"]["dismissed"], true);
        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn search_returns_scoped_unicode_spans_and_current_owners()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        db.create_bot("Reviewer")?;
        let room = db.create_channel(&Channel {
            name: "Room".into(),
            members: vec![bot],
            instructions: String::new(),
            folder: String::new(),
        })?;
        db.send(bot, "🙂 讨论 İSTANBUL   10%_\\ today")?;
        db.save_room_reply(room, bot, "📌 讨论 İSTANBUL   10%_\\ again")?;
        db.send_channel(room, "decoy 讨论 İSTANBUL   100xx")?;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let router = routes(Workspace::open(&path)?, addr.port());
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let client = reqwest::Client::builder().no_proxy().build()?;
        let url = format!("http://{addr}/api/search");
        let q = "i\u{307}stanbul   10%_\\";
        let read = |scope: &str, limit: &str| {
            client
                .get(&url)
                .query(&[("q", q), ("threadId", scope), ("limit", limit)])
                .send()
        };
        let response = read("", "").await?;
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let value = response.json::<Value>().await?;
        let hits = value["hits"].as_array().unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0]["groupId"], room.to_string());
        assert_eq!(hits[0]["from"], "Writer");
        assert_eq!(hits[0]["messageId"], "room-1");
        assert_eq!(hits[0]["role"], "bot");
        assert_eq!(hits[1]["role"], "user");
        assert_eq!(hits[1]["botId"], bot.to_string());
        for row in hits {
            assert!(row["at"].is_i64());
            let snippet: Vec<_> = row["snippet"].as_str().unwrap().encode_utf16().collect();
            let start = row["matchStart"].as_u64().unwrap() as usize;
            let length = row["matchLength"].as_u64().unwrap() as usize;
            assert_eq!(
                String::from_utf16(&snippet[start..start + length])?,
                "İSTANBUL 10%_\\"
            );
            assert_eq!(row["onActivePath"], true);
        }
        assert_eq!(
            read("bot-1", "0").await?.json::<Value>().await?["hits"][0]["threadId"],
            "bot-1"
        );
        assert_eq!(
            read("", "bogus").await?.json::<Value>().await?["hits"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(read("bot-999", "").await?.status(), 404);
        assert_eq!(
            client.get(&url).send().await?.json::<Value>().await?,
            json!({"hits":[]})
        );
        let before_archive = nexmind::search::search(path.clone(), q, || false)?;
        db.archive_bot(bot)?;
        assert_eq!(
            db.wire_search_hits(None, before_archive)?.unwrap()["hits"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(read("bot-1", "").await?.status(), 404);
        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn downloads_cover_whole_thread_and_close_unfinished_markdown()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("workspace.sqlite3");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Coder / 组")?;
        let other = db.create_bot("其他")?;
        let room = db.create_channel(&Channel {
            name: "Review".into(),
            members: vec![bot],
            instructions: String::new(),
            folder: String::new(),
        })?;
        for i in 0..226 {
            db.send(bot, &format!("line {i}"))?;
        }
        db.save_reply(bot, "Example\n\n```js\nconst n = 42;")?;
        db.send_text(Thread::Bot(bot), "Please use Rust.", Some(227))?;
        db.save_room_reply(room, bot, "room only")?;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let router = routes(Workspace::open(&path)?, addr.port());
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let client = reqwest::Client::builder().no_proxy().build()?;
        let read = |path: &str| {
            client
                .get(format!("http://{addr}/api/threads/{path}"))
                .send()
        };
        let md = read("bot-1/export").await?;
        assert_eq!(
            md.headers()[header::CONTENT_DISPOSITION],
            "attachment; filename=\"Coder.md\""
        );
        assert_eq!(
            md.headers()[header::CONTENT_TYPE],
            "text/markdown; charset=utf-8"
        );
        let md = md.text().await?;
        assert!(md.starts_with("# Coder / 组\n\n**User:**\n\nline 0\n"));
        assert!(md.ends_with("const n = 42;\n```\n\n**User:**\n\nPlease use Rust.\n"));
        let data: Value = read("bot-1/export?format=json").await?.json().await?;
        assert_eq!(data["messages"].as_array().unwrap().len(), 228);
        assert_eq!(data["messages"][227]["replyToId"], "dm-227");
        let page: Value = read("bot-1/messages?limit=2").await?.json().await?;
        assert_eq!(data["messages"][227], page["messages"][1]);
        let r = read("bot-2/export?format=json").await?;
        assert_eq!(
            r.headers()[header::CONTENT_DISPOSITION],
            "attachment; filename=\"conversation.json\""
        );
        assert_eq!(r.json::<Value>().await?["messages"], json!([]));
        assert_eq!(
            read("channel-1/export").await?.text().await?,
            "# Review\n\n**Coder / 组:**\n\nroom only\n"
        );
        assert_eq!(read("bot-1/export?format=html").await?.status(), 400);
        db.archive_bot(bot)?;
        assert_eq!(read("bot-1/export?format=html").await?.status(), 404);
        assert_eq!(read("bot-999/export").await?.status(), 404);
        assert!(other > bot);
        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn local_history_pages_share_the_desktop_database()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("workspace.sqlite3");
        let mut desktop = Workspace::open(&path)?;
        let bot = desktop.create_bot("Reviewer")?;
        let room = desktop.create_channel(&Channel {
            name: "Work".into(),
            members: vec![bot],
            instructions: String::new(),
            folder: String::new(),
        })?;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let routes = routes(Workspace::open(&path)?, addr.port());
        let server = tokio::spawn(async move { axum::serve(listener, routes).await });
        desktop.send(bot, "private memo")?;
        for index in 1..=245 {
            desktop.send_channel(room, &format!("line {index}"))?;
        }
        desktop.send_text(Thread::Channel(room), "follow-up", Some(24))?;
        desktop.save_room_reply(room, bot, "received")?;
        let client = reqwest::Client::builder().no_proxy().build()?;
        let url = format!(
            "http://{addr}/api/threads/{}/messages",
            Thread::Channel(room).wire_id()
        );
        let read = |q: &str| client.get(format!("{url}{q}")).send();
        let latest = read("").await?;
        assert_eq!(latest.headers()[header::CACHE_CONTROL], "private, no-store");
        let page: Value = latest.json().await?;
        let rows = page["messages"].as_array().unwrap();
        assert_eq!(rows.len(), 50);
        assert_eq!(rows[48]["replyToId"], "room-24");
        assert_eq!(rows[49]["from"]["name"], "Reviewer");
        assert_eq!(rows[49]["parentId"], rows[48]["id"]);
        assert!(rows[49]["at"].is_i64());
        assert_eq!(page["activeLeafId"], rows[49]["id"]);
        let wide: Value = read("?limit=250&before=room-242").await?.json().await?;
        assert_eq!(wide["messages"].as_array().unwrap().len(), 200);
        assert_eq!(wide["messages"][0]["text"], "line 42");
        let centered: Value = read("?limit=3&around=room-42").await?.json().await?;
        assert_eq!(centered["messages"][1]["text"], "line 42");
        for (q, expected) in [
            ("?limit=0", true),
            ("?limit=0&before=room-1", false),
            ("?limit=0&around=room-1", true),
        ] {
            let page: Value = read(q).await?.json().await?;
            assert_eq!(page["messages"], json!([]));
            assert_eq!(page["hasMore"], expected);
        }
        for (q, code) in [
            ("?limit=-1", 400),
            ("?limit=0.7", 400),
            ("?before=room-1&around=room-1", 400),
            ("?before=dm-1", 404),
            ("?around=room-900", 404),
        ] {
            assert_eq!(read(q).await?.status().as_u16(), code);
        }
        assert_eq!(
            client
                .get(&url)
                .header("Origin", "http://example.test")
                .send()
                .await?
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            client
                .get(&url)
                .header("Host", "example.test")
                .send()
                .await?
                .status(),
            StatusCode::FORBIDDEN
        );
        let direct: Value = client
            .get(format!("http://{addr}/api/threads/bot-{bot}/messages"))
            .send()
            .await?
            .json()
            .await?;
        assert_eq!(direct["messages"][0]["text"], "private memo");
        let edition = format!("http://{addr}/api/edition");
        assert_eq!(
            client.get(&edition).send().await?.json::<Value>().await?,
            json!({"edition":"oss","features":[]})
        );
        for url in [&edition, &url] {
            assert_eq!(
                client
                    .get(url)
                    .header("Sec-Fetch-Site", "same-origin")
                    .send()
                    .await?
                    .status(),
                StatusCode::UNAUTHORIZED
            );
        }
        server.abort();
        Ok(())
    }
}
