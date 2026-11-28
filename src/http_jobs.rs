use super::*;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

async fn snapshot(
    state: &LocalState,
    thread: Thread,
    scope: &str,
    since: i64,
    full: bool,
) -> Result<Value, HttpError> {
    let db = state.store.clone().lock_owned().await;
    let scope = scope.to_owned();
    tokio::task::spawn_blocking(move || db.job_view(thread, &scope, since, full))
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "job reader stopped"))?
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "unable to read job"))?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such conversation"))
}

// One SQLite data-version check per interval for all outstanding requests.
// No database mutex, blocking task or timer is held between reads when idle.
async fn subscribe(state: &LocalState) -> watch::Receiver<()> {
    let mut shared = state.watch_jobs.lock().await;
    if let Some(sender) = shared.as_ref()
        && sender.receiver_count() > 0
    {
        return sender.subscribe();
    }
    let (sender, receiver) = watch::channel(());
    *shared = Some(sender.clone());
    let store = state.store.clone();
    tokio::spawn(async move {
        let mut observed = None;
        let mut last_wake = Instant::now();
        loop {
            tokio::select! {
                _=sender.closed()=>break,
                _=tokio::time::sleep(Duration::from_millis(150))=>{}
            }
            let db = store.clone().lock_owned().await;
            let version = tokio::task::spawn_blocking(move || db.data_version())
                .await
                .ok()
                .and_then(Result::ok);
            // A killed process releases its OS lock without touching SQLite.
            if observed != version
                || version.is_none()
                || last_wake.elapsed() >= Duration::from_secs(2)
            {
                observed = version;
                last_wake = Instant::now();
                if sender.send(()).is_err() {
                    break;
                }
            }
        }
    });
    receiver
}

pub(super) async fn job(
    State(state): State<LocalState>,
    Path(raw): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, HttpError> {
    let thread = Thread::from_wire(&raw)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such conversation"))?;
    let scope = query.get("scope").map(String::as_str).unwrap_or("job");
    if !matches!(scope, "job" | "turn") {
        return Err(error(StatusCode::BAD_REQUEST, "scope must be job or turn"));
    }
    let number = |name: &str, max: i64, default: i64| {
        let Some(raw) = query.get(name) else {
            return Some(default);
        };
        if raw.trim().is_empty() {
            return Some(0);
        }
        let value = raw.trim().parse::<f64>().ok()?;
        (value.is_finite() && value.fract() == 0. && value >= 0. && value <= max as f64)
            .then_some(value as i64)
    };
    let since = number(
        "since",
        9_007_199_254_740_991,
        chrono::Utc::now().timestamp_millis(),
    )
    .ok_or_else(|| {
        error(
            StatusCode::BAD_REQUEST,
            "since must be a server time in milliseconds",
        )
    })?;
    let wait = number("wait", 25_000, 0).ok_or_else(|| {
        error(
            StatusCode::BAD_REQUEST,
            "wait must be 0 to 25000 milliseconds",
        )
    })?;
    let full = query.get("full").is_some_and(|v| v == "1");
    let known = query.get("version").map(String::as_str).unwrap_or("");
    let mut view = snapshot(&state, thread, scope, since, full).await?;
    if wait == 0 || view["version"] != known {
        return Ok(Json(view));
    }
    let deadline = Instant::now() + Duration::from_millis(wait as u64);
    let mut updates = subscribe(&state).await;
    loop {
        view = snapshot(&state, thread, scope, since, full).await?;
        if view["version"] != known || Instant::now() >= deadline {
            return Ok(Json(view));
        }
        tokio::select! {
            _=tokio::time::sleep_until(deadline)=>{},
            result=updates.changed()=>{if result.is_err(){return Ok(Json(snapshot(&state,thread,scope,since,full).await?));}}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexmind::{jobs::End, room::Turn};
    #[tokio::test]
    async fn held_read_releases_on_change_timeout_and_disconnect()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("jobs.sqlite");
        let mut writer = Workspace::open(&path)?;
        let bot = writer.create_bot("Writer")?;
        let thread = Thread::Bot(bot);
        writer.send(bot, "question")?;
        let make = |reader| LocalState {
            ingress_port: None,
            speech_jobs: Arc::new(tokio::sync::Semaphore::new(2)),
            engines: Default::default(),
            store: Arc::new(Mutex::new(reader)),
            direct_wake: tokio::sync::mpsc::channel(1).0,
            read_jobs: Arc::new(tokio::sync::Semaphore::new(2)),
            watch_jobs: Default::default(),
        };
        let state = make(Workspace::open(&path)?);
        let read = |query| job(State(state.clone()), Path(thread.wire_id()), Query(query));
        let Json(idle) = read(HashMap::new()).await.unwrap();
        assert_eq!(idle["state"], "idle");
        let run = writer.start_turn(thread, Turn::single(bot))?;
        assert!(writer.start_turn(thread, Turn::single(bot)).is_err());
        assert!(writer.edit_bot_text(bot, 1, "new branch").is_err());
        assert!(writer.switch_version(bot, 1).is_err());
        let Json(running) = read(HashMap::new()).await.unwrap();
        assert_eq!(running["state"], "running");
        let mut params = HashMap::from([
            (
                "version".into(),
                running["version"].as_str().unwrap().into(),
            ),
            ("since".into(), running["since"].to_string()),
            ("wait".into(), "5000".into()),
        ]);
        let held = tokio::spawn(read(params.clone()));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!held.is_finished());
        writer.end_turn(run, Some(1), End::Completed, &"x".repeat(310))?;
        let Json(done) = tokio::time::timeout(Duration::from_secs(2), held)
            .await??
            .unwrap();
        assert_eq!(
            done["nodes"][0]["result"].as_str().unwrap().chars().count(),
            281
        );
        assert_eq!(done["state"], "completed");
        assert_eq!(done["counts"]["completed"], 1);
        params.insert("version".into(), done["version"].as_str().unwrap().into());
        params.insert("wait".into(), "60".into());
        params.insert("full".into(), "1".into());
        let start = Instant::now();
        let Json(same) = read(params.clone()).await.unwrap();
        assert!(start.elapsed() >= Duration::from_millis(60));
        assert_eq!(same["nodes"][0]["result"].as_str().unwrap().len(), 310);
        params.insert("wait".into(), "25000".into());
        let abandoned = tokio::spawn(read(params));
        tokio::time::sleep(Duration::from_millis(25)).await;
        abandoned.abort();
        let _ = abandoned.await;
        assert_eq!(
            state
                .watch_jobs
                .lock()
                .await
                .as_ref()
                .unwrap()
                .receiver_count(),
            0
        );
        let orphan = writer.start_turn(thread, Turn::single(bot))?;
        drop(orphan);
        let Json(failed) = read(HashMap::from([("since".into(), "0".into())]))
            .await
            .unwrap();
        assert_eq!(failed["nodes"][1]["outcome"], "interrupted");
        assert_eq!(failed["state"], "failed");
        for (key, value) in [
            ("scope", "all"),
            ("since", "-1"),
            ("wait", "25001"),
            ("wait", "0.5"),
        ] {
            assert_eq!(
                read(HashMap::from([(key.into(), value.into())]))
                    .await
                    .unwrap_err()
                    .0,
                StatusCode::BAD_REQUEST
            );
        }
        Ok(())
    }
}
