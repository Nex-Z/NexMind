use super::tasks::{database, invalid};
use super::*;
use axum::extract::rejection::JsonRejection;
use nexmind::room_threads::RoomThreadPatch;

pub(super) async fn patch_mcp_channel(
    State(state): State<LocalState>,
    Path(id): Path<i64>,
    Json(args): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    database(state, move |db| {
        Ok(json!({"success":true,"channel":db.patch_configured_channel(id,&args)?}))
    })
    .await
}
pub(super) async fn create_mcp_channel(
    State(state): State<LocalState>,
    Json(args): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    use nexmind::{channel::Channel, room::Policy};
    let name = args["name"].as_str().unwrap_or_default().trim();
    let section = args
        .get("section")
        .map(|v| v.as_str().unwrap_or_default().trim());
    let bulletin = args
        .get("bulletin")
        .map_or(Some(""), Value::as_str)
        .ok_or_else(|| invalid("invalid bulletin"))?;
    if name.is_empty()
        || name.encode_utf16().count() > 100
        || section.is_some_and(|s| s.is_empty() || s.encode_utf16().count() > 60)
        || bulletin.encode_utf16().count() > 12000
    {
        return Err(invalid("invalid channel profile"));
    }
    let mut members = Vec::new();
    for v in args["member_ids"]
        .as_array()
        .ok_or_else(|| invalid("member_ids required"))?
    {
        let id = v
            .as_str()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .filter(|id| *id > 0)
            .ok_or_else(|| invalid("invalid member"))?;
        if members.contains(&id) {
            return Err(invalid("duplicate member"));
        }
        members.push(id);
    }
    if members.is_empty() {
        return Err(invalid("at least one member required"));
    }
    let responder = &args["default_responder"];
    let policy = match responder["kind"].as_str() {
        None if args.get("default_responder").is_none() => Policy::Member(members[0]),
        Some("everyone") => Policy::Everyone,
        Some("mentions") => Policy::Mentions,
        Some("member") => Policy::Member(
            responder["bot_id"]
                .as_str()
                .and_then(|s| s.trim().parse().ok())
                .filter(|id| members.contains(id))
                .ok_or_else(|| invalid("responder must be a channel member"))?,
        ),
        _ => return Err(invalid("invalid default responder")),
    };
    let channel = Channel {
        name: name.into(),
        instructions: bulletin.into(),
        folder: String::new(),
        members,
    };
    let section = section.map(str::to_owned);
    database(state,move|db|Ok(json!({"success":true,"channel":db.create_configured_channel(&channel,section.as_deref(),policy)?}))).await
}

pub(super) async fn read(
    State(state): State<LocalState>,
    Path(room): Path<i64>,
    body: Option<Json<Value>>,
) -> Result<Json<Value>, HttpError> {
    use nexmind::room_reads::ReadSelection;
    let body = body.map(|Json(v)| v).unwrap_or(Value::Null);
    let selection = if let Some(ids) = body["threadIds"].as_array() {
        if ids.len() > 500 || ids.iter().any(|v| !v.is_string()) {
            return Err(invalid("threadIds must be up to 500 of the room's threads"));
        }
        ReadSelection::Many(ids.iter().filter_map(|v| key(v.as_str()?).ok()).collect())
    } else if body["threadId"].is_null() {
        ReadSelection::Active
    } else {
        ReadSelection::One(key(body["threadId"].as_str().unwrap_or_default())?)
    };
    database(state, move |db| db.mark_room_reads(room, selection, false)).await
}

pub(super) async fn mark_active(
    State(state): State<LocalState>,
    Path(room): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    let unread = body
        .as_object()
        .filter(|v| v.len() == 1)
        .and_then(|v| v.get("unread"))
        .and_then(Value::as_bool)
        .ok_or_else(|| invalid("expected boolean unread"))?;
    database(state, move |db| {
        db.mark_room_reads(room, nexmind::room_reads::ReadSelection::Active, unread)
    })
    .await
}

