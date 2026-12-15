use std::path::PathBuf;
use std::sync::Arc;

use crate::found::FileTarget;
use crate::session::Session;
use crate::zoom::px;
use gpui::{AnyElement, Entity, Image, ObjectFit, div, img, prelude::*};
use x100_client::Client;
use x100_core::file::FileRef;
use x100_core::id::ProjectId;
use x100_core::repo_file::named_media;

use crate::{theme, words};

pub struct Uploaded {
    pub file: FileRef,
    pub bytes: Vec<u8>,
}

pub async fn upload(
    client: Client,
    project: ProjectId,
    path: PathBuf,
    bytes: std::io::Result<Vec<u8>>,
) -> Result<Uploaded, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let bytes = bytes.map_err(|e| format!("could not read {}: {e}", path.display()))?;
    let media_type = words::media_type(&name);
    let file = client
        .upload_file(project, name.clone(), media_type, bytes.clone())
        .await
        .map_err(|e| format!("could not upload {name}: {e}"))?;
    Ok(Uploaded { file, bytes })
}

pub fn preview(
    session: &Entity<Session>,
    project: ProjectId,
    file: &FileRef,
    image: Option<Arc<Image>>,
) -> AnyElement {
    let id = file.id;
    let name = file.name.clone();
    let frame = div()
        .id(("attach-preview", id.ulid().0 as u64))
        .flex_none()
        .rounded(px(8.))
        .bg(gpui::rgb(0x0a0a0b))
        .border_1()
        .border_color(gpui::rgba(0xffffff14))
        .overflow_hidden();
    match image {
        Some(image) => {
            let open = session.clone();
            frame
                .w(px(64.))
                .h(px(56.))
                .cursor_pointer()
                .hover(|s| s.border_color(gpui::rgba(0xffffff40)))
                .child(img(image).size_full().object_fit(ObjectFit::Cover))
                .on_click(move |_, window, cx| {
                    if let Some(picture) = open.read(cx).preview_picture(id, name.clone()) {
                        crate::lightbox::open(&open, vec![picture], 0, window, cx);
                    } else {
                        crate::lightbox::open_target(
                            &open,
                            FileTarget::Upload { project, file: id },
                            cx,
                        );
                    }
                })
                .into_any_element()
        }
        None => {
            let media = file.media_type.starts_with("image/")
                || file.media_type.starts_with("video/")
                || file.media_type == "application/pdf"
                || named_media(&file.name);
            let open = session.clone();
            frame
                .max_w(px(220.))
                .px(px(10.))
                .py(px(7.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .when(media, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.border_color(gpui::rgba(0xffffff40)))
                        .on_click(move |_, _, cx| {
                            crate::lightbox::open_target(
                                &open,
                                FileTarget::Upload { project, file: id },
                                cx,
                            )
                        })
                })
                .child(
                    div()
                        .text_size(px(theme::SMALL))
                        .text_color(theme::text())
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
                .into_any_element()
        }
    }
}
