use super::*;
use serde::Deserialize;
type Reply = Result<Json<Value>, HttpError>;
fn failure(e: rusqlite::Error) -> HttpError {
    match e {
        rusqlite::Error::QueryReturnedNoRows => {
            error(StatusCode::NOT_FOUND, "找不到对应的机器人、技能或 MCP 工具")
        }
        rusqlite::Error::InvalidParameterName(reason) => error(StatusCode::BAD_REQUEST, &reason),
        rusqlite::Error::SqliteFailure(ref detail, _)
            if detail.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            error(StatusCode::CONFLICT, "记录冲突")
        }
        _ => error(StatusCode::INTERNAL_SERVER_ERROR, "无法读写本地工作区"),
    }
}
pub(super) async fn skills(State(s): State<LocalState>, Path(bot): Path<i64>) -> Reply {
    Ok(Json(
        json!({"skills":s.store.lock().await.bot_skills(bot).map_err(failure)?,"staged":[]}),
    ))
}
pub(super) async fn install(
    State(s): State<LocalState>,
    Path(bot): Path<i64>,
    Json(data): Json<nexmind::bot_skills::Template>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let skill = s
        .store
        .lock()
        .await
        .install_skill_template(bot, &data)
        .map_err(failure)?;
    Ok((StatusCode::CREATED, Json(json!({"installed":skill}))))
}
pub(super) async fn skill(
    State(s): State<LocalState>,
    Path((bot, name)): Path<(i64, String)>,
) -> Reply {
    Ok(Json(
        json!({"text":s.store.lock().await.skill_text(bot,&name).map_err(failure)?}),
    ))
}
#[derive(Deserialize)]
pub(super) struct Switch {
    enabled: bool,
}
pub(super) async fn switch(
    State(s): State<LocalState>,
    Path((bot, name)): Path<(i64, String)>,
    Json(data): Json<Switch>,
) -> Reply {
    s.store
        .lock()
        .await
        .switch_skill(bot, &name, data.enabled)
        .map_err(failure)?;
    Ok(Json(json!({"skill":{"name":name,"enabled":data.enabled}})))
}
pub(super) async fn remove(
    State(s): State<LocalState>,
    Path((bot, name)): Path<(i64, String)>,
) -> Reply {
    s.store
        .lock()
        .await
        .remove_skill(bot, &name)
        .map_err(failure)?;
    Ok(Json(json!({"ok":true})))
}
pub(super) async fn servers(State(s): State<LocalState>) -> Reply {
    Ok(Json(
        json!({"servers":s.store.lock().await.mcp_servers(None).map_err(failure)?}),
    ))
}
pub(super) async fn remove_server(State(s): State<LocalState>, Path(name): Path<String>) -> Reply {
    let db = s.store.lock().await;
    db.remove_mcp_server(&name).map_err(failure)?;
    Ok(Json(
        json!({"servers":db.mcp_servers(None).map_err(failure)?}),
    ))
}
pub(super) async fn access(State(s): State<LocalState>, Path(bot): Path<i64>) -> Reply {
    Ok(Json(
        json!({"servers":s.store.lock().await.mcp_servers(Some(bot)).map_err(failure)?}),
    ))
}
#[derive(Deserialize)]
pub(super) struct Server {
    name: String,
    url: String,
}
pub(super) async fn add(State(s): State<LocalState>, Json(data): Json<Server>) -> Reply {
    s.store
        .lock()
        .await
        .add_mcp_server(&data.name, &data.url)
        .map_err(failure)?;
    probe(State(s), Path(data.name)).await
}
pub(super) async fn probe(State(s): State<LocalState>, Path(name): Path<String>) -> Reply {
    let (url, revision) = s
        .store
        .lock()
        .await
        .start_mcp_probe(&name)
        .map_err(failure)?;
    let result = nexmind::mcp_http::discover(&url).await;
    let current = s
        .store
        .lock()
        .await
        .finish_mcp_probe(&name, revision, result.as_deref().ok())
        .map_err(failure)?;
    if !current {
        return Err(error(StatusCode::CONFLICT, "已有更新的检测结果"));
    }
    Ok(Json(match result {
        Ok(tools) => json!({"ok":true,"tools":tools,"total":tools.len()}),
        Err(why) => json!({"ok":false,"error":why}),
    }))
}
#[derive(Deserialize)]
pub(super) struct Grant {
    server: String,
    tool: String,
    enabled: bool,
}
pub(super) async fn grant(
    State(s): State<LocalState>,
    Path(bot): Path<i64>,
    Json(g): Json<Grant>,
) -> Reply {
    s.store
        .lock()
        .await
        .allow_mcp_tool(bot, &g.server, &g.tool, g.enabled)
        .map_err(failure)?;
    Ok(Json(json!({"ok":true})))
}
