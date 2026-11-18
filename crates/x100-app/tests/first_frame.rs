//! A recording's card shows its first frame at once: the app decodes that one frame of the GIF
//! itself, from the file it reads, while GPUI decodes every frame before it shows any.

use std::time::Instant;

use image::codecs::gif::{GifDecoder, GifEncoder};
use image::{AnimationDecoder, Frame, Rgba, RgbaImage};
use x100_app::session::first_frame;

/// A GIF of `colours.len()` frames, each one colour.
fn gif(width: u32, height: u32, colours: &[[u8; 4]]) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        encoder
            .encode_frames(
                colours
                    .iter()
                    .map(|c| Frame::new(RgbaImage::from_pixel(width, height, Rgba(*c)))),
            )
            .expect("the GIF is written");
    }
    bytes
}

#[test]
fn the_still_is_the_first_frame_as_gpui_draws_it() {
    let red = [255, 0, 0, 255];
    let blue = [0, 0, 255, 255];
    let still = first_frame(&gif(64, 40, &[red, blue])).expect("a GIF has a first frame");
    assert_eq!(still.frame_count(), 1);
    let size = still.size(0);
    assert_eq!((size.width.0, size.height.0), (64, 40));
    let bytes = still.as_bytes(0).expect("the frame's pixels");
    assert_eq!(&bytes[..4], &[0, 0, 255, 255], "red, in GPUI's BGRA order");
    assert!(first_frame(b"not a gif").is_none());
}

/// One of the README's recordings, 960 by 617, stands in for a recording the browser made.
#[test]
fn the_first_frame_of_a_recording_takes_a_fraction_of_decoding_it_whole() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/media/tabs.gif"
    ))
    .expect("the recording");
    let started = Instant::now();
    first_frame(&bytes).expect("its first frame");
    let first = started.elapsed();
    let started = Instant::now();
    let frames = GifDecoder::new(std::io::Cursor::new(&bytes))
        .expect("a GIF")
        .into_frames()
        .collect_frames()
        .expect("every frame");
    let whole = started.elapsed();
    eprintln!(
        "the first frame in {first:?}; all {} frames in {whole:?}",
        frames.len()
    );
    assert!(frames.len() > 10, "{} frames", frames.len());
    assert!(
        first * 4 < whole,
        "the first frame took {first:?} of the whole {whole:?}"
    );
}
