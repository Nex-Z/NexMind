use super::*;
use axum::extract::rejection::JsonRejection;

pub(super) fn invalid(message: &str) -> HttpError {
    error(StatusCode::BAD_REQUEST, message)
}
fn task_key(raw: &str) -> Result<i64, HttpError> {
    match Thread::from_wire(raw) {
        Some(Thread::Bot(id)) => Ok(id),
        _ => Err(error(StatusCode::NOT_FOUND, "no such conversation")),
    }
}
pub(super) async fn database<T: Send + 'static>(
    state: LocalState,
    operation: impl FnOnce(&mut Workspace) -> rusqlite::Result<T> + Send + 'static,
) -> Result<Json<T>, HttpError> {
    let mut db = state.store.lock_owned().await;
    tokio::task::spawn_blocking(move || operation(&mut db))
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "task operation stopped"))?
        .map(Json)
        .map_err(|e| match e {
            rusqlite::Error::InvalidParameterName(message)
                if message == nexmind::task_state::CUSTOM_APPROVAL_RESTRICTION =>
            {
                error(StatusCode::FORBIDDEN, &message)
            }
            rusqlite::Error::InvalidParameterName(message) => invalid(&message),
            rusqlite::Error::InvalidQuery => invalid("invalid task or folder setting"),
            rusqlite::Error::QueryReturnedNoRows => {
                error(StatusCode::NOT_FOUND, "no such conversation")
            }
            rusqlite::Error::SqliteFailure(code, message)
                if code.code == rusqlite::ErrorCode::DatabaseBusy =>
            {
                let reason = match message.as_deref() {
                    Some(nexmind::channel::ROOM_GOAL_LEAD_CONFLICT) => {
                        nexmind::channel::ROOM_GOAL_LEAD_CONFLICT
                    }
                    _ => "conversation is busy",
                };
                error(StatusCode::CONFLICT, reason)
            }
            _ => error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to save conversation",
            ),
        })
}
fn result(db: &Workspace, bot: i64, id: i64) -> rusqlite::Result<Value> {
    let settings = db.task_settings(bot)?;
    let wire = Thread::Bot(id).wire_id();
    let task = settings["tasks"]
        .as_array()
        .and_then(|v| v.iter().find(|t| t["threadId"] == wire))
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    Ok(json!({"bot":settings,"task":task}))
}
pub(super) async fn create(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let body = body.map_err(|_| invalid("body must be a JSON object"))?.0;
    let obj = body
        .as_object()
        .ok_or_else(|| invalid("body must be a JSON object"))?;
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "title" | "select" | "projectId"))
    {
        return Err(invalid("unsupported task setting"));
    }
    let select = obj.get("select").map_or(Ok(true), |v| {
        v.as_bool()
            .ok_or_else(|| invalid("select must be a boolean"))
    })?;
    let title = body["title"].as_str().unwrap_or("").to_owned();
    let project = obj
        .get("projectId")
        .map(super::projects::project_id)
        .transpose()?;
    let out = database(state, move |db| {
        let id = db.create_project_task(bot, &title, select, project)?;
        result(db, bot, id)
    })
    .await?;
    Ok((StatusCode::CREATED, out))
}
pub(super) async fn update(
    State(state): State<LocalState>,
    Path((bot, thread)): Path<(i64, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let id = task_key(&thread)?;
    let body = body.map_err(|_| invalid("body must be a JSON object"))?.0;
    if let Some(mode) = body.get("approvalMode") {
        let mode = mode
            .as_str()
            .filter(|v| matches!(*v, "ask" | "full"))
            .ok_or_else(|| invalid("unsupported thread approval mode"))?
            .to_owned();
        if body.as_object().is_none_or(|o| o.len() != 1) {
            return Err(invalid("unexpected approval setting"));
        }
        return database(state, move |db| {
            db.set_simple_approval(bot, Some(id), &mode, false)?;
            result(db, bot, id)
        })
        .await;
    }
    if let Some(selection) = body.get("modelSelection") {
        if !body.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| matches!(k.as_str(), "modelSelection" | "requireAvailableModel"))
        }) || body
            .get("requireAvailableModel")
            .is_some_and(|v| !v.is_boolean())
        {
            return Err(invalid("invalid model selection patch"));
        }
        let (scope, model, effort) = checked_model_selection(&state, selection).await?;
        let selection = selection.clone();
        return database(state, move |db| {
            db.change_child_model(bot, id, &scope, &model, effort.as_deref())?;
            let mut response = result(db, bot, id)?;
            response["task"]["modelSelection"] = selection;
            Ok(response)
        })
        .await;
    }
    let obj = body
        .as_object()
        .filter(|o| {
            !o.is_empty()
                && o.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "title"
                            | "projectId"
                            | "pinned"
                            | "archivedAt"
                            | "snoozedUntil"
                            | "pinnedMessageId"
                    )
                })
        })
        .ok_or_else(|| invalid("unsupported thread setting"))?;
    let title = obj
        .get("title")
        .map(|s| {
            s.as_str()
                .map(str::to_owned)
                .ok_or_else(|| invalid("title must be a string"))
        })
        .transpose()?;
    let project = obj
        .get("projectId")
        .map(|v| {
            if v.is_null() {
                Ok(None)
            } else {
                super::projects::project_id(v).map(Some)
            }
        })
        .transpose()?;
    let pinned = obj
        .get("pinned")
        .map(|v| {
            v.as_bool()
                .ok_or_else(|| invalid("pinned must be a boolean"))
        })
        .transpose()?;
    let timestamp = |key| {
        obj.get(key)
            .map(|v| {
                if v.is_null() {
                    Ok(None)
                } else {
                    v.as_f64()
                        .filter(|n| n.is_finite() && *n >= 0.)
                        .map(Some)
                        .ok_or_else(|| invalid("expected a non-negative timestamp or null"))
                }
            })
            .transpose()
    };
    let archived = timestamp("archivedAt")?;
    let snoozed = timestamp("snoozedUntil")?;
    let pinned_message = obj
        .get("pinnedMessageId")
        .map(|v| {
            if v.is_null() || v == "" {
                Ok(None)
            } else {
                v.as_str()
                    .and_then(|v| Thread::Bot(id).cursor(v))
                    .map(Some)
                    .ok_or_else(|| invalid("pinnedMessageId must belong to this thread"))
            }
        })
        .transpose()?;
    database(state, move |db| {
        db.update_task(
            bot,
            id,
            nexmind::task_state::TaskPatch {
                title: title.as_deref(),
                project,
                pinned,
                archived,
                snoozed,
                pinned_message,
            },
        )?;
        result(db, bot, id)
    })
    .await
}
pub(super) async fn switch(
    State(state): State<LocalState>,
    Path((bot, thread)): Path<(i64, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, HttpError> {
    let id = task_key(&thread)?;
    let size = switch_size(&query)?;
    database(state, move |db| db.switch_task_response(bot, id, size)).await
}
pub(super) fn switch_size(query: &HashMap<String, String>) -> Result<Option<usize>, HttpError> {
    query
        .get("messages")
        .map(|v| {
            if v.trim().is_empty() {
                Ok(0)
            } else {
                v.trim()
                    .parse::<u64>()
                    .map(|n| n.min(200) as usize)
                    .map_err(|_| invalid("messages must be a non-negative whole number"))
            }
        })
        .transpose()
}

pub(super) async fn fork(
    State(state): State<LocalState>,
    Path((bot, raw)): Path<(i64, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let source = task_key(&raw)?;
    let thread = Thread::Bot(source);
    let anchor = parse_anchor(thread, body)?;
    let out = database(state, move |db| {
        let id = db.fork_task(bot, source, anchor)?;
        result(db, bot, id)
    })
    .await?;
    Ok((StatusCode::CREATED, out))
}

pub(super) fn parse_anchor(
    thread: Thread,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<nexmind::forks::Anchor, HttpError> {
    use nexmind::forks::Anchor;
    let shape = || invalid("provide a messageId or set latest to true");
    let body = body.map_err(|_| shape())?.0;
    let obj = body.as_object().ok_or_else(shape)?;
    let cursor = |s: &str| {
        thread
            .cursor(s)
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such completed message"))
    };
    let anchor = if obj.len() == 1
        && let Some(s) = body["messageId"].as_str()
    {
        Anchor::Message(cursor(s)?)
    } else if body["latest"] == true && obj.len() == 1 {
        Anchor::Latest
    } else if matches!(thread, Thread::Bot(_))
        && body["latest"] == true
        && obj.len() == 2
        && let Some(s) = body["branchLeafId"].as_str().filter(|s| !s.is_empty())
    {
        Anchor::Branch(cursor(s)?)
    } else {
        return Err(shape());
    };
    Ok(anchor)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn task_lifecycle_and_fork_routes_return_independent_scoped_pages()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("tasks.sqlite");
        let db = Workspace::open(&path)?;
        let owner = db.create_bot("Iris")?;
        db.create_bot("Other")?;
        for i in 0..205 {
            db.send(owner, &i.to_string())?;
        }
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let router = routes(db, addr.port());
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let client = reqwest::Client::builder().no_proxy().build()?;
        let base = format!("http://{addr}/api/bots/{owner}/tasks");
        assert_eq!(
            client
                .post(&base)
                .json(&json!({"select":"false"}))
                .send()
                .await?
                .status(),
            400
        );
        let r = client
            .post(&base)
            .json(&json!({"title":"Study","select":false}))
            .send()
            .await?;
        assert_eq!(r.status(), 201);
        let data: Value = r.json().await?;
        assert_eq!(data["bot"]["threadId"], "bot-1");
        let new = data["task"]["threadId"].as_str().unwrap();
        let r = client
            .patch(format!("{base}/{new}"))
            .json(&json!({"title":"Research"}))
            .send()
            .await?
            .json::<Value>()
            .await?;
        assert_eq!(r["task"]["title"], "Research");
        assert!(r["task"]["createdAt"].is_i64());
        let r = client
            .post(format!("{base}/{new}?messages=0"))
            .send()
            .await?
            .json::<Value>()
            .await?;
        assert_eq!(r["bot"]["threadId"], new);
        assert!(r["bot"].get("messages").is_none());
        assert_eq!(
            client
                .post(format!("http://{addr}/api/bots/2/tasks/{new}"))
                .send()
                .await?
                .status(),
            404
        );
        assert_eq!(
            client
                .post(format!("{base}/bot-1?messages=-1"))
                .send()
                .await?
                .status(),
            400
        );
        let r = client
            .post(format!("{base}/bot-1"))
            .send()
            .await?
            .json::<Value>()
            .await?;
        assert_eq!(r["bot"]["messages"].as_array().unwrap().len(), 205);
        let r = client
            .post(format!("{base}/bot-1?messages=2"))
            .send()
            .await?
            .json::<Value>()
            .await?;
        assert_eq!(r["bot"]["messages"][0]["text"], "203");
        assert_eq!(r["bot"]["hasMore"], true);
        let endpoint = format!("{base}/bot-1/forks");
        assert_eq!(
            client
                .post(&endpoint)
                .json(&json!({"latest":true,"messageId":"dm-3"}))
                .send()
                .await?
                .status(),
            400
        );
        let copy = client
            .post(&endpoint)
            .json(&json!({"messageId":"dm-3"}))
            .send()
            .await?;
        assert_eq!(copy.status(), 201);
        let copy = copy.json::<Value>().await?;
        assert_eq!(
            copy["task"]["origin"],
            json!({"threadId":"bot-1","messageId":"dm-3"})
        );
        let id = copy["task"]["threadId"].as_str().unwrap();
        let rows = client
            .get(format!(
                "http://{addr}/api/threads/{id}/messages?around=dm-2"
            ))
            .send()
            .await?
            .json::<Value>()
            .await?;
        assert_eq!(rows["activeLeafId"], "dm-3");
        assert_eq!(rows["messages"][1]["id"], "dm-2");
        server.abort();
        Ok(())
    }
}

pub(super) async fn remove(
    State(state): State<LocalState>,
    Path((bot, raw)): Path<(i64, String)>,
) -> Result<Json<Value>, HttpError> {
    let id = task_key(&raw)?;
    let Json((reason, settings)) = database(state, move |db| {
        let report = db.delete_tasks(bot, &[id], false)?;
        Ok((report.refused.first().map(|v| v.1), db.task_settings(bot)?))
    })
    .await?;
    match reason {
        Some("busy") => Err(error(
            StatusCode::CONFLICT,
            "this task is running — stop it first",
        )),
        Some(_) => Err(error(StatusCode::NOT_FOUND, "no such task")),
        None => Ok(Json(json!({"bot":settings}))),
    }
}

pub(super) async fn bulk_delete(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let (requested, scope) = delete_request(body, task_key)?;
    database(state, move |db| {
        let ids = requested
            .iter()
            .filter_map(|(_, id)| *id)
            .collect::<Vec<_>>();
        let report = db.delete_tasks(bot, &ids, scope)?;
        let mut result = delete_result(requested, report, Thread::Bot);
        result["bot"] = db.task_settings(bot)?;
        Ok(result)
    })
    .await
}

type Requested = Vec<(String, Option<i64>)>;
pub(super) fn delete_request(
    body: Result<Json<Value>, JsonRejection>,
    parse: fn(&str) -> Result<i64, HttpError>,
) -> Result<(Requested, bool), HttpError> {
    let bad = || invalid("threadIds must be 1-500 thread ids");
    let contents = body.map_err(|_| bad())?.0;
    let rows = contents["threadIds"]
        .as_array()
        .filter(|r| !r.is_empty() && r.len() <= 500)
        .ok_or_else(bad)?;
    let scope = match contents.get("scope") {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) if s == "all" => false,
        Some(Value::String(s)) if s == "closed" => true,
        _ => return Err(invalid("scope must be all or closed")),
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut requested = Vec::new();
    for row in rows {
        let key = row.as_str().filter(|s| !s.is_empty()).ok_or_else(bad)?;
        if seen.insert(key.to_owned()) {
            requested.push((key.to_owned(), parse(key).ok()));
        }
    }
    Ok((requested, scope))
}
pub(super) fn delete_result(
    requested: Requested,
    report: nexmind::delete_tasks::DeletedTasks,
    thread: fn(i64) -> Thread,
) -> Value {
    let reasons: HashMap<_, _> = report.refused.into_iter().collect();
    let refused: Vec<_> = requested
        .into_iter()
        .filter_map(|(raw, id)| {
            let why = id.map_or(Some("not-found"), |n| reasons.get(&n).copied())?;
            Some(json!({"threadId":raw,"reason":why}))
        })
        .collect();
    json!({"deleted":report.deleted.into_iter().map(|n|thread(n).wire_id()).collect::<Vec<_>>(),"refused":refused})
}

pub(super) async fn read(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    body: Option<Json<Value>>,
) -> Result<Json<Value>, HttpError> {
    use nexmind::direct_reads::ReadAction;
    let body = body.map(|v| v.0).unwrap_or(Value::Null);
    let thread = body
        .get("threadId")
        .map(|v| task_key(v.as_str().unwrap_or_default()))
        .transpose()?;
    let action = if body["reason"] == "seen" {
        ReadAction::Seen
    } else {
        ReadAction::Read
    };
    database(state, move |db| {
        db.direct_read(bot, thread, action, None)?;
        Ok(json!({"bot":db.task_settings(bot)?}))
    })
    .await
}

pub(super) async fn main_thread(
    State(state): State<LocalState>,
    Path(bot): Path<i64>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let Json(mut body) = body.map_err(|_| invalid("invalid bot settings"))?;
    if let Some(scope) = body.get("applyToAllThreads") {
        let all = scope
            .as_bool()
            .ok_or_else(|| invalid("applyToAllThreads must be true or false"))?;
        if all && (body.get("approvalMode").is_none() || body["approvalMode"] == "custom") {
            return Err(invalid(
                "applyToAllThreads goes with an approvalMode other than custom",
            ));
        }
        if !all && let Some(fields) = body.as_object_mut() {
            fields.remove("applyToAllThreads");
        }
    }
    if let Some(mode) = body.get("approvalMode") {
        let mode = mode
            .as_str()
            .filter(|v| matches!(*v, "ask" | "full"))
            .ok_or_else(|| invalid("unsupported bot approval mode"))?
            .to_owned();
        if body.as_object().is_none_or(|o| {
            o.keys()
                .any(|k| !matches!(k.as_str(), "approvalMode" | "applyToAllThreads"))
        }) {
            return Err(invalid("unexpected approval setting"));
        }
        let all = body["applyToAllThreads"] == true;
        return database(state, move |db| {
            db.set_simple_approval(bot, None, &mode, all)?;
            Ok(json!({"bot":db.task_settings(bot)?}))
        })
        .await;
    }
    if let Some(selection) = body.get("memoryModel") {
        if headers
            .get("x-openmausbot-companion")
            .is_some_and(|v| v == "1")
        {
            return Err(error(StatusCode::FORBIDDEN, "owner or admin required"));
        }
        if body.as_object().is_none_or(|o| o.len() != 1) {
            return Err(invalid("expected one bot setting"));
        }
        let mut selected = None;
        let Json(saved) = database(state.clone(), |db| db.model_connection()).await?;
        if !selection.is_null() {
            let model = selection["model"].as_str().unwrap_or("");
            if selection.as_object().is_none_or(|o| o.len() != 2)
                || selection["instanceId"] != "openai-compat"
                || model.len() > 500
                || !model
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                || !model.bytes().all(|b| b.is_ascii_graphic())
            {
                return Err(invalid("invalid memory model selection"));
            }
            let provider = state
                .engines
                .provider(saved.clone())
                .map_err(|e| invalid(&e))?;
            if !provider.supports_memory_model() {
                return Err(invalid(
                    "Choose a model from this bot's current OpenRouter connection.",
                ));
            }
            let descriptor = state.engines.describe(saved.clone(), false).await;
            if descriptor["snapshot"]["state"] != "available"
                || !descriptor["models"]["options"]
                    .as_array()
                    .is_some_and(|opts| opts.iter().any(|o| o["id"] == model))
            {
                return Err(invalid("model is not offered by instance"));
            }
            selected = Some(model.to_owned());
        }
        return database(state, move |db| {
            db.patch_memory_model(bot, selected.as_deref(), saved.as_ref())
        })
        .await;
    }
    if body.get("modelSelection").is_some() {
        if !body.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| matches!(k.as_str(), "modelSelection" | "requireAvailableModel"))
        }) {
            return Err(invalid("unexpected model setting"));
        }
        return save_bot(state, Some(bot), body).await;
    }
    if body.as_object().is_some_and(|o| {
        [
            "name",
            "title",
            "description",
            "soul",
            "section",
            "replyStyle",
        ]
        .iter()
        .any(|key| o.contains_key(*key))
    }) {
        let section = body
            .as_object_mut()
            .and_then(|o| o.remove("section"))
            .map(|v| match v {
                Value::Null => Ok(String::new()),
                Value::String(s) => Ok(s),
                _ => Err(invalid("section must be a string or null")),
            })
            .transpose()?;
        let patch: nexmind::bot::ProfilePatch =
            serde_json::from_value(body).map_err(|e| invalid(&e.to_string()))?;
        let engines = state.engines.clone();
        return database(state, move |db| {
            let p = db.patch_bot_profile_and_section(bot, &patch, section.as_deref())?;
            let provider = engines.provider(db.model_connection()?).ok();
            let selection = db.bot_model_selection(bot, provider.as_deref())?;
            let mut bot = db.task_settings(bot)?;
            if let Some(selection) = selection {
                bot["modelSelection"] = selection;
            }
            bot["name"] = json!(p.name);
            bot["title"] = json!(p.title);
            bot["description"] = json!(p.description);
            bot["soul"] = json!(p.soul);
            Ok(json!({"bot":bot}))
        })
        .await;
    }
    let choice = body
        .as_object()
        .filter(|o| o.len() == 1)
        .ok_or_else(|| invalid("expected one bot setting"))?;
    if let Some(value) = choice.get("voice") {
        let voice = value
            .as_str()
            .ok_or_else(|| invalid("voice must be a string"))?
            .to_owned();
        return database(state, move |db| {
            db.set_voice(bot, &voice)?;
            Ok(json!({"bot":db.task_settings(bot)?}))
        })
        .await;
    }
    if let Some(value) = choice.get("unread") {
        let unread = value
            .as_bool()
            .ok_or_else(|| invalid("unread must be boolean"))?;
        return database(state, move |db| {
            db.mark_unread(bot, unread)?;
            Ok(json!({"bot":db.task_settings(bot)?}))
        })
        .await;
    }
    if let Some(value) = choice.get("memoryUpkeep") {
        let enabled = value
            .as_bool()
            .ok_or_else(|| invalid("memoryUpkeep must be boolean"))?;
        return database(state, move |db| {
            db.set_memory_upkeep(bot, enabled)?;
            Ok(json!({"bot":db.task_settings(bot)?}))
        })
        .await;
    }
    if let Some(value) = choice.get("memoryEnabled") {
        let enabled = value
            .as_bool()
            .ok_or_else(|| invalid("memoryEnabled must be boolean"))?;
        return database(state, move |db| {
            db.set_memory_enabled(bot, enabled)?;
            Ok(json!({"bot":db.task_settings(bot)?}))
        })
        .await;
    }
    let choice = choice
        .get("mainThreadChoice")
        .ok_or_else(|| invalid("unsupported bot setting"))?;
    let choice = if choice.is_null() {
        None
    } else {
        match choice.as_str().and_then(Thread::from_wire) {
            Some(Thread::Bot(id)) => Some(id),
            _ => {
                return Err(invalid(
                    "mainThreadChoice must be one of this bot's conversations",
                ));
            }
        }
    };
    database(state, move |db| {
        db.set_main_thread(bot, choice)?;
        Ok(json!({"bot":db.task_settings(bot)?}))
    })
    .await
}

