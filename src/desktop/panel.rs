use super::*;
use gpui_component::{Disableable, Sizable, avatar::Avatar};
use unicode_segmentation::UnicodeSegmentation;

actions!(details, [DismissPanel, TogglePanel]);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HeroField {
    Name,
    Title,
    EmptyName,
}
pub(super) struct HeroEdit {
    bot: i64,
    field: HeroField,
    original: String,
    input: Entity<InputState>,
    _events: Subscription,
    _ime: Subscription,
    composing: bool,
    ime_key: Option<(u16, u32)>,
}

// On Windows the native IME can clear the marked range before GPUI dispatches
// the very same Escape or Enter. Match that physical input, including its timestamp.
#[cfg(windows)]
fn hero_ime_key() -> Option<(u16, u32)> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO, VK_ESCAPE, VK_RETURN,
    };
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if !GetLastInputInfo(&mut info).as_bool() {
            return None;
        }
        [VK_ESCAPE, VK_RETURN]
            .into_iter()
            .find(|k| GetAsyncKeyState(k.0 as i32) < 0)
            .map(|k| (k.0, info.dwTime))
    }
}
#[cfg(not(windows))]
fn hero_ime_key() -> Option<(u16, u32)> {
    None
}

impl HeroEdit {
    fn consumes_ime_key(&mut self, key: u16) -> bool {
        self.ime_key
            .take()
            .is_some_and(|event| event.0 == key && Some(event) == hero_ime_key())
    }
}

struct ResizeInstructions;

impl Render for ResizeInstructions {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

struct InstructionEdit {
    height: Pixels,
    input: Entity<InputState>,
    pending: Option<String>,
    timer: Option<Task<()>>,
    _events: Subscription,
}

pub(super) struct BotSettings {
    conversational: bool,
    approval: Option<String>,
    soul_review: Option<serde_json::Value>,
    instructions: Option<InstructionEdit>,
    bot: i64,
    job: Entity<InputState>,
    saved: String,
    _events: Subscription,
}

fn instruction_summary(value: &str) -> String {
    let line = value.trim().lines().next().unwrap_or("");
    let mut chars = line.chars().peekable();
    let mut result = String::new();
    let mut units = 0;
    while let Some(c) = chars.next() {
        units += c.len_utf16();
        if units > 200 {
            break;
        }
        result.push(c);
        if "。！？".contains(c)
            || (".!?".contains(c) && chars.peek().is_none_or(|next| next.is_whitespace()))
        {
            break;
        }
    }
    result.trim_end().to_owned()
}

pub(super) enum Detail {
    Bot(BotProfile),
    Markdown(Entity<composer_view::MarkdownPreview>),
    DefaultModel(i64, Option<String>),
    Memory(Entity<memory::MemoryPage>),
    MemoryUnavailable,
    Channel,
}

pub(super) fn engine_label<'a>(scope: Option<&str>, http: &'a str) -> &'a str {
    match scope {
        Some(nexmind::codex::SCOPE) => "Codex CLI",
        Some(nexmind::claude::SCOPE) => "Claude Code",
        Some(nexmind::grok::SCOPE) => "Grok Build CLI",
        Some(nexmind::opencode::SCOPE) => "OpenCode",
        Some(nexmind::copilot::SCOPE) => "GitHub Copilot",
        Some(nexmind::cursor::SCOPE) => "Cursor",
        _ => http,
    }
}

pub(super) fn identity(name: &str, size: f32, cx: &App) -> Avatar {
    Avatar::new()
        .name(name.to_owned())
        .with_size(px(size))
        .text_color(cx.theme().foreground)
}

impl Chat {
    pub(super) fn fresh_disabled(&self, thread: Thread) -> bool {
        self.is_busy(thread)
            || self.external_runs.contains_key(&thread)
            || self
                .history
                .messages
                .last()
                .is_none_or(|m| m.is_fresh_start())
    }

    pub(super) fn start_fresh(&mut self, id: i64, w: &mut Window, cx: &mut Context<Self>) {
        let thread = Thread::Bot(id);
        if self.selected != Some(thread) || self.fresh_disabled(thread) {
            return;
        }
        match self.store.start_fresh(self.task_owner(id), Some(id)) {
            Ok(_) => {
                self.refresh_preview(thread);
                self.select(thread, w, cx);
            }
            Err(e) => {
                w.push_notification(e.to_string(), cx);
            }
        }
    }

    pub(super) fn toggle_details(
        &mut self,
        thread: Thread,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel.is_some() {
            self.close_details(w, cx)
        } else {
            self.open_details(thread, w, cx);
        }
    }
    fn save_settings_job(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.bot_settings.as_mut() else {
            return;
        };
        let value = settings.job.read(cx).value().trim().to_owned();
        if value != settings.saved {
            let patch = nexmind::bot::ProfilePatch {
                title: Some(value),
                ..Default::default()
            };
            match self.store.patch_bot_profile(settings.bot, &patch) {
                Ok(profile) => {
                    settings.saved = profile.title.clone();
                    if matches!(self.selected,Some(Thread::Bot(id)) if self.store.direct_owner(id).ok()==Some(settings.bot))
                        && matches!(self.panel, Some(Detail::Bot(_)))
                    {
                        self.panel = Some(Detail::Bot(profile));
                    }
                }
                Err(e) => {
                    w.push_notification(e.to_string(), cx);
                }
            }
        }
        if settings.job.read(cx).value().as_ref() != settings.saved {
            settings.job.update(cx, |input, cx| {
                input.set_value(settings.saved.clone(), w, cx)
            });
        }
        cx.notify();
    }

