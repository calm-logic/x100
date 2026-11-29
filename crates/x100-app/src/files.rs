//! Inline recording playback helper used in comment and task threads.

use gpui::{AnyElement, Context, Entity, ObjectFit, Pixels, div, img, prelude::*};
use x100_core::id::{FileId, ProjectId};

use crate::session::Session;

fn frame(height: Pixels) -> gpui::Div {
    div()
        .relative()
        .w_full()
        .h(height)
        .rounded(crate::theme::px(8.))
        .overflow_hidden()
        .bg(gpui::rgb(0x0a0a0b))
        .flex()
        .items_center()
        .justify_center()
}

/// A recording as it plays, `height` tall: its first frame, decoded alone, at once, with the GIF
/// over it once GPUI has decoded every frame. Before the file is read it is a dark frame.
pub fn recording<V: 'static>(
    session: &Entity<Session>,
    project: ProjectId,
    file: FileId,
    media_type: &str,
    height: Pixels,
    cx: &mut Context<V>,
) -> AnyElement {
    let image = session.update(cx, |s, cx| s.image(project, file, media_type, cx));
    let still = session.read(cx).still(file);
    frame(height)
        .debug_selector(move || format!("recording-{file}"))
        .children(still.map(|still| {
            img(still)
                .debug_selector(move || format!("first-frame-{file}"))
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain)
        }))
        .children(image.map(|image| {
            // An id keeps a GIF's frame between paints, so a recording plays.
            img(image)
                .id(("recording", file.ulid().0 as u64))
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain)
        }))
        .into_any_element()
}