pub(super) async fn mcp_bots(State(state): State<LocalState>) -> Result<Json<Value>, HttpError> {
    let engines = state.engines.clone();
    database(state, move |db| {
        let provider = engines.provider(db.model_connection()?).ok();
        let mut bots = Vec::new();
        for (id, name) in db.bots()? {
            let settings = db.task_settings(id)?;
            let profile = db.bot_profile(id)?;
            let active = &settings["threadId"];
            let mut busy = false;
            let mut unread = false;
            let mut tasks = Vec::new();
            for task in settings["tasks"].as_array().ok_or(rusqlite::Error::InvalidQuery)? {
                busy |= task["busy"] == true;
                unread |= task["unread"] == true;
                let mut item = json!({"taskId":task["threadId"],"title":task["title"],
                    "createdAt":task["createdAt"],"busy":task["busy"],"activity":task["activity"],"waitingForTeammates":task["waitingForTeammates"],
                    "active":&task["threadId"]==active});
                if let Some(Thread::Bot(thread)) = task["threadId"].as_str().and_then(Thread::from_wire)
                    && let Some(selection) = db.bot_model_selection(thread, provider.as_deref())? {
                    item["modelSelection"] = selection;
                }
                tasks.push(item);
            }
            let mut bot = json!({"id":id.to_string(),"name":name,"title":profile.title,"description":profile.description,"color":db.bot_color(id)?,"mascotBody":db.mascot_body(id)?,
                "section":settings["section"],"chiefOfStaff":settings["chiefOfStaff"]==true,"busy":busy,
                  "activity":if busy {"working"} else {"idle"},"unread":unread,"waitingForTeammates":settings["waitingForTeammates"],"activeTaskId":active,"tasks":tasks});
            if let Some(selection) = db.bot_model_selection(id, provider.as_deref())? {
                bot["modelSelection"] = selection;
            }
            bots.push(bot);
        }
        Ok(json!({"bots":bots}))
    }).await
}

