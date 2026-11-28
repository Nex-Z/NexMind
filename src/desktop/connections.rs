use super::*;
use gpui_component::dialog::DialogButtonProps;
use nexmind::{connections::ModelConnection, ollama::Provider};

impl Chat {
    pub(super) fn check_grok(&self, w: &mut Window, cx: &mut Context<Self>) {
        w.push_notification("正在检测本机 Grok Build CLI…", cx);
        let task = self.runtime.spawn(async {
            let key = nexmind::grok::probe_key().await;
            let descriptor = nexmind::grok::describe(&key).await;
            let status = &descriptor["snapshot"];
            if let Some(reason) = status["reason"].as_str() {
                return reason.to_owned();
            }
            let login = match status["authenticated"].as_bool() {
                Some(true) => "已登录",
                Some(false) => "未登录，请运行 grok login",
                None => "登录状态未知",
            };
            format!(
                "{} · {login}",
                status["version"].as_str().unwrap_or("Grok Build CLI")
            )
        });
        cx.spawn_in(w, async move |_, cx| {
            let result = task
                .await
                .unwrap_or_else(|_| "Grok Build CLI 检测中断".into());
            let _ = cx.update(|w, cx| w.push_notification(result, cx));
        })
        .detach();
    }

    pub(super) fn check_claude(&self, w: &mut Window, cx: &mut Context<Self>) {
        w.push_notification("正在检测本机 Claude Code…", cx);
        let task = self.runtime.spawn(async {
            let path = nexmind::claude::executable();
            let snapshot = nexmind::claude::snapshot(path.as_deref()).await;
            match snapshot["reason"].as_str() {
                Some(reason) => reason.to_owned(),
                None => format!(
                    "{} · {} · {}",
                    snapshot["version"].as_str().unwrap_or("Claude Code"),
                    match snapshot["authenticated"].as_bool() {
                        Some(true) => "已登录",
                        Some(false) => "未登录，请运行 claude auth login",
                        None => "登录状态未知",
                    },
                    path.as_deref()
                        .map_or_else(String::new, |p| p.display().to_string())
                ),
            }
        });
        cx.spawn_in(w, async move |_, cx| {
            let result = task.await.unwrap_or_else(|_| "Claude Code 检测中断".into());
            let _ = cx.update(|w, cx| w.push_notification(result, cx));
        })
        .detach();
    }

    fn activate_connection(&mut self, provider: Provider, cx: &mut Context<Self>) {
        self.discovery_epoch = self.discovery_epoch.wrapping_add(1);
        self.discovering = false;
        self.upkeep_provider
            .send_replace(Some((self.connection.clone(), provider.clone())));
        self.provider = provider;
        self.provider_ready = true;
        self.error.clear();
        self.models.clear();
        self.model = None;
        if let Some(Thread::Bot(id)) = self.selected {
            match self
                .store
                .model_scope(id, &self.provider)
                .and_then(|s| self.store.scoped_model(id, s))
            {
                Ok(model) => self.model = model,
                Err(e) => self.error = e.to_string(),
            }
        }
        self.discover(cx);
        for thread in self.waiting.keys().copied().collect::<Vec<_>>() {
            self.schedule_waiting(thread, cx);
        }
        cx.notify();
    }

