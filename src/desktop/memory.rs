use super::*;
use gpui_component::{Disableable, dialog::DialogButtonProps};
use nexmind::memory_files::{EDIT_BYTES, INDEX};
use serde_json::Value;

const EMPTY_NOTES: &str = "这里还没有记住任何内容。写下你希望它知道的任何事。";

struct ConversationNotes {
    error: String,
    thread: i64,
    document: nexmind::thread_notes::Document,
    input: Entity<InputState>,
    saved_at: Option<std::time::Instant>,
    pending: Option<Task<()>>,
    _events: Subscription,
}

pub(super) struct MemoryPage {
    manage_files: bool,
    notes: Option<ConversationNotes>,
    bot: i64,
    bot_name: String,
    enabled: bool,
    busy: bool,
    db: Workspace,
    overview: Value,
    path: String,
    hash: String,
    original: String,
    preview_page: usize,
    input: Entity<InputState>,
    changes: Vec<Value>,
    selected_change: Option<String>,
    error: String,
    saved_at: Option<std::time::Instant>,
    pending: Option<Task<()>>,
    _input_events: Subscription,
}
impl Chat {
    pub(super) fn flush_memory(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        match &self.panel {
            Some(panel::Detail::Memory(page)) => {
                page.update(cx, |page, cx| page.finish_editing(w, cx))
            }
            _ => true,
        }
    }
    pub(super) fn memory_page(
        &self,
        bot: i64,
        manage_files: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Entity<MemoryPage>, Box<dyn std::error::Error>> {
        let db = Workspace::open(&self.store.search_path().ok_or("找不到数据库")?)?;
        let enabled = db.memory_enabled(bot)?;
        let (overview, original, hash) = if enabled && manage_files {
            let mut overview = db.memory_overview(bot)?;
            let Some(Value::String(original)) = overview.get_mut("text").map(Value::take) else {
                return Err("记忆内容不可用".into());
            };
            let hash = overview["index"]["hash"].as_str().unwrap_or("").to_owned();
            (overview, original, hash)
        } else if enabled {
            let mut doc = db.memory_file(bot, INDEX)?;
            let Some(Value::String(text)) = doc.get_mut("text").map(Value::take) else {
                return Err("记忆内容不可用".into());
            };
            (
                Value::Null,
                text,
                doc["hash"].as_str().unwrap_or("").to_owned(),
            )
        } else {
            (Value::Null, String::new(), String::new())
        };
        let changes = if enabled && manage_files {
            db.memory_journal(bot, 20)?
        } else {
            Vec::new()
        };
        let busy = db.memory_busy(bot)?;
        let notes = match self.selected {
            Some(Thread::Bot(thread)) if self.task_owner(thread) == bot => {
                db.thread_notes(bot, thread).ok().map(|doc| (thread, doc))
            }
            _ => None,
        };
        let bot_name = self.store.bot_profile(bot)?.name;
        Ok(cx.new(|cx| {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .auto_grow(if manage_files { 5 } else { 1 }, 14)
                    .placeholder(if manage_files { EMPTY_NOTES } else { "" })
                    .default_value(if original.len() > EDIT_BYTES {
                        String::new()
                    } else {
                        original.clone()
                    })
            });
            let sub = cx.subscribe_in(
                &input,
                w,
                |page: &mut MemoryPage, _, ev: &InputEvent, w, cx| {
                    if matches!(ev, InputEvent::Change) {
                        page.schedule(w, cx);
                        cx.notify();
                    } else if matches!(ev, InputEvent::Blur) {
                        page.save(w, cx);
                    }
                },
            );
            let notes = notes.map(|(thread, document)| {
                let input = cx.new(|cx| {
                    InputState::new(w, cx)
                        .auto_grow(1, 14)
                        .default_value(document.text.clone())
                });
                let events = cx.subscribe_in(&input, w, |page: &mut MemoryPage, _, ev, w, cx| {
                    if matches!(ev, InputEvent::Change) {
                        page.schedule_notes(w, cx);
                        cx.notify();
                    } else if matches!(ev, InputEvent::Blur) {
                        page.save_notes(w, cx);
                    }
                });
                ConversationNotes {
                    error: String::new(),
                    thread,
                    document,
                    input,
                    saved_at: None,
                    pending: None,
                    _events: events,
                }
            });
            MemoryPage {
                manage_files,
                bot_name,
                notes,
                bot,
                enabled,
                busy,
                db,
                overview,
                path: INDEX.into(),
                hash,
                original,
                preview_page: 0,
                input,
                changes,
                selected_change: None,
                error: String::new(),
                saved_at: None,
                pending: None,
                _input_events: sub,
            }
        }))
    }
    pub(super) fn open_memory(&mut self, bot: i64, w: &mut Window, cx: &mut Context<Self>) {
        match self.memory_page(bot, false, w, cx) {
            Ok(page) => {
                self.panel = Some(panel::Detail::Memory(page));
                self.panel_focus.focus(w);
                cx.notify();
            }
            Err(_) => {
                self.panel = Some(panel::Detail::MemoryUnavailable);
                self.panel_focus.focus(w);
                cx.notify();
            }
        }
    }
}
impl MemoryPage {
    pub(super) fn sync_status(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> rusqlite::Result<()> {
        let enabled = match self.db.memory_enabled(self.bot) {
            Ok(value) => value,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(()),
            Err(e) => return Err(e),
        };
        let busy = self.db.memory_busy(self.bot)?;
        if (enabled, busy) != (self.enabled, self.busy) {
            self.enabled = enabled;
            self.busy = busy;
            if enabled {
                if self.original.len() > EDIT_BYTES
                    || self.input.read(cx).value().as_ref() == self.original
                {
                    match self.db.memory_file(self.bot, &self.path) {
                        Ok(doc) if doc["hash"].as_str() != Some(&self.hash) => {
                            self.show(&self.path.clone(), true, w, cx);
                        }
                        Err(e) => self.error = e.to_string(),
                        _ => {}
                    }
                }
                if let Some(notes) = &mut self.notes
                    && notes.input.read(cx).value().as_ref() == notes.document.text
                {
                    let doc = self.db.thread_notes(self.bot, notes.thread)?;
                    if doc.hash != notes.document.hash {
                        notes
                            .input
                            .update(cx, |i, cx| i.set_value(doc.text.clone(), w, cx));
                        notes.saved_at = None;
                    }
                    notes.document = doc;
                }
            }
            cx.notify();
        }
        Ok(())
    }
    fn schedule_notes(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(notes) = self.notes.as_mut() else {
            return;
        };
        notes.pending.take();
        if notes.document.text == notes.input.read(cx).value().as_ref() {
            notes.error.clear();
            cx.notify();
            return;
        }
        notes.saved_at = None;
        let page = cx.entity();
        notes.pending = Some(cx.spawn_in(w, async move |_, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(700))
                .await;
            let _ = page.update_in(cx, |page, w, cx| page.save_notes(w, cx));
        }));
    }
    pub(super) fn finish_editing(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let notes_saved = self.save_notes(w, cx);
        let file_saved = self.save(w, cx);
        notes_saved && file_saved
    }
    fn save_notes(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(notes) = &mut self.notes else {
            return true;
        };
        let text = notes.input.read(cx).value().to_string();
        if text == notes.document.text {
            return true;
        }
        let saved = self.db.write_thread_notes(
            self.bot,
            notes.thread,
            (!text.is_empty()).then_some(&text),
            Some(&notes.document.hash),
        );
        use nexmind::thread_notes::Saved;
        notes.saved_at = matches!(&saved, Ok(Saved::Document(_))).then(std::time::Instant::now);
        match saved {
            Ok(Saved::Document(doc) | Saved::Conflict(doc)) => {
                if doc.text != text {
                    notes
                        .input
                        .update(cx, |i, cx| i.set_value(doc.text.clone(), w, cx));
                }
                notes.document = doc;
                notes.error.clear();
            }
            Ok(Saved::TooLarge) => notes.error = "每份笔记最多 256 KiB。".into(),
            Err(e) => notes.error = e.to_string(),
        }
        let success = notes.error.is_empty();
        Self::refresh_saved_hint(cx);
        cx.notify();
        success
    }
    fn refresh_saved_hint(cx: &mut Context<Self>) {
        cx.spawn(async move |page, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1200))
                .await;
            let _ = page.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
    fn schedule(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.pending.take();
        if self.original.len() > EDIT_BYTES || self.original == self.input.read(cx).value().as_ref()
        {
            return;
        }
        self.saved_at = None;
        let page = cx.entity();
        self.pending = Some(cx.spawn_in(w, async move |_, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(700))
                .await;
            let _ = page.update_in(cx, |p, w, cx| {
                p.save(w, cx);
            });
        }));
    }
    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.original.len() > EDIT_BYTES {
            return true;
        }
        let text = self.input.read(cx).value().to_string();
        if text == self.original {
            return true;
        }
        match self
            .db
            .write_memory(self.bot, &self.path, Some(&text), Some(&self.hash), "ui")
        {
            Ok(data) => {
                self.hash = data["hash"].as_str().unwrap_or("").to_owned();
                self.original = data["text"].as_str().unwrap_or_default().to_owned();
                if self.original != text {
                    self.input.update(cx, |input, cx| {
                        input.set_value(self.original.clone(), w, cx)
                    });
                }
                self.saved_at = Some(std::time::Instant::now());
                Self::refresh_saved_hint(cx);
                self.overview = data["overview"].clone();
                self.refresh_changes();
                self.error.clear();
                cx.notify();
                true
            }
            Err(nexmind::memory_files::Error::Conflict(_)) if self.path == INDEX => {
                self.show(INDEX, true, w, cx);
                false
            }
            Err(e) => {
                self.error = e.to_string();
                cx.notify();
                false
            }
        }
    }
    fn open_folder(
        &mut self,
        target: nexmind::memory_open::Target,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.save(w, cx) {
            return;
        }
        let path = match self.db.memory_folder(self.bot) {
            Ok(path) => path,
            Err(e) => {
                self.error = e.to_string();
                cx.notify();
                return;
            }
        };
        let task = cx.background_executor().spawn(async move {
            target
                .open(&path)
                .map_err(|e| format!("无法打开 {}。{e}", path.display()))
        });
        cx.spawn_in(w, async move |page, cx| {
            if let Err(message) = task.await {
                let _ = page.update(cx, |p, cx| {
                    p.error = message;
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn refresh_changes(&mut self) {
        if !self.manage_files {
            return;
        }
        match self.db.memory_journal(self.bot, 20) {
            Ok(rows) => self.changes = rows,
            Err(e) => self.error = e.to_string(),
        }
    }
    fn show(&mut self, path: &str, discard: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !discard && !self.save(w, cx) {
            return;
        }
        match self.db.memory_file(self.bot, path) {
            Ok(doc) => {
                self.pending.take();
                self.saved_at = None;
                self.path = path.into();
                self.hash = doc["hash"].as_str().unwrap_or("").into();
                self.original = doc["text"].as_str().unwrap_or("").into();
                self.preview_page = 0;
                let editable = if self.original.len() > EDIT_BYTES {
                    String::new()
                } else {
                    self.original.clone()
                };
                self.input.update(cx, |i, cx| i.set_value(editable, w, cx));
                match self.db.memory_overview(self.bot) {
                    Ok(mut value) => {
                        value["text"].take();
                        self.overview = value;
                        self.error.clear();
                    }
                    Err(e) => self.error = e.to_string(),
                }
                self.refresh_changes();
            }
            Err(e) => self.error = e.to_string(),
        }
        cx.notify();
    }
    fn new_file(&self, prefix: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("文件名"));
        let focus = input.focus_handle(cx);
        let view = cx.weak_entity();
        w.open_dialog(cx, move |d, _, _| {
            let input = input.clone();
            let view = view.clone();
            d.title(if prefix == "memory" {
                "新建主题"
            } else {
                "新建日志"
            })
            .child(Input::new(&input))
            .confirm()
            .button_props(
                DialogButtonProps::default()
                    .ok_text("打开")
                    .cancel_text("取消"),
            )
            .on_ok(move |_, w, cx| {
                let name = input.read(cx).value().trim().to_owned();
                if name.is_empty() {
                    return false;
                }
                let path = format!("{prefix}/{}.md", name.strip_suffix(".md").unwrap_or(&name));
                view.update(cx, |p, cx| {
                    p.show(&path, false, w, cx);
                    p.path == path
                })
                .unwrap_or(false)
            })
        });
        focus.focus(w);
    }
    fn remove(&self, w: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let path = self.path.clone();
        w.open_dialog(cx, move |d, _, _| {
            let view = view.clone();
            let path = path.clone();
            d.title("删除记忆文件")
                .child(path.clone())
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("删除")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    view.update(cx, |p, cx| {
                        match p.db.write_memory(p.bot, &path, None, Some(&p.hash), "ui") {
                            Ok(_) => {
                                p.show(INDEX, true, w, cx);
                                true
                            }
                            Err(e) => {
                                p.error = e.to_string();
                                cx.notify();
                                false
                            }
                        }
                    })
                    .unwrap_or(false)
                })
        });
    }
}

impl Render for MemoryPage {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = v_flex()
            .id("memory-page")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3()
            .p_3();
        if !self.enabled {
            return page.child(format!("{} 的记忆已关闭。", self.bot_name));
        }
        let page = page.child("机器人记忆");
        let label = |name: String, saved: Option<std::time::Instant>| {
            h_flex()
                .gap_2()
                .px(px(14.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(cx.theme().muted_foreground)
                .child(div().font_weight(FontWeight::MEDIUM).child(name))
                .when(
                    saved.is_some_and(|at| at.elapsed().as_millis() < 1200),
                    |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("已保存"),
                        )
                    },
                )
        };
        let page = page
            .when_some(
                self.notes.as_ref().filter(|notes| {
                    self.path == INDEX
                        && (notes.document.scoped || !notes.document.text.trim().is_empty())
                }),
                |page, notes| {
                    page.child(label("此对话".into(), notes.saved_at))
                        .child(Self::notes_field(&notes.input, cx))
                        .when(!notes.error.is_empty(), |page| {
                            page.child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().danger)
                                    .child(notes.error.clone()),
                            )
                        })
                },
            )
            .child(label(
                if self.path == INDEX {
                    "所有对话".to_owned()
                } else {
                    self.path.clone()
                },
                self.saved_at,
            ))
            .child(self.editor(cx))
            .when(!self.error.is_empty(), |v| {
                v.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(self.error.clone()),
                )
            });
        if !self.manage_files {
            return page;
        }
        let mut files = v_flex().gap_1().child(
            Button::new("memory-index")
                .ghost()
                .compact()
                .justify_start()
                .selected(self.path == INDEX)
                .label("通用记忆 · MEMORY.md")
                .on_click(cx.listener(|p, _, w, cx| p.show(INDEX, false, w, cx))),
        );
        for (field, title, prefix) in [
            ("topics", "主题文件", "memory"),
            ("logs", "日志", "memory/log"),
        ] {
            files =
                files.child(
                    h_flex()
                        .justify_between()
                        .child(div().text_sm().child(title))
                        .child(
                            Button::new(field).ghost().compact().label("新建").on_click(
                                cx.listener(move |p, _, w, cx| p.new_file(prefix, w, cx)),
                            ),
                        ),
                );
            for f in self.overview[field].as_array().into_iter().flatten() {
                let path = f["path"].as_str().unwrap_or("").to_owned();
                let name = f["name"].as_str().unwrap_or("").to_owned();
                files = files.child(
                    Button::new(SharedString::from(path.clone()))
                        .compact()
                        .ghost()
                        .justify_start()
                        .selected(path == self.path)
                        .label(name)
                        .on_click(cx.listener(move |p, _, w, cx| p.show(&path, false, w, cx))),
                );
            }
        }
        let mut controls = h_flex()
            .gap_1()
            .child(
                Button::new("save-memory")
                    .compact()
                    .label(if self.original.len() > EDIT_BYTES {
                        "替换全文…"
                    } else {
                        "保存"
                    })
                    .on_click(cx.listener(|p, _, w, cx| {
                        if p.original.len() > EDIT_BYTES {
                            p.replace_large(w, cx);
                        } else {
                            p.save(w, cx);
                        }
                    })),
            )
            .child(
                Button::new("reload-memory")
                    .compact()
                    .ghost()
                    .label("重新载入")
                    .on_click(cx.listener(|p, _, w, cx| {
                        let path = p.path.clone();
                        p.show(&path, true, w, cx);
                    })),
            );
        if self.path != INDEX {
            controls = controls.child(
                Button::new("delete-memory")
                    .compact()
                    .ghost()
                    .label("删除")
                    .on_click(cx.listener(|p, _, w, cx| p.remove(w, cx))),
            );
        }
        let mut history = v_flex().gap_1();
        if !self.changes.is_empty() {
            history = history.child("最近修改");
        }
        for entry in &self.changes {
            let id = entry["id"].as_str().unwrap_or("").to_owned();
            let selected = self.selected_change.as_deref() == Some(&id);
            let name = entry["path"].as_str().unwrap_or("");
            let title = format!("{}  +{} / −{}", name, entry["added"], entry["removed"]);
            history = history.child(
                Button::new(SharedString::from(format!("journal-{id}")))
                    .ghost()
                    .compact()
                    .justify_start()
                    .selected(selected)
                    .label(title)
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |p, _, _, cx| {
                            p.selected_change = (!selected).then(|| id.clone());
                            cx.notify();
                        }
                    })),
            );
            if selected {
                let path = name.to_owned();
                let who = match entry["via"].as_str() {
                    Some("disk") => "本地文件",
                    Some("turn") => "机器人回合",
                    Some("revert") => "用户撤回",
                    Some("api") => "本机服务",
                    _ => "用户编辑",
                };
                let at = entry["at"]
                    .as_i64()
                    .and_then(chrono::DateTime::from_timestamp_millis)
                    .map(|dt| {
                        dt.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default();
                let origin = entry["threadTitle"]
                    .as_str()
                    .or_else(|| entry["threadId"].as_str());
                let by = origin.map_or_else(|| who.to_owned(), |title| format!("{who} · {title}"));
                history = history
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{by} · {at}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .child(entry["diff"].as_str().unwrap_or("").to_owned()),
                    )
                    .child(
                        Button::new("revert-memory")
                            .compact()
                            .ghost()
                            .disabled(entry["canRevert"] != true)
                            .label("撤回这次修改")
                            .on_click(cx.listener(move |p, _, w, cx| {
                                if !p.save(w, cx) {
                                    return;
                                }
                                match id.parse::<i64>().ok().map(|n| p.db.revert_memory(p.bot, n)) {
                                    Some(Ok(_)) => {
                                        p.selected_change = None;
                                        p.show(&path, true, w, cx);
                                    }
                                    Some(Err(e)) => {
                                        p.error = e.to_string();
                                        cx.notify();
                                    }
                                    None => (),
                                }
                            })),
                    );
            }
        }
        let capacity = &self.overview["index"];
        let usage = if capacity["truncated"] == true {
            format!(
                "已保存 {} 行 / {} 字节 · 会加载 {} 行 / {} 字节",
                capacity["lines"],
                capacity["bytes"],
                capacity["loadedLines"],
                capacity["loadedBytes"]
            )
        } else {
            format!(
                "已用 {} / {} 行 · {} / {} 字节",
                capacity["lines"], capacity["maxLines"], capacity["bytes"], capacity["maxBytes"]
            )
        };
        let locations = h_flex()
            .gap_1()
            .flex_wrap()
            .child(
                Button::new("memory-folder")
                    .compact()
                    .ghost()
                    .label("打开文件夹")
                    .on_click(cx.listener(|p, _, w, cx| {
                        p.open_folder(nexmind::memory_open::Target::Folder, w, cx)
                    })),
            )
            .child(
                Button::new("memory-obsidian")
                    .compact()
                    .ghost()
                    .label("在 Obsidian 打开")
                    .on_click(cx.listener(|p, _, w, cx| {
                        p.open_folder(nexmind::memory_open::Target::Obsidian, w, cx)
                    })),
            );
        page.child(controls)
            .when(self.path == INDEX, |v| {
                v.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(usage),
                )
            })
            .child(files)
            .child(locations)
            .child(history)
    }
}

