use super::map_moves::MapDrag;
use super::*;
use gpui_component::IconName;
use nexmind::team_map::{MapMember, MapOrder, MapPosition, MapTeam};
use std::collections::BTreeMap;

#[derive(IntoElement)]
pub(super) struct CanvasView(pub(super) Entity<Chat>);
impl RenderOnce for CanvasView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.0.update(cx, |chat, cx| match &chat.map_page {
            Some(page) => chat.map_content(page, window, cx),
            None => div(),
        })
    }
}
pub(super) struct MapPage {
    pub(super) form: map_composer::Form,
    pub(super) teams: BTreeMap<i64, MapTeam>,
    pub(super) handles: BTreeMap<i64, FocusHandle>,
    camera: Option<Camera>,
    drag: Option<Gesture>,
}
#[derive(Clone, Copy)]
enum Gesture {
    Pan(Point<Pixels>),
    Team {
        id: i64,
        start: Point<Pixels>,
        origin: MapPosition,
        preview: Option<MapPosition>,
    },
}
#[derive(Clone, Copy)]
struct Camera {
    scale: f32,
    x: f32,
    y: f32,
}
impl Camera {
    fn zoom(self, multiplier: f32, anchor: Point<Pixels>) -> Self {
        let scale = (self.scale * multiplier).clamp(0.3, 1.5);
        let ratio = scale / self.scale;
        let x = f32::from(anchor.x);
        let y = f32::from(anchor.y);
        Self {
            scale,
            x: x + (self.x - x) * ratio,
            y: y + (self.y - y) * ratio,
        }
    }
}
#[derive(Default, Clone, Copy)]
struct Tile {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    split: bool,
}

fn layout(teams: &BTreeMap<i64, MapTeam>, width: f32, height: f32) -> (Vec<Tile>, Camera) {
    let mut tiles: Vec<_> = teams
        .values()
        .map(|t| {
            let split = t.members.first().is_some_and(|b| b.leader) && t.members.len() > 1;
            let rows = t.members.len().saturating_sub(usize::from(split)).max(1);
            Tile {
                w: if split { 552. } else { 276. },
                h: 68. + 142. * rows as f32,
                split,
                ..Default::default()
            }
        })
        .collect();
    let first_col = tiles
        .iter()
        .step_by(2)
        .map(|tile| tile.w)
        .fold(0.0, f32::max);
    let mut y = 40.0;
    for pair in tiles.chunks_mut(2) {
        let mut tallest: f32 = 0.0;
        for (col, tile) in pair.iter_mut().enumerate() {
            tile.x = if col == 0 { 40. } else { first_col + 96. };
            tile.y = y;
            tallest = tallest.max(tile.h);
        }
        y += tallest + 56.;
    }
    if tiles.is_empty() {
        return (
            tiles,
            Camera {
                scale: 1.,
                x: 0.,
                y: 0.,
            },
        );
    }
    for (tile, team) in tiles.iter_mut().zip(teams.values()) {
        if let Some(at) = team.position {
            tile.x = at.x;
            tile.y = at.y;
        }
    }
    let left = tiles.iter().map(|t| t.x).fold(f32::INFINITY, f32::min);
    let top = tiles.iter().map(|t| t.y).fold(f32::INFINITY, f32::min);
    let bounds_w = tiles
        .iter()
        .map(|t| t.x + t.w)
        .fold(f32::NEG_INFINITY, f32::max)
        - left;
    let bounds_h = tiles
        .iter()
        .map(|t| t.y + t.h)
        .fold(f32::NEG_INFINITY, f32::max)
        - top;
    let scale = ((width - 80.) / bounds_w.max(1.))
        .min((height - 80.) / bounds_h.max(1.))
        .clamp(0.3, 1.);
    (
        tiles,
        Camera {
            scale,
            x: (width - bounds_w * scale) / 2. - left * scale,
            y: (height - bounds_h * scale) / 2. - top * scale,
        },
    )
}
impl Chat {
    pub(super) fn open_team_map(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.flush_memory(w, cx) {
            return;
        }
        match self.store.team_map(self.provider.scope()) {
            Ok(teams) => {
                let handles = teams
                    .keys()
                    .map(|id| (*id, cx.focus_handle().tab_stop(true)))
                    .collect();
                self.leave_blank_chat();
                self.map_page = Some(MapPage {
                    form: map_composer::Form::new(&teams, &self.bots, w, cx),
                    handles,
                    teams,
                    camera: None,
                    drag: None,
                });
                self.routine_page = None;
                self.inbox.open = false;
                self.panel = None;
                self.profile = None;
                self.narrow_sidebar = false;
            }
            Err(e) => w.push_notification(e.to_string(), cx),
        }
        cx.notify();
    }
    fn save_tile(&mut self, id: i64, at: MapPosition, w: &mut Window, cx: &mut Context<Self>) {
        match self.store.set_map_position(id, at) {
            Ok(()) => {
                if let Some(team) = self.map_page.as_mut().and_then(|p| p.teams.get_mut(&id)) {
                    team.position = Some(at);
                }
            }
            Err(e) => w.push_notification(e.to_string(), cx),
        }
        cx.notify();
    }

