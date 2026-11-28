use super::*;
use gpui_component::{Disableable, menu::PopupMenu};
use nexmind::team_template::Template;
use serde_json::Value;
use std::path::PathBuf;

actions!(department_share, [NextControl, PreviousControl]);

fn step_share_focus(reverse: bool, first: &FocusHandle, last: &FocusHandle, window: &mut Window) {
    if reverse {
        if first.is_focused(window) {
            last.focus(window);
        }
        window.focus_prev();
        if first.is_focused(window) {
            last.focus(window);
            window.focus_prev();
        }
    } else {
        window.focus_next();
        if last.is_focused(window) {
            first.focus(window);
            window.focus_next();
        }
    }
}

struct ImportView {
    chat: WeakEntity<Chat>,
    path: Entity<InputState>,
    template: Option<Template>,
    details: Value,
    error: String,
    loading: bool,
    open_book: Option<usize>,
    show_skills: bool,
    from_message: bool,
    expanded: std::collections::HashSet<&'static str>,
}
impl Chat {
    pub(super) fn open_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_template_preview(None, w, cx);
    }

    pub(super) fn open_template_preview(
        &mut self,
        source: Option<(Thread, i64)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut details = Value::Null;
        let mut template = None;
        if let Some((thread, message)) = source {
            match self.store.posted_template(thread, message) {
                Ok(t) => {
                    details = t.details().clone();
                    template = Some(t);
                }
                Err(err) => {
                    w.push_notification(format!("无法打开模板：{err}"), cx);
                    return;
                }
            }
        }
        self.creating = false;
        let chat = cx.weak_entity();
        let panel = cx.new(|cx| ImportView {
            chat,
            path: cx.new(|cx| InputState::new(w, cx).placeholder("本地模板文件或文件夹路径")),
            template,
            details,
            from_message: source.is_some(),
            expanded: Default::default(),
            error: String::new(),
            loading: false,
            open_book: None,
            show_skills: false,
        });
        w.open_dialog(cx, move |d, _, _| {
            d.title(if source.is_some() {
                "模板详情"
            } else {
                "导入模板"
            })
            .child(panel.clone())
        });
        cx.notify();
    }
}
impl ImportView {
    fn choose(&mut self, folder: bool, w: &mut Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some("选择团队模板".into()),
        });
        cx.spawn_in(w, async move |view, cx| match selection.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let _ = view.update_in(cx, |p, w, cx| {
                        p.path.update(cx, |i, cx| {
                            i.set_value(path.to_string_lossy().into_owned(), w, cx)
                        });
                        p.preview(path, w, cx);
                    });
                }
            }
            Ok(Err(e)) => {
                let _ = view.update(cx, |p, cx| {
                    p.error = e.to_string();
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }
    fn preview(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.open_book = None;
        self.show_skills = false;
        self.error.clear();
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { Template::from_path(&path) });
        cx.spawn_in(w, async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |p, cx| {
                p.loading = false;
                match result {
                    Ok(template) => match p
                        .chat
                        .upgrade()
                        .map(|c| c.read(cx).store.preview_team(&template))
                    {
                        Some(Ok(details)) => {
                            p.details = details;
                            p.template = Some(template);
                        }
                        Some(Err(e)) => p.error = e.to_string(),
                        None => {}
                    },
                    Err(e) => p.error = e,
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn add(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = &self.template else {
            return;
        };
        let result = self.chat.update(cx, |chat, cx| -> rusqlite::Result<()> {
            let r = chat.store.import_team(t)?;
            let first = r["bots"][0]["id"].as_str().and_then(|s| s.parse().ok());
            w.close_dialog(cx);
            chat.sync_catalog(w, cx)?;
            if let Some(id) = first {
                chat.select(Thread::Bot(id), w, cx);
            }
            w.push_notification(
                format!(
                    "已添加 {} 个机器人、{} 个频道",
                    r["bots"].as_array().map_or(0, Vec::len),
                    r["groups"].as_array().map_or(0, Vec::len)
                ),
                cx,
            );
            Ok(())
        });
        if let Ok(Err(e)) = result {
            self.error = e.to_string();
            cx.notify();
        }
    }
}
impl Render for ImportView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex()
            .id("team-import-form")
            .max_h(relative(0.7))
            .overflow_y_scroll()
            .gap_3();
        if self.from_message {
            body = body.child(
                self.details["summary"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            );
            let mut instructions = Vec::new();
            for bot in self.details["bots"].as_array().into_iter().flatten() {
                body = body.child(
                    v_flex()
                        .child(bot["name"].as_str().unwrap_or_default().to_owned())
                        .child(
                            div()
                                .text_xs()
                                .child(bot["title"].as_str().unwrap_or_default().to_owned()),
                        ),
                );
                let text = ["description", "instructions"]
                    .iter()
                    .filter_map(|k| bot[*k].as_str())
                    .filter(|s| !s.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if !text.is_empty() {
                    instructions.push(text);
                }
            }
            let mut sections = vec![("instructions", "机器人指令", instructions)];
            for (key, label, fields) in [
                ("skills", "技能", &["name", "description"][..]),
                ("routines", "例程", &["name", "bot", "prompt"][..]),
                ("apps", "需连接的应用", &["label", "reason"][..]),
            ] {
                let lines = self.details[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        fields
                            .iter()
                            .filter_map(|k| r[*k].as_str())
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · ")
                    })
                    .collect();
                sections.push((key, label, lines));
            }
            for (key, label, lines) in sections {
                if lines.is_empty() {
                    continue;
                }
                body = body.child(
                    Button::new(key)
                        .ghost()
                        .compact()
                        .justify_start()
                        .label(format!("{label}（{}）", lines.len()))
                        .on_click(cx.listener(move |p, _, _, cx| {
                            if !p.expanded.remove(key) {
                                p.expanded.insert(key);
                            }
                            cx.notify();
                        })),
                );
                if self.expanded.contains(key) {
                    for line in lines {
                        body = body.child(div().pl_3().text_sm().child(line));
                    }
                }
            }
            return body.child(
                Button::new("template-close")
                    .label("关闭")
                    .on_click(|_, w, cx| w.close_dialog(cx)),
            );
        }
        if self.template.is_some() {
            body = body
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(self.details["name"].as_str().unwrap_or("").to_owned()),
                )
                .child(
                    div()
                        .text_sm()
                        .child(self.details["summary"].as_str().unwrap_or("").to_owned()),
                );
            for (label, key, field) in [
                ("成员", "bots", "importName"),
                ("频道", "groupChats", "name"),
                ("工作手册", "playbooks", "label"),
                ("技能", "skills", "name"),
                ("将暂停的例程", "routines", "name"),
                ("待连接的应用", "apps", "label"),
                ("此次略过", "skipped", "part"),
            ] {
                if let Some(rows) = self.details[key].as_array().filter(|v| !v.is_empty()) {
                    if key == "skills" {
                        body = body.child(
                            Button::new("preview-skills")
                                .ghost()
                                .compact()
                                .justify_start()
                                .label(format!("技能（{}）", rows.len()))
                                .on_click(cx.listener(|panel, _, _, cx| {
                                    panel.show_skills = !panel.show_skills;
                                    cx.notify();
                                })),
                        );
                        if self.show_skills {
                            for skill in rows {
                                body = body.child(div().pl_3().text_sm().child(format!(
                                    "{} · {}",
                                    skill["name"].as_str().unwrap_or_default(),
                                    skill["description"].as_str().unwrap_or_default()
                                )));
                            }
                        }
                        continue;
                    }
                    body = body.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    );
                    for (index, r) in rows.iter().enumerate() {
                        if key == "playbooks" {
                            let open = self.open_book == Some(index);
                            body = body.child(
                                Button::new(("preview-playbook", index))
                                    .ghost()
                                    .compact()
                                    .justify_start()
                                    .icon(if open {
                                        gpui_component::IconName::ChevronDown
                                    } else {
                                        gpui_component::IconName::ChevronRight
                                    })
                                    .label(r[field].as_str().unwrap_or_default().to_owned())
                                    .on_click(cx.listener(move |p, _, _, cx| {
                                        p.open_book = (!open).then_some(index);
                                        cx.notify();
                                    })),
                            );
                            if open {
                                let body_text = self
                                    .template
                                    .as_ref()
                                    .and_then(|t| t.playbook_instructions(r["key"].as_str()?))
                                    .unwrap_or_default();
                                let phrases = r["triggers"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(Value::as_str)
                                    .collect::<Vec<_>>()
                                    .join(" · ");
                                body = body.child(
                                    v_flex()
                                        .pl_3()
                                        .gap_1()
                                        .text_sm()
                                        .child(r["summary"].as_str().unwrap_or_default().to_owned())
                                        .child(format!("触发词 · {phrases}"))
                                        .child(body_text.to_owned()),
                                );
                            }
                            continue;
                        }
                        body = body.child(
                            div()
                                .text_sm()
                                .child(r[field].as_str().unwrap_or("").to_owned()),
                        );
                    }
                }
            }
            body =
                body.child(
                    h_flex()
                        .gap_2()
                        .child(Button::new("team-choose-again").label("返回").on_click(
                            cx.listener(|p, _, _, cx| {
                                p.template = None;
                                p.details = Value::Null;
                                p.error.clear();
                                cx.notify();
                            }),
                        ))
                        .child(
                            Button::new("team-add")
                                .primary()
                                .label("添加团队")
                                .on_click(cx.listener(|p, _, w, cx| p.add(w, cx))),
                        ),
                );
        } else {
            body = body
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("team-file")
                                .label("选择文件")
                                .disabled(self.loading)
                                .on_click(cx.listener(|p, _, w, cx| p.choose(false, w, cx))),
                        )
                        .child(
                            Button::new("team-folder")
                                .label("选择文件夹")
                                .disabled(self.loading)
                                .on_click(cx.listener(|p, _, w, cx| p.choose(true, w, cx))),
                        ),
                )
                .child(Input::new(&self.path))
                .child(
                    Button::new("team-preview")
                        .primary()
                        .disabled(self.loading)
                        .label(if self.loading {
                            "正在读取…"
                        } else {
                            "预览"
                        })
                        .on_click(cx.listener(|p, _, w, cx| {
                            let text = p.path.read(cx).value().trim().to_owned();
                            if !text.is_empty() {
                                p.preview(PathBuf::from(text), w, cx);
                            }
                        })),
                );
        }
        body.when(!self.error.is_empty(), |b| {
            b.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(self.error.clone()),
            )
        })
    }
}
impl Chat {
    pub(super) fn team_matches(&self, id: Option<i64>, query: &str) -> bool {
        !query.is_empty()
            && id
                .and_then(|i| self.teams.groups.get(&i))
                .is_some_and(|g| g.name.to_lowercase().contains(query))
    }
    pub(super) fn team_hidden(&self, id: Option<i64>, query: &str) -> bool {
        query.is_empty()
            && id
                .and_then(|i| self.teams.groups.get(&i))
                .is_some_and(|g| g.collapsed)
    }
    pub(super) fn team_header(
        &self,
        id: i64,
        group: &nexmind::team_sections::Section,
        searching: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let collapsed = group.collapsed;
        let arrow = if collapsed && !searching {
            gpui_component::IconName::ChevronRight
        } else {
            gpui_component::IconName::ChevronDown
        };
        let v = cx.weak_entity();
        let section = group.name.clone();
        let trigger = window
            .use_keyed_state(("department-menu-focus", id as usize), cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            })
            .read(cx)
            .clone();
        let active = window.use_keyed_state(("department-menu-items", id as usize), cx, |_, _| {
            None::<Entity<PopupMenu>>
        });
        let build_menu = {
            let return_focus = trigger.clone();
            move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                let view = v.clone();
                let edit = v.clone();
                let rename = v.clone();
                let members = v.clone();
                let delete = v.clone();
                let name = section.clone();
                let current = section.clone();
                let share = v.clone();
                let shared_section = section.clone();
                menu.item(PopupMenuItem::new("管理成员…").on_click(move |_, w, cx| {
                    let _ = members.update(cx, |c, cx| c.edit_members(Some(id), w, cx));
                }))
                .item(PopupMenuItem::new("团队详情").on_click(move |_, w, cx| {
                    let _ = view.update(cx, |c, cx| c.show_team_details(id, w, cx));
                }))
                .item(
                    PopupMenuItem::new("编辑团队简报…").on_click(move |_, w, cx| {
                        let _ = edit.update(cx, |c, cx| c.edit_team_brief(&name, w, cx));
                    }),
                )
                .item(PopupMenuItem::new("分享部门…").on_click(move |_, w, cx| {
                    let _ = share.update(cx, |chat, cx| {
                        return_focus.focus(w);
                        chat.share_department(&shared_section, w, cx)
                    });
                }))
                .item(PopupMenuItem::new("重命名部门…").on_click(move |_, w, cx| {
                    let _ = rename.update(cx, |c, cx| c.rename_team_dialog(id, &current, w, cx));
                }))
                .item(PopupMenuItem::new("删除部门…").on_click(move |_, w, cx| {
                    let _ = delete.update(cx, |c, cx| c.confirm_delete_department(id, w, cx));
                }))
            }
        };
        let open_menu = {
            let active = active.clone();
            let trigger = trigger.clone();
            move |w: &mut Window, cx: &mut App| {
                let menu = PopupMenu::build(w, cx, build_menu.clone());
                let current = active.clone();
                let trigger = trigger.clone();
                w.subscribe(&menu, cx, move |menu, _: &gpui::DismissEvent, w, cx| {
                    if menu.focus_handle(cx).contains_focused(w, cx) {
                        trigger.focus(w);
                    }
                    current.update(cx, |slot, _| *slot = None);
                    w.refresh();
                })
                .detach();
                menu.focus_handle(cx).focus(w);
                active.update(cx, |slot, _| *slot = Some(menu));
                w.refresh();
            }
        };
        let opened = active.read(cx).clone();
        let keyboard = open_menu.clone();
        let popover = gpui_component::popover::Popover::new(("department-options", id as usize))
            .appearance(false)
            .open(opened.is_some())
            .overlay_closable(false)
            .trigger(
                Button::new(("team-menu", id as usize))
                    .ghost()
                    .compact()
                    .tab_stop(false)
                    .label("···")
                    .tooltip("部门选项"),
            )
            .on_open_change(move |open, w, cx| {
                if *open {
                    open_menu(w, cx);
                } else {
                    active.update(cx, |slot, _| *slot = None);
                    w.refresh();
                }
            })
            .content(move |_, _, _| div().children(opened.clone()));
        let options = div()
            .id(("department-options-trigger", id as usize))
            .track_focus(&trigger)
            .rounded_md()
            .border_1()
            .border_color(if trigger.is_focused(window) {
                cx.theme().ring
            } else {
                cx.theme().transparent
            })
            .on_key_down(move |event, w, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space" | "down") {
                    cx.stop_propagation();
                    keyboard(w, cx);
                }
            })
            .child(popover);
        h_flex()
            .mt_1()
            .items_center()
            .child(
                Button::new(("team-toggle", id as usize))
                    .ghost()
                    .compact()
                    .flex_1()
                    .justify_start()
                    .icon(arrow)
                    .label(group.name.clone())
                    .on_click(cx.listener(move |chat, _, w, cx| {
                        match chat
                            .store
                            .collapse_team(id, !collapsed)
                            .and_then(|_| chat.store.team_sections())
                        {
                            Ok(teams) => chat.teams = teams,
                            Err(e) => w.push_notification(e.to_string(), cx),
                        }
                        cx.notify();
                    })),
            )
            .child(options)
            .into_any_element()
    }
    fn share_department(&self, section: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.store.search_path() else {
            w.push_notification("无法打开工作区", cx);
            return;
        };
        let chat = cx.entity().downgrade();
        let section = section.to_owned();
        let runtime = self.runtime.clone();
        let title = format!("分享部门「{section}」");
        let first = cx.focus_handle().tab_stop(true);
        let content = cx.new(|cx| {
            let mut view = DepartmentShare {
                chat,
                initial_focus: first.clone(),
                section,
                path,
                runtime,
                result: None,
                loading: false,
            };
            view.export(cx);
            view
        });
        let height = std::rc::Rc::new(std::cell::Cell::new(px(96.)));
        let last = cx.focus_handle().tab_stop(true);
        let initial = first.clone();
        w.open_dialog(cx, move |dialog, window, _| {
            let viewport = window.viewport_size();
            let max_height = (viewport.height - px(32.)).max(px(96.));
            let top = ((viewport.height - height.get().min(max_height)) / 2.).max(px(0.));
            let measured = height.clone();
            let next = (first.clone(), last.clone());
            let prev = next.clone();
            let body = v_flex()
                .w_full()
                .max_h(max_height - px(2.))
                .p_4()
                .gap_3()
                .key_context("DepartmentShare")
                .on_action(move |_: &NextControl, w, cx| {
                    cx.stop_propagation();
                    step_share_focus(false, &next.0, &next.1, w);
                })
                .on_action(move |_: &PreviousControl, w, cx| {
                    cx.stop_propagation();
                    step_share_focus(true, &prev.0, &prev.1, w);
                })
                .child(div().absolute().size_0().track_focus(&first))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                .child(
                    div()
                        .id("department-share-body")
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(content.clone()),
                )
                .child(
                    h_flex().justify_end().child(
                        Button::new("close-department-share")
                            .label("关闭")
                            .on_click(|_, w, cx| w.close_dialog(cx)),
                    ),
                )
                .child(div().absolute().size_0().track_focus(&last));
            dialog
                .w((viewport.width - px(32.)).max(px(1.)).min(px(480.)))
                .p_0()
                // GPUI Component 0.5 adds 30 px to the final slide-down position.
                .margin_top(top - px(30.))
                .close_button(false)
                .overlay_closable(true)
                .keyboard(true)
                .child(
                    div()
                        .child(body)
                        .on_children_prepainted(move |bounds, w, _| {
                            if let Some(b) = bounds.first() {
                                let next = (b.size.height + px(2.)).max(px(96.));
                                if measured.replace(next) != next {
                                    w.on_next_frame(|w, _| w.refresh());
                                }
                            }
                        }),
                )
        });
        initial.focus(w);
    }

    fn show_team_details(&self, id: i64, w: &mut Window, cx: &mut Context<Self>) {
        let details = match self.store.team_details(id) {
            Ok(d) => d,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        w.open_dialog(cx, move |d, _, cx| {
            let mut content = v_flex().gap_2();
            if let Some(name) = &details.leader {
                content = content.child(div().text_sm().child(format!("负责人 · {name}")));
            }
            if !details.brief.is_empty() {
                content = content.child(div().child(details.brief.clone()));
            }
            if !details.apps.is_empty() {
                content = content.child(
                    div()
                        .mt_1()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("待连接的应用"),
                );
                for (name, reason) in &details.apps {
                    content = content.child(div().text_sm().child(if reason.is_empty() {
                        name.clone()
                    } else {
                        format!("{name} · {reason}")
                    }));
                }
            }
            d.title(details.name.clone()).child(content)
        });
    }
}