    pub(super) fn flush_instructions(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(settings) = self.bot_settings.as_mut() else {
            return true;
        };
        let Some(edit) = settings.instructions.as_mut() else {
            return true;
        };
        let Some(value) = edit.pending.take() else {
            return true;
        };
        match self.store.patch_bot_profile(
            settings.bot,
            &nexmind::bot::ProfilePatch {
                soul: Some(value.clone()),
                ..Default::default()
            },
        ) {
            Ok(profile) => {
                if matches!(self.panel, Some(Detail::Bot(_))) {
                    self.panel = Some(Detail::Bot(profile));
                }
            }
            Err(e) => {
                edit.pending = Some(value);
                w.push_notification(e.to_string(), cx);
                return false;
            }
        }
        cx.notify();
        true
    }
    fn resolve_instruction_file(&mut self, apply: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.flush_instructions(w, cx) {
            return;
        }
        let Some(settings) = &mut self.bot_settings else {
            return;
        };
        let Some(review) = &settings.soul_review else {
            return;
        };
        let bot = settings.bot;
        match self.store.resolve_soul_file(
            bot,
            review["revision"].as_str(),
            review["fileText"].as_str(),
            apply,
        ) {
            Ok(_) => {
                settings.instructions = None;
                settings.soul_review = None;
                match self.store.bot_profile(bot) {
                    Ok(profile) => self.panel = Some(Detail::Bot(profile)),
                    Err(error) => {
                        w.push_notification(error.to_string(), cx);
                        return;
                    }
                }
                self.panel_focus.focus(w);
            }
            Err(error) => {
                w.push_notification(error.to_string(), cx);
                match self.store.soul_status(bot) {
                    Ok(status) => {
                        settings.soul_review = Some(status).filter(|s| s["drift"] == true);
                        if settings.soul_review.is_none() {
                            settings.instructions = None;
                            if let Ok(profile) = self.store.bot_profile(bot) {
                                self.panel = Some(Detail::Bot(profile));
                            }
                            self.panel_focus.focus(w);
                        }
                    }
                    Err(error) => {
                        settings.soul_review = None;
                        w.push_notification(error.to_string(), cx);
                    }
                }
            }
        }
        cx.notify();
    }
    fn edit_instructions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(settings), Some(Detail::Bot(profile))) = (&mut self.bot_settings, &self.panel)
        else {
            return;
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(format!(
                    "{} 应该如何工作？哪些事必须做，哪些事绝不能做？",
                    profile.name
                ))
                .multi_line(true)
                .soft_wrap(true)
                .default_value(profile.soul.clone())
        });
        let events = cx.subscribe_in(&input, w, |chat, input, event, w, cx| {
            let Some(edit) = chat
                .bot_settings
                .as_mut()
                .and_then(|s| s.instructions.as_mut())
                .filter(|e| e.input == *input)
            else {
                return;
            };
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value();
                if text.len() <= nexmind::soul::LIMIT {
                    edit.pending = Some(text.to_string());
                    edit.timer = Some(cx.spawn_in(w, async move |view, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(300))
                            .await;
                        let _ = view.update_in(cx, |view, w, cx| view.flush_instructions(w, cx));
                    }));
                }
                cx.notify();
            } else if matches!(event, InputEvent::Blur) {
                chat.flush_instructions(w, cx);
            }
        });
        if settings.soul_review.is_none() {
            input.focus_handle(cx).focus(w);
        }
        settings.instructions = Some(InstructionEdit {
            height: px(140.),
            input,
            pending: None,
            timer: None,
            _events: events,
        });
        cx.notify();
    }
    pub(super) fn leave_bot_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.flush_instructions(w, cx) {
            return false;
        }
        self.save_settings_job(w, cx);
        self.bot_settings = None;
        true
    }

    pub(super) fn refresh_settings_approval(
        &mut self,
        cx: &mut Context<Self>,
    ) -> rusqlite::Result<()> {
        if let Some(settings) = &mut self.bot_settings {
            let mode = self.store.bot_approval_preference(settings.bot)?;
            if settings.approval.as_ref() != Some(&mode) {
                settings.approval = Some(mode);
                cx.notify();
            }
        }
        Ok(())
    }
    fn open_bot_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.finish_hero(true, false, w, cx);
        if self.bot_settings.is_some() {
            return;
        }
        let (Some(Thread::Bot(thread)), Some(Detail::Bot(profile))) = (self.selected, &self.panel)
        else {
            return;
        };
        let bot = self.task_owner(thread);
        let saved = profile.title.clone();
        let job = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(saved.clone())
                .placeholder("它负责做什么")
                .validate(|s, _| s.encode_utf16().count() <= 200)
        });
        let events = cx.subscribe_in(&job, w, |chat, input, event, w, cx| {
            if !chat.bot_settings.as_ref().is_some_and(|s| s.job == *input) {
                return;
            }
            match event {
                InputEvent::Blur => chat.save_settings_job(w, cx),
                InputEvent::PressEnter { .. }
                    if input.update(cx, |i, cx| i.marked_text_range(w, cx).is_none()) =>
                {
                    chat.panel_focus.focus(w)
                }
                _ => {}
            }
        });
        let soul_review = match self.store.soul_status(bot) {
            Ok(status) => Some(status).filter(|s| s["drift"] == true),
            Err(error) => {
                w.push_notification(error.to_string(), cx);
                None
            }
        };
        let show_review = soul_review.is_some();
        let approval = match self.store.bot_approval_preference(bot) {
            Ok(mode) => Some(mode),
            Err(error) => {
                w.push_notification(error.to_string(), cx);
                None
            }
        };
        let conversational = match self.store.conversational_replies(bot) {
            Ok(value) => value,
            Err(error) => {
                w.push_notification(error.to_string(), cx);
                return;
            }
        };
        self.bot_settings = Some(BotSettings {
            conversational,
            approval,
            soul_review,
            instructions: None,
            bot,
            job,
            saved,
            _events: events,
        });
        self.profile = None;
        self.panel_focus.focus(w);
        if show_review {
            self.edit_instructions(w, cx);
        }
        cx.notify();
    }

    pub(super) fn open_details(
        &mut self,
        thread: Thread,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.flush_memory(window, cx) || !self.leave_bot_settings(window, cx) {
            return false;
        }
        self.inbox.open = false;
        let panel = match thread {
            Thread::Bot(id) => match self.store.bot_profile(self.task_owner(id)) {
                Ok(p) => Detail::Bot(p),
                Err(e) => {
                    self.error = e.to_string();
                    cx.notify();
                    return false;
                }
            },
            Thread::Channel(_) => Detail::Channel,
        };
        self.narrow_sidebar = false;
        self.panel = Some(panel);
        self.open_copilot_picker(cx);
        self.panel_focus.focus(window);
        cx.notify();
        true
    }

    pub(super) fn open_default_model(
        &mut self,
        owner: i64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let model = match self
            .store
            .model_scope(owner, &self.provider)
            .and_then(|scope| self.store.scoped_model(owner, scope))
        {
            Ok(model) => model,
            Err(error) => {
                w.push_notification(error.to_string(), cx);
                return;
            }
        };
        let prior_scope = self.panel_cli_scope();
        self.profile = None;
        self.panel = Some(Detail::DefaultModel(owner, model));
        let scope = self.panel_cli_scope();
        if prior_scope != scope {
            self.discovery_epoch = self.discovery_epoch.wrapping_add(1);
            self.discovering = false;
            self.provider_status.clear();
            self.models.clear();
        }
        self.model_search.update(cx, |s, cx| s.set_value("", w, cx));
        if scope == Some(nexmind::copilot::SCOPE) {
            self.open_copilot_picker(cx);
        } else if self.models.is_empty() {
            self.discover(cx);
        }
        self.panel_focus.focus(w);
        cx.notify();
    }

    pub(super) fn open_copilot_picker(&mut self, cx: &mut Context<Self>) {
        if self.panel_cli_scope() != Some(nexmind::copilot::SCOPE) {
            return;
        }
        match self.store.copilot_picker_entry() {
            Ok((saved, fresh)) => {
                if !saved.is_empty() {
                    self.models = saved;
                }
                if !fresh {
                    self.discover(cx);
                }
            }
            Err(error) => self.error = error.to_string(),
        }
    }

    pub(super) fn close_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flush_memory(window, cx) {
            return;
        }
        self.finish_hero(true, false, window, cx);
        if !self.leave_bot_settings(window, cx) {
            return;
        }
        let restore_file = matches!(self.panel, Some(Detail::Markdown(_)));
        let scope_before_close = self.panel_cli_scope();
        self.panel = None;
        if self.panel_cli_scope() != scope_before_close {
            self.discovery_epoch = self.discovery_epoch.wrapping_add(1);
            self.discovering = false;
            self.models.clear();
            self.provider_status.clear();
        }
        self.profile = None;
        if restore_file && let Some((_, _, _, focus)) = &self.file_opener {
            focus.focus(window);
        } else if let Some(blank) = &self.blank_chat {
            blank.input.focus_handle(cx).focus(window);
        } else {
            self.panel_opener.focus(window);
        }
        cx.notify();
    }

    pub(super) fn edit_details(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_hero(true, false, window, cx);
        match self.store.bot_profile(id) {
            Ok(data) => {
                let editor = ProfileEditor::new(data, window, cx);
                editor.name.focus_handle(cx).focus(window);
                self.profile = Some(editor);
            }
            Err(e) => self.error = e.to_string(),
        }
        cx.notify();
    }

    fn refresh_profile_name(
        &mut self,
        bot: i64,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, cached)) = self.bots.iter_mut().find(|(id, _)| *id == bot) else {
            return;
        };
        if cached == name {
            return;
        }
        *cached = name.to_owned();
        if let Some(blank) = self.blank_chat.as_ref().filter(|blank| blank.bot == bot) {
            blank.input.update(cx, |s, cx| {
                s.set_placeholder(format!("给 {name} 发消息"), w, cx)
            });
        }
        match self.store.direct_tasks() {
            Ok(tasks) => self.tasks = tasks,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
            }
        }
        if let Some(thread @ Thread::Bot(id)) = self.selected
            && self.task_owner(id) == bot
        {
            self.update_composer_recipient(thread, w, cx);
        }
    }

    pub(super) fn finish_hero(
        &mut self,
        save: bool,
        refocus: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.hero_edit.take() else {
            return;
        };
        let value = edit.input.read(cx).value().trim().to_owned();
        let visible = matches!(self.panel, Some(Detail::Bot(_)))
            && matches!(self.selected,Some(Thread::Bot(id)) if self.task_owner(id)==edit.bot);
        if save && value != edit.original && !(edit.field != HeroField::Title && value.is_empty()) {
            let mut patch = nexmind::bot::ProfilePatch::default();
            match edit.field {
                HeroField::Name | HeroField::EmptyName => patch.name = Some(value),
                HeroField::Title => patch.title = Some(value),
            }
            match self.store.patch_bot_profile(edit.bot, &patch) {
                Ok(profile) => {
                    self.refresh_profile_name(edit.bot, &profile.name, w, cx);
                    if visible {
                        self.panel = Some(Detail::Bot(profile));
                    }
                }
                Err(e) => {
                    w.push_notification(e.to_string(), cx);
                }
            }
        }
        if refocus
            && (visible
                || edit.field == HeroField::EmptyName
                    && self.blank_chat.as_ref().map_or_else(
                        || {
                            self.selected.is_some_and(
                                |t| matches!(t, Thread::Bot(id) if self.task_owner(id) == edit.bot),
                            )
                        },
                        |blank| blank.bot == edit.bot,
                    ))
        {
            if edit.field == HeroField::Title
                && matches!(&self.panel,Some(Detail::Bot(p)) if p.title.is_empty())
            {
                self.hero_focus[0].focus(w);
            } else {
                self.hero_focus[edit.field as usize].focus(w);
            }
        }
        cx.notify();
    }

    fn start_hero(&mut self, bot: i64, field: HeroField, w: &mut Window, cx: &mut Context<Self>) {
        self.finish_hero(true, false, w, cx);
        let original = if field == HeroField::EmptyName {
            let Ok(profile) = self.store.bot_profile(bot) else {
                return;
            };
            profile.name
        } else {
            let Some(Detail::Bot(profile)) = &self.panel else {
                return;
            };
            if field == HeroField::Title {
                profile.title.clone()
            } else {
                profile.name.clone()
            }
        };
        let limit = if field == HeroField::Title { 200 } else { 100 };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(original.clone())
                .validate(move |s, _| s.encode_utf16().count() <= limit)
        });
        let events = cx.subscribe_in(&input, w, |chat, input, ev, w, cx| {
            if chat
                .hero_edit
                .as_ref()
                .is_none_or(|edit| edit.input != *input)
            {
                return;
            }
            match ev {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => {
                    if chat
                        .hero_edit
                        .as_mut()
                        .is_some_and(|edit| edit.consumes_ime_key(13))
                    {
                        return;
                    }
                    if input.update(cx, |state, cx| state.marked_text_range(w, cx).is_none()) {
                        chat.finish_hero(true, true, w, cx);
                    }
                }
                InputEvent::Blur => chat.finish_hero(true, false, w, cx),
                _ => {}
            }
        });
        let ime = cx.observe_in(&input, w, |chat, input, w, cx| {
            let Some(edit) = chat.hero_edit.as_mut().filter(|edit| edit.input == input) else {
                return;
            };
            let marked = input.update(cx, |s, cx| s.marked_text_range(w, cx).is_some());
            if edit.composing && !marked {
                edit.ime_key = hero_ime_key();
            }
            if marked {
                edit.ime_key = None;
            }
            edit.composing = marked;
        });
        input.focus_handle(cx).focus(w);
        if field == HeroField::EmptyName {
            let focus = input.focus_handle(cx);
            w.on_next_frame(move |w, _| {
                w.on_next_frame(move |w, cx| {
                    if focus.is_focused(w) {
                        w.dispatch_action(Box::new(gpui_component::input::SelectAll), cx);
                    }
                });
            });
        }
        self.hero_edit = Some(HeroEdit {
            bot,
            field,
            original,
            input,
            _events: events,
            _ime: ime,
            composing: false,
            ime_key: None,
        });
        cx.notify();
    }

    pub(super) fn hero_field(
        &self,
        bot: i64,
        field: HeroField,
        value: String,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        if let Some(edit) = &self.hero_edit
            && edit.bot == bot
            && edit.field == field
        {
            let width = px(if field != HeroField::Title {
                220.
            } else {
                200.
            });
            let size = px(if field != HeroField::Title { 17. } else { 13. });
            let weight = if field != HeroField::Title {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            };
            let mut style = window.text_style();
            style.font_weight = weight;
            let text = edit.input.read(cx).value();
            let run = style.to_run(text.len());
            let line = window.text_system().shape_line(text, size, &[run], None);
            let inset = ((width - line.width) * 0.5).max(px(8.));
            return div()
                .key_context("HeroInput")
                .w(width)
                .when(field == HeroField::EmptyName, |editor| {
                    editor.on_mouse_down_out(cx.listener(|chat, _, w, cx| {
                        chat.finish_hero(true, false, w, cx);
                    }))
                })
                .on_action(cx.listener(|chat, _: &DismissPanel, w, cx| {
                    if chat
                        .hero_edit
                        .as_mut()
                        .is_some_and(|edit| edit.consumes_ime_key(27))
                    {
                        return;
                    }
                    if let Some(edit) = &chat.hero_edit
                        && edit.input.update(cx, |state, cx| {
                            if state.marked_text_range(w, cx).is_some() {
                                state.unmark_text(w, cx);
                                true
                            } else {
                                false
                            }
                        })
                    {
                        return;
                    }
                    chat.finish_hero(false, true, w, cx)
                }))
                .child(
                    Input::new(&edit.input)
                        .text_size(size)
                        .font_weight(weight)
                        .bg(if cx.theme().is_dark() {
                            rgb(0x1b1b1b)
                        } else {
                            rgb(0xe9e9e9)
                        })
                        .rounded(px(8.))
                        .pl(inset)
                        .pr(px(8.)),
                )
                .into_any_element();
        }
        div()
            .id(("hero-field", field as usize))
            .key_context("HeroField")
            .track_focus(&self.hero_focus[field as usize])
            .cursor_pointer()
            .rounded_md()
            .px_1()
            .text_size(px(if field != HeroField::Title { 17. } else { 13. }))
            .when(field != HeroField::Title, |e| {
                e.font_weight(FontWeight::MEDIUM).line_height(px(24.))
            })
            .when(field == HeroField::Title, |e| {
                e.text_color(cx.theme().muted_foreground)
            })
            .hover(|e| e.bg(cx.theme().muted))
            .focus(|e| e.bg(cx.theme().muted))
            .on_action(
                cx.listener(move |chat, _: &TogglePanel, w, cx| chat.start_hero(bot, field, w, cx)),
            )
            .on_click(cx.listener(move |chat, ev: &ClickEvent, w, cx| {
                if field != HeroField::EmptyName || ev.click_count() == 2 {
                    chat.start_hero(bot, field, w, cx)
                }
            }))
            .child(value)
            .into_any_element()
    }
    fn choose_engine(&mut self, target: i64, engine: Option<&str>, cx: &mut Context<Self>) {
        let result = (|| {
            self.store.select_local_cli(target, engine)?;
            let scope = self.store.model_scope(target, &self.provider)?;
            if let Some(Detail::DefaultModel(owner, model)) = &mut self.panel {
                *model = self.store.scoped_model(*owner, scope)?;
            }
            if let Some(blank) = self.blank_chat.as_mut().filter(|b| b.bot == target) {
                let next = self.store.local_cli_scope(target)?;
                if blank.bot_scope != next {
                    blank.model = None;
                }
                blank.bot_scope = next;
                blank.inherited_model = self.store.scoped_model(target, scope)?;
            }
            if let Some(Thread::Bot(id)) = self.selected {
                self.model = self
                    .store
                    .scoped_model(id, self.store.model_scope(id, &self.provider)?)?;
            }
            Ok::<(), rusqlite::Error>(())
        })();
        if let Err(e) = result {
            self.error = e.to_string();
        } else {
            self.models.clear();
            self.provider_status.clear();
            self.discovering = false;
            self.discovery_epoch = self.discovery_epoch.wrapping_add(1);
            self.discover(cx);
        }
        cx.notify();
    }
    fn detail_thread(&self) -> Option<Thread> {
        match &self.panel {
            Some(Detail::DefaultModel(owner, _)) => Some(Thread::Bot(*owner)),
            _ => self.selected,
        }
    }

    fn detail_controls(&self, cx: &Context<Self>) -> Div {
        let thread = self.detail_thread();
        let mut details = v_flex().gap_2().p_4();
        if let (Some(editor), Some(Thread::Bot(id))) = (&self.profile, self.selected) {
            let id = self.task_owner(id);
            details = details
                .child("编辑资料")
                .child("名称")
                .child(Input::new(&editor.name))
                .child("职位")
                .child(Input::new(&editor.title))
                .child("简介")
                .child(Input::new(&editor.description))
                .child("长期指令")
                .child(Input::new(&editor.soul))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("profile-save")
                                .label("保存")
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    if let Some(editor) = &this.profile {
                                        let patch =
                                            editor.values(cx).changes(Some(&editor.original));
                                        match this.store.patch_bot_profile(id, &patch) {
                                            Ok(profile) => {
                                                this.refresh_profile_name(id, &profile.name, w, cx);
                                                this.panel = Some(panel::Detail::Bot(profile));
                                                this.profile = None;
                                                this.error.clear();
                                            }
                                            Err(e) => this.error = e.to_string(),
                                        }
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            Button::new("profile-cancel")
                                .label("取消")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.profile = None;
                                    this.error.clear();
                                    cx.notify();
                                })),
                        ),
                );
        } else if let Some(Thread::Bot(id)) = thread {
            let (target, chosen, heading) = match &self.panel {
                Some(Detail::DefaultModel(owner, default)) => (*owner, default, "机器人默认模型"),
                _ => (id, &self.model, "模型"),
            };
            let cli = self.panel_cli_scope();
            let codex = cli == Some(nexmind::codex::SCOPE);
            let claude = cli == Some(nexmind::claude::SCOPE);
            let copilot = cli == Some(nexmind::copilot::SCOPE);
            let cursor = cli == Some(nexmind::cursor::SCOPE);
            let opencode = cli == Some(nexmind::opencode::SCOPE);
            let grok = cli == Some(nexmind::grok::SCOPE);
            let http_label = self.provider.label();
            let engine = engine_label(cli, http_label);
            let scope = cli.unwrap_or_else(|| self.provider.scope()).to_owned();
            details = details.child("机器人引擎").child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("engine-http")
                            .label(http_label)
                            .selected(cli.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_engine(target, None, cx)
                            })),
                    )
                    .child(
                        Button::new("engine-claude")
                            .label("Claude Code")
                            .selected(claude)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_engine(target, Some(nexmind::claude::SCOPE), cx)
                            })),
                    )
                    .child(
                        Button::new("engine-opencode")
                            .label("OpenCode")
                            .selected(opencode)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_engine(target, Some(nexmind::opencode::SCOPE), cx)
                            })),
                    )
                    .child(
                        Button::new("engine-copilot")
                            .label("GitHub Copilot")
                            .selected(copilot)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_engine(target, Some(nexmind::copilot::SCOPE), cx)
                            })),
                    )
                    .child(
                        Button::new("engine-cursor")
                            .label("Cursor")
                            .selected(cursor)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_engine(target, Some(nexmind::cursor::SCOPE), cx)
                            })),
                    )
                    .child(
                        Button::new("engine-grok")
                            .label("Grok Build CLI")
                            .selected(grok)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_engine(target, Some(nexmind::grok::SCOPE), cx)
                            })),
                    )
                    .child(
                        Button::new("engine-codex")
                            .label("Codex CLI")
                            .selected(codex)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_engine(target, Some(nexmind::codex::SCOPE), cx)
                            })),
                    ),
            );
            if codex {
                details = details
                    .child("本机 Codex 路径")
                    .child(Input::new(&self.codex_path))
                    .child(Button::new("probe-codex").label("检测并保存路径").on_click(
                        cx.listener(|this, _, window, cx| {
                            let entered = this.codex_path.read(cx).value().to_string();
                            match nexmind::codex::executable(&entered) {
                                Ok(path) => {
                                    let path = path.to_string_lossy().to_string();
                                    match this.store.set_codex_path(&path) {
                                        Ok(()) => {
                                            this.codex_path.update(cx, |input, cx| {
                                                input.set_value(path, window, cx)
                                            });
                                            this.discovery_epoch =
                                                this.discovery_epoch.wrapping_add(1);
                                            this.discovering = false;
                                            this.discover(cx);
                                        }
                                        Err(e) => this.provider_status = e.to_string(),
                                    }
                                }
                                Err(e) => this.provider_status = e,
                            }
                            cx.notify();
                        }),
                    ));
            }
            details = details
                .child(heading)
                .child(
                    chosen
                        .as_ref()
                        .map(|id| {
                            self.models
                                .iter()
                                .find(|(key, _)| key == id)
                                .map(|(_, label)| label)
                                .unwrap_or(id)
                                .clone()
                        })
                        .unwrap_or_else(|| "尚未选择模型".into()),
                )
                .child(
                    Button::new("local-models")
                        .label(format!("查看 {engine} 模型"))
                        .on_click(cx.listener(|this, _, _, cx| this.discover(cx))),
                )
                .child(self.provider_status.clone());
            let mut choices = v_flex()
                .id("model-options")
                .max_h(px(350.))
                .overflow_y_scroll()
                .gap_1();
            let query = self.model_search.read(cx).value().trim().to_lowercase();
            let mut matched = false;
            for (i, (name, label)) in self.models.iter().enumerate().filter(|(_, (id, label))| {
                id.to_lowercase().contains(&query) || label.to_lowercase().contains(&query)
            }) {
                matched = true;
                let model = name.clone();
                let scope = scope.clone();
                choices = choices.child(
                    Button::new(("model", i))
                        .label(label.clone())
                        .selected(chosen.as_ref() == Some(name))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match this.store.set_scoped_model(target, &scope, &model) {
                                Ok(()) => {
                                    if let Some(Detail::DefaultModel(_, chosen)) = &mut this.panel {
                                        *chosen = Some(model.clone());
                                    }
                                    if let Some(blank) =
                                        this.blank_chat.as_mut().filter(|b| b.bot == target)
                                    {
                                        blank.inherited_model = Some(model.clone());
                                    }
                                    if let Some(Thread::Bot(selected)) = this.selected {
                                        match this
                                            .store
                                            .model_scope(selected, &this.provider)
                                            .and_then(|s| this.store.scoped_model(selected, s))
                                        {
                                            Ok(current) => this.model = current,
                                            Err(e) => this.error = e.to_string(),
                                        }
                                    }
                                }
                                Err(e) => this.error = e.to_string(),
                            }
                            cx.notify();
                        })),
                );
            }
            if !self.models.is_empty() {
                details = details.child(Input::new(&self.model_search));
                details = if matched {
                    details.child(choices)
                } else {
                    details.child("没有匹配的模型")
                };
            }
        }
        if let Some(Thread::Channel(id)) = thread {
            return self.room_controls(id, details, cx);
        }
        details
    }
    fn room_controls(&self, id: i64, mut details: Div, cx: &Context<Self>) -> Div {
        details = details
            .child("频道设置")
            .child(
                h_flex()
                    .justify_between()
                    .child("回复等待时间")
                    .child(self.limit_menu(id, cx)),
            )
            .child("共享指令")
            .child(Input::new(&self.instructions))
            .child("工作目录")
            .child(Input::new(&self.folder))
            .child("成员");
        for (member, name) in &self.bots {
            let member = *member;
            let label = if self.members.contains(&member) {
                format!("✓ {name}")
            } else {
                name.clone()
            };
            details = details.child(
                Button::new(("member", member as usize))
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.members.contains(&member) {
                            this.members.retain(|m| *m != member)
                        } else {
                            this.members.push(member);
                        }
                        cx.notify();
                    })),
            );
        }
        let visible_members: Vec<_> = self
            .members
            .iter()
            .copied()
            .filter(|id| self.bots.iter().any(|b| b.0 == *id))
            .collect();
        let policy = self.policy.normalize(&visible_members);
        let fallback = match policy {
            Policy::Auto(lead) => lead,
            Policy::Member(id) => Some(id),
            _ => visible_members.first().copied(),
        };
        let mut options = vec![
            (Policy::Auto(fallback), "自动".to_owned()),
            (Policy::Everyone, "所有成员".into()),
            (Policy::Mentions, "仅点名时".into()),
        ];
        for member in &self.members {
            if let Some((_, name)) = self.bots.iter().find(|(bot, _)| bot == member) {
                options.push((Policy::Member(*member), name.clone()));
            }
        }
        details = details.child("默认响应者");
        for (i, (choice, name)) in options.into_iter().enumerate() {
            let effective = if policy == Policy::First {
                visible_members
                    .first()
                    .copied()
                    .map(Policy::Member)
                    .unwrap_or(Policy::Mentions)
            } else {
                policy
            };
            let label = if choice == effective {
                format!("✓ {name}")
            } else {
                name
            };
            details = details.child(Button::new(("responder", i)).label(label).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.policy = choice;
                    cx.notify();
                }),
            ));
        }
        let mut turns = h_flex().gap_1();
        for n in 1..=5u8 {
            let label = if self.turns == n {
                format!("✓{n}")
            } else {
                n.to_string()
            };
            turns = turns.child(
                Button::new(("turns", usize::from(n)))
                    .compact()
                    .w(px(34.))
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match this.store.set_turns_per_member(id, n) {
                            Ok(()) => this.turns = n,
                            Err(e) => this.error = e.to_string(),
                        }
                        cx.notify();
                    })),
            );
        }
        details = details.child("每位成员回复轮数").child(turns);
        details = details.child(Button::new("save-context").label("保存设置").on_click(
            cx.listener(move |this, _, _, cx| {
                let instructions = this.instructions.read(cx).value();
                let folder = this.folder.read(cx).value();
                this.error = match this.store.update_channel(
                    id,
                    &instructions,
                    &folder,
                    &this.members,
                    this.policy,
                ) {
                    Ok(()) => {
                        if let Some(feed) = &mut this.feed {
                            feed.members.clone_from(&this.members);
                        }
                        if let Some(ids) = this.held.get_mut(&id) {
                            ids.retain(|bot| this.members.contains(bot));
                        }
                        String::new()
                    }
                    Err(e) => e.to_string(),
                };
                cx.notify();
            }),
        ));
        details
    }
    fn detail_content(
        &self,
        title: String,
        bot_panel: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let thread = self.detail_thread();
        let title = match &self.panel {
            Some(Detail::DefaultModel(owner, _)) => self
                .bots
                .iter()
                .find(|(id, _)| id == owner)
                .map(|(_, name)| name.clone())
                .unwrap_or_else(|| "机器人默认模型".into()),
            _ => title,
        };
        let mut body = v_flex()
            .w_full()
            .items_center()
            .gap_2()
            .pt(if bot_panel { px(14.) } else { px(16.) })
            .child(self.thread_identity(thread, &title, 64., window, cx))
            .child(
                if let (Some(Detail::Bot(profile)), Some(Thread::Bot(thread))) =
                    (&self.panel, self.selected)
                {
                    self.hero_field(
                        self.task_owner(thread),
                        HeroField::Name,
                        profile.name.clone(),
                        window,
                        cx,
                    )
                } else {
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title)
                        .into_any_element()
                },
            );
        if let (Some(Detail::Bot(data)), Some(Thread::Bot(thread))) = (&self.panel, self.selected) {
            let id = self.task_owner(thread);
            if !data.title.is_empty() {
                body = body.child(self.hero_field(
                    id,
                    HeroField::Title,
                    data.title.clone(),
                    window,
                    cx,
                ));
            }
            if !data.description.is_empty() {
                body = body.child(div().px_4().text_sm().child(data.description.clone()));
            }
            if self.profile.is_none() {
                body = body
                    .child(
                        Button::new("edit-details")
                            .compact()
                            .ghost()
                            .label("编辑资料")
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.edit_details(id, w, cx)),
                            ),
                    )
                    .child(
                        Button::new("voice-options")
                            .compact()
                            .ghost()
                            .label("朗读声音…")
                            .on_click(
                                cx.listener(move |chat, _, w, cx| chat.choose_voice(id, w, cx)),
                            ),
                    )
                    .child(
                        Button::new("open-memory-page")
                            .compact()
                            .ghost()
                            .label("机器人记忆")
                            .on_click(cx.listener(move |c, _, w, cx| c.open_memory(id, w, cx))),
                    )
                    .child(
                        Button::new("details-find")
                            .compact()
                            .ghost()
                            .label("在会话中查找")
                            .on_click(cx.listener(|chat, _, w, cx| {
                                chat.close_details(w, cx);
                                chat.open_find(w, cx);
                            })),
                    )
                    .child(
                        Button::new("details-start-fresh")
                            .compact()
                            .ghost()
                            .label("开始新的上下文")
                            .disabled(self.fresh_disabled(Thread::Bot(thread)))
                            .on_click(
                                cx.listener(move |chat, _, w, cx| chat.start_fresh(thread, w, cx)),
                            ),
                    )
                    .when_some(
                        self.tasks
                            .iter()
                            .find(|t| t.id == thread && t.can_set_main()),
                        |body, task| {
                            body.child(
                                Button::new("details-set-main")
                                    .compact()
                                    .ghost()
                                    .label("设为主会话")
                                    .disabled(task.main)
                                    .on_click(cx.listener(move |chat, _, w, cx| {
                                        chat.choose_main_thread(id, thread, w, cx)
                                    })),
                            )
                        },
                    )
                    .child(
                        Button::new("bot-skills")
                            .compact()
                            .ghost()
                            .label("技能与工具权限")
                            .on_click(
                                cx.listener(move |c, _, w, cx| c.open_plugins(Some(id), w, cx)),
                            ),
                    )
                    .child(
                        Button::new("edit-thread-notes")
                            .compact()
                            .ghost()
                            .label("会话笔记")
                            .on_click(
                                cx.listener(move |c, _, w, cx| c.edit_thread_notes(thread, w, cx)),
                            ),
                    )
                    .child(
                        Button::new("bot-memory-settings")
                            .compact()
                            .ghost()
                            .label("记忆设置…")
                            .on_click(cx.listener(move |chat, _, w, cx| {
                                let Some(path) = chat.store.search_path() else {
                                    w.push_notification("找不到数据库", cx);
                                    return;
                                };
                                let store = match Workspace::open(&path) {
                                    Ok(store) => std::rc::Rc::new(store),
                                    Err(e) => {
                                        w.push_notification(e.to_string(), cx);
                                        return;
                                    }
                                };
                                let tidying = std::rc::Rc::new(std::cell::Cell::new(false));
                                let connection = chat.connection.clone();
                                let provider = chat.provider_ready.then(|| chat.provider.clone());
                                let runtime = chat.runtime.clone();
                                let catalog = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
                                if chat.advanced_sidebar && chat.provider_ready
                                    && chat.provider.supports_memory_model()
                                    && store.local_cli_scope(id).is_ok_and(|scope| scope.is_none()) {
                                    let fetch = chat.runtime.spawn(nexmind::ollama::discover(chat.provider.clone()));
                                    let catalog = catalog.clone();
                                    w.spawn(cx, async move |cx| {
                                        let result = fetch.await.map_err(|e| e.to_string()).and_then(|r| r);
                                        let _ = cx.update(|w,cx| {
                                            match result {
                                                Ok(models) => *catalog.borrow_mut() = models,
                                                Err(e) => { w.push_notification(e,cx); }
                                            }
                                            w.refresh();
                                        });
                                    }).detach();
                                }
                                let files = chat.memory_page(id, true, w, cx).map_err(|e| e.to_string());
                                chat.memory_settings_editor = files.as_ref().ok().map(Entity::downgrade);
                                let view = cx.weak_entity();
                                w.open_dialog(cx, move |dialog, _, _| {
                                    let enabled = store.memory_enabled(id);
                                    let busy = store.memory_busy(id);
                                    let editor = files.as_ref().ok().cloned();
                                    let view = view.clone();
                                    let dialog = dialog.title("记忆设置").on_close(move |_, w, cx| {
                                        if let Some(page) = &editor && !page.update(cx, |p,cx| p.finish_editing(w,cx)) {
                                            let _ = view.update(cx, |chat,cx| {
                                                chat.panel = Some(Detail::Memory(page.clone()));
                                                cx.notify();
                                            });
                                        }
                                    });
                                    match (enabled, busy) {
                                        (Ok(enabled), Ok(busy)) => {
                                            let memory = store.clone();
                                            let page = files.as_ref().ok().cloned();
                                            dialog.child(
                                                gpui_component::checkbox::Checkbox::new(
                                                    "enable-bot-memory",
                                                )
                                                .label("启用记忆")
                                                .checked(enabled)
                                                .disabled(busy)
                                                .on_click(move |value, w, cx| {
                                                    if let Some(page) = &page && !page.update(cx, |p,cx| p.finish_editing(w,cx)) {
                                                        return;
                                                    }
                                                    if let Err(e) =
                                                        memory.set_memory_enabled(id, *value)
                                                    {
                                                        w.push_notification(e.to_string(), cx);
                                                    }
                                                    if let Some(page) = &page && let Err(e) = page.update(cx, |p,cx| p.sync_status(w,cx)) {
                                                        w.push_notification(e.to_string(),cx);
                                                    }
                                                    w.refresh();
                                                }),
                                            ).when(busy, |dialog| dialog.child(
                                                div().text_sm().child("请先停止这个机器人的本轮，再修改这项设置。")
                                            )).when(enabled, |dialog| {
                                                let upkeep = match store.memory_upkeep_preference(id) {
                                                    Ok(value) => value,
                                                    Err(e) => return dialog.child(e.to_string()),
                                                };
                                                let settings = store.clone();
                                                dialog.child(
                                                    h_flex().justify_between().child("记忆维护").child(
                                                        gpui_component::switch::Switch::new("bot-memory-upkeep")
                                                            .checked(upkeep)
                                                            .on_click(move |value, w, cx| {
                                                                if let Err(e) = settings.set_memory_upkeep(id, *value) {
                                                                    w.push_notification(e.to_string(), cx);
                                                                }
                                                                w.refresh();
                                                            })
                                                    )
                                                ).when(upkeep, |dialog| {
                                                    let dialog = dialog.when(store.advanced_mode().unwrap_or(false), |dialog| {
                                                        let selection = match store.memory_upkeep_status(id) {
                                                            Ok(status) => status["memoryModel"].clone(),
                                                            Err(e) => return dialog.child(e.to_string()),
                                                        };
                                                        if selection.is_null() { return dialog; }
                                                        let current = selection["model"].as_str().map(str::to_owned);
                                                        let store = store.clone();
                                                        let catalog = catalog.clone();
                                                        let connection = connection.clone();
                                                        dialog.child(h_flex().justify_between().child("维护模型").child(
                                                            Button::new("memory-model-picker").compact().label(current.clone().unwrap_or_else(|| "自动".into()))
                                                            .dropdown_menu(move |mut menu, _, _| {
                                                                let models = catalog.borrow();
                                                                let saved = current.as_ref().filter(|model| !models.contains(model));
                                                                for value in std::iter::once(None).chain(saved.into_iter().map(Some)).chain(models.iter().map(Some)) {
                                                                    let selected = value.cloned();
                                                                    let store = store.clone();
                                                                    let connection = connection.clone();
                                                                    menu = menu.item(PopupMenuItem::new(selected.clone().unwrap_or_else(|| "自动".into()))
                                                                        .checked(selected == current)
                                                                        .on_click(move |_,w,cx| {
                                                                            if let Err(e) = store.patch_memory_model(id, selected.as_deref(), connection.as_ref()) { w.push_notification(e.to_string(),cx); }
                                                                            w.refresh();
                                                                        }));
                                                                }
                                                                menu
                                                            })
                                                        )).when(selection["last"]["state"] == "fallback", |dialog| {
                                                            dialog.child(format!("{} 不可用。最近一次记忆维护请求使用了 {}。",
                                                                selection["model"].as_str().unwrap_or_default(),selection["last"]["used"].as_str().unwrap_or_default()))
                                                        }).when(selection["last"]["state"] == "failed", |dialog| {
                                                            let reason = match selection["last"]["reason"].as_str() {
                                                                Some("authentication") => "OpenRouter 拒绝了 API Key。",
                                                                Some("credits") => "OpenRouter 连接额度不足。",
                                                                Some("forbidden") => "当前连接没有该模型的访问权限。",
                                                                Some("rateLimit") => "OpenRouter 已限制请求频率。",
                                                                Some("timeout") => "请求超时。",
                                                                Some("unavailable") => "所选模型不可用。",
                                                                _ => "请求未能完成。",
                                                            };
                                                            dialog.child(format!("最近一次记忆维护：{reason}"))
                                                        })
                                                    });
                                                    let active = tidying.clone();
                                                    let path = path.clone();
                                                    let provider = provider.clone();
                                                    let runtime = runtime.clone();
                                                    let connection = connection.clone();
                                                    let dialog = dialog.child(Button::new("memory-tidy-now")
                                                        .compact().label(if active.get() {"正在整理…"} else {"立即整理"})
                                                        .disabled(active.get()).on_click(move |_, w, cx| {
                                                            if active.replace(true) { return; }
                                                            let active = active.clone();
                                                            let path = path.clone();
                                                            let provider = provider.clone();
                                                            let runtime = runtime.clone();
                                                            let connection = connection.clone();
                                                            let job = cx.background_executor().spawn(async move {
                                                                let db = Workspace::open(&path).map_err(|e| e.to_string())?;
                                                                let current = db.model_connection().map_err(|e| e.to_string())?;
                                                                match provider {
                                                                    Some(p) if current == connection => db.tidy_with_http_model(id,p,runtime),
                                                                    _ => db.tidy_memory(id),
                                                                }.map_err(|e| e.to_string())
                                                            });
                                                            w.refresh();
                                                            w.spawn(cx, async move |cx| {
                                                                let result = job.await;
                                                                active.set(false);
                                                                let _ = cx.update(|w,cx| {
                                                                    if let Err(e) = result { w.push_notification(e,cx); }
                                                                    w.refresh();
                                                                });
                                                            }).detach();
                                                        }));
                                                    match store.memory_upkeep_status(id) {
                                                        Ok(status) if status["lastTidy"].is_object() => {
                                                            let last = &status["lastTidy"];
                                                            let mut summary=format!("上次整理：归档 {} 条过期笔记，移除 {} 条重复笔记",last["expired"],last["duplicates"]);
                                                            if last["contradictionsChecked"] == true {
                                                                summary.push_str(&format!("，标记 {} 条已被更新的事实",last["superseded"]));
                                                            }
                                                            if let Some(deferred) = last["topicsDeferred"].as_u64().filter(|n| *n > 0) {
                                                                summary.push_str(&format!("，{} 个主题延后检查", deferred));
                                                            }
                                                            dialog.child(div().text_sm().child(summary))
                                                        }
                                                        Err(e) => dialog.child(e.to_string()),
                                                        _ => dialog,
                                                    }
                                                })
                                            }).when(enabled, |dialog| {
                                                match &files {
                                                    Ok(page) => dialog.child(v_flex().h(px(320.)).child(page.clone())),
                                                    Err(message) => dialog.child(message.clone()),
                                                }
                                            })
                                        }
                                        (Err(e), _) | (_, Err(e)) => dialog.child(e.to_string()),
                                    }
                                });
                            })),
                    );
            }
        }
        v_flex()
            .id("details-scroll")
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(body)
            .child(self.detail_controls(cx))
            .when(!self.error.is_empty(), |s| {
                s.child(
                    div()
                        .px_4()
                        .text_color(cx.theme().danger)
                        .child(self.error.clone()),
                )
            })
    }
    pub(super) fn detail_pane(
        &self,
        title: String,
        narrow: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        if let Some(Detail::Markdown(view)) = &self.panel {
            return v_flex()
                .w((window.viewport_size().width * 0.4).min(px(680.)))
                .h_full()
                .min_h_0()
                .px_3()
                .py_2()
                .border_l_1()
                .border_color(cx.theme().border)
                .key_context("Details")
                .track_focus(&self.panel_focus)
                .on_action(cx.listener(|chat, _: &DismissPanel, w, cx| chat.close_details(w, cx)))
                .child(
                    h_flex()
                        .justify_between()
                        .child(view.read(cx).name.clone())
                        .child(
                            Button::new("close-file-pane")
                                .ghost()
                                .compact()
                                .icon(gpui_component::IconName::Close)
                                .tooltip("关闭预览")
                                .on_click(cx.listener(|chat, _, w, cx| chat.close_details(w, cx))),
                        ),
                )
                .child(view.clone());
        }
        let bot_panel = matches!(self.panel, Some(Detail::Bot(_)));
        let share = self.selected.filter(|_| bot_panel).map(|thread| {
            let view = cx.weak_entity();
            let title = title.clone();
            let empty = self.history.messages.is_empty();
            let ink = cx.theme().foreground;
            let glyph = canvas(|_,_,_| (), move |bounds,_,w,_| {
                let at = |x:f32,y:f32| point(bounds.origin.x+px(x),bounds.origin.y+px(y));
                let mut path=PathBuilder::stroke(px(1.3));
                path.move_to(at(8.,10.)); path.line_to(at(8.,1.5));
                path.move_to(at(5.2,4.4)); path.line_to(at(8.,1.5)); path.line_to(at(10.8,4.4));
                path.move_to(at(2.5,8.));path.line_to(at(2.5,13.));path.curve_to(at(4.,14.5),at(2.5,14.5));
                path.line_to(at(12.,14.5));path.curve_to(at(13.5,13.),at(13.5,14.5));path.line_to(at(13.5,8.));
                if let Ok(path)=path.build(){w.paint_path(path,ink);}
            }).size(px(16.));
            Button::new("details-share").ghost().compact().rounded_full()
                .w(px(34.)).h(px(34.)).border_1().border_color(cx.theme().border)
                .p_0().child(glyph).tooltip("共享")
                .dropdown_menu(move |menu, _, _| {
                    let requester = view.clone();
                    let menu = menu.min_w(px(236.)).item(PopupMenuItem::new("Share as template").icon(gpui_component::IconName::LayoutDashboard).on_click(move |_, w, cx| {
                        let _ = requester.update(cx, |chat, cx| {
                            if chat.selected != Some(thread) { return; }
                            if !chat.thread_engine_ready(thread) {
                                w.push_notification("请先在工作区的模型连接中恢复凭据", cx);
                                return;
                            }
                            if chat.model.is_none() {
                                w.push_notification("请先在详情中选择模型，再分享为模板", cx);
                                chat.discover(cx);
                                return;
                            }
                            let prompt = "Create a public template of yourself that I can share with somebody else";
                            match chat.store.enqueue_text(thread, prompt, None, &[]) {
                                Ok(_) => {
                                    chat.close_details(w, cx);
                                    chat.refresh_waiting();
                                    chat.schedule_waiting(thread, cx);
                                    cx.notify();
                                }
                                Err(e) => { w.push_notification(e.to_string(), cx); }
                            }
                        });
                    })).separator();
                    Self::conversation_export_items(menu, view.clone(), thread, &title, empty, ["复制对话", "下载对话"])
                })
        });
        v_flex()
            .h_full()
            .flex_shrink_0()
            .when(narrow, |v| v.w_full())
            .when(!narrow, |v| {
                v.w(px(320.)).border_l_1().border_color(cx.theme().border)
            })
            .bg(cx.theme().background)
            .key_context("Details")
            .track_focus(&self.panel_focus)
            .on_action(cx.listener(|this, _: &DismissPanel, w, cx| {
                if this.bot_settings.is_some() {
                    if !this.leave_bot_settings(w, cx) {
                        return;
                    }
                    this.panel_focus.focus(w);
                    cx.notify();
                } else {
                    this.close_details(w, cx)
                }
            }))
            .child(
                h_flex()
                    .justify_end()
                    .px_3()
                    .pt_2()
                    .when(bot_panel, |bar| {
                        bar.h(px(50.))
                            .flex_shrink_0()
                            .items_start()
                            .px(px(13.))
                            .pt(px(13.))
                    })
                    .gap(px(10.))
                    .children(share)
                    .when(bot_panel, |bar| {
                        bar.child(
                            Button::new("bot-settings-gear")
                                .compact()
                                .ghost()
                                .rounded_full()
                                .w(px(34.))
                                .h(px(34.))
                                .border_1()
                                .border_color(cx.theme().border)
                                .icon(gpui_component::IconName::Settings)
                                .tooltip("机器人设置")
                                .on_click(
                                    cx.listener(|chat, _, w, cx| chat.open_bot_settings(w, cx)),
                                ),
                        )
                    })
                    .child(
                        Button::new("close-details")
                            .ghost()
                            .compact()
                            .when(bot_panel, |button| {
                                button
                                    .w(px(34.))
                                    .h(px(34.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(cx.theme().border)
                            })
                            .icon(gpui_component::IconName::Close)
                            .tooltip("关闭详情")
                            .on_click(cx.listener(|this, _, w, cx| this.close_details(w, cx))),
                    ),
            )
            .child(match &self.panel {
                Some(Detail::Bot(profile)) if let Some(settings) = &self.bot_settings => v_flex()
                    .id("bot-settings-scroll")
                    .overflow_y_scroll()
                    .px_4()
                    .pt_0()
                    .pb_4()
                    .gap_3()
                    .child(
                        v_flex().items_start().pt(px(2.)).gap(px(6.)).child(
                            Button::new("back-to-details")
                                .ghost()
                                .compact()
                                .small().rounded(px(8.)).h(px(26.))
                                .icon(gpui_component::IconName::ChevronLeft)
                                .label("详情")
                                .on_click(cx.listener(|chat, _, w, cx| {
                                    if !chat.leave_bot_settings(w, cx) {
                                        return;
                                    }
                                    chat.panel_focus.focus(w);
                                    cx.notify();
                                })),
                        )
                        .child(
                        div()
                            .mx_1()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .mb(px(18.))
                            .child("机器人设置")),
                    )
                    .child(if let Some(edit) = &settings.instructions {
                        let bytes = edit.input.read(cx).value().len();
                        let over_limit = bytes > nexmind::soul::LIMIT;
                        v_flex()
                            .gap(px(6.))
                            .p_3()
                            .border_1()
                            .border_color(cx.theme().sidebar_border)
                            .rounded(px(12.))
                            .bg(cx.theme().popover)
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child("指示"),
                            )
                    .when_some(settings.soul_review.as_ref(), |page, review| {
                        let display_path = review["file"].as_str().unwrap_or_default();
                        let help = format!("在你做出选择之前，机器人会继续使用已保存的版本。 文件：{display_path}");
                        page.child(
                            v_flex()
                                .p_3()
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(gpui::rgba(0xf59e0b66))
                                .bg(gpui::rgba(0xf59e0b1a))
                                .child(div().font_weight(FontWeight::MEDIUM).child("磁盘上的 SOUL.md 已在应用外被编辑。"))
                                .child(h_flex().mt_1().flex_wrap().text_color(cx.theme().muted_foreground)
                                    .children(help.graphemes(true).map(|g| div().flex_none().child(g.to_owned()))))
                                .child(
                                    div()
                                        .id("soul-file-preview").mt_2()
                                        .font_family(cx.theme().mono_font_family.clone()).p_2().rounded(px(4.)).bg(if cx.theme().is_dark() { rgb(0x1b1b1b) } else { rgb(0xe9e9e9) }).max_h(px(160.))
                                        .overflow_y_scroll()
                                        .child(
                                            review["fileText"]
                                                .as_str()
                                                .unwrap_or_default()
                                                .to_owned(),
                                        ),
                                )
                                .child(
                                    h_flex().mt_2()
                                        .gap_2()
                                        .child(
                                            Button::new("use-soul-file").small().rounded(px(8.)).h(px(30.)).px_3()
                                                .custom(gpui_component::button::ButtonCustomVariant::new(cx)
                                                    .color(rgb(0x007aef).into())
                                                    .foreground(rgb(0xffffff).into())
                                                    .hover(rgb(0x1488fa).into())
                                                    .active(rgb(0x006ed7).into())
                                                    .shadow(false))
                                                .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child("使用该文件"))
                                                .on_click(cx.listener(|chat, _, w, cx| {
                                                    chat.resolve_instruction_file(true, w, cx)
                                                })),
                                        )
                                        .child(
                                            Button::new("keep-saved-soul").small().rounded(px(8.)).h(px(30.)).px_3()
                                                .child(div().text_size(px(12.)).child("保留已保存的版本"))
                                                .on_click(cx.listener(|chat, _, w, cx| {
                                                    chat.resolve_instruction_file(false, w, cx)
                                                })),
                                        ),
                                ),
                        )
                    })
                            .child(
                                div().relative().w_full().h(edit.height)
                                    .on_drag_move(cx.listener(|chat, event: &gpui::DragMoveEvent<ResizeInstructions>, _, cx| {
                                        if let Some(edit) = chat.bot_settings.as_mut().and_then(|s| s.instructions.as_mut()) {
                                            edit.height = (event.event.position.y - event.bounds.origin.y).max(px(140.));
                                            cx.notify();
                                        }
                                    }))
                                    .child(Input::new(&edit.input).h_full()
                                    .text_size(px(14.))
                                    .bg(if cx.theme().is_dark() {
                                        rgb(0x1b1b1b)
                                    } else {
                                        rgb(0xe9e9e9)
                                    })
                                    .rounded(px(12.))
                                    .when(over_limit, |input| input.border_2().border_color(cx.theme().danger)))
                                    .child(div().id("resize-instructions").absolute().right_0().bottom_0().w(px(14.)).h(px(14.)).cursor(gpui::CursorStyle::ResizeUpDown).text_size(px(10.)).text_color(cx.theme().muted_foreground).child("◢")
                                        .on_drag(ResizeInstructions, |_, _, _, cx| cx.new(|_| ResizeInstructions))),
                            )
                            .when(over_limit, |row| {
                                let digits = bytes.to_string();
                                let mut count = String::new();
                                for (idx, digit) in digits.char_indices() {
                                    if idx > 0 && (digits.len() - idx) % 3 == 0 {
                                        count.push(',');
                                    }
                                    count.push(digit);
                                }
                                row.child(
                                    div()
                                        .w_full()
                                        .text_right()
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(cx.theme().danger)
                                        .child(format!("{count} / 24,000 字节 — 未保存")),
                                )
                            })
                            .when(settings.soul_review.is_none(), |row| row.child(
                                h_flex().justify_end().child(
                                    Button::new("settings-instructions-done")
                                        .compact()
                                        .label("完成")
                                        .on_click(cx.listener(|chat, _, w, cx| {
                                            if !chat.flush_instructions(w, cx) {
                                                return;
                                            }
                                            if let Some(s) = chat.bot_settings.as_mut() {
                                                s.instructions = None;
                                            }
                                            chat.panel_focus.focus(w);
                                            cx.notify();
                                        })),
                                ),
                            ))
                            .into_any_element()
                    } else {
                        let summary = instruction_summary(&profile.soul);
                        let hint = if summary.is_empty() {
                            format!("告诉 {} 该如何为你工作", profile.name)
                        } else {
                            summary
                        };
                        Button::new("edit-settings-instructions")
                            .ghost()
                            .h_auto()
                            .justify_start()
                            .p_3()
                            .border_1()
                            .border_color(cx.theme().sidebar_border)
                            .rounded(px(12.))
                            .bg(cx.theme().popover)
                            .w_full()
                            .child(
                                v_flex().w_full().items_start().child("指示").child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate()
                                        .child(hint),
                                ),
                            )
                            .on_click(cx.listener(|chat, _, w, cx| chat.edit_instructions(w, cx)))
                            .into_any_element()
                    })
                    .when_some(settings.approval.as_deref(), |page, current| {
                        let mut choices = h_flex().ml(px(38.)).rounded_full().p(px(3.)).bg(cx.theme().muted);
                        for (mode, label, hint) in [("ask","请求批准","改动前先确认"),("full","完全访问","不确认直接执行")] {
                            choices = choices.child(Button::new(mode).ghost().flex_1().rounded_full().h(px(30.)).label(label).tooltip(hint).selected(mode == current)
                                .on_click(cx.listener(move |chat, _, w, cx| {
                                    let Some(settings) = &mut chat.bot_settings else { return };
                                    if settings.approval.as_deref() == Some(mode) { return; }
                                    match chat.store.set_simple_approval(settings.bot,None,mode,true) {
                                        Ok(()) => settings.approval=Some(mode.to_owned()),
                                        Err(error) => {w.push_notification(error.to_string(),cx);}
                                    }
                                    cx.notify();
                                })));
                        }
                        if !matches!(current, "ask" | "full") {
                            let label = match current { "auto"=>"代我批准", "edits"=>"自动接受编辑", _=>"自定义" };
                            choices=choices.child(Button::new("other-approval").small().compact().label(label).selected(true).disabled(true));
                        }
                        page.child(v_flex().gap_2().p_3().border_1().border_color(cx.theme().sidebar_border).rounded(px(12.))
                            .bg(cx.theme().popover).child(format!("{} 行动之前", profile.name)).child(choices))
                    })
                    .child({
                        let mut choices = h_flex().gap_1().ml(px(38.));
                        for (value,label,hint) in [(false,"默认","完整答复，排版方式由机器人自行决定"),(true,"对话式","使用简短的日常语言回复")] {
                            choices = choices.child(Button::new(("reply-style",value as usize)).small().ghost().rounded_full().flex_1().selected(settings.conversational == value).label(label).tooltip(hint)
                                .on_click(cx.listener(move |chat, _, w, cx| {
                                    let Some(settings) = chat.bot_settings.as_mut() else { return };
                                    match chat.store.set_conversational_replies(settings.bot,value) {
                                        Ok(()) => settings.conversational=value,
                                        Err(error) => { w.push_notification(error.to_string(),cx); }
                                    }
                                    cx.notify();
                                })));
                        }
                        v_flex().gap_2().p_3().border_1().border_color(cx.theme().sidebar_border).rounded(px(12.)).bg(cx.theme().popover).child("回复风格").child(choices)
                    })
                    .child(
                        h_flex()
                            .key_context("SettingsJob")
                            .gap_2()
                            .child("职务")
                            .on_action(cx.listener(|chat, _: &DismissPanel, w, cx| {
                                if let Some(s) = &chat.bot_settings
                                    && s.job.read(cx).value().as_ref() != s.saved
                                {
                                    s.job.update(cx, |input, cx| {
                                        input.set_value(s.saved.clone(), w, cx)
                                    });
                                } else {
                                    if !chat.leave_bot_settings(w, cx) {
                                        return;
                                    }
                                    chat.panel_focus.focus(w);
                                    cx.notify();
                                }
                            }))
                            .child(Input::new(&settings.job).small()),
                    )
                    .into_any_element(),
                Some(Detail::Memory(page)) => page.clone().into_any_element(),
                Some(Detail::MemoryUnavailable) => div().p_3().text_sm()
                    .text_color(cx.theme().warning).child("暂时无法读取记忆。").into_any_element(),
                _ => self
                    .detail_content(title, bot_panel, window, cx)
                    .into_any_element(),
            })
    }
}

