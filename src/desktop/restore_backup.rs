use super::*;
use gpui_component::dialog::DialogButtonProps;
use nexmind::backup_file::Backup;
use std::sync::Arc;

impl Chat {
    pub(super) fn choose_backup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.creating = false;
        cx.notify();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择团队备份".into()),
        });
        let runtime = self.runtime.clone();
        cx.spawn_in(w, async move |view, cx| {
            let read = async {
                let paths = picker
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                let Some(path) = paths.and_then(|p| p.into_iter().next()) else {
                    return Ok(None);
                };
                runtime
                    .spawn_blocking(move || Backup::from_file(&path))
                    .await
                    .map_err(|e| e.to_string())?
                    .map(Some)
                    .map_err(|e| e.to_string())
            }
            .await;
            let _ = view.update_in(cx, |chat, w, cx| match read {
                Ok(Some(backup)) => chat.confirm_backup(Arc::new(backup), w, cx),
                Ok(None) => {}
                Err(e) => {
                    w.push_notification(e, cx);
                }
            });
        })
        .detach();
    }
    fn confirm_backup(&self, backup: Arc<Backup>, w: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let (bots, rooms, routines) = backup.counts();
        let summary = format!(
            "{}\n{bots} 个机器人 · {rooms} 个频道 · {routines} 个例程",
            backup.name
        );
        w.open_dialog(cx, move |dialog, w, cx| {
            let view = view.clone();
            let backup = backup.clone();
            dialog
                .title("从备份添加团队")
                .child(summary.clone())
                .when(!backup.warnings().is_empty(), |dialog| {
                    dialog.child(
                        v_flex()
                            .id("backup-preview-warnings")
                            .max_h(w.viewport_size().height * 0.25)
                            .overflow_y_scroll()
                            .text_sm()
                            .text_color(cx.theme().warning)
                            .children(
                                backup
                                    .warnings()
                                    .iter()
                                    .map(|line| div().child(line.clone())),
                            ),
                    )
                })
                .child("同名项目会另建并编号。导入的例程最初暂停。")
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("添加团队")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    let _ = view.update(cx, |chat, cx| chat.restore_backup(backup.clone(), w, cx));
                    true
                })
        });
    }
    fn restore_backup(&self, backup: Arc<Backup>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.store.search_path() else {
            w.push_notification("找不到工作区数据库", cx);
            return;
        };
        let work = self
            .runtime
            .spawn_blocking(move || Workspace::open(&path)?.restore_team_backup(&backup));
        cx.spawn_in(w, async move |view, cx| {
            let result = work
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = view.update_in(cx, |chat, w, cx| {
                let note = match result {
                    Ok(result) => {
                        if let Err(e) = chat.sync_catalog(w, cx) {
                            w.push_notification(format!("团队已添加，刷新目录失败：{e}"), cx);
                            return;
                        }
                        let bots = result["bots"].as_array().into_iter().flatten();
                        if let Some(id) = bots
                            .filter(|b| b["hidden"] != true)
                            .find_map(|b| b["id"].as_str()?.parse().ok())
                        {
                            chat.select(chat.sidebar_thread(id), w, cx);
                        }
                        let mut note = "已从备份添加团队".to_owned();
                        for warning in result["warnings"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|w| w.as_str())
                        {
                            note.push('\n');
                            note.push_str(warning);
                        }
                        note
                    }
                    Err(e) => e,
                };
                w.push_notification(note, cx);
            });
        })
        .detach();
    }
}
