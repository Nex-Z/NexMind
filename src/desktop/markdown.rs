use super::*;
use gpui_component::{IconName, text::TextView};
use nexmind::markdown_view::{Presentation, prepare};

// Each visible, immutable message owns its parsed display text. GPUI releases
// the keyed state when its row leaves the rendered tree.
#[derive(IntoElement)]
pub(super) struct Body {
    pub key: SharedString,
    pub source: SharedString,
}

impl RenderOnce for Body {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let source = self.source;
        let state = window.use_keyed_state(self.key.clone(), cx, |_, cx| {
            let raw = source.clone();
            let parse = cx.background_executor().spawn(async move {
                match prepare(&raw) {
                    Presentation::Plain => None,
                    Presentation::Formatted => Some((true, raw)),
                    Presentation::TextList(text) => Some((false, text.into())),
                    Presentation::Filtered(text) => Some((true, text.into())),
                }
            });
            cx.spawn(async move |view, cx| {
                let result = parse.await;
                let _ = view.update(cx, |slot, cx| {
                    *slot = result;
                    cx.notify();
                });
            })
            .detach();
            None::<(bool, SharedString)>
        });
        let Some((formatted, document)) = state.read(cx).clone() else {
            return div().child(source).into_any_element();
        };
        if !formatted {
            return div().child(document).into_any_element();
        }
        TextView::markdown(self.key, document, window, cx)
            .selectable(true)
            .code_block_actions(|block, _, _| {
                let content = block.code();
                Button::new("copy-code")
                    .compact()
                    .ghost()
                    .icon(IconName::Copy)
                    .tooltip("复制代码")
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(content.to_string()));
                    })
            })
            .into_any_element()
    }
}
