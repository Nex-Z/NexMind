use super::*;
use serde_json::Value;

pub(super) struct Plugins {
    bot: Option<i64>,
    db: Workspace,
    runtime: tokio::runtime::Handle,
    name: Entity<InputState>,
    input: Entity<InputState>,
    notice: String,
    document: Option<(String, String)>,
    servers: Vec<Value>,
    skills: Vec<nexmind::bot_skills::Skill>,
}
impl Chat {
    pub(super) fn open_plugins(&self, bot: Option<i64>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.store.search_path() else {
            return;
        };
        let db = match Workspace::open(&path) {
            Ok(db) => db,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        let page = cx.new(|cx| {
            let name = cx.new(|cx| InputState::new(w, cx).placeholder("服务器名称"));
            let input = cx.new(|cx| {
                if bot.is_some() {
                    InputState::new(w, cx)
                        .auto_grow(3, 8)
                        .placeholder("粘贴 SKILL.md 内容")
                } else {
                    InputState::new(w, cx).placeholder("服务器 URL")
                }
            });
            let mut page = Plugins {
                bot,
                db,
                runtime: self.runtime.clone(),
                name,
                input,
                notice: String::new(),
                document: None,
                servers: Vec::new(),
                skills: Vec::new(),
            };
            page.reload();
            page
        });
        w.open_dialog(cx, move |d, _, _| {
            d.title(if bot.is_some() {
                "技能与工具权限"
            } else {
                "插件 · MCP 服务器"
            })
            .child(page.clone())
        });
    }
}
impl Plugins {
    fn reload(&mut self) {
        let result = (|| -> rusqlite::Result<()> {
            self.servers = self.db.mcp_servers(self.bot)?;
            if let Some(bot) = self.bot {
                self.skills = self.db.bot_skills(bot)?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.notice = e.to_string();
        }
    }
    fn updated(&mut self, result: rusqlite::Result<()>, cx: &mut Context<Self>) {
        self.notice = result.err().map(|e| e.to_string()).unwrap_or_default();
        self.reload();
        cx.notify();
    }
    fn probe(&mut self, name: String, cx: &mut Context<Self>) {
        let (url, revision) = match self.db.start_mcp_probe(&name) {
            Ok(r) => r,
            Err(e) => {
                self.notice = e.to_string();
                cx.notify();
                return;
            }
        };
        let Some(path) = self.db.search_path() else {
            return;
        };
        self.notice = "正在检测 MCP 连接…".into();
        let pending = self.runtime.spawn(async move {
            let result = nexmind::mcp_http::discover(&url).await;
            let mut db = Workspace::open(&path).map_err(|e| e.to_string())?;
            if !db
                .finish_mcp_probe(&name, revision, result.as_deref().ok())
                .map_err(|e| e.to_string())?
            {
                return Err("检测已被更新的操作取代".to_owned());
            }
            result.map(|tools| format!("已连接 · {} 个工具", tools.len()))
        });
        cx.spawn(async move |page, cx| {
            let result = pending.await;
            let _ = page.update(cx, |p, cx| {
                p.notice = match result {
                    Ok(Ok(s)) | Ok(Err(s)) => s,
                    Err(e) => e.to_string(),
                };
                p.reload();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
impl Render for Plugins {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex()
            .id("bot-plugins")
            .max_h(px(560.))
            .overflow_y_scroll()
            .gap_2();
        if let Some(bot) = self.bot {
            body = body.child("已安装的技能");
            if self.skills.is_empty() {
                body = body.child("尚未安装技能");
            }
            for (i, skill) in self.skills.iter().enumerate() {
                let name = skill.name.clone();
                let read = name.clone();
                let remove = name.clone();
                let enabled = skill.enabled;
                body = body.child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new(("read-skill", i))
                                .ghost()
                                .label(name.clone())
                                .on_click(cx.listener(move |p, _, _, cx| {
                                    match p.db.skill_text(bot, &read) {
                                        Ok(text) => p.document = Some((read.clone(), text)),
                                        Err(e) => p.notice = e.to_string(),
                                    };
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(("enable-skill", i))
                                .compact()
                                .label(if enabled { "停用" } else { "启用" })
                                .on_click(cx.listener(move |p, _, _, cx| {
                                    let res = p.db.switch_skill(bot, &name, !enabled);
                                    p.updated(res, cx);
                                })),
                        )
                        .child(
                            Button::new(("remove-skill", i))
                                .compact()
                                .label("移除")
                                .on_click(cx.listener(move |p, _, _, cx| {
                                    let res = p.db.remove_skill(bot, &remove);
                                    p.document = None;
                                    p.updated(res, cx);
                                })),
                        ),
                );
            }
            if let Some((name, text)) = &self.document {
                body = body
                    .child(name.clone())
                    .child(div().text_sm().child(text.clone()));
            }
            body =
                body.child(Input::new(&self.input))
                    .child(Button::new("install-bot-skill").label("安装技能").on_click(
                        cx.listener(move |p, _, w, cx| {
                            let res =
                                p.db.install_skill_text(
                                    bot,
                                    "local:SKILL.md",
                                    &p.input.read(cx).value(),
                                )
                                .map(|_| ());
                            if res.is_ok() {
                                p.input.update(cx, |i, cx| i.set_value("", w, cx));
                            }
                            p.updated(res, cx);
                        }),
                    ))
                    .child("MCP 工具权限");
        } else {
            body = body
                .child(Input::new(&self.name))
                .child(Input::new(&self.input))
                .child(
                    Button::new("add-server")
                        .label("添加服务器")
                        .on_click(cx.listener(|p, _, _, cx| {
                            let name = p.name.read(cx).value().trim().to_owned();
                            let url = p.input.read(cx).value().trim().to_owned();
                            let result = p.db.add_mcp_server(&name, &url);
                            if result.is_ok() {
                                p.probe(name, cx);
                            } else {
                                p.updated(result, cx);
                            }
                        })),
                );
        }
        for (si, server) in self.servers.iter().enumerate() {
            let name = server["name"].as_str().unwrap_or("").to_owned();
            let enabled = server["enabled"] == true;
            let mut row = h_flex().gap_2().child(name.clone()).child(if enabled {
                "已连接"
            } else {
                "停用"
            });
            if self.bot.is_none() {
                let remove_name = name.clone();
                let name = name.clone();
                row = row.child(
                    Button::new(("test-server", si))
                        .compact()
                        .label("检测")
                        .on_click(cx.listener(move |p, _, _, cx| p.probe(name.clone(), cx))),
                );
                row = row.child(
                    Button::new(("remove-server", si))
                        .compact()
                        .label("移除")
                        .on_click(cx.listener(move |_, _, w, cx| {
                            let view = cx.weak_entity();
                            let server = remove_name.clone();
                            w.open_dialog(cx, move |dialog, _, _| {
                                let view = view.clone();
                                let server = server.clone();
                                dialog
                                    .title(format!("移除 {server}？"))
                                    .child("机器人的相关工具授权也会移除。")
                                    .confirm()
                                    .on_ok(move |_, _, cx| {
                                        let _ = view.update(cx, |page, cx| {
                                            let result = page.db.remove_mcp_server(&server);
                                            page.updated(result, cx);
                                        });
                                        true
                                    })
                            });
                        })),
                );
            }
            body = body.child(row);
            if let Some(bot) = self.bot {
                for (ti, t) in server["tools"].as_array().into_iter().flatten().enumerate() {
                    let tool = t["name"].as_str().unwrap_or("").to_owned();
                    let grant = t["granted"] == true;
                    let server = name.clone();
                    body = body.child(
                        Button::new(("grant-tool", si * 2000 + ti))
                            .compact()
                            .selected(grant)
                            .label(format!(
                                "{tool} · {}",
                                if grant { "已允许" } else { "未允许" }
                            ))
                            .on_click(cx.listener(move |p, _, _, cx| {
                                let res = p.db.allow_mcp_tool(bot, &server, &tool, !grant);
                                p.updated(res, cx);
                            })),
                    );
                }
            }
        }
        if !self.notice.is_empty() {
            body = body.child(self.notice.clone());
        }
        body
    }
}
