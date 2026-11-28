use super::*;
use gpui_component::{IconName, Sizable, button::ButtonCustomVariant};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum FollowUp {
    Queue,
    Restart,
}

enum PreviewSource {
    Bytes(std::sync::Arc<gpui::Image>),
    File(tempfile::TempPath),
}

fn context_percent(tokens: i64, window: Option<i64>) -> Option<u32> {
    window
        .filter(|w| *w > 0)
        .map(|w| (100.0 * tokens as f64 / w as f64).round().clamp(0., 999.) as u32)
}

fn context_tone(percent: u32, cx: &App) -> Hsla {
    match percent {
        0..50 => cx.theme().muted_foreground,
        50..80 => cx.theme().warning,
        _ => cx.theme().danger,
    }
}

fn short_tokens(tokens: i64) -> String {
    let (scale, suffix) = match tokens {
        ..1000 => return tokens.to_string(),
        1000..1_000_000 => (1000., "k"),
        _ => (1_000_000., "M"),
    };
    let value = tokens as f64 / scale;
    if value >= 100. {
        return format!("{}{suffix}", value.round());
    }
    // JavaScript toFixed rounds exact halfway values away from zero.
    // At one decimal place the binary-exact ties end in .25 or .75.
    if matches!(value.fract(), 0.25 | 0.75) {
        return format!("{:.1}{suffix}", (value * 10.).round() / 10.);
    }
    format!("{}{suffix}", format!("{value:.1}").trim_end_matches(".0"))
}

#[cfg(test)]
mod context_tests {
    use super::short_tokens;
    #[test]
    fn token_labels_match_reference_rounding() {
        for (tokens, label) in [
            (999, "999"),
            (1000, "1k"),
            (1250, "1.3k"),
            (2250, "2.3k"),
            (125_500, "126k"),
            (999_999, "1000k"),
            (1_250_000, "1.3M"),
        ] {
            assert_eq!(short_tokens(tokens), label);
        }
    }
}

fn context_meter(
    name: Option<String>,
    tokens: i64,
    window: Option<i64>,
    detailed: bool,
) -> PopupMenuItem {
    PopupMenuItem::element(move |_, cx| {
        let mut meter = v_flex().w_full().gap_1().px_2().py_1().text_sm();
        if let Some(window) = window.filter(|w| *w > 0) {
            let percent = context_percent(tokens, Some(window)).unwrap();
            let tone = context_tone(percent, cx);
            let used = format!("已使用 {percent}%");
            let numbers = format!("{} / {} tokens", short_tokens(tokens), short_tokens(window));
            let detail = if name.is_some() {
                used.clone()
            } else {
                numbers.clone()
            };
            meter = meter
                .child(
                    h_flex()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(tone)
                                .child(name.clone().unwrap_or(used)),
                        )
                        .when(name.is_some() || detailed, |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(detail),
                            )
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(4.))
                        .rounded_full()
                        .bg(cx.theme().muted)
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(tone)
                                .w(relative(percent.min(100) as f32 / 100.)),
                        ),
                );
            if name.is_some() && detailed {
                meter = meter.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(numbers),
                );
            }
        } else if let Some(name) = &name {
            meter = meter.child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(div().min_w_0().truncate().child(name.clone()))
                    .when(detailed, |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{} tokens", short_tokens(tokens))),
                        )
                    }),
            );
        } else if detailed {
            meter = meter.child(format!("{} tokens", short_tokens(tokens)));
        }
        meter
    })
}

#[derive(Default)]
enum FileSaveState {
    #[default]
    Idle,
    Saving,
    Saved(String),
    Failed(String),
}

#[derive(IntoElement)]
pub(super) struct FileSaveButton {
    pub key: SharedString,
    pub thread: Thread,
    pub path: String,
    pub name: String,
    pub chat: WeakEntity<Chat>,
}

