//! What the app shows when the daemon is another build, and so cannot be used: at the start, a
//! window with the message where the projects would be, and later, the message in place of
//! "Reconnecting to the daemon".

use gpui::{
    App, AppContext, Bounds, Context, IntoElement, ParentElement, Render, SharedString, Styled,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions, div, px, size,
};
use x100_proto::Mismatch;

use crate::theme;

/// The mismatch as the app says it: a sentence.
pub fn says(m: &Mismatch) -> String {
    let text = m.to_string();
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().collect::<String>());
    format!("{}{}.", first.unwrap_or_default(), chars.as_str())
}

pub struct OtherBuild {
    pub message: SharedString,
}

impl Render for OtherBuild {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(32.))
            .bg(theme::bg())
            .text_color(theme::text())
            .font_family(theme::FONT)
            .text_size(px(theme::ROW_TEXT))
            .child(div().max_w(px(560.)).child(self.message.clone()))
    }
}

/// Opens the window that says the daemon is another build, in place of the app's own.
pub fn open(cx: &mut App, m: &Mismatch) -> gpui::Result<WindowHandle<OtherBuild>> {
    let bounds = Bounds::centered(None, size(px(720.), px(360.)), cx);
    let message = says(m).into();
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("x100".into()),
                ..Default::default()
            }),
            app_id: Some("x100".into()),
            ..Default::default()
        },
        |_, cx| cx.new(|_| OtherBuild { message }),
    )
}
