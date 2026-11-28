use super::*;
use gpui_component::{checkbox::Checkbox, menu::DropdownMenu};

pub(super) fn call_record(id: i64, label: String, call: serde_json::Value) -> Button {
    let title = label.clone();
    Button::new(("live-call-record", id as usize))
        .outline()
        .rounded_full()
        .label(label)
        .on_click(move |_, window, cx| {
            let start = display_call_time(&call["startedAt"]);
            let end = display_call_time(&call["endedAt"]);
            let spoken: Vec<_> = call["spoken"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|line| line["text"].as_str().map(str::to_owned))
                .collect();
            let title = title.clone();
            window.open_dialog(cx, move |dialog, _, _| {
                dialog.title(title.clone()).child(
                    v_flex()
                        .gap_2()
                        .child(format!("开始时间  {start}"))
                        .child(format!("结束时间  {end}"))
                        .when(!spoken.is_empty(), |detail| {
                            detail.child(
                                v_flex()
                                    .id(("call-spoken", id as usize))
                                    .gap_2()
                                    .max_h(px(320.))
                                    .overflow_y_scroll()
                                    .children(spoken.clone()),
                            )
                        }),
                )
            });
        })
}

fn display_call_time(value: &serde_json::Value) -> String {
    value
        .as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| "—".to_owned())
}

const LIVE_VOICE_OPTIONS: &[(&str, &str)] = &[
    ("marin", "Marin (default)"),
    ("cedar", "Cedar"),
    ("alloy", "Alloy"),
    ("ash", "Ash"),
    ("ballad", "Ballad"),
    ("coral", "Coral"),
    ("echo", "Echo"),
    ("sage", "Sage"),
    ("shimmer", "Shimmer"),
    ("verse", "Verse"),
    ("gleam", "Gleam — North American, feminine"),
    ("meridian", "Meridian — North American, masculine"),
    ("quartz", "Quartz — Australian, feminine"),
    ("ripple", "Ripple — Australian, masculine"),
    ("vesper", "Vesper — British, masculine"),
    ("willow", "Willow — Irish, feminine"),
    ("stone", "Stone — Irish, masculine"),
    ("delta", "Delta — Southern U.S., feminine"),
    ("cinder", "Cinder — Southern U.S., masculine"),
    ("beacon", "Beacon — Filipino, masculine"),
    ("bossa", "Bossa — Brazilian Portuguese, feminine"),
    ("tempo", "Tempo — Brazilian Portuguese, masculine"),
    ("nuri", "Nuri — German, feminine"),
    ("juni", "Juni — German, feminine"),
    ("flitz", "Flitz — German, masculine"),
    ("brise", "Brise — French, feminine"),
    ("sillage", "Sillage — French, masculine"),
    ("nira", "Nira — Hindi, feminine"),
    ("harema", "Harema — Japanese, feminine"),
    ("shida", "Shida — Japanese, masculine"),
    ("noeul", "Noeul — Korean, feminine"),
];

const GEMINI_LIVE_VOICE_OPTIONS: &[(&str, &str)] = &[
    ("Puck", "Puck — upbeat (default)"),
    ("Charon", "Charon — informative"),
    ("Kore", "Kore — firm"),
    ("Fenrir", "Fenrir — excitable"),
    ("Aoede", "Aoede — breezy"),
    ("Leda", "Leda — youthful"),
    ("Orus", "Orus — firm"),
    ("Zephyr", "Zephyr — bright"),
];