#[derive(IntoElement)]
pub(super) struct Pane {
    pub chat: Entity<Chat>,
    pub title: String,
    pub narrow: bool,
}
impl RenderOnce for Pane {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.chat.update(cx, |c, cx| {
            c.detail_pane(self.title, self.narrow, window, cx)
        })
    }
}

pub(super) fn template_summary(
    card: &serde_json::Value,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let secondary = cx.theme().muted_foreground;
    let status = match card["status"].as_str() {
        Some("draft") => "草稿",
        Some("published") => "已发布",
        Some("publishing") => "正在发布",
        Some("failed") => "发布失败",
        Some("gone") => "已删除",
        _ => "",
    };
    let name = div()
        .min_w_0()
        .truncate()
        .font_weight(FontWeight::SEMIBOLD)
        .child(card["name"].as_str().unwrap_or("分享模板").to_owned());
    let heading = h_flex()
        .gap_2()
        .child(name)
        .when(!status.is_empty(), |row| {
            row.child(
                div()
                    .rounded_md()
                    .px_1()
                    .text_xs()
                    .bg(cx.theme().muted)
                    .text_color(secondary)
                    .child(status),
            )
        });
    let mut text = v_flex().flex_1().min_w_0().gap_1().child(heading);
    if let Some(tagline) = card["tagline"]
        .as_str()
        .filter(|s| !s.is_empty() && *s != "A bot shared from NexMind.")
    {
        text = text.child(
            div()
                .text_sm()
                .truncate()
                .text_color(secondary)
                .child(tagline.to_owned()),
        );
    }
    let counts = [
        ("bots", "个机器人"),
        ("skills", "项技能"),
        ("routines", "个例程（导入后暂停）"),
        ("apps", "个应用"),
    ]
    .into_iter()
    .filter_map(|(key, unit)| {
        let count = card["counts"][key].as_u64()?;
        let show = if key == "bots" {
            card["scope"] == "department"
        } else {
            count > 0
        };
        show.then(|| format!("{count} {unit}"))
    })
    .collect::<Vec<_>>()
    .join(" · ");
    if !counts.is_empty() {
        text = text.child(div().text_xs().text_color(secondary).child(counts));
    }
    text = text.child(
        div()
            .text_xs()
            .text_color(secondary)
            .child("聊天记录、记忆和密钥不会随模板分享。"),
    );
    if let Some(note) = template_skips(card) {
        text = text.child(div().text_xs().text_color(secondary).child(note));
    }
    h_flex()
        .items_start()
        .gap_3()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .child(template_faces(card, window, cx))
        .child(text)
}

