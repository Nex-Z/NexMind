#[path = "desktop/about_me.rs"]
mod about_me;
#[path = "desktop/appearance.rs"]
mod appearance;
#[path = "desktop/archive.rs"]
mod archive;
#[path = "desktop/branches.rs"]
mod branches;
#[path = "desktop/composer.rs"]
mod composer_view;
#[path = "desktop/connections.rs"]
mod connections;
#[path = "desktop/decider.rs"]
mod decider;
#[path = "desktop/find.rs"]
mod find;
#[path = "desktop/folder_icons.rs"]
mod folder_icons;
#[path = "desktop/holds.rs"]
mod holds;
#[path = "desktop/inbox.rs"]
mod inbox;
#[cfg(target_os = "linux")]
#[path = "desktop/linux_display.rs"]
mod linux_display;
#[path = "desktop/markdown.rs"]
mod markdown_body;
#[path = "desktop/mentions.rs"]
mod mentions;
#[path = "desktop/order.rs"]
mod order;
#[path = "desktop/panel.rs"]
mod panel;
#[path = "desktop/projects.rs"]
mod projects;
#[path = "desktop/room_feed.rs"]
mod room_feed;
#[path = "desktop/room_members.rs"]
mod room_members;
#[path = "desktop/room_threads.rs"]
mod room_threads;
#[path = "desktop/thumbnail.rs"]
mod thumbnail;
use room_threads::updated_label;
#[path = "desktop/routines.rs"]
mod routines;
#[path = "desktop/task_picker.rs"]
mod task_picker;
#[path = "desktop/task_state.rs"]
mod task_state;
actions!(task_navigation, [NewTask]);
actions!(sidebar_search, [ToggleSidebarSearch]);
#[path = "desktop/department_editor.rs"]
mod department_editor;
#[path = "desktop/map_composer.rs"]
mod map_composer;
#[path = "desktop/map_moves.rs"]
mod map_moves;
#[path = "desktop/memory.rs"]
mod memory;
#[path = "desktop/pins.rs"]
mod pins;
#[path = "desktop/plugins.rs"]
mod plugins;
#[path = "desktop/questions.rs"]
mod questions;
#[path = "desktop/queue.rs"]
mod queue;
#[path = "desktop/reactions.rs"]
mod reactions;
#[path = "desktop/restore_backup.rs"]
mod restore_backup;
#[path = "desktop/speech.rs"]
mod speech;
#[path = "desktop/tasks.rs"]
mod tasks;
#[path = "desktop/team_brief.rs"]
mod team_brief;
#[path = "desktop/team_import.rs"]
mod team_import;
#[path = "desktop/team_map.rs"]
mod team_map;
#[path = "desktop/thread_notes.rs"]
mod thread_notes;
#[path = "desktop/turn_limits.rs"]
mod turn_limits;
use gpui::{prelude::*, *};
use gpui_component::menu::{ContextMenuExt, DropdownMenu, PopupMenuItem};
use gpui_component::{
    ActiveTheme, Root, WindowExt,
    button::Button,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_component::{Selectable, Sizable, button::ButtonVariants};
use nexmind::bot::{BotFlags, BotProfile};
use nexmind::replies::{Quote, excerpt, reply_snippet};
use nexmind::room::Turn;
use nexmind::search::Hit;
use nexmind::{Workspace, room::Policy};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use nexmind::history::{Page, Thread};

use std::collections::VecDeque;

actions!(
    composer,
    [
        SendDraft,
        InsertBreak,
        CancelQuote,
        NextMention,
        PreviousMention,
        PickMention,
        CloseMentions
    ]
);

async fn search_after_edit(
    path: std::path::PathBuf,
    query: String,
    scope: Option<Thread>,
    generation: Arc<AtomicU64>,
    current: u64,
) -> Result<Vec<Hit>, String> {
    let (delay, limit) = if scope.is_some() {
        (180, 100)
    } else {
        (250, 40)
    };
    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
    if generation.load(Ordering::Relaxed) != current {
        return Ok(Vec::new());
    }
    tokio::task::spawn_blocking(move || {
        nexmind::search::scoped_search(path, &query, scope, limit, || {
            generation.load(Ordering::Relaxed) != current
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

struct ActiveReply {
    run: nexmind::jobs::RunningTurn,
    stopped: bool,
    anchor: Option<i64>,
    speaker: Turn,
    remaining: VecDeque<Turn>,
    text: String,
    _reader: Task<()>,
}

struct ProfileEditor {
    original: BotProfile,
    name: Entity<InputState>,
    title: Entity<InputState>,
    description: Entity<InputState>,
    soul: Entity<InputState>,
}
impl ProfileEditor {
    fn new(profile: BotProfile, w: &mut Window, cx: &mut Context<Chat>) -> Self {
        Self {
            original: profile.clone(),
            name: cx.new(|cx| InputState::new(w, cx).default_value(profile.name)),
            title: cx.new(|cx| InputState::new(w, cx).default_value(profile.title)),
            description: cx.new(|cx| {
                InputState::new(w, cx)
                    .auto_grow(2, 4)
                    .default_value(profile.description)
            }),
            soul: cx.new(|cx| {
                InputState::new(w, cx)
                    .auto_grow(3, 8)
                    .default_value(profile.soul)
            }),
        }
    }
    fn values(&self, cx: &App) -> BotProfile {
        BotProfile {
            name: self.name.read(cx).value().trim().to_owned(),
            title: self.title.read(cx).value().to_string(),
            description: self.description.read(cx).value().to_string(),
            soul: self.soul.read(cx).value().to_string(),
        }
    }
}

#[derive(Default)]
struct ReplyMotion {
    thread: Option<Thread>,
    latest_id: i64,
    streaming: bool,
    arriving: Option<(std::ops::RangeInclusive<i64>, std::time::Instant)>,
}

impl ReplyMotion {
    fn observe(&mut self, thread: Option<Thread>, latest_id: i64, streaming: bool) {
        if self.thread != thread {
            self.thread = thread;
            self.latest_id = latest_id;
            self.arriving = None;
        } else if latest_id > self.latest_id {
            self.arriving = (!self.streaming && !streaming && Self::animations_enabled()).then(|| {
                (self.latest_id + 1..=latest_id, std::time::Instant::now())
            });
            self.latest_id = latest_id;
        }
        self.streaming = streaming;
    }

    #[cfg(windows)]
    fn animations_enabled() -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
        let mut enabled: i32 = 1;
        // The get action writes a Win32 BOOL to the supplied buffer.
        let result = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&mut enabled as *mut i32).cast()),
                Default::default(),
            )
        };
        result.is_err() || enabled != 0
    }

    #[cfg(not(windows))]
    fn animations_enabled() -> bool {
        true
    }

    fn segment(&self, id: i64, index: usize, window: &mut Window) -> f32 {
        let Some((_, started)) = self.arriving.as_ref().filter(|(ids, _)| ids.contains(&id)) else {
            return 1.;
        };
        let elapsed = started.elapsed().as_secs_f32() - 0.12 * index as f32;
        let progress = (elapsed / 0.22).clamp(0., 1.);
        if progress < 1. {
            window.request_animation_frame();
        }
        if progress == 0. || progress == 1. {
            return progress;
        }
        // Solve the reference cubic Bezier for elapsed time, then evaluate its height.
        let (mut low, mut high) = (0., 1.);
        for _ in 0..10 {
            let t = (low + high) * 0.5;
            let x = t * (0.66 * (1. - t) * (1. - t) + 1.08 * t * (1. - t) + t * t);
            if x < progress {
                low = t;
            } else {
                high = t;
            }
        }
        let remaining = 1. - (low + high) * 0.5;
        1. - remaining * remaining * remaining
    }
}

struct Chat {
    playback: Option<speech::Playback>,
    inbox: inbox::Inbox,
    routine_page: Option<Entity<routines::RoutinePage>>,
    map_page: Option<team_map::MapPage>,
    pinned: Option<nexmind::pins::PinnedMessage>,
    appearance: nexmind::appearance::Appearance,
    bubble_color: Option<String>,
    chat_width: nexmind::appearance::ChatWidth,
    colored_bubbles: bool,
    advanced_sidebar: bool,
    _appearance_observer: Subscription,
    panel: Option<panel::Detail>,
    memory_settings_editor: Option<WeakEntity<memory::MemoryPage>>,
    panel_focus: FocusHandle,
    hero_focus: [FocusHandle; 3],
    hero_edit: Option<panel::HeroEdit>,
    bot_settings: Option<panel::BotSettings>,
    switch_scroll: ScrollHandle,
    blank_chat: Option<projects::BlankChat>,
    switch_trigger: FocusHandle,
    switch_options: Vec<(Option<i64>, FocusHandle)>,
    panel_opener: FocusHandle,
    file_opener: Option<(Thread, i64, String, FocusHandle)>,
    narrow_sidebar: bool,
    previous_narrow: Option<bool>,
    routing: std::collections::HashMap<Thread, Task<()>>,
    find: Option<find::Bar>,
    held: std::collections::BTreeMap<i64, Vec<i64>>,
    picker: mentions::Picker,
    _mention_observer: Subscription,
    profile: Option<ProfileEditor>,
    inbox_search: Entity<InputState>,
    sidebar_search: Entity<InputState>,
    sidebar_search_open: bool,
    sidebar_search_toggle: FocusHandle,
    sidebar_search_group: FocusHandle,
    hits: Vec<Hit>,
    search_generation: Arc<AtomicU64>,
    searching: bool,
    search_error: Option<String>,
    located: Option<i64>,
    quotes: std::collections::HashMap<Thread, Quote>,
    previews: std::collections::HashMap<Thread, String>,
    _sidebar_search_subscription: Subscription,
    waiting: std::collections::BTreeMap<Thread, Vec<nexmind::queue::WaitingLine>>,
    wait_retry: std::collections::HashMap<Thread, Task<()>>,
    archived: Vec<(i64, String)>,
    archive_undo: Option<(i64, Task<()>)>,
    roster_watch: Option<Task<()>>,
    roster_error: Option<String>,
    relative_clock: Option<Task<()>>,
    creating: bool,
    runtime: tokio::runtime::Handle,
    upkeep_provider: tokio::sync::watch::Sender<
        Option<(
            Option<nexmind::connections::ModelConnection>,
            nexmind::ollama::Provider,
        )>,
    >,
    provider: nexmind::ollama::Provider,
    connection: Option<nexmind::connections::ModelConnection>,
    provider_ready: bool,
    connection_saving: bool,
    discovery_epoch: u64,
    models: Vec<(String, String)>,
    codex_path: Entity<InputState>,
    model_search: Entity<InputState>,
    _model_search_subscription: Subscription,
    model: Option<String>,
    discovering: bool,
    provider_status: String,
    pending: std::collections::HashMap<Thread, ActiveReply>,
    external_runs: std::collections::HashMap<Thread, i64>,
    external_text: nexmind::live_output::LiveText,
    failures: std::collections::HashMap<Thread, (String, VecDeque<Turn>)>,
    channels: Vec<(i64, String)>,
    stalls: std::collections::HashMap<Thread, (i64, u16)>,
    default_room_limit: u16,
    room_tasks: Vec<nexmind::room_threads::RoomThread>,
    feed: Option<room_feed::Feed>,
    feed_input: Entity<InputState>,
    observed_approvals: Vec<(String, String, i64)>,
    approval_refresh: Option<Task<()>>,
    saved_draft: String,
    recipient_hint: String,
    reply_hint: bool,
    draft_timer: Option<Task<()>>,
    _draft_subscription: Subscription,
    store: Workspace,
    instructions: Entity<InputState>,
    folder: Entity<InputState>,
    members: Vec<i64>,
    policy: Policy,
    turns: u8,
    teams: nexmind::team_sections::Sections,
    bots: Vec<(i64, String)>,
    mascots: std::collections::HashMap<i64, nexmind::appearance::Mascot>,
    tasks: Vec<nexmind::tasks::DirectTask>,
    tree: projects::Tree,
    wake: Option<(f64, Task<()>)>,
    task_filter: Entity<InputState>,
    picker_title: Entity<InputState>,
    picker_renaming: Option<i64>,
    picker_dismiss: Option<gpui::Task<()>>,
    task_match: usize,
    flags: std::collections::HashMap<i64, BotFlags>,
    selected: Option<Thread>,
    history: Page,
    reply_motion: ReplyMotion,
    raw_messages: std::collections::BTreeSet<i64>,
    expanded_galleries: std::collections::BTreeSet<i64>,
    list: ListState,
    name: Entity<InputState>,
    draft: Entity<InputState>,
    error: String,
}

fn transcript_stamp(previous: Option<i64>, current: Option<i64>, simple: bool) -> Option<String> {
    use chrono::{DateTime, Datelike, Local};
    let current = DateTime::from_timestamp_millis(current?)?.with_timezone(&Local);
    if let Some(previous) = previous.and_then(DateTime::from_timestamp_millis) {
        let previous = previous.with_timezone(&Local);
        if previous.date_naive() == current.date_naive()
            && (!simple || current - previous < chrono::Duration::minutes(15))
        {
            return None;
        }
    }
    let date = match (Local::now().date_naive() - current.date_naive()).num_days() {
        0 => "今天".to_owned(),
        1 => "昨天".to_owned(),
        _ => {
            let weekday = ["一", "二", "三", "四", "五", "六", "日"]
                [current.weekday().num_days_from_monday() as usize];
            format!("{}月{}日周{}", current.month(), current.day(), weekday)
        }
    };
    Some(format!("{date} {}", current.format("%H:%M")))
}
#[cfg(test)]
mod transcript_stamp_tests {
    use super::transcript_stamp;
    #[test]
    fn transcript_stamp_respects_local_midnight_and_exact_gap() {
        use chrono::{Local, TimeZone};
        let at = |day, hour, minute| {
            Local
                .with_ymd_and_hms(2025, 6, day, hour, minute, 0)
                .single()
                .unwrap()
                .timestamp_millis()
        };
        let start = at(15, 12, 0);
        assert!(transcript_stamp(Some(start), Some(start + 899_999), true).is_none());
        assert!(transcript_stamp(Some(start), Some(start + 900_000), true).is_some());
        assert!(transcript_stamp(Some(start), Some(start + 900_000), false).is_none());
        for simple in [true, false] {
            assert!(transcript_stamp(Some(at(15, 23, 59)), Some(at(16, 0, 0)), simple).is_some());
            assert!(transcript_stamp(None, None, simple).is_none());
        }
    }
}
#[derive(IntoElement)]
struct MessageAction {
    id: (&'static str, usize),
    button: Button,
}

impl RenderOnce for MessageAction {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scope = window.use_keyed_state(self.id, cx, |window, cx| {
            let focus = cx.focus_handle();
            // GPUI dispatches focus listeners during drawing. Refresh after the
            // frame so the focus change is reflected without another input.
            let refresh = |window: &mut Window, cx: &mut App| {
                window.defer(cx, |window, _| window.refresh());
            };
            let enter = window.on_focus_in(&focus, cx, refresh);
            let leave = window.on_focus_out(&focus, cx, move |_, window, cx| refresh(window, cx));
            (focus, enter, leave)
        });
        let focus = &scope.read(cx).0;
        div()
            .id(self.id)
            .track_focus(focus)
            .tab_stop(false)
            .when(!focus.contains_focused(window, cx), |style| style.opacity(0.))
            .group_hover("reaction-row", |style| style.opacity(1.))
            .child(self.button)
    }
}

impl Chat {
    fn history_at_tail(&self) -> bool {
        let bottom = self.list.max_offset_for_scrollbar().height;
        -self.list.scroll_px_offset_for_scrollbar().y + px(1.) >= bottom
    }
    fn reset_history_tail(&self, count: usize) {
        self.list.reset(count);
        self.list.scroll_to(ListOffset {
            item_ix: count,
            offset_in_item: px(0.),
        });
    }
    fn reply_segment_style(simple: bool, above: bool, below: bool, cx: &App) -> Div {
        if simple {
            div().px(px(12.)).py(px(7.)).text_size(px(15.)).line_height(px(22.))
                .rounded(px(18.)).when(above, |b| b.rounded_tl(px(6.)))
                .when(below, |b| b.rounded_bl(px(6.))).bg(cx.theme().muted)
        } else {
            div().max_w(px(576.)).px(px(16.)).py(px(10.)).rounded(px(20.))
                .text_size(px(16.)).line_height(px(24.)).bg(cx.theme().foreground.opacity(0.08))
        }
    }

    fn document_width(&self, text: &str) -> (Option<f32>, f32) {
        use nexmind::appearance::ChatWidth;
        let (cap, fraction) = match self.chat_width {
            ChatWidth::Standard => (Some(704.), 0.88),
            ChatWidth::Wide => (Some(1024.), 0.94),
            ChatWidth::Full => (None, 0.96),
        };
        (cap.filter(|_| !nexmind::markdown_view::contains_table(text)), fraction)
    }

    fn table_body(&self, body: markdown_body::Body) -> Div {
        let reading_width = match self.chat_width {
            nexmind::appearance::ChatWidth::Standard => Some(704.),
            nexmind::appearance::ChatWidth::Wide => Some(1024.),
            nexmind::appearance::ChatWidth::Full => None,
        };
        h_flex().w_full().child(v_flex().min_w_0().max_w_full()
            .when(reading_width.is_none(), |b| b.w_full())
            .when_some(reading_width, |b, width| b.w(px(width)))
            .child(body))
    }

    fn live_preview(
        &self,
        conversational: bool,
        bubble_cap: Option<f32>,
        bubble_fraction: f32,
        top_gap: f32,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        if let Some(thread) = self.selected
            && (self.is_busy(thread) || self.external_runs.contains_key(&thread))
        {
            let raw = self
                .pending
                .get(&thread)
                .map(|reply| (reply.run.id(), reply.text.as_str()))
                .or_else(|| {
                    self.external_runs
                        .get(&thread)
                        .map(|job| (*job, self.external_text.text.as_str()))
                });
            let preview = match raw {
                Some((job, text)) => {
                    let visible = match thread {
                        Thread::Bot(id)
                            if self.tasks.iter().any(|task| {
                                task.id == id
                                    && task.execution.as_ref().is_some_and(|run| {
                                        run.goal_job == Some(job)
                                            || run.solo_goal_status.as_deref() == Some("queued")
                                    })
                            }) =>
                        {
                            nexmind::goal_decision::stream_preview(text)
                        }
                        _ => text.to_owned(),
                    };
                    if visible.is_empty() {
                        "正在回复…".to_owned()
                    } else {
                        visible
                    }
                }
                None => "正在选择回应成员…".to_owned(),
            };
            let parts = if conversational {
                nexmind::markdown_view::reply_segments(&preview)
            } else {
                Vec::new()
            };
            let render_text = |part: String, index: usize| {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut hash = DefaultHasher::new();
                part.hash(&mut hash);
                markdown_body::Body {
                    key: format!("preview-{}-{index}-{}", thread.wire_id(), hash.finish()).into(),
                    source: part.into(),
                }
            };
            let mut live = v_flex()
                .id("reply-preview")
                .mt(px(top_gap))
                .gap_1()
                .items_start();
            if parts.len() > 1 {
                let last = parts.len() - 1;
                for (index, part) in parts.into_iter().enumerate() {
                    live = live.child(
                        div().max_w(relative(bubble_fraction)).min_w_0().when(part.contains('\n'), |b| b.w_full()).child(
                            Self::reply_segment_style(!self.advanced_sidebar, index > 0, index < last, cx)
                                .when_some(bubble_cap.filter(|_| !self.advanced_sidebar), |bubble, cap| bubble.max_w(px(cap)))
                                .when(part.contains('\n'), |b| b.w_full()).child(render_text(part, index)),
                        ),
                    );
                }
            } else if raw.is_some_and(|(_, text)| !text.is_empty()) {
                let document = self.advanced_sidebar && nexmind::markdown_view::formatted_reply(&preview);
                let (cap, fraction) = if document { self.document_width(&preview) } else { (bubble_cap, bubble_fraction) };
                let single = if !self.advanced_sidebar {
                    Self::reply_segment_style(true, false, false, cx)
                } else if document {
                    div().w_full().px(px(4.))
                } else {
                    div().rounded(px(16.)).px(px(16.)).py(px(10.))
                        .text_size(px(15.)).line_height(px(24.)).bg(cx.theme().muted)
                };
                let table = document && cap.is_none() && nexmind::markdown_view::contains_table(&preview);
                let content = render_text(preview, 0);
                let body = div().when(document, |b| b.w_full()).max_w(relative(fraction)).min_w_0()
                    .child(single.when_some(cap, |b, cap| b.max_w(px(cap)))
                        .child(if table { self.table_body(content).into_any_element() } else { content.into_any_element() }));
                if document {
                    // Keep the document in the same flex row as the saved message.
                    // Its actions become available once the message has an id.
                    live = live.child(h_flex().w_full().child(body)
                        .when(matches!(thread, Thread::Bot(_)), |row| row.child(div().w(px(56.)).flex_shrink_0()))
                        .child(div().invisible().child(Button::new("pending-react-size").compact().ghost().label("☺")))
                        .child(div().w(px(28.)).flex_shrink_0())
                        .child(div().ml_3().text_xs().flex_shrink_0().invisible()
                            .child(chrono::Local::now().format("%H:%M").to_string())));
                } else {
                    live = live.child(body);
                }
            } else {
                live = live.child(render_text(preview, 0));
            }
            Some(live)
        } else {
            None
        }
    }

    fn flush_draft(&mut self, cx: &App) -> rusqlite::Result<()> {
        if let Some(thread) = self.selected {
            let body = self.draft.read(cx).value();
            if body.as_ref() != self.saved_draft {
                self.store.set_draft(thread, &body)?;
                self.saved_draft = body.to_string();
            }
        }
        Ok(())
    }

    fn schedule_draft(&mut self, cx: &mut Context<Self>) {
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(500));
        self.draft_timer = Some(cx.spawn(async move |view, cx| {
            timer.await;
            let _ = view.update(cx, |this, cx| {
                if let Err(e) = this.flush_draft(cx) {
                    this.error = e.to_string();
                    cx.notify();
                }
            });
        }));
    }

    fn send_draft(
        &mut self,
        id: Thread,
        follow_up: composer_view::FollowUp,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected != Some(id) {
            return;
        }
        let files = match self.store.draft_files(id) {
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
            Ok(files) => files,
        };
        let body = self.draft.read(cx).value().to_string();
        if body.trim().is_empty() && files.is_empty() {
            return;
        }
        let target = self.quotes.get(&id).map(|q| q.id);
        if let Thread::Bot(thread) = id
            && files.is_empty()
        {
            let result = self
                .flush_draft(cx)
                .and_then(|_| self.store.stop_from_draft(thread, &body, target));
            match result {
                Ok(true) => {
                    self.picker.close();
                    self.quotes.remove(&id);
                    self.saved_draft.clear();
                    self.draft.update(cx, |s, cx| s.set_value("", w, cx));
                    if let Err(e) = self.sync_catalog(w, cx) {
                        self.error = e.to_string();
                    }
                    self.refresh_preview(id);
                    self.load_feed(true, cx);
                    cx.notify();
                    return;
                }
                Err(e) => {
                    self.error = e.to_string();
                    cx.notify();
                    return;
                }
                Ok(false) => {}
            }
        }
        if !self.thread_engine_ready(id) {
            w.push_notification("请先在工作区的模型连接中恢复凭据", cx);
            return;
        }
        let busy = self.is_busy(id);
        let other_busy = match self.store.turn_running(id) {
            Ok(value) => value,
            Err(e) => {
                self.error = e.to_string();
                cx.notify();
                return;
            }
        };
        let should_queue =
            matches!(id, Thread::Bot(_)) || busy || other_busy || self.waiting.contains_key(&id);
        let picks = nexmind::room::picked_ids(
            &body,
            self.picker
                .picks
                .get(&id)
                .map(Vec::as_slice)
                .unwrap_or_default(),
        );
        let saved=(|| -> Result<Option<nexmind::decider::Plan>,Box<dyn std::error::Error+Send+Sync>> {
            self.flush_draft(cx)?;
            match id {
                Thread::Bot(thread) => {
                    self.store.enqueue_desktop_draft(thread,&body,target,&files)?;
                    Ok(None)
                }
                Thread::Channel(room) => self.store.accept_room_files(room,&body,target,&picks,should_queue,Some(self.provider.scope()),&files),
            }
        })();
        match saved {
            Ok(responders) => {
                self.error.clear();
                if matches!(id, Thread::Channel(_))
                    && let Err(e) = self.refresh_holds(cx)
                {
                    self.error = e.to_string();
                }
                self.picker.picks.remove(&id);
                self.picker.close();
                self.saved_draft.clear();
                self.quotes.remove(&id);
                self.draft.update(cx, |s, cx| s.set_value("", w, cx));
                let Some(responders) = responders else {
                    if matches!(id, Thread::Bot(_))
                        && !busy
                        && !other_busy
                        && !self.waiting.contains_key(&id)
                        && self.located.is_some()
                    {
                        self.select(id, w, cx);
                    }
                    self.refresh_waiting();
                    if (busy || other_busy)
                        && follow_up == composer_view::FollowUp::Restart
                        && matches!(id, Thread::Bot(_))
                    {
                        self.stop_generation(id, cx);
                    } else if !self.is_busy(id) {
                        self.schedule_waiting(id, cx);
                    }
                    cx.notify();
                    return;
                };
                self.select(id, w, cx);
                self.refresh_preview(id);
                self.begin_plan(id, responders, cx);
                self.load_feed(true, cx);
            }
            Err(e) => {
                self.error = e.to_string();
                cx.notify();
            }
        }
    }

    fn conversation_export_items(
        mut menu: gpui_component::menu::PopupMenu,
        view: WeakEntity<Self>,
        thread: Thread,
        title: &str,
        empty: bool,
        labels: [&'static str; 2],
    ) -> gpui_component::menu::PopupMenu {
        for (save, label) in [(false, labels[0]), (true, labels[1])] {
            let view = view.clone();
            let title = title.to_owned();
            menu = menu.item(
                PopupMenuItem::new(label)
                    .icon(if save {
                        gpui_component::IconName::ArrowDown
                    } else {
                        gpui_component::IconName::Copy
                    })
                    .disabled(empty)
                    .on_click(move |_, w, cx| {
                        let _ = view.update(cx, |chat, cx| {
                            chat.export(thread, title.clone(), save, w, cx)
                        });
                    }),
            );
        }
        menu
    }
    fn export(
        &mut self,
        thread: Thread,
        title: String,
        save: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let live = self
            .pending
            .get(&thread)
            .filter(|r| !r.text.is_empty())
            .and_then(|r| {
                self.bots
                    .iter()
                    .find(|b| b.0 == r.speaker.bot)
                    .map(|b| (b.1.clone(), r.text.clone()))
            });
        let transcript = match self.store.transcript(thread, title, live) {
            Ok(snapshot) => snapshot,
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        let dialog = save.then(|| {
            let dir = directories::UserDirs::new()
                .map(|u| u.document_dir().unwrap_or(u.home_dir()).to_owned())
                .unwrap_or_else(std::env::temp_dir);
            cx.prompt_for_new_path(&dir, Some(&transcript.filename()))
        });
        let runtime = self.runtime.clone();
        cx.spawn_in(w, async move |_, cx| {
            let result: Result<Option<String>, String> = async {
                if let Some(choose) = dialog {
                    let staged = runtime
                        .spawn_blocking(move || transcript.stage_file().map_err(|e| e.to_string()));
                    let Some(path) = choose
                        .await
                        .map_err(|e| e.to_string())?
                        .map_err(|e| e.to_string())?
                    else {
                        return Ok(None);
                    };
                    let file = staged.await.map_err(|e| e.to_string())??;
                    runtime
                        .spawn_blocking(move || file.save(&path).map_err(|e| e.to_string()))
                        .await
                        .map_err(|e| e.to_string())??;
                    Ok(Some("已保存会话记录".into()))
                } else {
                    let text = runtime
                        .spawn_blocking(move || -> Result<String, String> {
                            let mut bytes = Vec::new();
                            transcript.write_to(&mut bytes).map_err(|e| e.to_string())?;
                            String::from_utf8(bytes).map_err(|e| e.to_string())
                        })
                        .await
                        .map_err(|e| e.to_string())??;
                    cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(text)))
                        .map_err(|e| e.to_string())?;
                    Ok(Some("已复制会话记录".into()))
                }
            }
            .await;
            if let Some(note) = result.unwrap_or_else(|e| Some(e)) {
                let _ = cx.update(|w, cx| w.push_notification(note, cx));
            }
        })
        .detach();
    }

    fn toggle_sidebar_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_search_open = !self.sidebar_search_open;
        if self.sidebar_search_open {
            self.sidebar_search.focus_handle(cx).focus(w);
        } else {
            self.sidebar_search
                .update(cx, |s, cx| s.set_value("", w, cx));
            self.sidebar_search_toggle.focus(w);
        }
        cx.notify();
    }
    fn search_messages(&mut self, cx: &mut Context<Self>) {
        let query = self.sidebar_search.read(cx).value().trim().to_owned();
        let generation = self.search_generation.clone();
        let current = generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.hits.clear();
        self.searching = false;
        self.search_error = None;
        if query.encode_utf16().count() < 2 {
            cx.notify();
            return;
        }
        let Some(path) = self.store.search_path() else {
            return;
        };
        self.searching = true;
        let task = self
            .runtime
            .spawn(search_after_edit(path, query, None, generation, current));
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = view.update(cx, |this, cx| {
                if this.search_generation.load(Ordering::Relaxed) != current {
                    return;
                }
                this.searching = false;
                match result {
                    Ok(hits) => this.hits = hits,
                    Err(e) => this.search_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn locate(
        &mut self,
        thread: Thread,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Thread::Bot(bot) = thread {
            match self.store.on_active_path(thread, id) {
                Ok(false) if self.is_busy(thread) => {
                    self.error = "当前回复结束后即可切换消息版本".into();
                    cx.notify();
                    return false;
                }
                Ok(false) => match self.store.switch_version(bot, id) {
                    Ok(_) => self.refresh_preview(thread),
                    Err(e) => {
                        self.error = e.to_string();
                        cx.notify();
                        return false;
                    }
                },
                Err(e) => {
                    self.error = e.to_string();
                    cx.notify();
                    return false;
                }
                Ok(true) => {}
            }
        }
        match self.store.around(thread, id) {
            Ok((page, index)) => {
                self.select(thread, window, cx);
                if self.selected != Some(thread) {
                    return false;
                }
                let header = usize::from(page.earlier.is_some());
                self.list.reset(page.messages.len() + header);
                self.list.scroll_to(ListOffset {
                    item_ix: index + header,
                    offset_in_item: px(0.),
                });
                self.history = page;
                self.located = Some(id);
            }
            Err(e) => {
                self.error = e.to_string();
                cx.notify();
                return false;
            }
        }
        cx.notify();
        true
    }
    fn refresh_preview(&mut self, thread: Thread) {
        match self.store.sidebar_preview(thread) {
            Ok(Some(text)) => {
                self.previews.insert(thread, text);
            }
            Ok(None) => {
                self.previews.remove(&thread);
            }
            Err(e) => self.error = e.to_string(),
        }
    }
    fn thread_identity(
        &self,
        thread: Option<Thread>,
        name: &str,
        size: f32,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let mascots = thread.and_then(|t| match t {
            Thread::Bot(id) => self.mascots.get(&self.task_owner(id)),
            Thread::Channel(_) => None,
        });
        panel::bot_identity(mascots, name, size, window, cx)
    }

    fn open_created_bot(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        match self
            .store
            .bots()
            .and_then(|bots| Ok((bots, self.store.mascots()?)))
        {
            Ok((bots, mascots)) => {
                self.bots = bots;
                self.mascots = mascots;
                self.select(Thread::Bot(id), window, cx);
            }
            Err(error) => {
                self.error = error.to_string();
                cx.notify();
            }
        }
    }

    fn teammates_working(&self, thread: Thread) -> bool {
        matches!(thread, Thread::Bot(id) if self.tasks.iter().any(|t| t.id == id && t.waiting_for_teammates))
            && !self.is_busy(thread)
            && !self.external_runs.contains_key(&thread)
    }
    fn conversation_row(
        &self,
        id: ElementId,
        thread: Thread,
        name: String,
        window: &Window,
        cx: &App,
    ) -> Button {
        let preview = if self.is_busy(thread) {
            Some("正在回复…".to_owned())
        } else {
            self.previews.get(&thread).cloned()
        };
        let bot_row = matches!(thread, Thread::Bot(_));
        let avatar = self.thread_identity(
            Some(thread),
            name.trim_start_matches("● "),
            if bot_row { 42. } else { 30. },
            window,
            cx,
        );
        let mut content = v_flex().w_full().items_start().child(
            div()
                .w_full()
                .truncate()
                .text_left()
                .when(bot_row, |v| {
                    v.pr(px(28.))
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .font_weight(FontWeight::MEDIUM)
                })
                .child(name),
        );
        if let Some(text) = preview {
            content = content.child(
                div()
                    .w_full()
                    .truncate()
                    .text_xs()
                    .when(bot_row, |v| v.text_size(px(13.)).line_height(px(18.)))
                    .text_color(cx.theme().muted_foreground)
                    .child(text),
            );
        }
        Button::new(id)
            .ghost()
            .selected(self.selected == Some(thread))
            .justify_start()
            .w_full()
            .h(px(if bot_row { 54. } else { 48. }))
            .when(bot_row, |v| v.px(px(5.)).rounded(px(12.)))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .justify_start()
                    .gap_2()
                    .when(bot_row, |v| v.gap(px(7.)))
                    .child(avatar)
                    .child(content.flex_1().min_w_0()),
            )
    }
    fn thread_engine_ready(&self, thread: Thread) -> bool {
        self.provider_ready
            || matches!(thread, Thread::Bot(id)
            if self.store.local_cli_scope(id).ok().flatten().is_some())
    }

    fn panel_cli_scope(&self) -> Option<&'static str> {
        if let Some(blank) = &self.blank_chat {
            return blank.bot_scope;
        }
        let target = match (&self.panel, self.selected) {
            (Some(panel::Detail::DefaultModel(owner, _)), _) => *owner,
            (_, Some(Thread::Bot(thread))) => thread,
            _ => return None,
        };
        self.store.local_cli_scope(target).ok().flatten()
    }
    fn discover(&mut self, cx: &mut Context<Self>) {
        let scope = self.panel_cli_scope();
        let codex = scope == Some(nexmind::codex::SCOPE);
        if self.discovering || (scope.is_none() && !self.provider_ready) {
            return;
        }
        self.discovering = true;
        let epoch = self.discovery_epoch;
        self.provider_status = "正在读取模型…".into();
        let task = if scope == Some(nexmind::claude::SCOPE) {
            self.runtime.spawn(nexmind::claude::model_choices())
        } else if scope == Some(nexmind::cursor::SCOPE) {
            self.runtime.spawn(nexmind::cursor::model_choices())
        } else if scope == Some(nexmind::copilot::SCOPE) {
            self.runtime.spawn(nexmind::copilot::discovered_choices())
        } else if scope == Some(nexmind::opencode::SCOPE) {
            self.runtime.spawn(async {
                Ok(nexmind::opencode::catalog()
                    .await?
                    .1
                    .into_iter()
                    .map(|m| (m.id, m.label))
                    .collect())
            })
        } else {
            let ids = if codex {
                let path = match self.store.codex_path() {
                    Ok(v) => v,
                    Err(e) => {
                        self.provider_status = e.to_string();
                        self.discovering = false;
                        cx.notify();
                        return;
                    }
                };
                self.runtime.spawn(nexmind::codex::models(path))
            } else if scope == Some(nexmind::grok::SCOPE) {
                self.runtime.spawn(async {
                    let row = nexmind::grok::describe(&nexmind::grok::probe_key().await).await;
                    if row["snapshot"]["state"] != "available" {
                        return Err(row["snapshot"]["reason"]
                            .as_str()
                            .unwrap_or("Grok 不可用")
                            .to_owned());
                    }
                    Ok(row["models"]["options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| r["id"].as_str().map(str::to_owned))
                        .collect())
                })
            } else {
                self.runtime
                    .spawn(nexmind::ollama::discover(self.provider.clone()))
            };
            self.runtime.spawn(async move {
                Ok::<_, String>(
                    ids.await
                        .map_err(|e| e.to_string())??
                        .into_iter()
                        .map(|id| (id.clone(), id))
                        .collect::<Vec<_>>(),
                )
            })
        };
        cx.spawn(async move |view, cx| {
            let result = task.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = view.update(cx, |this, cx| {
                if this.discovery_epoch != epoch {
                    return;
                }
                this.discovering = false;
                this.provider_status = match result {
                    Ok(models) => {
                        if scope == Some(nexmind::copilot::SCOPE) && models.is_empty() {
                            if let Ok(saved) = this.store.copilot_picker_cache() {
                                this.models = saved;
                            }
                            if this.models.is_empty() {
                                this.models.push(("auto".into(), "Auto".into()));
                            }
                        } else {
                            if scope == Some(nexmind::copilot::SCOPE)
                                && let Err(error) = this.store.save_copilot_picker(&models)
                            {
                                this.error = error.to_string();
                            }
                            this.models = models;
                        }
                        if this.models.is_empty() {
                            "尚未安装聊天模型".into()
                        } else {
                            String::new()
                        }
                    }
                    Err(e)
                        if scope == Some(nexmind::copilot::SCOPE)
                            && e == nexmind::copilot::LOGIN_REQUIRED =>
                    {
                        e
                    }
                    Err(e) => {
                        if scope != Some(nexmind::copilot::SCOPE) {
                            this.models.clear();
                        }
                        format!(
                            "{} 不可用：{e}",
                            panel::engine_label(scope, this.provider.label())
                        )
                    }
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn request_reply(&mut self, id: Thread, mut remaining: VecDeque<Turn>, cx: &mut Context<Self>) {
        if (!self.provider_ready
            && !remaining.front().is_some_and(|t| {
                self.thread_engine_ready(match id {
                    Thread::Bot(_) => id,
                    Thread::Channel(_) => Thread::Bot(t.bot),
                })
            }))
            || self.pending.contains_key(&id)
        {
            return;
        }
        self.failures.remove(&id);
        remaining.retain(|t| self.bots.iter().any(|b| b.0 == t.bot));
        if let Thread::Channel(room) = id {
            while remaining
                .front()
                .is_some_and(|t| self.member_held(room, t.bot))
            {
                let skipped = remaining.pop_front().expect("held front");
                if let Err(e) = self.store.note_missed(room, skipped.bot) {
                    self.error = e.to_string();
                    cx.notify();
                    return;
                }
            }
        }
        let Some(speaker) = remaining.pop_front() else {
            self.schedule_waiting(id, cx);
            return;
        };
        self.launch_reply(id, speaker, remaining, None, cx);
    }
    fn launch_reply(
        &mut self,
        id: Thread,
        speaker: Turn,
        mut remaining: VecDeque<Turn>,
        reserved: Option<nexmind::jobs::RunningTurn>,
        cx: &mut Context<Self>,
    ) {
        self.failures.remove(&id);
        let run = match reserved {
            Some(value) => value,
            None => match self.store.start_turn(id, speaker) {
                Ok(value) => value,
                Err(e) => {
                    remaining.push_front(speaker);
                    self.failures.insert(id, (e.to_string(), remaining));
                    cx.notify();
                    return;
                }
            },
        };
        // Starting the run clears an activity snooze in SQLite. Our own write
        // does not advance data_version on this connection.
        if let Thread::Bot(thread) = id
            && let Some(task) = self.tasks.iter_mut().find(|task| task.id == thread)
            && task.snoozed == Some(0.)
        {
            task.snoozed = None;
        }
        self.stalls.remove(&id);
        let setup = (|| {
            let owner = match id {
                Thread::Bot(thread) => thread,
                Thread::Channel(_) => speaker.bot,
            };
            let scope = self
                .store
                .model_scope(owner, &self.provider)
                .map_err(|e| e.to_string())?;
            let model = self
                .store
                .scoped_model(owner, scope)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| {
                    let name = self
                        .bots
                        .iter()
                        .find(|(bot, _)| *bot == speaker.bot)
                        .map(|(_, name)| name.as_str())
                        .unwrap_or("机器人");
                    format!("请先为 {name} 选择模型")
                })?;
            let history = match id {
                Thread::Bot(bot) => self.store.prompt_at_leaf(bot),
                Thread::Channel(room) => self
                    .store
                    .room_turn_prompt(room, speaker)
                    .map(|prompt| (prompt, None)),
            };
            let (prompt, anchor) = history.map_err(|e| e.to_string())?;
            let limit = match id {
                Thread::Channel(id) => Some(self.store.room_limit(id).map_err(|e| e.to_string())?),
                Thread::Bot(_) => None,
            };
            let cli = self
                .store
                .codex_turn(id, speaker.bot, anchor)
                .map_err(|e| e.to_string())?;
            Ok::<_, String>((model, prompt, anchor, limit, cli, scope.to_owned()))
        })();
        let (model, prompt, anchor, limit, cli, scope) = match setup {
            Ok(value) => value,
            Err(e) => {
                if let Err(err) = self.store.settle_turn_with_reason(
                    run,
                    None,
                    nexmind::jobs::End::Failed,
                    "",
                    Some(&e),
                ) {
                    self.error = err.to_string();
                }
                self.refresh_open_routines(cx);
                remaining.push_front(speaker);
                self.failures.insert(id, (e, remaining));
                cx.notify();
                return;
            }
        };
        if let Thread::Bot(task) = id
            && let Some(t) = self.tasks.iter_mut().find(|t| t.id == task)
            && t.snoozed == Some(0.)
        {
            t.snoozed = None;
        }
        let source = if scope == nexmind::cursor::SCOPE {
            nexmind::cursor::start(
                &self.runtime,
                model,
                prompt,
                limit,
                run.tools(self.store.search_path()),
                anchor,
            )
        } else if scope == nexmind::copilot::SCOPE {
            nexmind::copilot::start(
                &self.runtime,
                model,
                prompt,
                limit,
                run.tools(self.store.search_path()),
                anchor,
            )
        } else if scope == nexmind::opencode::SCOPE {
            nexmind::opencode::start(
                &self.runtime,
                model,
                prompt,
                limit,
                run.tools(self.store.search_path()),
                anchor,
            )
        } else if scope == nexmind::grok::SCOPE {
            nexmind::grok::start(
                &self.runtime,
                model,
                prompt,
                limit,
                run.tools(self.store.search_path()),
                anchor,
            )
        } else if scope == nexmind::claude::SCOPE {
            nexmind::claude::start(
                &self.runtime,
                model,
                prompt,
                limit,
                run.tools(self.store.search_path()),
                anchor,
            )
        } else if let Some(cli) = cli {
            cli.start(
                &self.runtime,
                model,
                prompt,
                run.tools(self.store.search_path()),
                limit,
            )
        } else {
            nexmind::ollama::start_conversation_reply(
                &self.runtime,
                self.provider.clone(),
                model,
                prompt,
                limit,
                run.tools(self.store.search_path()),
            )
        };
        let mut events = nexmind::live_output::publish(
            &self.runtime,
            self.store.search_path(),
            run.id(),
            source,
        );
        let reader = cx.spawn(async move |view, cx| {
            while let Some(event) = events.recv().await {
                match event {
                    event @ (nexmind::ollama::ReplyEvent::Text(_)
                    | nexmind::ollama::ReplyEvent::ReplaceText(_)) => {
                        if view
                            .update(cx, |this, cx| {
                                if let Some(reply) = this.pending.get_mut(&id) {
                                    match event {
                                        nexmind::ollama::ReplyEvent::Text(delta) => {
                                            reply.text.push_str(&delta)
                                        }
                                        nexmind::ollama::ReplyEvent::ReplaceText(body) => {
                                            reply.text = body
                                        }
                                        _ => unreachable!(),
                                    }
                                    cx.notify();
                                }
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    nexmind::ollama::ReplyEvent::End(result) => {
                        let _ = view.update(cx, |this, cx| this.finish_reply(id, result, cx));
                        return;
                    }
                }
            }
            let _ = view.update(cx, |this, cx| {
                this.finish_reply(id, Err("回复任务已中断".into()), cx)
            });
        });
        self.pending.insert(
            id,
            ActiveReply {
                run,
                stopped: false,
                anchor,
                speaker,
                remaining,
                text: String::new(),
                _reader: reader,
            },
        );
        cx.notify();
    }

    fn finish_reply(
        &mut self,
        id: Thread,
        result: Result<(), nexmind::ollama::ReplyError>,
        cx: &mut Context<Self>,
    ) {
        self.load_feed(true, cx);
        let Some(mut active) = self.pending.remove(&id) else {
            return;
        };
        use nexmind::jobs::End;
        let end = if active.stopped {
            End::Stopped
        } else if let Err(nexmind::ollama::ReplyError::Idle(n)) = &result {
            End::TimedOut(*n)
        } else if result.is_err() {
            End::Failed
        } else {
            End::Completed
        };
        let run_id = active.run.id();
        let end = match self.store.settle_turn_with_reason(
            active.run,
            active.anchor,
            end,
            &active.text,
            result.as_ref().err().map(ToString::to_string).as_deref(),
        ) {
            Ok(end) => end,
            Err(e) => {
                self.error = e.to_string();
                cx.notify();
                return;
            }
        };
        self.refresh_open_routines(cx);
        if let Err(e) = self.refresh_inbox() {
            self.error = e.to_string();
        }
        let result = if end == End::Stopped {
            if let Thread::Channel(room) = id
                && self.store.held_interrupt(run_id).unwrap_or(false)
            {
                let _ = self.store.note_missed(room, active.speaker.bot);
                if let Ok(held) = self.store.room_holds() {
                    self.held = held;
                }
            } else {
                active.remaining.clear();
            }
            Ok(())
        } else {
            result
        };
        self.refresh_waiting();
        // A handoff can enqueue a turn in a different DM in the same commit.
        // Our own connection's write need not wake the external-change watcher.
        for &waiting in self.waiting.keys() {
            if waiting != id && matches!(waiting, Thread::Bot(_)) {
                self.schedule_waiting(waiting, cx);
            }
        }
        if matches!(id, Thread::Bot(_)) {
            match self.refresh_direct_reads() {
                Ok(()) => (),
                Err(e) => self.error = e.to_string(),
            }
        } else {
            match self.store.room_threads() {
                Ok(tasks) => self.room_tasks = tasks,
                Err(e) => self.error = e.to_string(),
            }
        }
        match result {
            Ok(()) if !active.text.trim().is_empty() => {
                if self.selected == Some(id) {
                    match self.store.history(id, None) {
                        Ok(page) => {
                            self.reset_history_tail(
                                page.messages.len() + usize::from(page.earlier.is_some()),
                            );
                            self.history = page;
                        }
                        Err(e) => self.error = e.to_string(),
                    }
                }
                if self.selected == Some(id) {
                    self.located = None;
                }
                self.refresh_preview(id);
                self.request_reply(id, active.remaining, cx);
            }
            Ok(()) => {
                if end == End::Stopped {
                    self.show_dispatch(id);
                    self.request_reply(id, active.remaining, cx);
                } else {
                    self.schedule_waiting(id, cx);
                }
            }
            Err(e) => {
                active.remaining.push_front(active.speaker);
                if let End::TimedOut(minutes) = end {
                    self.stalls.insert(id, (active.speaker.bot, minutes));
                    self.show_dispatch(id);
                } else {
                    self.failures.insert(id, (e.to_string(), active.remaining));
                }
                self.schedule_waiting(id, cx);
            }
        }
        cx.notify();
    }
    fn load_earlier(&mut self, thread: Thread, cursor: i64, cx: &mut Context<Self>) {
        if self.selected != Some(thread) || self.history.earlier != Some(cursor) {
            return;
        }
        match self.store.history(thread, Some(cursor)) {
            Ok(mut page) => {
                let inserted = page.messages.len() + usize::from(page.earlier.is_some());
                self.list.splice(0..1, inserted);
                page.messages.append(&mut self.history.messages);
                self.history = page;
                self.error.clear();
            }
            Err(err) => self.error = err.to_string(),
        }
        cx.notify();
    }

    fn refresh_direct_reads(&mut self) -> rusqlite::Result<()> {
        self.tasks = self.store.direct_tasks()?;
        self.flags = self.store.sidebar_flags()?;
        self.refresh_inbox()?;
        Ok(())
    }
    fn refresh_approvals(&mut self, cx: &mut Context<Self>) -> rusqlite::Result<()> {
        let pending = self
            .selected
            .map(|id| self.store.pending_codex_command_snapshot(id))
            .transpose()?
            .unwrap_or_default();
        if pending != self.observed_approvals
            || (self.approval_refresh.is_none() && !pending.is_empty())
        {
            self.approval_refresh = pending.iter().map(|row| row.2).min().map(|expiry| {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                let delay =
                    std::time::Duration::from_secs(expiry.max(0) as u64).saturating_sub(now);
                cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = view.update(cx, |chat, cx| {
                        chat.approval_refresh = None;
                        if let Err(e) = chat.refresh_approvals(cx) {
                            chat.error = e.to_string();
                            cx.notify();
                        }
                    });
                })
            });
            self.observed_approvals = pending;
            cx.notify();
        }
        Ok(())
    }
    fn select(&mut self, id: Thread, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_options.clear();
        self.select_view(id, true, window, cx);
    }
    fn select_view(
        &mut self,
        id: Thread,
        transcript: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected != Some(id) || self.blank_chat.is_some() {
            if !self.leave_bot_settings(window, cx) {
                return;
            }
            self.finish_hero(true, false, window, cx);
            if !self.flush_memory(window, cx) {
                return;
            }
            self.discovery_epoch = self.discovery_epoch.wrapping_add(1);
            self.discovering = false;
            self.models.clear();
            self.provider_status.clear();
        }
        self.blank_chat = None;
        self.inbox.open = false;
        self.routine_page = None;
        self.map_page = None;
        if transcript && let Err(e) = self.store.seen_thread_news(id) {
            self.error = e.to_string();
        }
        let reading_feed = match (self.feed.as_ref(), id) {
            (Some(f), Thread::Channel(n)) => {
                self.store.room_owner(n).is_ok_and(|room| room == f.room)
            }
            _ => false,
        };
        if reading_feed
            && let Thread::Channel(n) = id
            && let Some(f) = &mut self.feed
        {
            f.open = Some(n);
        }
        if !reading_feed {
            self.exit_feed(cx);
        }
        if let Thread::Channel(n) = id {
            match self
                .store
                .room_owner(n)
                .and_then(|room| {
                    if transcript {
                        self.store.read_room_thread(n)?;
                    }
                    if reading_feed || !transcript {
                        Ok(())
                    } else {
                        self.store.select_room_thread(room, n)
                    }
                })
                .and_then(|()| self.store.room_threads())
            {
                Ok(tasks) => self.room_tasks = tasks,
                Err(e) => {
                    self.error = e.to_string();
                    cx.notify();
                    return;
                }
            }
        }
        if let Thread::Bot(thread) = id {
            let updated = self
                .store
                .direct_owner(thread)
                .and_then(|owner| {
                    self.store.select_task(owner, thread)?;
                    if transcript {
                        self.store.direct_read(
                            owner,
                            Some(thread),
                            nexmind::direct_reads::ReadAction::Read,
                            None,
                        )?;
                    }
                    self.flags = self.store.sidebar_flags()?;
                    self.refresh_inbox()?;
                    Ok(())
                })
                .and_then(|()| self.store.direct_tasks());
            match updated {
                Ok(tasks) => self.tasks = tasks,
                Err(e) => {
                    self.error = e.to_string();
                    cx.notify();
                    return;
                }
            }
        }
        let next_draft = if self.selected != Some(id) {
            match self.flush_draft(cx).and_then(|()| self.store.draft(id)) {
                Ok(text) => Some(text),
                Err(e) => {
                    self.error = e.to_string();
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let history = self
            .store
            .history(id, None)
            .and_then(|page| Ok((page, self.store.pinned_message(id)?)));
        if self.selected != Some(id)
            && let Thread::Channel(channel_id) = id
        {
            match self.store.channel(channel_id) {
                Ok(channel) => {
                    self.instructions
                        .update(cx, |s, cx| s.set_value(channel.instructions, window, cx));
                    self.folder
                        .update(cx, |s, cx| s.set_value(channel.folder, window, cx));
                    self.members = channel.members;
                    match self.store.turns_per_member(channel_id) {
                        Ok(value) => self.turns = value,
                        Err(e) => {
                            self.error = e.to_string();
                            cx.notify();
                            return;
                        }
                    }
                    match self.store.room_policy(channel_id) {
                        Ok(policy) => self.policy = policy,
                        Err(e) => {
                            self.error = e.to_string();
                            cx.notify();
                            return;
                        }
                    }
                }
                Err(e) => {
                    self.error = e.to_string();
                    cx.notify();
                    return;
                }
            }
        }
        match history {
            Ok((history, pin)) => {
                self.pinned = pin;
                self.narrow_sidebar = false;
                if let Some(text) = next_draft {
                    self.raw_messages.clear();
                    self.expanded_galleries.clear();
                    self.panel = None;
                    self.find = None;
                    self.profile = None;
                    self.saved_draft = text.clone();
                    self.draft
                        .update(cx, |state, cx| state.set_value(text, window, cx));
                }
                self.model = match id {
                    Thread::Bot(bot) => match self
                        .store
                        .model_scope(bot, &self.provider)
                        .and_then(|scope| self.store.scoped_model(bot, scope))
                    {
                        Ok(m) => m,
                        Err(e) => {
                            self.error = e.to_string();
                            cx.notify();
                            return;
                        }
                    },
                    Thread::Channel(_) => None,
                };
                self.located = None;
                if transcript && self.selected != Some(id) && self.panel.is_none() {
                    self.draft.focus_handle(cx).focus(window);
                }
                self.selected = Some(id);
                self.observed_approvals.clear();
                self.approval_refresh = None;
                self.update_composer_recipient(id, window, cx);
                self.bubble_color = match id {
                    Thread::Bot(bot) => self.store.bot_color(self.task_owner(bot)).ok(),
                    Thread::Channel(_) => None,
                };
                if let Err(e) = self.store.refresh_live_text(
                    self.external_runs.get(&id).copied(),
                    &mut self.external_text,
                ) {
                    self.error = e.to_string();
                }
                self.reset_history_tail(
                    history.messages.len() + usize::from(history.earlier.is_some()),
                );
                self.history = history;
                self.error.clear();
                if let Err(e) = self.refresh_approvals(cx) {
                    self.error = e.to_string();
                }
                self.refresh_preview(id);
            }
            Err(e) => self.error = e.to_string(),
        }
        cx.notify();
    }
}

impl Render for Chat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.task_deadline(cx);
        let replying = self
            .selected
            .is_some_and(|thread| self.show_reply_hint(thread));
        if self.reply_hint != replying {
            self.reply_hint = replying;
            self.apply_composer_hint(window, cx);
        }
        let narrow = window.viewport_size().width < px(768.);
        if !self.inbox.open
            && self.routine_page.is_none()
            && self.map_page.is_none()
            && self.panel.is_none()
            && self.blank_chat.is_none()
            && self.previous_narrow.replace(narrow) == Some(!narrow)
        {
            let restore_opener = self.panel_opener.is_focused(window);
            if narrow && let Some(room) = self.feed.as_ref().map(|f| f.room) {
                let shared = self
                    .room_tasks
                    .iter()
                    .find(|t| t.room == room && t.selected)
                    .map_or(room, |t| t.id);
                self.exit_feed(cx);
                self.select(Thread::Channel(shared), window, cx);
                if restore_opener {
                    self.panel_opener.focus(window);
                }
            } else if !narrow
                && let Some(Thread::Channel(thread)) = self.selected
                && let Some(room) = self
                    .room_tasks
                    .iter()
                    .find(|t| t.id == thread)
                    .map(|t| t.room)
            {
                self.show_room(room, window, cx);
                if restore_opener {
                    self.panel_opener.focus(window);
                }
            }
        }
        let reading_tail = self.blank_chat.is_none()
            && self.routine_page.is_none()
            && self.map_page.is_none()
            && window.is_window_active()
            && !self.inbox.open
            && self.panel.is_none()
            && !(narrow && self.narrow_sidebar)
            && self.located.is_none()
            && self.history_at_tail();
        if reading_tail
            && let Some(Thread::Bot(id)) = self.selected
            && let Some(last) = self.history.messages.last()
            && let Some(t) = self.tasks.iter().find(|t| {
                t.id == id
                    && !t.held
                    && t.tail == Some(last.id)
                    && (t.unread || t.read_cursor != t.tail)
            })
        {
            if let Err(e) = self
                .store
                .direct_read(
                    t.bot,
                    Some(id),
                    nexmind::direct_reads::ReadAction::Seen,
                    Some(last.id),
                )
                .and_then(|()| self.refresh_direct_reads())
            {
                self.error = e.to_string();
            }
        }
        if self.routine_page.is_none()
            && self.map_page.is_none()
            && window.is_window_active()
            && !self.inbox.open
            && self.panel.is_none()
            && !(narrow && self.narrow_sidebar)
            && self.located.is_none()
            && let Some(Thread::Channel(id)) = self.selected
            && self.feed.as_ref().is_none_or(|f| f.open == Some(id))
            && let Some(last) = self.history.messages.last()
            && self.history_at_tail()
            && let Some(task) = self
                .room_tasks
                .iter_mut()
                .find(|t| t.id == id && t.unread && t.tail == Some(last.id))
        {
            match self.store.read_displayed_room_tail(id, last.id) {
                Ok(Some(cursor)) => {
                    task.unread = false;
                    task.cursor = Some(cursor);
                }
                Ok(None) => (),
                Err(e) => self.error = e.to_string(),
            }
        }
        let show_sidebar = !narrow
            || ((self.narrow_sidebar || self.selected.is_none())
                && self.panel.is_none()
                && !self.inbox.open);
        let corner_button = |id, icon| {
            Button::new(id)
                .with_size(px(36.))
                .w(px(36.))
                .h(px(36.))
                .rounded(px(18.))
                .custom(
                    gpui_component::button::ButtonCustomVariant::new(cx)
                        .color(cx.theme().background)
                        .hover(cx.theme().muted)
                        .active(cx.theme().secondary),
                )
                .child(gpui_component::Icon::new(icon).with_size(px(16.)))
        };
        let advanced_sidebar = self.advanced_sidebar;
        let mut sidebar = v_flex()
            .when(narrow, |s| s.w_full())
            .when(!narrow, |s| s.w(px(280.)))
            .flex_shrink_0()
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .h_full()
            .p_3()
            .gap_2()
            .bg(cx.theme().sidebar)
            .child(
                h_flex()
                    .gap(px(8.))
                    .pr(px(4.))
                    .child(div().flex_1().when(advanced_sidebar, |slot| {
                        slot.child(self.appearance_menu(false, cx))
                    }))
                    .child(
                        div()
                            .id("sidebar-search-opener")
                            .track_focus(&self.sidebar_search_toggle)
                            .key_context("SidebarSearchToggle")
                            .on_action(cx.listener(|this, _: &ToggleSidebarSearch, w, cx| {
                                this.toggle_sidebar_search(w, cx)
                            }))
                            .child(
                                corner_button(
                                    "sidebar-search-toggle",
                                    gpui_component::IconName::Search,
                                )
                                .tooltip("搜索会话")
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.toggle_sidebar_search(w, cx)),
                                ),
                            ),
                    )
                    .child(
                        corner_button("new-conversation", gpui_component::IconName::Plus)
                            .tooltip("新建机器人或频道")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.creating = !this.creating;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.sidebar_search_open, |s| {
                s.child(
                    h_flex()
                        .key_context("SidebarSearch")
                        .track_focus(&self.sidebar_search_group)
                        .on_action(cx.listener(|this, _: &ToggleSidebarSearch, w, cx| {
                            this.toggle_sidebar_search(w, cx)
                        }))
                        .h(px(34.))
                        .flex_shrink_0()
                        .gap_2()
                        .pl(px(12.))
                        .pr(px(6.))
                        .rounded_full()
                        .border_1()
                        .border_color(if self.sidebar_search_group.contains_focused(window, cx) {
                            cx.theme().ring
                        } else {
                            cx.theme().sidebar_border
                        })
                        .child(
                            gpui_component::Icon::new(gpui_component::IconName::Search)
                                .with_size(px(15.))
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.sidebar_search).appearance(false)),
                        )
                        .child(
                            Button::new("close-sidebar-search")
                                .ghost()
                                .with_size(px(24.))
                                .rounded_full()
                                .icon(gpui_component::IconName::Close)
                                .tooltip("关闭搜索")
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.toggle_sidebar_search(w, cx)),
                                ),
                        ),
                )
            });
        if narrow && self.selected.is_some() {
            sidebar = sidebar.child(
                Button::new("back-to-chat")
                    .ghost()
                    .label("返回会话")
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.narrow_sidebar = false;
                        this.draft.focus_handle(cx).focus(w);
                        cx.notify();
                    })),
            );
        }
        if self.creating {
            sidebar = sidebar.child(Input::new(&self.name)).child(
                Button::new("create")
                    .label("创建机器人")
                    .on_click(cx.listener(|this, _, w, cx| {
                        let name = this.name.read(cx).value().to_string();
                        if name.trim().is_empty() {
                            return;
                        }
                        match this.store.create_bot(&name) {
                            Ok(id) => {
                                this.name.update(cx, |s, cx| s.set_value("", w, cx));
                                this.creating = false;
                                this.sidebar_search
                                    .update(cx, |s, cx| s.set_value("", w, cx));
                                this.open_created_bot(id, w, cx);
                            }
                            Err(e) => {
                                this.error = e.to_string();
                                cx.notify();
                            }
                        }
                    })),
            );
            sidebar = sidebar.child(Button::new("create-room").label("创建频道").on_click(
                cx.listener(|this, _, w, cx| {
                    let name = this.name.read(cx).value().trim().to_string();
                    if name.is_empty() {
                        return;
                    }
                    let channel = nexmind::channel::Channel {
                        name: name.clone(),
                        instructions: String::new(),
                        folder: String::new(),
                        members: vec![],
                    };
                    match this.store.create_channel(&channel) {
                        Ok(id) => {
                            this.channels.push((id, name));
                            this.name.update(cx, |s, cx| s.set_value("", w, cx));
                            this.creating = false;
                            this.sidebar_search
                                .update(cx, |s, cx| s.set_value("", w, cx));
                            this.show_room(id, w, cx);
                        }
                        Err(e) => {
                            this.error = e.to_string();
                            cx.notify();
                        }
                    }
                }),
            ));
            sidebar = sidebar
                .child(
                    Button::new("import-template")
                        .label("导入模板…")
                        .on_click(cx.listener(|c, _, w, cx| c.open_import(w, cx))),
                )
                .child(
                    Button::new("save-private-backup")
                        .label("导出团队备份…")
                        .on_click(cx.listener(|c, _, w, cx| c.export_team_backup(w, cx))),
                )
                .child(
                    Button::new("restore-private-backup")
                        .label("导入团队备份…")
                        .on_click(cx.listener(|c, _, w, cx| c.choose_backup(w, cx))),
                )
                .child(
                    Button::new("new-department")
                        .label("新建部门…")
                        .on_click(cx.listener(|c, _, w, cx| c.edit_members(None, w, cx))),
                );
        }
        let input = self.sidebar_search.read(cx).value();
        let typed_query = input.trim();
        let query = typed_query.to_lowercase();
        let mut rows = v_flex()
            .id("sidebar-rows")
            .gap_1()
            .flex_1()
            .overflow_y_scroll();
        if query.is_empty() {
            rows = rows.child(div().pt(px(8.)).child(self.inbox_button(cx)));
            if let Some(list) = self.attention_sidebar(cx) {
                rows = rows.child(list);
            }
        }
        let mut matches = 0;
        let mut title = "选择会话".to_owned();
        let mut grouped = std::collections::BTreeMap::<i64, Vec<AnyElement>>::new();
        for (id, name) in &self.bots {
            let id = *id;
            let thread = self.sidebar_thread(id);
            if self.selected == Some(thread) {
                title = name.clone();
            }
            let section = self.teams.owners.get(&Thread::Bot(id)).copied();
            let match_bot =
                name.to_lowercase().contains(&query) || self.team_matches(section, &query);
            if !match_bot
                && !self
                    .tasks
                    .iter()
                    .any(|t| t.bot == id && t.title.to_lowercase().contains(&query))
                && !self
                    .tree
                    .folders
                    .iter()
                    .any(|p| p.bot == id && p.name.to_lowercase().contains(&query))
            {
                continue;
            }
            matches += 1;
            let items = grouped.entry(section.unwrap_or(0)).or_default();
            if self.team_hidden(section, &query) {
                continue;
            }
            let flags = self.flags.get(&id).copied().unwrap_or_default();
            let selected_unread = self
                .tasks
                .iter()
                .any(|t| t.bot == id && t.selected && t.unread);
            let label = if flags.unread {
                format!("● {name}")
            } else {
                name.clone()
            };
            let view = cx.weak_entity();
            let button = self
                .conversation_row(("bot", id as usize).into(), thread, label, window, cx)
                .on_click(cx.listener(move |this, _, w, cx| this.select(thread, w, cx)));
            let last = self.bots.len() <= 1;
            let has_children = !query.is_empty()
                || self.tasks.iter().any(|task| {
                    task.bot == id
                        && !task.main
                        && task.user_owned
                        && task.archived.is_none()
                        && !task_state::snoozed(task)
                })
                || self.tree.folders.iter().any(|folder| folder.bot == id);
            let row = h_flex()
                .relative()
                .group("sidebar-bot")
                .child(div().flex_1().min_w_0().child(button))
                .when(has_children || !narrow, |row| {
                    let control = if has_children {
                        self.bot_disclosure(id, cx)
                    } else {
                        Button::new(("bot-new-thread", id as usize))
                            .compact()
                            .ghost()
                            .icon(gpui_component::IconName::Plus)
                            .tooltip("新建会话")
                            .on_click(cx.listener(move |chat, _, w, cx| {
                                cx.stop_propagation();
                                chat.quick_task(id, None, w, cx);
                            }))
                    };
                    row.child(
                        div()
                            .absolute()
                            .occlude()
                            .right(px(if narrow { 3. } else { 30. }))
                            .when(narrow, |v| v.bottom(px(6.)))
                            .when(!narrow, |v| v.top(px(6.)))
                            .when(
                                !narrow
                                    && self.selected != Some(thread)
                                    && !self.tree.expanded.contains(&id),
                                |v| v.opacity(0.).group_hover("sidebar-bot", |s| s.opacity(1.)),
                            )
                            .child(control.w(px(24.)).h(px(24.))),
                    )
                })
                .context_menu(move |menu, _, _| {
                    let pin = view.clone();
                    let mark = view.clone();
                    let duplicate = view.clone();
                    let edit = view.clone();
                    let task = view.clone();
                    let folder = view.clone();
                    menu.item(
                        PopupMenuItem::new(if flags.pinned {
                            "取消置顶"
                        } else {
                            "置顶"
                        })
                        .on_click(move |_, _, cx| {
                            let _ = pin.update(cx, |this, cx| {
                                match this
                                    .store
                                    .pin_bot(id, !flags.pinned)
                                    .and_then(|()| this.store.bots())
                                {
                                    Ok(bots) => {
                                        this.flags.entry(id).or_default().pinned = !flags.pinned;
                                        this.bots = bots;
                                    }
                                    Err(e) => this.error = e.to_string(),
                                }
                                cx.notify();
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new(if selected_unread {
                            "标为已读"
                        } else {
                            "标为未读"
                        })
                        .on_click(move |_, _, cx| {
                            let _ = mark.update(cx, |this, cx| {
                                match this
                                    .store
                                    .mark_unread(id, !selected_unread)
                                    .and_then(|()| this.refresh_direct_reads())
                                {
                                    Ok(()) => (),
                                    Err(e) => this.error = e.to_string(),
                                }
                                cx.notify();
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new("新建会话").on_click(move |_, window, cx| {
                            let _ =
                                task.update(cx, |chat, cx| chat.quick_task(id, None, window, cx));
                        }),
                    )
                    .item(
                        PopupMenuItem::new("新建文件夹").on_click(move |_, window, cx| {
                            let _ = folder
                                .update(cx, |chat, cx| chat.project_dialog(id, None, window, cx));
                        }),
                    )
                    .item(
                        PopupMenuItem::new("编辑资料").on_click(move |_, window, cx| {
                            let _ = edit.update(cx, |this, cx| {
                                if this.selected != Some(thread) {
                                    this.select(thread, window, cx);
                                }
                                if this.selected == Some(thread)
                                    && this.open_details(thread, window, cx)
                                {
                                    this.edit_details(id, window, cx);
                                }
                                cx.notify();
                            });
                        }),
                    )
                    .item(PopupMenuItem::new("复制").on_click(move |_, window, cx| {
                        let _ = duplicate.update(cx, |this, cx| {
                            match this.store.duplicate_bot(id) {
                                Ok((copy, _)) => {
                                    this.open_created_bot(copy, window, cx);
                                }
                                Err(e) => this.error = e.to_string(),
                            }
                            cx.notify();
                        });
                    }))
                    .item({
                        let archive = view.clone();
                        PopupMenuItem::new("归档机器人").disabled(last).on_click(
                            move |_, window, cx| {
                                let _ = archive
                                    .update(cx, |chat, cx| chat.confirm_archive(id, window, cx));
                            },
                        )
                    })
                });
            let pinned = flags.pinned;
            let drag = order::DraggedBot {
                id,
                name: name.clone(),
                pinned,
            };
            items.push(
                div()
                    .id(("bot-menu", id as usize))
                    .child(row)
                    .on_drag(drag, |value, _, _, cx| cx.new(|_| value.clone()))
                    .drag_over::<order::DraggedBot>(move |style, value, _, cx| {
                        if value.id != id && value.pinned == pinned {
                            style.bg(cx.theme().sidebar_accent)
                        } else {
                            style
                        }
                    })
                    .on_drop(cx.listener(move |chat, source: &order::DraggedBot, _, cx| {
                        chat.move_bot(source.id, id, cx)
                    }))
                    .into_any_element(),
            );
            if has_children && (self.tree.expanded.contains(&id) || !query.is_empty()) {
                items.push(
                    self.project_rows(id, if match_bot { "" } else { &query }, cx)
                        .into_any_element(),
                );
            }
        }
        for (id, name) in &self.channels {
            let room = *id;
            let thread = self.room_sidebar_thread(room);
            if self.selected == Some(thread) {
                title = name.clone();
            }
            let section = self.teams.owners.get(&Thread::Channel(room)).copied();
            let match_room =
                name.to_lowercase().contains(&query) || self.team_matches(section, &query);
            if !match_room
                && !self
                    .room_tasks
                    .iter()
                    .any(|t| t.room == *id && t.title.to_lowercase().contains(&query))
            {
                continue;
            }
            matches += 1;
            let items = grouped.entry(section.unwrap_or(0)).or_default();
            if self.team_hidden(section, &query) {
                continue;
            }
            let label = if self.room_tasks.iter().any(|t| t.room == room && t.unread) {
                format!("● {name}")
            } else {
                name.clone()
            };
            items.push(
                self.conversation_row(("channel", *id as usize).into(), thread, label, window, cx)
                    .on_click(cx.listener(move |this, _, w, cx| this.show_room(room, w, cx)))
                    .into_any_element(),
            );
            if self.selected == Some(thread) || !query.is_empty() {
                let mut list = v_flex()
                    .ml_3()
                    .pl_2()
                    .border_l_1()
                    .border_color(cx.theme().sidebar_border);
                for t in self.room_tasks.iter().filter(|t| {
                    t.room == *id
                        && (match_room || t.title.to_lowercase().contains(&query))
                        && (t.archived.is_none()
                            || !query.is_empty()
                            || Some(Thread::Channel(t.id)) == self.selected)
                }) {
                    list = list.child(self.room_thread_row(t, cx));
                }
                items.push(list.into_any_element());
            }
        }
        for id in self.teams.groups.keys() {
            if query.is_empty() || self.team_matches(Some(*id), &query) {
                if !grouped.contains_key(id) {
                    matches += 1;
                }
                grouped.entry(*id).or_default();
            }
        }
        for (team, items) in grouped {
            if let Some(group) = self.teams.groups.get(&team) {
                rows = rows.child(self.team_header(team, group, !query.is_empty(), window, cx));
            }
            rows = rows.child(
                v_flex()
                    .gap(px(2.))
                    .when(team == 0 && query.is_empty(), |list| list.pt(px(8.)))
                    .children(items),
            );
        }
        if typed_query.encode_utf16().count() >= 2 {
            let limit_suffix = if self.hits.len() == 40 { "+" } else { "" };
            rows = rows.child(if self.searching || self.search_error.is_some() {
                "消息".to_owned()
            } else {
                format!("消息 · {}{limit_suffix}", self.hits.len())
            });
            if let Some(error) = &self.search_error {
                rows = rows.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(format!("无法搜索：{error}")),
                );
            } else if !self.searching && self.hits.is_empty() {
                rows = rows.child(
                    div()
                        .text_sm()
                        .child(format!("没有匹配“{typed_query}”的消息")),
                );
            }
            for hit in &self.hits {
                let (thread, id) = (hit.thread, hit.message);
                rows = rows.child(
                    Button::new((
                        if matches!(thread, Thread::Bot(_)) {
                            "search-bot"
                        } else {
                            "search-room"
                        },
                        id as usize,
                    ))
                    .ghost()
                    .w_full()
                    .h(px(if hit.on_active_path { 50. } else { 66. }))
                    .justify_start()
                    .child(
                        h_flex()
                            .w_full()
                            .items_start()
                            .gap(px(10.))
                            .child(match thread {
                                Thread::Bot(_) => {
                                    self.thread_identity(Some(thread), &hit.name, 26., window, cx)
                                }
                                Thread::Channel(_) => h_flex()
                                    .size(px(26.))
                                    .flex_shrink_0()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(cx.theme().muted)
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("#")
                                    .into_any_element(),
                            })
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_left()
                                                    .text_sm()
                                                    .truncate()
                                                    .child({
                                                        let from = hit
                                                            .speaker
                                                            .as_ref()
                                                            .unwrap_or(&hit.name);
                                                        match &hit.task {
                                                            Some(task) => {
                                                                format!("{from} · {task}")
                                                            }
                                                            None => from.clone(),
                                                        }
                                                    }),
                                            )
                                            .when_some(
                                                hit.at.and_then(
                                                    chrono::DateTime::from_timestamp_millis,
                                                ),
                                                |row, at| {
                                                    row.child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .text_xs()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(
                                                                at.with_timezone(&chrono::Local)
                                                                    .format("%H:%M")
                                                                    .to_string(),
                                                            ),
                                                    )
                                                },
                                            ),
                                    )
                                    .child(div().w_full().text_xs().text_left().truncate().child(
                                        StyledText::new(hit.snippet.clone()).with_highlights([(
                                            hit.snippet_match.clone(),
                                            HighlightStyle {
                                                background_color: Some(
                                                    cx.theme().primary.opacity(0.25),
                                                ),
                                                ..Default::default()
                                            },
                                        )]),
                                    ))
                                    .when(!hit.on_active_path, |row| {
                                        row.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("其他版本"),
                                        )
                                    }),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.locate(thread, id, w, cx) {
                            this.sidebar_search_open = false;
                            this.sidebar_search
                                .update(cx, |s, cx| s.set_value("", w, cx));
                            cx.notify();
                        }
                    })),
                );
            }
        } else if matches == 0 && !query.is_empty() {
            rows = rows.child(format!("没有与「{typed_query}」匹配的内容"));
        }
        sidebar = sidebar.child(rows).child(self.archive_footer(cx));
        if advanced_sidebar {
            sidebar = sidebar.child(
                Button::new("open-routines")
                    .ghost()
                    .justify_start()
                    .icon(gpui_component::IconName::Calendar)
                    .label("任务与例程")
                    .selected(self.routine_page.is_some())
                    .on_click(cx.listener(|c, _, w, cx| c.open_routines(w, cx))),
            );
            sidebar = sidebar.child(
                Button::new("open-team-map")
                    .ghost()
                    .justify_start()
                    .icon(gpui_component::IconName::Map)
                    .label("团队地图")
                    .selected(self.map_page.is_some())
                    .on_click(cx.listener(|c, _, w, cx| c.open_team_map(w, cx))),
            );
        } else {
            sidebar = sidebar.child(
                h_flex()
                    .px(px(4.))
                    .pb(px(4.))
                    .gap(px(8.))
                    .child(self.appearance_menu(true, cx))
                    .child(
                        Button::new("connect-apps")
                            .flex_1()
                            .h(px(36.))
                            .rounded(px(18.))
                            .custom(
                                gpui_component::button::ButtonCustomVariant::new(cx)
                                    .color(cx.theme().background)
                                    .hover(cx.theme().muted)
                                    .active(cx.theme().secondary),
                            )
                            .child(
                                h_flex().gap(px(6.)).text_sm().child("连接应用").child(
                                    h_flex()
                                        .gap(px(4.))
                                        .text_color(cx.theme().muted_foreground)
                                        .children(["G", "S", "N"].map(|initial| {
                                            div().w(px(18.)).text_xs().text_center().child(initial)
                                        })),
                                ),
                            )
                            .on_click(cx.listener(|chat, _, w, cx| chat.open_plugins(None, w, cx))),
                    ),
            );
        }
        if self.map_page.is_some() {
            return h_flex()
                .size_full()
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .when(!narrow, |v| v.child(sidebar))
                .child(team_map::CanvasView(cx.entity()))
                .children(Root::render_dialog_layer(window, cx))
                .children(Root::render_notification_layer(window, cx));
        }
        if let Some(page) = self.routine_page.clone() {
            return h_flex()
                .size_full()
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .when(!narrow, |v| v.child(sidebar))
                .child(page)
                .children(Root::render_sheet_layer(window, cx))
                .children(Root::render_dialog_layer(window, cx))
                .children(Root::render_notification_layer(window, cx));
        }
        let page_key = self.selected.zip(self.history.earlier);
        let view = cx.weak_entity();
        self.list.set_scroll_handler(move |event, _, cx| {
            if event.visible_range.start <= 1
                && let Some((thread, cursor)) = page_key
            {
                let view = view.clone();
                cx.defer(move |cx| {
                    let _ = view.update(cx, |chat, cx| chat.load_earlier(thread, cursor, cx));
                });
            }
        });
        let entity = cx.entity();
        let conversational = match self.selected {
            Some(Thread::Bot(id)) => self
                .store
                .conversational_replies(self.task_owner(id))
                .unwrap_or(false),
            _ => false,
        };
        let goal_anchor = self.selected.and_then(|thread| match thread {
            Thread::Bot(id) => {
                self.tasks
                    .iter()
                    .find(|task| task.id == id)
                    .and_then(|task| task.execution.as_ref())?
                    .goal_anchor
            }
            Thread::Channel(_) => None,
        });
        let (column_cap, bubble_cap, bubble_fraction) = match self.chat_width {
            nexmind::appearance::ChatWidth::Standard => (Some(960.), Some(560.), 0.80),
            nexmind::appearance::ChatWidth::Wide => (Some(1280.), Some(1024.), 0.92),
            nexmind::appearance::ChatWidth::Full => (None, None, 0.96),
        };
        let latest_id = self.history.messages.iter().map(|message| message.id).max().unwrap_or_default();
        let streaming = self.selected.is_some_and(|thread| {
            self.pending.get(&thread).is_some_and(|reply| !reply.text.is_empty())
                || (self.external_runs.contains_key(&thread) && !self.external_text.text.is_empty())
        });
        self.reply_motion.observe(self.selected, latest_id, streaming);
        let history = list(self.list.clone(), move |index, window, cx| {
            if index == 0
                && let Some((thread, cursor)) = page_key
            {
                let view = entity.downgrade();
                return div()
                    .flex()
                    .justify_center()
                    .child(Button::new("earlier").label("加载更早的消息").on_click(
                        move |_, _, cx| {
                            let _ =
                                view.update(cx, |chat, cx| chat.load_earlier(thread, cursor, cx));
                        },
                    ))
                    .into_any_element();
            }
            let chat = entity.read(cx);
            let Some(thread) = chat.selected else {
                return div().into_any_element();
            };
            let position = index - usize::from(page_key.is_some());
            let message = &chat.history.messages[position];
            if message.is_fresh_start() {
                return div().w_full().py_2().text_center().text_sm().text_color(cx.theme().muted_foreground)
                    .child("已开始新的上下文 · 之前的消息仍保留在此会话中").into_any_element();
            }
            let previous = position.checked_sub(1).and_then(|i| chat.history.messages[i].at_ms);
            let simple = !chat.advanced_sidebar;
            let stamp = transcript_stamp(previous, message.at_ms, simple);
            let grouped = |other: &nexmind::history::TranscriptMessage| {
                !other.is_fresh_start() && message.assistant == other.assistant && message.speaker == other.speaker
                    && message.routine_card.is_none() && other.routine_card.is_none()
                    && message.question.is_none() && other.question.is_none()
                    && message.check_back.is_none() && other.check_back.is_none()
            };
            let above = simple && stamp.is_none() && position.checked_sub(1).and_then(|i|chat.history.messages.get(i)).is_some_and(grouped);
            let below = simple && chat.history.messages.get(position+1).is_some_and(|next| grouped(next)
                && transcript_stamp(message.at_ms, next.at_ms, simple).is_none());
            let last_row = position + 1 == chat.history.messages.len();
            if let Some(call) = message.live_call() {
                let call = call.clone();
                let label = message.text.clone();
                return v_flex().w_full()
                    .child(h_flex().w_full().justify_center().py_2().child(speech::call_record(message.id, label, call)))
                    .when(last_row && chat.located.is_none(), |column| {
                        column.children(chat.live_preview(conversational, bubble_cap, bubble_fraction, 8., cx))
                    })
                    .into_any_element();
            }
            let mut row = div().flex().w_full()
                .pt(px(if above {2.} else {8.}))
                .when(!last_row, |r| r.pb(px(if below {2.} else {8.})));
            if chat.located == Some(message.id) {
                row = row.bg(cx.theme().accent);
            }
            let mut bubble = v_flex().min_w(px(36.)).px(px(12.)).py(px(7.)).text_size(px(15.)).line_height(px(22.))
                .rounded(px(18.)).when(above || below, |b| if message.assistant {b.rounded_bl(px(6.))} else {b.rounded_br(px(6.))})
                .bg(cx.theme().muted);
            for (tool, failed) in message.mcp_activity.iter().zip(&message.mcp_failed) {
                let activity = div().text_xs();
                bubble = bubble.child(if *failed != 0 {
                    activity.text_color(cx.theme().danger).child(format!("MCP · {tool} · 失败"))
                } else {
                    activity.child(format!("MCP · {tool}"))
                });
            }
            if let Some(check) = &message.check_back {
                let at = check.started_at.unwrap_or(check.due_at);
                let time = chrono::DateTime::from_timestamp_millis(at).map(|d| {
                    let local=d.with_timezone(&chrono::Local);
                    let now=chrono::Local::now();
                    let pattern=if local.date_naive()==now.date_naive() {"%H:%M"} else {"%m月%d日 %H:%M"};
                    local.format(pattern).to_string()
                }).unwrap_or_default();
                let label=match check.status.as_str(){
                    "pending"=>format!("将在 {time} 回访"),
                    "started"=>format!("已于 {time} 开始回访"),
                    "cancelled"=>"已取消回访".into(),
                    _=>format!("{time} 的回访未能开始"),
                };
                let note=check.note.clone();
                let mut line=h_flex().id(("check-back",message.id as usize)).items_center().gap_1()
                    .text_xs().text_color(cx.theme().muted_foreground)
                    .tooltip(move |w,cx|gpui_component::tooltip::Tooltip::new(note.clone()).build(w,cx))
                    .child("◷").child(label);
                if check.status=="pending" && let Ok(check_id)=check.id.parse::<i64>(){
                    let weak=entity.downgrade();
                    line=line.child("·").child(Button::new(("cancel-check",message.id as usize)).ghost().compact().label("取消").on_click(move|_,_,cx|{
                        let _=weak.update(cx,|chat,cx|{
                            match chat.store.cancel_check_back(check_id){Ok(_)=>chat.show_dispatch(thread),Err(e)=>chat.error=e.to_string()}
                            cx.notify();
                        });
                    }));
                }
                return row.child(line).into_any_element();
            }
            if let Some(q) = &message.quote {
                let target = q.id;
                let view = entity.downgrade();
                bubble = bubble.child(
                    Button::new(("jump-quote", message.id as usize))
                        .ghost()
                        .justify_start()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(if message.assistant {
                                    cx.theme().foreground
                                } else {
                                    chat.user_bubble_colors(cx).1
                                })
                                .child(format!(
                                    "{} · {}",
                                    q.author.as_deref().unwrap_or("你"),
                                    excerpt(&q.excerpt, 160)
                                )),
                        )
                        .on_click(move |_, w, cx| {
                            let _ = view.update(cx, |chat, cx| chat.locate(thread, target, w, cx));
                        }),
                );
            }
            let text = message.automation.as_ref().and_then(|a| message.text.strip_prefix(&format!("{}\n\n",a.name))).unwrap_or(&message.text);
            let (caption, mut files) = chat.store.transcript_files(thread, text)
                .unwrap_or_else(|_| (text.into(), Vec::new()));
            let mut document_width = None;
            let text_bubble = message.question.is_none() && message.routine_card.is_none() && message.check_back.is_none()
                && files.is_empty() && !message.server_card && !(simple && nexmind::markdown_view::contains_table(&caption));
            let has_markup = message.assistant
                && (caption.chars().any(|c| {
                    matches!(
                        c,
                        '#' | '*'
                            | '-'
                            | '+'

                            | '@'
                            | '_'
                            | '~'
                            | '`'
                            | '['
                            | '!'
                            | '<'
                            | '|'
                            | '>'
                            | '\n'
                            | ':'
                            | '\\'
                    )
                }) || caption.lines().any(|line| {
                    let line = line.trim_start();
                    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
                    (1..=9).contains(&digits) && line[digits..].starts_with(". ")
                }));
            let raw = chat.raw_messages.contains(&message.id);
            if message.question.is_some() {
                bubble = bubble.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("机器人提问"),
                );
            }
            if let Some(card) = &message.routine_card {
                bubble = v_flex()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .child(questions::routine_control(
                        entity.downgrade(),
                        thread,
                        card,
                        message.routine_state.as_ref(),
                    ));
            } else if let Some(hit) = chat.find.as_ref().and_then(find::Bar::current_hit)
                && chat.located == Some(message.id)
                && hit.thread == thread
                && hit.message == message.id
                && message.text.get(hit.matched.clone()).is_some()
            {
                let style = HighlightStyle {
                    background_color: Some(cx.theme().warning),
                    color: Some(cx.theme().warning_foreground),
                    ..Default::default()
                };
                bubble = bubble.child(
                    StyledText::new(message.text.clone())
                        .with_highlights([(hit.matched.clone(), style)]),
                );
            } else {
                let mut seen = std::collections::HashSet::new();
                files.retain(|(path,_,_)| seen.insert(path.clone()));
                files.sort_by_key(|(_,_,image)| !image);
                let extra = files.len().saturating_sub(4);
                let expanded = chat.expanded_galleries.contains(&message.id);
                if !expanded { files.truncate(4); }
                let mut thumbnails = Vec::new();
                let mut documents = Vec::new();
                for (index,(reference,name,image)) in files.into_iter().enumerate() {
                    let view = entity.downgrade();
                    if image && let Some(database) = chat.store.search_path() {
                        let key = format!("thumb-{}-{}-{reference}",thread.wire_id(),message.id).into();
                        thumbnails.push(thumbnail::Thumbnail {database,thread,reference,name,chat:view,key});
                        continue;
                    }
                    let markdown = [&name,&reference].iter().any(|s|std::path::Path::new(s).extension()
                        .and_then(|e|e.to_str()).is_some_and(|e|e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown")));
                    let save = markdown.then(|| composer_view::FileSaveButton {
                        key: format!("download-{}-{}-{reference}",thread.wire_id(),message.id).into(),
                        thread,path:reference.clone(),name:name.clone(),chat:view.clone(),
                    });
                    let message_id = message.id;
                    let opener = chat.file_opener.as_ref().filter(|(owner,id,path,_)|
                        *owner == thread && *id == message_id && path == &reference).map(|(_,_,_,focus)|focus.clone());
                    let reopen = (view.clone(),reference.clone(),name.clone());
                    let open = Button::new(SharedString::from(format!("save-file-{}-{index}",message.id)))
                        .compact().icon(gpui_component::IconName::File).h(px(if message.assistant {28.} else {40.}))
                        .rounded(if message.assistant {px(14.)} else {px(8.)}).max_w(px(256.)).label(name.clone()).tooltip(if image { "查看图片" } else if markdown { "预览 Markdown" } else { "另存文件" })
                        .on_click(move |_,w,cx| {
                            let _ = view.update(cx, |chat,cx| if image { chat.preview_image(thread,reference.clone(),name.clone(),w,cx) } else if markdown {
                                chat.file_opener = Some((thread,message_id,reference.clone(),cx.focus_handle()));
                                chat.preview_markdown(thread,reference.clone(),name.clone(),w,cx)
                            } else { chat.save_sent_file(thread,reference.clone(),&name,w,cx) });
                        });
                    documents.push(h_flex().max_w_full().child(div().id(("file-opener",index)).when_some(opener,|v,focus|
                        v.track_focus(&focus).key_context("FileOpener").on_action(move |_: &panel::TogglePanel,w,cx| {
                            let (view,path,name) = &reopen;
                            let _ = view.update(cx,|chat,cx|chat.preview_markdown(thread,path.clone(),name.clone(),w,cx));
                        })).child(open)).children(save));
                }
                let mut attachments = Vec::new();
                if thumbnails.len() > 1 {
                    let mut gallery = v_flex().gap_2().w((window.viewport_size().width * 0.7).min(px(544.))).max_w_full();
                    let mut images = thumbnails.into_iter();
                    while let Some(first) = images.next() {
                        let cell = || div().flex_1().min_w_0();
                        gallery = gallery.child(h_flex().gap_2().items_start()
                            .child(cell().child(first)).child(cell().children(images.next())));
                    }
                    attachments.push(gallery.into_any_element());
                } else {
                    attachments.extend(thumbnails.into_iter().map(IntoElement::into_any_element));
                }
                if !documents.is_empty() {
                    let group = if message.assistant {
                        h_flex().flex_wrap().gap_1p5().mt_2()
                    } else {
                        v_flex().items_start().gap_1p5()
                    };
                    attachments.push(group.max_w_full().children(documents).into_any_element());
                }
                if extra > 0 {
                    let view = entity.downgrade();
                    let id = message.id;
                    attachments.push(Button::new(("toggle-gallery", id as usize)).ghost().compact()
                        .label(if expanded { "收起".into() } else { format!("再显示 {extra} 个附件") })
                        .on_click(move |_,_,cx| {
                            let _ = view.update(cx,|chat,cx| {
                                if chat.selected != Some(thread) {return;}
                                if !chat.expanded_galleries.remove(&id) {chat.expanded_galleries.insert(id);}
                                chat.list.splice(index..index+1,1);
                                cx.notify();
                            });
                        }).into_any_element());
                }
                if !message.assistant {
                    bubble = bubble.children(attachments.drain(..));
                }
                let segments = if conversational && message.assistant && !raw && message.quote.is_none()
                    && message.question.is_none() && !message.server_card && message.speaker.is_none()
                    && caption.contains('\n') {
                    nexmind::markdown_view::reply_segments(&caption)
                } else { Vec::new() };
                if !simple && !raw && message.assistant && text_bubble && message.quote.is_none()
                    && segments.len() <= 1 && nexmind::markdown_view::formatted_reply(&caption) {
                    document_width = Some(chat.document_width(&caption));
                    bubble = bubble.w_full().bg(gpui::rgba(0)).py_0().px(px(4.));
                }
                if segments.len() > 1 {
                    bubble = bubble.bg(gpui::rgba(0)).p_0().w_full().items_start().gap_1();
                    let last = segments.len()-1;
                    for (part,source) in segments.into_iter().enumerate() {
                        let progress = chat.reply_motion.segment(message.id, part, window);
                        bubble = bubble.child(Self::reply_segment_style(simple, above || part > 0, below || part < last, cx)
                            .flex().flex_col().when(simple, |b| b.max_w_full())
                            .when(progress < 1., |b| b.relative().top(px(6. * (1. - progress))).opacity(progress))
                            .when(source.contains('\n'), |b| b.w_full()).child(markdown_body::Body {
                                key: format!("part-{}-{}-{part}",thread.wire_id(),message.id).into(),
                                source: source.into(),
                            }));
                    }
                } else if has_markup && !raw {
                    let table = document_width.is_some() && nexmind::markdown_view::contains_table(&caption);
                    let content = markdown_body::Body {
                        key: format!("body-{}-{}", thread.wire_id(), message.id).into(),
                        source: caption.into_owned().into(),
                    };
                    bubble = bubble.child(if table { chat.table_body(content).into_any_element() } else { content.into_any_element() });
                } else if has_markup {
                    bubble = bubble.child(div().font_family(cx.theme().mono_font_family.clone()).child(caption.into_owned()));
                } else if !caption.is_empty() {
                    bubble = bubble.child(caption.into_owned());
                }
                bubble = bubble.children(attachments);
            }

            if let Some(card) = message.template_card() {
                let view = entity.downgrade();
                let id = message.id;
                let summary = panel::template_summary(card, window, cx);
                let save_view = entity.downgrade();
                let draft = card["id"].as_str().unwrap_or_default().to_owned();
                if card["status"] == "gone" {
                    bubble = bubble.child(summary);
                } else {
                    let delete_view = entity.downgrade();
                    let delete_id = draft.clone();
                    let actions = h_flex().gap_1().child(
                        Button::new(("template-save",id as usize)).compact().primary().label("保存到文件夹…")
                            .on_click(move |_,w,cx| { let _=save_view.update(cx,|chat,cx|chat.save_shared_folder(draft.clone(),w,cx)); }))
                        .when(card["fallback"].is_string(), |actions|actions.child(
                            Button::new(("template-upload",id as usize)).compact().label("在 GitHub 上传")
                                .on_click(|_,_,cx|cx.open_url("https://github.com/milind-soni/openmausbot-teams/upload/main/teams"))))
                        .child(Button::new(("template-details",id as usize)).compact().label("模板详情")
                            .on_click(move |_,w,cx| { let _=view.update(cx,|chat,cx|chat.open_template_preview(Some((thread,id)),w,cx)); }))
                        .child(Button::new(("template-options",id as usize)).compact().label("···").tooltip("模板选项")
                            .dropdown_menu(move |menu,_,_| {
                                let view=delete_view.clone();
                                let draft=delete_id.clone();
                                let apps_view=view.clone();
                                let update_view=view.clone();
                                let menu=if let Thread::Bot(task)=thread {
                                    menu.item(PopupMenuItem::new("更新模板").on_click(move |_,w,cx| {
                                        let _=update_view.update(cx,|chat,cx| {
                                            if !chat.thread_engine_ready(thread) {
                                                w.push_notification("请先恢复模型连接",cx);
                                                return;
                                            }
                                            let send=chat.store.direct_owner(task).and_then(|bot|
                                                chat.store.accept_direct_text(bot,Some(task),"Update your shared template.",None,None));
                                            match send {
                                                Ok(Some(_))=>{
                                                    chat.refresh_waiting();
                                                    if !chat.is_busy(thread){chat.schedule_waiting(thread,cx);}
                                                    cx.notify();
                                                }
                                                Ok(None)=>w.push_notification("未能发送模板更新请求",cx),
                                                Err(err)=>w.push_notification(err.to_string(),cx),
                                            }
                                        });
                                    }))
                                } else {menu};
                                menu.item(PopupMenuItem::new("发布到自己的 GitHub 仓库…").on_click(move |_,w,cx| {
                                    team_import::open_repo_publish(apps_view.clone(),w,cx);
                                }))
                                .item(PopupMenuItem::new("删除模板").on_click(move |_,w,cx| {
                                    let _=view.update(cx,|chat,cx| {
                                        match chat.store.delete_shared_template(&draft) {
                                            Ok(()) => {
                                                chat.refresh_preview(thread);
                                                if chat.selected==Some(thread){chat.select(thread,w,cx);}
                                            }
                                            Err(err)=>w.push_notification(format!("无法删除模板：{err}"),cx),
                                        }
                                    });
                                }))
                            }));
                    bubble=bubble.child(v_flex().gap_1().child(summary).child(actions));
                }
            }
            if let Some(q) = &message.question {
                bubble = bubble.when(q.open(), |card| card.w_full().max_w(px(560.))).child(questions::controls(entity.downgrade(), thread, &message.text, q, true));
            }
            if let Some(p) = message.probability {
                bubble = bubble.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("自动分配 · {:.0}%", p * 100.)),
                );
            }
            let author = if message.assistant {
                message.speaker.clone().or_else(|| {
                    chat.bots
                        .iter()
                        .find(|b| matches!(thread,Thread::Bot(id) if chat.task_owner(id)==b.0))
                        .map(|b| b.1.clone())
                })
            } else {
                None
            };
            let id = message.id;
            let pinned = chat.pinned.as_ref().is_some_and(|pin| pin.id == id);
            let view = entity.downgrade();
            let forkable = !chat.is_busy(thread);
            let editable = matches!(thread, Thread::Bot(_)) && forkable && !message.assistant;
            let versions = chat.version_buttons(thread, message, &entity);
            let stopped = message
                .cancelled
                .map(|notice| branches::stopped_row(entity.downgrade(), thread, notice, cx));
            let picker = reactions::Picker {
                view: entity.downgrade(),
                thread,
                id,
                selected: message.reaction.as_ref().map(|r| r.emoji.clone()),
                assistant: message.assistant,
            };
            let chip = message
                .reaction
                .as_ref()
                .map(|r| reactions::chip(entity.downgrade(), thread, id, r));
            let row = row.group("reaction-row");
            let reply = view.clone();
            let copy = view.clone();
            let reply_to = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        let _ = reply.update(cx, |chat, cx| {
                            if chat.selected == Some(thread)
                                && let Some(msg) = chat.history.messages.iter().find(|m| m.id == id)
                            {
                                chat.quotes.insert(
                                    thread,
                                    Quote {
                                        id,
                                        author: author.clone(),
                                        excerpt: reply_snippet(&msg.text, 160),
                                    },
                                );
                                chat.draft.focus_handle(cx).focus(window);
                                cx.notify();
                            }
                        });
                    };
            let copy_text = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        let _ = copy.update(cx, |chat, cx| {
                            if chat.selected == Some(thread)
                                && let Some(msg) = chat.history.messages.iter().find(|m| m.id == id)
                            {
                                cx.write_to_clipboard(ClipboardItem::new_string(msg.text.clone()));
                            }
                        });
                    };
            let advanced_dm = !simple && matches!(thread, Thread::Bot(_));
            let reply_button = advanced_dm.then(|| MessageAction {
                id: ("reply-scope", id as usize),
                button: Button::new(("reply-to", id as usize)).compact().ghost().size(px(28.)).p_0()
                    .label("↩").tooltip("回复").on_click(reply_to.clone()),
            });
            let copy_button = (advanced_dm && !message.text.trim().is_empty()).then(|| MessageAction {
                id: ("copy-scope", id as usize),
                button: Button::new(("copy-body", id as usize)).compact().ghost().size(px(28.)).p_0()
                    .icon(gpui_component::IconName::Copy).tooltip("复制文本").on_click(copy_text.clone()),
            });
            let message_row = if message.assistant {
                row.justify_start()
                    .child(
                        v_flex()
                            .when(has_markup || message.quote.is_some() || message.question.as_ref().is_some_and(|q| q.open()), |column| {
                                column.w_full()
                            })
                            .max_w(relative(document_width.map(|(_, fraction)| fraction).unwrap_or(if text_bubble { bubble_fraction } else { 0.88 })))
                            .children(message.peer_receipts.iter().map(|(receipt, target, name, title)| {
                                let view = entity.downgrade();
                                let target = *target;
                                Button::new(("peer-receipt", *receipt as usize)).ghost().compact()
                                    .label(format!("已发送给 {name}")).tooltip(title.clone())
                                    .on_click(move |_, window, cx| {
                                        let _ = view.update(cx, |chat, cx| chat.select(Thread::Bot(target), window, cx));
                                    })
                            }))
                            .children(message.speaker.clone())
                            .children(message.automation.as_ref().map(|a| {
                                let time = chrono::DateTime::from_timestamp_millis(a.scheduled)
                                    .map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default();
                                let mut caption = h_flex().gap_1().text_xs().text_color(cx.theme().muted_foreground)
                                    .child(format!("⚡ {} · {time}",a.name));
                                if message.question.as_ref().is_some_and(|q| q.open()) {
                                    caption = caption.child(div().text_color(cx.theme().warning).child("· 需要你处理"));
                                }
                                if a.failed { caption = caption.child(div().text_color(cx.theme().danger).child("· 未完成")); }
                                if let Some(target) = a.execution {
                                    let view = entity.downgrade();
                                    caption = caption.child(Button::new(("automation-run",id as usize)).compact().ghost()
                                        .label("查看执行").on_click(move |_,w,cx| {
                                            let _ = view.update(cx,|chat,cx| chat.select(Thread::Bot(target),w,cx));
                                        }));
                                }
                                caption
                            }))
                            .child(bubble.when_some(document_width.map(|(cap, _)| cap).unwrap_or(bubble_cap.filter(|_| text_bubble)), |b, cap| b.max_w(px(cap))))
                            .children(chip)
                            .children(versions),
                    )
                    .children(reply_button)
                    .child(picker)
                    .children(copy_button)
                    .child(speech::action(entity.downgrade(), chat, thread, id, cx))
                    .when_some(message.at_ms.and_then(chrono::DateTime::from_timestamp_millis), |r, at| {
                        r.child(div().ml_3().flex_shrink_0().flex().flex_col().justify_end().pb_1().text_xs()
                            .text_color(cx.theme().muted_foreground).opacity(0.)
                            .group_hover("reaction-row", |s| s.opacity(1.))
                            .child(at.with_timezone(&chrono::Local).format("%H:%M").to_string()))
                    })
            } else {
                {
                    let (surface, ink) = chat.user_bubble_colors(cx);
                    row.justify_end().child(
                        h_flex().justify_end().when(simple, |actions| actions.min_w(px(82.)).flex_shrink_0()).children(reply_button).children(copy_button).child(picker)
                    ).child(
                        v_flex()
                            .items_end()
                            .min_w_0()
                            .max_w(relative(bubble_fraction))
                            .when(message.quote.is_some(), |column| column.w_full())
                            .child(
                                bubble
                                    .min_w_0()
                                    .when_some(bubble_cap, |b, cap| b.max_w(px(cap)))
                                    .when(message.quote.is_some(), |b| b.w_full())
                                    .bg(chat.user_bubble_background(surface))
                                    .text_color(ink)
                                    .when(message.via_api, |bubble| {
                                        bubble.child(
                                            div().mt_1().text_xs().child("通过本机 API 发送"),
                                        )
                                    }),
                            )
                            .children(message.quick_model.as_ref().map(|label|div().mt_1().text_size(px(11.)).text_color(cx.theme().muted_foreground).child(format!("用 {label} 快速回复"))))
                            .children(chip)
                            .children(versions),
                    )
                }
            };
            div()
                .id(("message", id as usize))
                .children(stamp.map(|label| div().w_full().text_center().text_size(px(13.)).line_height(px(18.))
                    .pt(px(if simple {20.} else {12.})).pb(px(if simple {4.} else {12.}))
                    .text_color(cx.theme().muted_foreground).child(label)))
                .child(message_row.context_menu(move |menu, _, _| {
                    let pin = view.clone();
                    let edit = view.clone();
                    let fork = view.clone();
                    let toggle = view.clone();
                    menu.item(PopupMenuItem::new("回复").on_click(reply_to.clone()))
                    .item(PopupMenuItem::new("复制文本").on_click(copy_text.clone()))
                    .item(
                        PopupMenuItem::new(if pinned {
                            "取消固定"
                        } else {
                            "固定消息"
                        })
                        .on_click(move |_, _, cx| {
                            let _ =
                                pin.update(cx, |chat, cx| chat.set_pin(thread, id, !pinned, cx));
                        }),
                    )
                    .when(has_markup, |menu| {
                        menu.item(
                            PopupMenuItem::new(if raw {
                                "显示格式化文本"
                            } else {
                                "显示 Markdown 原文"
                            })
                            .on_click(move |_, _, cx| {
                                let _ = toggle.update(cx, |chat, cx| {
                                    if chat.selected == Some(thread) {
                                        if raw {
                                            chat.raw_messages.remove(&id);
                                        } else {
                                            chat.raw_messages.insert(id);
                                        }
                                        if let Some(row) =
                                            chat.history.messages.iter().position(|m| m.id == id)
                                        {
                                            let index =
                                                row + usize::from(chat.history.earlier.is_some());
                                            chat.list.splice(index..index + 1, 1);
                                        }
                                        cx.notify();
                                    }
                                });
                            }),
                        )
                    })
                    .when(forkable, |menu| {
                        menu.item(PopupMenuItem::new("从此处创建新会话").on_click(
                            move |_, w, cx| {
                                let _ = fork
                                    .update(cx, |chat, cx| chat.fork_from(thread, Some(id), w, cx));
                            },
                        ))
                    })
                    .when(editable, |menu| {
                        menu.item(
                            PopupMenuItem::new("编辑并重新发送").on_click(move |_, w, cx| {
                                let _ = edit
                                    .update(cx, |chat, cx| chat.edit_message(thread, id, w, cx));
                            }),
                        )
                    })
                }))
                .when(goal_anchor == Some(message.id), |column|
                    column.children(chat.solo_goal_card(entity.downgrade(), cx)))
                .when(message.idle_stop, |column| {
                    column.child(
                        div()
                            .ml_2()
                            .mt_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("当前没有正在进行的工作"),
                    )
                })
                .when(message.saved_notes, |column| {
                    column.child(
                        div()
                            .ml_2()
                            .mt_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("已保存到此会话"),
                    )
                })
                .children(stopped)
                .when(last_row && chat.located.is_none(), |column| {
                    // The saved assistant row has top padding, plus the padding
                    // restored to its preceding user row when it is no longer last.
                    let top_gap = if message.assistant { 8. } else { 16. };
                    column.children(chat.live_preview(conversational, bubble_cap, bubble_fraction, top_gap, cx))
                })
                .into_any_element()
        })
        .flex_1();
        let show_feed = self.blank_chat.is_none() && self.feed.is_some() && !narrow;
        let discussion_open = self.feed.as_ref().is_some_and(|f| f.open.is_some());
        let recent_closed = show_feed
            && discussion_open
            && self.selected.is_some_and(|t| {
                let Thread::Channel(id) = t else { return false };
                self.room_tasks
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.closed)
                    .is_some_and(|at| {
                        at > 0
                            && chrono::Utc::now().timestamp_millis().saturating_sub(at)
                                < 604_800_000
                    })
            });
        if recent_closed || self.inbox.open {
            if self.relative_clock.is_none() {
                self.relative_clock = Some(cx.spawn(async move |view, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(30))
                        .await;
                    let _ = view.update(cx, |chat, cx| {
                        chat.relative_clock = None;
                        cx.notify();
                    });
                }));
            }
        } else {
            self.relative_clock = None;
        }
        let mut heading = h_flex()
            .w_full()
            .relative()
            .when(!narrow && !discussion_open, |row| row.justify_end())
            .gap_2()
            .when(narrow, |h| {
                h.child(
                    Button::new("show-chats")
                        .icon(gpui_component::IconName::ChevronLeft)
                        .size(px(36.))
                        .rounded(px(18.))
                        .tooltip("返回会话列表")
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.narrow_sidebar = true;
                            this.sidebar_search_open = true;
                            this.sidebar_search.focus_handle(cx).focus(w);
                            cx.notify();
                        })),
                )
            });
        let beside = window.viewport_size().width >= px(280. + 420. + 360.)
            && self.panel.is_none()
            && !self.inbox.open;
        let feed_visible = show_feed && (!discussion_open || beside);
        let discussion_room = self
            .feed
            .as_ref()
            .filter(|_| show_feed && discussion_open)
            .map(|f| f.room);
        if let Some(room) = discussion_room.filter(|_| !beside) {
            heading = heading.child(
                Button::new("back-to-feed")
                    .compact()
                    .ghost()
                    .icon(gpui_component::IconName::ArrowLeft)
                    .tooltip("返回讨论列表")
                    .on_click(cx.listener(move |chat, _, w, cx| chat.show_room(room, w, cx))),
            );
        }
        if !(show_feed && discussion_open)
            && let Some(thread) = self.selected
        {
            let switch_bot = match thread {
                Thread::Bot(id) if !self.advanced_sidebar => {
                    let owner = self.task_owner(id);
                    let now = task_state::now();
                    self.tasks
                        .iter()
                        .any(|t| t.bot == owner && t.id != id && t.shown_in_switcher(id, now))
                        .then_some(id)
                }
                _ => None,
            };
            heading = heading.child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .when(!narrow && self.panel.is_none() && !self.inbox.open, |row| {
                        row.absolute().left_0().right_0()
                    })
                    .justify_center()
                    .child(
                        h_flex()
                            .min_w_0()
                            .when(switch_bot.is_some(), |pill| {
                                pill.h(px(39.))
                                    .px(px(5.5))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .bg(cx.theme().background)
                                    .shadow_sm()
                            })
                            .child(
                                div()
                                    .id("header-details-trigger")
                                    .track_focus(&self.panel_opener)
                                    .key_context("Identity")
                                    .on_action(cx.listener(
                                        move |this, _: &panel::TogglePanel, w, cx| {
                                            this.toggle_details(thread, w, cx)
                                        },
                                    ))
                                    .border_1()
                                    .rounded_full()
                                    .border_color(if self.panel_opener.is_focused(window) {
                                        cx.theme().ring
                                    } else {
                                        cx.theme().transparent
                                    })
                                    .child(
                                        Button::new("chat-identity")
                                            .tab_stop(false)
                                            .when(switch_bot.is_some(), |b| b.ghost())
                                            .rounded(px(24.))
                                            .tooltip("打开会话详情")
                                            .child(
                                                h_flex()
                                                    .min_w_0()
                                                    .gap_2()
                                                    .child(self.thread_identity(
                                                        Some(thread),
                                                        &title,
                                                        28.,
                                                        window,
                                                        cx,
                                                    ))
                                                    .child(div().truncate().child(title.clone())),
                                            )
                                            .on_click(cx.listener(move |this, _, w, cx| {
                                                this.toggle_details(thread, w, cx)
                                            })),
                                    ),
                            )
                            .when_some(switch_bot, |row, id| {
                                row.child(self.simple_switcher(
                                    self.task_owner(id),
                                    Some(id),
                                    window,
                                    cx,
                                ))
                            }),
                    ),
            );
        }
        if let Some(thread) = self.selected {
            let view = cx.weak_entity();
            let title = if let Thread::Bot(id) = thread {
                heading = heading
                    .when(self.advanced_sidebar, |row| {
                        row.child(self.task_menu(id, cx))
                    })
                    .when(
                        self.advanced_sidebar || self.switch_options.is_empty(),
                        |row| row.child(self.new_task_button(id, cx)),
                    );
                self.tasks
                    .iter()
                    .find(|t| t.id == id)
                    .map_or_else(|| title.clone(), |t| t.title.clone())
            } else if let Thread::Channel(id) = thread {
                let task = self.room_tasks.iter().find(|t| t.id == id);
                if show_feed
                    && discussion_open
                    && let Some(task) = task
                {
                    let room = task.room;
                    let subtitle = task.closed.map_or_else(
                        || title.clone(),
                        |at| {
                            let time = updated_label(at, chrono::Utc::now().timestamp_millis());
                            format!("User 已完成 · {time}")
                        },
                    );
                    heading = heading.child(
                        v_flex()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(nexmind::tasks::localized_title(&task.title).to_owned()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(subtitle),
                            ),
                    );
                    if task.closed.is_some() {
                        heading = heading.child(
                            Button::new("reopen-room-discussion")
                                .compact()
                                .label("重新打开")
                                .on_click(cx.listener(move |chat, _, w, cx| {
                                    chat.patch_room(
                                        room,
                                        id,
                                        nexmind::room_threads::RoomThreadPatch {
                                            closed: Some(false),
                                            ..Default::default()
                                        },
                                        w,
                                        cx,
                                    );
                                })),
                        );
                    }
                } else {
                    heading = heading.child(self.room_task_menu(id, cx)).child(
                        Button::new("quick-room-task")
                            .compact()
                            .ghost()
                            .icon(gpui_component::IconName::Plus)
                            .tooltip("新建频道会话")
                            .on_click(
                                cx.listener(move |chat, _, w, cx| chat.new_room_task(id, w, cx)),
                            ),
                    );
                }
                task.map_or_else(|| title.clone(), |t| t.title.clone())
            } else {
                title.clone()
            };
            heading = heading.children(self.pinned_menu(thread, cx));
            let empty = self.history.messages.is_empty();
            let fresh_disabled = self.fresh_disabled(thread);
            let main_choice = match thread {
                Thread::Bot(id) => self
                    .tasks
                    .iter()
                    .find(|t| t.id == id && t.can_set_main())
                    .map(|t| (t.bot, t.id, t.main)),
                Thread::Channel(_) => None,
            };
            let actions = match thread {
                Thread::Channel(id) if show_feed && discussion_open => self
                    .room_tasks
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| self.room_menu_actions(t, cx)),
                _ => None,
            };
            heading = heading.child(
                Button::new("export-menu")
                    .compact()
                    .ghost()
                    .label("⋯")
                    .tooltip("更多会话操作")
                    .dropdown_menu_with_anchor(Corner::TopRight, move |menu, w, cx| {
                        let menu = match &actions {
                            Some(actions) => actions(menu).separator(),
                            None => menu,
                        };
                        let find_view = view.clone();
                        let menu = menu.item(PopupMenuItem::new("在会话中查找").on_click(
                            move |_, w, cx| {
                                let _ = find_view.update(cx, |chat, cx| {
                                    if chat.find.is_some() {
                                        chat.close_find(w, cx)
                                    } else {
                                        chat.open_find(w, cx)
                                    }
                                });
                            },
                        ));
                        let mut menu = menu;
                        if let Thread::Bot(id) = thread
                            && let Some(chat) = view.upgrade()
                        {
                            let chat = chat.read(cx);
                            let bot = chat.task_owner(id);
                            let new_view = view.clone();
                            menu = menu
                                .separator()
                                .item(PopupMenuItem::new("新建会话").on_click(move |_, w, cx| {
                                    let _ = new_view
                                        .update(cx, |chat, cx| chat.quick_task(bot, None, w, cx));
                                }));
                            let mut choices: Vec<_> = chat
                                .tasks
                                .iter()
                                .filter(|t| t.bot == bot && !t.routine)
                                .map(|t| (t.id, t.display_title().to_owned(), t.main))
                                .collect();
                            if choices.len() > 1 {
                                choices.sort_by_key(|(_, _, main)| !main);
                                let switch_view = view.clone();
                                menu =
                                    menu.submenu("切换会话", w, cx, move |mut menu, _, _| {
                                        for (target, title, main) in &choices {
                                            let target = *target;
                                            let v = switch_view.clone();
                                            let label = if *main {
                                                format!("★ {title}")
                                            } else {
                                                title.clone()
                                            };
                                            menu = menu.item(
                                                PopupMenuItem::new(label)
                                                    .checked(target == id)
                                                    .on_click(move |_, w, cx| {
                                                        let _ = v.update(cx, |chat, cx| {
                                                            chat.select(Thread::Bot(target), w, cx);
                                                            chat.draft.focus_handle(cx).focus(w);
                                                        });
                                                    }),
                                            );
                                        }
                                        menu
                                    });
                            }
                        }
                        if !empty {
                            let fork = view.clone();
                            menu = menu.item(PopupMenuItem::new("从最新消息创建新会话").on_click(
                                move |_, w, cx| {
                                    let _ = fork
                                        .update(cx, |chat, cx| chat.fork_from(thread, None, w, cx));
                                },
                            ));
                        }
                        if let Thread::Bot(id) = thread {
                            let fresh = view.clone();
                            menu = menu.item(
                                PopupMenuItem::new("开始新的上下文")
                                    .disabled(fresh_disabled)
                                    .on_click(move |_, w, cx| {
                                        let _ = fresh.update(cx, |chat, cx| {
                                            chat.start_fresh(id, w, cx);
                                        });
                                    }),
                            );
                        }
                        if let Some((bot, id, is_main)) = main_choice {
                            let main_view = view.clone();
                            menu = menu.item(
                                PopupMenuItem::new("设为主会话").disabled(is_main).on_click(
                                    move |_, w, cx| {
                                        let _ = main_view.update(cx, |chat, cx| {
                                            chat.choose_main_thread(bot, id, w, cx)
                                        });
                                    },
                                ),
                            );
                        }
                        if matches!(thread, Thread::Channel(_)) {
                            let settings = view.clone();
                            menu = menu.item(PopupMenuItem::new("频道决策模型").on_click(
                                move |_, w, cx| {
                                    let _ = settings
                                        .update(cx, |chat, cx| chat.configure_decider(w, cx));
                                },
                            ));
                        }
                        Self::conversation_export_items(
                            menu,
                            view.clone(),
                            thread,
                            &title,
                            empty,
                            ["复制为 Markdown", "下载为 .md"],
                        )
                    }),
            );
        }
        if let Some(room) = discussion_room.filter(|_| beside) {
            heading = heading.child(
                Button::new("close-room-discussion")
                    .compact()
                    .ghost()
                    .icon(gpui_component::IconName::Close)
                    .tooltip("关闭讨论")
                    .on_click(cx.listener(move |chat, _, w, cx| chat.show_room(room, w, cx))),
            );
        }
        let mut chat = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_4()
            .gap_3()
            .child(heading)
            .children(self.execution_banner(cx))
            .children(self.find_bar(cx));
        if self.located.is_some()
            && let Some(thread) = self.selected
        {
            chat = chat.child(
                Button::new("return-to-latest")
                    .label("返回最新消息")
                    .on_click(cx.listener(move |this, _, w, cx| this.select(thread, w, cx))),
            );
        }
        chat = chat.child(
            h_flex().w_full().flex_1().min_h_0().justify_center().child(
                v_flex()
                    .size_full()
                    .when_some(column_cap, |column, cap| column.max_w(px(cap)))
                    .child(match self.selected {
                        Some(thread @ Thread::Bot(id))
                            if self.history.messages.is_empty()
                                && !self.is_busy(thread)
                                && !self.external_runs.contains_key(&thread) =>
                        {
                            match self.store.bot_profile(self.task_owner(id)) {
                                Ok(profile) => self
                                    .empty_private_chat(
                                        id,
                                        profile.name,
                                        &profile.description,
                                        window,
                                        cx,
                                    )
                                    .into_any_element(),
                                Err(_) => history.into_any_element(),
                            }
                        }
                        _ => history.into_any_element(),
                    })
                    .when(self.history.messages.is_empty(), |column| {
                        column
                            .children(self.solo_goal_card(cx.weak_entity(), cx))
                            .children(self.live_preview(
                                conversational,
                                bubble_cap,
                                bubble_fraction,
                                8.,
                                cx,
                            ))
                    }),
            ),
        );
        if let Some(thread) = self.selected {
            if self.teammates_working(thread) {
                chat = chat.child(
                    div()
                        .px_4()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("队友正在工作"),
                );
            }
            chat = chat.children(self.waiting_view(thread, cx));
            if let Thread::Channel(room) = thread {
                chat = chat.children(self.hold_controls(room, cx));
            }
        }
        if let Some(thread) = self.selected
            && let Some(quote) = self.quotes.get(&thread)
        {
            chat =
                chat.child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().truncate().child(format!(
                            "回复 {} · {}",
                            quote.author.as_deref().unwrap_or("你"),
                            quote.excerpt
                        )))
                        .child(Button::new("cancel-quote").label("取消引用").on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.quotes.remove(&thread);
                                cx.notify();
                            }),
                        )),
                );
        }
        if let Some(thread) = self.selected
            && let Some((reason, queue)) = self.failures.get(&thread).cloned().or_else(|| {
                self.stalls.get(&thread).map(|(id, minutes)| {
                    (
                        nexmind::ollama::ReplyError::Idle(*minutes).to_string(),
                        VecDeque::from([Turn::single(*id)]),
                    )
                })
            })
        {
            chat =
                chat.child(format!("回复失败：{reason}")).child(
                    Button::new("retry").label("重试").on_click(cx.listener(
                        move |this, _, _, cx| this.request_reply(thread, queue.clone(), cx),
                    )),
                );
        }
        if let Some(thread) = self.selected {
            {
                for (request, command, _) in &self.observed_approvals {
                    let mut choices = h_flex().gap_2();
                    for (allow, label) in [(false, "拒绝"), (true, "允许一次")] {
                        let request = request.clone();
                        choices = choices.child(
                            Button::new(SharedString::from(format!("codex-{request}-{allow}")))
                                .small()
                                .label(label)
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    match this.store.decide_codex_approval(thread, &request, allow)
                                    {
                                        Ok(true) => {}
                                        Ok(false) => {
                                            w.push_notification("该审批请求已处理或已失效。", cx);
                                        }
                                        Err(e) => {
                                            w.push_notification(e.to_string(), cx);
                                        }
                                    }
                                    if let Err(e) = this.refresh_approvals(cx) {
                                        w.push_notification(e.to_string(), cx);
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                    chat = chat.child(
                        v_flex()
                            .gap_2()
                            .p_3()
                            .border_1()
                            .border_color(cx.theme().border)
                            .child("Codex 请求执行命令")
                            .child(command.clone())
                            .child(choices),
                    );
                }
            }
            chat = chat.child(
                h_flex()
                    .w_full()
                    .justify_center()
                    .child(self.composer(thread, cx)),
            );
        }
        if let Some(blank) = self.blank_chat.as_ref() {
            chat = self.blank_chat_view(blank, window, cx);
        }
        h_flex()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .key_context("NexMind")
            .on_action(cx.listener(|chat, _: &NewTask, w, cx| {
                if let Some(Thread::Bot(id)) = chat.selected {
                    let folder = chat
                        .tasks
                        .iter()
                        .find(|t| t.id == id)
                        .and_then(|t| t.project);
                    chat.quick_task(chat.task_owner(id), folder, w, cx);
                } else if let Some(Thread::Channel(id)) = chat.selected {
                    chat.new_room_task(id, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &find::OpenFind, w, cx| this.open_find(w, cx)))
            .size_full()
            .when(show_sidebar, |root| root.child(sidebar))
            .when(feed_visible, |root| root.child(self.feed_panel(window, cx)))
            .when(
                (!show_feed || discussion_open)
                    && (!narrow || (self.panel.is_none() && !show_sidebar && !self.inbox.open)),
                |root| {
                    root.child(
                        chat.when(!self.error.is_empty() && self.panel.is_none(), |v| {
                            v.child(self.error.clone())
                        })
                        .when(self.panel.is_none(), |v| {
                            v.children(self.roster_error.clone())
                        }),
                    )
                },
            )
            .when(self.panel.is_some(), |root| {
                root.child(panel::Pane {
                    chat: cx.entity(),
                    title,
                    narrow,
                })
            })
            .when(self.inbox.open, |root| {
                root.child(inbox::Pane {
                    chat: cx.entity(),
                    narrow,
                })
            })
            .children(Root::render_dialog_layer(window, cx))
            .children(Root::render_notification_layer(window, cx))
    }
}

fn folders_present(tasks: &[nexmind::tasks::DirectTask], bot: i64) -> bool {
    tasks.iter().filter(|t| t.bot == bot).take(2).count() > 1
        || tasks.iter().any(|t| t.bot == bot && t.project.is_some())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "linux")]
    linux_display::select_backend()?;
    let store = Workspace::local()?;
    let appearance = store.appearance()?;
    let flags = store.sidebar_flags()?;
    let archived = store.archived_bots()?;
    let held = store.room_holds()?;
    let waiting = store.waiting_lines()?;
    let pending_threads = waiting.keys().copied().collect::<Vec<_>>();
    let bots = store.bots()?;
    let mascots = store.mascots()?;
    let teams = store.team_sections()?;
    let tasks = store.direct_tasks()?;
    let folders = store.projects()?;
    let channels = store.channels()?;
    let stalls = store.room_stalls()?;
    let codex_retries = store
        .codex_retries()?
        .into_iter()
        .map(|(thread, bot, reason)| (thread, (reason, VecDeque::from([Turn::single(bot)]))))
        .collect();
    let default_room_limit = store.default_room_limit()?;
    let room_tasks = store.room_threads()?;
    let mut previews = std::collections::HashMap::new();
    for thread in tasks
        .iter()
        .filter(|t| t.selected)
        .map(|t| Thread::Bot(t.id))
        .chain(
            room_tasks
                .iter()
                .filter(|t| t.selected)
                .map(|t| Thread::Channel(t.id)),
        )
    {
        if let Some(text) = store.sidebar_preview(thread)? {
            previews.insert(thread, text);
        }
    }
    let selected = bots
        .first()
        .map(|r| {
            Thread::Bot(
                tasks
                    .iter()
                    .find(|t| t.bot == r.0 && t.selected)
                    .map_or(r.0, |t| t.id),
            )
        })
        .or_else(|| {
            room_tasks
                .iter()
                .find(|t| t.selected)
                .map(|t| Thread::Channel(t.id))
        });
    let pinned = selected
        .map(|thread| store.pinned_message(thread))
        .transpose()?
        .flatten();
    let initial_draft = selected
        .map(|id| store.draft(id))
        .transpose()?
        .unwrap_or_default();
    let history = selected
        .map(|id| store.history(id, None))
        .transpose()?
        .unwrap_or_default();
    let initial_context = match selected {
        Some(Thread::Channel(id)) => Some(store.channel(id)?),
        _ => None,
    };
    let turns = match selected {
        Some(Thread::Channel(id)) => store.turns_per_member(id)?,
        _ => 1,
    };
    let policy = match selected {
        Some(Thread::Channel(id)) => store.room_policy(id)?,
        _ => Policy::First,
    };
    let connection = store.model_connection()?;
    let provider = match &connection {
        Some(c) => nexmind::ollama::Provider::connect(Some(&c.endpoint), None)?,
        None => nexmind::ollama::Provider::configured()?,
    };
    let provider_ready = connection.as_ref().is_none_or(|c| c.credential.is_none());
    let model = match selected {
        Some(Thread::Bot(bot)) => store.scoped_model(bot, store.model_scope(bot, &provider)?)?,
        _ => None,
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let handle = runtime.handle().clone();
    let (upkeep_provider, saved_provider) =
        tokio::sync::watch::channel(provider_ready.then(|| (connection.clone(), provider.clone())));
    if let Some(path) = store.search_path() {
        handle.spawn(Workspace::memory_clock(path.clone(), move |saved| {
            saved_provider
                .borrow()
                .as_ref()
                .filter(|(c, _)| c == &saved)
                .map(|(_, p)| p.clone())
        }));
        handle.spawn(nexmind::routines::desktop_clock(path));
    }

    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            folder_icons::bind(cx);
            task_picker::bind(cx);
            let find_key = if cfg!(target_os = "macos") {
                "cmd-f"
            } else {
                "ctrl-f"
            };
            let composer = Some("ChatComposer > Input");
            let mentions = Some("ChatMentions > Input");
            cx.bind_keys([
                KeyBinding::new(
                    "shift-enter",
                    gpui_component::input::Enter { secondary: false },
                    Some("QuestionAnswer > Input"),
                ),
                KeyBinding::new("tab", team_import::NextControl, Some("DepartmentShare")),
                KeyBinding::new(
                    "shift-tab",
                    team_import::PreviousControl,
                    Some("DepartmentShare"),
                ),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-t"
                    } else {
                        "ctrl-t"
                    },
                    NewTask,
                    Some("NexMind"),
                ),
                KeyBinding::new("enter", panel::TogglePanel, Some("FileOpener")),
                KeyBinding::new("space", panel::TogglePanel, Some("FileOpener")),
                KeyBinding::new("escape", panel::DismissPanel, Some("Details")),
                KeyBinding::new("escape", panel::DismissPanel, Some("SettingsJob > Input")),
                KeyBinding::new("escape", panel::DismissPanel, Some("HeroInput > Input")),
                KeyBinding::new("enter", panel::TogglePanel, Some("HeroField")),
                KeyBinding::new("space", panel::TogglePanel, Some("HeroField")),
                KeyBinding::new("escape", panel::DismissPanel, Some("InboxPanel")),
                KeyBinding::new("escape", panel::DismissPanel, Some("InboxPanel > Input")),
                KeyBinding::new("enter", panel::TogglePanel, Some("Identity")),
                KeyBinding::new("space", panel::TogglePanel, Some("Identity")),
                KeyBinding::new(find_key, find::OpenFind, Some("NexMind")),
                KeyBinding::new(find_key, find::OpenFind, Some("Input")),
                KeyBinding::new("enter", find::NextHit, Some("ConversationFind > Input")),
                KeyBinding::new(
                    "shift-enter",
                    find::PreviousHit,
                    Some("ConversationFind > Input"),
                ),
                KeyBinding::new("escape", find::CloseFind, Some("ConversationFind > Input")),
                KeyBinding::new("escape", ToggleSidebarSearch, Some("SidebarSearch > Input")),
                KeyBinding::new("enter", ToggleSidebarSearch, Some("SidebarSearchToggle")),
                KeyBinding::new("space", ToggleSidebarSearch, Some("SidebarSearchToggle")),
                KeyBinding::new("up", PreviousMention, mentions),
                KeyBinding::new("down", NextMention, mentions),
                KeyBinding::new("tab", PickMention, mentions),
                KeyBinding::new("enter", PickMention, mentions),
                KeyBinding::new("escape", CloseMentions, mentions),
                KeyBinding::new("secondary-enter", SendDraft, mentions),
                KeyBinding::new("shift-enter", InsertBreak, mentions),
                KeyBinding::new("enter", SendDraft, Some("FeedComposer > Input")),
                KeyBinding::new("shift-enter", InsertBreak, Some("FeedComposer > Input")),
                KeyBinding::new("enter", SendDraft, Some("BlankComposer > Input")),
                KeyBinding::new("secondary-enter", SendDraft, Some("BlankComposer > Input")),
                KeyBinding::new("enter", SendDraft, composer),
                KeyBinding::new("secondary-enter", SendDraft, composer),
                KeyBinding::new("shift-enter", InsertBreak, composer),
                KeyBinding::new("escape", CancelQuote, composer),
            ]);
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            cx.open_window(WindowOptions::default(), move |window, cx| {
                window.set_window_title("NexMind");
                appearance::apply(appearance, window, cx);
                let view = cx.new(|cx| {
                    let appearance_observer =
                        cx.observe_window_appearance(window, |this: &mut Chat, window, cx| {
                            if this.appearance == nexmind::appearance::Appearance::System {
                                appearance::apply(this.appearance, window, cx);
                                cx.notify();
                            }
                        });
                    let inbox_search =
                        cx.new(|cx| InputState::new(window, cx).placeholder("搜索收件箱"));
                    cx.subscribe(
                        &inbox_search,
                        |chat: &mut Chat, input, event: &InputEvent, cx| {
                            if matches!(event, InputEvent::Change) {
                                chat.inbox.query = input.read(cx).value().to_lowercase();
                                cx.notify();
                            }
                        },
                    )
                    .detach();
                    let sidebar_search =
                        cx.new(|cx| InputState::new(window, cx).placeholder("搜索会话"));
                    let search_subscription = cx.subscribe(
                        &sidebar_search,
                        |this: &mut Chat, _, event: &InputEvent, cx| {
                            if matches!(event, InputEvent::Change) {
                                this.search_messages(cx);
                            }
                        },
                    );
                    let codex_path = cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder("自动检测或输入可执行文件绝对路径")
                            .default_value(store.codex_path().unwrap_or_default())
                    });
                    let model_search =
                        cx.new(|cx| InputState::new(window, cx).placeholder("搜索模型"));
                    let subscription =
                        cx.subscribe(&model_search, |_, _, event: &InputEvent, cx| {
                            if matches!(event, InputEvent::Change) {
                                cx.notify();
                            }
                        });
                    let draft = cx.new(|cx| {
                        InputState::new(window, cx)
                            .auto_grow(1, 6)
                            .placeholder("输入消息")
                            .default_value(initial_draft.clone())
                    });
                    let mention_observer =
                        cx.observe_in(&draft, window, |chat: &mut Chat, _, w, cx| {
                            chat.update_mentions(w, cx)
                        });
                    let draft_subscription =
                        cx.subscribe(&draft, |chat: &mut Chat, _, event: &InputEvent, cx| {
                            match event {
                                InputEvent::Change => {
                                    chat.schedule_draft(cx);
                                    cx.notify();
                                }
                                InputEvent::Blur => {
                                    if let Err(e) = chat.flush_draft(cx) {
                                        chat.error = e.to_string();
                                        cx.notify();
                                    }
                                }
                                _ => {}
                            }
                        });
                    let feed_input = cx.new(|cx| {
                        InputState::new(window, cx)
                            .auto_grow(1, 6)
                            .placeholder("发起新讨论")
                    });
                    cx.subscribe(&feed_input, |chat: &mut Chat, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            chat.feed_edited(cx);
                        }
                        if matches!(event, InputEvent::Blur)
                            && let Err(e) = chat.flush_feed(cx)
                        {
                            chat.error = e.to_string();
                            cx.notify();
                        }
                    })
                    .detach();
                    cx.on_release(|chat: &mut Chat, cx| {
                        if let Err(e) = chat.flush_feed(cx) {
                            eprintln!("Saving room feed draft: {e}");
                        }
                        if let Err(e) = chat.flush_draft(cx) {
                            eprintln!("Saving draft on close: {e}");
                        }
                    })
                    .detach();
                    let task_filter =
                        cx.new(|cx| InputState::new(window, cx).placeholder("查找会话或文件夹"));
                    cx.subscribe(
                        &task_filter,
                        |chat: &mut Chat, _, event: &InputEvent, cx| {
                            if matches!(event, InputEvent::Change) {
                                chat.task_match = 0;
                                cx.notify();
                            }
                        },
                    )
                    .detach();
                    let picker_title =
                        cx.new(|cx| InputState::new(window, cx).placeholder("会话名称"));
                    cx.subscribe_in(
                        &picker_title,
                        window,
                        |chat: &mut Chat, _, event: &InputEvent, w, cx| {
                            if matches!(event, InputEvent::Blur) {
                                chat.finish_picker_title(true, w, cx);
                            }
                        },
                    )
                    .detach();
                    Chat {
                        playback: None,
                        picker_title,
                        picker_renaming: None,
                        picker_dismiss: None,
                        inbox: Default::default(),
                        routine_page: None,
                        map_page: None,
                        task_filter,
                        wake: None,
                        task_match: 0,
                        appearance,
                        chat_width: store.chat_width().unwrap_or_default(),
                        colored_bubbles: store.colored_bubbles().unwrap_or(true),
                        advanced_sidebar: store.advanced_mode().unwrap_or(false),
                        bubble_color: selected.and_then(|t| match t {
                            Thread::Bot(bot) => store.bot_color(bot).ok(),
                            Thread::Channel(_) => None,
                        }),
                        _appearance_observer: appearance_observer,
                        file_opener: None,
                        panel: None,
                        memory_settings_editor: None,
                        panel_focus: cx.focus_handle(),
                        hero_focus: [
                            cx.focus_handle().tab_stop(true),
                            cx.focus_handle().tab_stop(true),
                            cx.focus_handle().tab_stop(true),
                        ],
                        hero_edit: None,
                        bot_settings: None,
                        blank_chat: None,
                        switch_scroll: ScrollHandle::new(),
                        switch_trigger: cx.focus_handle().tab_stop(true),
                        switch_options: Vec::new(),
                        panel_opener: cx.focus_handle().tab_stop(true),
                        pinned,
                        narrow_sidebar: false,
                        previous_narrow: None,
                        routing: Default::default(),
                        find: None,
                        held,
                        picker: Default::default(),
                        _mention_observer: mention_observer,
                        profile: None,
                        previews,
                        hits: Vec::new(),
                        search_generation: Arc::new(AtomicU64::new(0)),
                        searching: false,
                        search_error: None,
                        located: None,
                        quotes: Default::default(),
                        inbox_search,
                        sidebar_search,
                        sidebar_search_open: false,
                        sidebar_search_toggle: cx.focus_handle(),
                        sidebar_search_group: cx.focus_handle(),
                        _sidebar_search_subscription: search_subscription,
                        archived,
                        archive_undo: None,
                        roster_watch: None,
                        roster_error: None,
                        relative_clock: None,
                        wait_retry: Default::default(),
                        waiting,
                        creating: false,
                        codex_path,
                        model_search,
                        _model_search_subscription: subscription,
                        runtime: handle,
                        upkeep_provider,
                        provider,
                        connection,
                        provider_ready,
                        connection_saving: false,
                        discovery_epoch: 0,
                        model,
                        models: Vec::new(),
                        discovering: false,
                        provider_status: String::new(),
                        pending: Default::default(),
                        external_runs: Default::default(),
                        external_text: Default::default(),
                        failures: codex_retries,
                        instructions: cx.new(|cx| {
                            InputState::new(window, cx).default_value(
                                initial_context
                                    .as_ref()
                                    .map(|c| c.instructions.clone())
                                    .unwrap_or_default(),
                            )
                        }),
                        folder: cx.new(|cx| {
                            InputState::new(window, cx).default_value(
                                initial_context
                                    .as_ref()
                                    .map(|c| c.folder.clone())
                                    .unwrap_or_default(),
                            )
                        }),
                        turns,
                        policy,
                        members: initial_context.map(|c| c.members).unwrap_or_default(),
                        store,
                        flags,
                        bots,
                        mascots,
                        teams,
                        tree: projects::Tree {
                            folders,
                            expanded: selected
                                .and_then(|t| match t {
                                    Thread::Bot(id) => {
                                        tasks.iter().find(|t| t.id == id).map(|t| t.bot)
                                    }
                                    _ => None,
                                })
                                .filter(|bot| folders_present(&tasks, *bot))
                                .into_iter()
                                .collect(),
                            ..Default::default()
                        },
                        tasks,
                        channels,
                        stalls,
                        default_room_limit,
                        room_tasks,
                        feed: None,
                        feed_input,
                        observed_approvals: Vec::new(),
                        approval_refresh: None,
                        saved_draft: initial_draft,
                        recipient_hint: String::new(),
                        reply_hint: false,
                        draft_timer: None,
                        _draft_subscription: draft_subscription,
                        selected,
                        raw_messages: Default::default(),
                        expanded_galleries: Default::default(),
                        list: {
                            let count =
                                history.messages.len() + usize::from(history.earlier.is_some());
                            let list = ListState::new(count, ListAlignment::Top, px(250.));
                            list.scroll_to(ListOffset {
                                item_ix: count,
                                offset_in_item: px(0.),
                            });
                            list
                        },
                        history,
                        reply_motion: ReplyMotion::default(),
                        name: cx
                            .new(|cx| InputState::new(window, cx).placeholder("机器人或频道名称")),
                        draft,
                        error: String::new(),
                    }
                });
                view.update(cx, |chat, cx| {
                    if let Some(thread) = chat.selected {
                        chat.update_composer_recipient(thread, window, cx);
                    }
                    if let Err(e) = chat.watch_roster(window, cx) {
                        chat.error = e.to_string();
                    }
                    if let Some(Thread::Channel(id)) = chat.selected
                        && let Ok(room) = chat.store.room_owner(id)
                    {
                        chat.show_room(room, window, cx);
                    }
                    if !chat.provider_ready {
                        chat.restore_connection(cx);
                    }
                    for thread in pending_threads {
                        chat.schedule_waiting(thread, cx);
                    }
                });
                let chat = view.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    let Some(view) = chat.upgrade() else {
                        return true;
                    };
                    if !view.update(cx, |chat, cx| chat.flush_instructions(window, cx)) {
                        return false;
                    }
                    let settings = view
                        .read(cx)
                        .memory_settings_editor
                        .as_ref()
                        .and_then(WeakEntity::upgrade);
                    if let Some(page) = settings
                        && !page.update(cx, |page, cx| page.finish_editing(window, cx))
                    {
                        return false;
                    }
                    if let Some(panel::Detail::Memory(page)) = view.read(cx).panel.as_ref() {
                        let page = page.clone();
                        return page.update(cx, |page, cx| page.finish_editing(window, cx));
                    }
                    true
                });
                cx.new(|cx| Root::new(view, window, cx))
            })
            .expect("Open desktop window");
            cx.activate(true);
        });
    Ok(())
}
