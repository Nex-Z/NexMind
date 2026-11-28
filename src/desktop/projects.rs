use super::*;
use gpui_component::{IconName, dialog::DialogButtonProps};
use nexmind::{projects::Project, tasks::DirectTask};
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub(super) struct Tree {
    pub folders: Vec<Project>,
    pub expanded: HashSet<i64>,
    pub collapsed: HashSet<i64>,
}

pub(super) struct BlankChat {
    pub(super) bot: i64,
    project: Option<i64>,
    pub(super) input: Entity<InputState>,
    description: String,
    files: Vec<nexmind::attachment_drafts::PendingFile>,
    pub(super) bot_scope: Option<&'static str>,
    pub(super) model: Option<String>,
    pub(super) inherited_model: Option<String>,
    default_approval: String,
    approval: Option<&'static str>,
    file_selections: usize,
    _changes: Subscription,
}

impl Chat {
    pub(super) fn empty_private_chat(
        &self,
        bot: i64,
        name: String,
        description: &str,
        w: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        v_flex()
            .flex_1()
            .items_center()
            .pt(px(96.))
            .gap_3()
            .child(self.thread_identity(Some(Thread::Bot(bot)), &name, 64., w, cx))
            .child(if self.advanced_sidebar {
                self.hero_field(
                    self.task_owner(bot),
                    panel::HeroField::EmptyName,
                    name,
                    w,
                    cx,
                )
            } else {
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name)
                    .into_any_element()
            })
            .child(
                div()
                    .max_w(px(360.))
                    .text_center()
                    .text_size(px(14.))
                    .text_color(cx.theme().muted_foreground)
                    .child(if description.is_empty() {
                        "发送一条消息即可开始对话。".to_owned()
                    } else {
                        description.to_owned()
                    }),
            )
    }

    pub(super) fn reload_tree(&mut self) -> rusqlite::Result<()> {
        self.tree.folders = self.store.projects()?;
        self.refresh_direct_reads()?;
        Ok(())
    }
    pub(super) fn bot_disclosure(&self, bot: i64, cx: &Context<Self>) -> Button {
        let open = self.tree.expanded.contains(&bot);
        Button::new(("bot-disclosure", bot as usize))
            .compact()
            .ghost()
            .icon(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .tooltip(if open { "折叠会话" } else { "展开会话" })
            .on_click(cx.listener(move |chat, _, _, cx| {
                if !chat.tree.expanded.remove(&bot) {
                    chat.tree.expanded.insert(bot);
                }
                cx.notify();
            }))
    }
    pub(super) fn leave_blank_chat(&mut self) {
        if self.blank_chat.take().is_some() {
            self.switch_options.clear();
            self.discovery_epoch = self.discovery_epoch.wrapping_add(1);
            self.discovering = false;
            self.models.clear();
            self.provider_status.clear();
        }
    }

    pub(super) fn quick_task(
        &mut self,
        bot: i64,
        folder: Option<i64>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.switch_options.clear();
        if let Some(blank) = self.blank_chat.as_mut().filter(|b| b.bot == bot) {
            blank.project = folder;
            blank.input.focus_handle(cx).focus(w);
            return;
        }
        if !self.leave_bot_settings(w, cx) || !self.flush_memory(w, cx) {
            return;
        }
        self.panel = None;
        self.inbox.open = false;
        self.routine_page = None;
        self.map_page = None;
        self.narrow_sidebar = false;
        let profile = match self.store.bot_profile(bot) {
            Ok(profile) => profile,
            Err(error) => {
                w.push_notification(error.to_string(), cx);
                return;
            }
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .auto_grow(1, 6)
                .placeholder(format!("给 {} 发消息", profile.name))
        });
        input.focus_handle(cx).focus(w);
        let changes = cx.subscribe(&input, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let bot_scope = match self.store.local_cli_scope(bot) {
            Ok(scope) => scope,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        let inherited_model = match self
            .store
            .scoped_model(bot, bot_scope.unwrap_or(self.provider.scope()))
        {
            Ok(model) => model,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        self.blank_chat = Some(BlankChat {
            bot_scope,
            inherited_model,
            model: None,
            description: profile.description,
            files: Vec::new(),
            default_approval: self.store.bot_approval_preference(bot).unwrap_or_default(),
            approval: None,
            file_selections: 0,
            _changes: changes,
            bot,
            project: folder,
            input,
        });
        self.discovery_epoch = self.discovery_epoch.wrapping_add(1);
        self.models.clear();
        self.provider_status.clear();
        self.discovering = false;
        self.discover(cx);
        cx.notify();
    }

    fn choose_blank_files(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(blank) = self.blank_chat.as_mut() else {
            return;
        };
        let session = blank.input.entity_id();
        blank.file_selections += 1;
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("选择附件".into()),
        });
        let runtime = self.runtime.clone();
        cx.spawn_in(w, async move |view, cx| {
            let paths = selection
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let snapshots = match paths {
                Ok(Some(paths)) => runtime
                    .spawn_blocking(move || {
                        paths
                            .into_iter()
                            .map(|path| {
                                nexmind::attachment_drafts::PendingFile::capture(&path)
                                    .map_err(|e| format!("{}：{e}", path.display()))
                            })
                            .collect::<Vec<_>>()
                    })
                    .await
                    .map_err(|e| e.to_string()),
                Ok(None) => Ok(Vec::new()),
                Err(e) => Err(e),
            };
            let _ = view.update_in(cx, |chat, w, cx| {
                let Some(blank) = chat
                    .blank_chat
                    .as_mut()
                    .filter(|b| b.input.entity_id() == session)
                else {
                    return;
                };
                blank.file_selections -= 1;
                match snapshots {
                    Ok(files) => {
                        let mut excluded = Vec::new();
                        for file in files {
                            match file {
                                Ok(file) => {
                                    if let Err(name) = file.add_to(&mut blank.files) {
                                        excluded.push(name);
                                    }
                                }
                                Err(e) => w.push_notification(e, cx),
                            }
                        }
                        if !excluded.is_empty() {
                            w.push_notification(
                                format!(
                                    "每条消息最多 10 张图片，共计 40 MiB。未添加：{}",
                                    excluded.join("、")
                                ),
                                cx,
                            );
                        }
                    }
                    Err(e) => w.push_notification(e, cx),
                }
                blank.input.focus_handle(cx).focus(w);
                cx.notify();
            });
        })
        .detach();
    }
    fn send_blank_chat(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(blank) = self.blank_chat.as_ref() else {
            return;
        };
        if blank.file_selections > 0 {
            w.push_notification("附件正在准备，请稍后发送", cx);
            return;
        }
        let body = blank.input.read(cx).value().to_string();
        if body.trim().is_empty() && blank.files.is_empty() {
            return;
        }
        if !self.thread_engine_ready(Thread::Bot(blank.bot)) {
            w.push_notification("请先在工作区的模型连接中恢复凭据", cx);
            return;
        }
        match self.store.send_blank_task(
            blank.bot,
            blank.project,
            &blank
                .files
                .iter()
                .map(|f| f.path.clone())
                .collect::<Vec<_>>(),
            blank.approval,
            blank
                .model
                .as_deref()
                .map(|m| (blank.bot_scope.unwrap_or(self.provider.scope()), m)),
            &body,
        ) {
            Ok(id) => {
                self.tree.expanded.insert(blank.bot);
                if let Some(folder) = blank.project {
                    self.tree.collapsed.remove(&folder);
                }
                let thread = Thread::Bot(id);
                self.select(thread, w, cx);
                self.refresh_waiting();
                self.schedule_waiting(thread, cx);
                cx.notify();
            }
            Err(e) => w.push_notification(format!("创建会话失败，草稿已保留，可重新发送。{e}"), cx),
        }
    }

    fn blank_model_button(
        &self,
        blank: &BlankChat,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let session = blank.input.entity_id();
        let models = self.models.clone();
        let selected = blank.model.clone();
        let picker = cx.weak_entity();
        let available = blank.bot_scope.is_some() || self.provider_ready;
        let status = if available {
            self.provider_status.clone()
        } else {
            "尚未配置模型服务".to_owned()
        };
        let refreshing = self.discovering;
        let active = selected.as_ref().or(blank.inherited_model.as_ref());
        let label = active
            .map(|id| {
                models
                    .iter()
                    .find(|(key, _)| key == id)
                    .map(|(_, label)| label)
                    .unwrap_or(id)
                    .clone()
            })
            .unwrap_or_else(|| "模型".to_owned());
        Button::new("blank-model")
            .compact()
            .ghost()
            .label(label)
            .tooltip("选择本会话模型")
            .dropdown_menu(move |mut menu, _, _| {
                for (id, label) in std::iter::once((None, "继承机器人设置".to_owned())).chain(
                    models
                        .iter()
                        .map(|(id, label)| (Some(id.clone()), label.clone())),
                ) {
                    let picker = picker.clone();
                    menu = menu.item(PopupMenuItem::new(label).checked(selected == id).on_click(
                        move |_, w, cx| {
                            let _ = picker.update(cx, |chat, cx| {
                                if let Some(blank) = chat
                                    .blank_chat
                                    .as_mut()
                                    .filter(|b| b.input.entity_id() == session)
                                {
                                    blank.model = id.clone();
                                    blank.input.focus_handle(cx).focus(w);
                                    cx.notify();
                                }
                            });
                        },
                    ));
                }
                if !status.is_empty() {
                    menu = menu.label(status.clone());
                }
                let picker = picker.clone();
                menu.item(
                    PopupMenuItem::new("刷新模型列表")
                        .disabled(refreshing || !available)
                        .on_click(move |_, _, cx| {
                            let _ = picker.update(cx, |chat, cx| {
                                if chat
                                    .blank_chat
                                    .as_ref()
                                    .is_some_and(|b| b.input.entity_id() == session)
                                {
                                    chat.discover(cx);
                                }
                            });
                        }),
                )
            })
    }

    pub(super) fn blank_chat_view(&self, blank: &BlankChat, w: &Window, cx: &Context<Self>) -> Div {
        let header_model = !self.advanced_sidebar && w.viewport_size().width >= px(768.);
        let name = self
            .bots
            .iter()
            .find(|b| b.0 == blank.bot)
            .map(|b| b.1.clone())
            .unwrap_or_default();
        let view = cx.weak_entity();
        let approval = blank.approval;
        use gpui_component::menu::PopupMenu;
        let session = blank.input.entity_id();
        let choices = move |mut menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            for (mode, label) in [
                (None, "继承机器人设置"),
                (Some("ask"), "请求批准"),
                (Some("full"), "完全访问"),
            ] {
                let view = view.clone();
                menu = menu.item(
                    PopupMenuItem::new(label)
                        .checked(approval == mode)
                        .on_click(move |_, w, cx| {
                            let _ = view.update(cx, |chat, cx| {
                                if let Some(blank) = chat
                                    .blank_chat
                                    .as_mut()
                                    .filter(|b| b.input.entity_id() == session)
                                {
                                    blank.approval = mode;
                                    blank.input.focus_handle(cx).focus(w);
                                    cx.notify();
                                }
                            });
                        }),
                );
            }
            menu
        };
        let submenu = choices.clone();
        let attach = cx.weak_entity();
        let phone = w.viewport_size().width < px(768.);
        let tools = Button::new("blank-tools")
            .ghost()
            .icon(IconName::Plus)
            .when(phone, |b| {
                b.with_size(px(44.))
                    .w(px(44.))
                    .h(px(44.))
                    .rounded_full()
                    .border_1()
                    .border_color(cx.theme().sidebar_border)
                    .bg(cx.theme().muted)
            })
            .tooltip("会话工具")
            .dropdown_menu(move |menu, w, cx| {
                let attach = attach.clone();
                menu.item(PopupMenuItem::new("添加附件").on_click(move |_, w, cx| {
                    let _ = attach.update(cx, |chat, cx| chat.choose_blank_files(w, cx));
                }))
                .submenu("审批方式", w, cx, submenu.clone())
            });
        v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("leave-blank")
                            .with_size(px(36.))
                            .w(px(36.))
                            .h(px(36.))
                            .rounded_full()
                            .ghost()
                            .icon(IconName::ChevronLeft)
                            .on_click(cx.listener(|chat, _, _, cx| {
                                chat.leave_blank_chat();
                                cx.notify();
                            })),
                    )
                    .when(self.advanced_sidebar, |row| {
                        row.child(format!("{name} · 新建对话"))
                    })
                    .when(!self.advanced_sidebar, |row| {
                        row.child(
                            div().flex_1().min_w_0().flex().justify_center().child(
                                h_flex()
                                    .min_w_0()
                                    .gap_1()
                                    .px_2()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .bg(cx.theme().popover)
                                    .child(self.thread_identity(
                                        Some(Thread::Bot(blank.bot)),
                                        &name,
                                        22.,
                                        w,
                                        cx,
                                    ))
                                    .child(div().max_w(px(100.)).truncate().child(name.clone()))
                                    .child(self.simple_switcher(blank.bot, None, w, cx)),
                            ),
                        )
                    })
                    .when(w.viewport_size().width < px(768.), |row| {
                        let bot = blank.bot;
                        let current = blank.inherited_model.clone();
                        let view = cx.weak_entity();
                        row.child(
                            Button::new("blank-more")
                                .with_size(px(36.))
                                .w(px(36.))
                                .h(px(36.))
                                .rounded_full()
                                .ghost()
                                .label("⋯")
                                .tooltip("更多")
                                .dropdown_menu(move |menu, _, _| {
                                    let view = view.clone();
                                    let current = current.clone();
                                    let label = current
                                        .as_ref()
                                        .map(|model| format!("模型 · {model}"))
                                        .unwrap_or_else(|| "模型".into());
                                    menu.item(PopupMenuItem::new(label).on_click(
                                        move |_, w, cx| {
                                            let _ =
                                                view.update(cx, |chat, cx| {
                                                    if chat.blank_chat.as_ref().is_some_and(|b| {
                                                        b.input.entity_id() == session
                                                    }) {
                                                        chat.open_default_model(bot, w, cx);
                                                    }
                                                });
                                        },
                                    ))
                                }),
                        )
                    })
                    .when(header_model, |row| {
                        row.child(self.blank_model_button(blank, cx))
                    }),
            )
            .child(self.empty_private_chat(blank.bot, name, &blank.description, w, cx))
            .when(!blank.files.is_empty(), |column| {
                column.child(
                    h_flex()
                        .id("blank-attachments")
                        .w_full()
                        .max_h(px(112.))
                        .overflow_y_scroll()
                        .flex_wrap()
                        .gap_1()
                        .children(blank.files.iter().enumerate().map(|(index, path)| {
                            let name = path
                                .path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            Button::new(("blank-file", index))
                                .ghost()
                                .label(name)
                                .icon(IconName::Close)
                                .tooltip("移除附件")
                                .on_click(cx.listener(move |chat, _, _, cx| {
                                    if let Some(blank) = chat.blank_chat.as_mut()
                                        && index < blank.files.len()
                                    {
                                        blank.files.remove(index);
                                        cx.notify();
                                    }
                                }))
                        })),
                )
            })
            .child({
                let (outer_tools, inner_tools) = if phone {
                    (Some(tools), None)
                } else {
                    (None, Some(tools))
                };
                let field = h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .min_h(px(44.))
                    .px_2()
                    .py_1()
                    .rounded(px(22.))
                    .border_1()
                    .bg(cx.theme().popover)
                    .border_color(cx.theme().sidebar_border)
                    .children(inner_tools)
                    .when(self.advanced_sidebar, |row| {
                        row.child(self.blank_model_button(blank, cx))
                    })
                    .when_some(
                        approval.filter(|mode| *mode != blank.default_approval),
                        |row, mode| {
                            row.child(
                                Button::new("blank-approval")
                                    .compact()
                                    .ghost()
                                    .label(if mode == "ask" {
                                        "请求批准"
                                    } else {
                                        "完全访问"
                                    })
                                    .dropdown_menu(choices),
                            )
                        },
                    )
                    .key_context("BlankComposer")
                    .on_action(cx.listener(|chat, _: &SendDraft, w, cx| {
                        if chat.blank_chat.as_ref().is_some_and(|b| {
                            b.input
                                .update(cx, |s, cx| s.marked_text_range(w, cx).is_none())
                        }) {
                            chat.send_blank_chat(w, cx);
                        }
                    }))
                    .child(
                        Input::new(&blank.input)
                            .appearance(false)
                            .bordered(false)
                            .focus_bordered(false),
                    )
                    .child(self.context_menu(None, "blank-context", cx))
                    .when(
                        !blank.files.is_empty() || !blank.input.read(cx).value().trim().is_empty(),
                        |row| {
                            row.child(
                                Button::new("send-blank")
                                    .rounded(px(16.))
                                    .icon(IconName::ArrowUp)
                                    .tooltip("发送")
                                    .on_click(
                                        cx.listener(|chat, _, w, cx| chat.send_blank_chat(w, cx)),
                                    ),
                            )
                        },
                    );
                h_flex()
                    .w_full()
                    .items_end()
                    .gap_2()
                    .children(outer_tools)
                    .child(field)
            })
    }
    pub(super) fn project_rows(&self, bot: i64, query: &str, cx: &Context<Self>) -> Div {
        let mut list = v_flex()
            .ml_3()
            .pl_2()
            .border_l_1()
            .border_color(cx.theme().sidebar_border);
        let mut sections = BTreeMap::<Option<i64>, Vec<&DirectTask>>::new();
        for t in self.tasks.iter().filter(|t| t.bot == bot) {
            let current = self.sidebar_thread(bot) == Thread::Bot(t.id);
            if query.is_empty() && !t.pinned && !current && t.closed_by.is_some() {
                continue;
            }
            if query.is_empty() && !t.pinned && t.id != bot && !current {
                if t.archived.is_some()
                    || (task_state::snoozed(t)
                        && !self.is_busy(Thread::Bot(t.id))
                        && !self.waiting.contains_key(&Thread::Bot(t.id)))
                {
                    continue;
                }
            }
            sections.entry(t.project).or_default().push(t);
        }
        let folders = self
            .tree
            .folders
            .iter()
            .filter(|p| p.bot == bot)
            .collect::<Vec<_>>();
        for (n, project) in folders.iter().enumerate() {
            let id = project.id;
            let all = sections.remove(&Some(id)).unwrap_or_default();
            let show_all = query.is_empty() || project.name.to_lowercase().contains(query);
            let count = all.len();
            let visible = all
                .into_iter()
                .filter(|t| show_all || t.title.to_lowercase().contains(query))
                .collect::<Vec<_>>();
            if !show_all && visible.is_empty() {
                continue;
            }
            let open = !query.is_empty() || !self.tree.collapsed.contains(&id);
            let view = cx.weak_entity();
            let has_prev = n > 0;
            let has_next = n + 1 < folders.len();
            let heading = Button::new(("project", id as usize))
                .compact()
                .ghost()
                .w_full()
                .justify_start()
                .icon(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_1()
                        .child(folder_icons::symbol(project.emoji.as_deref().unwrap_or("")))
                        .child(div().truncate().child(project.name.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(count.to_string()),
                        ),
                )
                .on_click(cx.listener(move |chat, _, _, cx| {
                    if !chat.tree.collapsed.remove(&id) {
                        chat.tree.collapsed.insert(id);
                    }
                    cx.notify();
                }));
            list = list.child(div().id(("folder-menu", id as usize)).child(
                div().child(heading).context_menu(move |menu, _, _| {
                    let edit = view.clone();
                    let up = view.clone();
                    let down = view.clone();
                    let remove = view.clone();
                    let new = view.clone();
                    menu.item(PopupMenuItem::new("文件夹设置").on_click(move |_, w, cx| {
                        let _ =
                            edit.update(cx, |chat, cx| chat.project_dialog(bot, Some(id), w, cx));
                    }))
                    .item(
                        PopupMenuItem::new("在此新建会话").on_click(move |_, w, cx| {
                            let _ =
                                new.update(cx, |chat, cx| chat.quick_task(bot, Some(id), w, cx));
                        }),
                    )
                    .item(
                        PopupMenuItem::new("上移文件夹")
                            .disabled(!has_prev)
                            .on_click(move |_, w, cx| {
                                let _ = up
                                    .update(cx, |chat, cx| chat.shift_project(bot, id, -1, w, cx));
                            }),
                    )
                    .item(
                        PopupMenuItem::new("下移文件夹")
                            .disabled(!has_next)
                            .on_click(move |_, w, cx| {
                                let _ = down
                                    .update(cx, |chat, cx| chat.shift_project(bot, id, 1, w, cx));
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new("删除文件夹并保留会话").on_click(move |_, w, cx| {
                            let _ = remove.update(cx, |chat, cx| {
                                if let Err(e) = chat
                                    .store
                                    .delete_project(bot, id)
                                    .and_then(|()| chat.reload_tree())
                                {
                                    w.push_notification(e.to_string(), cx);
                                }
                                cx.notify();
                            });
                        }),
                    )
                }),
            ));
            if open {
                if visible.is_empty() && query.is_empty() {
                    list = list.child(
                        div()
                            .pl_5()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("暂无会话"),
                    );
                }
                for task in visible {
                    list = list.child(div().pl_3().child(self.task_tree_row(task, cx)));
                }
            }
        }
        for task in sections
            .remove(&None)
            .unwrap_or_default()
            .into_iter()
            .filter(|t| query.is_empty() || t.title.to_lowercase().contains(query))
        {
            list = list.child(self.task_tree_row(task, cx));
        }
        if query.is_empty() {
            list =
                list.child(
                    h_flex()
                        .child(
                            Button::new(("new-direct", bot as usize))
                                .compact()
                                .ghost()
                                .label("＋ 新建会话")
                                .on_click(cx.listener(move |chat, _, w, cx| {
                                    chat.quick_task(bot, None, w, cx)
                                })),
                        )
                        .child(
                            Button::new(("new-folder", bot as usize))
                                .compact()
                                .ghost()
                                .icon(IconName::Folder)
                                .tooltip("新建文件夹")
                                .on_click(cx.listener(move |chat, _, w, cx| {
                                    chat.project_dialog(bot, None, w, cx)
                                })),
                        ),
                );
        }
        list
    }
}

impl Chat {
    fn task_tree_row(&self, t: &DirectTask, cx: &Context<Self>) -> AnyElement {
        let (id, bot, project) = (t.id, t.bot, t.project);
        let view = cx.weak_entity();
        let state = t.clone();
        let busy = self.is_busy(Thread::Bot(id));
        let title = if t.title == "New thread" {
            "新会话"
        } else {
            t.title.as_str()
        };
        let button = Button::new(("task-row", id as usize))
            .compact()
            .ghost()
            .selected(self.selected == Some(Thread::Bot(id)))
            .w_full()
            .justify_start()
            .child(div().truncate().child(title.to_owned()))
            .when_some(task_state::status(t), |b, status| {
                b.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(status),
                )
            })
            .on_click(cx.listener(move |chat, _, w, cx| chat.select(Thread::Bot(id), w, cx)));
        div()
            .id(("task-menu", id as usize))
            .child(div().child(button).context_menu(move |menu, w, cx| {
                let rename = view.clone();
                let choices = view
                    .upgrade()
                    .map(|v| {
                        v.read(cx)
                            .tree
                            .folders
                            .iter()
                            .filter(|p| p.bot == bot)
                            .cloned()
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let move_view = view.clone();
                let remove = view.clone();
                let menu = task_state::menu(menu, &state, view.clone(), busy, w, cx);
                menu.item(PopupMenuItem::new("重命名会话").on_click(move |_, w, cx| {
                    let _ =
                        rename.update(cx, |chat, cx| chat.task_title_dialog(bot, Some(id), w, cx));
                }))
                .submenu("移动到文件夹", w, cx, move |mut menu, _, _| {
                    for (dest, label) in std::iter::once((None, "无文件夹".to_string()))
                        .chain(choices.iter().map(|p| (Some(p.id), p.name.clone())))
                    {
                        let view = move_view.clone();
                        menu =
                            menu.item(PopupMenuItem::new(label).checked(dest == project).on_click(
                                move |_, w, cx| {
                                    let _ = view.update(cx, |chat, cx| {
                                        match chat
                                            .store
                                            .move_task(bot, id, dest)
                                            .and_then(|()| chat.reload_tree())
                                        {
                                            Ok(()) => {
                                                if let Some(p) = dest {
                                                    chat.tree.collapsed.remove(&p);
                                                }
                                            }
                                            Err(e) => w.push_notification(e.to_string(), cx),
                                        }
                                        cx.notify();
                                    });
                                },
                            ));
                    }
                    menu
                })
                .separator()
                .item(
                    PopupMenuItem::new("删除会话")
                        .disabled(busy)
                        .on_click(move |_, w, cx| {
                            let _ = remove.update(cx, |chat, cx| {
                                chat.confirm_task_delete(bot, Thread::Bot(id), w, cx)
                            });
                        }),
                )
            }))
            .into_any_element()
    }
    fn shift_project(
        &mut self,
        bot: i64,
        id: i64,
        offset: isize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = (|| {
            let mut ids = self
                .store
                .projects()?
                .into_iter()
                .filter(|p| p.bot == bot)
                .map(|p| p.id)
                .collect::<Vec<_>>();
            if let Some(index) = ids.iter().position(|p| *p == id)
                && let Some(dest) = index.checked_add_signed(offset).filter(|n| *n < ids.len())
            {
                ids.swap(index, dest);
                self.store.reorder_projects(bot, &ids)?;
            }
            self.reload_tree()
        })();
        if let Err(e) = result {
            w.push_notification(e.to_string(), cx);
        }
        cx.notify();
    }
    pub(super) fn project_dialog(
        &self,
        bot: i64,
        id: Option<i64>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self.tree.folders.iter().find(|p| Some(p.id) == id);
        let name = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("文件夹名称")
                .default_value(existing.map(|p| p.name.clone()).unwrap_or_default())
        });
        let emoji = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("表情符号（可选）")
                .default_value(existing.and_then(|p| p.emoji.clone()).unwrap_or_default())
        });
        let palette = cx.new(|cx| folder_icons::Palette::new(emoji.clone(), cx));
        let focus = name.focus_handle(cx);
        let view = cx.weak_entity();
        w.open_dialog(cx, move |d, _, _| {
            let name = name.clone();
            let emoji = emoji.clone();
            let view = view.clone();
            d.title(if id.is_some() {
                "文件夹设置"
            } else {
                "新建文件夹"
            })
            .child(Input::new(&name))
            .child(palette.clone())
            .confirm()
            .button_props(
                DialogButtonProps::default()
                    .ok_text("保存")
                    .cancel_text("取消"),
            )
            .on_ok(move |_, w, cx| {
                let name = name.read(cx).value().trim().to_owned();
                let emoji = emoji.read(cx).value().trim().to_owned();
                if !nexmind::projects::valid_name(&name) {
                    w.push_notification("请输入 1 至 80 个字符的文件夹名称", cx);
                    return false;
                }
                if !emoji.is_empty() && !nexmind::projects::valid_emoji(&emoji) {
                    w.push_notification("请选择一个表情符号", cx);
                    return false;
                }
                view.update(cx, |chat, cx| {
                    match chat
                        .store
                        .save_project(
                            bot,
                            id,
                            Some(&name),
                            Some((!emoji.is_empty()).then_some(emoji.as_str())),
                        )
                        .and_then(|_| chat.reload_tree())
                    {
                        Ok(()) => {
                            chat.tree.expanded.insert(bot);
                            cx.notify();
                            true
                        }
                        Err(e) => {
                            w.push_notification(e.to_string(), cx);
                            false
                        }
                    }
                })
                .unwrap_or(true)
            })
        });
        focus.focus(w);
    }
}
