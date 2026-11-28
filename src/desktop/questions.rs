use super::*;
use gpui_component::Disableable;
use nexmind::questions::Question;
use nexmind::questions::{answers_by_question, parse_ask_questions};

const MAX_CUSTOM_ANSWER: usize = 2000;

fn paste_answer(input: &Entity<InputState>, w: &mut Window, cx: &mut App) {
    let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
        return;
    };
    input.update(cx, |state, cx| {
        let Some(selection) = state.selected_text_range(false, w, cx) else {
            return;
        };
        let retained = state.value().encode_utf16().count() - selection.range.len();
        let mut remaining = MAX_CUSTOM_ANSWER.saturating_sub(retained);
        let end = text
            .char_indices()
            .find_map(|(offset, ch)| {
                if ch.len_utf16() > remaining {
                    Some(offset)
                } else {
                    remaining -= ch.len_utf16();
                    None
                }
            })
            .unwrap_or(text.len());
        if end > 0 {
            state.replace_text_in_range(Some(selection.range), &text[..end], w, cx);
        }
    });
}

pub(super) fn controls(
    view: WeakEntity<Chat>,
    thread: Thread,
    question: &str,
    q: &Question,
    transcript: bool,
) -> AnyElement {
    if !q.open() {
        if q.state == "dismissed" && q.answer.as_deref().is_none_or(str::is_empty) {
            return div().text_xs().child("问题已关闭").into_any_element();
        }
        let questions = q
            .question_request
            .as_ref()
            .map(parse_ask_questions)
            .unwrap_or_default();
        let answer = q.answer.as_deref().unwrap_or_default();
        let full = answer
            .strip_prefix("The user answered your questions.\n\n")
            .unwrap_or(answer);
        let label = if questions.len() > 1 && !full.is_empty() {
            let prompts: Vec<_> = questions.iter().map(|q| q.question.as_str()).collect();
            let values = answers_by_question(&prompts, answer);
            let parts: Vec<_> = questions
                .iter()
                .zip(values)
                .enumerate()
                .filter_map(|(i, (question, value))| {
                    let value = value?;
                    let title = question
                        .header
                        .clone()
                        .unwrap_or_else(|| format!("问题 {}", i + 1));
                    Some(format!(
                        "{title}: {}",
                        value.split_whitespace().collect::<Vec<_>>().join(" ")
                    ))
                })
                .collect();
            let summary = if parts.is_empty() {
                full.split_whitespace().collect::<Vec<_>>().join(" ")
            } else {
                parts.join(" · ")
            };
            format!("已回答 · {summary}")
        } else if let Some(answer) = &q.answer {
            let summary = Question::answer_summary(
                questions
                    .first()
                    .map(|q| q.question.as_str())
                    .unwrap_or(question),
                answer,
            );
            if summary.is_empty() {
                "已回答".into()
            } else if q.suggestion.as_deref() == Some(summary.as_str())
                || questions
                    .first()
                    .is_some_and(|q| q.options.iter().any(|o| o.label == summary))
            {
                format!("你选择了： {summary}")
            } else {
                format!("你回答了： {summary}")
            }
        } else if q.copied {
            "问题副本".into()
        } else {
            "问题已关闭".into()
        };
        let mut row = h_flex().gap_2().child(div().text_xs().child(label));
        if q.state == "answered" && !q.copied {
            let request = q.request.clone();
            row = row.child(
                Button::new(SharedString::from(format!("dismiss-{request}")))
                    .compact()
                    .ghost()
                    .label("关闭问题卡")
                    .on_click(move |_, w, cx| {
                        let _ = view.update(cx, |c, cx| {
                            match c.store.dismiss_question(thread, &request) {
                                Ok(_) => {
                                    if c.selected == Some(thread)
                                        && let Err(e) =
                                            c.store.refresh_questions(thread, &mut c.history)
                                    {
                                        c.error = e.to_string();
                                    }
                                }
                                Err(e) => w.push_notification(e.to_string(), cx),
                            }
                            cx.notify();
                        });
                    }),
            );
        }
        if questions.len() > 1 && !full.is_empty() {
            return AnswerDetails {
                row,
                id: SharedString::from(format!("details-{}-{}", thread.wire_id(), q.request)),
                full: full.to_owned(),
            }
            .into_any_element();
        }
        return row.into_any_element();
    }
    let mut buttons = v_flex().gap_1();
    let key = SharedString::from(q.request.clone());
    let mut questions = q
        .question_request
        .as_ref()
        .map(parse_ask_questions)
        .unwrap_or_default();
    let legacy_inbox = !transcript && q.question_request.is_none();
    if legacy_inbox {
        questions.push(nexmind::questions::AskQuestion {
            question: question.to_owned(),
            header: None,
            multi_select: false,
            custom: None,
            options: q
                .suggestion
                .iter()
                .map(|label| nexmind::questions::AskOption {
                    label: label.clone(),
                    description: None,
                })
                .collect(),
        });
    }
    let single = match questions.as_slice() {
        [only] if !only.multi_select => Some(only),
        _ => None,
    };
    let inbox_single = !transcript && questions.len() == 1;
    if (single.is_none() || inbox_single) && !questions.is_empty() {
        return QuestionSet {
            view,
            thread,
            request: q.request.clone(),
            questions,
            inbox_single,
            legacy_inbox,
        }
        .into_any_element();
    }
    let choices: Vec<_> = if let Some(only) = single {
        only.options
            .iter()
            .map(|o| (o.label.clone(), o.description.clone()))
            .collect()
    } else {
        q.suggestion.iter().map(|s| (s.clone(), None)).collect()
    };
    let has_choice = !choices.is_empty();
    let count = choices.len();
    for (index, (suggestion, description)) in choices.into_iter().enumerate() {
        let v = view.clone();
        let request = q.request.clone();
        let answer = single_answer(single.map(|q| q.question.as_str()), &suggestion);
        let submit = move |w: &mut Window, cx: &mut App| {
            let _ = v.update(cx, |c, cx| c.answer_card(thread, &request, &answer, w, cx));
        };
        let keyboard_submit = submit.clone();
        buttons = buttons.child(
            div()
                .on_key_down(move |event, w, cx| {
                    let next = match event.keystroke.key.as_str() {
                        "home" => 0,
                        "end" => count - 1,
                        "right" | "down" => (index + 1) % count,
                        "left" | "up" => (index + count - 1) % count,
                        "enter" | "space" => {
                            cx.stop_propagation();
                            keyboard_submit(w, cx);
                            return;
                        }
                        _ => return,
                    };
                    cx.stop_propagation();
                    for _ in index..next {
                        w.focus_next();
                    }
                    for _ in next..index {
                        w.focus_prev();
                    }
                })
                .child(
                    Button::new((key.clone(), index))
                        .compact()
                        .h_auto()
                        .min_h(px(36.))
                        .w_full()
                        .justify_start()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .items_start()
                                .py_1()
                                .child(suggestion)
                                .when_some(description, |labels, description| {
                                    labels.child(div().text_xs().child(description))
                                }),
                        )
                        .on_click(move |_, w, cx| submit(w, cx)),
                ),
        );
    }
    v_flex()
        .gap_2()
        .child(buttons)
        .when(single.is_none_or(|q| q.custom != Some(false)), |column| {
            column.child(AnswerField {
                view,
                thread,
                request: q.request.clone(),
                has_choice,
                prompt: single.map(|q| q.question.clone()),
                transcript,
            })
        })
        .into_any_element()
}
struct SetDraft {
    close_error: Option<String>,
    focus: FocusHandle,
    active: usize,
    picks: Vec<Vec<String>>,
    inputs: Vec<Entity<InputState>>,
    _subscriptions: Vec<Subscription>,
}
impl SetDraft {
    fn toggle(&mut self, index: usize, label: &str, multi: bool) {
        let picks = &mut self.picks[index];
        if let Some(position) = picks.iter().position(|p| p == label) {
            picks.remove(position);
        } else {
            if !multi {
                picks.clear();
            }
            picks.push(label.to_owned());
        }
    }
    fn values(&self, cx: &App) -> Vec<Vec<String>> {
        self.picks
            .iter()
            .zip(&self.inputs)
            .map(|(picked, input)| {
                let mut values = picked.clone();
                let text = input.read(cx).value();
                if !text.trim().is_empty() {
                    values.push(text.trim().to_owned());
                }
                values
            })
            .collect()
    }
}
#[derive(IntoElement)]
struct QuestionSet {
    legacy_inbox: bool,
    inbox_single: bool,
    view: WeakEntity<Chat>,
    thread: Thread,
    request: String,
    questions: Vec<nexmind::questions::AskQuestion>,
}
impl RenderOnce for QuestionSet {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            view,
            thread,
            request,
            questions,
            inbox_single,
            legacy_inbox,
        } = self;
        let id = SharedString::from(format!("set-{}-{request}", thread.wire_id()));
        let state = w.use_keyed_state(id.clone(), cx, |w, cx| {
            let mut subscriptions = Vec::new();
            let inputs = questions
                .iter()
                .map(|q| {
                    let input = cx.new(|cx| {
                        InputState::new(w, cx).auto_grow(1, 5).placeholder(
                            if q.options.is_empty() {
                                "输入你的回答"
                            } else if inbox_single {
                                "添加笔记"
                            } else {
                                "其他…"
                            },
                        )
                    });
                    let mut previous = SharedString::default();
                    subscriptions.push(cx.subscribe_in(
                        &input,
                        w,
                        move |_, input, event, w, cx| {
                            if matches!(event, InputEvent::Change) {
                                let value = input.read(cx).value();
                                if value.encode_utf16().take(MAX_CUSTOM_ANSWER + 1).count()
                                    > MAX_CUSTOM_ANSWER
                                {
                                    input.update(cx, |i, cx| i.set_value(previous.clone(), w, cx));
                                } else {
                                    previous = value;
                                    cx.notify();
                                }
                            }
                        },
                    ));
                    input
                })
                .collect();
            SetDraft {
                close_error: None,
                focus: cx.focus_handle(),
                active: 0,
                picks: vec![Vec::new(); questions.len()],
                inputs,
                _subscriptions: subscriptions,
            }
        });
        let draft = state.read(cx);
        let active = draft.active;
        let q = &questions[active];
        let values = draft.values(cx);
        let answered = values.iter().filter(|v| !v.is_empty()).count();
        let complete = answered == questions.len();
        let prompts: Vec<_> = questions.iter().map(|q| q.question.clone()).collect();
        let submission = state.clone();
        let multi = q.multi_select;
        let close_view = view.clone();
        let close_request = request.clone();
        let send = move |typed: bool, w: &mut Window, cx: &mut App| {
            if typed {
                if submission.read(cx).inputs[active]
                    .read(cx)
                    .value()
                    .trim()
                    .is_empty()
                {
                    return;
                }
                if !multi && !inbox_single {
                    submission.update(cx, |d, cx| {
                        d.picks[active].clear();
                        cx.notify();
                    });
                }
            }
            let values = submission.read(cx).values(cx);
            if values.iter().all(|v| !v.is_empty()) {
                let message = if legacy_inbox {
                    values[0].join("\n\n")
                } else {
                    nexmind::questions::format_question_answers(
                        prompts
                            .iter()
                            .zip(&values)
                            .map(|(q, v)| (q.as_str(), v.as_slice())),
                    )
                };
                let _ = view.update(cx, |chat, cx| {
                    chat.answer_card(thread, &request, &message, w, cx)
                });
            }
        };
        let mut body = v_flex().gap_1();
        if questions.len() > 1 {
            body = body.child(format!("已回答 {answered}/{} 个问题", questions.len()));
            let mut tabs = h_flex().flex_wrap().gap_1();
            for (i, question) in questions.iter().enumerate() {
                let label = question
                    .header
                    .clone()
                    .unwrap_or_else(|| format!("问题 {}", i + 1));
                let state = state.clone();
                tabs = tabs.child(
                    Button::new((id.clone(), i))
                        .compact()
                        .selected(i == active)
                        .label(if values[i].is_empty() {
                            label
                        } else {
                            format!("✓ {label}")
                        })
                        .on_click(move |_, _, cx| {
                            state.update(cx, |d, cx| {
                                d.active = i;
                                cx.notify();
                            })
                        }),
                );
            }
            body = body.child(tabs).child(q.question.clone());
        }
        if q.multi_select {
            body = body.child(div().text_xs().child("可复选"));
        }
        for (i, option) in q.options.iter().enumerate() {
            let state = state.clone();
            let label = option.label.clone();
            let multi = q.multi_select;
            let selected = draft.picks[active].contains(&label);
            let display = if inbox_single {
                inbox_choice_label(&label)
            } else {
                &label
            };
            let recommended = display != label;
            body = body.child(
                Button::new((id.clone(), questions.len() + i))
                    .compact()
                    .h_auto()
                    .min_h(px(36.))
                    .justify_start()
                    .selected(selected)
                    .child(
                        v_flex()
                            .py_1()
                            .items_start()
                            .child(if selected {
                                format!("✓ {display}")
                            } else {
                                display.to_owned()
                            })
                            .when(recommended, |v| {
                                v.child(
                                    div().text_xs().text_color(cx.theme().warning).child("推荐"),
                                )
                            })
                            .when_some(option.description.clone(), |v, desc| {
                                v.child(div().text_xs().child(desc))
                            }),
                    )
                    .when(inbox_single && i < 9, |button| {
                        button.child(div().text_xs().child((i + 1).to_string()))
                    })
                    .on_click(move |_, w, cx| {
                        state.update(cx, |d, cx| {
                            if multi || inbox_single {
                                d.toggle(active, &label, multi);
                                if inbox_single {
                                    d.focus.focus(w);
                                }
                            } else {
                                d.picks[active] = vec![label.clone()];
                                d.inputs[active].update(cx, |input, cx| input.set_value("", w, cx));
                                if let Some(i) = d.values(cx).iter().position(Vec::is_empty) {
                                    d.active = i;
                                }
                            }
                            cx.notify();
                        })
                    }),
            );
        }
        if inbox_single {
            if !q.options.is_empty() {
                let close_state = state.clone();
                body = h_flex()
                    .items_start()
                    .gap_1()
                    .child(body.flex_1().min_w_0())
                    .child(
                        Button::new(SharedString::from(format!("{id}-close")))
                            .compact()
                            .ghost()
                            .label("×")
                            .tooltip("不回答并关闭")
                            .on_click(move |_, _, cx| {
                                let _ = close_view.update(cx, |chat, cx| {
                                    let error =
                                        match chat.store.dismiss_question(thread, &close_request) {
                                            Ok(true) => {
                                                if chat.selected == Some(thread)
                                                    && let Err(e) = chat.store.refresh_questions(
                                                        thread,
                                                        &mut chat.history,
                                                    )
                                                {
                                                    chat.error = e.to_string();
                                                }
                                                if let Err(e) = chat.refresh_inbox() {
                                                    chat.error = e.to_string();
                                                }
                                                None
                                            }
                                            Ok(false) => Some("无法发送你的回答，请重试。".into()),
                                            Err(e) => Some(e.to_string()),
                                        };
                                    close_state.update(cx, |draft, cx| {
                                        draft.close_error = error;
                                        cx.notify();
                                    });
                                    cx.notify();
                                });
                            }),
                    );
                body = v_flex().child(body);
            }
            let labels: Vec<_> = q.options.iter().take(9).map(|o| o.label.clone()).collect();
            let input = draft.inputs[active].focus_handle(cx);
            let state = state.clone();
            body = body
                .track_focus(&draft.focus)
                .on_key_down(move |event, w, cx| {
                    let key = &event.keystroke;
                    if input.is_focused(w)
                        || key.modifiers.control
                        || key.modifiers.platform
                        || key.modifiers.alt
                    {
                        return;
                    }
                    if let [digit @ b'1'..=b'9'] = key.key.as_bytes()
                        && let Some(label) = labels.get((digit - b'1') as usize)
                    {
                        cx.stop_propagation();
                        state.update(cx, |d, cx| {
                            d.toggle(active, label, multi);
                            cx.notify();
                        });
                    }
                });
        }
        if q.custom != Some(false) {
            let input = draft.inputs[active].clone();
            let paste = input.clone();
            let editor = input.clone();
            let key_send = send.clone();
            let click_send = send.clone();
            let blank = input.read(cx).value().trim().is_empty();
            body = body.child(
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .key_context("QuestionAnswer")
                            .capture_action(move |_: &gpui_component::input::Paste, w, cx| {
                                paste_answer(&paste, w, cx);
                                cx.stop_propagation();
                            })
                            .capture_action(move |_: &gpui_component::input::Enter, w, cx| {
                                cx.stop_propagation();
                                if editor.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) {
                                    return;
                                }
                                if w.modifiers().shift {
                                    editor.update(cx, |i, cx| {
                                        i.replace_text_in_range(None, "\n", w, cx)
                                    });
                                } else {
                                    key_send(!inbox_single, w, cx);
                                }
                            })
                            .child(Input::new(&input)),
                    )
                    .child(
                        Button::new(SharedString::from(format!("{id}-typed")))
                            .compact()
                            .disabled(if inbox_single { !complete } else { blank })
                            .label("发送")
                            .on_click(move |_, w, cx| click_send(!inbox_single, w, cx)),
                    ),
            );
        }
        body.when(
            !q.options.is_empty() && (!inbox_single || q.custom == Some(false)),
            |body| {
                body.child(
                    Button::new(id)
                        .compact()
                        .disabled(!complete)
                        .label(if questions.len() > 1 {
                            "提交答案"
                        } else {
                            "完成"
                        })
                        .on_click(move |_, w, cx| send(false, w, cx)),
                )
            },
        )
        .when_some(draft.close_error.clone(), |body, error| {
            body.child(
                div()
                    .mt_2()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error),
            )
        })
    }
}
fn single_answer(prompt: Option<&str>, value: &str) -> String {
    match prompt {
        Some(prompt) => {
            nexmind::questions::format_question_answers([(prompt, [value.to_owned()].as_slice())])
        }
        None => value.to_owned(),
    }
}

