use crate::zoom::px;
use gpui::{
    AnyElement, Context, Entity, ObjectFit, Pixels, SharedString, Stateful, Window, div, img,
    prelude::*,
};
use x100_core::id::{FileId, ProjectId};

use crate::chat::icons;
use crate::found::FileTarget;
use crate::session::Session;
use crate::{theme, words};

const ICON_PLAY: &str = r#"<polygon points="7 4 20 12 7 20 7 4"/>"#;

fn frame(id: (&'static str, u64), group: SharedString, height: Pixels) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .group(group)
        .relative()
        .w_full()
        .h(height)
        .rounded(px(8.))
        .overflow_hidden()
        .bg(gpui::rgb(0x0a0a0b))
        .border_1()
        .border_color(gpui::rgba(0xffffff12))
        .hover(|s| s.border_color(gpui::rgba(0xffffff38)))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
}

fn expand_badge(group: SharedString) -> gpui::Div {
    div()
        .absolute()
        .top(px(8.))
        .right(px(8.))
        .size(px(28.))
        .rounded(px(7.))
        .bg(gpui::rgba(0x18181bcc))
        .border_1()
        .border_color(gpui::rgba(0xffffff1c))
        .flex()
        .items_center()
        .justify_center()
        .opacity(0.72)
        .group_hover(group, |s| {
            s.opacity(1.0)
                .bg(gpui::rgba(0x27272bf0))
                .border_color(gpui::rgba(0xffffff38))
        })
        .child(icons::maximize(14.))
}

fn open_upload(
    session: &Entity<Session>,
    project: ProjectId,
    file: FileId,
    name: &str,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    if let Some(picture) = session.read(cx).preview_picture(file, name.to_owned()) {
        crate::lightbox::open(session, vec![picture], 0, window, cx);
    } else {
        crate::lightbox::open_target(session, FileTarget::Upload { project, file }, cx);
    }
}

fn file_name(session: &Entity<Session>, file: FileId, fallback: &str, cx: &gpui::App) -> String {
    session
        .read(cx)
        .file_names()
        .get(&file)
        .cloned()
        .unwrap_or_else(|| fallback.into())
}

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
    let name = file_name(session, file, "recording.gif", cx);
    let group: SharedString = format!("media-{file}").into();
    let open = session.clone();
    frame(
        ("recording-frame", file.ulid().0 as u64),
        group.clone(),
        height,
    )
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
        img(image)
            .id(("recording", file.ulid().0 as u64))
            .absolute()
            .inset_0()
            .size_full()
            .object_fit(ObjectFit::Contain)
    }))
    .child(expand_badge(group))
    .on_click(move |_, window, cx| open_upload(&open, project, file, &name, window, cx))
    .into_any_element()
}

pub fn inline_image<V: 'static>(
    session: &Entity<Session>,
    project: ProjectId,
    file: FileId,
    media_type: &str,
    height: Pixels,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let image = session.update(cx, |s, cx| s.image(project, file, media_type, cx))?;
    let name = file_name(session, file, "image", cx);
    let group: SharedString = format!("media-{file}").into();
    let open = session.clone();
    Some(
        frame(
            ("inline-image", file.ulid().0 as u64),
            group.clone(),
            height,
        )
        .debug_selector(move || format!("inline-image-{file}"))
        .child(img(image).size_full().object_fit(ObjectFit::Contain))
        .child(expand_badge(group))
        .on_click(move |_, window, cx| open_upload(&open, project, file, &name, window, cx))
        .into_any_element(),
    )
}

pub fn video_tile(
    session: &Entity<Session>,
    project: ProjectId,
    file: FileId,
    name: &str,
    media_type: &str,
) -> AnyElement {
    let open = session.clone();
    let label = name.to_owned();
    let kind = words::kind(media_type);
    div()
        .id(("video-tile", file.ulid().0 as u64))
        .debug_selector(move || format!("video-tile-{file}"))
        .w_full()
        .px(px(12.))
        .py(px(10.))
        .rounded(px(8.))
        .bg(gpui::rgb(0x0a0a0b))
        .border_1()
        .border_color(gpui::rgba(0xffffff18))
        .hover(|s| s.border_color(gpui::rgba(0xffffff38)))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .flex_none()
                .size(px(34.))
                .rounded_full()
                .bg(gpui::rgba(0x27272be8))
                .border_1()
                .border_color(gpui::rgba(0xffffff1c))
                .flex()
                .items_center()
                .justify_center()
                .child(icons::drawn(ICON_PLAY, 14.)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(theme::SMALL))
                        .text_color(theme::text())
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .child(format!("{kind} \u{b7} Click to play fullscreen")),
                ),
        )
        .on_click(move |_, _, cx| {
            crate::lightbox::open_target(&open, FileTarget::Upload { project, file }, cx)
        })
        .into_any_element()
}
