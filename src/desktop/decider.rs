use super::*;
use gpui_component::dialog::DialogButtonProps;

impl Chat {
    pub(super) fn is_busy(&self, thread: Thread) -> bool {
        self.pending.contains_key(&thread) || self.routing.contains_key(&thread)
    }
    pub(super) fn begin_plan(
        &mut self,
        thread: Thread,
        plan: nexmind::decider::Plan,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = plan.decision else {
            self.request_reply(thread, plan.turns.into(), cx);
            return;
        };
        let started = std::time::Instant::now();
        let (mut sender, receiver) = tokio::sync::oneshot::channel();
        let provider = self.provider.clone();
        let scope = provider.scope().to_owned();
        self.runtime.spawn(async move {
            tokio::select! {
                _=sender.closed()=>{},
                result=request.choose(provider)=>{let _=sender.send(result);}
            }
        });
        let task = cx.spawn(async move |view, cx| {
            let result = receiver
                .await
                .unwrap_or_else(|_| Err("决策任务中断".into()));
            let label = result
                .as_ref()
                .err()
                .cloned()
                .unwrap_or_else(|| "已分配".into());
            let elapsed = started.elapsed().as_millis() as u64;
            let _ = view.update(cx, |chat, cx| {
                if let Err(e) = chat.store.record_decision(&scope, &label, elapsed) {
                    chat.error = e.to_string();
                }
                let chosen = result.unwrap_or(plan.turns);
                chat.routing.remove(&thread);
                chat.request_reply(thread, chosen.into(), cx);
                cx.notify();
            });
        });
        self.routing.insert(thread, task);
        cx.notify();
    }

    pub(super) fn configure_decider(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let current = match self.store.decision_model(self.provider.scope()) {
            Ok(value) => value.unwrap_or_default(),
            Err(e) => {
                self.error = e.to_string();
                cx.notify();
                return;
            }
        };
        let status = match self.store.last_decision(self.provider.scope()) {
            Ok(status) => {
                status.map(|(outcome, latency)| format!("最近一次：{outcome} · {latency} ms"))
            }
            Err(e) => {
                self.error = e.to_string();
                cx.notify();
                return;
            }
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("模型 ID，留空关闭")
                .default_value(current)
        });
        let view = cx.weak_entity();
        w.open_dialog(cx, move |dialog, _, _| {
            let input = input.clone();
            let view = view.clone();
            dialog
                .title("频道决策模型")
                .child("自动响应的频道使用此模型选择发言成员。")
                .child(Input::new(&input))
                .children(status.clone())
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("保存")
                        .cancel_text("取消"),
                )
                .on_ok(move |_, w, cx| {
                    let value = input.read(cx).value();
                    view.update(cx, |chat, cx| {
                        match chat
                            .store
                            .set_decision_model(chat.provider.scope(), Some(value.trim()))
                        {
                            Ok(()) => {
                                w.push_notification("已保存频道决策模型", cx);
                                true
                            }
                            Err(e) => {
                                chat.error = e.to_string();
                                cx.notify();
                                false
                            }
                        }
                    })
                    .unwrap_or(true)
                })
        });
    }
}
