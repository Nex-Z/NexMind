use super::*;
use axum::extract::rejection::JsonRejection;
use nexmind::thread_notes::Saved;

fn task(raw: &str) -> Result<i64, HttpError> {
    if let Some(Thread::Bot(id)) = Thread::from_wire(raw)
        && Thread::Bot(id).wire_id() == raw
    {
        return Ok(id);
    }
    Err(error(StatusCode::NOT_FOUND, "no such conversation"))
}

pub(super) async fn read(
    State(state): State<LocalState>,
    Path((bot, raw)): Path<(i64, String)>,
) -> Result<Json<Value>, HttpError> {
    let thread = task(&raw)?;
    tasks::database(state, move |db| {
        db.thread_notes(bot, thread).map(|doc| json!(doc))
    })
    .await
}
pub(super) fn expected_hash<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<String>, D::Error> {
    <String as serde::Deserialize>::deserialize(d).map(Some)
}
#[derive(serde::Deserialize)]
pub(super) struct Edit {
    text: String,
    #[serde(rename = "expectedHash", default, deserialize_with = "expected_hash")]
    expected: Option<String>,
}
pub(super) async fn write(
    State(state): State<LocalState>,
    Path((bot, raw)): Path<(i64, String)>,
    body: Result<Json<Edit>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let thread = task(&raw)?;
    let Json(edit) = body
        .map_err(|_| tasks::invalid("text must be a string; expectedHash is an optional string"))?;
    let Json(result) = tasks::database(state, move |db| {
        db.write_thread_notes(bot, thread, Some(&edit.text), edit.expected.as_deref())
    })
    .await?;
    match result {
        Saved::Document(doc) => {
            let mut response = json!(doc);
            response["ok"] = json!(true);
            Ok(Json(response))
        }
        Saved::Conflict(doc) => Err((
            StatusCode::CONFLICT,
            Json(
                json!({"error":"notes changed since you opened them","code":"conflict","currentHash":doc.hash,"current":doc.text}),
            ),
        )),
        Saved::TooLarge => Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({"error":"notes exceed 256 KiB","code":"too-large"})),
        )),
    }
}
pub(super) async fn clear(
    State(state): State<LocalState>,
    Path((bot, raw)): Path<(i64, String)>,
) -> Result<Json<Value>, HttpError> {
    let thread = task(&raw)?;
    tasks::database(state, move |db| {
        match db.write_thread_notes(bot, thread, None, None)? {
            Saved::Document(doc) => Ok(json!(doc)),
            _ => Err(rusqlite::Error::InvalidQuery),
        }
    })
    .await
}
