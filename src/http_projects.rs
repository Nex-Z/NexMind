use super::tasks::{database, invalid};
use super::*;
use axum::extract::rejection::JsonRejection;

pub(super) fn project_id(value: &Value) -> Result<i64, HttpError> {
    value
        .as_str()
        .and_then(|s| {
            s.parse()
                .ok()
                .filter(|n: &i64| *n > 0 && n.to_string() == s)
        })
        .ok_or_else(|| invalid("projectId must belong to this bot"))
}

async fn save(
    state: LocalState,
    bot: i64,
    id: Option<i64>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let body = body.map_err(|_| invalid("body must be a JSON object"))?.0;
    let obj = body
        .as_object()
        .ok_or_else(|| invalid("body must be a JSON object"))?;
    if obj.keys().any(|k| !matches!(k.as_str(), "name" | "emoji")) {
        return Err(invalid("unsupported folder setting"));
    }
    let name = obj
        .get("name")
        .map(|v| {
            v.as_str()
                .filter(|s| nexmind::projects::valid_name(s))
                .map(str::to_owned)
                .ok_or_else(|| invalid("folder name must be between 1 and 80 characters"))
        })
        .transpose()?;
    if id.is_none() && name.is_none() {
        return Err(invalid("folder name must be between 1 and 80 characters"));
    }
    let emoji = obj
        .get("emoji")
        .map(|v| {
            if v.is_null() {
                Ok(None)
            } else {
                v.as_str()
                    .filter(|s| nexmind::projects::valid_emoji(s))
                    .map(|s| Some(s.to_owned()))
                    .ok_or_else(|| invalid("folder emoji must be one emoji, or null to reset it"))
            }
        })
        .transpose()?;
    database(state, move |db| {
        let project = db.save_project(
            bot,
            id,
            name.as_deref(),
            emoji.as_ref().map(|v| v.as_deref()),
        )?;
        let bot = db.task_settings(bot)?;
        let value = bot["projects"]
            .as_array()
            .and_then(|p| p.iter().find(|r| r["id"] == project.to_string()))
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        Ok(json!({"project":value,"bot":bot}))
    })
    .await
}
pub(super) async fn create(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    Ok((StatusCode::CREATED, save(state, bot, None, body).await?))
}
pub(super) async fn update(
    State(state): State<LocalState>,
    Path((bot, id)): Path<(i64, i64)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    save(state, bot, Some(id), body).await
}
pub(super) async fn remove(
    State(state): State<LocalState>,
    Path((bot, id)): Path<(i64, i64)>,
) -> Result<Json<Value>, HttpError> {
    database(state, move |db| {
        db.delete_project(bot, id)?;
        Ok(json!({"bot":db.task_settings(bot)?}))
    })
    .await
}
pub(super) async fn reorder(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let bad = || invalid("projectIds must be an array of folder IDs");
    let v = body.map_err(|_| bad())?.0;
    let ids = v
        .as_object()
        .filter(|o| o.len() == 1)
        .and_then(|o| o.get("projectIds"))
        .and_then(Value::as_array)
        .ok_or_else(bad)?
        .iter()
        .map(project_id)
        .collect::<Result<Vec<_>, _>>()?;
    database(state, move |db| {
        db.reorder_projects(bot, &ids)?;
        let bot = db.task_settings(bot)?;
        Ok(json!({"projects":bot["projects"],"bot":bot}))
    })
    .await
}
