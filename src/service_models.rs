use nexmind::{
    connections::ModelConnection,
    ollama::{self, Provider},
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// A running service shares one client pool across the model browser and the
/// generation workers. A credential replacement also replaces the pool.
#[derive(Default)]
pub(crate) struct Engines {
    current: Mutex<Option<(Option<ModelConnection>, Arc<Provider>)>>,
    catalog: tokio::sync::Mutex<Option<Snapshot>>,
    grok_snapshot: Arc<tokio::sync::Mutex<Option<GrokSnapshot>>>,
    claude_snapshot: tokio::sync::Mutex<Option<(Option<std::path::PathBuf>, Instant, Value)>>,
    cursor_catalog: tokio::sync::Mutex<Option<(Option<std::path::PathBuf>, Instant, Value)>>,
    copilot_catalog: Arc<tokio::sync::Mutex<Option<([u8; 32], Instant, Duration, Value)>>>,
    opencode_catalog: tokio::sync::Mutex<Option<(Instant, Value)>>,
    codex_catalog: tokio::sync::Mutex<Option<(String, Instant, Value)>>,
}
struct Snapshot {
    provider: Arc<Provider>,
    at: Instant,
    descriptor: Value,
}
struct GrokSnapshot {
    key: nexmind::grok::ProbeKey,
    checked: Instant,
    refreshing: bool,
    row: Value,
}
impl Engines {
    pub async fn describe_cursor(&self, refresh: bool) -> Value {
        let requested = Instant::now();
        let path = nexmind::cursor::executable();
        let mut cache = self.cursor_catalog.lock().await;
        if let Some((previous, checked, row)) = cache.as_ref()
            && previous == &path
            && (*checked >= requested || (!refresh && checked.elapsed() < Duration::from_secs(30)))
        {
            return row.clone();
        }
        let snapshot = nexmind::cursor::snapshot(path.as_deref()).await;
        let models = match path.as_deref() {
            Some(path) if snapshot["authenticated"] == true => {
                nexmind::cursor::discover_models(path).await
            }
            _ => nexmind::cursor::bundled_catalog(),
        };
        let row = json!({"instanceId":nexmind::cursor::INSTANCE,"driverKind":"cursorAgent",
            "displayName":"Cursor","snapshot":snapshot,"models":models});
        *cache = Some((path, Instant::now(), row.clone()));
        row
    }
    pub async fn describe_copilot(&self, refresh: bool) -> Value {
        let requested = Instant::now();
        let mut row = json!({"instanceId":nexmind::copilot::INSTANCE,"driverKind":"copilotAgent",
            "displayName":"GitHub Copilot","models":{"default":"auto","options":[{"id":"auto","label":"Auto"}]}});
        let path = match nexmind::copilot::executable() {
            Ok(path) => path,
            Err(reason) => {
                *self.copilot_catalog.lock().await = None;
                row["snapshot"] = json!({"state":"unavailable","reason":reason});
                return row;
            }
        };
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        digest.update(path.as_os_str().as_encoded_bytes());
        for name in [
            "COPILOT_HOME",
            "HOME",
            "USERPROFILE",
            "GH_HOST",
            "COPILOT_GITHUB_TOKEN",
        ] {
            digest.update([0]);
            digest.update(
                std::env::var_os(name)
                    .unwrap_or_default()
                    .as_encoded_bytes(),
            );
        }
        let key: [u8; 32] = digest.finalize().into();
        row["snapshot"] = json!({"state":"available"});
        let mut fallback = row.clone();
        if let Ok(cache) = self.copilot_catalog.try_lock()
            && let Some((previous, checked, ttl, cached)) = cache.as_ref()
            && previous == &key
        {
            if !refresh && checked.elapsed() < *ttl {
                return cached.clone();
            }
            fallback = cached.clone();
        }
        let shared = self.copilot_catalog.clone();
        let probe = tokio::spawn(async move {
            let mut cache = shared.lock().await;
            if let Some((previous, checked, ttl, cached)) = cache.as_ref()
                && previous == &key
            {
                if *checked >= requested || (!refresh && checked.elapsed() < *ttl) {
                    return cached.clone();
                }
                row["models"] = cached["models"].clone();
            }
            let ttl = match nexmind::copilot::discover(&path).await {
                Ok(catalog) => {
                    if let Some(catalog) = catalog {
                        row["models"] = catalog;
                    }
                    300
                }
                Err(reason) if reason == nexmind::copilot::LOGIN_REQUIRED => {
                    row["snapshot"] = json!({"state":"unavailable","reason":reason});
                    60
                }
                Err(_) => 15,
            };
            *cache = Some((key, Instant::now(), Duration::from_secs(ttl), row.clone()));
            row
        });
        if refresh {
            probe.await.unwrap_or(fallback)
        } else {
            tokio::time::timeout(Duration::from_secs(3), probe)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(fallback)
        }
    }
    pub async fn describe_opencode(&self, fresh: bool) -> Value {
        let requested = Instant::now();
        let mut cache = self.opencode_catalog.lock().await;
        if let Some((checked, row)) = cache.as_ref()
            && (checked >= &requested || (!fresh && checked.elapsed() < Duration::from_secs(30)))
        {
            return row.clone();
        }
        let (snapshot, models) = match nexmind::opencode::catalog().await {
            Ok((default, ids)) => (
                json!({"state":"available"}),
                json!({"default":default,
                "options":ids }),
            ),
            Err(reason) => (
                json!({"state":"unavailable","reason":reason}),
                json!({"default":"","options":[]}),
            ),
        };
        let row = json!({"instanceId":nexmind::opencode::INSTANCE,"driverKind":"opencodeGo",
            "displayName":"OpenCode","snapshot":snapshot,"models":models});
        *cache = Some((Instant::now(), row.clone()));
        row
    }
    pub async fn describe_grok(&self, fresh: bool) -> Value {
        let requested = Instant::now();
        let mut cache = self.grok_snapshot.lock().await;
        let key = nexmind::grok::probe_key().await;
        if let Some(entry) = cache.as_mut()
            && entry.key == key
            && (!fresh || entry.checked >= requested)
        {
            if !entry.refreshing && entry.checked.elapsed() >= Duration::from_secs(300) {
                entry.refreshing = true;
                let checked = entry.checked;
                let shared = self.grok_snapshot.clone();
                tokio::spawn(async move {
                    let row = nexmind::grok::describe(&key).await;
                    let mut cache = shared.lock().await;
                    if let Some(entry) = cache.as_mut()
                        && entry.key == key
                        && entry.checked == checked
                    {
                        entry.row = row;
                        entry.checked = Instant::now();
                        entry.refreshing = false;
                    }
                });
            }
            return entry.row.clone();
        }
        let row = nexmind::grok::describe(&key).await;
        *cache = Some(GrokSnapshot {
            key,
            checked: Instant::now(),
            refreshing: false,
            row: row.clone(),
        });
        row
    }
    pub async fn describe_claude(&self, fresh: bool) -> Value {
        let requested = Instant::now();
        let path = nexmind::claude::executable();
        let mut cache = self.claude_snapshot.lock().await;
        if let Some((last, checked, row)) = cache.as_ref()
            && last == &path
            && ((!fresh && checked.elapsed() < Duration::from_secs(60)) || *checked >= requested)
        {
            return row.clone();
        }
        let mut snapshot = nexmind::claude::snapshot(path.as_deref()).await;
        if snapshot["state"] == "available"
            && snapshot.get("authenticated").is_none()
            && let Some((previous, _, row)) = cache.as_ref()
            && previous == &path
            && let Some(auth) = row["snapshot"]["authenticated"].as_bool()
        {
            snapshot["authenticated"] = json!(auth);
        }
        let models = nexmind::claude::catalog(snapshot["version"].as_str()).await;
        let row = json!({"instanceId":"claude","driverKind":"claudeAgent","displayName":"Claude Code","snapshot":snapshot,"models":models,"capabilities":{"effortLevels":["low","medium","high","xhigh","max"]}});
        *cache = Some((path, Instant::now(), row.clone()));
        row
    }
    pub async fn describe_codex(&self, path: String, fresh: bool) -> Value {
        let requested = Instant::now();
        let mut cache = self.codex_catalog.lock().await;
        if let Some((saved_path, checked, row)) = cache.as_ref()
            && saved_path == &path
            && ((!fresh && checked.elapsed() < Duration::from_secs(60)) || *checked >= requested)
        {
            return row.clone();
        }
        let models = tokio::time::timeout(
            Duration::from_secs(15),
            nexmind::codex::model_options(path.clone()),
        )
        .await
        .unwrap_or_else(|_| Err("Codex CLI 模型检测超时，请重试".into()));
        let row = match models {
            Ok(options) if !options.is_empty() => {
                json!({"instanceId":"codex","driverKind":"codex","displayName":"Codex CLI","snapshot":{"state":"available"},"models":{"default":options[0]["id"],"options":options}})
            }
            Ok(_) => descriptor("codex", "Codex CLI", Ok(vec![])),
            Err(reason) => descriptor("codex", "Codex CLI", Err(reason)),
        };
        *cache = Some((path, Instant::now(), row.clone()));
        row
    }
    pub fn provider(&self, saved: Option<ModelConnection>) -> Result<Arc<Provider>, String> {
        let mut current = self.current.lock().map_err(|_| "模型连接不可用")?;
        if let Some((from, p)) = &*current
            && from == &saved
        {
            return Ok(p.clone());
        }
        let provider = if let Some(c) = &saved {
            let env_url = std::env::var("NEXMIND_MODEL_BASE_URL")
                .ok()
                .and_then(|s| Provider::canonical_base(&s).ok());
            let key = env_url
                .filter(|s| s == &c.endpoint)
                .and_then(|_| std::env::var("NEXMIND_MODEL_API_KEY").ok());
            if c.credential.is_some() && key.as_deref().is_none_or(str::is_empty) {
                return Err("服务模式需要为已保存的连接配置对应端点和凭据".into());
            }
            Provider::connect(Some(&c.endpoint), key.as_deref())
        } else {
            Provider::configured()
        }
        .map_err(|e| e.to_string())?;
        let provider = Arc::new(provider);
        *current = Some((saved, provider.clone()));
        Ok(provider)
    }

    pub async fn describe(&self, saved: Option<ModelConnection>, fresh: bool) -> Value {
        let provider = match self.provider(saved) {
            Ok(p) => p,
            Err(reason) => return descriptor("openai-compat", "模型连接", Err(reason)),
        };
        let request_at = Instant::now();
        let mut cache = self.catalog.lock().await;
        if let Some(s) = &*cache
            && Arc::ptr_eq(&provider, &s.provider)
            && ((!fresh && s.at.elapsed() < Duration::from_secs(60)) || s.at >= request_at)
        {
            return s.descriptor.clone();
        }
        let catalog = ollama::discover_catalog((*provider).clone()).await;
        let default = catalog
            .as_ref()
            .ok()
            .and_then(|(_, default)| default.clone());
        let models = catalog.map(|(ids, _)| ids);
        let kind = if provider.label() == "Ollama" {
            "ollama"
        } else {
            "openai-compat"
        };
        let mut row = descriptor(kind, provider.label(), models);
        if let Some(default) = default {
            row["models"]["default"] = default.into();
        }
        *cache = Some(Snapshot {
            at: Instant::now(),
            provider,
            descriptor: row.clone(),
        });
        row
    }
}
fn descriptor(kind: &str, label: &str, models: Result<Vec<String>, String>) -> Value {
    let (models, state) = match models {
        Ok(ids) if !ids.is_empty() => (ids, json!({"state":"available"})),
        Ok(_) => (
            Vec::new(),
            json!({"state":"unavailable","reason":"当前端点没有可用的对话模型"}),
        ),
        Err(reason) => (Vec::new(), json!({"state":"unavailable","reason":reason})),
    };
    let default = models.first().map(String::as_str).unwrap_or("");
    let options = models
        .iter()
        .map(|id| json!({"id":id,"label":id}))
        .collect::<Vec<_>>();
    json!({"instanceId":kind,"driverKind":kind,"displayName":label,"snapshot":state,"models":{"default":default,"options":options}})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn expired_grok_snapshot_returns_last_row_then_refreshes_it() {
        let engines = Engines::default();
        let stale = json!({"old":true});
        *engines.grok_snapshot.lock().await = Some(GrokSnapshot {
            key: nexmind::grok::probe_key().await,
            checked: Instant::now() - Duration::from_secs(301),
            refreshing: false,
            row: stale.clone(),
        });
        assert_eq!(engines.describe_grok(false).await, stale);
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if engines.describe_grok(false).await["instanceId"] == "grok" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("background Grok status refresh");
    }
    use axum::{Json, Router, routing::get};
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[tokio::test]
    async fn catalog_observes_expiry_force_reload_and_scope_changes() {
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let router = Router::new()
            .route(
                "/v1/models",
                get(move || {
                    let n = h.fetch_add(1, Ordering::SeqCst);
                    async move { Json(json!({"data":[{"id":format!("model-{n}")}]})) }
                }),
            )
            .route(
                "/empty/v1/models",
                get(|| async { Json(json!({"data":[]})) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let settings = |path: &str| {
            Some(ModelConnection {
                endpoint: format!("{base}{path}"),
                credential: None,
            })
        };
        let e = Engines::default();
        let saved = settings("/v1/responses");
        let first = e.describe(saved.clone(), false).await;
        assert_eq!(first["models"]["default"], "model-0");
        assert_eq!(first["displayName"], "Responses API");
        assert_eq!(e.describe(saved.clone(), false).await, first);
        assert_eq!(
            e.describe(saved.clone(), true).await["models"]["default"],
            "model-1"
        );
        e.catalog.lock().await.as_mut().unwrap().at -= Duration::from_secs(61);
        assert_eq!(
            e.describe(saved, false).await["models"]["default"],
            "model-2"
        );
        assert_eq!(
            e.describe(settings("/empty/v1"), false).await["snapshot"]["state"],
            "unavailable"
        );
        assert_eq!(
            e.describe(settings("/v1"), false).await["models"]["default"],
            "model-3"
        );
        server.abort();
    }
}