impl MemoryPage {
    fn notes_field(state: &Entity<InputState>, cx: &App) -> AnyElement {
        let input = Input::new(state).appearance(false).text_size(px(15.));
        if !state.read(cx).value().is_empty() {
            return input.into_any_element();
        }
        div()
            .relative()
            .w_full()
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_size(px(15.))
                    .text_color(cx.theme().muted_foreground)
                    .child(EMPTY_NOTES),
            )
            .child(div().absolute().inset_0().child(input.h_full()))
            .into_any_element()
    }

    fn editor(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.original.len() <= EDIT_BYTES {
            return if self.manage_files {
                Input::new(&self.input).into_any_element()
            } else {
                Self::notes_field(&self.input, cx)
            };
        }
        const PAGE_BYTES: usize = 4096;
        let count = self.original.len().div_ceil(PAGE_BYTES);
        let offset = self.preview_page * PAGE_BYTES;
        let start = self.original.floor_char_boundary(offset);
        let end = self
            .original
            .floor_char_boundary((offset + PAGE_BYTES).min(self.original.len()));
        v_flex()
            .gap_1()
            .child(
                div()
                    .id(("memory-preview", self.preview_page))
                    .max_h(px(220.))
                    .overflow_y_scroll()
                    .w_full()
                    .p_2()
                    .child(self.original[start..end].to_owned()),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("previous-memory-page")
                            .compact()
                            .ghost()
                            .label("上一页")
                            .disabled(self.preview_page == 0)
                            .on_click(cx.listener(|p, _, _, cx| {
                                p.preview_page = p.preview_page.saturating_sub(1);
                                cx.notify();
                            })),
                    )
                    .child(format!("{} / {count}", self.preview_page + 1))
                    .child(
                        Button::new("next-memory-page")
                            .compact()
                            .ghost()
                            .label("下一页")
                            .disabled(self.preview_page + 1 >= count)
                            .on_click(cx.listener(move |p, _, _, cx| {
                                p.preview_page = (p.preview_page + 1).min(count - 1);
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn replace_large(&self, w: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(w, cx).auto_grow(4, 12));
        let focus = input.focus_handle(cx);
        let page = cx.weak_entity();
        let key = self.path.clone();
        let expected = self.hash.clone();
        w.open_dialog(cx, move |d, _, _| {
            let input = input.clone();
            let page = page.clone();
            let path = key.clone();
            let hash = expected.clone();
            d.title(format!("替换 {path}"))
                .child("保存后将用下方内容替换整个文件，最多 256 KiB。")
                .child(Input::new(&input))
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("替换全文")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    let text = input.read(cx).value();
                    page.update(cx, |p, cx| {
                        match p.db.write_memory(
                            p.bot,
                            &path,
                            Some(text.as_ref()),
                            Some(&hash),
                            "ui",
                        ) {
                            Ok(_) => {
                                p.show(&path, true, w, cx);
                                true
                            }
                            Err(e) => {
                                w.push_notification(e.to_string(), cx);
                                false
                            }
                        }
                    })
                    .unwrap_or(false)
                })
        });
        focus.focus(w);
    }
}