fn minutes(v: &Value) -> Result<u16, HttpError> {
    v.as_f64()
        .filter(|n| n.fract() == 0. && (1.0..=1440.0).contains(n))
        .map(|n| n as u16)
        .ok_or_else(|| invalid("turn limit must be a whole number from 1 to 1440"))
}
pub(super) async fn config(State(state): State<LocalState>) -> Result<Json<Value>, HttpError> {
    database(state, |db| db.workspace_config()).await
}
pub(super) async fn update_config(
    State(state): State<LocalState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    let mut fields = body
        .as_object()
        .cloned()
        .ok_or_else(|| invalid("expected workspace settings"))?;
    let about = fields
        .remove("profile")
        .map(|v| {
            v.as_object()
                .filter(|o| o.len() == 1)
                .and_then(|o| o.get("aboutMe"))
                .and_then(Value::as_str)
                .filter(|s| s.encode_utf16().count() <= 24000)
                .map(str::to_owned)
                .ok_or_else(|| invalid("expected profile.aboutMe up to 24000 characters"))
        })
        .transpose()?;
    let limit = fields
        .remove("rooms")
        .map(|v| {
            if v.as_object().is_none_or(|o| o.len() != 1) {
                return Err(invalid("expected rooms.turnTimeoutMinutes"));
            }
            minutes(&v["turnTimeoutMinutes"])
        })
        .transpose()?;
    let live = fields
        .remove("live")
        .map(|v| super::speech::live_patch(v, true))
        .transpose()?;
    if !fields.is_empty() || (about.is_none() && limit.is_none() && live.is_none()) {
        return Err(invalid("unsupported workspace setting"));
    }
    database(state, move |db| {
        db.update_workspace_config(about.as_deref(), limit, live)
    })
    .await
}
fn key(raw: &str) -> Result<i64, HttpError> {
    match Thread::from_wire(raw) {
        Some(Thread::Channel(n)) => Ok(n),
        _ => Err(error(StatusCode::NOT_FOUND, "no such channel task")),
    }
}
fn task(group: &Value, id: i64) -> rusqlite::Result<Value> {
    let key = Thread::Channel(id).wire_id();
    group["tasks"]
        .as_array()
        .and_then(|v| v.iter().find(|t| t["threadId"] == key))
        .cloned()
        .ok_or(rusqlite::Error::QueryReturnedNoRows)
}
pub(super) async fn create(
    State(state): State<LocalState>,
    Path(room): Path<i64>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let Json(body) = body.map_err(|_| invalid("body must be a JSON object"))?;
    let obj = body
        .as_object()
        .ok_or_else(|| invalid("body must be a JSON object"))?;
    let title = obj
        .get("title")
        .map(|v| v.as_str().ok_or_else(|| invalid("title must be text")))
        .transpose()?
        .unwrap_or_default()
        .to_owned();
    let activate = obj
        .get("activate")
        .map(|v| {
            v.as_bool()
                .ok_or_else(|| invalid("activate must be a boolean"))
        })
        .transpose()?
        .unwrap_or(true);
    let result = database(state, move |db| {
        let id = db.create_room_thread(room, &title, activate)?;
        created(db, room, id)
    })
    .await?;
    Ok((StatusCode::CREATED, result))
}
fn created(db: &Workspace, room: i64, id: i64) -> rusqlite::Result<Value> {
    let mut group = db.room_settings(room)?;
    let entry = task(&group, id)?;
    let active = key_from_settings(&group)?;
    if let Some(page) = db.wire_page(Thread::Channel(active), Cursor::Tail, PAGE_SIZE)? {
        for k in ["messages", "activeLeafId", "hasMore"] {
            group[k] = page[k].clone();
        }
    }
    Ok(json!({"group":group,"task":entry}))
}
pub(super) async fn fork(
    State(state): State<LocalState>,
    Path((room, raw)): Path<(i64, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let id = key(&raw)?;
    let anchor = super::tasks::parse_anchor(Thread::Channel(id), body)?;
    let out = database(state, move |db| {
        let copy = db.fork_room_thread(room, id, anchor)?;
        created(db, room, copy)
    })
    .await?;
    Ok((StatusCode::CREATED, out))
}
fn key_from_settings(group: &Value) -> rusqlite::Result<i64> {
    match group["threadId"].as_str().and_then(Thread::from_wire) {
        Some(Thread::Channel(n)) => Ok(n),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}
pub(super) async fn switch(
    State(state): State<LocalState>,
    Path((room, raw)): Path<(i64, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, HttpError> {
    let id = key(&raw)?;
    let size = super::tasks::switch_size(&query)?;
    database(state, move |db| db.switch_room_response(room, id, size)).await
}
pub(super) async fn update(
    State(state): State<LocalState>,
    Path((room, raw)): Path<(i64, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let id = key(&raw)?;
    let Json(body) = body.map_err(|_| invalid("body must be a JSON object"))?;
    let obj = body
        .as_object()
        .filter(|v| {
            !v.is_empty()
                && v.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "title" | "closed" | "pinned" | "archivedAt" | "turnTimeoutMinutes"
                    )
                })
        })
        .ok_or_else(|| invalid("unsupported channel thread setting"))?;
    let boolean = |k: &str| {
        obj.get(k)
            .map(|v| {
                v.as_bool()
                    .ok_or_else(|| invalid(&format!("{k} must be a boolean")))
            })
            .transpose()
    };
    let limit = obj
        .get("turnTimeoutMinutes")
        .map(|v| {
            if v.is_null() {
                Ok(None)
            } else {
                minutes(v).map(Some)
            }
        })
        .transpose()?;
    let patch = RoomThreadPatch {
        limit,
        title: obj
            .get("title")
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| invalid("title must be text"))
            })
            .transpose()?,
        pinned: boolean("pinned")?,
        closed: boolean("closed")?,
        archived: obj
            .get("archivedAt")
            .map(|v| {
                if v.is_null() {
                    Ok(None)
                } else {
                    v.as_f64()
                        .filter(|n| n.is_finite() && *n >= 0.)
                        .map(Some)
                        .ok_or_else(|| invalid("invalid archive timestamp"))
                }
            })
            .transpose()?,
    };
    database(state, move |db| {
        db.patch_room_thread(room, id, patch)?;
        Ok(json!({"task":task(&db.room_settings(room)?,id)?}))
    })
    .await
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn room_routes_validate_ownership_paging_and_author_of_closure()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("db");
        let mut db = Workspace::open(&path)?;
        let channel = nexmind::channel::Channel {
            name: "A".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![],
        };
        let room = db.create_channel(&channel)?;
        let peer = db.create_channel(&channel)?;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let router = routes(Workspace::open(&path)?, addr.port());
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let client = reqwest::Client::builder().no_proxy().build()?;
        let base = format!("http://{addr}/api/groups/{room}/tasks");
        assert_eq!(
            client
                .post(&base)
                .json(&json!({"title":42}))
                .send()
                .await?
                .status(),
            400
        );
        let response = client
            .post(&base)
            .json(&json!({"activate":false}))
            .send()
            .await?;
        assert_eq!(response.status(), 201);
        let value = response.json::<Value>().await?;
        let thread = value["task"]["threadId"].as_str().unwrap();
        assert_eq!(value["group"]["threadId"], "channel-1");
        let route = format!("{base}/{thread}");
        assert_eq!(
            client
                .post(format!("{route}?messages=-1"))
                .send()
                .await?
                .status(),
            400
        );
        assert_eq!(
            client
                .post(format!("http://{addr}/api/groups/{peer}/tasks/{thread}"))
                .send()
                .await?
                .status(),
            404
        );
        assert_eq!(db.room_settings(room)?["threadId"], "channel-1");
        let Some(Thread::Channel(id)) = Thread::from_wire(thread) else {
            panic!("expected a room conversation")
        };
        for i in 0..203 {
            db.send_channel(id, &format!("line {i}"))?;
        }
        let config = format!("http://{addr}/api/config");
        let initial = client.get(&config).send().await?.json::<Value>().await?;
        assert_eq!(initial["rooms"]["turnTimeoutMinutes"], 5);
        for invalid in [json!("1"), json!(0), json!(1441), json!(1.1), Value::Null] {
            assert_eq!(
                client
                    .put(&config)
                    .json(&json!({"rooms":{"turnTimeoutMinutes":invalid}}))
                    .send()
                    .await?
                    .status(),
                400
            );
        }
        assert_eq!(
            client
                .put(&config)
                .json(&json!({"rooms":{"turnTimeoutMinutes":9}}))
                .send()
                .await?
                .status(),
            200
        );
        assert_eq!(db.room_limit(id)?, 9);
        assert_eq!(
            client
                .patch(&route)
                .json(&json!({"turnTimeoutMinutes":0,"pinned":true}))
                .send()
                .await?
                .status(),
            400
        );
        let custom = client
            .patch(&route)
            .json(&json!({"turnTimeoutMinutes":1}))
            .send()
            .await?
            .json::<Value>()
            .await?;
        assert_eq!(custom["task"]["turnTimeoutMinutes"], 1);
        assert!(custom["task"].get("pinned").is_none());
        assert_eq!(db.room_limit(room)?, 9);
        assert_eq!(db.room_limit(id)?, 1);
        let cleared = client
            .patch(&route)
            .json(&json!({"turnTimeoutMinutes":null}))
            .send()
            .await?
            .json::<Value>()
            .await?;
        assert!(cleared["task"].get("turnTimeoutMinutes").is_none());
        assert_eq!(db.room_limit(id)?, 9);
        let read_url = format!("http://{addr}/api/groups/{room}/read");
        let bad = vec!["x"; 501];
        for body in [json!({"threadIds":bad}), json!({"threadIds":[1]})] {
            assert_eq!(
                client.post(&read_url).json(&body).send().await?.status(),
                400
            );
        }
        assert_eq!(
            client
                .post(&read_url)
                .json(&json!({"threadId":"channel-2"}))
                .send()
                .await?
                .status(),
            404
        );
        let bulk = client
            .post(&read_url)
            .json(&json!({"threadIds":[thread,thread,"channel-2","unknown"]}))
            .send()
            .await?
            .json::<Value>()
            .await?;
        assert_eq!(bulk["read"], 1);
        assert_eq!(bulk["group"]["threadId"], "channel-1");
        let patch_url = format!("http://{addr}/api/groups/{room}");
        assert_eq!(
            client
                .patch(&patch_url)
                .json(&json!({"unread":true}))
                .send()
                .await?
                .json::<Value>()
                .await?["group"]["unread"],
            true
        );
        assert_eq!(
            client.post(&read_url).send().await?.json::<Value>().await?["group"]["unread"],
            false
        );
        let all = client.post(&route).send().await?.json::<Value>().await?;
        assert_eq!(all["group"]["lastReadMessageId"], "room-203");
        assert_eq!(all["group"]["messages"].as_array().unwrap().len(), 203);
        let tail = client
            .post(format!("{route}?messages=1"))
            .send()
            .await?
            .json::<Value>()
            .await?;
        assert_eq!(tail["group"]["messages"][0]["text"], "line 202");
        assert_eq!(tail["group"]["hasMore"], true);
        let close = client
            .patch(&route)
            .json(&json!({"closed":true,"pinned":true,"archivedAt":0}))
            .send()
            .await?
            .json::<Value>()
            .await?;
        assert_eq!(close["task"]["closedBy"]["kind"], "person");
        assert_eq!(
            client
                .patch(&route)
                .json(&json!({"closedBy":{"id":"sender"},"closed":false}))
                .send()
                .await?
                .status(),
            400
        );
        let settings = client
            .post(format!("{route}?messages=0"))
            .send()
            .await?
            .json::<Value>()
            .await?;
        assert!(settings["group"].get("messages").is_none());
        assert_eq!(
            settings["group"]["tasks"][0]["closedAt"],
            close["task"]["closedAt"]
        );
        server.abort();
        Ok(())
    }
}
pub(super) async fn summary(
    State(state): State<LocalState>,
    Path(room): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, HttpError> {
    let fail = || {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to read room threads",
        )
    };
    let permit = state.read_jobs.acquire_owned().await.map_err(|_| fail())?;
    let path = state.store.lock().await.search_path().ok_or_else(fail)?;
    let archived = query.get("archived").is_some_and(|s| s == "1");
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        nexmind::room_feed::read(&path, room, archived)
            .map(|rows| json!({"threads":rows.iter().map(|s|s.wire()).collect::<Vec<_>>()}))
    })
    .await
    .map_err(|_| fail())?
    .map_err(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => error(StatusCode::NOT_FOUND, "no such room"),
        _ => fail(),
    })?;
    Ok(Json(result))
}
fn last_room(error: HttpError) -> HttpError {
    if error.0 == StatusCode::BAD_REQUEST {
        invalid("a channel keeps at least one task")
    } else {
        error
    }
}
pub(super) async fn bulk_delete(
    State(state): State<LocalState>,
    Path(room): Path<i64>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let (requested, closed) = super::tasks::delete_request(body, key)?;
    database(state, move |db| {
        let ids = requested
            .iter()
            .filter_map(|(_, id)| *id)
            .collect::<Vec<_>>();
        let report = db.delete_room_threads(room, &ids, closed)?;
        let mut value = super::tasks::delete_result(requested, report, Thread::Channel);
        value["group"] = db.room_settings(room)?;
        Ok(value)
    })
    .await
    .map_err(last_room)
}
pub(super) async fn remove(
    State(state): State<LocalState>,
    Path((room, raw)): Path<(i64, String)>,
) -> Result<Json<Value>, HttpError> {
    let id = key(&raw)?;
    let Json((reason, group)) = database(state, move |db| {
        let report = db.delete_room_threads(room, &[id], false)?;
        Ok((report.refused.first().map(|r| r.1), db.room_settings(room)?))
    })
    .await
    .map_err(last_room)?;
    match reason {
        Some("busy") => Err(error(
            StatusCode::CONFLICT,
            "this task is running — stop it first",
        )),
        Some(_) => Err(error(StatusCode::NOT_FOUND, "no such channel task")),
        None => Ok(Json(json!({"group":group}))),
    }
}

pub(super) async fn hold(
    State(state): State<LocalState>,
    Path(room): Path<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let malformed = || invalid("body must contain a room member botId and boolean held");
    let Json(body) = body.map_err(|_| malformed())?;
    let id = body["botId"]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
        .ok_or_else(malformed)?;
    let held = body["held"]
        .as_bool()
        .filter(|_| body.as_object().is_some_and(|o| o.len() == 2))
        .ok_or_else(malformed)?;
    let room = room
        .parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such room"))?;
    let id = id.parse::<i64>().map_err(|_| {
        error(
            StatusCode::NOT_FOUND,
            "that bot is not a member of this room",
        )
    })?;
    database(state, move |db| {
        db.set_room_hold(room, id, held)?;
        Ok(json!({"ok":true,"group":db.room_settings(room)?}))
    })
    .await
}
