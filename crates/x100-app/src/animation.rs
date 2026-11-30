//! A GIF played frame by frame, so the viewer can play it, pause it and step through it. GPUI
//! animates an `img` on its own and offers no pause or frame step, so the viewer shows one frame
//! at a time from here.
//!
//! Only the file's bytes and each frame's delay are kept, with the one frame on show, so memory
//! stays as small as the file. A GIF decodes forward from where the reel is, and goes back to the
//! start only to step back or to wrap round. A recording of 138 frames at 960 by 617 would need
//! 327 MB as decoded frames; it needs about 1 MB this way.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use gpui::RenderImage;
use image::AnimationDecoder;

/// Most frames a GIF may have here. A longer one is refused, so a decode stays a few seconds.
pub const MAX_FRAMES: usize = 4_000;
/// A frame's delay is kept between these: a GIF's zero delay is not meant to run flat out, and a
/// very long one is not meant to hold the picture for seconds.
const SHORTEST: Duration = Duration::from_millis(20);
const LONGEST: Duration = Duration::from_secs(2);

/// A decoder over the GIF's bytes, positioned to produce the frame `produces` next.
pub struct Reel {
    frames: image::Frames<'static>,
    produces: usize,
}

impl Reel {
    fn start(bytes: &[u8]) -> Result<Self, String> {
        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes.to_vec()))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            frames: decoder.into_frames(),
            produces: 0,
        })
    }

    fn next_frame(&mut self) -> Result<image::Frame, String> {
        let frame = self
            .frames
            .next()
            .ok_or_else(|| "it ends before its last frame".to_owned())?
            .map_err(|e| e.to_string())?;
        self.produces += 1;
        Ok(frame)
    }
}

/// What a GIF is: how long each frame stays, from the first. Read once, by a full pass.
pub fn delays(bytes: &[u8]) -> Result<Vec<Duration>, String> {
    let mut reel = Reel::start(bytes)?;
    let mut out = Vec::new();
    while let Ok(frame) = reel.next_frame() {
        if out.len() == MAX_FRAMES {
            return Err(format!("it has more than {MAX_FRAMES} frames"));
        }
        out.push(Duration::from(frame.delay()).clamp(SHORTEST, LONGEST));
    }
    if out.is_empty() {
        return Err("it has no frames".into());
    }
    Ok(out)
}

/// Decodes the frame at `target`. A `reel` already at or before it is moved on from; otherwise
/// the file is decoded from its start. Returns the reel, now past `target`, and the frame.
pub fn show(
    bytes: &[u8],
    reel: Option<Reel>,
    target: usize,
) -> Result<(Reel, Arc<RenderImage>), String> {
    let mut reel = match reel {
        Some(reel) if reel.produces <= target => reel,
        _ => Reel::start(bytes)?,
    };
    while reel.produces < target {
        reel.next_frame()?;
    }
    let mut frame = reel.next_frame()?;
    // GPUI draws BGRA.
    for pixel in frame.buffer_mut().as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok((reel, Arc::new(RenderImage::new(vec![frame]))))
}
