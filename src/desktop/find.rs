use super::*;
use gpui_component::Disableable;

actions!(find, [OpenFind, NextHit, PreviousHit, CloseFind]);

pub(super) struct Bar {
    input: Entity<InputState>,
    hits: Vec<Hit>,
    index: usize,
    loading: bool,
    generation: Arc<AtomicU64>,
    _subscription: Subscription,
}
impl Bar {
    pub(super) fn current_hit(&self) -> Option<&Hit> {
        self.hits.get(self.index)
    }
}
impl Drop for Bar {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }
}

impl Chat {
    pub(super) fn open_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_none() {
            return;
        }
        if w.viewport_size().width < px(768.) {
            self.narrow_sidebar = false;
            if self.panel.is_some() {
                self.close_details(w, cx);
            }
        }
        if self.find.is_none() {
            let input = cx.new(|cx| InputState::new(w, cx).placeholder("在当前会话中查找"));
            let sub = cx.subscribe_in(&input, w, |chat, _, ev: &InputEvent, w, cx| {
                if matches!(ev, InputEvent::Change) {
                    chat.find_changed(w, cx);
                }
            });
            self.find = Some(Bar {
                input,
                hits: Vec::new(),
                index: 0,
                loading: false,
                generation: Default::default(),
                _subscription: sub,
            });
        }
        if let Some(bar) = &self.find {
            bar.input.focus_handle(cx).focus(w);
        }
        cx.notify();
    }
    fn find_changed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(bar), Some(thread), Some(path)) =
            (&mut self.find, self.selected, self.store.search_path())
        else {
            return;
        };
        let query = bar.input.read(cx).value().trim().to_owned();
        let generation = bar.generation.clone();
        let current = generation.fetch_add(1, Ordering::Relaxed) + 1;
        bar.index = 0;
        bar.hits.clear();
        bar.loading = !query.is_empty();
        cx.notify();
        if query.is_empty() {
            return;
        }
        let task = self.runtime.spawn(super::search_after_edit(
            path,
            query,
            Some(thread),
            generation.clone(),
            current,
        ));
        cx.spawn_in(w, async move |view, cx| {
            let result = task.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = cx.update(|w, cx| {
                view.update(cx, |chat, cx| {
                    if generation.load(Ordering::Relaxed) != current
                        || chat.selected != Some(thread)
                    {
                        return;
                    }
                    let Some(bar) = chat.find.as_mut() else {
                        return;
                    };
                    bar.loading = false;
                    match result {
                        Ok(hits) => {
                            bar.hits = hits;
                            chat.move_hit(0, w, cx);
                        }
                        Err(e) => chat.error = e,
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }
    fn move_hit(&mut self, delta: isize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = &mut self.find else { return };
        if bar.hits.is_empty() {
            return;
        }
        bar.index = (bar.index as isize + delta).rem_euclid(bar.hits.len() as isize) as usize;
        let hit = &bar.hits[bar.index];
        let (thread, id) = (hit.thread, hit.message);
        self.locate(thread, id, w, cx);
    }
    pub(super) fn close_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.draft.focus_handle(cx).focus(w);
        cx.notify();
    }
    pub(super) fn find_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let bar = self.find.as_ref()?;
        let status = if bar.loading {
            "正在查找…".into()
        } else if !bar.hits.is_empty() {
            format!("{} / {}", bar.index + 1, bar.hits.len())
        } else if bar.input.read(cx).value().trim().is_empty() {
            String::new()
        } else {
            "没有结果".into()
        };
        let empty = bar.hits.is_empty();
        let compose = |this: &mut Chat, w: &mut Window, cx: &mut Context<Chat>| {
            this.find.as_ref().is_some_and(|b| {
                b.input
                    .update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
            })
        };
        Some(
            h_flex()
                .key_context("ConversationFind")
                .gap_1()
                .on_action(cx.listener(move |this, _: &NextHit, w, cx| {
                    if !compose(this, w, cx) {
                        this.move_hit(1, w, cx);
                    }
                }))
                .on_action(cx.listener(move |this, _: &PreviousHit, w, cx| {
                    if !compose(this, w, cx) {
                        this.move_hit(-1, w, cx);
                    }
                }))
                .on_action(cx.listener(move |this, _: &CloseFind, w, cx| {
                    if !compose(this, w, cx) {
                        this.close_find(w, cx);
                    }
                }))
                .child(div().flex_1().child(Input::new(&bar.input)))
                .child(div().text_sm().child(status))
                .child(
                    Button::new("previous-hit")
                        .compact()
                        .ghost()
                        .disabled(empty)
                        .label("上一条")
                        .on_click(cx.listener(|this, _, w, cx| this.move_hit(-1, w, cx))),
                )
                .child(
                    Button::new("next-hit")
                        .compact()
                        .ghost()
                        .disabled(empty)
                        .label("下一条")
                        .on_click(cx.listener(|this, _, w, cx| this.move_hit(1, w, cx))),
                )
                .child(
                    Button::new("close-find")
                        .compact()
                        .ghost()
                        .label("关闭")
                        .on_click(cx.listener(|this, _, w, cx| this.close_find(w, cx))),
                ),
        )
    }
}
