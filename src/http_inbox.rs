use super::*;
pub(super) async fn view(State(state): State<LocalState>) -> Result<Json<Value>, HttpError> {
    tasks::database(state, |db| db.inbox_view()).await
}
pub(super) async fn count(State(state): State<LocalState>) -> Result<Json<Value>, HttpError> {
    tasks::database(state, |db| Ok(json!({"count":db.inbox_count()?}))).await
}
pub(super) async fn read_all(State(state): State<LocalState>) -> Result<Json<Value>, HttpError> {
    tasks::database(state, |db| db.read_all_asks()).await
}
pub(super) async fn mark(
    State(state): State<LocalState>,
    Path((id, action)): Path<(String, String)>,
) -> Result<Json<Value>, HttpError> {
    let Json(view) = tasks::database(state, move |db| db.inbox_mark(&id, &action)).await?;
    view.map(Json).ok_or_else(|| {
        error(
            StatusCode::CONFLICT,
            "answer this question in its conversation or inbox",
        )
    })
}
