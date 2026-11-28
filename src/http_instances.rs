use super::*;
async fn catalogs(state: &LocalState, refresh: Option<&str>) -> Result<Vec<Value>, HttpError> {
    let Json((saved, path)) = tasks::database(state.clone(), |db| {
        Ok((db.model_connection()?, db.codex_path()?))
    })
    .await?;
    let http = if saved.is_none() && std::env::var_os("NEXMIND_MODEL_BASE_URL").is_none() {
        "ollama"
    } else {
        "openai-compat"
    };
    if refresh.is_some_and(|id| {
        ![
            "*",
            http,
            "codex",
            "claude",
            "grok",
            nexmind::opencode::INSTANCE,
            nexmind::copilot::INSTANCE,
            nexmind::cursor::INSTANCE,
        ]
        .contains(&id)
    }) {
        return Err(error(StatusCode::NOT_FOUND, "unknown instance"));
    }
    let (provider, cli, claude, grok, opencode, copilot, cursor) = tokio::join!(
        state
            .engines
            .describe(saved, refresh == Some("*") || refresh == Some(http)),
        state
            .engines
            .describe_codex(path, matches!(refresh, Some("*" | "codex"))),
        state
            .engines
            .describe_claude(matches!(refresh, Some("*" | "claude"))),
        state
            .engines
            .describe_grok(matches!(refresh, Some("*" | "grok"))),
        state
            .engines
            .describe_opencode(matches!(refresh, Some("*" | nexmind::opencode::INSTANCE))),
        state
            .engines
            .describe_copilot(matches!(refresh, Some("*" | nexmind::copilot::INSTANCE))),
        state
            .engines
            .describe_cursor(matches!(refresh, Some("*" | nexmind::cursor::INSTANCE)))
    );
    Ok(vec![provider, cli, claude, grok, opencode, copilot, cursor])
}
pub(super) async fn list(
    State(s): State<LocalState>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<Value>, HttpError> {
    let refresh = q.get("fresh").filter(|v| v.as_str() == "1").map(|_| "*");
    Ok(Json(json!({"instances":catalogs(&s,refresh).await?})))
}
pub(super) async fn health(State(s): State<LocalState>) -> Result<Json<Value>, HttpError> {
    let count = catalogs(&s, None)
        .await?
        .iter()
        .filter(|r| r["snapshot"]["state"] == "available")
        .count();
    Ok(Json(json!({"app":"nexmind","engines":count})))
}
pub(super) async fn refresh(
    State(s): State<LocalState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, HttpError> {
    let mime = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next());
    if !mime.is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json")) {
        return Err(error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "content-type must be application/json",
        ));
    }
    if id == "*" {
        return Err(error(StatusCode::NOT_FOUND, "unknown instance"));
    }
    Ok(Json(json!({"instances":catalogs(&s,Some(&id)).await?})))
}