    fn map_card(
        &self,
        team: i64,
        b: &MapMember,
        s: f32,
        middle: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = b.id;
        let name = b.name.clone();
        let title = if b.title.is_empty() {
            if b.leader { "负责人" } else { "机器人" }.to_owned()
        } else {
            b.title.clone()
        };
        let thread = self.sidebar_thread(id);
        let badge = if b.waiting {
            "等待回答"
        } else if b.working {
            "工作中"
        } else {
            ""
        };
        let open = move |this: &mut Chat, w: &mut Window, cx: &mut Context<Chat>| {
            this.select(thread, w, cx)
        };
        let drag = MapDrag {
            id,
            team,
            name: name.clone(),
        };
        let chief = b.leader;
        let profile = h_flex()
            .id(("map-profile", id as usize))
            .tab_index(0)
            .on_drag(drag, |b, _, _, cx| {
                cx.new(|_| order::DraggedBot {
                    id: b.id,
                    name: b.name.clone(),
                    pinned: false,
                })
            })
            .on_key_down(cx.listener(move |c, e: &KeyDownEvent, w, cx| {
                if !e.keystroke.modifiers.alt || chief {
                    return;
                }
                let delta = match e.keystroke.key.as_str() {
                    "up" => -1,
                    "down" => 1,
                    _ => return,
                };
                c.arrange_map(team, id, MapOrder::Offset(delta), w, cx);
                cx.stop_propagation();
            }))
            .w_full()
            .flex_1()
            .items_center()
            .gap(px(10. * s))
            .px(px(12. * s))
            .cursor_pointer()
            .child(panel::identity(&name, 38. * s, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14. * s))
                            .truncate()
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(px(11. * s))
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .child(title),
                    ),
            )
            .when(b.leader, |v| {
                v.child(div().text_size(px(12. * s)).child("♛"))
            })
            .on_click(cx.listener(move |c, _, w, cx| {
                open(c, w, cx);
                if c.selected == Some(thread) && c.open_details(thread, w, cx) {
                    c.edit_details(id, w, cx);
                }
            }));
        let model = b.model.clone().unwrap_or_else(|| "默认模型".into());
        v_flex()
            .id(("map-bot-card", id as usize))
            .drag_over::<MapDrag>(move |style, drag, w, cx| {
                if drag.team != team || drag.id == id || chief {
                    return style;
                }
                let edge = if f32::from(w.mouse_position().y) < middle {
                    style.border_t_2()
                } else {
                    style.border_b_2()
                };
                edge.border_color(cx.theme().primary)
            })
            .on_drop(cx.listener(move |c, b: &MapDrag, w, cx| {
                if b.id != id {
                    let placement = if chief {
                        MapOrder::Edge { last: false }
                    } else {
                        MapOrder::Anchor {
                            bot: id,
                            after: f32::from(w.mouse_position().y) >= middle,
                        }
                    };
                    c.drop_map_member(b, team, placement, w, cx);
                }
                cx.stop_propagation();
            }))
            .w(px(236. * s))
            .h(px(126. * s))
            .flex_shrink_0()
            .rounded(px(12. * s))
            .bg(cx.theme().muted)
            .border_1()
            .border_color(cx.theme().border)
            .when(
                self.map_page.as_ref().is_some_and(|p| {
                    p.form.preview.bots.contains(&id) || p.form.flash.contains(&id)
                }),
                |card| card.border_2().border_color(rgb(0x1a78e5)),
            )
            .overflow_hidden()
            .child(profile)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .h(px(42. * s))
                    .px(px(6. * s))
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new(("map-chat", id as usize))
                            .ghost()
                            .compact()
                            .label("私聊")
                            .tooltip("打开私聊")
                            .on_click(cx.listener(move |c, _, w, cx| open(c, w, cx))),
                    )
                    .when(!badge.is_empty(), |v| {
                        v.child(div().text_size(px(10. * s)).child(badge))
                    })
                    .child(
                        div()
                            .id(("map-model", id as usize))
                            .min_w_0()
                            .cursor_pointer()
                            .px(px(5. * s))
                            .text_size(px(10. * s))
                            .truncate()
                            .child(model)
                            .on_click(cx.listener(move |c, _, w, cx| {
                                open(c, w, cx);
                                if c.selected == Some(thread) {
                                    c.open_default_model(id, w, cx);
                                }
                            })),
                    ),
            )
    }

    pub(super) fn map_content(&self, page: &MapPage, w: &Window, cx: &Context<Self>) -> Div {
        let narrow = w.viewport_size().width < px(768.);
        let left = if narrow { 0. } else { 280. };
        let (width, height) = (
            f32::from(w.viewport_size().width) - left,
            (f32::from(w.viewport_size().height) - 80.).max(1.),
        );
        let has_bots = page.teams.values().any(|team| !team.members.is_empty());
        let (tiles, fit) = layout(
            &page.teams,
            width,
            if has_bots {
                (height - 96.).max(1.)
            } else {
                height
            },
        );
        let cam = page.camera.unwrap_or(fit);
        let s = cam.scale;
        let anchor = point(px(width / 2.), px(height / 2.));
        let mut stage = div()
            .id("team-map-stage")
            .relative()
            .flex_1()
            .overflow_hidden()
            .child(
                div()
                    .id("map-pan-area")
                    .tab_index(0)
                    .on_key_down(cx.listener(move |c, e: &KeyDownEvent, _, cx| {
                        let Some(p) = &mut c.map_page else {
                            return;
                        };
                        let prev = p.camera.unwrap_or(cam);
                        p.camera = match e.keystroke.key.as_str() {
                            "0" => None,
                            "+" | "=" => Some(prev.zoom(1.2, anchor)),
                            "-" => Some(prev.zoom(1. / 1.2, anchor)),
                            "left" => Some(Camera {
                                x: prev.x + 60.,
                                ..prev
                            }),
                            "right" => Some(Camera {
                                x: prev.x - 60.,
                                ..prev
                            }),
                            "up" => Some(Camera {
                                y: prev.y + 60.,
                                ..prev
                            }),
                            "down" => Some(Camera {
                                y: prev.y - 60.,
                                ..prev
                            }),
                            _ => return,
                        };
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .absolute()
                    .size_full()
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, w, cx| {
                                let grid = (24. * s).max(7.2);
                                let color = cx.theme().border;
                                let mut y = cam.y.rem_euclid(grid);
                                while y < f32::from(bounds.size.height) {
                                    let mut x = cam.x.rem_euclid(grid);
                                    while x < f32::from(bounds.size.width) {
                                        w.paint_quad(fill(
                                            Bounds::new(
                                                bounds.origin + point(px(x), px(y)),
                                                size(px(1.), px(1.)),
                                            ),
                                            color,
                                        ));
                                        x += grid;
                                    }
                                    y += grid;
                                }
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .cursor_grab()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |c, e: &MouseDownEvent, _, _| {
                            if let Some(p) = &mut c.map_page {
                                let point =
                                    (e.position - point(px(left + cam.x), px(80. + cam.y))) / s;
                                let (x, y) = (f32::from(point.x), f32::from(point.y));
                                let (tiles, _) = layout(&p.teams, width, height);
                                if !tiles.iter().any(|t| {
                                    x >= t.x && x <= t.x + t.w && y >= t.y && y <= t.y + t.h
                                }) {
                                    p.drag = Some(Gesture::Pan(e.position));
                                }
                            }
                        }),
                    ),
            )
            .on_mouse_move(cx.listener(move |c, e: &MouseMoveEvent, _, cx| {
                if let Some(p) = &mut c.map_page {
                    if e.pressed_button != Some(MouseButton::Left) {
                        if p.drag.take().is_some() {
                            cx.notify();
                        }
                        return;
                    }
                    if let Some(Gesture::Pan(start)) = p.drag.as_mut() {
                        let delta = e.position - *start;
                        *start = e.position;
                        let camera = p.camera.get_or_insert(cam);
                        camera.x += f32::from(delta.x);
                        camera.y += f32::from(delta.y);
                        cx.notify();
                    } else if let Some(Gesture::Team {
                        start,
                        origin,
                        preview,
                        ..
                    }) = p.drag.as_mut()
                    {
                        let delta = e.position - *start;
                        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
                        if preview.is_some() || dx.hypot(dy) >= 5. {
                            *preview = Some(MapPosition {
                                x: origin.x + dx / s,
                                y: origin.y + dy / s,
                            });
                            cx.notify();
                        }
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|c, _, w, cx| {
                    let gesture = c.map_page.as_mut().and_then(|p| p.drag.take());
                    if let Some(Gesture::Team {
                        id,
                        preview: Some(at),
                        ..
                    }) = gesture
                    {
                        c.save_tile(id, at, w, cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|c, _, _, cx| {
                    if c.map_page.as_mut().and_then(|p| p.drag.take()).is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_scroll_wheel(cx.listener(move |c, e: &ScrollWheelEvent, _, cx| {
                if let Some(p) = &mut c.map_page {
                    let delta = e.delta.pixel_delta(px(16.));
                    let prev = p.camera.unwrap_or(cam);
                    p.camera = Some(if e.modifiers.control || e.modifiers.platform {
                        prev.zoom(
                            (f32::from(delta.y) * 0.006).exp(),
                            e.position - point(px(left), px(80.)),
                        )
                    } else {
                        Camera {
                            x: prev.x + f32::from(delta.x),
                            y: prev.y + f32::from(delta.y),
                            ..prev
                        }
                    });
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        for ((id, team), tile) in page.teams.iter().zip(tiles) {
            let team_id = *id;
            let handle = &page.handles[id];
            let drag_focus = handle.clone();
            let origin = MapPosition {
                x: tile.x,
                y: tile.y,
            };
            let at = match page.drag {
                Some(Gesture::Team {
                    id,
                    preview: Some(at),
                    ..
                }) if id == team_id => at,
                _ => origin,
            };
            let (x, y) = (cam.x + at.x * s, cam.y + at.y * s);
            if x > width || y > height || x + tile.w * s < 0. || y + tile.h * s < 0. {
                continue;
            }
            let name = team.name.clone();
            let label = if name.is_empty() {
                "通用部门".to_owned()
            } else {
                name.clone()
            };
            let view = cx.weak_entity();
            let head = h_flex()
                .justify_between()
                .items_center()
                .h(px(44. * s))
                .child(
                    div()
                        .id(("arrange-team", team_id as usize))
                        .track_focus(handle)
                        .cursor_grab()
                        .flex_1()
                        .py_1()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |c, e: &MouseDownEvent, w, cx| {
                                drag_focus.focus(w);
                                if let Some(p) = &mut c.map_page {
                                    p.camera = Some(cam);
                                    p.drag = Some(Gesture::Team {
                                        id: team_id,
                                        start: e.position,
                                        origin,
                                        preview: None,
                                    });
                                    cx.stop_propagation();
                                }
                            }),
                        )
                        .on_key_down(cx.listener(move |c, e: &KeyDownEvent, w, cx| {
                            if e.keystroke.key == "escape" {
                                if c.map_page.as_mut().and_then(|p| p.drag.take()).is_some() {
                                    cx.notify();
                                    cx.stop_propagation();
                                }
                                return;
                            }
                            let (dx, dy) = match e.keystroke.key.as_str() {
                                "left" => (-1., 0.),
                                "right" => (1., 0.),
                                "up" => (0., -1.),
                                "down" => (0., 1.),
                                _ => return,
                            };
                            let step = if e.keystroke.modifiers.shift {
                                40.
                            } else {
                                10.
                            };
                            if let Some(p) = &mut c.map_page {
                                p.camera = Some(cam);
                                p.drag = None;
                            }
                            c.save_tile(
                                team_id,
                                MapPosition {
                                    x: origin.x + dx * step,
                                    y: origin.y + dy * step,
                                },
                                w,
                                cx,
                            );
                            cx.stop_propagation();
                        }))
                        .text_size(px(13. * s))
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(11. * s))
                        .child(team.members.len().to_string()),
                )
                .child(
                    Button::new(("map-team-menu", *id as usize))
                        .ghost()
                        .compact()
                        .label("···")
                        .tooltip("部门选项")
                        .dropdown_menu(move |m, _, _| {
                            let v = view.clone();
                            let name = name.clone();
                            let manager = view.clone();
                            let m = m.item(
                                PopupMenuItem::new(if team_id == 0 {
                                    "移入通用部门…"
                                } else {
                                    "管理成员…"
                                })
                                .on_click(move |_, w, cx| {
                                    let _ = manager
                                        .update(cx, |c, cx| c.edit_members(Some(team_id), w, cx));
                                }),
                            );
                            let current = name.clone();
                            let rename = view.clone();
                            let m = m.item(PopupMenuItem::new("团队简报…").on_click(
                                move |_, w, cx| {
                                    let _ = v.update(cx, |c, cx| c.edit_team_brief(&name, w, cx));
                                },
                            ));
                            if team_id == 0 {
                                return m;
                            }
                            let delete = view.clone();
                            m.item(PopupMenuItem::new("重命名部门…").on_click(move |_, w, cx| {
                                let _ = rename.update(cx, |c, cx| {
                                    c.rename_team_dialog(team_id, &current, w, cx)
                                });
                            }))
                            .item(
                                PopupMenuItem::new("删除部门…").on_click(move |_, w, cx| {
                                    let _ = delete.update(cx, |c, cx| {
                                        c.confirm_delete_department(team_id, w, cx)
                                    });
                                }),
                            )
                        }),
                );
            let mut column = v_flex().gap(px(16. * s));
            let first_middle = 80. + y + (20. + 44. + 63.) * s;
            for (index, member) in team
                .members
                .iter()
                .skip(usize::from(tile.split))
                .enumerate()
            {
                column = column.child(self.map_card(
                    team_id,
                    member,
                    s,
                    first_middle + index as f32 * 142. * s,
                    cx,
                ));
            }
            let mut cards = h_flex().items_start();
            if tile.split {
                cards = cards
                    .child(self.map_card(team_id, &team.members[0], s, first_middle, cx))
                    .child(
                        v_flex()
                            .w(px(40. * s))
                            .h(px(126. * s))
                            .items_center()
                            .justify_center()
                            .text_size(px(20. * s))
                            .text_color(cx.theme().border)
                            .child("→"),
                    );
            }
            stage = stage.child(
                v_flex()
                    .id(("map-team-tile", team_id as usize))
                    .drag_over::<MapDrag>(move |style, b, _, cx| {
                        if b.team != team_id {
                            style.border_color(cx.theme().primary)
                        } else {
                            style
                        }
                    })
                    .on_drop(cx.listener(move |c, b: &MapDrag, w, cx| {
                        c.drop_map_member(
                            b,
                            team_id,
                            MapOrder::Edge {
                                last: f32::from(w.mouse_position().y) >= first_middle,
                            },
                            w,
                            cx,
                        );
                        cx.stop_propagation();
                    }))
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(tile.w * s))
                    .h(px(tile.h * s))
                    .p(px(20. * s))
                    .rounded(px(15. * s))
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().sidebar)
                    .child(head)
                    .child(cards.child(column)),
            );
        }
        let count = page.teams.values().map(|g| g.members.len()).sum::<usize>();
        let mut controls = h_flex().gap_1().items_center();
        for (id, label, ratio) in [
            ("map-minus", "−", 1. / 1.2),
            ("map-fit", "", 0.),
            ("map-plus", "+", 1.2),
        ] {
            let label = if ratio == 0. {
                format!("{:.0}%", s * 100.)
            } else {
                label.into()
            };
            controls = controls.child(
                Button::new(id)
                    .ghost()
                    .compact()
                    .label(label)
                    .tooltip(if ratio == 0. {
                        "适应窗口"
                    } else if ratio > 1. {
                        "放大"
                    } else {
                        "缩小"
                    })
                    .on_click(cx.listener(move |c, _, _, cx| {
                        if let Some(p) = &mut c.map_page {
                            p.camera =
                                (ratio != 0.).then(|| p.camera.unwrap_or(cam).zoom(ratio, anchor));
                            cx.notify();
                        }
                    })),
            );
        }
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                h_flex()
                    .h(px(80.))
                    .px_4()
                    .items_center()
                    .gap_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .when(narrow, |v| {
                        v.child(
                            Button::new("exit-map")
                                .ghost()
                                .icon(IconName::ChevronLeft)
                                .on_click(cx.listener(|c, _, _, cx| {
                                    c.map_page = None;
                                    c.narrow_sidebar = true;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div().font_weight(FontWeight::SEMIBOLD).child("团队地图"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!("{count} 个机器人")),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("查看机器人、所属部门及协作关系。"),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("map-new-team")
                            .compact()
                            .label("新建部门…")
                            .on_click(cx.listener(|c, _, w, cx| c.edit_members(None, w, cx))),
                    ),
            )
            .child(
                stage
                    .when(has_bots, |stage| {
                        stage.child(self.map_composer(&page.form, cx))
                    })
                    .child(
                        controls
                            .absolute()
                            .right(px(20.))
                            .when_else(width < 860., |v| v.top(px(14.)), |v| v.bottom(px(20.)))
                            .occlude()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_lg()
                            .bg(cx.theme().popover)
                            .border_1()
                            .border_color(cx.theme().border)
                            .shadow_sm(),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{BTreeMap, MapTeam, layout};
    use gpui::{point, px};
    #[test]
    fn fit_and_cursor_zoom_keep_world_coordinates_stable() {
        let mut groups: BTreeMap<_, _> = (1..=3)
            .map(|id| {
                (
                    id,
                    MapTeam {
                        name: format!("Team {id}"),
                        position: None,
                        members: vec![],
                    },
                )
            })
            .collect();
        let (tiles, cam) = layout(&groups, 1100., 700.);
        assert!(tiles[1].x >= tiles[0].w && tiles[2].y >= tiles[0].h);
        assert_eq!(cam.scale, 1.);
        let anchor = point(px(580.), px(340.));
        let zoomed = cam.zoom(1.25, anchor);
        assert_eq!((580. - cam.x) / cam.scale, (580. - zoomed.x) / zoomed.scale);
        assert_eq!((340. - cam.y) / cam.scale, (340. - zoomed.y) / zoomed.scale);
        assert_eq!(zoomed.zoom(100., anchor).scale, 1.5);
        groups.get_mut(&1).unwrap().position = Some(super::MapPosition { x: -430., y: -223. });
        let (tiles, cam) = layout(&groups, 1100., 700.);
        for tile in tiles {
            assert!(cam.x + tile.x * cam.scale >= 39.);
            assert!(cam.y + tile.y * cam.scale >= 39.);
            assert!(cam.x + (tile.x + tile.w) * cam.scale <= 1061.);
            assert!(cam.y + (tile.y + tile.h) * cam.scale <= 661.);
        }
    }
}
