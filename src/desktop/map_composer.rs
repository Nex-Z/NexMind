use super::*;
use gpui_component::{Disableable, IconName, Sizable};
use nexmind::map_delivery::{AddressBook, Delivery};
use nexmind::team_map::MapTeam;
use std::collections::BTreeMap;

pub(super) struct Form {
    input: Entity<InputState>,
    _watch: Subscription,
    roster: AddressBook,
    last: Option<(String, usize, bool)>,
    options: Vec<usize>,
    index: usize,
    scroll: ScrollHandle,
    pub preview: Delivery,
    sent: Option<Delivery>,
    expanded: bool,
    pub flash: Vec<i64>,
    timer: Option<Task<()>>,
}

impl Form {
    pub fn new(
        teams: &BTreeMap<i64, MapTeam>,
        bots: &[(i64, String)],
        w: &mut Window,
        cx: &mut Context<Chat>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .auto_grow(1, 6)
                .placeholder("@ 成员、部门或 everyone 发送消息…")
        });
        let watch = cx.observe_in(&input, w, |chat, _, w, cx| {
            if let Some(p) = &mut chat.map_page {
                p.form.refresh(w, cx);
            }
        });
        Self {
            input,
            _watch: watch,
            roster: AddressBook::new(teams, bots),
            last: None,
            options: Vec::new(),
            index: 0,
            scroll: ScrollHandle::new(),
            preview: Delivery::default(),
            sent: None,
            expanded: false,
            flash: vec![],
            timer: None,
        }
    }
    pub fn replace_roster(
        &mut self,
        teams: &BTreeMap<i64, MapTeam>,
        bots: &[(i64, String)],
        w: &Window,
        cx: &mut Context<Chat>,
    ) {
        self.roster = AddressBook::new(teams, bots);
        self.last = None;
        self.refresh(w, cx);
    }
    fn refresh(&mut self, w: &Window, cx: &mut Context<Chat>) {
        let field = self.input.read(cx);
        let key = (
            field.value().to_string(),
            field.cursor(),
            self.input.focus_handle(cx).is_focused(w),
        );
        if self.last.as_ref() == Some(&key) {
            return;
        }
        self.preview = self.roster.delivery(&key.0, false);
        self.options.clear();
        if key.2
            && let Some((_, term)) = nexmind::mentions::query_at(&key.0, key.1)
        {
            let term_lower = term.trim().to_lowercase();
            let choices = &self.roster.choices;
            if !(term.ends_with(' ') && choices.iter().any(|a| a.name.to_lowercase() == term_lower))
            {
                self.options = choices
                    .iter()
                    .enumerate()
                    .filter(|(i, a)| {
                        !a.bots.is_empty()
                            && (*i != 0 || a.bots.len() > 1)
                            && a.name.to_lowercase().contains(&term_lower)
                    })
                    .map(|(i, _)| i)
                    .collect();
            }
        }
        self.last = Some(key);
        self.index = 0;
        self.scroll.scroll_to_top_of_item(0);
        cx.notify();
    }
    fn pick(&mut self, i: usize, w: &mut Window, cx: &mut Context<Chat>) {
        let Some(&id) = self.options.get(i) else {
            return;
        };
        let s = self.input.read(cx);
        let text = s.value();
        let end = s.cursor();
        let Some((start, _)) = nexmind::mentions::query_at(&text, end) else {
            return;
        };
        let range = text[..start].encode_utf16().count()..text[..end].encode_utf16().count();
        let tag = format!("@{} ", self.roster.choices[id].name);
        self.input.update(cx, |state, cx| {
            if state.marked_text_range(w, cx).is_none() {
                state.replace_text_in_range(Some(range), &tag, w, cx);
            }
        });
        self.input.focus_handle(cx).focus(w);
        self.refresh(w, cx);
    }
}

impl Chat {
    fn send_map(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.map_page else { return };
        if p.form
            .input
            .update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
        {
            return;
        }
        let text = p.form.input.read(cx).value();
        match self.store.send_map_text(&text, self.provider.scope()) {
            Ok(receipt) if !receipt.bots.is_empty() => {
                p.form.flash = receipt.bots.clone();
                p.form.sent = Some(receipt);
                p.form.expanded = false;
                p.form.input.update(cx, |s, cx| s.set_value("", w, cx));
                p.form.refresh(w, cx);
                let timer = cx
                    .background_executor()
                    .timer(std::time::Duration::from_millis(1600));
                p.form.timer = Some(cx.spawn(async move |v, cx| {
                    timer.await;
                    let _ = v.update(cx, |chat, cx| {
                        if let Some(p) = &mut chat.map_page {
                            p.form.flash.clear();
                            cx.notify();
                        }
                    });
                }));
                if let Err(e) = self.sync_catalog(w, cx) {
                    self.error = e.to_string();
                }
            }
            Ok(_) => w.push_notification("请标记至少一位当前成员", cx),
            Err(e) => w.push_notification(e.to_string(), cx),
        }
        cx.notify();
    }

