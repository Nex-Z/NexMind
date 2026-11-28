use super::*;
use axum::extract::rejection::JsonRejection;
use futures_util::{SinkExt, StreamExt};
use nexmind::speech::{
    LiveCallRecord,
    delegation::DelegationTranscript,
    webrtc::{LiveWebRtc, SpokenTranscript},
};
use serde::Deserialize;
use std::{
    collections::{HashSet, VecDeque},
    sync::Mutex as SyncMutex,
    time::Duration,
};
use tokio::{
    sync::{Notify, watch},
    time::{Instant, sleep_until, timeout},
};
use tokio_tungstenite::tungstenite::Message;

#[derive(Clone, Default)]
pub(super) struct Slot(Arc<SyncMutex<Option<Call>>>);

struct Call {
    id: String,
    view: Value,
    cancel: Arc<Notify>,
    ended: watch::Sender<Option<Value>>,
    sideband_started: bool,
}

struct Reservation {
    slot: Slot,
    id: String,
    cancel: Arc<Notify>,
    handed_off: bool,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if !self.handed_off {
            let mut slot = self.slot.0.lock().unwrap();
            if slot.as_ref().is_some_and(|call| call.id == self.id) {
                slot.take();
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Offer {
    bot_id: String,
    thread_id: Option<String>,
    client: String,
    sdp: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct EndCall {
    call_id: String,
}

pub(super) async fn start(
    State(state): State<LocalState>,
    body: Result<Json<Offer>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let Json(offer) = body.map_err(|_| tasks::invalid("实时通话请求无效"))?;
    let bot = offer
        .bot_id
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| tasks::invalid("实时通话机器人标识无效"))?;
    let requested = sends::direct(offer.thread_id.as_deref())?;
    if !matches!(offer.client.as_str(), "desktop" | "web" | "ios" | "android")
        || offer.sdp.trim().is_empty()
        || offer.sdp.len() > 64 * 1024
    {
        return Err(tasks::invalid("实时通话请求无效"));
    }
    let Json((thread, transport, instructions, input)) = tasks::database(state.clone(), move |db| {
        let thread = Thread::Bot(db.direct_send_thread(bot, requested)?);
        let profile = db.bot_profile(bot)?;
        let page = db.history(thread, None)?;
        let mut input = Vec::new();
        for entry in page.messages.iter().rev().filter(|entry| {
            !entry.server_card && entry.question.is_none() && !entry.text.trim().is_empty()
        }).take(8) {
            let (text, _) = db.transcript_files(thread, &entry.text)?;
            let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(600).collect();
            if !text.is_empty() {
                input.push(json!({
                    "type":"message",
                    "role": if entry.assistant {"assistant"} else {"user"},
                    "content":[{"type": if entry.assistant {"output_text"} else {"input_text"}, "text":text}]
                }));
            }
        }
        input.reverse();
        let instructions = format!(
            "你是 {}，在用户设备上的 NexMind 中进行实时语音交流。保持简洁。需要工具或工作区操作时，请交给当前会话的代理，不要声称未经确认的操作已完成。",
            profile.name
        );
        Ok((thread, db.live_webrtc(), instructions, input))
    }).await?;
    let transport = transport.map_err(|failure| {
        let status = StatusCode::from_u16(failure.status).unwrap_or(StatusCode::BAD_GATEWAY);
        if status == StatusCode::CONFLICT {
            (
                status,
                Json(json!({"error":failure.message,"needsKey":true})),
            )
        } else {
            error(status, failure.message)
        }
    })?;
    let call_id = uuid::Uuid::new_v4().to_string();
    let call = json!({
        "callId":call_id, "botId":bot.to_string(), "threadId":thread.wire_id(),
        "client":offer.client, "voice":transport.voice(), "status":"connecting",
        "startedAt":chrono::Utc::now().timestamp_millis(),
    });
    let cancel = Arc::new(Notify::new());
    {
        let mut slot = state.live_call.0.lock().unwrap();
        if let Some(current) = slot.as_ref() {
            return Err((
                StatusCode::CONFLICT,
                Json(json!({"error":"实时通话正在进行","activeCall":current.view})),
            ));
        }
        *slot = Some(Call {
            id: call_id.clone(),
            view: call,
            cancel: cancel.clone(),
            ended: watch::channel(None).0,
            sideband_started: false,
        });
    }
    let mut reservation = Reservation {
        slot: state.live_call.clone(),
        id: call_id,
        cancel,
        handed_off: false,
    };
    let answer = tokio::select! {
        biased;
        _ = reservation.cancel.notified() => return Err(error(StatusCode::SERVICE_UNAVAILABLE, "实时通话已取消")),
        result = transport.exchange_offer(&offer.sdp, &instructions, &input) =>
            result.map_err(|failure| error(StatusCode::from_u16(failure.status).unwrap_or(StatusCode::BAD_GATEWAY), failure.message))?,
    };
    let view = {
        let mut slot = reservation.slot.0.lock().unwrap();
        slot.as_mut()
            .filter(|call| call.id == reservation.id)
            .map(|call| {
                call.view["startedAt"] = json!(chrono::Utc::now().timestamp_millis());
                call.sideband_started = true;
                call.view.clone()
            })
    };
    // Even if end won the race with the SDP answer, attach once to close that
    // provider session. The task can only update a slot with the same call id.
    tokio::spawn(run_sideband(
        state,
        bot,
        thread,
        reservation.id.clone(),
        reservation.cancel.clone(),
        transport,
        answer.session_id,
    ));
    let view = view.ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "实时通话已取消"))?;
    reservation.handed_off = true;
    Ok((
        StatusCode::CREATED,
        Json(json!({"call":view,"transport":{"type":"webrtc","sdp":answer.sdp}})),
    ))
}

pub(super) async fn current(State(state): State<LocalState>) -> Json<Value> {
    let slot = state.live_call.0.lock().unwrap();
    Json(json!({"call":slot.as_ref().map(|call| &call.view)}))
}

pub(super) async fn end(
    State(state): State<LocalState>,
    body: Result<Json<EndCall>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let Json(body) = body.map_err(|_| tasks::invalid("实时通话请求无效"))?;
    if body.call_id.is_empty() || body.call_id.len() > 120 {
        return Err(tasks::invalid("实时通话标识无效"));
    }
    let mut ended = {
        let mut slot = state.live_call.0.lock().unwrap();
        let call = slot
            .as_mut()
            .filter(|call| call.id == body.call_id)
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "实时通话不存在"))?;
        call.cancel.notify_one();
        if !call.sideband_started {
            return Ok(Json(
                json!({"call":finish(slot.take().unwrap(), "hung-up", chrono::Utc::now().timestamp_millis())}),
            ));
        }
        call.view["status"] = json!("ending");
        call.ended.subscribe()
    };
    let view = ended
        .wait_for(Option::is_some)
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "实时通话结束操作已中断"))?;
    Ok(Json(json!({"call":view.as_ref()})))
}

