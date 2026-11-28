use super::*;
use axum::extract::rejection::JsonRejection;
use nexmind::memory_files::{Error, INDEX};
use serde::Deserialize;

fn failure(e: Error) -> HttpError {
    match e {
        Error::UpkeepDisabled => error(StatusCode::CONFLICT, &e.to_string()),
        Error::NotFound => error(StatusCode::NOT_FOUND, "no such bot or memory change"),
        Error::Conflict(current) => (
            StatusCode::CONFLICT,
            Json(
                json!({"code":"conflict","error":"memory changed","currentHash":nexmind::memory_files::hash(&current),"current":current}),
            ),
        ),
        Error::Path | Error::IndexDelete | Error::TooLarge | Error::ReadLimit => {
            let (status, code) = match e {
                Error::TooLarge | Error::ReadLimit => (StatusCode::PAYLOAD_TOO_LARGE, "too-large"),
                Error::IndexDelete => (StatusCode::BAD_REQUEST, "forbidden"),
                _ => (StatusCode::BAD_REQUEST, "path"),
            };
            (status, Json(json!({"error":e.to_string(),"code":code})))
        }
        _ => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to access the memory folder",
        ),
    }
}
async fn access(
    state: LocalState,
    op: impl FnOnce(&Workspace) -> nexmind::memory_files::Result<Value> + Send + 'static,
) -> Result<Json<Value>, HttpError> {
    let db = state.store.lock_owned().await;
    tokio::task::spawn_blocking(move || op(&db))
        .await
        .map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "memory operation stopped",
            )
        })?
        .map(Json)
        .map_err(failure)
}
pub(super) async fn soul(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
) -> Result<Json<Value>, HttpError> {
    soul_access(state, move |db| db.soul_status(bot)).await
}
pub(super) async fn apply_soul(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Option<Json<Value>>,
) -> Result<Json<Value>, HttpError> {
    resolve_soul(state, bot, body, true).await
}
pub(super) async fn discard_soul(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Option<Json<Value>>,
) -> Result<Json<Value>, HttpError> {
    resolve_soul(state, bot, body, false).await
}
async fn resolve_soul(
    state: LocalState,
    bot: i64,
    body: Option<Json<Value>>,
    apply: bool,
) -> Result<Json<Value>, HttpError> {
    let body = body.map(|v| v.0).unwrap_or(Value::Null);
    soul_access(state, move |db| {
        db.resolve_soul_file(
            bot,
            body["expectedRevision"].as_str(),
            body["fileText"].as_str(),
            apply,
        )
    })
    .await
}
async fn soul_access(
    state: LocalState,
    op: impl FnOnce(&Workspace) -> nexmind::memory_files::Result<Value> + Send + 'static,
) -> Result<Json<Value>, HttpError> {
    let db = state.store.lock_owned().await;
    tokio::task::spawn_blocking(move || op(&db))
        .await
        .map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to access SOUL.md",
            )
        })?
        .map(Json)
        .map_err(|e| match e {
            Error::Conflict(message) => error(StatusCode::CONFLICT, &message),
            Error::NotFound => error(StatusCode::NOT_FOUND, "no such bot"),
            Error::TooLarge => error(
                StatusCode::BAD_REQUEST,
                "SOUL.md exceeds 24000 bytes; shorten it in your editor",
            ),
            _ => error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to access SOUL.md",
            ),
        })
}
pub(super) async fn overview(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
) -> Result<Json<Value>, HttpError> {
    access(state, move |db| db.memory_overview(bot)).await
}
pub(super) async fn upkeep(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
) -> Result<Json<Value>, HttpError> {
    access(state, move |db| db.memory_upkeep_status(bot)).await
}
pub(super) async fn tidy(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
) -> Result<Json<Value>, HttpError> {
    let (path, saved) = {
        let db = state.store.lock().await;
        (
            db.search_path()
                .ok_or_else(|| super::tasks::invalid("missing workspace path"))?,
            db.model_connection().map_err(|e| failure(e.into()))?,
        )
    };
    let provider = state.engines.provider(saved).ok();
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let db = Workspace::open(&path)?;
        let report = match provider {
            Some(provider) => db.tidy_with_http_model(bot, (*provider).clone(), runtime)?,
            None => db.tidy_memory(bot)?,
        };
        Ok(json!({"report":report,"overview":db.memory_overview(bot)?}))
    })
    .await
    .map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "memory operation stopped",
        )
    })?
    .map(Json)
    .map_err(failure)
}
#[derive(Deserialize)]
pub(super) struct FileQuery {
    path: Option<String>,
}
pub(super) async fn read(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    Query(args): Query<FileQuery>,
) -> Result<Json<Value>, HttpError> {
    access(state, move |db| {
        db.memory_file(bot, args.path.as_deref().unwrap_or(INDEX))
    })
    .await
}
pub(super) async fn remove(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    Query(args): Query<FileQuery>,
) -> Result<Json<Value>, HttpError> {
    access(state, move |db| {
        db.write_memory(bot, args.path.as_deref().unwrap_or(""), None, None, "ui")
    })
    .await
}
#[derive(Deserialize)]
pub(super) struct Edit {
    text: String,
    #[serde(default = "index")]
    path: String,
    #[serde(
        default,
        rename = "expectedHash",
        deserialize_with = "super::notes::expected_hash"
    )]
    expected: Option<String>,
}
fn index() -> String {
    INDEX.to_owned()
}
pub(super) async fn write(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Result<Json<Edit>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let Json(edit) = body.map_err(|_| tasks::invalid("invalid memory document"))?;
    access(state, move |db| {
        db.write_memory(
            bot,
            &edit.path,
            Some(&edit.text),
            edit.expected.as_deref(),
            "ui",
        )
    })
    .await
}
pub(super) async fn legacy(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Result<Json<Edit>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let Json(edit) = body.map_err(|_| tasks::invalid("text must be a string"))?;
    access(state, move |db| {
        let data = db.write_memory(bot, INDEX, Some(&edit.text), None, "api")?;
        Ok(json!({"ok":true,"hash":data["hash"],"truncated":data["overview"]["truncated"]}))
    })
    .await
    .map_err(|(s, v)| {
        if s == StatusCode::PAYLOAD_TOO_LARGE {
            (StatusCode::BAD_REQUEST, v)
        } else {
            (s, v)
        }
    })
}
#[derive(Deserialize)]
pub(super) struct JournalQuery {
    limit: Option<String>,
}
pub(super) async fn journal(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    Query(q): Query<JournalQuery>,
) -> Result<Json<Value>, HttpError> {
    let limit = q
        .limit
        .as_deref()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| !v.is_nan() && *v != 0.)
        .unwrap_or(50.)
        .clamp(1., 200.) as usize;
    access(state, move |db| {
        Ok(json!({"entries":db.memory_journal(bot,limit)?}))
    })
    .await
}
pub(super) async fn revert(
    State(state): State<LocalState>,
    Path((bot, raw)): Path<(i64, String)>,
) -> Result<Json<Value>, HttpError> {
    let id = raw
        .parse::<i64>()
        .ok()
        .filter(|id| id.to_string() == raw)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such memory change"))?;
    access(state, move |db| db.revert_memory(bot, id)).await
}