impl Chat {
    pub(super) fn live_preferences_dialog(&self, w: &mut Window, cx: &mut Context<Self>) {
        let settings = match self.store.live_preferences() {
            Ok(settings) => cx.new(|_| settings),
            Err(error) => {
                w.push_notification(error.to_string(), cx);
                return;
            }
        };
        let chat = cx.weak_entity();
        w.open_dialog(cx, move |dialog, w, cx| {
            let current = settings.read(cx).clone();
            let idle = current["idleMinutes"].as_u64().unwrap_or(5);
            let read = current["readTypedReplies"].as_bool().unwrap_or(true);
            let save = {
                let chat = chat.clone();
                let settings = settings.clone();
                move |patch: serde_json::Value, w: &mut Window, cx: &mut App| {
                    let _ = chat.update(cx, |chat, cx| {
                        match chat.store.save_live_preferences(&patch, None) {
                            Ok(saved) => {
                                settings.update(cx, |state, _| *state = saved);
                                w.refresh();
                            }
                            Err(error) => w.push_notification(error.to_string(), cx),
                        }
                    });
                }
            };
            let provider = current["provider"].as_str().unwrap_or("openai");
            let gemini = provider == "gemini";
            let (field, options) = if gemini {
                ("geminiVoice", GEMINI_LIVE_VOICE_OPTIONS)
            } else {
                ("voice", LIVE_VOICE_OPTIONS)
            };
            let stored = current[field].as_str().unwrap_or("");
            let mut choices = options
                .iter()
                .map(|&(id, label)| (id.to_owned(), label.to_owned()))
                .collect::<Vec<_>>();
            let selected = if let Some(index) = choices.iter().position(|(id, _)| id == stored) {
                index
            } else if gemini || stored.is_empty() {
                0
            } else {
                choices.insert(0, (stored.to_owned(), stored.to_owned()));
                0
            };
            let voice_save = save.clone();
            let toggle = save.clone();
            let providers = [
                ("openai", "OpenAI"),
                ("azure", "Azure OpenAI"),
                ("fish", "Fish Audio"),
                ("gemini", "Gemini"),
                ("elevenlabs", "ElevenLabs"),
                ("custom", "自定义端点"),
            ];
            let active = providers
                .iter()
                .position(|(id, _)| *id == provider)
                .unwrap_or(0);
            let provider_save = save.clone();
            let form = matches!(provider, "azure" | "custom").then(|| {
                let custom = provider == "custom";
                let fields = if custom {
                    ["customEndpoint", "customModel"]
                } else {
                    ["azureEndpoint", "azureDeployment"]
                };
                let saved = fields.map(|key| current[key].as_str().unwrap_or("").to_owned());
                let save = save.clone();
                let submit = move |draft: &[String; 2], w: &mut Window, cx: &mut App| {
                    let mut patch = serde_json::json!({});
                    for (key, text) in fields.iter().zip(draft) {
                        match nexmind::speech::live_endpoint_field(key, text) {
                            Ok(value) => patch[*key] = value,
                            Err(message) => {
                                w.push_notification(message, cx);
                                return;
                            }
                        }
                    }
                    save(patch, w, cx);
                };
                let keyboard_submit = submit.clone();
                let state = w.use_keyed_state(
                    (
                        if custom {
                            "custom-live-form"
                        } else {
                            "azure-live-form"
                        },
                        settings.entity_id(),
                    ),
                    cx,
                    |w, cx| {
                        let inputs = [0, 1].map(|i| {
                            cx.new(|cx| {
                                InputState::new(w, cx)
                                    .default_value(saved[i].clone())
                                    .placeholder(match (i, custom) {
                                        (0, true) => "https://gateway.example.com/v1",
                                        (0, false) => "https://my-resource.openai.azure.com",
                                        _ => "gpt-live-1",
                                    })
                            })
                        });
                        let subscriptions = inputs.each_ref().map(|input| {
                            let inputs = inputs.clone();
                            let submit = keyboard_submit.clone();
                            cx.subscribe_in(input, w, move |_, _, event, w, cx| match event {
                                InputEvent::Change => w.refresh(),
                                InputEvent::PressEnter { .. } => {
                                    let draft = inputs
                                        .each_ref()
                                        .map(|field| field.read(cx).value().trim().to_owned());
                                    submit(&draft, w, cx);
                                }
                                _ => {}
                            })
                        });
                        (inputs, subscriptions)
                    },
                );
                let inputs = state.read(cx).0.clone();
                let draft = inputs
                    .each_ref()
                    .map(|input| input.read(cx).value().trim().to_owned());

                v_flex()
                    .gap_1()
                    .child(if custom {
                        "自定义端点"
                    } else {
                        "Azure 端点"
                    })
                    .child(Input::new(&inputs[0]))
                    .child(if custom {
                        "模型名称"
                    } else {
                        "部署名称"
                    })
                    .child(Input::new(&inputs[1]))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(if custom {
                        "服务需支持 POST /v1/live/sessions。模型留空时使用 gpt-live-1。仅本机回环地址可使用 HTTP。更换服务或端点主机后，请重新填写密钥。"
                    } else {
                        "填写 Azure OpenAI 或 Foundry 资源端点和部署名称。部署名称留空时使用 gpt-live-1。更换服务或端点主机后，请重新填写密钥。"
                    }))
                    .when(draft != saved, |form| {
                        form.child(Button::new("save-live-target").label("保存").on_click(
                            move |_, w, cx| {
                                submit(&draft, w, cx);
                            },
                        ))
                    })
            });
            dialog
                .title("实时通话设置")
                .child(
                    h_flex().justify_between().child("提供商").child(
                        Button::new("live-provider")
                            .label(providers[active].1)
                            .dropdown_menu(move |mut menu, _, _| {
                                for (i, (id, label)) in providers.iter().copied().enumerate() {
                                    let save = provider_save.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(label).checked(i == active).on_click(
                                            move |_, w, cx| {
                                                save(serde_json::json!({"provider":id}), w, cx)
                                            },
                                        ),
                                    );
                                }
                                menu
                            }),
                    ),
                )
                .children(form)
                .when(!matches!(provider, "fish" | "elevenlabs"), |dialog| {
                    dialog.child(
                        h_flex().justify_between().child("语音").child(
                            Button::new("live-default-voice")
                                .label(choices[selected].1.clone())
                                .dropdown_menu(move |mut menu, _, _| {
                                    for (index, (id, label)) in choices.iter().enumerate() {
                                        let save = voice_save.clone();
                                        let id = id.clone();
                                        menu = menu.item(
                                            PopupMenuItem::new(label.clone())
                                                .checked(index == selected)
                                                .on_click(move |_, w, cx| {
                                                    save(serde_json::json!({(field):id}), w, cx)
                                                }),
                                        );
                                    }
                                    menu
                                }),
                        ),
                    )
                })
                .child(
                    Checkbox::new("live-read-typed")
                        .label("朗读文字回复")
                        .checked(read)
                        .on_click(move |checked, w, cx| {
                            toggle(serde_json::json!({"readTypedReplies":checked}), w, cx)
                        }),
                )
                .child(
                    h_flex()
                        .justify_between()
                        .child("静音多久后挂断（分钟）")
                        .child(
                            Button::new("live-idle-minutes")
                                .label(idle.to_string())
                                .dropdown_menu(move |mut menu, _, _| {
                                    let mut choices = vec![1, 2, 3, 5, 10, 15, 30, 60, idle];
                                    choices.sort_unstable();
                                    choices.dedup();
                                    for minutes in choices {
                                        let save = save.clone();
                                        menu = menu.item(
                                            PopupMenuItem::new(minutes.to_string())
                                                .checked(minutes == idle)
                                                .on_click(move |_, w, cx| {
                                                    save(
                                                        serde_json::json!({"idleMinutes":minutes}),
                                                        w,
                                                        cx,
                                                    )
                                                }),
                                        );
                                    }
                                    menu
                                }),
                        ),
                )
        });
    }
}
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
pub(super) struct Playback {
    thread: Thread,
    message: i64,
    stop: Arc<AtomicBool>,
}
impl Drop for Playback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
pub(super) fn action(
    view: WeakEntity<Chat>,
    chat: &Chat,
    thread: Thread,
    message: i64,
    cx: &App,
) -> Div {
    let active = chat
        .playback
        .as_ref()
        .is_some_and(|p| p.thread == thread && p.message == message);
    let color = if active {
        cx.theme().accent_foreground
    } else {
        cx.theme().muted_foreground
    };
    let glyph = canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let at = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            let mut path = if active {
                PathBuilder::fill()
            } else {
                PathBuilder::stroke(px(1.4))
            };
            if active {
                path.move_to(at(3., 3.));
                path.line_to(at(13., 3.));
                path.line_to(at(13., 13.));
                path.line_to(at(3., 13.));
                path.close();
            } else {
                path.move_to(at(2., 6.));
                path.line_to(at(5., 6.));
                path.line_to(at(8., 3.));
                path.line_to(at(8., 13.));
                path.line_to(at(5., 10.));
                path.line_to(at(2., 10.));
                path.close();
                path.move_to(at(10., 5.));
                path.curve_to(at(10., 11.), at(13., 8.));
                path.move_to(at(12., 3.));
                path.curve_to(at(12., 13.), at(17., 8.));
            }
            if let Ok(path) = path.build() {
                w.paint_path(path, color);
            }
        },
    )
    .size(px(16.));
    div()
        .when(!active, |el| {
            el.opacity(0.)
                .group_hover("reaction-row", |s| s.opacity(1.))
        })
        .child(
            Button::new(("read-aloud", message as usize))
                .compact()
                .ghost()
                .size(px(28.))
                .p_0()
                .tooltip(if active { "停止朗读" } else { "朗读" })
                .child(glyph)
                .on_click(move |_, w, cx| {
                    let _ = view.update(cx, |chat, cx| chat.toggle_speech(thread, message, w, cx));
                }),
        )
}

