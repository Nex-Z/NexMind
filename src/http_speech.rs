use super::*;
use axum::response::IntoResponse;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) async fn save_live_settings(
    State(state): State<LocalState>,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let invalid = || tasks::invalid("Those Live settings are not valid.");
    let Json(patch) = body.map_err(|_| invalid())?;
    let (patch, _) = live_patch(patch, false)?;
    tasks::database(state, move |db| {
        Ok(json!({"live": db.save_live_preferences(&patch,None)?}))
    })
    .await
}
pub(super) fn live_patch(
    mut patch: Value,
    allow_key: bool,
) -> Result<(Value, Option<String>), HttpError> {
    let invalid = || tasks::invalid("Those Live settings are not valid.");
    let fields = patch.as_object_mut().ok_or_else(invalid)?;
    if fields.is_empty() {
        return Err(tasks::invalid("nothing to save"));
    }
    let credential = if allow_key {
        fields
            .remove("key")
            .map(|v| v.as_str().map(str::to_owned).ok_or_else(invalid))
            .transpose()?
    } else {
        None
    };
    for (key, value) in fields {
        let valid = match key.as_str() {
            "provider" => matches!(
                value.as_str(),
                Some("openai" | "azure" | "fish" | "gemini" | "elevenlabs" | "custom")
            ),
            "idleMinutes" => {
                let minutes = value
                    .as_f64()
                    .filter(|m| m.fract() == 0. && (1.0..=60.0).contains(m))
                    .ok_or_else(invalid)?;
                *value = json!(minutes as u8);
                true
            }
            "readTypedReplies" => value.is_boolean(),
            "geminiVoice" => {
                let voice = value.as_str().ok_or_else(invalid)?.trim();
                if !matches!(
                    voice,
                    "" | "Puck"
                        | "Charon"
                        | "Kore"
                        | "Fenrir"
                        | "Aoede"
                        | "Leda"
                        | "Orus"
                        | "Zephyr"
                ) {
                    return Err(invalid());
                }
                *value = if voice.is_empty() {
                    Value::Null
                } else {
                    json!(voice)
                };
                true
            }
            "azureEndpoint" | "customEndpoint" | "azureDeployment" | "customModel" => {
                let text = value.as_str().ok_or_else(invalid)?.trim();
                *value = nexmind::speech::live_endpoint_field(key, text).map_err(tasks::invalid)?;
                true
            }
            "voice" => {
                let voice = value.as_str().ok_or_else(invalid)?.trim();
                if voice.len() > 40 || !voice.bytes().all(|c| c.is_ascii_lowercase()) {
                    return Err(invalid());
                }
                *value = json!(voice);
                true
            }
            _ => false,
        };
        if !valid {
            return Err(invalid());
        }
    }
    Ok((patch, credential))
}
pub(super) async fn voices(
    State(state): State<LocalState>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<Value>, HttpError> {
    let slot = state
        .speech_jobs
        .try_acquire_owned()
        .map_err(|_| error(StatusCode::TOO_MANY_REQUESTS, "朗读引擎正忙"))?;
    let response = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        match nexmind::speech::voices() {
            Ok(mut voices) => {
                let needle = q
                    .get("q")
                    .map(|s| s.chars().take(200).collect::<String>().to_lowercase())
                    .unwrap_or_default();
                voices.retain(|v| {
                    Some(&v.id) == q.get("current")
                        || v.label.to_lowercase().contains(&needle)
                        || v.description.to_lowercase().contains(&needle)
                });
                json!({"voices":voices})
            }
            Err(e) => json!({"voices":[],"error":e.to_string()}),
        }
    })
    .await
    .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "读取系统声音失败"))?;
    Ok(Json(response))
}
struct Cancel(Arc<AtomicBool>);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(super) async fn speak(
    State(state): State<LocalState>,
    Json(body): Json<Value>,
) -> Result<Response, HttpError> {
    let text = body["text"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| tasks::invalid("text required"))?;
    if text.encode_utf16().count() > 500 {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(
                json!({"errorKey":"serverError.voice.utteranceTooLong","error":"朗读片段超过 500 个字符"}),
            ),
        ));
    }
    let text = text.to_owned();
    let voice = body["voiceId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let slot = state
        .speech_jobs
        .try_acquire_owned()
        .map_err(|_| error(StatusCode::TOO_MANY_REQUESTS, "朗读引擎正忙"))?;
    let cancel = Cancel(Arc::new(AtomicBool::new(false)));
    let signal = cancel.0.clone();
    let bytes = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        nexmind::speech::synthesize(&text, voice.as_deref(), &signal)
    })
    .await
    .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "合成已中断"))?
    .map_err(|e| error(StatusCode::SERVICE_UNAVAILABLE, &e.to_string()))?;
    Ok((
        [
            (header::CONTENT_TYPE, "audio/wav"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response())
}

pub(super) async fn prepare(
    State(state): State<LocalState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    let slot = state
        .speech_jobs
        .try_acquire_owned()
        .map_err(|_| error(StatusCode::TOO_MANY_REQUESTS, "朗读引擎正忙"))?;
    let result = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let items = nexmind::speech::utterances(body["text"].as_str().unwrap_or(""))?;
        let available = nexmind::speech::voices().unwrap_or_default();
        let ready = if let Some(id) = body["voiceId"].as_str().filter(|v| !v.is_empty()) {
            available.iter().any(|v| v.id == id)
        } else {
            !available.is_empty()
        };
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(json!({"ready":ready,"utterances":items}))
    })
    .await
    .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "语音准备已中断"))?
    .map_err(|e| tasks::invalid(&e.to_string()))?;
    Ok(Json(result))
}
