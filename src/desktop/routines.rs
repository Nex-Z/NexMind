use super::*;
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use gpui_component::Disableable;
use nexmind::routines::{CronPlan, IntervalPattern, RoutinePatch, Schedule, WindowHours};
use serde_json::Value;

pub(super) struct RoutinePage {
    db: Workspace,
    parent: WeakEntity<Chat>,
    records: Value,
    bots: Vec<(i64, String)>,
    channels: Vec<(i64, String)>,
    scope: Option<i64>,
    focus_routine: Option<i64>,
    open_webhook: Option<String>,
    retained_webhook_runs: Vec<i64>,
    list_view: bool,
    days: i64,
    day: chrono::NaiveDate,
    status: String,
}
fn automation_last_when(at: i64, today: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    let Some(time) = DateTime::from_timestamp_millis(at) else {
        return String::new();
    };
    let time = time.with_timezone(&Local);
    match (today - time.date_naive()).num_days() {
        ..=0 => format!("今天 {}", time.format("%H:%M")),
        1 => "昨天".into(),
        2..=6 => format!(
            "{} {}",
            ["周一", "周二", "周三", "周四", "周五", "周六", "周日"]
                [time.weekday().num_days_from_monday() as usize],
            time.format("%H:%M")
        ),
        _ => time.format("%-m月%-d日").to_string(),
    }
}

fn webhook_call_summary(call: &Value) -> String {
    let reason = call["reason"].as_str().unwrap_or_default();
    match call["outcome"].as_str() {
        Some("accepted") => "✓ 已收到",
        Some("captured") => "✓ 作为测试收到",
        Some("duplicate") => "✗ 已经收到过，因此已跳过",
        Some("ignored") => match call["eventName"].as_str().filter(|s| !s.is_empty()) {
            Some(kind) => return format!("✗ 已跳过：不接受「{kind}」"),
            None => "✗ 已跳过：没有说明是哪一类",
        },
        _ => match call["statusCode"].as_i64() {
            Some(401) => {
                let count = reason.split('(').find_map(|part| {
                    part.split_once(" requests)")
                        .and_then(|(count, _)| count.parse::<u64>().ok())
                });
                if let Some(n) = count.filter(|n| *n > 1) {
                    return format!("✗ 密钥错误（{n} 次）");
                }
                "✗ 密钥错误"
            }
            Some(409) => "✗ 已拒绝：它处于暂停状态",
            Some(410) => "✗ 已拒绝：它的机器人已被删除",
            Some(429) if reason.to_ascii_lowercase().contains("rate limit") => {
                "✗ 已拒绝：同一时间收到太多"
            }
            Some(429) => "✗ 已拒绝：等待处理的内容太多",
            Some(413) => "✗ 已拒绝：内容过大",
            Some(400) => "✗ 已拒绝：无法读取内容",
            _ => "✗ 已拒绝",
        },
    }
    .to_owned()
}

