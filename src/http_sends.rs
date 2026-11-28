use super::*;
use axum::extract::rejection::JsonRejection;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SendBody {
    text: String,
    thread_id: Option<String>,
    reply_to_id: Option<String>,
    send_id: Option<String>,
    mode: Option<String>,
    follow_up: Option<String>,
}

pub(super) fn direct(raw: Option<&str>) -> Result<Option<i64>, HttpError> {
    raw.map(|s| match Thread::from_wire(s) {
        Some(Thread::Bot(id)) => Ok(id),
        _ => Err(tasks::invalid("threadId must be a direct task id")),
    })
    .transpose()
}

fn validate_send_id(id: Option<&str>) -> Result<(), HttpError> {
    if id.is_some_and(|s| {
        !(16..=80).contains(&s.len())
            || !s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    }) {
        return Err(tasks::invalid("sendId must be a client-generated id"));
    }
    Ok(())
}

pub(super) async fn send(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Result<Json<SendBody>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let Json(body) = body.map_err(|_| tasks::invalid("invalid text send"))?;
    let thread = direct(body.thread_id.as_deref())?;
    let reply = body
        .reply_to_id
        .as_deref()
        .map(|s| {
            Thread::Bot(0)
                .cursor(s)
                .ok_or_else(|| tasks::invalid("invalid replyToId"))
        })
        .transpose()?;
    let text = body.text.trim().to_owned();
    if text.is_empty() || text.contains('\0') {
        return Err(tasks::invalid("nonempty text without null bytes required"));
    }
    validate_send_id(body.send_id.as_deref())?;
    if body.mode.as_deref().is_some_and(|s| s != "chat")
        || body.follow_up.as_deref().is_some_and(|s| s != "queue")
    {
        return Err(tasks::invalid("unsupported send mode"));
    }
    let wake = state.direct_wake.clone();
    let Json(receipt) = tasks::database(state, move |db| {
        db.accept_direct_text(bot, thread, &text, body.send_id.as_deref(), reply)
    })
    .await?;
    let receipt = receipt.ok_or_else(|| {
        error(
            StatusCode::CONFLICT,
            "sendId already belongs to another message",
        )
    })?;
    if receipt["queued"] == true {
        let _ = wake.try_send(None);
    }
    Ok((StatusCode::ACCEPTED, Json(receipt)))
}

pub(super) async fn cancel(
    State(state): State<LocalState>,
    Path((bot, line)): Path<(i64, i64)>,
    body: Option<Json<Value>>,
) -> Result<Json<Value>, HttpError> {
    let thread = body
        .as_ref()
        .and_then(|b| b.get("threadId"))
        .map(|id| {
            id.as_str()
                .ok_or_else(|| tasks::invalid("invalid threadId"))
        })
        .transpose()?;
    let thread = direct(thread)?;
    tasks::database(state, move |db| {
        db.cancel_direct_send(bot, thread, line)?;
        Ok(json!({"ok":true}))
    })
    .await
}

pub(super) async fn cancel_room(
    State(state): State<LocalState>,
    Path((room, line)): Path<(i64, i64)>,
) -> Result<Json<Value>, HttpError> {
    tasks::database(state, move |db| {
        db.cancel_room_line(room, line)?;
        Ok(json!({"ok":true}))
    })
    .await
}

pub(super) async fn interrupt_owned(
    State(state): State<LocalState>,
    Path((kind, owner, raw)): Path<(String, i64, String)>,
) -> Result<Json<Value>, HttpError> {
    let thread = Thread::from_wire(&raw).ok_or_else(|| tasks::invalid("invalid thread"))?;
    tasks::database(state, move |db| {
        let actual = match (kind.as_str(), thread) {
            ("bot", Thread::Bot(id)) => db.direct_owner(id)?,
            ("channel", Thread::Channel(id)) => db.room_owner(id)?,
            _ => return Err(rusqlite::Error::QueryReturnedNoRows),
        };
        if actual != owner {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        if let Some(run) = db.live_runs()?.get(&thread) {
            db.stop_run(thread, *run)?;
        }
        Ok(json!({"ok":true}))
    })
    .await
}

pub(super) async fn stop_turns(
    State(state): State<LocalState>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    use nexmind::stop::StopResult;
    let invalid = || tasks::invalid("send all: true, or botIds: the bots whose work to stop");
    let Json(body) = body.map_err(|_| invalid())?;
    let object = body
        .as_object()
        .filter(|o| o.len() == 1)
        .ok_or_else(invalid)?;
    let ids = if object.get("all") == Some(&Value::Bool(true)) {
        None
    } else {
        let values = object
            .get("botIds")
            .and_then(Value::as_array)
            .filter(|a| (1..=1000).contains(&a.len()))
            .ok_or_else(invalid)?;
        Some(
            values
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 200)
                        .map(str::to_owned)
                        .ok_or_else(invalid)
                })
                .collect::<Result<_, _>>()?,
        )
    };
    let Json(result) = tasks::database(state, move |db| db.stop_bot_turns(ids)).await?;
    match result {
        StopResult::Accepted { bots, stopped } => {
            Ok(Json(json!({"botIds":bots,"stopped":stopped})))
        }
        StopResult::Missing(missing) => Err((
            StatusCode::NOT_FOUND,
            Json(
                json!({"error":format!("No such bot: {}.", missing.join(", ")),"missing":missing}),
            ),
        )),
    }
}

