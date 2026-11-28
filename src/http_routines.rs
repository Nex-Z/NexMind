use super::*;
use nexmind::routines::RoutinePatch;

pub(super) async fn update_webhook(
    State(state): State<LocalState>,
    Path(id): Path<String>,
    Json(patch): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    let Json(updated) = tasks::database(state, move |db| {
        db.update_webhook(&id, patch)
            .map_err(|err| match err.downcast::<rusqlite::Error>() {
                Ok(sql) if matches!(*sql, rusqlite::Error::QueryReturnedNoRows) => {
                    rusqlite::Error::InvalidParameterName("invalid webhook destination".into())
                }
                Ok(sql) => *sql,
                Err(validation) => rusqlite::Error::InvalidParameterName(validation.to_string()),
            })
    })
    .await?;
    updated
        .map(|webhook| Json(json!({"webhook":webhook})))
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such webhook"))
}

pub(super) async fn delete_webhook(
    State(state): State<LocalState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, HttpError> {
    let Json(deleted) = tasks::database(state, move |db| db.delete_webhook(&id)).await?;
    if !deleted {
        return Err(error(StatusCode::NOT_FOUND, "no such webhook"));
    }
    Ok(Json(json!({"ok":true})))
}

pub(super) async fn cancel_check(
    State(s): State<LocalState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, HttpError> {
    let Json(cancelled) = tasks::database(s, move |db| db.cancel_check_back(id)).await?;
    if !cancelled {
        return Err(error(
            StatusCode::NOT_FOUND,
            "This check-back has already started or was cancelled.",
        ));
    }
    Ok(Json(json!({"ok":true})))
}
pub(super) async fn list(
    State(s): State<LocalState>,
    Query(q): Query<nexmind::routines::HistoryFilter>,
) -> Result<Json<Value>, HttpError> {
    tasks::database(s, move |db| db.routine_history(q)).await
}
pub(super) async fn create(
    State(s): State<LocalState>,
    Json(body): Json<RoutinePatch>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let wake = s.direct_wake.clone();
    let result = tasks::database(s, move |db| {
        Ok(json!({"routine":db.save_routine(None,body,chrono::Utc::now().timestamp_millis())?}))
    })
    .await?;
    let _ = wake.try_send(None);
    Ok((StatusCode::CREATED, result))
}
pub(super) async fn update(
    State(s): State<LocalState>,
    Path(id): Path<i64>,
    Json(body): Json<RoutinePatch>,
) -> Result<Json<Value>, HttpError> {
    let wake = s.direct_wake.clone();
    let result = tasks::database(s, move |db| {
        Ok(json!({"routine":db.save_routine(Some(id),body,chrono::Utc::now().timestamp_millis())?}))
    })
    .await?;
    let _ = wake.try_send(None);
    Ok(result)
}
pub(super) async fn run(
    State(s): State<LocalState>,
    Path(id): Path<i64>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let wake = s.direct_wake.clone();
    let result = tasks::database(s, move |db| {
        Ok(json!({"run":db.run_routine(id,chrono::Utc::now().timestamp_millis())?}))
    })
    .await?;
    let _ = wake.try_send(None);
    Ok((StatusCode::CREATED, result))
}
pub(super) async fn delete(
    State(s): State<LocalState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, HttpError> {
    tasks::database(s, move |db| {
        db.remove_routine(id)?;
        Ok(json!({"ok":true}))
    })
    .await
}
pub(super) async fn seen(
    State(s): State<LocalState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, HttpError> {
    tasks::database(s, move |db| {
        Ok(json!({"run":db.mark_routine_seen(id,chrono::Utc::now().timestamp_millis())?}))
    })
    .await
}

pub(super) async fn cancel(
    State(s): State<LocalState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, HttpError> {
    tasks::database(s, move |db| {
        Ok(json!({"run":db.cancel_routine_run(id,chrono::Utc::now().timestamp_millis())?}))
    })
    .await
}
pub(super) async fn see_all(State(s): State<LocalState>) -> Result<Json<Value>, HttpError> {
    tasks::database(s, |db| {
        Ok(json!({"runs":db.see_routine_problems(chrono::Utc::now().timestamp_millis())?}))
    })
    .await
}