impl Chat {
    pub(super) fn export_team_backup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.store.search_path() else {
            w.push_notification("找不到工作区数据库", cx);
            return;
        };
        let dir = directories::UserDirs::new()
            .map(|u| u.document_dir().unwrap_or(u.home_dir()).to_owned())
            .unwrap_or_else(std::env::temp_dir);
        let choose = cx.prompt_for_new_path(&dir, Some("nexmind-team.backup.json"));
        let runtime = self.runtime.clone();
        self.creating = false;
        cx.notify();
        cx.spawn_in(w, async move |_, cx| {
            let result: Result<Option<String>, String> = async {
                let Some(dest) = choose
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?
                else {
                    return Ok(None);
                };
                runtime
                    .spawn_blocking(move || {
                        Workspace::save_team_backup(&path, &dest, "My OpenMaus Team")
                    })
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                Ok(Some("已保存团队备份".into()))
            }
            .await;
            if let Some(note) = result.unwrap_or_else(Some) {
                let _ = cx.update(|w, cx| w.push_notification(note, cx));
            }
        })
        .detach();
    }
}

impl Chat {
    pub(super) fn save_shared_folder(&self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(db) = self.store.search_path() else {
            w.push_notification("无法打开工作区", cx);
            return;
        };
        let choice = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择保存模板的位置".into()),
        });
        let runtime = self.runtime.clone();
        cx.spawn_in(w, async move |_, cx| {
            let result: Result<Option<String>, String> = async {
                let Some(path) = choice
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?
                    .and_then(|p| p.into_iter().next())
                else {
                    return Ok(None);
                };
                let saved = runtime
                    .spawn_blocking(move || {
                        Workspace::open(&db)
                            .map_err(|e| e.to_string())?
                            .save_template_folder(&id, &path)
                    })
                    .await
                    .map_err(|e| e.to_string())??;
                Ok(Some(format!("模板已保存到 {}", saved.display())))
            }
            .await;
            if let Some(text) = result.unwrap_or_else(Some) {
                let _ = cx.update(|w, cx| w.push_notification(text, cx));
            }
        })
        .detach();
    }
}

