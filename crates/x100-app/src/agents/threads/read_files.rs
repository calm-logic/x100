use std::rc::Rc;

use gpui::{AnyElement, Context, Entity, ObjectFit, SharedString, div, img, prelude::*};
use x100_client::thread_view::FileRead;
use x100_core::id::FileId;
use x100_core::repo_file::{credential_file, named_image};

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
        key: &str,
        reads: impl IntoIterator<Item = FileRead>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut files: Vec<(Preview, usize)> = Vec::new();
        for read in reads {
            let Some(file) = self.read_preview(read, cx) else {
                continue;
            };
            if let Some((same, count)) = files.iter_mut().find(|(f, _)| f.target == file.target) {
                *count += 1;
                same.image |= file.image;
            } else {
                files.push((file, 1));
            }
        }
        if files.is_empty() {
            return None;
        }

        let child_row = self
            .controller
            .child()
            .map(|thread| format!("{thread}:{key}"));
        let key = child_row.as_deref().unwrap_or(key);
        files.sort_by_key(|(file, _)| !file.image);
        let mut pictures = Vec::new();
        let tiles: Vec<_> = files
            .into_iter()
            .map(|(file, count)| {
                let picture = file
                    .image
                    .then(|| {
                        self.session.update(cx, |s, cx| {
                            s.thumbnail(&file.target, Some((key, count)), cx)
                        })
                    })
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

    pub(super) fn has_media(
        &self,
        reads: impl IntoIterator<Item = FileRead>,
        cx: &gpui::App,
    ) -> bool {
        reads.into_iter().any(|read| {
            self.read_preview(read, cx)
                .is_some_and(|preview| preview.image)
        })
    }

    fn read_preview(&self, read: FileRead, cx: &gpui::App) -> Option<Preview> {
        let session = self.session.read(cx);
        match read {
            FileRead::Path { path, image, from } => {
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

fn preview_frame(width: u32, height: u32) -> (f32, f32) {
    let (w, h) = (width as f32, height as f32);
    let scale = 1_f32.min(288. / w).min(180. / h);
    ((w * scale).max(44.), (h * scale).max(44.))
}

fn preview_image(
    selector: String,
    pictures: Rc<Vec<Picture>>,
    at: usize,
    session: Entity<Session>,
) -> AnyElement {
    let picture = &pictures[at];
    let (width, height) = preview_frame(picture.width, picture.height);
    let tip = picture.name.clone();
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .cursor_pointer()
        .flex_none()
        .w(px(width))
        .max_w_full()
        .aspect_ratio(width / height)
        .min_h(px(44.))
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

#[cfg(test)]
mod tests {
    use super::preview_frame;

    #[test]
    fn normal_images_fit_and_slivers_keep_a_clickable_frame() {
        assert_eq!(preview_frame(864, 432), (288., 144.));
        assert_eq!(preview_frame(300, 450), (120., 180.));
        assert_eq!(preview_frame(1280, 12000), (44., 180.));
        assert_eq!(preview_frame(5000, 1), (288., 44.));
        assert_eq!(preview_frame(1, 1), (44., 44.));
    }
}
