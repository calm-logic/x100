//! Frames to a looping GIF. A frame the same as the one before only lengthens it.

use crate::Recording;
use crate::play::Frame;

pub(crate) fn gif(frames: Vec<Frame>) -> Result<Recording, String> {
    let mut kept: Vec<(image::RgbaImage, u32)> = Vec::new();
    for frame in frames {
        let rgba = image::load_from_memory(&frame.png)
            .map_err(|e| format!("a frame could not be read: {e}"))?
            .to_rgba8();
        let hold = u32::try_from(frame.hold.as_millis()).unwrap_or(u32::MAX);
        match kept.last_mut() {
            Some((last, held)) if *last == rgba => *held = held.saturating_add(hold),
            _ => kept.push((rgba, hold)),
        }
    }
    let Some((first, _)) = kept.first() else {
        return Err("the recording has no frames".into());
    };
    let (w, h) = first.dimensions();
    let (w, h) = (
        u16::try_from(w).map_err(|_| "the page is too wide for a GIF")?,
        u16::try_from(h).map_err(|_| "the page is too tall for a GIF")?,
    );
    let mut out = Vec::new();
    {
        let mut encoder =
            gif::Encoder::new(&mut out, w, h, &[]).map_err(|e| format!("encoding: {e}"))?;
        encoder
            .set_repeat(gif::Repeat::Infinite)
            .map_err(|e| format!("encoding: {e}"))?;
        for (rgba, hold) in &kept {
            if rgba.dimensions() != (u32::from(w), u32::from(h)) {
                return Err("the page changed size during the recording".into());
            }
            let mut pixels = rgba.as_raw().clone();
            // Speed 10 is the quantizer's middle: a few tens of milliseconds a frame at this size.
            let mut frame = gif::Frame::from_rgba_speed(w, h, &mut pixels, 10);
            frame.delay = u16::try_from(hold / 10).unwrap_or(u16::MAX);
            encoder
                .write_frame(&frame)
                .map_err(|e| format!("encoding: {e}"))?;
        }
    }
    Ok(Recording {
        gif: out,
        frames: kept.len(),
    })
}