pub(super) fn template_skips(card: &serde_json::Value) -> Option<String> {
    let parts = card["skipped"]
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str().or_else(|| v["part"].as_str()))
        .collect::<Vec<_>>();
    (!parts.is_empty()).then(|| format!("此次略过：{}", parts.join("，")))
}

pub(super) fn template_faces(
    card: &serde_json::Value,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let mut faces = h_flex().flex_shrink_0();
    if let Some(avatars) = card["avatars"].as_array() {
        for (i, avatar) in avatars.iter().take(4).enumerate() {
            let mascot = nexmind::appearance::Mascot {
                color: avatar["mascotBodyColor"]
                    .as_str()
                    .or(avatar["color"].as_str())
                    .unwrap_or("blue")
                    .into(),
                body: avatar["mascotBody"].as_str().unwrap_or("cursor").into(),
                face: avatar["mascotFaceColor"].as_str().map(str::to_owned),
            };
            faces = faces.child(
                div()
                    .when(i > 0, |face| face.ml(px(-8.)))
                    .child(bot_identity(
                        Some(&mascot),
                        avatar["name"].as_str().unwrap_or_default(),
                        32.,
                        window,
                        cx,
                    )),
            );
        }
        if avatars.len() > 4 {
            faces = faces.child(
                div()
                    .ml(px(-8.))
                    .size(px(32.))
                    .rounded_full()
                    .bg(cx.theme().muted)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .child(format!("+{}", avatars.len() - 4)),
            );
        }
    }
    faces
}

