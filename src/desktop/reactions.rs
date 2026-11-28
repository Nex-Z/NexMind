use super::*;
use gpui_component::popover::Popover;
use nexmind::reactions::{CHOICES, Reaction};

impl Chat {
    fn set_reaction(
        &mut self,
        thread: Thread,
        id: i64,
        emoji: &str,
        on: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = self
            .store
            .public_message_number(thread, id)
            .and_then(|n| self.store.react(thread, n, emoji, Some(on), false));
        match result {
            Ok(receipt) => {
                if self.selected == Some(thread) {
                    if let Err(e) = self
                        .store
                        .refresh_reactions(thread, &mut self.history)
                        .and_then(|_| self.store.refresh_questions(thread, &mut self.history))
                    {
                        self.error = e.to_string();
                    }
                }
                if matches!(receipt["delivery"].as_str(), Some("queued" | "answered")) {
                    self.refresh_waiting();
                    self.schedule_waiting(thread, cx);
                }
            }
            Err(e) => w.push_notification(e.to_string(), cx),
        }
        cx.notify();
    }
}
pub(super) fn chip(view: WeakEntity<Chat>, thread: Thread, id: i64, r: &Reaction) -> AnyElement {
    let emoji = r.emoji.clone();
    Button::new(("reaction-chip", id as usize))
        .compact()
        .ghost()
        .selected(true)
        .label(format!("{emoji} 1"))
        .tooltip("你 · 点击移除回应")
        .on_click(move |_, w, cx| {
            let _ = view.update(cx, |c, cx| c.set_reaction(thread, id, &emoji, false, w, cx));
        })
        .into_any_element()
}
#[derive(IntoElement)]
pub(super) struct Picker {
    pub(super) view: WeakEntity<Chat>,
    pub(super) thread: Thread,
    pub(super) id: i64,
    pub(super) selected: Option<String>,
    pub(super) assistant: bool,
}
impl RenderOnce for Picker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            view,
            thread,
            id,
            selected,
            assistant,
        } = self;
        let nav = window.use_keyed_state(("reaction-nav", id as usize), cx, |_, cx| {
            (cx.focus_handle(), 0usize)
        });
        let focus = nav.read(cx).0.clone();
        let reset = nav.clone();
        let initial = selected
            .as_deref()
            .and_then(|s| CHOICES.iter().position(|e| *e == s))
            .unwrap_or(0);
        let pop = Popover::new(("reaction-picker", id as usize))
            .anchor(if assistant {
                Corner::TopLeft
            } else {
                Corner::TopRight
            })
            .track_focus(&focus)
            .on_open_change(move |opened, _, cx| {
                if *opened {
                    reset.update(cx, |n, _| n.1 = initial);
                }
            })
            .trigger(
                Button::new(("react", id as usize))
                    .compact()
                    .ghost()
                    .label("☺")
                    .tooltip("添加回应"),
            )
            .content(move |_, _, pcx| {
                let index = nav.read(pcx).1;
                let keys = nav.clone();
                let state = pcx.weak_entity();
                let chat = view.clone();
                let own = selected.clone();
                let mut row = h_flex()
                    .gap_1()
                    .id("reaction-options")
                    .track_focus(&focus)
                    .on_key_down(move |event: &KeyDownEvent, w, cx| {
                        let last = CHOICES.len() - 1;
                        let i = keys.read(cx).1;
                        let next = match event.keystroke.key.as_str() {
                            "left" => (i + last) % CHOICES.len(),
                            "right" => (i + 1) % CHOICES.len(),
                            "home" => 0,
                            "end" => last,
                            "enter" | "space" => {
                                let emoji = CHOICES[i];
                                let _ = state.update(cx, |p, cx| p.dismiss(w, cx));
                                let _ = chat.update(cx, |c, cx| {
                                    c.set_reaction(
                                        thread,
                                        id,
                                        emoji,
                                        own.as_deref() != Some(emoji),
                                        w,
                                        cx,
                                    )
                                });
                                cx.stop_propagation();
                                return;
                            }
                            _ => return,
                        };
                        cx.stop_propagation();
                        keys.update(cx, |n, _| n.1 = next);
                        let _ = state.update(cx, |_, cx| cx.notify());
                    });
                for (i, emoji) in CHOICES.into_iter().enumerate() {
                    let v = view.clone();
                    let pop = pcx.weak_entity();
                    let mine = selected.as_deref() == Some(emoji);
                    row = row.child(
                        Button::new(("reaction-choice", i))
                            .compact()
                            .ghost()
                            .selected(mine)
                            .when(i == index, |b| b.outline())
                            .label(emoji)
                            .on_click(move |_, w, cx| {
                                let _ = pop.update(cx, |p, cx| p.dismiss(w, cx));
                                let _ = v.update(cx, |c, cx| {
                                    c.set_reaction(thread, id, emoji, !mine, w, cx)
                                });
                            }),
                    );
                }
                row
            });
        div()
            .opacity(0.)
            .group_hover("reaction-row", |s| s.opacity(1.))
            .child(pop)
            .into_any_element()
    }
}