    fn map_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.map_page
            && !p.form.options.is_empty()
        {
            let f = &mut p.form;
            f.index = (f.index as isize + delta).rem_euclid(f.options.len() as isize) as usize;
            f.scroll.scroll_to_item(f.index);
            cx.notify();
        }
    }

    pub(super) fn map_composer(&self, f: &Form, cx: &Context<Self>) -> Div {
        let mut box_ = v_flex()
            .relative()
            .w_full()
            .max_w(px(620.))
            .gap_1()
            .occlude();
        if let Some(sent) = &f.sent {
            let others = sent
                .bots
                .iter()
                .filter(|id| Some(**id) != sent.chief)
                .filter_map(|id| self.bots.iter().find(|b| b.0 == *id))
                .collect::<Vec<_>>();
            let limit = if f.expanded || others.len() <= 3 {
                others.len()
            } else {
                2
            };
            let mut row = h_flex()
                .w_full()
                .gap_1()
                .px_2()
                .rounded_lg()
                .bg(cx.theme().popover)
                .flex_wrap();
            if let Some(chief) = sent
                .chief
                .and_then(|id| self.bots.iter().find(|b| b.0 == id))
            {
                row = row.child(format!("已交给负责人 {}", chief.1));
            }
            if !others.is_empty() {
                row = row.child("已发送给");
            }
            for (id, name) in others.iter().take(limit).copied() {
                let target = self.sidebar_thread(*id);
                row = row.child(
                    Button::new(("sent-map-bot", *id as usize))
                        .ghost()
                        .compact()
                        .label(name.clone())
                        .on_click(cx.listener(move |c, _, w, cx| c.select(target, w, cx))),
                );
            }
            if limit < others.len() {
                row = row.child(
                    Button::new("show-all-recipients")
                        .ghost()
                        .compact()
                        .label(format!("等 {} 人", others.len() - limit))
                        .on_click(cx.listener(|c, _, _, cx| {
                            if let Some(p) = &mut c.map_page {
                                p.form.expanded = true;
                                cx.notify();
                            }
                        })),
                );
            }
            row = row.child(div().flex_1()).child(
                Button::new("close-map-receipt")
                    .ghost()
                    .compact()
                    .icon(IconName::Close)
                    .on_click(cx.listener(|c, _, _, cx| {
                        if let Some(p) = &mut c.map_page {
                            p.form.sent = None;
                            cx.notify();
                        }
                    })),
            );
            box_ = box_.child(row.text_xs());
        }
        if !f.options.is_empty() {
            let mut menu = v_flex()
                .id("map-mention-menu")
                .max_h(px(168.))
                .overflow_y_scroll()
                .track_scroll(&f.scroll)
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().popover);
            for (index, &i) in f.options.iter().enumerate() {
                let addr = &f.roster.choices[i];
                menu = menu.child(
                    h_flex()
                        .id(("map-mention", index))
                        .h_7()
                        .flex_shrink_0()
                        .px_2()
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .when(index == f.index, |v| v.bg(cx.theme().accent))
                        .hover(|v| v.bg(cx.theme().muted))
                        .child(format!("@{}", addr.name))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(addr.detail.clone()),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |c, _, w, cx| {
                                w.prevent_default();
                                if let Some(p) = &mut c.map_page {
                                    p.form.pick(index, w, cx);
                                }
                            }),
                        ),
                );
            }
            box_ = box_.child(menu);
        }
        let input = Input::new(&f.input)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false);
        let send = Button::new("send-map-message")
            .with_size(px(32.))
            .rounded(px(16.))
            .custom(
                gpui_component::button::ButtonCustomVariant::new(cx)
                    .color(rgb(0x0e70d9).into())
                    .hover(rgb(0x0964c4).into())
                    .active(rgb(0x0759b3).into())
                    .foreground(rgb(0xffffff).into()),
            )
            .icon(IconName::ArrowUp)
            .tooltip("发送消息")
            .disabled(f.preview.bots.is_empty())
            .on_click(cx.listener(|c, _, w, cx| c.send_map(w, cx)));
        let compose = h_flex()
            .w_full()
            .rounded_xl()
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .bg(cx.theme().popover)
            .px_3()
            .py_2()
            .gap_2()
            .key_context(if f.options.is_empty() {
                "ChatComposer"
            } else {
                "ChatMentions"
            })
            .on_action(cx.listener(|c, _: &NextMention, _, cx| c.map_step(1, cx)))
            .on_action(cx.listener(|c, _: &PreviousMention, _, cx| c.map_step(-1, cx)))
            .on_action(cx.listener(|c, _: &PickMention, w, cx| {
                if let Some(p) = &mut c.map_page {
                    p.form.pick(p.form.index, w, cx);
                }
            }))
            .on_action(cx.listener(|c, _: &CloseMentions, _, cx| {
                if let Some(p) = &mut c.map_page {
                    p.form.options.clear();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|c, _: &InsertBreak, w, cx| {
                if let Some(p) = &mut c.map_page {
                    p.form.input.update(cx, |s, cx| {
                        if s.marked_text_range(w, cx).is_none() {
                            s.replace("\n", w, cx);
                        }
                    });
                }
            }))
            .on_action(cx.listener(|c, _: &SendDraft, w, cx| c.send_map(w, cx)))
            .child(div().flex_1().min_w_0().child(input))
            .child(send);
        box_ = box_.child(compose);
        if !f.preview.text.is_empty() {
            let hint = if f.preview.bots.is_empty() {
                "请用 @ 标记成员或部门".to_owned()
            } else if let Some((_, name)) = f
                .preview
                .chief
                .and_then(|id| self.bots.iter().find(|b| b.0 == id))
            {
                format!("将交给负责人 {name}")
            } else {
                format!("将发送给 {} 名成员", f.preview.bots.len())
            };
            box_ = box_.child(
                div()
                    .px_3()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(hint),
            );
        }
        h_flex()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(20.))
            .px_4()
            .justify_center()
            .child(box_)
    }
}