pub(super) fn bot_identity(
    style: Option<&nexmind::appearance::Mascot>,
    name: &str,
    size: f32,
    window: &Window,
    cx: &App,
) -> AnyElement {
    if style.is_some_and(|s| s.color == "chrome" && s.body == "cursor" && s.face.is_none()) {
        steel_cursor(size, window).into_any_element()
    } else if let Some(image) = style.and_then(mascot_picture) {
        gpui::img(image)
            .size(px(size))
            .flex_shrink_0()
            .into_any_element()
    } else {
        identity(name, size, cx).into_any_element()
    }
}

fn mascot_picture(style: &nexmind::appearance::Mascot) -> Option<Arc<gpui::Image>> {
    let (outline, anchor) = match style.body.as_str() {
        "cursor" => (
            include_str!("../../assets/mascot-bodies/cursor.svg"),
            "translate(85.54 106.35) scale(0.791)",
        ),
        "blob" => (
            include_str!("../../assets/mascot-bodies/blob.svg"),
            "translate(112.08 117.43) scale(1.216)",
        ),
        "circle" => (
            include_str!("../../assets/mascot-bodies/circle.svg"),
            "translate(113.82 112.05) scale(1.26)",
        ),
        "squircle" => (
            include_str!("../../assets/mascot-bodies/squircle.svg"),
            "translate(111.79 109.75) scale(1.332)",
        ),
        "capsule" => (
            include_str!("../../assets/mascot-bodies/capsule.svg"),
            "translate(113.82 131.68) scale(0.979)",
        ),
        "drop" => (
            include_str!("../../assets/mascot-bodies/drop.svg"),
            "translate(113.15 138.12) scale(0.964)",
        ),
        "shield" => (
            include_str!("../../assets/mascot-bodies/shield.svg"),
            "translate(113.11 156.97) scale(0.964)",
        ),
        "hexagon" => (
            include_str!("../../assets/mascot-bodies/hexagon.svg"),
            "translate(112.26 110.7) scale(1.132)",
        ),
        "diamond" => (
            include_str!("../../assets/mascot-bodies/diamond.svg"),
            "translate(112.53 110.59) scale(0.929)",
        ),
        "star" => (
            include_str!("../../assets/mascot-bodies/star.svg"),
            "translate(113.82 125.43) scale(0.845)",
        ),
        _ => return None,
    };
    let color = style.color.as_str();
    const COLORS: &[(&str, u32)] = &[
        ("green", 0x009957),
        ("blue", 0x377fe6),
        ("red", 0xd94b52),
        ("orange", 0xe78531),
        ("purple", 0x8057c8),
        ("cyan", 0x0ea5c6),
        ("pink", 0xd84f8b),
        ("yellow", 0xd8a729),
        ("teal", 0x01a492),
        ("coral", 0xe5634e),
        ("silver", 0xa8adb4),
    ];
    let base = if let Some(hex) = color.strip_prefix('#') {
        u32::from_str_radix(hex, 16).ok()?
    } else if color == "chrome" {
        0xaeb8c3
    } else {
        COLORS.iter().find(|(name, _)| *name == color)?.1
    };
    thread_local! {
        static CACHE: std::cell::RefCell<std::collections::VecDeque<(nexmind::appearance::Mascot, Arc<gpui::Image>)>> =
            const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    }
    Some(CACHE.with_borrow_mut(|cache| {
        if let Some((_, image)) = cache.iter().find(|(key, _)| key == style) {
            return image.clone();
        }
        let image = tinted_mascot(
            base,
            outline,
            anchor,
            color == "chrome",
            style.face.as_deref(),
        );
        if cache.len() == 64 {
            cache.pop_front();
        }
        cache.push_back((style.clone(), image.clone()));
        image
    }))
}