struct DepartmentShare {
    initial_focus: FocusHandle,
    chat: WeakEntity<Chat>,
    section: String,
    path: PathBuf,
    runtime: tokio::runtime::Handle,
    result: Option<Result<(String, Value), String>>,
    loading: bool,
}
impl DepartmentShare {
    fn export(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.result = None;
        let path = self.path.clone();
        let section = self.section.clone();
        let job = self.runtime.spawn_blocking(move || -> Result<_, String> {
            let db = Workspace::open(&path).map_err(|e| e.to_string())?;
            let id = db
                .save_department_template(&section)
                .map_err(|e| e.to_string())?;
            let details = db.local_template_details(&id).map_err(|e| e.to_string())?;
            Ok((id, details))
        });
        cx.spawn(async move |view, cx| {
            let result = job.await.map_err(|e| e.to_string()).and_then(|v| v);
            let _ = view.update(cx, |view, cx| {
                view.result = Some(result);
                view.loading = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
impl Render for DepartmentShare {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = v_flex().gap_2();
        let (id, details) = match &self.result {
            None => return content.child("正在生成部门模板…"),
            Some(Err(message)) => {
                return content.child(message.clone()).child(
                    Button::new("retry-department-share")
                        .label("重试")
                        .on_click(cx.listener(|view, _, w, cx| {
                            view.initial_focus.focus(w);
                            view.export(cx);
                        })),
                );
            }
            Some(Ok(pair)) => pair,
        };
        let id = id.clone();
        let view = self.chat.clone();
        let repo = self.chat.clone();
        let card = &details["card"];
        content.child(panel::template_summary(card, window, cx))
            .child(h_flex().flex_wrap().gap_2()
                .child(Button::new("save-department-template").primary().label("保存到文件夹…").on_click(move |_,w,cx| {
                    let _ = view.update(cx,|chat,cx|chat.save_shared_folder(id.clone(),w,cx));
                }))
                .child(Button::new("upload-department-template").label("在 GitHub 上传").on_click(|_,_,cx|
                    cx.open_url("https://github.com/milind-soni/openmausbot-teams/upload/main/teams")))
                .child(Button::new("department-repo").label("自己的 GitHub 仓库…").on_click(move |_,w,cx|open_repo_publish(repo.clone(),w,cx))))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child("当前工作区无法发布到社区。"))
    }
}

pub(super) fn open_repo_publish(apps_view: WeakEntity<Chat>, w: &mut Window, cx: &mut App) {
    w.open_dialog(cx, move |dialog, _, _| {
        let apps_view = apps_view.clone();
        dialog
            .title("发布到 GitHub 仓库")
            .child("请先在应用中连接 GitHub，再选择要发布到的仓库。")
            .confirm()
            .button_props(
                gpui_component::dialog::DialogButtonProps::default()
                    .cancel_text("取消")
                    .ok_text("打开应用"),
            )
            .on_ok(move |_, w, cx| {
                w.close_dialog(cx);
                let _ = apps_view.update(cx, |chat, cx| chat.open_plugins(None, w, cx));
                false
            })
    });
}