fn finish(mut call: Call, reason: &'static str, ended_at: i64) -> Value {
    call.view["status"] = json!("ended");
    call.view["endedAt"] = json!(ended_at);
    call.view["endReason"] = json!(reason);
    call.ended.send_replace(Some(call.view.clone()));
    call.view
}

async fn run_sideband(
    state: LocalState,
    bot: i64,
    thread: Thread,
    id: String,
    cancel: Arc<Notify>,
    transport: LiveWebRtc,
    session_id: String,
) {
    let (reason, attached, seconds, transcript) =
        sideband(&state, thread, &id, &cancel, &transport, &session_id).await;
    let call = {
        let mut slot = state.live_call.0.lock().unwrap();
        slot.as_ref()
            .is_some_and(|call| call.id == id)
            .then(|| slot.take().unwrap())
    };
    let Some(call) = call else { return };
    let reason = if reason == "sideband-lost" && call.view["status"] == "ending" {
        "hung-up"
    } else {
        reason
    };
    let ended_at = chrono::Utc::now().timestamp_millis();
    if attached && let Thread::Bot(thread_id) = thread {
        let started_at = call.view["startedAt"].as_i64().unwrap_or(ended_at);
        let record = LiveCallRecord {
            call_id: id,
            bot_id: bot.to_string(),
            client: call.view["client"].as_str().unwrap_or_default().to_owned(),
            started_at,
            ended_at,
            seconds: seconds.unwrap_or_else(|| {
                ended_at
                    .saturating_sub(started_at)
                    .max(0)
                    .saturating_add(500) as u64
                    / 1000
            }),
            end_reason: reason.to_owned(),
            spoken: transport.redact_spoken(transcript),
        };
        if tasks::database(state, move |db| {
            db.record_live_call(bot, thread_id, &record)
        })
        .await
        .is_err()
        {
            eprintln!("保存实时通话记录失败");
        }
    }
    finish(call, reason, ended_at);
}