#[derive(Deserialize)]
pub(super) struct OpenBody {
    target: nexmind::memory_open::Target,
}
pub(super) async fn open_location(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Result<Json<OpenBody>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let target = body
        .map_err(|_| tasks::invalid("target must be obsidian or folder"))?
        .0
        .target;
    let db = state.store.lock_owned().await;
    let path = tokio::task::spawn_blocking(move || db.memory_folder(bot))
        .await
        .map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "memory operation stopped",
            )
        })?
        .map_err(failure)?;
    let folder = path.clone();
    let result = tokio::task::spawn_blocking(move || target.open(&folder))
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "opener stopped"))?;
    if let Err(e) = result {
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":format!("无法打开记忆目录：{e}"),"workspacePath":path})),
        ));
    }
    Ok(Json(json!({"ok":true,"workspacePath":path})))
}

pub(super) async fn learned(State(state): State<LocalState>) -> Result<Json<Value>, HttpError> {
    tasks::database(state, |db| Ok(json!({"learned":db.learned_facts()?}))).await
}
pub(super) async fn remove_learned(
    State(state): State<LocalState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, HttpError> {
    tasks::database(state, move |db| db.remove_learned(id)).await
}

pub(super) async fn no_member_layer() -> HttpError {
    error(StatusCode::NOT_FOUND, "no such bot")
}

pub(super) async fn no_team_session() -> HttpError {
    error(StatusCode::NOT_FOUND, "not found")
}
