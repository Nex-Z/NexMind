use super::*;
use nexmind::mentions::{Choice, filter, query_at};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Picker {
    trigger: Option<(i64, usize, String)>,
    choices: Vec<Choice>,
    pub(super) index: usize,
    scroll: ScrollHandle,
    pub picks: HashMap<Thread, Vec<(i64, String)>>,
}

impl Picker {
    pub fn open(&self) -> bool {
        !self.choices.is_empty()
    }
    pub fn close(&mut self) {
        self.choices.clear();
    }
}

impl Chat {
    pub(super) fn update_mentions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let trigger = match self.selected {
            Some(Thread::Channel(room)) if self.draft.focus_handle(cx).is_focused(w) => {
                let state = self.draft.read(cx);
                let body = state.value();
                query_at(&body, state.cursor())
                    .map(|(start, query)| (room, start, query.to_owned()))
            }
            _ => None,
        };
        if trigger == self.picker.trigger {
            return;
        }
        self.picker.close();
        if let Some((room, _, query)) = &trigger {
            match self.store.mention_choices(*room) {
                Ok(mut choices) => {
                    filter(&mut choices, query);
                    self.picker.choices = choices;
                    self.picker.index = 0;
                    self.picker.scroll.scroll_to_top_of_item(0);
                }
                Err(e) => self.error = e.to_string(),
            }
        }
        self.picker.trigger = trigger;
        cx.notify();
    }

    pub(super) fn step_mention(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.picker.open() {
            self.picker.index = (self.picker.index as isize + delta)
                .rem_euclid(self.picker.choices.len() as isize)
                as usize;
            self.picker.scroll.scroll_to_item(self.picker.index);
            cx.notify();
        }
    }

    pub(super) fn accept_mention(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(choice) = self.picker.choices.get(index).cloned() else {
            return;
        };
        let Some((room, start, ref query)) = self.picker.trigger else {
            return;
        };
        let state = self.draft.read(cx);
        let text = state.value();
        let end = state.cursor();
        if self.selected != Some(Thread::Channel(room))
            || query_at(&text, end) != Some((start, query.as_str()))
        {
            return;
        }
        let range = text[..start].encode_utf16().count()..text[..end].encode_utf16().count();
        let inserted = self.draft.update(cx, |state, cx| {
            if state.marked_text_range(w, cx).is_some() {
                return false;
            }
            state.replace_text_in_range(Some(range), &format!("@{} ", choice.name), w, cx);
            true
        });
        if !inserted {
            return;
        }
        if let Some(bot) = choice.bot {
            let picks = self.picker.picks.entry(Thread::Channel(room)).or_default();
            picks.retain(|p| p.0 != bot);
            picks.push((bot, choice.name));
        }
        self.picker.close();
        self.draft.focus_handle(cx).focus(w);
        cx.notify();
    }

    pub(super) fn mention_menu(&self, cx: &Context<Self>) -> Stateful<Div> {
        let mut list = v_flex()
            .id("mention-list")
            .bg(cx.theme().popover)
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .max_h(px(168.))
            .overflow_y_scroll()
            .track_scroll(&self.picker.scroll);
        for (index, choice) in self.picker.choices.iter().enumerate() {
            list = list.child(
                h_flex()
                    .id(("mention-choice", index))
                    .px_2()
                    .gap_2()
                    .h_7()
                    .flex_shrink_0()
                    .when(self.picker.index == index, |row| row.bg(cx.theme().accent))
                    .hover(|row| row.bg(cx.theme().muted))
                    .cursor_pointer()
                    .child(format!("@{}", choice.name))
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(choice.detail.clone()),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, w, cx| {
                            w.prevent_default();
                            this.accept_mention(index, w, cx);
                        }),
                    ),
            );
        }
        list
    }
}