fn inbox_choice_label(label: &str) -> &str {
    let Some(body) = label.trim_end().strip_suffix([')', ']']) else {
        return label;
    };
    let Some((choice, suffix)) = body.rsplit_once(['(', '[']) else {
        return label;
    };
    let choice = choice.trim_end();
    if !choice.is_empty() && suffix.trim().eq_ignore_ascii_case("recommended") {
        choice
    } else {
        label
    }
}
#[derive(IntoElement)]
struct AnswerDetails {
    row: Div,
    id: SharedString,
    full: String,
}
impl RenderOnce for AnswerDetails {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = w.use_keyed_state(self.id.clone(), cx, |_, _| false);
        let expanded = *open.read(cx);
        let button = Button::new(self.id)
            .compact()
            .ghost()
            .label(if expanded { "隐藏详情" } else { "详情" })
            .on_click(move |_, _, cx| {
                open.update(cx, |value, cx| {
                    *value = !*value;
                    cx.notify()
                })
            });
        v_flex()
            .gap_1()
            .child(self.row.child(button))
            .when(expanded, |column| {
                column.child(div().ml(px(22.)).text_sm().child(self.full))
            })
    }
}
impl Chat {
    fn answer_card(
        &mut self,
        thread: Thread,
        request: &str,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.store.answer_question(thread, request, text) {
            Ok(result) => {
                if self.selected == Some(thread)
                    && let Err(e) = self.store.refresh_questions(thread, &mut self.history)
                {
                    self.error = e.to_string();
                }
                if result["outcome"] == "unavailable" {
                    let answered = self.selected == Some(thread)
                        && self
                            .history
                            .messages
                            .iter()
                            .filter_map(|m| m.question.as_ref())
                            .any(|q| q.request == request && q.state == "answered");
                    w.push_notification(
                        if answered {
                            "这个问题已有回答，本次回答未发送。"
                        } else {
                            "这个问题已无法回答。"
                        },
                        cx,
                    );
                }
                if matches!(thread, Thread::Channel(_)) {
                    match self.store.room_threads() {
                        Ok(tasks) => self.room_tasks = tasks,
                        Err(e) => self.error = e.to_string(),
                    }
                    self.rebuild_feed(cx);
                }
                if let Err(e) = self.refresh_inbox() {
                    self.error = e.to_string();
                }
                self.refresh_waiting();
                if result["queued"] == true {
                    let execution = result["executionThreadId"]
                        .as_str()
                        .and_then(Thread::from_wire)
                        .unwrap_or(thread);
                    self.schedule_waiting(execution, cx);
                }
                if self.selected == Some(thread) && result["outcome"] == "answered" {
                    let focus = self.draft.focus_handle(cx);
                    w.defer(cx, move |w, _| focus.focus(w));
                }
                cx.notify();
                true
            }
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                false
            }
        }
    }
}
#[derive(IntoElement)]
struct AnswerField {
    prompt: Option<String>,
    view: WeakEntity<Chat>,
    thread: Thread,
    request: String,
    has_choice: bool,
    transcript: bool,
}
impl RenderOnce for AnswerField {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            prompt,
            view,
            thread,
            request,
            has_choice,
            transcript,
        } = self;
        let id = SharedString::from(format!("answer-{}-{request}", thread.wire_id()));
        let state = w.use_keyed_state(id.clone(), cx, |w, cx| {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .auto_grow(1, if has_choice { 5 } else { 8 })
                    .placeholder(if has_choice {
                        "其他…"
                    } else {
                        "输入你的回答"
                    })
            });
            let chat = view.clone();
            let request = request.clone();
            let mut accepted = SharedString::default();
            let limit = cx.subscribe_in(&input, w, move |_, input, event, w, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value();
                    if text.encode_utf16().take(MAX_CUSTOM_ANSWER + 1).count() <= MAX_CUSTOM_ANSWER
                    {
                        accepted = text;
                        if transcript {
                            let _ = chat.update(cx, |chat, _| {
                                if chat.selected == Some(thread)
                                    && chat
                                        .history
                                        .messages
                                        .last()
                                        .and_then(|m| m.question.as_ref())
                                        .is_some_and(|q| q.request == request)
                                    && chat.history_at_tail()
                                {
                                    chat.list.scroll_to(ListOffset {
                                        item_ix: chat.list.item_count(),
                                        offset_in_item: px(0.),
                                    });
                                }
                            });
                        }
                        cx.notify();
                    } else {
                        input.update(cx, |i, cx| i.set_value(accepted.clone(), w, cx));
                    }
                }
            });
            (input, limit)
        });
        let editor = state.read(cx).0.clone();
        let paste_target = editor.clone();
        let input = editor.clone();
        let field = Input::new(&editor);
        let empty = input.read(cx).value().trim().is_empty();
        let send = move |w: &mut Window, cx: &mut App| {
            let text = input.read(cx).value();
            if !text.trim().is_empty() {
                let _ = view.update(cx, |chat, cx| {
                    chat.answer_card(
                        thread,
                        &request,
                        &single_answer(prompt.as_deref(), &text),
                        w,
                        cx,
                    )
                });
            }
        };
        let keyboard_send = send.clone();
        h_flex()
            .gap_1()
            .max_w(px(560.))
            .w_full()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .key_context("QuestionAnswer")
                    .capture_action(move |_: &gpui_component::input::Enter, w, cx| {
                        cx.stop_propagation();
                        if editor.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) {
                            return;
                        }
                        if w.modifiers().shift {
                            editor.update(cx, |i, cx| i.replace_text_in_range(None, "\n", w, cx));
                        } else {
                            keyboard_send(w, cx);
                        }
                    })
                    .capture_action(move |_: &gpui_component::input::Paste, w, cx| {
                        paste_answer(&paste_target, w, cx);
                        cx.stop_propagation();
                    })
                    .child(field),
            )
            .child(
                Button::new(id)
                    .compact()
                    .disabled(empty)
                    .label("发送")
                    .on_click(move |_, w, cx| send(w, cx)),
            )
    }
}
fn when(s: &serde_json::Value) -> String {
    let clock = |k: &str| s[k].as_str().unwrap_or("");
    match clock("type") {
        "daily" => {
            let names = ["日", "一", "二", "三", "四", "五", "六"];
            let days = s["weekdays"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|d| names.get(d.as_u64()? as usize).copied())
                .collect::<Vec<_>>();
            if days.len() == 7 {
                format!("每天 {}", clock("time"))
            } else {
                format!("每周{} {}", days.join("、"), clock("time"))
            }
        }
        "interval" => format!("每 {} 分钟", s["everyMinutes"]),
        "once" => s["at"]
            .as_i64()
            .map(super::routines::local_stamp)
            .unwrap_or_default(),
        "cron" => format!("{} · {}", clock("expression"), clock("timeZone")),
        _ => String::new(),
    }
}
pub(super) fn routine_control(
    view: WeakEntity<Chat>,
    thread: Thread,
    card: &serde_json::Value,
    live: Option<&serde_json::Value>,
) -> AnyElement {
    let title = card["routineRequest"]["operation"]["routine"]["name"]
        .as_str()
        .unwrap_or("例程");
    if card["undone"] == true {
        return div()
            .text_xs()
            .child(format!("已撤销 · {title}"))
            .into_any_element();
    }
    if card["copied"] == true {
        return div()
            .text_xs()
            .child(format!("例程卡副本 · {title}"))
            .into_any_element();
    }
    let Some(live) = live else {
        return div()
            .text_xs()
            .child(format!("例程已移除 · {title}"))
            .into_any_element();
    };
    let request = card["requestId"].as_str().unwrap_or_default().to_owned();
    let enabled = live["enabled"] == true;
    let next = live["next"].as_i64().map(super::routines::local_stamp);
    let status = live["lastStatus"].as_str().unwrap_or_default();
    let done = live["schedule"]["type"] == "once"
        && !enabled
        && live["schedule"]["at"]
            .as_i64()
            .is_some_and(|at| at <= chrono::Utc::now().timestamp_millis());
    let mut notes = Vec::new();
    if done {
        notes.push("已结束".to_owned());
    } else if !enabled {
        notes.push("已暂停".to_owned());
    }
    if let Some(at) = live["lastAt"].as_i64() {
        let state = match status {
            "completed" => "已完成",
            "running" => "运行中",
            "queued" => "排队中",
            "waiting" => "等你回答",
            "cancelled" => "已取消",
            "failed" => "失败",
            "missed" => "错过",
            other => other,
        };
        notes.push(format!(
            "最近 {} {}",
            super::routines::local_stamp(at),
            state
        ));
    }
    if let Some(out) = live["output"].as_str().filter(|s| !s.trim().is_empty()) {
        notes.push(excerpt(out, 60));
    }
    if enabled && let Some(next) = next {
        notes.push(format!("下次 {next}"));
    }
    let name = live["name"].as_str().unwrap_or(title);
    let label = format!(
        "{} · {} · {}",
        name,
        when(&live["schedule"]),
        live["bot"].as_str().unwrap_or("")
    );
    let line = live["does"].as_str().unwrap_or("").to_owned();
    let v = view.clone();
    let key = request.clone();
    let heading = Button::new(SharedString::from(format!("plan-{key}")))
        .ghost()
        .compact()
        .icon(gpui_component::IconName::Calendar)
        .label(label)
        .on_click(move |_, w, cx| {
            let _ = v.update(cx, |c, cx| c.card_destination(thread, &key, false, w, cx));
        });
    let mut row = h_flex()
        .items_center()
        .gap_1()
        .flex_wrap()
        .child(div().text_xs().child(notes.join(" · ")));
    if !done {
        let v = view.clone();
        let key = request.clone();
        row = row.child(
            Button::new(SharedString::from(format!("toggle-{key}")))
                .compact()
                .ghost()
                .label(if enabled { "暂停" } else { "恢复" })
                .on_click(move |_, w, cx| {
                    let _ = v.update(cx, |c, cx| {
                        if let Err(e) = c
                            .store
                            .toggle_routine_card(thread, &key, !enabled)
                            .and_then(|()| c.store.refresh_routine_cards(&mut c.history))
                        {
                            w.push_notification(e.to_string(), cx);
                        }
                        cx.notify();
                    });
                }),
        );
    }
    let v = view.clone();
    let key = request.clone();
    row = row.child(
        Button::new(SharedString::from(format!("edit-{key}")))
            .compact()
            .ghost()
            .label("编辑")
            .on_click(move |_, w, cx| {
                let _ = v.update(cx, |c, cx| c.card_destination(thread, &key, true, w, cx));
            }),
    );
    row = row.child(
        Button::new(SharedString::from(format!("undo-{request}")))
            .compact()
            .ghost()
            .label("撤销")
            .on_click(move |_, w, cx| {
                let _ = view.update(cx, |c, cx| {
                    match c.store.undo_routine_action(thread, &request) {
                        Ok(r) if r["stale"] == true => {
                            w.push_notification("这个例程已发生变化", cx)
                        }
                        Ok(_) => {
                            if let Err(e) = c.store.refresh_routine_cards(&mut c.history) {
                                c.error = e.to_string();
                            }
                        }
                        Err(e) => w.push_notification(e.to_string(), cx),
                    }
                    cx.notify();
                });
            }),
    );
    v_flex()
        .gap_1()
        .items_start()
        .child(heading)
        .child(div().text_xs().child(line))
        .child(row)
        .into_any_element()
}