    pub(super) fn restore_connection(&mut self, cx: &mut Context<Self>) {
        let Some(config) = self.connection.clone() else {
            return;
        };
        let Some(handle) = &config.credential else {
            return;
        };
        self.provider_status = "正在读取系统凭据…".into();
        let read = cx.read_credentials(handle);
        cx.spawn(async move |view, cx| {
            let credential = read.await.ok().flatten();
            let provider = credential.as_ref().and_then(|(owner, bytes)| {
                if owner != &config.endpoint {
                    return None;
                }
                Provider::connect(Some(owner), Some(std::str::from_utf8(bytes).ok()?)).ok()
            });
            let _ = view.update(cx, |chat, cx| {
                if chat.connection.as_ref() != Some(&config) {
                    return;
                }
                if let Some(provider) = provider {
                    chat.activate_connection(provider, cx);
                } else {
                    chat.upkeep_provider.send_replace(None);
                    chat.provider_ready = false;
                    chat.provider_status =
                        "无法读取此端点的系统凭据，请在模型连接中重新输入密钥".into();
                    chat.error = chat.provider_status.clone();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn connection_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.connection_saving {
            w.push_notification("正在保存模型连接", cx);
            return;
        }
        let existing = self.connection.clone();
        let endpoint = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("https://…/v1")
                .default_value(
                    existing
                        .as_ref()
                        .map(|c| c.endpoint.clone())
                        .unwrap_or_default(),
                )
        });
        let same_key = existing.as_ref().is_some_and(|c| c.credential.is_some());
        let secret = cx.new(|cx| {
            InputState::new(w, cx)
                .masked(true)
                .placeholder(if same_key {
                    "已保存，留空可沿用"
                } else {
                    "可选"
                })
        });
        let current = self.provider.scope().to_owned();
        let view = cx.weak_entity();
        w.open_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            let endpoint = endpoint.clone();
            let secret = secret.clone();
            dialog
                .title("模型连接")
                .child(format!("当前端点  {current}"))
                .child("模型 API 地址（/v1 或 /v1/responses）")
                .child(Input::new(&endpoint))
                .child("API 密钥")
                .child(Input::new(&secret))
                .child("地址留空时恢复启动配置，密钥保存在系统凭据库。")
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("保存连接")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    let url = endpoint.read(cx).value().trim().to_owned();
                    let key = secret.read(cx).value().to_string();
                    view.update(cx, |chat, cx| match chat.save_connection(&url, &key, cx) {
                        Ok(()) => true,
                        Err(e) => {
                            w.push_notification(e, cx);
                            false
                        }
                    })
                    .unwrap_or(true)
                })
        });
    }
}

impl Chat {
    fn save_connection(
        &mut self,
        url: &str,
        key: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.connection_saving {
            return Err("正在保存模型连接".into());
        }
        let old = self.connection.clone();
        if url.is_empty() && !key.is_empty() {
            return Err("请先填入该密钥对应的服务地址".into());
        }
        let endpoint = if url.is_empty() {
            None
        } else {
            Some(Provider::canonical_base(url).map_err(|e| e.to_string())?)
        };
        let provider = match &endpoint {
            None => Provider::configured().map_err(|e| e.to_string())?,
            Some(url) => Provider::connect(Some(url), Some(key)).map_err(|e| e.to_string())?,
        };
        if key.is_empty()
            && old
                .as_ref()
                .is_some_and(|c| Some(&c.endpoint) == endpoint.as_ref() && c.credential.is_some())
        {
            self.restore_connection(cx);
            return Ok(());
        }
        let new_id = if key.is_empty() {
            None
        } else {
            Some(self.store.new_credential_id().map_err(|e| e.to_string())?)
        };
        let write = new_id
            .as_ref()
            .zip(endpoint.as_ref())
            .map(|(id, url)| cx.write_credentials(id, url, key.as_bytes()));
        let next = endpoint.map(|endpoint| ModelConnection {
            endpoint,
            credential: new_id.clone(),
        });
        self.connection_saving = true;
        self.provider_status = "正在保存模型连接…".into();
        cx.spawn(async move |view, cx| {
            if let Some(write) = write
                && write.await.is_err()
            {
                let _ = view.update(cx, |chat, cx| {
                    chat.connection_saving = false;
                    chat.error = "系统凭据库写入失败，原连接仍可使用".into();
                    chat.provider_status = chat.error.clone();
                    cx.notify();
                });
                return;
            }
            let saved = view
                .update(cx, |chat, cx| {
                    chat.connection_saving = false;
                    let result = chat
                        .store
                        .replace_model_connection(old.as_ref(), next.as_ref());
                    match result {
                        Ok(true) => {
                            chat.connection = next;
                            chat.error.clear();
                            chat.activate_connection(provider, cx);
                            true
                        }
                        other => {
                            chat.error = match other {
                                Ok(_) => {
                                    "模型连接已在另一窗口更新，请重新打开应用以读取新设置".into()
                                }
                                Err(e) => e.to_string(),
                            };
                            chat.provider_status = chat.error.clone();
                            cx.notify();
                            false
                        }
                    }
                })
                .unwrap_or(false);
            let retire = if saved {
                old.and_then(|c| c.credential)
            } else {
                new_id
            };
            if let Some(id) = retire
                && let Ok(delete) = cx.update(|cx| cx.delete_credentials(&id))
                && delete.await.is_err()
            {
                let _ = view.update(cx, |chat, cx| {
                    chat.error = "旧凭据未能从系统凭据库移除".into();
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
        Ok(())
    }
}