pub(super) async fn stop_line(
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let Json(body) = body.map_err(|_| tasks::invalid("expected a small JSON body"))?;
    let text = body
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| tasks::invalid("text must be a string"))?;
    Ok(Json(
        json!({"stop": text.encode_utf16().count() <= 2000 && nexmind::stop_words::classify(text,None).is_some()}),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct RoomBody {
    text: String,
    thread_id: Option<String>,
    reply_to_id: Option<String>,
    send_id: Option<String>,
    mode: Option<String>,
    mentions: Option<Vec<String>>,
}

pub(super) async fn room(
    State(state): State<LocalState>,
    Path(room): Path<i64>,
    body: Result<Json<RoomBody>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let Json(body) = body.map_err(|_| tasks::invalid("invalid channel message"))?;
    let text = body.text.trim();
    if text.is_empty() || text.contains('\0') {
        return Err(tasks::invalid("nonempty text without null bytes required"));
    }
    validate_send_id(body.send_id.as_deref())?;
    if body.mode.as_deref().is_some_and(|m| m != "chat") {
        return Err(tasks::invalid("unsupported channel mode"));
    }
    let thread = body
        .thread_id
        .as_deref()
        .map(|s| match Thread::from_wire(s) {
            Some(Thread::Channel(id)) => Ok(id),
            _ => Err(tasks::invalid("threadId must be a channel task id")),
        })
        .transpose()?;
    let quote = body
        .reply_to_id
        .as_deref()
        .map(|s| {
            Thread::Channel(0)
                .cursor(s)
                .ok_or_else(|| tasks::invalid("invalid replyToId"))
        })
        .transpose()?;
    let raw = body.mentions.unwrap_or_default();
    if raw.len() > 20
        || raw.iter().any(|s| {
            s.is_empty()
                || s.len() > 128
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
    {
        return Err(tasks::invalid(
            "mentions must be a list of up to 20 bot ids",
        ));
    }
    let picks = raw
        .iter()
        .filter_map(|s| s.parse::<i64>().ok())
        .collect::<Vec<_>>();
    let text = text.to_owned();
    let wake = state.direct_wake.clone();
    let engines = state.engines.clone();
    let Json(receipt) = tasks::database(state, move |db| {
        let provider = engines.provider(db.model_connection()?).ok();
        db.accept_room_text(
            room,
            thread,
            &text,
            body.send_id.as_deref(),
            quote,
            &picks,
            provider.as_ref().map(|p| p.scope()),
        )
    })
    .await?;
    let receipt = receipt.map_err(|reason| error(StatusCode::CONFLICT, &reason))?;
    let _ = wake.try_send(None);
    Ok((StatusCode::ACCEPTED, Json(receipt)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct EditBody {
    text: String,
    thread_id: Option<String>,
    send_id: Option<String>,
}

pub(super) async fn edit(
    State(state): State<LocalState>,
    Path((bot, message)): Path<(i64, String)>,
    body: Result<Json<EditBody>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let Json(body) = body.map_err(|_| tasks::invalid("invalid message edit"))?;
    let task = direct(body.thread_id.as_deref())?;
    let source = Thread::Bot(0)
        .cursor(&message)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such message"))?;
    let text = body.text.trim();
    if text.is_empty() || text.contains('\0') {
        return Err(tasks::invalid("nonempty text without null bytes required"));
    }
    validate_send_id(body.send_id.as_deref())?;
    let text = text.to_owned();
    tokio::spawn(async move {
        let store = state.store.clone();
        let engines = state.engines.clone();
        let Json(accepted) = tasks::database(state, move |db| {
            db.accept_direct_edit(bot, task, source, &text, body.send_id.as_deref())
        })
        .await?;
        let (receipt, run) = accepted.ok_or_else(|| {
            error(
                StatusCode::CONFLICT,
                "sendId already belongs to another message",
            )
        })?;
        if let Some(run) = run {
            tokio::spawn(crate::headless::respond(store, engines, run.thread(), run));
        }
        Ok((StatusCode::ACCEPTED, Json(receipt)))
    })
    .await
    .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "edit interrupted"))?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BranchBody {
    message_id: Option<String>,
    thread_id: Option<String>,
}

pub(super) async fn active_branch(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Result<Json<BranchBody>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let Json(body) = body.map_err(|_| tasks::invalid("invalid branch selection"))?;
    let task = direct(body.thread_id.as_deref())?;
    let version = body
        .message_id
        .as_deref()
        .and_then(|id| Thread::Bot(0).cursor(id))
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such message"))?;
    tasks::database(state, move |db| {
        let tip = db.switch_wire_version(bot, task, version)?;
        Ok(json!({"activeLeafId":tip}))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FreshBody {
    thread_id: Option<String>,
}

pub(super) async fn start_fresh(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Result<Json<FreshBody>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let Json(body) = body.map_err(|_| tasks::invalid("invalid conversation"))?;
    let task = direct(body.thread_id.as_deref())?;
    tasks::database(state, move |db| db.start_fresh(bot, task)).await
}