impl RenderOnce for FileSaveButton {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_component::Disableable;
        let state = w.use_keyed_state(self.key.clone(), cx, |_, _| FileSaveState::Idle);
        let (icon, tip, busy) = match state.read(cx) {
            FileSaveState::Idle => (IconName::ArrowDown, format!("另存 {}", self.name), false),
            FileSaveState::Saving => (IconName::Loader, "正在保存".into(), true),
            FileSaveState::Saved(dest) => (IconName::Check, format!("已保存到 {dest}"), false),
            FileSaveState::Failed(reason) => (IconName::Redo, format!("重试：{reason}"), false),
        };
        Button::new(self.key)
            .ghost()
            .compact()
            .icon(icon)
            .disabled(busy)
            .tooltip(tip)
            .on_click(move |_, w, cx| {
                if matches!(state.read(cx), FileSaveState::Saving) {
                    return;
                }
                let _ = self.chat.update(cx, |chat, cx| {
                    chat.save_with_status(
                        self.thread,
                        self.path.clone(),
                        &self.name,
                        Some(state.clone()),
                        w,
                        cx,
                    )
                });
            })
    }
}

pub(super) struct MarkdownPreview {
    thread: Thread,
    reference: String,
    pub(super) name: String,
    owner: WeakEntity<Chat>,
    beside: bool,
    can_render: bool,
    source_mode: bool,
    content: Result<SharedString, String>,
}
impl Render for MarkdownPreview {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut actions = h_flex().justify_end().gap_1();
        if self.can_render {
            actions = actions.child(
                Button::new("toggle-markdown-source")
                    .compact()
                    .ghost()
                    .label(if self.source_mode {
                        "查看渲染"
                    } else {
                        "查看源码"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.source_mode = !this.source_mode;
                        cx.notify();
                    })),
            );
        }
        actions = actions.child(
            Button::new("save-markdown-file")
                .compact()
                .label("另存文件")
                .on_click(cx.listener(|this, _, w, cx| {
                    let _ = this.owner.update(cx, |chat, cx| {
                        chat.save_sent_file(this.thread, this.reference.clone(), &this.name, w, cx)
                    });
                })),
        );
        let mut body = div()
            .id("markdown-file-content")
            .min_h_0()
            .overflow_y_scroll()
            .when(self.beside, |v| v.flex_1())
            .when(!self.beside, |v| v.h(w.viewport_size().height * 0.6));
        body = match &self.content {
            Ok(text) if !self.source_mode => body.child(markdown_body::Body {
                key: self.reference.clone().into(),
                source: text.clone(),
            }),
            Ok(text) => body
                .font_family(cx.theme().mono_font_family.clone())
                .child(text.clone()),
            Err(error) => body.child(error.clone()),
        };
        v_flex()
            .min_h_0()
            .when(self.beside, |v| v.flex_1())
            .child(actions)
            .child(body)
    }
}

