use super::*;
use serde_json::Value;

struct AboutMe {
    db: Workspace,
    input: Entity<InputState>,
    confirmed: String,
    facts: Vec<Value>,
    status: String,
    conflict: bool,
    pending: Option<Task<()>>,
    _events: Subscription,
}
impl Chat {
    pub(super) fn open_about_me(&self, w: &mut Window, cx: &mut Context<Self>) {
        let opened = (|| -> Result<_, Box<dyn std::error::Error>> {
            let db = Workspace::open(&self.store.search_path().ok_or("找不到工作区数据库")?)?;
            let confirmed = db.about_me()?;
            let facts = db.learned_facts()?;
            Ok(cx.new(|cx| {
                let input = cx.new(|cx| {
                    InputState::new(w, cx)
                        .auto_grow(5, 12)
                        .default_value(confirmed.clone())
                });
                let events = cx.subscribe_in(&input, w, |p: &mut AboutMe, _, e, w, cx| match e {
                    InputEvent::Change if p.input.read(cx).value().as_ref() != p.confirmed => {
                        p.status = "正在保存…".into();
                        p.pending = Some(cx.spawn_in(w, async move |page, cx| {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(650))
                                .await;
                            let _ = page.update_in(cx, |p, w, cx| p.save(w, cx));
                        }));
                        cx.notify();
                    }
                    InputEvent::Blur => {
                        p.save(w, cx);
                    }
                    _ => (),
                });
                AboutMe {
                    db,
                    input,
                    confirmed,
                    facts,
                    status: String::new(),
                    conflict: false,
                    pending: None,
                    _events: events,
                }
            }))
        })();
        let page = match opened {
            Ok(page) => page,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        w.open_dialog(cx, move |d, _, _| {
            let on_close = page.clone();
            d.title("关于我")
                .child(page.clone())
                .on_cancel(move |_, w, cx| on_close.update(cx, |p, cx| p.save(w, cx)))
        });
    }
}
impl AboutMe {
    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let value = self.input.read(cx).value().to_string();
        if value == self.confirmed {
            return true;
        }
        match self.db.save_about_me(&value, Some(&self.confirmed)) {
            Ok(Some(clean)) => {
                self.confirmed = clean;
                if self.confirmed != value {
                    self.input
                        .update(cx, |i, cx| i.set_value(self.confirmed.clone(), w, cx));
                }
                self.status = "已保存".into();
                self.conflict = false;
                cx.notify();
                true
            }
            result => {
                self.status = if matches!(result, Ok(None)) {
                    "资料已在其他窗口更改。可复制草稿后重新载入。".into()
                } else if value.encode_utf16().count() > 24000 {
                    "资料最多可保存 24,000 个字符。".into()
                } else {
                    "保存失败，请重试。".into()
                };
                self.conflict = true;
                cx.notify();
                false
            }
        }
    }
    fn reload(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match self
            .db
            .about_me()
            .and_then(|text| Ok((text, self.db.learned_facts()?)))
        {
            Ok((text, facts)) => {
                self.facts = facts;
                self.confirmed = text.clone();
                self.status.clear();
                self.conflict = false;
                self.input.update(cx, |i, cx| i.set_value(text, w, cx));
            }
            Err(e) => self.status = e.to_string(),
        }
        cx.notify();
    }
}
impl Render for AboutMe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = v_flex().gap_2().child(Input::new(&self.input)).child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(self.status.clone()),
        );
        if self.conflict {
            panel = panel.child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("reload-profile")
                            .compact()
                            .label("重新载入")
                            .on_click(cx.listener(|p, _, w, cx| p.reload(w, cx))),
                    )
                    .child(
                        Button::new("retry-profile")
                            .compact()
                            .label("重试")
                            .on_click(cx.listener(|p, _, w, cx| {
                                p.save(w, cx);
                            })),
                    ),
            );
        }
        if !self.facts.is_empty() {
            let mut facts = v_flex()
                .id("learned-facts")
                .max_h(px(240.))
                .overflow_y_scroll()
                .gap_2();
            for fact in &self.facts {
                let Some(id) = fact["id"].as_str().and_then(|s| s.parse::<i64>().ok()) else {
                    continue;
                };
                facts = facts.child(
                    h_flex()
                        .gap_2()
                        .child(
                            v_flex()
                                .flex_1()
                                .child(fact["text"].as_str().unwrap_or("").to_owned())
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "来自 {}",
                                            fact["botName"].as_str().unwrap_or("")
                                        )),
                                ),
                        )
                        .child(
                            Button::new(("remove-fact", id as usize))
                                .compact()
                                .ghost()
                                .label("移除")
                                .on_click(cx.listener(move |p, _, w, cx| {
                                    if p.save(w, cx) {
                                        match p.db.remove_learned(id) {
                                            Ok(_) => p.reload(w, cx),
                                            Err(e) => {
                                                p.status = e.to_string();
                                                cx.notify();
                                            }
                                        }
                                    }
                                })),
                        ),
                );
            }
            panel = panel
                .child(div().text_sm().child("机器人学到的偏好"))
                .child(facts);
        }
        panel
    }
}
