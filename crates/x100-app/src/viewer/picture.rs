use std::sync::Arc;

use gpui::{Image, ImageFormat, RenderImage};

#[derive(Clone)]
pub struct Picture {
    pub name: String,
    pub image: Arc<RenderImage>,
    pub animated: Option<Arc<Image>>,
    pub width: u32,
    pub height: u32,
}

impl Picture {
    pub fn from_rgba(name: String, width: u32, height: u32, mut rgba: Vec<u8>) -> Option<Self> {
        for p in rgba.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        let buffer = image::RgbaImage::from_raw(width, height, rgba)?;
        Some(Self {
            name,
            image: Arc::new(RenderImage::new([image::Frame::new(buffer)])),
            animated: None,
            width,
            height,
        })
    }

    pub fn with_animated(mut self, animated: Option<Arc<Image>>) -> Self {
        self.animated = animated;
        self
    }
}

pub async fn load(
    client: x100_client::Client,
    target: crate::found::FileTarget,
    background: gpui::BackgroundExecutor,
) -> Result<Picture, String> {
    use crate::found::FileTarget;
    let (name, media_type, bytes) = match target {
        FileTarget::Repo { project, found, .. } => {
            let read = client
                .request(x100_proto::ReadPath {
                    project,
                    path: found.path,
                    from: found.from,
                    offset: 0,
                })
                .await
                .map_err(|e| x100_client::file_links::refusal(&e))?;
            (read.path, read.media_type, read.data.0)
        }
        FileTarget::Upload { project, file } => {
            let (file, bytes) = client
                .read_file(project, file)
                .await
                .map_err(|e| x100_client::file_links::refusal(&e))?;
            let sniffed = x100_core::repo_file::sniff(&file.name, &bytes);
            (file.name, sniffed.media_type.to_owned(), bytes)
        }
    };
    background
        .spawn(async move { decode(&name, &media_type, &bytes) })
        .await
}

const SVG_SCALE: f32 = 2.;
const LARGEST: u32 = 8192;

pub fn decode(name: &str, media_type: &str, bytes: &[u8]) -> Result<Picture, String> {
    if media_type == "image/svg+xml" {
        return svg(name, bytes);
    }
    if media_type == "image/gif" {
        return gif(name, bytes, None);
    }
    let decoded =
        image::load_from_memory(bytes).map_err(|e| format!("could not decode {name}: {e}"))?;
    let rgba = decoded.into_rgba8();
    let (width, height) = rgba.dimensions();
    Picture::from_rgba(name.to_owned(), width, height, rgba.into_raw())
        .ok_or_else(|| format!("{name} has no pixels"))
}

pub fn gif(name: &str, bytes: &[u8], shared: Option<Arc<Image>>) -> Result<Picture, String> {
    use image::AnimationDecoder;
    let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("could not decode {name}: {e}"))?;
    let first = decoder
        .into_frames()
        .next()
        .ok_or_else(|| format!("{name} has no frames"))?
        .map_err(|e| format!("could not decode {name}: {e}"))?
        .into_buffer();
    let (width, height) = first.dimensions();
    let picture = Picture::from_rgba(name.to_owned(), width, height, first.into_raw())
        .ok_or_else(|| format!("{name} has no pixels"))?;
    let animated =
        shared.unwrap_or_else(|| Arc::new(Image::from_bytes(ImageFormat::Gif, bytes.to_vec())));
    Ok(picture.with_animated(Some(animated)))
}

fn svg(name: &str, bytes: &[u8]) -> Result<Picture, String> {
    let tree = resvg::usvg::Tree::from_data_nested(bytes, &resvg::usvg::Options::default())
        .map_err(|e| format!("could not read {name}: {e}"))?;
    let size = tree.size();
    let scale = SVG_SCALE.min(LARGEST as f32 / size.width().max(size.height()).max(1.));
    let (width, height) = (
        ((size.width() * scale).ceil() as u32).max(1),
        ((size.height() * scale).ceil() as u32).max(1),
    );
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| format!("{name} is too large to draw"))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    Picture::from_rgba(name.to_owned(), width, height, rgba)
        .ok_or_else(|| format!("{name} has no pixels"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_and_an_svg_decode_to_their_sizes() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(3, 2, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let p = decode("dot.png", "image/png", &png).unwrap();
        assert_eq!((p.width, p.height), (3, 2));
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="5"><rect width="10" height="5" fill="blue"/></svg>"#;
        let s = decode("box.svg", "image/svg+xml", svg).unwrap();
        assert_eq!((s.width, s.height), (20, 10));
        assert!(decode("bad.png", "image/png", b"nope").is_err());
    }

    #[test]
    fn an_svg_preview_does_not_read_an_external_image() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
            .save(&outside)
            .unwrap();
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><image href="{}" width="2" height="2"/></svg>"#,
            outside.display(),
        );
        let picture = decode("preview.svg", "image/svg+xml", svg.as_bytes()).unwrap();
        assert!(picture.image.as_bytes(0).unwrap().iter().all(|&b| b == 0));
    }
}