pub(super) async fn create_bot(
    State(state): State<LocalState>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let Json(body) = body.map_err(|_| invalid("bot must be a JSON object"))?;
    Ok((StatusCode::CREATED, save_bot(state, None, body).await?))
}
async fn checked_model_selection(
    state: &LocalState,
    selection: &Value,
) -> Result<(String, String, Option<String>), HttpError> {
    let instance = selection["instanceId"]
        .as_str()
        .ok_or_else(|| invalid("missing instanceId"))?;
    let model = selection["model"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| invalid("missing model"))?;
    let (scope, row) = match instance {
        "codex" => {
            let Json(path) = database(state.clone(), |db| db.codex_path()).await?;
            (
                nexmind::codex::SCOPE.to_owned(),
                state.engines.describe_codex(path, false).await,
            )
        }
        "claude" => (
            nexmind::claude::SCOPE.to_owned(),
            state.engines.describe_claude(false).await,
        ),
        nexmind::cursor::INSTANCE => (
            nexmind::cursor::SCOPE.to_owned(),
            state.engines.describe_cursor(false).await,
        ),
        nexmind::copilot::INSTANCE => (
            nexmind::copilot::SCOPE.to_owned(),
            state.engines.describe_copilot(true).await,
        ),
        nexmind::opencode::INSTANCE => (
            nexmind::opencode::SCOPE.to_owned(),
            state.engines.describe_opencode(false).await,
        ),
        "grok" => (
            nexmind::grok::SCOPE.to_owned(),
            state.engines.describe_grok(false).await,
        ),
        "openai-compat" | "ollama" => {
            let Json(saved) = database(state.clone(), |db| db.model_connection()).await?;
            let provider = state
                .engines
                .provider(saved.clone())
                .map_err(|e| invalid(&e))?;
            (
                provider.scope().to_owned(),
                state.engines.describe(saved, false).await,
            )
        }
        _ => return Err(invalid("model instance not found")),
    };
    if row["instanceId"] != instance
        || row["snapshot"]["state"] != "available"
        || (instance == nexmind::cursor::INSTANCE && row["snapshot"]["authenticated"] != true)
    {
        return Err(invalid("model instance is unavailable"));
    }
    if row["models"]["default"] != model
        && !row["models"]["options"]
            .as_array()
            .is_some_and(|opts| opts.iter().any(|opt| opt["id"] == model))
    {
        return Err(invalid("model is not offered by instance"));
    }
    let effort = selection
        .get("effort")
        .map(|v| v.as_str().ok_or_else(|| invalid("invalid effort")))
        .transpose()?;
    if let Some(level) = effort
        && !row["models"]["options"]
            .as_array()
            .and_then(|options| options.iter().find(|o| o["id"] == model))
            .and_then(|o| o["effortLevels"].as_array())
            .or_else(|| row["capabilities"]["effortLevels"].as_array())
            .is_some_and(|levels| levels.iter().any(|v| v == level))
    {
        return Err(invalid("effort is not offered by instance"));
    }
    Ok((scope, model.to_owned(), effort.map(str::to_owned)))
}