fn tinted_mascot(
    base: u32,
    outline: &str,
    anchor: &str,
    chrome: bool,
    face: Option<&str>,
) -> Arc<gpui::Image> {
    // GPUI 0.2.2 uploads SVG pixmaps as BGRA without the R/B conversion used for PNG.
    let svg_color = |rgb: u32| {
        format!(
            "#{:02x}{:02x}{:02x}",
            rgb & 255,
            (rgb >> 8) & 255,
            rgb >> 16
        )
    };
    let mix = |target: f32, weight: f32| {
        let mut rgb = 0;
        for shift in [16, 8, 0] {
            let channel = ((base >> shift) & 255) as f32;
            rgb |= ((channel + (target - channel) * weight).round() as u32) << shift;
        }
        svg_color(rgb)
    };
    let mut svg = include_str!("../../assets/mascot-happy.svg")
        .replace("BODY", outline)
        .replace("ANCHOR", anchor)
        .replace("BASE", &svg_color(base))
        .replace(
            "LIGHT",
            &if chrome {
                svg_color(0xf1f4f7)
            } else {
                mix(255., 0.55)
            },
        )
        .replace(
            "DARK",
            &if chrome {
                svg_color(0x66717e)
            } else {
                mix(0., 0.42)
            },
        );
    if let Some(ink) = face
        .map(str::to_owned)
        .or_else(|| chrome.then(|| svg_color(0x1e2833)))
    {
        // The cutouts expose the solid face colour beneath the silhouette.
        let backing = outline.replace("url(#paint)", &ink);
        svg = svg.replace(
            "<g mask=\"url(#face)\">",
            &format!("{backing}<g mask=\"url(#face)\">"),
        );
    }
    Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Svg,
        svg.into_bytes(),
    ))
}

