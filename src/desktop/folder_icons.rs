use super::*;
use gpui_component::{Icon, IconName};
actions!(
    folder_icons,
    [Toggle, Previous, Next, Up, Down, Choose, Close]
);

const ICONS: [&str; 13] = [
    "", "📁", "💼", "🏠", "📬", "💡", "🚀", "🎨", "🧪", "📚", "🌱", "⭐", "🛠️",
];
const COLUMNS: usize = 9;
pub(super) fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Toggle, Some("FolderIconTrigger")),
        KeyBinding::new("space", Toggle, Some("FolderIconTrigger")),
        KeyBinding::new("left", Previous, Some("FolderIconGrid")),
        KeyBinding::new("right", Next, Some("FolderIconGrid")),
        KeyBinding::new("up", Up, Some("FolderIconGrid")),
        KeyBinding::new("down", Down, Some("FolderIconGrid")),
        KeyBinding::new("enter", Choose, Some("FolderIconGrid")),
        KeyBinding::new("space", Choose, Some("FolderIconGrid")),
        KeyBinding::new("escape", Close, Some("FolderIconPanel")),
    ]);
}
pub(super) fn symbol(value: &str) -> AnyElement {
    if value.is_empty() {
        Icon::new(IconName::Folder).into_any_element()
    } else {
        div().child(value.to_owned()).into_any_element()
    }
}

pub(super) struct Palette {
    value: Entity<InputState>,
    open: bool,
    cursor: usize,
    trigger: FocusHandle,
    grid: FocusHandle,
    _observe: Subscription,
}
impl Palette {
    pub(super) fn new(value: Entity<InputState>, cx: &mut Context<Self>) -> Self {
        let observe = cx.subscribe(&value, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            value,
            open: false,
            cursor: 0,
            trigger: cx.focus_handle().tab_stop(true),
            grid: cx.focus_handle().tab_stop(true),
            _observe: observe,
        }
    }
    fn toggle(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open = !self.open;
        if self.open {
            self.cursor = ICONS
                .iter()
                .position(|s| *s == self.value.read(cx).value().as_ref())
                .unwrap_or(0);
            self.grid.focus(w);
        } else {
            self.trigger.focus(w);
        }
        cx.notify();
    }
    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.cursor = self
            .cursor
            .saturating_add_signed(delta)
            .min(ICONS.len() - 1);
        cx.notify();
    }
    fn choose(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.cursor = index;
        self.value
            .update(cx, |input, cx| input.set_value(ICONS[index], w, cx));
        self.grid.focus(w);
        cx.notify();
    }
}
impl Render for Palette {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.value.read(cx).value().to_string();
        let trigger = div()
            .id("folder-icon-trigger")
            .key_context("FolderIconTrigger")
            .track_focus(&self.trigger)
            .on_action(cx.listener(|p, _: &Toggle, w, cx| p.toggle(w, cx)))
            .child(
                Button::new("choose-folder-icon")
                    .ghost()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(symbol(&current))
                            .child("选择文件夹图标"),
                    )
                    .on_click(cx.listener(|p, _, w, cx| p.toggle(w, cx))),
            );
        let mut body = v_flex().gap_2().child(trigger);
        if self.open {
            let mut grid = v_flex()
                .id("folder-icon-grid")
                .key_context("FolderIconGrid")
                .track_focus(&self.grid)
                .on_action(cx.listener(|p, _: &Previous, _, cx| p.step(-1, cx)))
                .on_action(cx.listener(|p, _: &Next, _, cx| p.step(1, cx)))
                .on_action(cx.listener(|p, _: &Up, _, cx| p.step(-(COLUMNS as isize), cx)))
                .on_action(cx.listener(|p, _: &Down, _, cx| p.step(COLUMNS as isize, cx)))
                .on_action(cx.listener(|p, _: &Choose, w, cx| p.choose(p.cursor, w, cx)));
            for (row, icons) in ICONS.chunks(COLUMNS).enumerate() {
                let mut line = h_flex().gap_1();
                for (col, value) in icons.iter().enumerate() {
                    let n = row * COLUMNS + col;
                    line = line.child(
                        Button::new(("folder-emoji", n))
                            .ghost()
                            .size(px(32.))
                            .p_0()
                            .selected(*value == current)
                            .when(self.grid.is_focused(w) && n == self.cursor, |button| {
                                button.border_1().border_color(cx.theme().ring)
                            })
                            .tooltip(if value.is_empty() {
                                "默认文件夹图标"
                            } else {
                                value
                            })
                            .child(symbol(value))
                            .on_click(cx.listener(move |p, _, w, cx| p.choose(n, w, cx))),
                    );
                }
                grid = grid.child(line);
            }
            body = body.child(
                v_flex()
                    .key_context("FolderIconPanel")
                    .on_action(cx.listener(|p, _: &Close, w, cx| p.toggle(w, cx)))
                    .gap_2()
                    .p_2()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_md()
                    .child(grid)
                    .child(Input::new(&self.value)),
            );
        }
        body
    }
}
