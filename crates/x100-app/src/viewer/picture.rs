use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use gpui::{Image, ImageFormat, RenderImage};

use crate::found::FileTarget;

#[derive(Clone)]
pub struct Picture {
    pub name: String,
    pub(crate) source: Option<(FileTarget, u64)>,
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
            source: None,
            width,
            height,
        })
    }

    pub fn with_animated(mut self, animated: Option<Arc<Image>>) -> Self {
        self.animated = animated;
        self
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resolution {
    Thumbnail,
    Full(u64),
}

pub(crate) async fn load(
    client: x100_client::Client,
    target: FileTarget,
    resolution: Resolution,
    background: gpui::BackgroundExecutor,
) -> Result<Picture, String> {
    let (name, media_type, bytes) = match &target {
        FileTarget::Repo { project, found, .. } => {
            let read = client
                .request(x100_proto::ReadPath {
                    project: *project,
                    path: found.path.clone(),
                    from: found.from,
                    offset: 0,
                })
                .await
                .map_err(|e| x100_client::file_links::refusal(&e))?;
            (read.path, read.media_type, read.data.0)
        }
        FileTarget::Upload { project, file } => {
            let (file, bytes) = client
                .read_file(*project, *file)
                .await
                .map_err(|e| x100_client::file_links::refusal(&e))?;
            let sniffed = x100_core::repo_file::sniff(&file.name, &bytes);
            (file.name, sniffed.media_type.to_owned(), bytes)
        }
    };
    background
        .spawn(async move {
            let mut hash = DefaultHasher::new();
            bytes.hash(&mut hash);
            let version = hash.finish();
            if let Resolution::Full(expected) = resolution {
                if version != expected {
                    return Err("The file has changed since this preview was loaded.".into());
                }
                return decode(&name, &media_type, &bytes);
            }
            let mut picture = thumbnail(&name, &media_type, &bytes)?;
            picture.source = Some((target, version));
            Ok(picture)
        })
        .await
}

const SVG_SCALE: f32 = 2.;
const LARGEST: u32 = 8192;
const THUMB_WIDTH: u32 = 576;
const THUMB_HEIGHT: u32 = 360;

fn thumbnail(name: &str, media_type: &str, bytes: &[u8]) -> Result<Picture, String> {
    if media_type == "image/svg+xml" {
        return svg(name, bytes, Some((THUMB_WIDTH, THUMB_HEIGHT)));
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("could not read {name}: {e}"))?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|e| format!("could not decode {name}: {e}"))?;
    let (width, height) = (decoded.width(), decoded.height());
    let small = if width > THUMB_WIDTH || height > THUMB_HEIGHT {
        decoded.thumbnail(THUMB_WIDTH, THUMB_HEIGHT)
    } else {
        decoded
    };
    let mut picture = pixels(name, small)?;
    picture.width = width;
    picture.height = height;
    Ok(picture)
}

pub fn decode(name: &str, media_type: &str, bytes: &[u8]) -> Result<Picture, String> {
    if media_type == "image/svg+xml" {
        return svg(name, bytes, None);
    }
    if media_type == "image/gif" {
        return gif(name, bytes, None);
    }
    let decoded =
        image::load_from_memory(bytes).map_err(|e| format!("could not decode {name}: {e}"))?;
    pixels(name, decoded)
}

fn pixels(name: &str, decoded: image::DynamicImage) -> Result<Picture, String> {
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

fn svg(name: &str, bytes: &[u8], bounds: Option<(u32, u32)>) -> Result<Picture, String> {
    let tree = resvg::usvg::Tree::from_data_nested(bytes, &resvg::usvg::Options::default())
        .map_err(|e| format!("could not read {name}: {e}"))?;
    let size = tree.size();
    let scale = SVG_SCALE.min(LARGEST as f32 / size.width().max(size.height()).max(1.));
    let dimensions = |scale: f32| {
        (
            ((size.width() * scale).ceil() as u32).max(1),
            ((size.height() * scale).ceil() as u32).max(1),
        )
    };
    let original = dimensions(scale);
    let scale = bounds.map_or(scale, |(width, height)| {
        scale
            .min(width as f32 / size.width())
            .min(height as f32 / size.height())
    });
    let (width, height) = dimensions(scale);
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
    let mut picture = Picture::from_rgba(name.to_owned(), width, height, rgba)
        .ok_or_else(|| format!("{name} has no pixels"))?;
    (picture.width, picture.height) = original;
    Ok(picture)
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

    #[test]
    fn thumbnails_keep_zoom_dimensions_but_only_store_a_small_still() {
        let mut png = Vec::new();
        image::RgbImage::new(1920, 960)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="960" height="480"/>"#;
        for (media, bytes) in [
            ("image/png", png.as_slice()),
            ("image/svg+xml", svg.as_slice()),
        ] {
            let small = thumbnail("shot", media, bytes).unwrap();
            assert_eq!((small.width, small.height), (1920, 960));
            assert_eq!(small.image.as_bytes(0).unwrap().len(), 576 * 288 * 4);
        }

        let mut gif = Vec::new();
        image::codecs::gif::GifEncoder::new(&mut gif)
            .encode_frame(image::Frame::new(image::RgbaImage::new(100, 500)))
            .unwrap();
        let small = thumbnail("shot.gif", "image/gif", &gif).unwrap();
        assert!(small.animated.is_none());
        assert_eq!(small.image.as_bytes(0).unwrap().len(), 72 * 360 * 4);
        let full = decode("shot.gif", "image/gif", &gif).unwrap();
        assert!(full.animated.is_some());
        assert_eq!(full.image.as_bytes(0).unwrap().len(), 100 * 500 * 4);
    }
}