impl Chat {
    fn toggle_speech(&mut self, thread: Thread, id: i64, w: &mut Window, cx: &mut Context<Self>) {
        let same = self
            .playback
            .take()
            .is_some_and(|p| p.thread == thread && p.message == id);
        cx.notify();
        if same || self.selected != Some(thread) {
            return;
        }
        let Some(message) = self
            .history
            .messages
            .iter()
            .find(|m| m.id == id && m.assistant)
        else {
            return;
        };
        let owner = match thread {
            Thread::Bot(t) => Some(self.task_owner(t)),
            Thread::Channel(_) => message.speaker_id,
        };
        let voice = match owner.map(|b| self.store.voice(b)).transpose() {
            Ok(v) => v.flatten(),
            Err(e) => {
                w.push_notification(e.to_string(), cx);
                return;
            }
        };
        let text = message.text.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let signal = stop.clone();
        self.playback = Some(Playback {
            thread,
            message: id,
            stop: stop.clone(),
        });
        let work = self
            .runtime
            .spawn_blocking(move || nexmind::speech::play(&text, voice.as_deref(), &signal));
        cx.spawn_in(w, async move |view, cx| {
            let outcome = work
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = view.update_in(cx, |chat, w, cx| {
                if chat
                    .playback
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(&p.stop, &stop))
                {
                    chat.playback = None;
                    if let Err(e) = outcome {
                        w.push_notification(e, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn choose_voice(&self, bot: i64, w: &mut Window, cx: &mut Context<Self>) {
        let request = self.runtime.spawn_blocking(nexmind::speech::voices);
        cx.spawn_in(w, async move |view, cx| {
            let result = request
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = view.update_in(cx, |chat, w, cx| {
                let voices = match result {
                    Ok(v) if !v.is_empty() => v,
                    Ok(_) => {
                        w.push_notification("没有可用的系统声音", cx);
                        return;
                    }
                    Err(e) => {
                        w.push_notification(e, cx);
                        return;
                    }
                };
                let selected = match chat.store.voice(bot) {
                    Ok(v) => v,
                    Err(e) => {
                        w.push_notification(e.to_string(), cx);
                        return;
                    }
                };
                let mut options = vec![(String::new(), "系统默认声音".to_owned())];
                options.extend(voices.into_iter().map(|v| (v.id, v.label)));
                let editor = cx.weak_entity();
                w.open_dialog(cx, move |d, _, _| {
                    let mut rows = v_flex()
                        .id("local-voice-list")
                        .overflow_y_scroll()
                        .max_h(px(400.))
                        .gap_1();
                    for (n, (key, label)) in options.iter().enumerate() {
                        let key = key.clone();
                        let view = editor.clone();
                        rows = rows.child(
                            Button::new(("local-voice", n))
                                .ghost()
                                .justify_start()
                                .selected(selected.as_deref().unwrap_or("") == key)
                                .label(label.clone())
                                .on_click(move |_, w, cx| {
                                    let _ = view.update(cx, |chat, cx| {
                                        match chat.store.set_voice(bot, &key) {
                                            Ok(()) => {
                                                w.close_dialog(cx);
                                                cx.notify();
                                            }
                                            Err(e) => {
                                                w.push_notification(e.to_string(), cx);
                                            }
                                        }
                                    });
                                }),
                        );
                    }
                    d.title("朗读声音").child(rows)
                });
            });
        })
        .detach();
    }
}