fn results_link(
    db: &Workspace,
    row: &Value,
    upcoming: bool,
) -> rusqlite::Result<Option<(Thread, String)>> {
    let selected = row["resultsThreadId"]
        .as_str()
        .or(row["sourceThreadId"].as_str());
    let target = match selected {
        Some(id) => Thread::from_wire(id),
        None if upcoming && row["target"] == "bot" => n(row, "botId")
            .map(|bot| db.main_thread_id(bot))
            .transpose()?
            .map(Thread::Bot),
        None => None,
    };
    match target {
        Some(thread) => Ok(db.visible_title(thread)?.map(|title| (thread, title))),
        None => Ok(None),
    }
}
pub(super) fn local_stamp(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|d| {
            d.with_timezone(&Local)
                .format(if ms.rem_euclid(1000) == 0 {
                    "%Y-%m-%d %H:%M:%S"
                } else {
                    "%Y-%m-%d %H:%M:%S%.3f"
                })
                .to_string()
        })
        .unwrap_or_default()
}
fn n(v: &Value, k: &str) -> Option<i64> {
    v[k].as_str()?.parse().ok()
}
fn entries<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v[key].as_array().into_iter().flatten()
}
fn cron_preset_label(expression: &str) -> Option<String> {
    let mut fields = expression.split_whitespace();
    let minute = fields.next()?.parse::<u8>().ok()?;
    let hour = fields.next()?.parse::<u8>().ok()?;
    let (day, month, weekday) = (fields.next()?, fields.next()?, fields.next()?);
    if fields.next().is_some() || hour >= 24 || minute >= 60 {
        return None;
    }
    let cadence = match (day, month, weekday) {
        ("*", "*", "*") => "每天".to_owned(),
        ("L", "*", "*") => "每月最后一天".to_owned(),
        (day, month, "*") => {
            let day = day.parse::<u8>().ok().filter(|v| (1..=31).contains(v))?;
            if month == "*" {
                format!("每月 {day} 日")
            } else {
                let month = month.parse::<u8>().ok().filter(|v| (1..=12).contains(v))?;
                format!("每年 {month} 月 {day} 日")
            }
        }
        ("*", "*", w) if w == "1-5" || w.eq_ignore_ascii_case("MON-FRI") => "每个工作日".to_owned(),
        ("*", "*", w) => {
            let (number, nth) = w.split_once('#').map_or((w, None), |(n, k)| (n, Some(k)));
            if number.len() != 1 {
                return None;
            }
            let number = number.parse::<usize>().ok().filter(|n| *n <= 7)?;
            let weekday = ["日", "一", "二", "三", "四", "五", "六"][number % 7];
            match nth {
                None => format!("每周{weekday}"),
                Some(n) => {
                    let ordinal = match n {
                        "1" => "第一",
                        "2" => "第二",
                        "3" => "第三",
                        "4" => "第四",
                        "5" => "第五",
                        "L" | "l" => "最后一",
                        _ => return None,
                    };
                    format!("每月{ordinal}个星期{weekday}")
                }
            }
        }
        _ => return None,
    };
    Some(format!("{cadence} {hour:02}:{minute:02}"))
}
fn schedule_label(s: &Value) -> Option<String> {
    let days = || {
        let names = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
        let days: Vec<_> = s["weekdays"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|day| names.get(day.as_u64()? as usize).copied())
            .collect();
        match days.as_slice() {
            [] => "每天".into(),
            ["周一", "周二", "周三", "周四", "周五"] => "工作日".into(),
            all if all.len() == 7 => "每天".into(),
            subset => subset.join("、"),
        }
    };
    match s["type"].as_str()? {
        "once" => Some(format!("一次 · {}", local_stamp(s["at"].as_i64()?))),
        "daily" => Some(format!("{} {}", days(), s["time"].as_str()?)),
        "cron" => {
            let expr = s["expression"].as_str()?;
            let label = cron_preset_label(expr).unwrap_or_else(|| format!("Cron {expr}"));
            Some(format!("{label} · {}", s["timeZone"].as_str()?))
        }
        "interval" => {
            let m = s["everyMinutes"].as_i64()?;
            let mut parts = vec![match (m / 60, m % 60) {
                (0, m) => format!("每 {m} 分钟"),
                (h, 0) => format!("每 {h} 小时"),
                (h, m) => format!("每 {h} 小时 {m} 分钟"),
            }];
            let weekdays = days();
            if weekdays != "每天" {
                parts.push(weekdays);
            }
            if let (Some(start), Some(end)) =
                (s["window"]["start"].as_str(), s["window"]["end"].as_str())
            {
                parts.push(format!("{start}–{end}"));
            }
            if let Some(end) = s["endsAt"]
                .as_i64()
                .and_then(DateTime::from_timestamp_millis)
            {
                parts.push(format!(
                    "截至 {}",
                    end.with_timezone(&Local).format("%Y-%m-%d")
                ));
            }
            Some(parts.join(" · "))
        }
        _ => None,
    }
}
fn run_duration(row: &Value) -> Option<String> {
    let elapsed = row["finishedAt"]
        .as_i64()?
        .checked_sub(row["startedAt"].as_i64()?)?;
    let millis = u64::try_from(elapsed).ok()?;
    let seconds = (millis + 500) / 1000;
    if seconds < 60 {
        return Some(format!("{seconds}s"));
    }
    let minutes = (seconds + 30) / 60;
    Some(match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} 分钟"),
        (h, 0) => format!("{h} 小时"),
        (h, m) => format!("{h} 小时 {m} 分钟"),
    })
}
fn run_status(row: &Value) -> &'static str {
    status_label(row["goalStatus"].as_str().or(row["status"].as_str()))
}
fn status_label(status: Option<&str>) -> &'static str {
    match status {
        Some("queued") => "排队中",
        Some("running") => "运行中",
        Some("waiting" | "needs-input") => "等待你回答",
        Some("blocked") => "目标受阻",
        Some("limit-reached") => "已达回合上限",
        Some("paused") => "已暂停",
        Some("stopped") => "已停止",
        Some("completed") => "已完成",
        Some("missed") => "已错过",
        Some("skipped") => "重叠跳过",
        Some("cancelled") => "已取消",
        _ => "失败",
    }
}
impl Chat {
    pub(super) fn execution_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let Thread::Bot(thread) = self.selected? else {
            return None;
        };
        let task = self.tasks.iter().find(|t| t.id == thread)?;
        let execution = task.execution.as_ref()?;
        if execution.solo_goal_status.is_some() || execution.destination == Some(thread) {
            return None;
        }
        let bot = task.bot;
        let routine = execution.routine;
        let target = execution
            .destination
            .filter(|id| self.tasks.iter().any(|t| t.id == *id));
        Some(
            h_flex()
                .gap_2()
                .px_3()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .child(format!("运行详细信息 · {}", execution.name)),
                )
                .when_some(target, |row, id| {
                    row.child(
                        Button::new("run-back-results")
                            .compact()
                            .ghost()
                            .label("返回结果对话")
                            .on_click(cx.listener(move |chat, _, w, cx| {
                                chat.select(Thread::Bot(id), w, cx)
                            })),
                    )
                })
                .child(
                    Button::new("run-open-logs")
                        .compact()
                        .ghost()
                        .label("运行记录")
                        .on_click(cx.listener(move |chat, _, w, cx| {
                            chat.open_routines(w, cx);
                            if let Some(page) = &chat.routine_page {
                                page.update(cx, |p, cx| {
                                    p.scope = Some(bot);
                                    p.focus_routine = routine;
                                    p.list_view = true;
                                    p.finish(Ok(()), cx);
                                });
                            }
                        })),
                ),
        )
    }
    pub(super) fn solo_goal_card(
        &self,
        view: WeakEntity<Self>,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        let Thread::Bot(thread) = self.selected? else {
            return None;
        };
        let task = self.tasks.iter().find(|t| t.id == thread)?;
        let execution = task.execution.as_ref()?;
        let status = execution.solo_goal_status.as_deref()?;
        let bot = task.bot;
        let (icon, color, label) = {
            use gpui_component::IconName;
            let theme = cx.theme();
            match status {
                "queued" | "running" => (Some(IconName::LoaderCircle), theme.link, "正在执行"),
                "completed" => (Some(IconName::CircleCheck), theme.success, "已完成"),
                "waiting" | "needs-input" => (Some(IconName::Info), theme.warning, "需要你的输入"),
                "blocked" => (Some(IconName::TriangleAlert), theme.warning, "受阻"),
                "paused" | "limit-reached" => (
                    Some(IconName::TriangleAlert),
                    theme.warning,
                    status_label(Some(status)),
                ),
                "cancelled" | "stopped" => (None, theme.muted_foreground, "已停止"),
                _ => (Some(IconName::CircleX), theme.danger, "失败"),
            }
        };
        Some(
            h_flex()
                .items_start()
                .gap_3()
                .max_w(px(680.))
                .w_full()
                .mt_2()
                .px(px(14.))
                .py_3()
                .rounded(px(16.))
                .bg(cx.theme().muted)
                .shadow_sm()
                .border_1()
                .border_color(if matches!(status, "stopped" | "cancelled") {
                    cx.theme().border.opacity(0.45)
                } else {
                    color.opacity(if matches!(status, "running" | "queued" | "completed") {
                        0.30
                    } else {
                        0.35
                    })
                })
                .child(
                    div()
                        .size(px(32.))
                        .mt(px(2.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(12.))
                        .bg(if cx.theme().mode.is_dark() {
                            rgb(0x1b1b1b)
                        } else {
                            rgb(0xe9e9e9)
                        })
                        .text_color(color)
                        .child(match icon {
                            Some(gpui_component::IconName::LoaderCircle) => {
                                gpui_component::spinner::Spinner::new()
                                    .icon(gpui_component::IconName::LoaderCircle)
                                    .with_size(px(16.))
                                    .color(color)
                                    .into_any_element()
                            }
                            Some(icon) => gpui_component::Icon::new(icon)
                                .size(px(16.))
                                .into_any_element(),
                            None => div()
                                .size(px(13.))
                                .border_2()
                                .rounded_sm()
                                .border_color(color)
                                .into_any_element(),
                        }),
                )
                .child(div().flex_1().min_w_0().text_xs().child({
                    let turns = execution.finished_goal_turns;
                    let progress = if matches!(status, "queued" | "running") {
                        let max = nexmind::goal_decision::MAX_TURNS;
                        format!("第 {} 个轮次，共 {max} 个", (turns + 1).min(max))
                    } else {
                        format!("{turns} 个轮次")
                    };
                    let owner = self
                        .bots
                        .iter()
                        .find(|(id, _)| *id == bot)
                        .map(|(_, name)| name.as_str())
                        .unwrap_or("");
                    let title = execution
                        .goal_title
                        .as_deref()
                        .filter(|title| !title.is_empty())
                        .unwrap_or(&execution.name);
                    v_flex()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_x_2()
                                .gap_y(px(2.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .max_w_full()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(title.to_owned()),
                                )
                                .child(div().flex_shrink_0().text_color(color).child(label)),
                        )
                        .when_some(
                            execution.goal_detail.as_ref().filter(|d| !d.is_empty()),
                            |card, detail| {
                                card.child(
                                    div()
                                        .mt_1()
                                        .text_size(px(13.))
                                        .line_height(px(18.))
                                        .max_h(px(36.))
                                        .overflow_hidden()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(detail.clone()),
                                )
                            },
                        )
                        .child(
                            div()
                                .mt_1()
                                .truncate()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{owner} · {progress}")),
                        )
                }))
                .when(
                    matches!(
                        execution.solo_goal_status.as_deref(),
                        Some("queued" | "running")
                    ),
                    |row| {
                        let run_id = execution.run_id;
                        row.child(
                            Button::new("stop-solo-goal")
                                .compact()
                                .label("停止")
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |chat, cx| {
                                        if let Err(err) = chat.store.cancel_routine_run(
                                            run_id,
                                            chrono::Utc::now().timestamp_millis(),
                                        ) {
                                            if !matches!(err, rusqlite::Error::QueryReturnedNoRows)
                                            {
                                                chat.error = err.to_string();
                                            }
                                        }
                                        let target = Thread::Bot(thread);
                                        if let Some(reply) = chat.pending.get(&target) {
                                            match chat.store.stop_requested(reply.run.id()) {
                                                Ok(true) => chat.stop_generation(target, cx),
                                                Ok(false) => {}
                                                Err(err) => chat.error = err.to_string(),
                                            }
                                        }
                                        match chat.store.direct_tasks() {
                                            Ok(tasks) => chat.tasks = tasks,
                                            Err(err) => chat.error = err.to_string(),
                                        }
                                        chat.refresh_waiting();
                                        chat.refresh_open_routines(cx);
                                        cx.notify();
                                    });
                                }),
                        )
                    },
                ),
        )
    }
    pub(super) fn refresh_open_routines(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = &self.routine_page
            && let Err(e) = page.update(cx, |p, cx| p.refresh(cx))
        {
            self.error = e.to_string();
        }
    }
    fn routine_page_entity(
        &self,
        cx: &mut Context<Self>,
    ) -> Result<Entity<RoutinePage>, Box<dyn std::error::Error>> {
        let parent = cx.weak_entity();
        let db = Workspace::open(&self.store.search_path().ok_or("无法打开工作区")?)?;
        let mut records = db.routines()?;
        records["webhooks"] = Value::Array(db.webhook_definitions()?);
        let bots = db.bots()?;
        let channels = db.channels()?;
        Ok(cx.new(|_| RoutinePage {
            db,
            parent,
            records,
            bots,
            channels,
            scope: None,
            focus_routine: None,
            open_webhook: None,
            retained_webhook_runs: Vec::new(),
            list_view: true,
            days: 7,
            day: Local::now().date_naive(),
            status: String::new(),
        }))
    }
    pub(super) fn card_destination(
        &mut self,
        thread: Thread,
        request: &str,
        edit: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !edit && !self.flush_memory(w, cx) {
            return;
        }
        let row = match self.store.routine_for_card(thread, request) {
            Ok(v) => v,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        match self.routine_page_entity(cx) {
            Ok(page) if edit => page.update(cx, |p, cx| p.form(Some(row), w, cx)),
            Ok(page) => {
                page.update(cx, |p, cx| {
                    p.focus_routine = n(&row, "id");
                    p.finish(Ok(()), cx);
                });
                self.leave_blank_chat();
                self.map_page = None;
                self.routine_page = Some(page);
                self.inbox.open = false;
                self.panel = None;
                cx.notify();
            }
            Err(e) => w.push_notification(e.to_string(), cx),
        }
    }
    pub(super) fn open_routines(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.routine_page.is_some() || !self.flush_memory(w, cx) {
            return;
        }
        let result = self.routine_page_entity(cx);
        match result {
            Ok(p) => {
                self.leave_blank_chat();
                self.map_page = None;
                self.routine_page = Some(p);
                self.inbox.open = false;
                self.panel = None;
            }
            Err(e) => w.push_notification(e.to_string(), cx),
        }
        cx.notify();
    }
}
impl RoutinePage {
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) -> rusqlite::Result<()> {
        let mut next = self.db.routines_for(self.focus_routine)?;
        next["webhooks"] = Value::Array(self.db.webhook_definitions()?);
        if let Some(id) = &self.open_webhook {
            let runs = self.db.webhook_panel_runs(
                id,
                &self.retained_webhook_runs,
                chrono::Utc::now().timestamp_millis(),
            )?;
            if self.records.get("hookRuns").is_none() {
                self.retained_webhook_runs = runs
                    .iter()
                    .filter(|r| {
                        r["seenAt"].is_null()
                            && matches!(r["status"].as_str(), Some("failed" | "missed"))
                    })
                    .filter_map(|r| n(r, "id"))
                    .collect();
            }
            next["hookRuns"] = Value::Array(runs);
            next["calls"] = Value::Array(self.db.recent_webhook_calls(id)?);
            if let Some((at, preview)) = self.db.last_webhook_sample(id)? {
                next["sample"] = serde_json::json!({"at":at,"preview":preview});
            }
        }
        let bots = self.db.bots()?;
        let channels = self.db.channels()?;
        if self.records != next || self.bots != bots || self.channels != channels {
            self.channels = channels;
            self.records = next;
            self.bots = bots;
            cx.notify();
        }
        Ok(())
    }
    fn finish(&mut self, r: rusqlite::Result<()>, cx: &mut Context<Self>) {
        self.status = match r.and_then(|()| self.refresh(cx)) {
            Ok(()) => String::new(),
            Err(e) => e.to_string(),
        };
        cx.notify();
    }
    fn open_run(&self, t: Thread, w: &mut Window, cx: &mut Context<Self>) {
        let _ = self.parent.update(cx, |c, cx| c.select(t, w, cx));
    }
    fn set_enabled(&mut self, id: i64, enabled: bool, cx: &mut Context<Self>) {
        let patch = RoutinePatch {
            enabled: Some(enabled),
            ..Default::default()
        };
        let result = self
            .db
            .save_routine(Some(id), patch, chrono::Utc::now().timestamp_millis());
        self.finish(result.map(|_| ()), cx);
    }
    fn webhook_calls(&mut self, id: &str, name: String, w: &mut Window, cx: &mut Context<Self>) {
        self.open_webhook = Some(id.to_owned());
        self.retained_webhook_runs.clear();
        self.records.as_object_mut().unwrap().remove("hookRuns");
        if let Err(error) = self.refresh(cx) {
            self.open_webhook = None;
            w.push_notification(error.to_string(), cx);
            return;
        }
        let page = cx.entity();
        let expanded = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
        let more = std::rc::Rc::new(std::cell::Cell::new(false));
        w.open_sheet(cx, move |sheet, _, cx| {
            let records = &page.read(cx).records;
            let closing = page.clone();
            let sheet = sheet.on_close(move |_, _, cx| {
                closing.update(cx, |p, _| {
                    p.open_webhook = None;
                })
            });
            let toggle = more.clone();
            let mut body = v_flex().w_full().min_w_0().gap_2().child(
                Button::new("webhook-more")
                    .ghost()
                    .compact()
                    .label("更多")
                    .selected(more.get())
                    .on_click(move |_, w, _| {
                        toggle.set(!toggle.get());
                        w.refresh();
                    }),
            );
            let today = Local::now().date_naive();
            if more.get() {
                if let (Some(at), Some(preview)) = (
                    records["sample"]["at"].as_i64(),
                    records["sample"]["preview"].as_str(),
                ) {
                    let units = preview.encode_utf16().take(1000).collect::<Vec<_>>();
                    body = body
                        .child(format!(
                            "最近收到的内容 · {}",
                            automation_last_when(at, today)
                        ))
                        .child(div().text_xs().child("它的指令可以使用这些字段。"))
                        .child(div().text_xs().child(String::from_utf16_lossy(&units)));
                }
                body = body.child("最近的调用");
                if entries(records, "calls").next().is_none() {
                    body = body.child("还没有收到任何内容。");
                }
                for call in entries(records, "calls") {
                    let Some(id) = call["id"].as_str() else {
                        continue;
                    };
                    let selected = expanded.borrow().as_deref() == Some(id);
                    let key = id.to_owned();
                    let summary = webhook_call_summary(call);
                    let stamp = automation_last_when(
                        call["receivedAt"].as_i64().unwrap_or_default(),
                        today,
                    );
                    let state = expanded.clone();
                    body = body.child(
                        Button::new(gpui::SharedString::from(format!("webhook-call-{id}")))
                            .ghost()
                            .compact()
                            .label(format!("{stamp} · {summary}"))
                            .on_click(move |_, w, _| {
                                *state.borrow_mut() = (!selected).then(|| key.clone());
                                w.refresh();
                            }),
                    );
                    if selected {
                        let preview = call["preview"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("没有可显示的内容。");
                        let units = preview.encode_utf16().take(240).collect::<Vec<_>>();
                        body = body.child(div().text_xs().child(String::from_utf16_lossy(&units)));
                    }
                }
            }
            body = body.child("最近运行");
            if entries(records, "hookRuns").next().is_none() {
                body = body.child("尚未执行。");
            }
            for run in entries(records, "hookRuns") {
                let Some(id) = n(run, "id") else { continue };
                let thread = run["threadId"].as_str().and_then(Thread::from_wire);
                let at = run["startedAt"]
                    .as_i64()
                    .or(run["scheduledFor"].as_i64())
                    .unwrap_or_default();
                let label = format!(
                    "{} · {}",
                    automation_last_when(at, today),
                    automation_run_summary(run)
                );
                let owner = page.clone();
                body = body.child(
                    Button::new(("webhook-run", id as usize))
                        .compact()
                        .ghost()
                        .w_full()
                        .min_w_0()
                        .child(div().w_full().min_w_0().truncate().child(label))
                        .disabled(thread.is_none())
                        .on_click(move |_, w, cx| {
                            if let Some(t) = thread {
                                w.close_sheet(cx);
                                owner.update(cx, |p, cx| {
                                    p.open_webhook = None;
                                    p.open_run(t, w, cx);
                                });
                            }
                        }),
                );
            }
            sheet.title(name.clone()).child(body)
        });
    }
    fn calendar_details(
        &self,
        id: i64,
        occurrence: Option<i64>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = cx.entity();
        let preview = std::cell::RefCell::new(None::<(Value, String)>);
        w.open_sheet(cx, move |sheet, _, cx| {
            let owner = page.read(cx);
            let Some(row) = entries(
                &owner.records,
                if occurrence.is_some() {
                    "routines"
                } else {
                    "runs"
                },
            )
            .find(|r| n(r, "id") == Some(id)) else {
                return sheet.title("运行记录");
            };
            let routine_id = if occurrence.is_some() {
                Some(id)
            } else {
                n(row, "routineId")
            };
            let definition = routine_id.and_then(|rid| {
                entries(&owner.records, "routines").find(|r| n(r, "id") == Some(rid))
            });
            let mut body = v_flex().gap_3();
            if let Some(at) = occurrence {
                body = body.child(local_stamp(at));
            } else {
                body = body.child(run_status(row)).child(local_stamp(
                    row["scheduledFor"].as_i64().unwrap_or_default(),
                ));
            }
            for field in ["output", "error", "attention"] {
                if let Some(text) = row[field].as_str().filter(|s| !s.is_empty()) {
                    body = body.child(text.to_owned());
                }
            }
            if row["status"] == "waiting" && row["attention"].as_str().is_none_or(str::is_empty) {
                body = body.child("这次运行正在等待。打开它的执行对话可以了解详情。");
            }
            let field = |label: &'static str, value: String| {
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    )
                    .child(div().text_sm().child(value))
            };
            let lead = n(row, "botId")
                .and_then(|id| owner.bots.iter().find(|b| b.0 == id))
                .map(|b| b.1.as_str())
                .unwrap_or("机器人不可用");
            let goal = row["target"] == "room-goal";
            body = body.child(field(
                if goal { "负责人" } else { "机器人" },
                lead.to_owned(),
            ));
            if goal && let Some(id) = n(row, "groupId") {
                let name = owner
                    .channels
                    .iter()
                    .find(|c| c.0 == id)
                    .map(|c| c.1.as_str())
                    .unwrap_or("频道不可用");
                body = body.child(field("频道", name.to_owned()));
            }
            if let Some(plan) = definition
                && let Some(label) = schedule_label(&plan["schedule"])
            {
                body = body.child(field("执行计划", label));
                let schedule = &plan["schedule"];
                if schedule["type"] == "cron" {
                    let mut cached = preview.borrow_mut();
                    if cached.as_ref().is_none_or(|(key, _)| key != schedule) {
                        let dates = schedule["expression"]
                            .as_str()
                            .zip(schedule["timeZone"].as_str())
                            .and_then(|(expr, zone)| CronPlan::parse(expr, zone).ok())
                            .and_then(|cron| {
                                cron.preview(chrono::Utc::now().timestamp_millis(), 3).ok()
                            })
                            .unwrap_or_default();
                        let lines = dates
                            .iter()
                            .map(|dt| dt.format("%Y-%m-%d %H:%M %Z").to_string())
                            .collect::<Vec<_>>()
                            .join("\n");
                        *cached = Some((schedule.clone(), lines));
                    }
                    if let Some((_, lines)) = cached.as_ref().filter(|(_, s)| !s.is_empty()) {
                        let title = if plan["enabled"] == false {
                            "恢复后预计运行"
                        } else {
                            "接下来三次运行"
                        };
                        body = body.child(field(title, lines.clone()));
                    }
                }
            }
            if let Some(prompt) = row["prompt"].as_str().filter(|s| !s.is_empty()) {
                body = body.child(field("任务指令", prompt.to_owned()));
            }
            if row["runOn"] == "maus" {
                body = body.child(field("执行位置", "本机".into()));
            }
            if !goal && (row["webhookId"].is_null() || row["resultsThreadId"].is_string()) {
                let link = results_link(&owner.db, row, occurrence.is_some());
                let explicit =
                    row["resultsThreadId"].is_string() || row["sourceThreadId"].is_string();
                let label = match &link {
                    Err(error) => error.to_string(),
                    Ok(Some((_, title))) if explicit => title.clone(),
                    Ok(None) if explicit => "一个已不存在的对话".into(),
                    _ => "机器人的主对话".into(),
                };
                body = body.child(field("将结果发布到", label));
                if let Ok(Some((thread, _))) = link {
                    let page = page.clone();
                    body = body.child(
                        Button::new("calendar-results-chat")
                            .label("打开结果对话")
                            .on_click(move |_, w, cx| {
                                page.update(cx, |p, cx| match p.db.visible_title(thread) {
                                    Ok(Some(_)) => {
                                        w.close_sheet(cx);
                                        p.open_run(thread, w, cx);
                                    }
                                    Ok(None) => w.push_notification("一个已不存在的对话", cx),
                                    Err(error) => w.push_notification(error.to_string(), cx),
                                });
                            }),
                    );
                }
            }
            if let Some(thread) = row["threadId"].as_str().and_then(Thread::from_wire) {
                let page = page.clone();
                body = body.child(Button::new("calendar-run-chat").label("查看会话").on_click(
                    move |_, w, cx| {
                        page.update(cx, |p, cx| {
                            match p
                                .db
                                .mark_routine_seen(id, chrono::Utc::now().timestamp_millis())
                            {
                                Ok(_) => {
                                    w.close_sheet(cx);
                                    p.open_run(thread, w, cx);
                                }
                                Err(e) => w.push_notification(e.to_string(), cx),
                            }
                        });
                    },
                ));
            }
            if let Some(plan) = definition {
                let page = page.clone();
                let plan = plan.clone();
                body = body.child(Button::new("calendar-edit-routine").label("编辑").on_click(
                    move |_, w, cx| {
                        w.close_sheet(cx);
                        page.update(cx, |p, cx| p.form(Some(plan.clone()), w, cx));
                    },
                ));
            }
            if let Some(routine) = routine_id {
                let mut recent: Vec<_> = entries(&owner.records, "runs")
                    .filter(|r| n(r, "routineId") == Some(routine))
                    .collect();
                recent.sort_by_key(|r| {
                    std::cmp::Reverse(
                        ["createdAt", "startedAt", "scheduledFor"]
                            .iter()
                            .find_map(|key| r[*key].as_i64().filter(|t| *t != 0))
                            .unwrap_or_default(),
                    )
                });
                let mut heading = h_flex().justify_between().child("最近运行");
                if entries(&owner.records, "routines").any(|r| n(r, "id") == Some(routine)) {
                    let page = page.clone();
                    let bot = n(row, "botId");
                    heading = heading.child(
                        Button::new("routine-all-runs")
                            .compact()
                            .ghost()
                            .label("全部运行")
                            .on_click(move |_, w, cx| {
                                page.update(cx, |p, cx| {
                                    p.focus_routine = Some(routine);
                                    p.scope = bot;
                                    p.list_view = true;
                                    p.finish(Ok(()), cx);
                                });
                                w.close_sheet(cx);
                            }),
                    );
                }
                body = body.child(heading);
                if recent.is_empty() {
                    body = body.child("尚未执行。");
                }
                for recent in recent.into_iter().take(3) {
                    let Some(other) = n(recent, "id") else {
                        continue;
                    };
                    let at = recent["startedAt"]
                        .as_i64()
                        .or(recent["scheduledFor"].as_i64())
                        .unwrap_or_default();
                    let stamp = DateTime::from_timestamp_millis(at)
                        .map(|d| {
                            d.with_timezone(&Local)
                                .format("%-m月%-d日 %H:%M")
                                .to_string()
                        })
                        .unwrap_or_default();
                    let mut label = format!("{stamp} · {}", run_status(recent));
                    if let Some(duration) = run_duration(recent) {
                        label.push_str(&format!(" · {duration}"));
                    }
                    let page = page.clone();
                    body = body.child(
                        Button::new(("recent-run", other as usize))
                            .compact()
                            .selected(occurrence.is_none() && other == id)
                            .label(label)
                            .on_click(move |_, w, cx| {
                                page.update(cx, |p, cx| p.calendar_details(other, None, w, cx));
                            }),
                    );
                }
            }
            let sheet = if let Some(plan) = definition
                && let Some(rid) = n(plan, "id")
            {
                let enable = plan["enabled"] != true;
                let page = page.clone();
                let runner = page.clone();
                sheet.footer(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("calendar-run-now")
                                .primary()
                                .label("立即运行")
                                .on_click(move |event, w, cx| {
                                    if event.click_count() > 1 {
                                        return;
                                    }
                                    runner.update(cx, |p, cx| {
                                        let result = p.db.run_routine(
                                            rid,
                                            chrono::Utc::now().timestamp_millis(),
                                        );
                                        let run = result.as_ref().ok().and_then(|row| n(row, "id"));
                                        p.finish(result.map(|_| ()), cx);
                                        if !p.status.is_empty() {
                                            w.push_notification(p.status.clone(), cx);
                                        } else if let Some(run) = run {
                                            p.calendar_details(run, None, w, cx);
                                        }
                                    });
                                }),
                        )
                        .child(
                            Button::new("calendar-toggle-enabled")
                                .label(if enable { "恢复" } else { "暂停" })
                                .on_click(move |_, w, cx| {
                                    page.update(cx, |p, cx| {
                                        p.set_enabled(rid, enable, cx);
                                        if !p.status.is_empty() {
                                            w.push_notification(p.status.clone(), cx);
                                        }
                                    });
                                }),
                        ),
                )
            } else {
                sheet
            };
            sheet
                .title(row["name"].as_str().unwrap_or("运行记录").to_owned())
                .child(body)
        });
    }
    fn calendar(&self, cx: &Context<Self>) -> Div {
        let mut week = h_flex().w_full().items_start().gap_1();
        for off in 0..self.days {
            let Some(date) = self.day.checked_add_days(chrono::Days::new(off as u64)) else {
                break;
            };
            let mut column = v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .p_2()
                .border_1()
                .border_color(cx.theme().border)
                .rounded_md()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(date.format("%m/%d").to_string()),
                );
            let midnight = (0..24)
                .find_map(|hour| {
                    Local
                        .from_local_datetime(&date.and_hms_opt(hour, 0, 0)?)
                        .earliest()
                })
                .map(|d| d.timestamp_millis());
            let Some(midnight) = midnight else {
                week = week.child(column);
                continue;
            };
            let mut events = Vec::new();
            for row in entries(&self.records, "routines")
                .filter(|r| self.scope.is_none() || n(r, "botId") == self.scope)
            {
                let Some(next) = row["nextRunAt"].as_i64() else {
                    continue;
                };
                let Ok(schedule) = serde_json::from_value::<Schedule>(row["schedule"].clone())
                else {
                    continue;
                };
                let mut at = if next >= midnight {
                    Some(next)
                } else {
                    schedule.next_after(midnight - 1).ok().flatten()
                };
                while let Some(ms) = at {
                    let Some(local) =
                        DateTime::from_timestamp_millis(ms).map(|v| v.with_timezone(&Local))
                    else {
                        break;
                    };
                    if local.date_naive() != date {
                        break;
                    }
                    events.push((local, "routine", row));
                    at = schedule.next_after(ms).ok().flatten().filter(|&t| t > ms);
                }
            }
            for row in entries(&self.records, "runs")
                .filter(|r| self.scope.is_none() || n(r, "botId") == self.scope)
            {
                if let Some(local) = row["scheduledFor"]
                    .as_i64()
                    .and_then(DateTime::from_timestamp_millis)
                    .map(|d| d.with_timezone(&Local))
                    && local.date_naive() == date
                {
                    events.push((local, "run", row));
                }
            }
            events.sort_by_key(|(at, _, _)| *at);
            let shown = if self.days == 1 {
                events.len()
            } else {
                events.len().min(4)
            };
            for (at, key, row) in events.iter().take(shown) {
                let title = format!(
                    "{} {}",
                    at.format("%H:%M"),
                    row["name"].as_str().unwrap_or("")
                );
                let mut item = Button::new(SharedString::from(format!(
                    "cal-{key}-{}-{}",
                    row["id"],
                    at.timestamp()
                )))
                .compact()
                .ghost()
                .justify_start()
                .label(title);
                if *key == "run"
                    && let Some(id) = n(row, "id")
                {
                    item = item.on_click(
                        cx.listener(move |p, _, w, cx| p.calendar_details(id, None, w, cx)),
                    );
                } else if *key == "routine"
                    && let Some(id) = n(row, "id")
                {
                    let occurrence = at.timestamp_millis();
                    item = item.on_click(cx.listener(move |p, _, w, cx| {
                        p.calendar_details(id, Some(occurrence), w, cx)
                    }));
                } else {
                    item = item.disabled(true);
                }
                column = column.child(item);
            }
            if events.len() > shown {
                column = column.child(
                    Button::new(("more-events", off as usize))
                        .compact()
                        .ghost()
                        .label(format!("另有 {} 项", events.len() - shown))
                        .on_click(cx.listener(move |p, _, _, cx| {
                            p.day = date;
                            p.days = 1;
                            cx.notify();
                        })),
                );
            }
            week = week.child(column);
        }
        week
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Frequency {
    Once,
    Interval,
    Daily,
    Cron,
}
struct RoutineForm {
    page: Entity<RoutinePage>,
    id: Option<i64>,
    paused_once_at: Option<i64>,
    bot: i64,
    bots: Vec<(i64, String)>,
    is_goal: bool,
    goal_room: Option<i64>,
    results: Option<String>,
    result_tasks: Vec<ResultGroup>,
    rooms: Vec<(i64, String, Vec<i64>)>,
    name: Entity<InputState>,
    prompt: Entity<InputState>,
    start: Entity<InputState>,
    every: Entity<InputState>,
    expression: Entity<InputState>,
    zone: Entity<InputState>,
    preview: Option<String>,
    preview_inputs: Vec<Subscription>,
    window_start: Entity<InputState>,
    window_end: Entity<InputState>,
    ends: Entity<InputState>,
    frequency: Frequency,
    time: Entity<InputState>,
    weekdays: [bool; 7],
}
struct ResultGroup {
    bot: i64,
    name: String,
    tasks: Vec<(String, String)>,
}

