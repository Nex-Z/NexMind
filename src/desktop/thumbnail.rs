use super::*;
use std::{io::Cursor, path::PathBuf, sync::Arc};

#[derive(IntoElement)]
pub(super) struct Thumbnail {
    pub database: PathBuf,
    pub thread: Thread,
    pub reference: String,
    pub name: String,
    pub chat: WeakEntity<Chat>,
    pub key: SharedString,
}

impl RenderOnce for Thumbnail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let reference = self.reference.clone();
        let thread = self.thread;
        let state = window.use_keyed_state(self.key.clone(), cx, |_, cx| {
            let read = cx.background_executor().spawn(async move {
                let bytes = Workspace::read_sent_image(&self.database, thread, &reference).ok()?;
                let mut reader = image::ImageReader::new(Cursor::new(bytes))
                    .with_guessed_format()
                    .ok()?;
                let mut limits = image::Limits::default();
                limits.max_alloc = Some(128 * 1024 * 1024);
                reader.limits(limits);
                let decoded = reader.decode().ok()?;
                let thumb = decoded.thumbnail(decoded.width().min(544), decoded.height().min(288));
                let (width, height) = (thumb.width(), thumb.height());
                let mut output = Cursor::new(Vec::new());
                thumb.write_to(&mut output, image::ImageFormat::Png).ok()?;
                Some((
                    Arc::new(gpui::Image::from_bytes(
                        gpui::ImageFormat::Png,
                        output.into_inner(),
                    )),
                    width,
                    height,
                ))
            });
            cx.spawn(async move |view, cx| {
                let image = read.await;
                let _ = view.update(cx, |slot, cx| {
                    *slot = image;
                    cx.notify();
                });
            })
            .detach();
            None
        });
        let mut item = div()
            .id(self.key)
            .cursor_pointer()
            .max_w_full()
            .rounded_lg()
            .overflow_hidden();
        if let Some((image, width, height)) = state.read(cx) {
            item = item.child(
                gpui::img(image.clone())
                    .w(px(*width as f32))
                    .max_w_full()
                    .h(px(*height as f32))
                    .object_fit(gpui::ObjectFit::Contain),
            );
        } else {
            item = item.child(self.name.clone());
        }
        item.on_click(move |_, w, cx| {
            let _ = self.chat.update(cx, |chat, cx| {
                chat.preview_image(thread, self.reference.clone(), self.name.clone(), w, cx)
            });
        })
    }
}
