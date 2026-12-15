use std::rc::Rc;

use gpui::{AnyElement, Context, Entity, ObjectFit, SharedString, div, img, prelude::*};
use x100_client::thread_view::FileRead;
use x100_core::id::FileId;
use x100_core::repo_file::{credential_file, named_image};
use x100_proto::FileFrom;

use super::ThreadPane;
use crate::found::FileTarget;
use crate::session::Session;
use crate::tabs::Open;
use crate::viewer::picture::Picture;
use crate::zoom::px;
use crate::{lightbox, theme, widgets};

struct Preview {
    target: FileTarget,
    label: String,
    image: bool,
}

impl ThreadPane {
    pub(super) fn read_previews(
        &self,
        place: &str,
        reads: impl IntoIterator<Item = FileRead>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut files: Vec<Preview> = Vec::new();
        for read in reads {
            let Some(file) = self.read_preview(read, cx) else {
                continue;
            };
            if let Some(same) = files.iter_mut().find(|f| f.target == file.target) {
                same.image |= file.image;
            } else {
                files.push(file);
            }
        }
        if files.is_empty() {
            return None;
        }

        files.sort_by_key(|file| !file.image);
        let mut pictures = Vec::new();
        let tiles: Vec<_> = files
            .into_iter()
            .map(|file| {
                let picture = file
                    .image
                    .then(|| self.session.update(cx, |s, cx| s.picture(&file.target, cx)))
                    .flatten();
                let at = picture.map(|picture| {
                    let at = pictures.len();
                    pictures.push(picture);
                    at
                });
                (file, at)
            })
            .collect();
        let pictures = Rc::new(pictures);
        Some(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_start()
                .gap(px(6.))
                .px(px(6.))
                .pt(px(3.))
                .pb(px(5.))
                .children(tiles.into_iter().enumerate().map(|(i, (file, at))| {
                    if let Some(at) = at {
                        return preview_image(
                            format!("read-image-{place}-{i}"),
                            pictures.clone(),
                            at,
                            self.session.clone(),
                        );
                    }
                    let selector = format!("read-file-{place}-{i}");
                    let tip = file.label.clone();
                    widgets::clickable(SharedString::from(selector.clone()))
                        .debug_selector(move || selector.clone())
                        .flex_none()
                        .max_w_full()
                        .px(px(7.))
                        .py(px(4.))
                        .rounded(px(5.))
                        .bg(theme::raised())
                        .text_size(px(theme::SMALL))
                        .text_color(theme::link())
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .tooltip(move |_, cx| {
                            cx.new(|_| widgets::HoverTip(tip.clone().into())).into()
                        })
                        .child(file.label)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(Open::File(file.target.clone()));
                        }))
                        .into_any_element()
                }))
                .into_any_element(),
        )
    }

    fn read_preview(&self, read: FileRead, cx: &gpui::App) -> Option<Preview> {
        let session = self.session.read(cx);
        match read {
            FileRead::Path { path, image } => {
                let from = FileFrom::Worktree {
                    agent: self.controller.agent(),
                };
                let target = session.read_file_target(self.project, from, &path)?;
                let FileTarget::Repo { found, .. } = &target else {
                    return None;
                };
                let label = found.path.clone();
                Some(Preview {
                    target,
                    image: image || named_image(&label),
                    label,
                })
            }
            FileRead::Upload(file) => self.upload_preview(file, cx),
            FileRead::Evidence(evidence) => {
                let file =
                    session.project(self.project, |p, _| p.evidence(evidence)?.item.file)??;
                self.upload_preview(file, cx)
            }
        }
    }

    fn upload_preview(&self, file: FileId, cx: &gpui::App) -> Option<Preview> {
        self.session.read(cx).project(self.project, |p, _| {
            let stored = &p.file(file)?.file;
            if credential_file(&stored.name).is_some() {
                return None;
            }
            Some(Preview {
                target: FileTarget::Upload {
                    project: self.project,
                    file,
                },
                label: stored.name.clone(),
                image: stored.media_type.starts_with("image/") || named_image(&stored.name),
            })
        })?
    }
}

fn preview_image(
    selector: String,
    pictures: Rc<Vec<Picture>>,
    at: usize,
    session: Entity<Session>,
) -> AnyElement {
    let picture = &pictures[at];
    let width = picture.width as f32;
    let height = picture.height as f32;
    let ratio = width / height;
    let tip = picture.name.clone();
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .cursor_pointer()
        .flex_none()
        .w(px(width.min(288.).min(180. * ratio)))
        .max_w_full()
        .aspect_ratio(ratio)
        .rounded(px(7.))
        .overflow_hidden()
        .bg(theme::raised())
        .border_1()
        .border_color(theme::line())
        .tooltip(move |_, cx| cx.new(|_| widgets::HoverTip(tip.clone().into())).into())
        .child(
            img(picture.image.clone())
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain),
        )
        .on_click(move |_, window, cx| {
            lightbox::open(&session, pictures.as_ref().clone(), at, window, cx)
        })
        .into_any_element()
}