fn result_groups(db: &Workspace) -> rusqlite::Result<Vec<ResultGroup>> {
    let mut members = std::collections::BTreeMap::new();
    for task in db.direct_tasks()? {
        if !task.main && !task.routine && task.archived.is_none() {
            members
                .entry((task.bot, task.project))
                .or_insert_with(Vec::new)
                .push((
                    Thread::Bot(task.id).wire_id(),
                    task.display_title().to_owned(),
                ));
        }
    }
    let mut groups = Vec::new();
    for project in db.projects()? {
        if let Some(tasks) = members.remove(&(project.bot, Some(project.id))) {
            groups.push(ResultGroup {
                bot: project.bot,
                name: project.name,
                tasks,
            });
        }
    }
    for ((bot, _), tasks) in members {
        groups.push(ResultGroup {
            bot,
            name: "无文件夹".into(),
            tasks,
        });
    }
    Ok(groups)
}

impl RoutinePage {
    fn form(&self, old: Option<Value>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(bot) = old
            .as_ref()
            .and_then(|v| n(v, "botId"))
            .or(self.scope)
            .or_else(|| self.bots.first().map(|b| b.0))
        else {
            w.push_notification("先创建一个机器人", cx);
            return;
        };
        let bots = self.bots.clone();
        let parent = cx.entity();
        let old = old.unwrap_or_default();
        let goal_room = n(&old, "groupId").filter(|_| old["target"] == "room-goal");
        let rooms = match self.db.channels().and_then(|channels| {
            channels
                .into_iter()
                .map(|(id, name)| {
                    let mut members = self.db.channel(id)?.members;
                    members.retain(|id| bots.iter().any(|bot| bot.0 == *id));
                    Ok((id, name, members))
                })
                .collect::<rusqlite::Result<Vec<_>>>()
        }) {
            Ok(rooms) => rooms,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        let id = n(&old, "id");
        let s = &old["schedule"];
        let at = s["at"]
            .as_i64()
            .or(s["anchorAt"].as_i64())
            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis() + 3_600_000);
        let result_tasks = match result_groups(&self.db) {
            Ok(groups) => groups,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        let form = cx.new(|cx| RoutineForm {
            paused_once_at: paused_once_at(&old),
            results: old["resultsThreadId"].as_str().map(str::to_owned),
            result_tasks,
            page: parent,
            is_goal: old["target"] == "room-goal",
            goal_room,
            rooms,
            id,
            bot,
            bots,
            name: cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("例程名称")
                    .default_value(old["name"].as_str().unwrap_or("").to_owned())
            }),
            prompt: cx.new(|cx| {
                InputState::new(w, cx)
                    .auto_grow(3, 7)
                    .placeholder("告诉机器人要做什么")
                    .default_value(old["prompt"].as_str().unwrap_or("").to_owned())
            }),
            start: cx.new(|cx| InputState::new(w, cx).default_value(local_stamp(at))),
            every: cx.new(|cx| {
                InputState::new(w, cx)
                    .default_value(s["everyMinutes"].as_i64().unwrap_or(60).to_string())
            }),
            expression: cx.new(|cx| {
                InputState::new(w, cx).default_value(
                    s["expression"]
                        .as_str()
                        .unwrap_or("0 9 * * MON-FRI")
                        .to_owned(),
                )
            }),
            zone: cx.new(|cx| {
                InputState::new(w, cx)
                    .default_value(s["timeZone"].as_str().unwrap_or("UTC").to_owned())
            }),
            preview: None,
            preview_inputs: Vec::new(),
            window_start: cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("开始 HH:MM")
                    .default_value(s["window"]["start"].as_str().unwrap_or("").to_owned())
            }),
            window_end: cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("结束 HH:MM")
                    .default_value(s["window"]["end"].as_str().unwrap_or("").to_owned())
            }),
            ends: cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("年-月-日 时:分")
                    .default_value(s["endsAt"].as_i64().map(local_stamp).unwrap_or_default())
            }),
            frequency: match s["type"].as_str() {
                Some("interval") => Frequency::Interval,
                Some("daily") => Frequency::Daily,
                Some("cron") => Frequency::Cron,
                _ => Frequency::Once,
            },
            time: cx.new(|cx| {
                InputState::new(w, cx)
                    .default_value(s["time"].as_str().unwrap_or("09:00").to_owned())
            }),
            weekdays: std::array::from_fn(|d| {
                s["weekdays"]
                    .as_array()
                    .is_none_or(|days| days.iter().any(|v| v.as_u64() == Some(d as u64)))
            }),
        });
        form.update(cx, |f, cx| {
            for input in [&f.expression, &f.zone] {
                f.preview_inputs
                    .push(cx.subscribe(input, |form, _, ev: &InputEvent, cx| {
                        if matches!(ev, InputEvent::Change) && form.preview.take().is_some() {
                            cx.notify();
                        }
                    }));
            }
        });
        w.open_dialog(cx, move |d, _, _| {
            d.title(if id.is_some() {
                "编辑例程"
            } else {
                "新建例程"
            })
            .child(form.clone())
        });
    }
    fn remove(&self, id: i64, name: String, w: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        w.open_dialog(cx, move |d, _, _| {
            let view = view.clone();
            d.title("删除例程")
                .child(format!("删除“{name}”的计划？已有讨论和结果会保留。"))
                .confirm()
                .on_ok(move |_, _, cx| {
                    let _ = view.update(cx, |p, cx| {
                        let r = p.db.remove_routine(id);
                        p.finish(r, cx);
                    });
                    true
                })
        });
    }
}
fn parse_local(input: &str) -> Option<i64> {
    NaiveDateTime::parse_from_str(input.trim(), "%Y-%m-%d %H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(input.trim(), "%Y-%m-%d %H:%M"))
        .ok()
        .and_then(|d| Local.from_local_datetime(&d).single())
        .map(|v| v.timestamp_millis())
}
impl RoutineForm {
    fn save(&self, w: &mut Window, cx: &mut Context<Self>) {
        let days: Vec<_> = self
            .weekdays
            .iter()
            .enumerate()
            .filter_map(|(n, on)| on.then_some(n as i64))
            .collect();
        if matches!(self.frequency, Frequency::Daily | Frequency::Interval) && days.is_empty() {
            w.push_notification("请至少选择一天", cx);
            return;
        }
        let schedule = if self.frequency == Frequency::Cron {
            let Ok(plan) = CronPlan::parse(
                &self.expression.read(cx).value(),
                &self.zone.read(cx).value(),
            ) else {
                w.push_notification("请检查五字段 cron 表达式和 IANA 时区", cx);
                return;
            };
            Schedule::Cron(plan)
        } else if self.frequency == Frequency::Daily {
            Schedule::Daily {
                time: self.time.read(cx).value().trim().to_string(),
                weekdays: days,
            }
        } else {
            let input = self.start.read(cx).value();
            let Some(at) = parse_local(&input) else {
                w.push_notification("请输入有效且明确的本地日期和时间", cx);
                return;
            };
            if self.frequency == Frequency::Interval {
                let Ok(minutes) = self.every.read(cx).value().trim().parse() else {
                    w.push_notification("间隔应为 5 至 1440 分钟", cx);
                    return;
                };
                let start = self.window_start.read(cx).value();
                let end = self.window_end.read(cx).value();
                let window = match (start.trim(), end.trim()) {
                    ("", "") => None,
                    ("", _) | (_, "") => {
                        w.push_notification("请同时填写时段的起止时间", cx);
                        return;
                    }
                    (a, b) => Some(WindowHours {
                        start: a.into(),
                        end: b.into(),
                    }),
                };
                let limit = self.ends.read(cx).value();
                let ends_at = if limit.trim().is_empty() {
                    None
                } else if let Some(at) = parse_local(&limit) {
                    Some(at)
                } else {
                    w.push_notification("请输入有效且明确的本地结束日期和时间", cx);
                    return;
                };
                Schedule::Interval(IntervalPattern {
                    anchor_at: at,
                    every_minutes: minutes,
                    weekdays: Some((days.len() != 7).then_some(days)),
                    window: Some(window),
                    ends_at: Some(ends_at),
                })
            } else {
                Schedule::Once { at }
            }
        };
        let saved_at = chrono::Utc::now().timestamp_millis();
        let patch = RoutinePatch {
            enabled: self
                .paused_once_at
                .filter(|at| *at <= saved_at)
                .map(|_| true),
            name: Some(self.name.read(cx).value().to_string()),
            prompt: Some(self.prompt.read(cx).value().to_string()),
            bot_id: Some(self.bot.to_string()),
            target: Some(if self.is_goal { "room-goal" } else { "bot" }.into()),
            results_thread_id: Some(self.results.clone()),
            group_id: Some(self.goal_room.map(|id| id.to_string())),
            schedule: Some(schedule),
            ..Default::default()
        };
        let id = self.id;
        self.page
            .update(cx, |p, cx| match p.db.save_routine(id, patch, saved_at) {
                Ok(_) => {
                    p.finish(Ok(()), cx);
                    w.close_dialog(cx);
                }
                Err(_) => w.push_notification("请检查名称、指令、未来的开始时间及间隔", cx),
            });
    }
}
impl Render for RoutineForm {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.bot;
        let room = self.rooms.iter().find(|r| Some(r.0) == self.goal_room);
        let bots: Vec<_> = self
            .bots
            .iter()
            .filter(|b| room.is_none_or(|r| r.2.contains(&b.0)))
            .cloned()
            .collect();
        let label = room
            .map(|r| format!("频道目标 · {}", r.1))
            .unwrap_or_else(|| {
                if self.is_goal {
                    "一对一目标"
                } else {
                    "机器人任务"
                }
                .into()
            });
        let selected_room = self.goal_room;
        let selected_goal = self.is_goal;
        let mut targets = vec![
            (false, None, "机器人任务".to_owned(), selected),
            (true, None, "一对一目标".to_owned(), selected),
        ];
        for (id, name, members) in &self.rooms {
            if let Some(first) = members.first() {
                let lead = if members.contains(&selected) {
                    selected
                } else {
                    *first
                };
                targets.push((true, Some(*id), format!("频道目标 · {name}"), lead));
            }
        }
        let form = cx.weak_entity();
        let destination = Button::new("routine-target")
            .compact()
            .label(label)
            .dropdown_menu(move |mut menu, _, _| {
                for &(goal, room, ref name, lead) in &targets {
                    let form = form.clone();
                    menu = menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(goal == selected_goal && room == selected_room)
                            .on_click(move |_, _, cx| {
                                let _ = form.update(cx, |p, cx| {
                                    if goal || p.bot != lead {
                                        p.results = None;
                                    }
                                    p.is_goal = goal;
                                    p.goal_room = room;
                                    p.bot = lead;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        let view = cx.weak_entity();
        let who = bots
            .iter()
            .find(|v| v.0 == selected)
            .map(|v| v.1.clone())
            .unwrap_or_default();
        let bot = Button::new("routine-bot")
            .compact()
            .label(who.clone())
            .dropdown_menu(move |mut menu, _, _| {
                for (id, name) in &bots {
                    let id = *id;
                    let v = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(id == selected)
                            .on_click(move |_, _, cx| {
                                let _ = v.update(cx, |p, cx| {
                                    if p.bot != id {
                                        p.results = None;
                                    }
                                    p.bot = id;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        v_flex()
            .id("routine-form")
            .max_h(w.viewport_size().height * 0.70)
            .overflow_y_scroll()
            .gap_2()
            .child(Input::new(&self.name))
            .child(destination)
            .when(self.is_goal, |form| form.child("负责人"))
            .child(bot)
            .child(Input::new(&self.prompt))
            .when(!self.is_goal, |form| {
                let mut choices = vec![(None, "机器人的主对话".to_owned(), None)];
                for group in self.result_tasks.iter().filter(|group| group.bot == selected) {
                    for (index, (id, title)) in group.tasks.iter().enumerate() {
                        choices.push((Some(id.clone()), title.clone(), (index == 0).then(|| group.name.clone())));
                    }
                }
                let current = self.results.clone();
                let selected_title = choices.iter().find(|c| c.0 == current).map(|c| c.1.clone());
                let missing = selected_title.is_none();
                let unavailable = "对话无法使用，请选择其他对话";
                let title = selected_title.unwrap_or_else(|| unavailable.into());
                let view = cx.weak_entity();
                form.child("将结果发布到").child(Button::new("routine-results").compact().label(title)
                    .dropdown_menu(move |mut menu, _, _| {
                        for (id,name,heading) in &choices {
                            if let Some(heading) = heading { menu = menu.label(heading.clone()); }
                            let value = id.clone();
                            let view = view.clone();
                            menu = menu.item(PopupMenuItem::new(name.clone()).checked(*id == current)
                                .on_click(move |_, _, cx| { let _ = view.update(cx, |p,cx| { p.results = value.clone(); cx.notify(); }); }));
                            if id.is_none() && missing {
                                menu = menu.item(PopupMenuItem::new(unavailable).checked(true).disabled(true));
                            }
                        }
                        menu
                    })).child(div().text_xs().text_color(cx.theme().muted_foreground)
                        .child("每次运行都从新上下文开始。带日期的结果会发到所选对话，默认发到机器人的主对话。完整执行过程可在运行日志中查看。"))
            })
            .child({
                let mut group = h_flex().gap_1();
                for (kind, id, label) in [
                    (Frequency::Once, "routine-once", "一次"),
                    (Frequency::Interval, "routine-interval", "固定间隔"),
                    (Frequency::Daily, "routine-daily", "指定星期"),
                    (Frequency::Cron, "routine-cron", "Cron"),
                ] {
                    group = group.child(
                        Button::new(id)
                            .compact()
                            .label(label)
                            .selected(self.frequency == kind)
                            .on_click(cx.listener(move |p, _, _, cx| {
                                p.frequency = kind;
                                cx.notify();
                            })),
                    );
                }
                group
            })
            .when(
                matches!(self.frequency, Frequency::Once | Frequency::Interval),
                |v| {
                    v.child(div().text_xs().child("开始时间（本地时间）"))
                        .child(Input::new(&self.start))
                },
            )
            .when(
                matches!(self.frequency, Frequency::Daily | Frequency::Interval),
                |v| {
                    let mut days = h_flex().gap_1().flex_wrap();
                    for (i, label) in ["日", "一", "二", "三", "四", "五", "六"]
                        .into_iter()
                        .enumerate()
                    {
                        days = days.child(
                            Button::new(("routine-weekday", i))
                                .compact()
                                .label(label)
                                .selected(self.weekdays[i])
                                .on_click(cx.listener(move |p, _, _, cx| {
                                    p.weekdays[i] = !p.weekdays[i];
                                    cx.notify();
                                })),
                        );
                    }
                    v.child(days)
                },
            )
            .when(self.frequency == Frequency::Daily, |v| {
                v.child(div().text_xs().child("本地时间 HH:MM"))
                    .child(Input::new(&self.time))
            })
            .when(self.frequency == Frequency::Cron, |v| {
                let visible = self.preview.clone();
                v.child(div().text_xs().child("Cron 表达式（分 时 日 月 星期）"))
                    .child(Input::new(&self.expression))
                    .child(div().text_xs().child("IANA 时区"))
                    .child(Input::new(&self.zone))
                    .child(
                        Button::new("cron-preview")
                            .compact()
                            .label("预览下三次运行")
                            .on_click(cx.listener(move |p, _, _, cx| {
                                let dates = CronPlan::parse(
                                    &p.expression.read(cx).value(),
                                    &p.zone.read(cx).value(),
                                )
                                .and_then(|p| p.preview(chrono::Utc::now().timestamp_millis(), 3))
                                .unwrap_or_default();
                                let text = if dates.is_empty() {
                                    "请检查时区和表达式是否有未来的运行日期".into()
                                } else {
                                    dates
                                        .iter()
                                        .map(|d| d.format("%Y-%m-%d %H:%M %Z").to_string())
                                        .collect::<Vec<_>>()
                                        .join("\n")
                                };
                                p.preview = Some(text);
                                cx.notify();
                            })),
                    )
                    .when_some(visible, |v, text| v.child(div().text_xs().child(text)))
            })
            .when(self.frequency == Frequency::Interval, |v| {
                v.child(div().text_xs().child("间隔分钟数"))
                    .child(Input::new(&self.every))
                    .child(div().text_xs().child("每日运行时段（可留空）"))
                    .child(
                        h_flex()
                            .gap_1()
                            .child(Input::new(&self.window_start))
                            .child(Input::new(&self.window_end)),
                    )
                    .child(div().text_xs().child("停止运行时间（可留空）"))
                    .child(Input::new(&self.ends))
            })
            .child(
                Button::new("routine-save")
                    .primary()
                    .label("保存例程")
                    .on_click(cx.listener(|p, _, w, cx| p.save(w, cx))),
            )
    }
}
#[derive(PartialEq, Eq, Debug)]
enum ScheduleHealth {
    NeedsAttention(String),
    Working,
    Paused,
    Done,
}

impl ScheduleHealth {
    fn label(&self) -> &str {
        match self {
            Self::NeedsAttention(reason) => reason,
            Self::Working => "已启用",
            Self::Paused => "已暂停",
            Self::Done => "已结束",
        }
    }
    fn rank(&self) -> u8 {
        match self {
            Self::NeedsAttention(_) => 0,
            Self::Working => 1,
            Self::Paused => 2,
            Self::Done => 3,
        }
    }
}

fn paused_once_at(row: &Value) -> Option<i64> {
    let schedule = &row["schedule"];
    if row["enabled"] == false && schedule["type"] == "once" {
        schedule["at"].as_i64()
    } else {
        None
    }
}

fn owner_error(run: &Value) -> Option<&'static str> {
    static OWNER_ERRORS: std::sync::LazyLock<regex::RegexSet> = std::sync::LazyLock::new(|| {
        regex::RegexSet::new([
        r"(?i)sign(ed)?[ -]?(in|out)\b|log(ged)?[ -]?(in|out)\b|unauthori[sz]ed|\b401\b|not authenticated|authentication (failed|required)|(token|session|credential)s? (has |have )?expired|expired (token|session|credential)|invalid api key|reconnect",
        r"(?i)run limit|time limit|timed out|minute limit",
        r"(?i)credit|quota|billing|payment|insufficient|out of tokens|usage limit|rate.?limit|\b429\b|limit (reached|exceeded)|plan limit",
    ]).unwrap()
    });
    let errors = OWNER_ERRORS.matches(run["error"].as_str().unwrap_or_default());
    if errors.matched(0) {
        Some("需要你处理：重新登录")
    } else if errors.matched(1) || run["goalStatus"] == "limit-reached" {
        Some("需要你处理：运行超时")
    } else if errors.matched(2) {
        Some("需要你处理：检查用量限制")
    } else {
        None
    }
}

fn automation_run_summary(run: &Value) -> String {
    let first_line = |field: &str| {
        let line = run[field]
            .as_str()
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .find(|s| !s.is_empty())
            .unwrap_or_default();
        if line.encode_utf16().count() <= 110 {
            return line.to_owned();
        }
        let prefix = line.encode_utf16().take(109).collect::<Vec<_>>();
        format!("{}…", String::from_utf16_lossy(&prefix).trim_end())
    };
    let reason = first_line("error");
    let status = run["status"].as_str().unwrap_or_default();
    if run["partial"] == true
        && run["goalStatus"].is_null()
        && (status == "failed" || (status == "completed" && !reason.is_empty()))
    {
        return format!("! 部分完成：{reason}");
    }
    match status {
        "completed" if run["report"]["state"] == "quiet" => "✓ 没有新内容".into(),
        "completed" => {
            let output = first_line("output");
            format!(
                "✓ {}",
                if output.is_empty() {
                    "已完成"
                } else {
                    &output
                }
            )
        }
        "waiting"
            if run["target"] == "bot"
                && run["attention"] == "Waiting for work it handed on to finish" =>
        {
            "… 正在等待交给其他助手的工作完成".into()
        }
        "waiting" => "! 正在等待你的回答。".into(),
        "running" | "queued" => "… 正在运行".into(),
        "cancelled" if reason.is_empty() => "✗ 已停止".into(),
        "cancelled" => format!("✗ 已停止：{reason}"),
        _ => format!(
            "✗ {}",
            owner_error(run).unwrap_or(if reason.is_empty() {
                "未能完成"
            } else {
                &reason
            })
        ),
    }
}

fn schedule_health(row: &Value, runs: &[&Value], now: i64) -> ScheduleHealth {
    if row["enabled"] != true {
        return if paused_once_at(row).is_some_and(|at| at <= now) {
            ScheduleHealth::Done
        } else {
            ScheduleHealth::Paused
        };
    }
    let mut settled = runs.iter().copied().filter(|run| {
        !matches!(run["status"].as_str(), Some("queued" | "cancelled"))
            && !(run["skipped"].is_object() && run["skipped"]["told"] != true)
    });
    let awaiting = settled.clone().find(|run| {
        !(run["status"] == "waiting"
            && run["target"] == "bot"
            && run["attention"] == "Waiting for work it handed on to finish")
    });
    if awaiting.is_some_and(|run| run["status"] == "waiting") {
        return ScheduleHealth::NeedsAttention("需要你处理：等待回答".into());
    }
    let Some(latest) = settled.next() else {
        return ScheduleHealth::Working;
    };
    let problem = |run: &Value| matches!(run["status"].as_str(), Some("failed" | "missed"));
    if problem(latest) {
        if let Some(reason) = owner_error(latest) {
            return ScheduleHealth::NeedsAttention(reason.into());
        }
        let count = 1 + settled.take_while(|run| problem(run)).count();
        if count >= 2 {
            return ScheduleHealth::NeedsAttention(format!(
                "需要你处理：最近 {count} 次运行未完成"
            ));
        }
    }
    ScheduleHealth::Working
}

impl Render for RoutinePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let parent = self.parent.clone();
        let mut page = v_flex()
            .id("routine-body")
            .flex_1()
            .h_full()
            .min_w_0()
            .overflow_y_scroll()
            .p_4()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_lg().child("自动化"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("add-routine")
                                    .primary()
                                    .label("新建例程")
                                    .on_click(cx.listener(|p, _, w, cx| p.form(None, w, cx))),
                            )
                            .child(
                                Button::new("leave-routines")
                                    .ghost()
                                    .label("返回会话")
                                    .on_click(move |_, _, cx| {
                                        let _ = parent.update(cx, |c, cx| {
                                            c.routine_page = None;
                                            cx.notify();
                                        });
                                    }),
                            ),
                    ),
            );
        let mut toolbar = h_flex().gap_1().flex_wrap();
        for (key, label, dir) in [("prior", "‹", -1), ("today", "今天", 0), ("next", "›", 1)]
        {
            toolbar = toolbar.child(
                Button::new(key)
                    .compact()
                    .label(label)
                    .on_click(cx.listener(move |p, _, _, cx| {
                        if dir == 0 {
                            p.day = Local::now().date_naive();
                        } else if let Some(day) = p
                            .day
                            .checked_add_signed(chrono::Duration::days(dir * p.days))
                        {
                            p.day = day;
                        }
                        cx.notify();
                    })),
            );
        }
        toolbar = toolbar.child(
            div()
                .mx_2()
                .child(self.day.format("%Y 年 %m 月").to_string()),
        );
        let owners = entries(&self.records, "routines")
            .chain(entries(&self.records, "webhooks"))
            .filter_map(|row| n(row, "botId"))
            .filter(|bot| self.bots.iter().any(|b| b.0 == *bot))
            .collect::<Vec<_>>();
        let show_owner =
            !self.list_view || (owners.len() >= 9 && owners.iter().any(|bot| *bot != owners[0]));
        let scope = self.scope.filter(|_| show_owner);
        let view = cx.weak_entity();
        let mut options = vec![(None, "全部机器人".to_owned())];
        options.extend(self.bots.iter().map(|(id, name)| (Some(*id), name.clone())));
        let who = options
            .iter()
            .find(|o| o.0 == scope)
            .map(|o| o.1.clone())
            .unwrap_or_default();
        let owner_filter = Button::new("routine-owner-filter")
            .compact()
            .label(who.clone())
            .dropdown_menu(move |mut m, _, _| {
                for (id, name) in &options {
                    let v = view.clone();
                    let id = *id;
                    m = m.item(
                        PopupMenuItem::new(name.clone())
                            .checked(scope == id)
                            .on_click(move |_, _, cx| {
                                let _ = v.update(cx, |p, cx| {
                                    p.scope = id;
                                    cx.notify();
                                });
                            }),
                    );
                }
                m
            });
        if self.list_view {
            if show_owner {
                page = page.child(owner_filter);
            }
        } else {
            toolbar = toolbar.child(owner_filter);
        }
        for (days, label) in [(1, "天"), (3, "三天"), (7, "周")] {
            toolbar = toolbar.child(
                Button::new(("routine-days", days as usize))
                    .compact()
                    .label(label)
                    .selected(self.days == days)
                    .on_click(cx.listener(move |p, _, _, cx| {
                        p.days = days;
                        cx.notify();
                    })),
            );
        }
        let mut views = h_flex().gap_1();
        for (id, label, list) in [
            ("automation-list", "列表", true),
            ("automation-calendar", "日历", false),
        ] {
            views = views.child(
                Button::new(id)
                    .compact()
                    .label(label)
                    .selected(self.list_view == list)
                    .on_click(cx.listener(move |p, _, _, cx| {
                        p.list_view = list;
                        p.focus_routine = None;
                        p.finish(Ok(()), cx);
                    })),
            );
        }
        page = page.child(views);
        if !self.list_view && self.focus_routine.is_some() {
            toolbar = toolbar.child(
                Button::new("clear-routine-focus")
                    .compact()
                    .label("显示全部例程")
                    .on_click(cx.listener(|p, _, _, cx| {
                        p.focus_routine = None;
                        p.finish(Ok(()), cx);
                        cx.notify();
                    })),
            );
            page = page.child(toolbar);
        } else if !self.list_view {
            page = page.child(toolbar).child(self.calendar(cx));
        }
        let mut histories = std::collections::HashMap::<&str, Vec<&Value>>::new();
        for run in entries(&self.records, "runs") {
            if let Some(id) = run["webhookId"].as_str().or(run["routineId"].as_str()) {
                histories.entry(id).or_default().push(run);
            }
        }
        for history in histories.values_mut() {
            history.sort_by_key(|run| {
                std::cmp::Reverse(
                    ["startedAt", "scheduledFor", "createdAt"]
                        .iter()
                        .find_map(|key| run[*key].as_i64())
                        .unwrap_or_default(),
                )
            });
        }
        let now = chrono::Utc::now().timestamp_millis();
        let mut routines = entries(&self.records, "routines")
            .chain(entries(&self.records, "webhooks").filter(|v| {
                self.list_view
                    && self.focus_routine.is_none()
                    && self.bots.iter().any(|b| Some(b.0) == n(v, "botId"))
            }))
            .filter(|v| self.focus_routine.is_none() || n(v, "id") == self.focus_routine)
            .filter(|v| scope.is_none() || n(v, "botId") == scope)
            .map(|row| {
                let history = row["id"]
                    .as_str()
                    .and_then(|id| histories.get(id))
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                (row, schedule_health(row, history, now))
            })
            .collect::<Vec<_>>();
        if self.list_view {
            routines.sort_by(|(a, x), (b, y)| {
                x.rank()
                    .cmp(&y.rank())
                    .then_with(|| {
                        a["nextRunAt"]
                            .as_i64()
                            .unwrap_or(i64::MAX)
                            .cmp(&b["nextRunAt"].as_i64().unwrap_or(i64::MAX))
                    })
                    .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
            });
        }
        if routines.is_empty() && self.focus_routine.is_none() {
            page = page.child(
                v_flex()
                    .py_6()
                    .items_center()
                    .gap_2()
                    .child("还没有例程")
                    .child(
                        Button::new("first-routine")
                            .label("创建例程")
                            .on_click(cx.listener(|p, _, w, cx| p.form(None, w, cx))),
                    ),
            );
        }
        for (row, health) in routines {
            if row["endpointId"].is_string() {
                let Some(id) = row["id"].as_str() else {
                    continue;
                };
                let test_id = id.to_owned();
                let toggle_id = id.to_owned();
                let detail_id = id.to_owned();
                let name = row["name"].as_str().unwrap_or_default().to_owned();
                let enabled = row["enabled"] == true;
                page = page.child(h_flex().gap_2().border_b_1().border_color(cx.theme().border).py_2()
                    .child(v_flex().flex_1().child(Button::new(gpui::SharedString::from(format!("webhook-details-{id}")))
                        .compact().ghost().label(name.clone()).on_click(cx.listener(move |p,_,w,cx| {
                            p.webhook_calls(&detail_id,name.clone(),w,cx);
                        })))
                        .child(div().text_xs().child(format!("Webhook · {}",health.label()))))
                    .child(Button::new(gpui::SharedString::from(format!("test-webhook-{id}"))).compact().label("立即运行")
                        .on_click(cx.listener(move |p,_,w,cx| {
                            let payload = serde_json::json!({"event":"openmaus.test","message":"A test run from Automations"});
                            match p.db.test_webhook(&test_id,payload) {
                                Ok(Some(_)) => p.finish(Ok(()),cx),
                                Ok(None) => w.push_notification("Webhook 已删除",cx),
                                Err(e) => w.push_notification(e.to_string(),cx),
                            }
                        })))
                    .child(Button::new(gpui::SharedString::from(format!("toggle-webhook-{id}"))).compact().label(if enabled { "暂停" } else { "恢复" })
                        .on_click(cx.listener(move |p,_,w,cx| {
                            match p.db.update_webhook(&toggle_id,serde_json::json!({"enabled":!enabled})) {
                                Ok(Some(_)) => p.finish(Ok(()),cx),
                                Ok(None) => w.push_notification("Webhook 已删除",cx),
                                Err(e) => w.push_notification(e.to_string(),cx),
                            }
                        }))));
                continue;
            }
            let Some(id) = n(row, "id") else {
                continue;
            };
            let name = row["name"].as_str().unwrap_or_default().to_owned();
            let remove = name.clone();
            let edit = row.clone();
            let on = row["enabled"] == true;
            let next = row["nextRunAt"]
                .as_i64()
                .map(|at| format!("{} · {}", health.label(), local_stamp(at)))
                .unwrap_or_else(|| health.label().to_owned());
            page = page.child(
                h_flex()
                    .flex_wrap()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .py_2()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .child(name)
                            .child(div().text_xs().child(next)),
                    )
                    .child(
                        Button::new(("run-routine", id as usize))
                            .compact()
                            .label("立即运行")
                            .on_click(cx.listener(move |p, _, _, cx| {
                                let r =
                                    p.db.run_routine(id, chrono::Utc::now().timestamp_millis())
                                        .map(|_| ());
                                p.finish(r, cx);
                            })),
                    )
                    .when(!self.list_view || health != ScheduleHealth::Done, |row| {
                        row.child(
                            Button::new(("pause-routine", id as usize))
                                .compact()
                                .label(if on { "暂停" } else { "恢复" })
                                .on_click(cx.listener(move |p, _, _, cx| {
                                    p.set_enabled(id, !on, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new(("edit-routine", id as usize))
                            .compact()
                            .ghost()
                            .label("编辑")
                            .on_click(
                                cx.listener(move |p, _, w, cx| p.form(Some(edit.clone()), w, cx)),
                            ),
                    )
                    .child(
                        Button::new(("remove-routine", id as usize))
                            .compact()
                            .ghost()
                            .label("删除")
                            .on_click(
                                cx.listener(move |p, _, w, cx| p.remove(id, remove.clone(), w, cx)),
                            ),
                    ),
            );
        }
        if self.list_view && self.focus_routine.is_none() {
            return page.when(!self.status.is_empty(), |v| v.child(self.status.clone()));
        }
        let mut runs = entries(&self.records, "runs")
            .filter(|v| self.focus_routine.is_none() || n(v, "routineId") == self.focus_routine)
            .filter(|v| self.scope.is_none() || n(v, "botId") == self.scope)
            .peekable();
        if runs.peek().is_some() {
            let problems = entries(&self.records, "runs").any(|r| {
                matches!(r["status"].as_str(), Some("failed" | "missed")) && r["seenAt"].is_null()
            });
            page = page.child(h_flex().mt_3().justify_between().child("运行记录").when(
                problems,
                |v| {
                    v.child(
                        Button::new("see-routine-problems")
                            .compact()
                            .ghost()
                            .label("所有异常标为已读")
                            .on_click(cx.listener(|p, _, _, cx| {
                                let r = p
                                    .db
                                    .see_routine_problems(chrono::Utc::now().timestamp_millis())
                                    .map(|_| ());
                                p.finish(r, cx);
                            })),
                    )
                },
            ));
        }
        for row in runs {
            let Some(id) = n(row, "id") else {
                continue;
            };
            let thread = row["threadId"].as_str().and_then(Thread::from_wire);
            let status = run_status(row);
            let at = local_stamp(row["scheduledFor"].as_i64().unwrap_or_default());
            let count = row["skippedCount"].as_i64().unwrap_or(0);
            let label = if count > 0 {
                format!("{status} · {count} 次")
            } else {
                status.into()
            };
            page = page.child(
                h_flex()
                    .gap_2()
                    .py_1()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(format!(
                                "{} · {label}",
                                row["name"].as_str().unwrap_or_default()
                            ))
                            .child(div().text_xs().child(at))
                            .when_some(row["attention"].as_str(), |v, s| {
                                v.child(div().text_sm().child(nexmind::replies::excerpt(s, 160)))
                            })
                            .when_some(row["error"].as_str(), |v, reason| {
                                let reason = match reason {
                                    "The webhook was paused before this delivery started" => {
                                        "此投递开始前，Webhook 已暂停"
                                    }
                                    "The webhook was deleted before this delivery started" => {
                                        "此投递开始前，Webhook 已删除"
                                    }
                                    "The routine was paused before this run started" => {
                                        "此次运行开始前，例程已暂停"
                                    }
                                    "The routine was paused while this run waited for you" => {
                                        "等待你回答期间，例程已暂停"
                                    }
                                    "The routine was deleted while this run waited for you" => {
                                        "等待你回答期间，例程已删除"
                                    }
                                    other => other,
                                };
                                v.child(div().text_sm().child(reason.to_owned()))
                            })
                            .when_some(row["output"].as_str(), |v, s| {
                                v.child(div().truncate().child(nexmind::replies::excerpt(s, 160)))
                            }),
                    )
                    .when(
                        matches!(
                            row["status"].as_str(),
                            Some("queued" | "running" | "waiting")
                        ),
                        |v| {
                            v.child(
                                Button::new(("cancel-routine", id as usize))
                                    .compact()
                                    .label("取消运行")
                                    .on_click(cx.listener(move |p, _, _, cx| {
                                        let r =
                                            p.db.cancel_routine_run(
                                                id,
                                                chrono::Utc::now().timestamp_millis(),
                                            )
                                            .map(|_| ());
                                        p.finish(r, cx);
                                    })),
                            )
                        },
                    )
                    .when_some(thread, |v, t| {
                        v.child(
                            Button::new(("open-routine-run", id as usize))
                                .compact()
                                .label("查看会话")
                                .on_click(cx.listener(move |p, _, w, cx| {
                                    match p.db.mark_routine_seen(
                                        id,
                                        chrono::Utc::now().timestamp_millis(),
                                    ) {
                                        Ok(_) => p.open_run(t, w, cx),
                                        Err(e) => w.push_notification(e.to_string(), cx),
                                    }
                                })),
                        )
                    }),
            );
        }
        page.when(!self.status.is_empty(), |v| v.child(self.status.clone()))
    }
}

#[cfg(test)]
mod duration_tests {
    use super::run_duration;
    use serde_json::json;

    #[test]
    fn automation_run_summary_uses_report_and_attention() {
        for (run, expected) in [
            (
                json!({"status":"completed","report":{"state":"quiet"},"output":"NOTHING NEW"}),
                "✓ 没有新内容",
            ),
            (
                json!({"status":"completed","output":"\n  Hello  world\nDetails"}),
                "✓ Hello  world",
            ),
            (
                json!({"status":"failed","partial":true,"error":"step failed"}),
                "! 部分完成：step failed",
            ),
            (
                json!({"status":"waiting","target":"bot","attention":"Waiting for work it handed on to finish"}),
                "… 正在等待交给其他助手的工作完成",
            ),
            (json!({"status":"waiting"}), "! 正在等待你的回答。"),
            (
                json!({"status":"cancelled","error":"paused"}),
                "✗ 已停止：paused",
            ),
            (json!({"status":"failed"}), "✗ 未能完成"),
        ] {
            assert_eq!(super::automation_run_summary(&run), expected);
        }
    }

    #[test]
    fn webhook_call_reasons_distinguish_ignored_events_and_refusals() {
        for (call, expected) in [
            (
                json!({"outcome":"ignored","eventName":"desk.closed","statusCode":202}),
                "✗ 已跳过：不接受「desk.closed」",
            ),
            (json!({"outcome":"ignored"}), "✗ 已跳过：没有说明是哪一类"),
            (
                json!({"statusCode":401,"reason":"Wrong secret (12 requests)"}),
                "✗ 密钥错误（12 次）",
            ),
            (json!({"statusCode":401}), "✗ 密钥错误"),
            (
                json!({"statusCode":429,"reason":"Webhook rate limit exceeded"}),
                "✗ 已拒绝：同一时间收到太多",
            ),
            (
                json!({"statusCode":429,"reason":"pending run limit"}),
                "✗ 已拒绝：等待处理的内容太多",
            ),
            (json!({"statusCode":409}), "✗ 已拒绝：它处于暂停状态"),
            (json!({"statusCode":503}), "✗ 已拒绝"),
        ] {
            assert_eq!(super::webhook_call_summary(&call), expected);
        }
    }

    #[test]
    fn list_attention_tracks_settled_runs_and_recovery() {
        use super::{ScheduleHealth::*, schedule_health};
        let on = json!({"enabled":true});
        let bad = json!({"status":"failed"});
        let skipped = json!({"status":"missed","skipped":{"told":false}});
        let good = json!({"status":"completed"});
        let handoff = json!({"status":"waiting","target":"bot","attention":"Waiting for work it handed on to finish"});
        assert_eq!(schedule_health(&on, &[&bad, &skipped, &bad], 0).rank(), 0);
        assert_eq!(schedule_health(&on, &[&good, &bad, &bad], 0), Working);
        assert_eq!(schedule_health(&on, &[&handoff], 0), Working);
        assert_eq!(
            schedule_health(&on, &[&handoff, &json!({"status":"waiting"})], 0).rank(),
            0
        );
        assert_eq!(
            schedule_health(&on, &[&json!({"status":"failed","error":"HTTP 401"})], 0).label(),
            "需要你处理：重新登录"
        );
        let once = json!({"enabled":false,"schedule":{"type":"once","at":10}});
        assert_eq!(schedule_health(&once, &[&bad], 9), Paused);
        assert_eq!(schedule_health(&once, &[&bad], 10), Done);
    }

    #[test]
    fn destination_groups_follow_folder_order_then_unfiled() {
        use super::{Workspace, result_groups};
        let dir = tempfile::tempdir().unwrap();
        let mut db = Workspace::open(&dir.path().join("folders.sqlite")).unwrap();
        let bot = db.create_bot("Planner").unwrap();
        let first = db.save_project(bot, None, Some("Z"), None).unwrap();
        let second = db.save_project(bot, None, Some("A"), None).unwrap();
        db.save_project(bot, None, Some("Empty"), None).unwrap();
        db.create_project_task(bot, "One", false, Some(first))
            .unwrap();
        db.create_project_task(bot, "Two", false, Some(second))
            .unwrap();
        db.create_task(bot, "Three", false).unwrap();
        let groups = result_groups(&db).unwrap();
        let rows: Vec<_> = groups
            .iter()
            .map(|g| (g.name.as_str(), g.tasks[0].1.as_str()))
            .collect();
        assert_eq!(rows, [("Z", "One"), ("A", "Two"), ("无文件夹", "Three")]);
    }
    #[test]
    fn results_link_resolves_visible_destinations_and_upcoming_main() {
        use super::{Thread, Workspace, results_link};
        let dir = tempfile::tempdir().unwrap();
        let mut db = Workspace::open(&dir.path().join("links.sqlite")).unwrap();
        let bot = db.create_bot("Reader").unwrap();
        let task = db.create_task(bot, "Bulletins", false).unwrap();
        let mut row = json!({"target":"bot","botId":bot.to_string()});
        assert_eq!(
            results_link(&db, &row, true).unwrap().unwrap().0,
            Thread::Bot(bot)
        );
        db.set_main_thread(bot, Some(task)).unwrap();
        assert_eq!(
            results_link(&db, &row, true).unwrap().unwrap().0,
            Thread::Bot(task)
        );
        assert!(results_link(&db, &row, false).unwrap().is_none());
        row["sourceThreadId"] = json!(Thread::Bot(task).wire_id());
        assert_eq!(
            results_link(&db, &row, false).unwrap(),
            Some((Thread::Bot(task), "Bulletins".into()))
        );
        row["resultsThreadId"] = json!("task-99999");
        assert!(results_link(&db, &row, false).unwrap().is_none());
    }
    #[test]
    fn cron_label_recognizes_calendar_presets_and_keeps_custom_text() {
        for (expr, expected) in [
            ("5 8 L * *", "每月最后一天 08:05"),
            ("5 8 21 3 *", "每年 3 月 21 日 08:05"),
            ("5 8 * * 7#L", "每月最后一个星期日 08:05"),
            ("5 8 * * mon-fri", "每个工作日 08:05"),
            ("*/7 * * * *", "Cron */7 * * * *"),
        ] {
            let row = json!({"type":"cron","expression":expr,"timeZone":"UTC"});
            assert_eq!(
                super::schedule_label(&row),
                Some(format!("{expected} · UTC"))
            );
        }
    }

    #[test]
    fn schedule_shows_weekday_window_and_cron_zone() {
        let interval = json!({"type":"interval","everyMinutes":90,"weekdays":[1,2,3,4,5],"window":{"start":"22:00","end":"02:00"}});
        assert_eq!(
            super::schedule_label(&interval).as_deref(),
            Some("每 1 小时 30 分钟 · 工作日 · 22:00–02:00")
        );
        let cron = json!({"type":"cron","expression":"0 9 * * 1","timeZone":"Asia/Hong_Kong"});
        assert_eq!(
            super::schedule_label(&cron).as_deref(),
            Some("每周一 09:00 · Asia/Hong_Kong")
        );
    }

    #[test]
    fn recent_duration_uses_elapsed_time_and_reference_rounding() {
        for (elapsed, expected) in [
            (0, "0s"),
            (59_499, "59s"),
            (59_500, "1 分钟"),
            (3_600_000, "1 小时"),
            (3_660_000, "1 小时 1 分钟"),
        ] {
            let row = json!({"startedAt":1000,"finishedAt":1000+elapsed,"workedMs":1});
            assert_eq!(run_duration(&row).as_deref(), Some(expected));
        }
        assert!(run_duration(&json!({"startedAt":2,"finishedAt":1})).is_none());
        assert!(run_duration(&json!({"startedAt":1})).is_none());
    }
}