impl Chat {
    pub(super) fn preview_markdown(
        &self,
        thread: Thread,
        reference: String,
        name: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(database) = self.store.search_path() else {
            return;
        };
        let runtime = self.runtime.clone();
        let path = reference.clone();
        cx.spawn_in(w, async move |view, cx| {
            let result = runtime
                .spawn_blocking(move || Workspace::preview_sent_text(&database, thread, &path))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
            let _ = view.update_in(cx, |chat, w, cx| {
                if chat.selected != Some(thread) {
                    return;
                }
                let can_render = result
                    .as_ref()
                    .is_ok_and(|text| text.encode_utf16().count() <= 2 * 1024 * 1024);
                let owner = cx.weak_entity();
                let beside = w.viewport_size().width >= px(1280.);
                let title = name.clone();
                let preview = cx.new(|_| MarkdownPreview {
                    thread,
                    reference,
                    name,
                    owner,
                    beside,
                    can_render,
                    source_mode: !can_render,
                    content: result.map(Into::into),
                });
                if beside {
                    chat.profile = None;
                    chat.inbox.open = false;
                    chat.panel = Some(panel::Detail::Markdown(preview));
                    chat.panel_focus.focus(w);
                    cx.notify();
                } else {
                    w.open_dialog(cx, move |dialog, w, _| {
                        dialog
                            .title(title.clone())
                            .w(w.viewport_size().width * 0.8)
                            .child(preview.clone())
                    });
                }
            });
        })
        .detach();
    }
    pub(super) fn preview_image(
        &self,
        thread: Thread,
        reference: String,
        name: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(database) = self.store.search_path() else {
            return;
        };
        let runtime = self.runtime.clone();
        let path = reference.clone();
        cx.spawn_in(w, async move |view, cx| {
            let result = runtime
                .spawn_blocking(move || -> Result<_, String> {
                    let format = match path.rsplit('.').next() {
                        Some("png") => gpui::ImageFormat::Png,
                        Some("jpg") => gpui::ImageFormat::Jpeg,
                        Some("gif") => gpui::ImageFormat::Gif,
                        Some("webp") => gpui::ImageFormat::Webp,
                        _ => return Err("无法识别图片格式".into()),
                    };
                    let bytes = Workspace::read_sent_image(&database, thread, &path)
                        .map_err(|e| e.to_string())?;
                    if matches!(format, gpui::ImageFormat::Webp) {
                        // GPUI's resource loader preserves WebP frame delays. Keep the file alive with the dialog.
                        if !bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"WEBP") {
                            return Err("无法解码 WebP 图片".into());
                        }
                        let mut file = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
                        std::io::Write::write_all(&mut file, &bytes).map_err(|e| e.to_string())?;
                        let path = file.into_temp_path();
                        return Ok(PreviewSource::File(path));
                    }
                    Ok(PreviewSource::Bytes(std::sync::Arc::new(
                        gpui::Image::from_bytes(format, bytes),
                    )))
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|result| result);
            let _ = view.update_in(cx, |chat, w, cx| {
                if chat.selected != Some(thread) {
                    return;
                }
                let (image, resource) = match result {
                    Ok(PreviewSource::Bytes(image)) => (gpui::ImageSource::from(image), None),
                    Ok(PreviewSource::File(path)) => {
                        (gpui::ImageSource::from(path.to_path_buf()), Some(path))
                    }
                    Err(e) => {
                        w.push_notification(e, cx);
                        return;
                    }
                };
                let chat = cx.weak_entity();
                w.open_dialog(cx, move |dialog, w, _| {
                    let _keep_resource = &resource;
                    let (chat, path, title) = (chat.clone(), reference.clone(), name.clone());
                    dialog
                        .title(name.clone())
                        .w(w.viewport_size().width * 0.8)
                        .child(
                            gpui::img(image.clone())
                                .id(SharedString::from(reference.clone()))
                                .w_full()
                                .h(w.viewport_size().height * 0.6)
                                .object_fit(gpui::ObjectFit::Contain),
                        )
                        .child(
                            Button::new("save-preview-image")
                                .label("另存图片")
                                .on_click(move |_, w, cx| {
                                    let _ = chat.update(cx, |chat, cx| {
                                        chat.save_sent_file(thread, path.clone(), &title, w, cx)
                                    });
                                }),
                        )
                });
            });
        })
        .detach();
    }
    pub(super) fn save_sent_file(
        &self,
        thread: Thread,
        reference: String,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_with_status(thread, reference, name, None, w, cx);
    }
    fn save_with_status(
        &self,
        thread: Thread,
        reference: String,
        name: &str,
        state: Option<Entity<FileSaveState>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(database) = self.store.search_path() else {
            return;
        };
        let dir = directories::UserDirs::new()
            .map(|u| u.download_dir().unwrap_or(u.home_dir()).to_owned())
            .unwrap_or_else(std::env::temp_dir);
        if let Some(state) = &state {
            state.update(cx, |value, _| *value = FileSaveState::Saving);
            w.refresh();
        }
        let choose = cx.prompt_for_new_path(&dir, Some(name));
        let runtime = self.runtime.clone();
        cx.spawn_in(w, async move |_, cx| {
            let result: Result<Option<std::path::PathBuf>, String> = async {
                let Some(dest) = choose
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?
                else {
                    return Ok(None);
                };
                runtime
                    .spawn_blocking(
                        move || -> Result<_, Box<dyn std::error::Error + Send + Sync>> {
                            let db = Workspace::open_read_only(&database)?;
                            let mut tmp = tempfile::NamedTempFile::new_in(
                                dest.parent().ok_or("找不到保存目录")?,
                            )?;
                            db.copy_sent_file(thread, &reference, tmp.as_file_mut())?;
                            tmp.as_file().sync_all()?;
                            tmp.persist(&dest)?;
                            Ok(Some(dest))
                        },
                    )
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())
            }
            .await;
            let _ = cx.update(|w, cx| {
                let (next, notice) = match result {
                    Ok(Some(path)) => (
                        FileSaveState::Saved(path.display().to_string()),
                        Some(format!("已保存到 {}", path.display())),
                    ),
                    Ok(None) => (FileSaveState::Idle, None),
                    Err(error) => (
                        FileSaveState::Failed(error.clone()),
                        Some(format!("保存失败：{error}")),
                    ),
                };
                if let Some(state) = state {
                    state.update(cx, |value, _| *value = next);
                    w.refresh();
                }
                if let Some(message) = notice {
                    w.push_notification(message, cx);
                }
            });
        })
        .detach();
    }
    fn choose_draft_files(&mut self, thread: Thread, w: &mut Window, cx: &mut Context<Self>) {
        let Some(database) = self.store.search_path() else {
            w.push_notification("找不到工作区数据库", cx);
            return;
        };
        let selection = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("选择附件".into()),
        });
        let runtime = self.runtime.clone();
        cx.spawn_in(w, async move |view, cx| {
            let result = async {
                let Some(paths) = selection
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?
                else {
                    return Ok(());
                };
                runtime
                    .spawn_blocking(move || {
                        let mut db = Workspace::open(&database).map_err(|e| e.to_string())?;
                        let mut errors = Vec::new();
                        for path in paths {
                            if let Err(e) = db.stage_draft_file(thread, &path) {
                                errors.push(format!("{}：{e}", path.display()));
                            }
                        }
                        if errors.is_empty() {
                            Ok(())
                        } else {
                            Err(errors.join("\n"))
                        }
                    })
                    .await
                    .map_err(|e| e.to_string())?
            }
            .await;
            let _ = view.update_in(cx, |_, w, cx| {
                if let Err(message) = result {
                    w.push_notification(message, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn update_composer_recipient(
        &mut self,
        thread: Thread,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match thread {
            Thread::Bot(id) => {
                let owner = self.task_owner(id);
                self.bots.iter().find(|b| b.0 == owner)
            }
            Thread::Channel(id) => {
                let owner = self.store.room_owner(id).unwrap_or(id);
                self.channels.iter().find(|c| c.0 == owner)
            }
        };
        self.recipient_hint = name
            .map(|(_, name)| format!("给 {name} 发消息"))
            .unwrap_or_else(|| "输入消息".into());
        self.reply_hint = self.show_reply_hint(thread);
        self.apply_composer_hint(w, cx);
    }

    pub(super) fn show_reply_hint(&self, thread: Thread) -> bool {
        self.quotes.contains_key(&thread)
            && !self.is_busy(thread)
            && !self.external_runs.contains_key(&thread)
    }

    pub(super) fn apply_composer_hint(&self, w: &mut Window, cx: &mut Context<Self>) {
        let hint = if self.reply_hint {
            "回复…"
        } else {
            &self.recipient_hint
        };
        self.draft
            .update(cx, |s, cx| s.set_placeholder(hint.to_owned(), w, cx));
    }

    pub(super) fn context_menu(
        &self,
        thread: Option<Thread>,
        button_id: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let view = cx.weak_entity();
        let disabled = thread.is_none_or(|t| self.fresh_disabled(t));
        let percent = match thread {
            None => None,
            Some(Thread::Bot(id)) => self
                .store
                .context_reading(id)
                .ok()
                .flatten()
                .and_then(|(tokens, window)| context_percent(tokens, window)),
            Some(Thread::Channel(id)) => {
                self.store.room_context_readings(id).ok().and_then(|rows| {
                    rows.into_iter()
                        .filter_map(|(_, t, w)| context_percent(t, w))
                        .max()
                })
            }
        };
        let button = Button::new(button_id)
            .ghost()
            .with_size(px(28.))
            .rounded(px(14.));
        let button = if let Some(percent) = percent {
            let used = percent.clamp(4, 100) as f32;
            let color = context_tone(percent, cx);
            let ring = gpui_component::chart::PieChart::new([
                (used, color),
                (100. - used, color.opacity(0.3)),
            ])
            .value(|segment| segment.0)
            .color(|segment| segment.1)
            .inner_radius(5.125)
            .outer_radius(6.875);
            button
                .child(div().size(px(16.)).child(ring))
                .tooltip(format!("上下文用量：{percent}%"))
        } else {
            button.icon(IconName::ChartPie).tooltip("上下文用量")
        };
        button.dropdown_menu_with_anchor(Corner::BottomRight, move |menu, _, cx| {
            let view = view.clone();
            let Some(chat) = view.upgrade() else {
                return menu;
            };
            let menu = menu.min_w(px(288.));
            let store = &chat.read(cx).store;
            let detailed = store.advanced_mode().unwrap_or(false);
            let id = match thread {
                None => {
                    return menu
                        .label("上下文用量")
                        .label("暂无读数，将在机器人下次回复后显示。")
                        .separator()
                        .item(PopupMenuItem::new("压缩上下文").disabled(true))
                        .item(PopupMenuItem::new("开始新的上下文").disabled(true));
                }
                Some(Thread::Channel(id)) => {
                    let mut menu = menu.label("成员上下文用量");
                    match store.room_context_readings(id) {
                        Ok(rows) if rows.is_empty() => return menu.label("暂无成员用量读数"),
                        Err(e) => return menu.label(e.to_string()),
                        Ok(rows) => {
                            for (name, tokens, window) in rows {
                                menu =
                                    menu.item(context_meter(Some(name), tokens, window, detailed));
                            }
                        }
                    }
                    return menu;
                }
                Some(Thread::Bot(id)) => id,
            };
            let menu = menu.label("上下文用量");
            let menu = match store.context_reading(id) {
                Ok(Some((tokens, window))) if window.is_some() || detailed => {
                    menu.item(context_meter(None, tokens, window, detailed))
                }
                Ok(_) => menu.label("暂无上下文用量读数"),
                Err(e) => menu.label(e.to_string()),
            };
            menu.separator().item(
                PopupMenuItem::new("开始新的上下文")
                    .disabled(disabled)
                    .on_click(move |_, w, cx| {
                        let _ = view.update(cx, |chat, cx| chat.start_fresh(id, w, cx));
                    }),
            )
        })
    }

    pub(super) fn composer(&self, thread: Thread, cx: &Context<Self>) -> Div {
        let busy = self.is_busy(thread) || self.external_runs.contains_key(&thread);
        let files = self.store.draft_files(thread).unwrap_or_default();
        let has_text = !self.draft.read(cx).value().trim().is_empty() || !files.is_empty();
        let (fill, ink, hover, pressed) = match thread {
            Thread::Bot(_) => {
                let color = self.bubble_color.as_deref().unwrap_or("green");
                let (fill, ink) = appearance::user_bubble(Some(color), cx);
                let away = if color == "yellow" { 0xffffff00 } else { 0 };
                let base = Rgba::from(fill);
                (
                    fill,
                    ink,
                    base.blend(rgba(away | 31)).into(),
                    base.blend(rgba(away | 56)).into(),
                )
            }
            Thread::Channel(_) => {
                let fill = rgb(0x1084fe);
                (
                    fill.into(),
                    rgb(0xffffff).into(),
                    fill.blend(rgba(0x0000001a)).into(),
                    fill.into(),
                )
            }
        };
        let button_style = ButtonCustomVariant::new(cx)
            .color(fill)
            .hover(hover)
            .active(pressed)
            .foreground(ink);
        let field = Input::new(&self.draft)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false);
        let mut shell = h_flex()
            .w_full()
            .min_h(px(44.))
            .px_2()
            .py_1()
            .gap_1()
            .rounded(px(22.))
            .border_1()
            .bg(cx.theme().popover)
            .border_color(cx.theme().sidebar_border)
            .child(
                Button::new("attach-files")
                    .ghost()
                    .with_size(px(28.))
                    .icon(IconName::Plus)
                    .tooltip("添加文件")
                    .on_click(cx.listener(move |chat, _, w, cx| {
                        chat.choose_draft_files(thread, w, cx);
                    })),
            )
            .child(div().flex_1().min_w_0().child(field));
        if busy {
            let stop = Button::new("stop-reply")
                .with_size(px(32.))
                .rounded(px(16.))
                .tooltip("停止回复")
                .child(div().size(px(10.)).rounded(px(2.)).bg(if has_text {
                    cx.theme().foreground
                } else {
                    ink
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.stop_generation(thread, cx)));
            shell = shell.child(if has_text {
                stop.ghost()
            } else {
                stop.custom(button_style)
            });
        }
        shell = shell.child(self.context_menu(Some(thread), "composer-context", cx));
        if has_text {
            if busy && matches!(thread, Thread::Bot(_)) {
                let view = cx.weak_entity();
                shell = shell.child(
                    Button::new("follow-up-options")
                        .ghost()
                        .compact()
                        .icon(IconName::ChevronUp)
                        .tooltip("后续消息的发送方式")
                        .dropdown_menu_with_anchor(Corner::BottomRight, move |mut menu, _, _| {
                            for (choice, label) in [
                                (FollowUp::Queue, "当前回复完成后发送"),
                                (FollowUp::Restart, "停止当前回复并发送"),
                            ] {
                                let view = view.clone();
                                menu = menu.item(PopupMenuItem::new(label).on_click(
                                    move |_, w, cx| {
                                        let _ = view.update(cx, |chat, cx| {
                                            chat.send_draft(thread, choice, w, cx)
                                        });
                                    },
                                ));
                            }
                            menu
                        }),
                );
            }
            let send =
                Button::new("send-draft")
                    .rounded(px(16.))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.send_draft(thread, FollowUp::Queue, w, cx)
                    }));
            shell = shell.child(if busy {
                send.compact()
                    .label("加入队列")
                    .tooltip("当前回复完成后发送")
            } else {
                send.with_size(px(32.))
                    .icon(IconName::ArrowUp)
                    .custom(button_style)
                    .tooltip("发送消息")
            });
        }
        div()
            .w_full()
            .max_w(px(960.))
            .key_context(if self.picker.open() {
                "ChatMentions"
            } else {
                "ChatComposer"
            })
            .on_action(cx.listener(|this, _: &NextMention, _, cx| this.step_mention(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousMention, _, cx| this.step_mention(-1, cx)))
            .on_action(cx.listener(|this, _: &PickMention, w, cx| {
                this.accept_mention(this.picker.index, w, cx)
            }))
            .on_action(cx.listener(|this, _: &CloseMentions, _, cx| {
                this.picker.close();
                cx.notify();
            }))
            .when(self.picker.open(), |d| d.child(self.mention_menu(cx)))
            .on_action(cx.listener(move |this, _: &SendDraft, w, cx| {
                let composing = this
                    .draft
                    .update(cx, |s, cx| s.marked_text_range(w, cx).is_some());
                if !composing {
                    this.send_draft(thread, FollowUp::Queue, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &InsertBreak, w, cx| {
                this.draft.update(cx, |s, cx| {
                    if s.marked_text_range(w, cx).is_none() {
                        s.replace("\n", w, cx);
                    }
                });
            }))
            .on_action(cx.listener(move |this, _: &CancelQuote, w, cx| {
                if !this.quotes.contains_key(&thread)
                    || this
                        .draft
                        .update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
                {
                    cx.propagate();
                    return;
                }
                this.quotes.remove(&thread);
                cx.notify();
            }))
            .children(files.into_iter().map(|file| {
                let id = file.id;
                h_flex()
                    .gap_1()
                    .child(div().text_sm().child(file.name))
                    .child(
                        Button::new(("remove-draft-file", id as usize))
                            .ghost()
                            .compact()
                            .icon(IconName::Close)
                            .tooltip("移除附件")
                            .on_click(cx.listener(move |chat, _, w, cx| {
                                if let Err(e) = chat.store.remove_draft_file(thread, id) {
                                    w.push_notification(e.to_string(), cx);
                                }
                                cx.notify();
                            })),
                    )
            }))
            .child(shell)
    }
    pub(super) fn stop_generation(&mut self, thread: Thread, cx: &mut Context<Self>) {
        if self.routing.remove(&thread).is_some() {
            self.schedule_waiting(thread, cx);
            cx.notify();
            return;
        }
        if !self.pending.contains_key(&thread)
            && let Some(run) = self.external_runs.remove(&thread)
        {
            if let Err(e) = self.store.stop_run(thread, run) {
                self.error = e.to_string();
            }
            cx.notify();
            return;
        }
        if let Some(reply) = self.pending.get_mut(&thread) {
            reply.stopped = true;
            reply.remaining.clear();
        }
        self.finish_reply(thread, Ok(()), cx);
    }
}