async fn sideband(
    state: &LocalState,
    thread: Thread,
    id: &str,
    cancel: &Notify,
    transport: &LiveWebRtc,
    session_id: &str,
) -> (&'static str, bool, Option<u64>, SpokenTranscript) {
    let mut transcript = SpokenTranscript::default();
    let mut heard = DelegationTranscript::default();
    let mut delegations: VecDeque<(Instant, String, f64)> = VecDeque::new();
    let mut seen_delegations = HashSet::new();
    let Ok(mut socket) = transport.attach(session_id).await else {
        return ("sideband-lost", false, None, transcript);
    };
    let mut deadline = Some(Instant::now() + Duration::from_secs(10));
    let interval = Duration::from_secs(15);
    let mut idle_checks = tokio::time::interval_at(Instant::now() + interval, interval);
    idle_checks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_activity = Instant::now();
    let mut closing = None;
    let mut seconds = None;
    let reason = loop {
        let requested_close = tokio::select! {
            biased;
            _ = cancel.notified(), if closing.is_none() => Some("hung-up"),
            _ = async { if let Some((at, _, _)) = delegations.front() { sleep_until(*at).await } },
                if closing.is_none() && !delegations.is_empty() => {
                let (_, delegation, offset) = delegations.pop_front().unwrap();
                let request = heard.take(offset);
                if !request.without_echo.is_empty() {
                    let call_id = id.to_owned();
                    let result = tasks::database(state.clone(), move |db| {
                        db.enqueue_live_delegation(thread, &call_id, &delegation, &request.text)
                    }).await;
                    if matches!(result, Ok(Json(true))) {
                        let _ = state.direct_wake.try_send(None);
                    }
                }
                None
            }
            _ = idle_checks.tick(), if closing.is_none() => {
                let elapsed = last_activity.elapsed();
                let status = timeout(Duration::from_secs(2), tasks::database(state.clone(), move |db| {
                    Ok((db.live_idle_minutes()?, db.turn_running(thread).unwrap_or(true)))
                })).await;
                match status {
                    Ok(Ok(Json((_, true)))) => {
                        last_activity = Instant::now();
                        None
                    }
                    Ok(Ok(Json((minutes, false)))) if elapsed >= Duration::from_secs(minutes * 60) => Some("idle"),
                    _ => None,
                }
            }
            _ = async { if let Some(end) = deadline { sleep_until(end).await } }, if deadline.is_some() => {
                break closing.unwrap_or("sideband-lost");
            }
            message = socket.next() => {
                let Some(Ok(message)) = message else {
                    break closing.unwrap_or("sideband-lost");
                };
                if message.is_close() {
                    break closing.unwrap_or("sideband-lost");
                }
                let Message::Text(text) = message else { continue };
                let Ok(event) = serde_json::from_str::<Value>(&text) else { continue };
                match event["type"].as_str() {
                    Some("session.started") if closing.is_none() && deadline.is_some() => {
                        deadline = None;
                        last_activity = Instant::now();
                        let mut slot = state.live_call.0.lock().unwrap();
                        if let Some(call) = slot.as_mut().filter(|call| call.id == id && call.view["status"] == "connecting") {
                            call.view["status"] = json!("live");
                        }
                    }
                    Some("session.input_transcript.delta") => {
                        last_activity = Instant::now();
                        if let Some(delta) = event["delta"].as_str() {
                            heard.input(delta, event["start_ms"].as_f64(), event["end_ms"].as_f64());
                        }
                    }
                    Some("session.output_transcript.delta") => {
                        last_activity = Instant::now();
                        heard.output(event["start_ms"].as_f64(), event["end_ms"].as_f64());
                        if let Some(delta) = event["delta"].as_str() {
                            transcript.append(
                                delta, chrono::Utc::now().timestamp_millis(),
                                event["start_ms"].as_f64(), event["end_ms"].as_f64(),
                            );
                        }
                    }
                    Some("session.delegation.created") if closing.is_none() && deadline.is_none() => {
                        let delegation = &event["delegation"];
                        if delegation["target"] == "client"
                            && let Some(key) = delegation["id"].as_str().filter(|key| !key.is_empty() && key.len() <= 120)
                            && seen_delegations.len() < 2_000
                            && seen_delegations.insert(key.to_owned())
                        {
                            last_activity = Instant::now();
                            delegations.push_back((
                                Instant::now() + Duration::from_millis(700),
                                key.to_owned(),
                                event["offset_ms"].as_f64().unwrap_or(0.),
                            ));
                        }
                    }
                    Some("session.closed") => {
                        seconds = event["usage"]["seconds"].as_f64()
                            .filter(|seconds| seconds.is_finite() && *seconds >= 0.)
                            .map(|seconds| seconds.round() as u64);
                        break match event["reason"].as_str() {
                        Some("expired") => "expired",
                        Some("content") => "content",
                        Some("remote_hangup") => "remote-hangup",
                        Some("connection_lost") => "connection-lost",
                        _ => closing.unwrap_or("hung-up"),
                        };
                    }
                    _ => {}
                }
                None
            }
        };
        if let Some(reason) = requested_close {
            closing = Some(reason);
            {
                let mut slot = state.live_call.0.lock().unwrap();
                if let Some(call) = slot.as_mut().filter(|call| call.id == id) {
                    call.view["status"] = json!("ending");
                }
            }
            let close = Message::text(r#"{"type":"session.close","event_id":"nexmind_hang_up"}"#);
            if !matches!(
                timeout(Duration::from_secs(2), socket.send(close)).await,
                Ok(Ok(()))
            ) {
                break reason;
            }
            deadline = Some(Instant::now() + Duration::from_secs(3));
        }
    };
    let _ = timeout(Duration::from_secs(1), socket.close(None)).await;
    (reason, true, seconds, transcript)
}
