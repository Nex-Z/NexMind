use crate::{Workspace, history::Thread};
use rusqlite::{Result, Transaction, TransactionBehavior};
fn configured_tidy_hour(path: &std::path::Path) -> u32 {
    #[derive(serde::Deserialize, Default)]
    struct Settings {
        #[serde(default)]
        memory: Memory,
    }
    #[derive(serde::Deserialize, Default)]
    struct Memory {
        #[serde(rename = "tidyHour")]
        hour: Option<u32>,
    }
    std::fs::File::open(path.with_file_name("config.json"))
        .ok()
        .and_then(|file| serde_json::from_reader::<_, Settings>(std::io::BufReader::new(file)).ok())
        .and_then(|settings| settings.memory.hour)
        .filter(|hour| *hour < 24)
        .unwrap_or(3)
}
pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS disabled_bot_memory(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE);
        CREATE TABLE IF NOT EXISTS soul_mirrors(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE, hash TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS disabled_memory_upkeep(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE);
        CREATE TABLE IF NOT EXISTS memory_tidy_reports(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE, report TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS memory_model_runs(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE, run TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS memory_topic_cursor(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,path TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS bot_memory_models(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE, instance TEXT NOT NULL, model TEXT NOT NULL);")
}
impl Workspace {
    pub fn memory_model(&self, bot: i64) -> Result<Option<serde_json::Value>> {
        use rusqlite::OptionalExtension;
        self.0.query_row("SELECT instance,model FROM bot_memory_models WHERE bot=?", [bot], |r| Ok(serde_json::json!({"instanceId":r.get::<_,String>(0)?,"model":r.get::<_,String>(1)?}))).optional()
    }
    pub fn patch_memory_model(
        &self,
        bot: i64,
        model: Option<&str>,
        saved: Option<&crate::connections::ModelConnection>,
    ) -> Result<serde_json::Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        self.memory_enabled(bot)?;
        if model.is_some()
            && (self.local_cli_scope(bot)?.is_some() || self.model_connection()?.as_ref() != saved)
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        self.set_memory_model(bot, model.map(|m| ("openai-compat", m)))?;
        let result = serde_json::json!({"bot":self.task_settings(bot)?});
        tx.commit()?;
        Ok(result)
    }
    fn set_memory_model(&self, bot: i64, selection: Option<(&str, &str)>) -> Result<()> {
        if let Some((instance, model)) = selection {
            self.0.execute("INSERT INTO bot_memory_models VALUES(?,?,?) ON CONFLICT(bot) DO UPDATE SET instance=excluded.instance,model=excluded.model",rusqlite::params![bot,instance,model])?;
        } else {
            self.0
                .execute("DELETE FROM bot_memory_models WHERE bot=?", [bot])?;
        }
        Ok(())
    }
    pub fn memory_upkeep_status(&self, bot: i64) -> crate::memory_files::Result<serde_json::Value> {
        use rusqlite::OptionalExtension;
        let enabled = self
            .memory_enabled(bot)
            .optional()?
            .ok_or(crate::memory_files::Error::NotFound)?
            && self.memory_upkeep_preference(bot)?;
        let mut status = serde_json::json!({"enabled":enabled,"modelSteps":false});
        if self.local_cli_scope(bot)?.is_none() {
            let saved = self.model_connection()?;
            let stored_key = saved.as_ref().is_some_and(|c| c.credential.is_some());
            let endpoint = saved
                .map(|c| c.endpoint)
                .or_else(|| std::env::var("NEXMIND_MODEL_BASE_URL").ok());
            let scope = endpoint.as_deref().unwrap_or("http://127.0.0.1:11434/v1");
            if let Ok(scope) = crate::ollama::Provider::canonical_base(scope) {
                status["modelSteps"] = self.scoped_model(bot, &scope)?.is_some().into();
            }
            let env_key = std::env::var("NEXMIND_MODEL_API_KEY").is_ok_and(|k| !k.is_empty())
                && std::env::var("NEXMIND_MODEL_BASE_URL")
                    .ok()
                    .and_then(|s| crate::ollama::Provider::canonical_base(&s).ok())
                    .is_some_and(|s| {
                        crate::ollama::Provider::canonical_base(scope).ok().as_ref() == Some(&s)
                    });
            if (stored_key || env_key)
                && endpoint
                    .as_deref()
                    .is_some_and(crate::connections::is_openrouter_endpoint)
            {
                status["memoryModel"] = self
                    .memory_model(bot)?
                    .filter(|saved| saved["instanceId"] == "openai-compat")
                    .unwrap_or_else(|| serde_json::json!({"instanceId":"openai-compat"}));
                let run: Option<String> = self
                    .0
                    .query_row(
                        "SELECT run FROM memory_model_runs WHERE bot=?",
                        [bot],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(last) =
                    run.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                    && last["model"] == status["memoryModel"]["model"]
                    && last["instanceId"] == status["memoryModel"]["instanceId"]
                {
                    status["memoryModel"]["last"] = last;
                }
            }
        }
        let report: Option<String> = self
            .0
            .query_row(
                "SELECT report FROM memory_tidy_reports WHERE bot=?",
                [bot],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(report) = report {
            status["lastTidy"] = serde_json::from_str(&report).map_err(std::io::Error::other)?;
        }
        Ok(status)
    }

    pub fn tidy_memory(&self, bot: i64) -> crate::memory_files::Result<serde_json::Value> {
        let _guard = self.tidy_guard(bot)?;
        self.run_tidy(bot, chrono::Local::now())
    }

    pub fn tidy_with_http_model(
        &self,
        bot: i64,
        provider: crate::ollama::Provider,
        runtime: tokio::runtime::Handle,
    ) -> crate::memory_files::Result<serde_json::Value> {
        let _guard = self.tidy_guard(bot)?;
        self.run_model_tidy(bot, chrono::Local::now(), provider, runtime)
    }

    fn run_model_tidy(
        &self,
        bot: i64,
        now: chrono::DateTime<chrono::Local>,
        provider: crate::ollama::Provider,
        runtime: tokio::runtime::Handle,
    ) -> crate::memory_files::Result<serde_json::Value> {
        if self.local_cli_scope(bot)?.is_some() {
            return self.run_tidy(bot, now);
        }
        let connection = self.model_connection()?;
        let selected = self.memory_upkeep_status(bot)?["memoryModel"]["model"]
            .as_str()
            .map(str::to_owned);
        let Some(model) = selected
            .clone()
            .or(self.scoped_model(bot, provider.scope())?)
        else {
            return self.run_tidy(bot, now);
        };
        let mut report = self.run_tidy(bot, now)?;
        let index = crate::memory_files::INDEX;
        let ask = |prompt: &str, timeout: std::time::Duration| {
            use crate::ollama::ReplyEvent;
            runtime.block_on(async {
                let mut events = crate::ollama::start_reply(
                    &runtime,
                    provider.clone(),
                    model.clone(),
                    vec![serde_json::json!({"role":"user","content":prompt})],
                );
                tokio::time::timeout(timeout, async {
                    let mut text = String::new();
                    while let Some(event) = events.recv().await {
                        match event {
                            ReplyEvent::Text(s) => text.push_str(&s),
                            ReplyEvent::ReplaceText(s) => text = s,
                            ReplyEvent::End(Ok(())) => return Ok(text),
                            ReplyEvent::End(Err(e)) => return Err(e.memory_failure()),
                        }
                        if text.len() > 256 * 1024 {
                            return Err("request");
                        }
                    }
                    Err("request")
                })
                .await
                .unwrap_or(Err("timeout"))
            })
        };
        use rusqlite::OptionalExtension;
        use std::time::{Duration, Instant};
        let mut topics: Vec<String> = self
            .list_memory_files(bot, "memory")?
            .into_iter()
            .filter_map(|row| row["path"].as_str().map(str::to_owned))
            .filter(|path| path != crate::memory_archive::PATH)
            .collect();
        topics.sort();
        let cursor: Option<String> = self
            .0
            .query_row(
                "SELECT path FROM memory_topic_cursor WHERE bot=?",
                [bot],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(i) = topics.iter().position(|p| Some(p) == cursor.as_ref()) {
            topics.rotate_left(i + 1);
        }
        let mut topic_checks = 0;
        let mut topics_deferred = 0;
        let mut last_topic = None;
        let mut topic_start = None;
        let limit = Duration::from_secs(60);
        let today = now.date_naive().to_string();
        let mut changed_total = 0;
        let mut deferred_total = 0;
        for path in std::iter::once(index).chain(topics.iter().map(String::as_str)) {
            let topic = path != index;
            if topic {
                topic_start.get_or_insert_with(Instant::now);
            }
            let Some((hash, prompt)) = self.memory_contradiction_check(bot, path)? else {
                continue;
            };
            let remaining =
                topic_start.map_or(limit, |start| limit.saturating_sub(start.elapsed()));
            if topic && (topic_checks >= 4 || remaining.is_zero()) {
                topics_deferred += 1;
                continue;
            }
            if self.memory_upkeep_status(bot)?["enabled"] != true {
                return Err(crate::memory_files::Error::UpkeepDisabled);
            }
            if topic {
                topic_checks += 1;
                last_topic = Some(path);
            }
            let start = Instant::now();
            let mut answer = ask(&prompt, remaining);
            let mut fallback_used = None;
            if matches!(answer, Err("unavailable")) && selected.is_some() {
                let deadline = start + remaining;
                let automatic = runtime.block_on(async {
                    tokio::time::timeout(
                        deadline.saturating_duration_since(Instant::now()),
                        crate::ollama::discover_catalog(provider.clone()),
                    )
                    .await
                });
                let current = self.memory_upkeep_status(bot)?;
                match automatic {
                    Ok(Ok((_, Some(automatic))))
                        if automatic != model
                            && self.model_connection()? == connection
                            && current["memoryModel"]["model"] == model
                            && current["enabled"] == true =>
                    {
                        answer = runtime
                            .block_on(async {
                                tokio::time::timeout(
                                    deadline.saturating_duration_since(Instant::now()),
                                    crate::ollama::fallback_memory_text(
                                        &provider, &automatic, &prompt,
                                    ),
                                )
                                .await
                            })
                            .unwrap_or(Err("timeout"))
                            .map(|(text, used)| {
                                fallback_used = Some(used);
                                text
                            });
                    }
                    Err(_) => answer = Err("timeout"),
                    Ok(Err(_)) => answer = Err("request"),
                    _ => {}
                }
            }
            if self.memory_upkeep_status(bot)?["enabled"] != true {
                return Err(crate::memory_files::Error::UpkeepDisabled);
            }
            if let Some(model) = &selected {
                let mut run = serde_json::json!({"model":model,"instanceId":"openai-compat","state":"selected"});
                if let Some(used) = fallback_used {
                    run["state"] = "fallback".into();
                    run["used"] = used.into();
                } else if let Err(reason) = &answer {
                    run["state"] = "failed".into();
                    run["reason"] = (*reason).into();
                }
                self.0.execute("INSERT INTO memory_model_runs(bot,run) SELECT bot,? FROM bot_memory_models WHERE bot=? AND instance='openai-compat' AND model=? ON CONFLICT(bot) DO UPDATE SET run=excluded.run", rusqlite::params![run.to_string(),bot,model])?;
            }
            let Ok(answer) = answer else {
                if topic {
                    topics_deferred += 1;
                }
                report["note"] = "The contradiction check did not complete.".into();
                continue;
            };
            match self.apply_memory_contradictions(bot, path, &hash, &answer, &today) {
                Ok((changed, deferred)) => {
                    if report["contradictionsChecked"] == false
                        && report["note"] == "Only expired notes and exact duplicates were tidied."
                    {
                        report.as_object_mut().unwrap().remove("note");
                    }
                    changed_total += changed;
                    deferred_total += deferred;
                    report["contradictionsChecked"] = true.into();
                }
                Err(crate::memory_files::Error::Conflict(_)) => {
                    if topic {
                        topics_deferred += 1;
                    }
                    report["note"]="The notes changed during the check; contradictions wait for the next tidy-up.".into();
                }
                Err(e) => return Err(e),
            }
        }
        report["topicChecks"] = topic_checks.into();
        report["topicsDeferred"] = topics_deferred.into();
        if topics_deferred > 0 {
            let mut note = report["note"].as_str().unwrap_or_default().to_owned();
            if !note.is_empty() {
                note.push(' ');
            }
            note.push_str(&format!("{topics_deferred} topic checks deferred because of the budget, a timeout or concurrent edits."));
            report["note"] = note.into();
        }
        report["superseded"] = changed_total.into();
        report["deferred"] = deferred_total.into();
        let tx = self.0.unchecked_transaction()?;
        if let Some(path) = last_topic {
            tx.execute("INSERT INTO memory_topic_cursor VALUES(?,?) ON CONFLICT(bot) DO UPDATE SET path=excluded.path",rusqlite::params![bot,path])?;
        }
        tx.execute(
            "UPDATE memory_tidy_reports SET report=? WHERE bot=?",
            rusqlite::params![report.to_string(), bot],
        )?;
        tx.commit()?;
        Ok(report)
    }
    fn tidy_guard(&self, bot: i64) -> crate::memory_files::Result<std::fs::File> {
        use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
        let dir = self
            .memory_dir(bot, "", true)?
            .ok_or(crate::memory_files::Error::Path)?;
        let mut opts = cap_std::fs::OpenOptions::new();
        opts.create(true).write(true).follow(FollowSymlinks::No);
        let lock = dir.open_with(".nexmind-tidy-lock", &opts)?.into_std();
        lock.lock()?;
        Ok(lock)
    }

    fn run_tidy(
        &self,
        bot: i64,
        now: chrono::DateTime<chrono::Local>,
    ) -> crate::memory_files::Result<serde_json::Value> {
        if self.memory_upkeep_status(bot)?["enabled"] != true {
            return Err(crate::memory_files::Error::UpkeepDisabled);
        }
        let (duplicates, expired) = self.tidy_memory_entries(bot, &now.date_naive().to_string())?;
        let report = serde_json::json!({"at":now.timestamp_millis(),"duplicates":duplicates,"expired":expired,
            "superseded":0,"deferred":0,"contradictionsChecked":false,
            "note":"Only expired notes and exact duplicates were tidied."});
        self.0.execute("INSERT INTO memory_tidy_reports VALUES(?,?) ON CONFLICT(bot) DO UPDATE SET report=excluded.report", rusqlite::params![bot,report.to_string()])?;
        Ok(report)
    }

    fn scheduled_tidy(
        &self,
        now: chrono::DateTime<chrono::Local>,
        hour: u32,
        model: Option<&(crate::ollama::Provider, tokio::runtime::Handle)>,
    ) -> crate::memory_files::Result<()> {
        use chrono::Timelike;
        if now.hour() < hour {
            return Ok(());
        }
        for (bot, _) in self.bots()? {
            let check = || -> crate::memory_files::Result<()> {
                if !self.tidy_due(bot, now)? {
                    return Ok(());
                }
                let _guard = self.tidy_guard(bot)?;
                if self.tidy_due(bot, now)? {
                    if let Some((provider, runtime)) = model {
                        self.run_model_tidy(bot, now, provider.clone(), runtime.clone())?;
                    } else {
                        self.run_tidy(bot, now)?;
                    }
                }
                Ok(())
            };
            if let Err(e) = check() {
                eprintln!("机器人 {bot} 的定时记忆整理失败: {e}");
            }
        }
        Ok(())
    }

    fn tidy_due(
        &self,
        bot: i64,
        now: chrono::DateTime<chrono::Local>,
    ) -> crate::memory_files::Result<bool> {
        let status = self.memory_upkeep_status(bot)?;
        let last = status["lastTidy"]["at"]
            .as_i64()
            .and_then(chrono::DateTime::from_timestamp_millis);
        Ok(status["enabled"] == true
            && last.is_none_or(|last| {
                last.with_timezone(&chrono::Local).date_naive() < now.date_naive()
            })
            && !self.memory_busy(bot)?)
    }

    pub async fn memory_clock(
        path: std::path::PathBuf,
        provider: impl Fn(
            Option<crate::connections::ModelConnection>,
        ) -> Option<crate::ollama::Provider>
        + Send
        + Sync
        + 'static,
    ) {
        use tokio::time::{Duration, Instant, MissedTickBehavior};
        let provider = std::sync::Arc::new(provider);
        let start = Instant::now();
        let period = Duration::from_secs(600);
        let mut interval = tokio::time::interval_at(start + period, period);
        interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
        tokio::time::sleep_until(start + Duration::from_secs(60)).await;
        loop {
            let path = path.clone();
            let resolve = provider.clone();
            let runtime = tokio::runtime::Handle::current();
            match tokio::task::spawn_blocking(move || {
                let db = Self::open(&path)?;
                let model = resolve(db.model_connection()?).map(|p| (p, runtime));
                db.scheduled_tidy(
                    chrono::Local::now(),
                    configured_tidy_hour(&path),
                    model.as_ref(),
                )
            })
            .await
            {
                Ok(Ok(())) => {}
                Ok(Err(e)) => eprintln!("定时记忆整理失败: {e}"),
                Err(e) => eprintln!("定时记忆整理任务中断: {e}"),
            }
            interval.tick().await;
        }
    }
    pub fn memory_upkeep_preference(&self, bot: i64) -> Result<bool> {
        self.0.prepare_cached("SELECT NOT EXISTS(SELECT 1 FROM disabled_memory_upkeep u WHERE u.bot=b.id) FROM visible_bots b WHERE b.id=?")?.query_row([bot], |r| r.get(0))
    }

    pub fn set_memory_upkeep(&self, bot: i64, enabled: bool) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        if self.memory_upkeep_preference(bot)? != enabled {
            if enabled {
                tx.execute("DELETE FROM disabled_memory_upkeep WHERE bot=?", [bot])?;
            } else {
                tx.execute("INSERT INTO disabled_memory_upkeep VALUES(?)", [bot])?;
            }
        }
        tx.commit()
    }
    pub fn memory_enabled(&self, bot: i64) -> Result<bool> {
        self.0.prepare_cached("SELECT NOT EXISTS(SELECT 1 FROM disabled_bot_memory m WHERE m.bot=b.id) FROM visible_bots b WHERE b.id=?")?.query_row([bot],|r|r.get(0))
    }
    pub fn memory_busy(&self, bot: i64) -> Result<bool> {
        self.0
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM job_runs WHERE bot=? AND finished IS NULL)",
            )?
            .query_row([bot], |r| r.get(0))
    }
    pub fn set_memory_enabled(&self, bot: i64, enabled: bool) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        if self.memory_enabled(bot)? == enabled {
            return Ok(());
        }
        let runs = tx
            .prepare("SELECT thread FROM job_runs WHERE bot=? AND finished IS NULL")?
            .query_map([bot], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>>>()?;
        for raw in runs {
            let thread = Thread::from_wire(&raw).ok_or(rusqlite::Error::InvalidQuery)?;
            if self
                .turn_running(thread)
                .map_err(rusqlite::Error::ToSqlConversionFailure)?
            {
                return Err(rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                    Some("机器人正在回复".into()),
                ));
            }
        }
        if enabled {
            tx.execute("DELETE FROM disabled_bot_memory WHERE bot=?", [bot])?;
        } else {
            tx.execute("INSERT INTO disabled_bot_memory VALUES(?)", [bot])?;
        }
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        jobs::{End, JobResult},
        memory_files::INDEX,
        room::Turn,
    };
    use serde_json::json;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn explicit_memory_model_retains_auth_failure_until_selection_changes() -> JobResult<()> {
        use crate::{connections::ModelConnection, ollama::Provider};
        use axum::{Router, http::StatusCode, routing::post};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}", listener.local_addr()?);
        let mock = Router::new().route(
            "/v1/chat/completions",
            post(|axum::Json(body): axum::Json<serde_json::Value>| async move {
                let (status,reply) = match body["model"].as_str() {
                    Some("test/selected") => (StatusCode::UNAUTHORIZED,json!({})),
                    Some("test/other") => (StatusCode::NOT_FOUND,json!({"error":{"code":"model_not_found"}})),
                    Some("test/automatic") if body["stream"] == false => (StatusCode::OK,json!({"model":"vendor/served","choices":[{"message":{"content":"[]"}}]})),
                    _ => (StatusCode::BAD_REQUEST,json!({})),
                };
                (status,axum::Json(reply))
            }),
        );
        let mock = mock.route(
            "/v1/models",
            axum::routing::get(|| async { axum::Json(json!({"data":[{"id":"test/automatic"}]})) }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, mock).await });
        let runtime = tokio::runtime::Handle::current();
        let result = tokio::task::spawn_blocking(move || -> JobResult<()> {
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("workspace.sqlite3");
            let mut db = Workspace::open(&path)?;
            let bot = db.create_bot("Writer")?;
            let saved = ModelConnection { endpoint:"https://openrouter.ai/api/v1".into(), credential:Some(db.new_credential_id()?) };
            db.replace_model_connection(None,Some(&saved))?;
            db.patch_memory_model(bot,Some("test/selected"),Some(&saved))?;
            let notes = (1..=5).map(|i|format!("- 2025-01-0{i} · The item number is {i}.\n")).collect::<String>();
            db.write_memory(bot,INDEX,Some(&notes),None,"ui")?;
            // Supply a loopback transport for this protocol replay.
            let provider = Provider::connect(Some(&endpoint),None).unwrap();
            let report = db.tidy_with_http_model(bot,provider.clone(),runtime.clone())?;
            assert_eq!(report["contradictionsChecked"], false);
            assert_eq!(db.memory_file(bot,INDEX)?["text"],notes);
            drop(db);
            let db = Workspace::open(&path)?;
            let last = db.memory_upkeep_status(bot)?["memoryModel"]["last"].clone();
            assert_eq!(last,json!({"model":"test/selected","instanceId":"openai-compat","state":"failed","reason":"authentication"}));
            db.patch_memory_model(bot,Some("test/other"),Some(&saved))?;
            assert!(db.memory_upkeep_status(bot)?["memoryModel"].get("last").is_none());
            let report = db.tidy_with_http_model(bot,provider,runtime)?;
            assert_eq!(report["contradictionsChecked"],true);
            drop(db);
            let db = Workspace::open(&path)?;
            assert_eq!(db.memory_upkeep_status(bot)?["memoryModel"]["last"],json!({"model":"test/other","instanceId":"openai-compat","state":"fallback","used":"vendor/served"}));
            Ok(())
        }).await?;
        server.abort();
        result
    }
    #[test]
    fn tidy_hour_reloads_the_workspace_config() -> JobResult<()> {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("workspace.sqlite3");
        assert_eq!(configured_tidy_hour(&db), 3);
        for (value, expected) in [
            ("0", 0),
            ("23", 23),
            ("24", 3),
            ("-1", 3),
            ("2.5", 3),
            ("null", 3),
        ] {
            std::fs::write(
                db.with_file_name("config.json"),
                format!(r#"{{"memory":{{"tidyHour":{value}}}}}"#),
            )?;
            assert_eq!(configured_tidy_hour(&db), expected);
        }
        Ok(())
    }
    #[test]
    fn two_clocks_commit_one_daily_report() -> JobResult<()> {
        use chrono::{Local, TimeZone};
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("two-clocks.sqlite");
        let db = Workspace::open(&path)?;
        db.create_bot("Writer")?;
        db.0.execute_batch("CREATE TABLE daily_writes(bot INTEGER);
            CREATE TRIGGER count_insert AFTER INSERT ON memory_tidy_reports BEGIN INSERT INTO daily_writes VALUES(NEW.bot); END;
            CREATE TRIGGER count_update AFTER UPDATE ON memory_tidy_reports BEGIN INSERT INTO daily_writes VALUES(NEW.bot); END;")?;
        let second = Workspace::open(&path)?;
        let at = Local.with_ymd_and_hms(2026, 1, 15, 10, 0, 0).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let other = barrier.clone();
        let worker = std::thread::spawn(move || {
            other.wait();
            second.scheduled_tidy(at, 3, None).unwrap();
        });
        barrier.wait();
        db.scheduled_tidy(at, 3, None)?;
        worker.join().unwrap();
        let count: i64 =
            db.0.query_row("SELECT count(*) FROM daily_writes", [], |r| r.get(0))?;
        assert_eq!(count as usize, db.bots()?.len());
        Ok(())
    }
    #[test]
    fn daily_tidy_observes_local_hour_busy_bots_and_prior_reports() -> JobResult<()> {
        use chrono::{Local, TimeZone};
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("daily.sqlite"))?;
        let bot = db.create_bot("Ready")?;
        let busy = db.create_bot("Busy")?;
        let disabled = db.create_bot("Disabled")?;
        db.set_memory_upkeep(disabled, false)?;
        let run = db.start_turn(Thread::Bot(busy), Turn::single(busy))?;
        let at = |day, hour| Local.with_ymd_and_hms(2026, 1, day, hour, 0, 0).unwrap();
        db.scheduled_tidy(at(15, 2), 3, None)?;
        assert!(db.memory_upkeep_status(bot)?["lastTidy"].is_null());
        db.scheduled_tidy(at(15, 3), 3, None)?;
        let report = db.memory_upkeep_status(bot)?["lastTidy"].clone();
        assert_eq!(report["at"], at(15, 3).timestamp_millis());
        assert!(db.memory_upkeep_status(busy)?["lastTidy"].is_null());
        db.end_turn(run, None, End::Completed, "done")?;
        db.scheduled_tidy(at(15, 4), 3, None)?;
        assert_eq!(db.memory_upkeep_status(bot)?["lastTidy"], report);
        assert_eq!(
            db.memory_upkeep_status(busy)?["lastTidy"]["at"],
            at(15, 4).timestamp_millis()
        );
        db.scheduled_tidy(at(16, 3), 3, None)?;
        assert_eq!(
            db.memory_upkeep_status(bot)?["lastTidy"]["at"],
            at(16, 3).timestamp_millis()
        );
        assert!(db.memory_upkeep_status(disabled)?["lastTidy"].is_null());
        assert!(
            !db.memory_root(disabled)?
                .join(".nexmind-tidy-lock")
                .exists()
        );
        Ok(())
    }
    #[test]
    fn disabled_memory_survives_reopen_and_blocks_prompt_reads_writes_and_recall() -> JobResult<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("toggle.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Owner")?;
        let other = db.create_bot("Other")?;
        let task = db.create_project_task(bot, "Second", false, None)?;
        db.write_memory(bot, INDEX, Some("archipelago"), None, "ui")?;
        db.write_thread_notes(bot, task, Some("marigold"), None)?;
        db.set_memory_enabled(bot, false)?;
        let reopened = Workspace::open(&path)?;
        assert!(!reopened.memory_enabled(bot)? && reopened.memory_enabled(other)?);
        let (copy, _) = db.duplicate_bot(bot)?;
        assert!(reopened.memory_enabled(copy)?);
        assert_eq!(db.task_settings(bot)?["memoryEnabled"], false);
        db.send(task, "Hello")?;
        let prompt = db.prompt(task)?;
        assert_eq!(prompt.len(), 1);
        let run = db.start_turn(Thread::Bot(task), Turn::single(bot))?;
        assert!(reopened.set_memory_enabled(bot, true).is_err());
        for args in [
            json!({"action":"append","text":"no"}),
            json!({"action":"prefer","text":"no"}),
            json!({"action":"forget","old_text":"marigold"}),
        ] {
            assert!(
                db.model_memory(run.id(), "denied", args)?
                    .contains("disabled")
            );
        }
        assert!(
            db.recall_memory(run.id(), json!({"scope":"memory","query":"archipelago"}))?
                .contains("disabled")
        );
        db.end_turn(run, None, End::Completed, "hello")?;
        reopened.set_memory_enabled(bot, true)?;
        let prompt = db.prompt(task)?;
        for word in ["marigold", "archipelago"] {
            assert!(
                prompt
                    .iter()
                    .any(|m| m["content"].as_str().is_some_and(|s| s.contains(word)))
            );
        }
        Ok(())
    }
}
