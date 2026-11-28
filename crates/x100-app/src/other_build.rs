//! What the app shows when the daemon is another build, and so cannot be used: at the start, the
//! message where the projects would be, and later, the message in place of
//! "Reconnecting to the daemon".

use gpui::{Context, IntoElement, ParentElement, Render, SharedString, Styled, Window, div, px};
use x100_proto::Mismatch;

use crate::{select, theme};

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
        select::scope(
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
                .child(
                    div()
                        .max_w(px(560.))
                        .child(select::text(self.message.clone())),
                ),
        )
    }
}
