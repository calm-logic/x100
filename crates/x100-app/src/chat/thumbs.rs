use gpui::{AnyElement, App, Entity, ObjectFit, SharedString, div, img, prelude::*};
use x100_core::file::FileRef;
use x100_core::id::ProjectId;
use x100_core::repo_file::named_image;

use crate::found::FileTarget;
use crate::markdown::{Markdown, OnRef};
use crate::session::Session;
use crate::viewer::picture::Picture;
use crate::zoom::px;
use crate::{theme, words};

pub fn images(
    session: &Entity<Session>,
    project: ProjectId,
    md: &Markdown,
    files: &[FileRef],
    cx: &App,
) -> Vec<FileTarget> {
    let s = session.read(cx);
    let linked = md
        .path_refs()
        .into_iter()
        .filter_map(|id| match s.file_target(id)? {
            FileTarget::Repo { project, found, .. } if named_image(&found.path) => {
                Some(FileTarget::Repo {
                    project,
                    found,
                    at: None,
                    picked: false,
                })
            }
            _ => None,
        });
    let attached = files
        .iter()
        .filter(|f| f.media_type.starts_with("image/") || named_image(&f.name))
        .map(|f| FileTarget::Upload {
            project,
            file: f.id,
        });
    let mut all: Vec<FileTarget> = Vec::new();
    for t in linked.chain(attached) {
        if !all.contains(&t) {
            all.push(t);
        }
    }
    all
}

pub fn strip(
    session: &Entity<Session>,
    project: ProjectId,
    id: &str,
    md: &Markdown,
    files: &[FileRef],
    on_ref: OnRef,
    cx: &mut App,
) -> Option<AnyElement> {
    let targets = images(session, project, md, files, cx);
    let others: Vec<&FileRef> = files
        .iter()
        .filter(|f| !(f.media_type.starts_with("image/") || named_image(&f.name)))
        .collect();
    if targets.is_empty() && others.is_empty() {
        return None;
    }
    let pictures: Vec<(FileTarget, Option<Picture>)> = targets
        .into_iter()
        .map(|t| {
            let p = session.update(cx, |s, cx| s.picture(&t, cx));
            (t, p)
        })
        .collect();
    let loaded: Vec<Picture> = pictures.iter().filter_map(|(_, p)| p.clone()).collect();
    let thumbs = pictures
        .into_iter()
        .enumerate()
        .map(|(i, (target, picture))| {
            let selector = format!("thumb-{id}-{i}");
            let frame = div()
                .id(SharedString::from(selector.clone()))
                .flex_none()
                .w(px(96.))
                .h(px(72.))
                .rounded(px(8.))
                .overflow_hidden()
                .bg(gpui::rgb(0x0a0a0b))
                .border_1()
                .border_color(gpui::rgba(0xffffff14));
            let Some(picture) = picture else {
                let session = session.clone();
                let name = target.display_name(&session, cx);
                let failed = session.read(cx).thumbnail_failed(&target);
                return frame
                    .debug_selector(move || {
                        format!("{selector}-{}", if failed { "failed" } else { "fallback" })
                    })
                    .cursor_pointer()
                    .hover(|s| s.border_color(gpui::rgba(0xffffff40)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(theme::TINY))
                    .text_color(theme::link())
                    .tooltip(move |_, cx| {
                        cx.new(|_| crate::widgets::HoverTip(name.clone().into()))
                            .into()
                    })
                    .child("Open image")
                    .on_click(move |_, _, cx| {
                        crate::lightbox::open_target(&session, target.clone(), cx)
                    })
                    .into_any_element();
            };
            let at = loaded
                .iter()
                .position(|p| p.image.id == picture.image.id)
                .unwrap_or(0);
            let (session, all) = (session.clone(), loaded.clone());
            frame
                .debug_selector(move || selector.clone())
                .cursor_pointer()
                .hover(|s| s.border_color(gpui::rgba(0xffffff40)))
                .child(
                    img(picture.image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                .on_click(move |_, window, cx| {
                    crate::lightbox::open(&session, all.clone(), at, window, cx)
                })
                .into_any_element()
        });
    let chips = others.into_iter().map(|file| {
        let selector = format!("attachment-{}", file.id);
        let found = session.read(cx).upload_ref(project, file.id);
        let on_ref = on_ref.clone();
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .flex_none()
            .max_w(px(220.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(8.))
            .bg(theme::raised())
            .cursor_pointer()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(theme::SMALL))
                    .text_color(theme::link())
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(file.name.clone()),
            )
            .child(
                div()
                    .text_size(px(theme::TINY))
                    .text_color(theme::muted())
                    .child(format!(
                        "{} · {}",
                        words::kind(&file.media_type),
                        words::size(file.size)
                    )),
            )
            .on_click(move |_, window, cx| on_ref(found, window, cx))
            .into_any_element()
    });
    Some(
        div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .children(thumbs)
            .children(chips)
            .into_any_element(),
    )
}
