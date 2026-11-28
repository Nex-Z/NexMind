use super::*;

impl Chat {
    pub(super) fn set_pin(&mut self, thread: Thread, id: i64, pin: bool, cx: &mut Context<Self>) {
        if self.selected != Some(thread) {
            return;
        }
        let updated = if pin {
            self.store.pin_message(thread, id)
        } else {
            self.store.unpin_message(thread, id)
        };
        match updated.and_then(|()| self.store.pinned_message(thread)) {
            Ok(current) => self.pinned = current,
            Err(e) => self.error = e.to_string(),
        }
        cx.notify();
    }

    pub(super) fn pinned_menu(&self, thread: Thread, cx: &Context<Self>) -> Option<AnyElement> {
        let pin = self.pinned.as_ref()?;
        let id = pin.id;
        let author = pin.author.clone().unwrap_or_else(|| "你".into());
        let preview = pin.preview.clone();
        let view = cx.weak_entity();
        Some(
            Button::new("pinned-messages")
                .compact()
                .ghost()
                .label("已固定")
                .tooltip("查看固定消息")
                .dropdown_menu_with_anchor(Corner::TopRight, move |menu, _, _| {
                    let jump = view.clone();
                    let remove = view.clone();
                    menu.label(author.clone())
                        .item(
                            PopupMenuItem::new(preview.clone()).on_click(move |_, w, cx| {
                                let _ = jump.update(cx, |chat, cx| chat.locate(thread, id, w, cx));
                            }),
                        )
                        .item(PopupMenuItem::new("取消固定").on_click(move |_, w, cx| {
                            let _ = remove.update(cx, |chat, cx| {
                                chat.set_pin(thread, id, false, cx);
                                chat.panel_opener.focus(w);
                            });
                        }))
                })
                .into_any_element(),
        )
    }
}