fn steel_cursor(size: f32, window: &Window) -> impl IntoElement {
    type Picture = std::sync::OnceLock<Arc<gpui::Image>>;
    static CACHE: [Picture; 6] = [const { Picture::new() }; 6];
    const VARIANTS: &[(u16, &[u8])] = &[
        (
            40,
            include_bytes!("../../assets/mausbot-steel/cursor-40.webp"),
        ),
        (
            56,
            include_bytes!("../../assets/mausbot-steel/cursor-56.webp"),
        ),
        (
            88,
            include_bytes!("../../assets/mausbot-steel/cursor-88.webp"),
        ),
        (
            128,
            include_bytes!("../../assets/mausbot-steel/cursor-128.webp"),
        ),
        (
            192,
            include_bytes!("../../assets/mausbot-steel/cursor-192.webp"),
        ),
        (
            256,
            include_bytes!("../../assets/mausbot-steel/cursor-256.webp"),
        ),
    ];
    let wanted = size * window.scale_factor().max(1.);
    let index = VARIANTS
        .iter()
        .position(|(width, _)| f32::from(*width) >= wanted)
        .unwrap_or(VARIANTS.len() - 1);
    let image = CACHE[index].get_or_init(|| {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Webp,
            VARIANTS[index].1.to_vec(),
        ))
    });
    gpui::img(image.clone()).size(px(size)).flex_shrink_0()
}