async fn save_bot(
    state: LocalState,
    existing: Option<i64>,
    mut body: Value,
) -> Result<Json<Value>, HttpError> {
    let fields = body
        .as_object_mut()
        .ok_or_else(|| invalid("bot must be a JSON object"))?;
    if existing.is_none()
        && let Some(Value::Object(settings)) = fields.remove("settings")
    {
        for (key, value) in settings {
            fields.entry(key).or_insert(value);
        }
    }
    let selection = fields.remove("modelSelection");
    if fields
        .remove("requireAvailableModel")
        .is_some_and(|v| !v.is_boolean())
    {
        return Err(invalid("requireAvailableModel must be boolean"));
    }
    let scoped = match &selection {
        Some(selection) => Some(checked_model_selection(&state, selection).await?),
        None => None,
    };
    let section = fields
        .remove("section")
        .map(|v| match v {
            Value::String(section) => Ok(section),
            _ => Err(invalid("section must be a string")),
        })
        .transpose()?;
    let profile = serde_json::from_value(body).map_err(|e| invalid(&e.to_string()))?;
    let result = database(state, move |db| {
        let (id, profile) = match scoped {
            Some((scope, model, effort)) => match existing {
                Some(bot) => db.change_bot_model(bot, &scope, &model, effort.as_deref())?,
                None => db.create_bot_with_model(
                    &profile,
                    section.as_deref(),
                    &scope,
                    &model,
                    effort.as_deref(),
                )?,
            },
            None => db.create_bot_with_profile(&profile, section.as_deref())?,
        };
        let mut bot = db.task_settings(id)?;
        bot["name"] = json!(profile.name);
        bot["title"] = json!(profile.title);
        bot["description"] = json!(profile.description);
        if let Some(selection) = selection {
            bot["modelSelection"] = selection;
        }
        Ok(json!({"bot":bot}))
    })
    .await?;
    Ok(result)
}
