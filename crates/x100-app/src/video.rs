//! Plays an uploaded video through `ffmpeg`, when the machine has it, frame by frame, the way a GIF
//! plays. ffmpeg is optional: without it, or for a format this module does not decode, the viewer
//! shows the video's name with Save and Open, as it does for any file.
//!
//! One ffmpeg process plays one open video. It runs as a child process, not on the window's
//! thread: a reader thread turns its raw frames into images and waits while the window is behind,
//! so a paused video holds only a few frames. The input is a local copy of the file, read with a
//! whitelist for its container and only the file protocol, with external tracks off and nothing
//! on stdin. Frames come out at no more than `MAX_FPS`, with both sides capped at `MAX_SIDE`. The
//! process stops when the viewer closes or moves to another item. Audio is not played.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;

use gpui::RenderImage;
use image::{Frame, RgbaImage};
use tempfile::TempPath;

/// The most frames a second a video plays at; a faster one is sampled down to this.
pub const MAX_FPS: f64 = 30.0;
/// Bound the memory used by each frame GPUI holds, even for very tall clips.
const MAX_SIDE: u32 = 640;
/// Bound the source decoder's frame size before the scale filter has run.
const MAX_SOURCE_SIDE: u32 = 8192;
const MAX_SOURCE_PIXELS: u32 = MAX_SOURCE_SIDE * MAX_SOURCE_SIDE;
/// Frames the reader may hold ahead of the window. A paused video holds no more than this.
const AHEAD: usize = 4;

/// The demuxer used for each supported media type. The probe still checks the bytes.
fn demuxer(media_type: &str) -> Option<&'static str> {
    match media_type {
        "video/mp4" | "video/x-m4v" | "video/quicktime" => Some("mov"),
        "video/webm" | "video/x-matroska" => Some("matroska"),
        _ => None,
    }
}

pub fn playable(media_type: &str) -> bool {
    demuxer(media_type).is_some()
}

/// The input stays private and lives until the last probe or decoder using it has stopped.
#[derive(Clone)]
pub(crate) struct Input {
    path: Arc<TempPath>,
    demuxer: &'static str,
}

impl Input {
    pub(crate) fn write(bytes: &[u8], media_type: &str) -> Result<Self, String> {
        let demuxer = demuxer(media_type).ok_or("this format has no player here")?;
        let mut file = tempfile::Builder::new()
            .prefix("x100-video-")
            .tempfile()
            .map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        Ok(Self {
            path: Arc::new(file.into_temp_path()),
            demuxer,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    fn options(&self, command: &mut Command) {
        command
            .args([
                "-protocol_whitelist",
                "file",
                "-format_whitelist",
                self.demuxer,
            ])
            .arg("-max_pixels")
            .arg(MAX_SOURCE_PIXELS.to_string());
        if self.demuxer == "mov" {
            command.args(["-enable_drefs", "0", "-use_absolute_path", "0"]);
        }
    }
}

/// The two programs that play a video: `ffmpeg` decodes it, `ffprobe` reads its shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

/// The tools a search path holds. Both are needed, and both come with an ffmpeg install.
pub fn discover(path: &OsStr) -> Option<Tool> {
    Some(Tool {
        ffmpeg: find(path, "ffmpeg")?,
        ffprobe: find(path, "ffprobe")?,
    })
}

fn find(path: &OsStr, program: &str) -> Option<PathBuf> {
    let exe = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(path)
        .map(|dir| dir.join(&exe))
        .find(|candidate| candidate.is_file())
}

/// The tools on this machine's search path. Read once, when the app starts.
pub fn installed() -> Option<Tool> {
    std::env::var_os("PATH").and_then(|path| discover(&path))
}

/// A video's shape, as ffprobe reads it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Clip {
    width: u32,
    height: u32,
    /// The video's own frame rate; zero when it says none.
    fps: f64,
    /// Its length in seconds, when the file says.
    seconds: Option<f64>,
}

impl Clip {
    /// The rate frames are played at.
    pub fn frame_fps(&self) -> f64 {
        self.fps.clamp(1.0, MAX_FPS)
    }

    /// Fit both sides in the output bounds, keeping the aspect ratio to the nearest even size.
    fn decoded_size(&self) -> (u32, u32) {
        let largest = self.width.max(self.height);
        let scale = f64::from(largest.min(MAX_SIDE)) / f64::from(largest);
        (
            even((f64::from(self.width) * scale).round() as u32),
            even((f64::from(self.height) * scale).round() as u32),
        )
    }

    /// How many frames it has at the rate they play at, when its length is known.
    pub fn frames(&self) -> Option<usize> {
        let frames = (self.seconds? * self.frame_fps()).round();
        // Converting usize::MAX to f64 can round up, so use a strict upper bound.
        (frames < usize::MAX as f64).then_some(frames as usize)
    }
}

fn even(n: u32) -> u32 {
    n.max(2) & !1
}

/// Reads a local file's shape with ffprobe.
pub(crate) fn probe(tool: &Tool, input: &Input) -> Result<Clip, String> {
    let mut command = Command::new(&tool.ffprobe);
    command.args(["-v", "error"]);
    input.options(&mut command);
    let out = command
        .args([
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,avg_frame_rate:format=duration",
            "-of",
            "json",
        ])
        .arg(input.path())
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("ffprobe did not run: {e}"))?;
    if !out.status.success() {
        return Err("ffprobe could not read it".into());
    }
    parse_probe(&out.stdout)
}

fn parse_probe(json: &[u8]) -> Result<Clip, String> {
    let value: serde_json::Value = serde_json::from_slice(json).map_err(|e| e.to_string())?;
    let stream = value["streams"].get(0).ok_or("it has no picture to play")?;
    let dimension = |key: &str| {
        stream[key]
            .as_u64()
            .and_then(|d| u32::try_from(d).ok())
            .filter(|d| (1..=MAX_SOURCE_SIDE).contains(d))
            .ok_or("the picture size is missing or too large")
    };
    let fps = parse_rate(stream["avg_frame_rate"].as_str().unwrap_or("0/0"));
    if !fps.is_finite() || fps < 0.0 {
        return Err("the video reports an invalid frame rate".into());
    }
    let seconds = value["format"]["duration"]
        .as_str()
        .and_then(|d| d.parse::<f64>().ok());
    if seconds.is_some_and(|s| !s.is_finite() || s < 0.0) {
        return Err("the video reports an invalid duration".into());
    }
    Ok(Clip {
        width: dimension("width")?,
        height: dimension("height")?,
        fps,
        seconds,
    })
}

/// A frame rate as ffprobe writes it: `30000/1001`, or a plain number.
fn parse_rate(text: &str) -> f64 {
    match text.split_once('/') {
        Some((n, d)) => {
            let (n, d): (f64, f64) = (n.parse().unwrap_or(0.0), d.parse().unwrap_or(0.0));
            if !n.is_finite() || !d.is_finite() {
                f64::NAN
            } else if n == 0.0 && d == 0.0 {
                0.0
            } else {
                n / d
            }
        }
        None => text.parse().unwrap_or(0.0),
    }
}

/// What a playback has for the window now.
pub enum Take {
    Frame(Arc<RenderImage>),
    /// The decoder is behind: no frame is ready yet.
    Waiting,
    /// The video has no more frames.
    Ended,
}

/// One ffmpeg process playing one local copy from a frame on. Dropping it stops the process.
pub struct Playback {
    child: Child,
    frames: Option<Receiver<Arc<RenderImage>>>,
    reader: Option<JoinHandle<()>>,
    _input: Input,
}

impl Playback {
    /// Starts decoding the private input at its frame `from`, at the clip's frame rate.
    pub(crate) fn start(
        tool: &Tool,
        input: Input,
        clip: &Clip,
        from: usize,
    ) -> Result<Self, String> {
        let fps = clip.frame_fps();
        let (width, height) = clip.decoded_size();
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or("the decoded frame is too large")?;
        let mut command = Command::new(&tool.ffmpeg);
        command.args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
        input.options(&mut command);
        let child = command
            .arg("-ss")
            .arg(format!("{:.4}", from as f64 / fps))
            .arg("-i")
            .arg(input.path())
            .args(["-map", "0:v:0", "-an", "-sn", "-dn"])
            .arg("-vf")
            .arg(format!("fps={fps},scale={width}:{height}"))
            .args(["-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("ffmpeg did not start: {e}"))?;
        let mut playback = Self {
            child,
            frames: None,
            reader: None,
            _input: input,
        };
        let mut out = playback
            .child
            .stdout
            .take()
            .ok_or("ffmpeg gave no pipe to read")?;
        let (tx, rx) = mpsc::sync_channel::<Arc<RenderImage>>(AHEAD);
        let reader = std::thread::Builder::new()
            .name("x100-video".into())
            .spawn(move || {
                loop {
                    let mut pixels = vec![0u8; len];
                    // The end of the video, or the process stopped, ends the read.
                    if out.read_exact(&mut pixels).is_err() {
                        break;
                    }
                    let Some(image) = RgbaImage::from_raw(width, height, pixels) else {
                        break;
                    };
                    // The frames are BGRA already, which GPUI draws as they are.
                    let frame = Arc::new(RenderImage::new(vec![Frame::new(image)]));
                    // The window dropped the playback: nothing more is wanted.
                    if tx.send(frame).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        playback.frames = Some(rx);
        playback.reader = Some(reader);
        Ok(playback)
    }

    /// The frame that is ready, if one is, without waiting for one.
    pub fn take(&mut self) -> Take {
        let Some(frames) = self.frames.as_ref() else {
            return Take::Ended;
        };
        match frames.try_recv() {
            Ok(frame) => Take::Frame(frame),
            Err(TryRecvError::Empty) => Take::Waiting,
            Err(TryRecvError::Disconnected) => Take::Ended,
        }
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // A reader waiting on a full channel stops when the receiver is gone, so drop it first.
        self.frames.take();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

#[cfg(test)]
#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_named_local_formats_play() {
        for media in [
            "video/mp4",
            "video/quicktime",
            "video/webm",
            "video/x-matroska",
        ] {
            assert!(playable(media), "{media}");
        }
        for media in ["video/x-msvideo", "video/mpeg", "image/gif", "text/plain"] {
            assert!(!playable(media), "{media}");
        }
    }

    #[test]
    fn a_search_path_needs_both_programs() {
        let dir = tempfile::tempdir().unwrap();
        let exe = std::env::consts::EXE_SUFFIX;
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(discover(&path), None, "an empty folder has no ffmpeg");
        std::fs::write(dir.path().join(format!("ffmpeg{exe}")), b"").unwrap();
        assert_eq!(discover(&path), None, "ffprobe is needed too");
        std::fs::write(dir.path().join(format!("ffprobe{exe}")), b"").unwrap();
        let tool = discover(&path).expect("both are found");
        assert_eq!(tool.ffmpeg, dir.path().join(format!("ffmpeg{exe}")));
    }

    #[test]
    fn a_probe_reads_the_shape_and_length() {
        let clip = parse_probe(
            br#"{"streams":[{"width":1280,"height":720,"avg_frame_rate":"30000/1001"}],
                "format":{"duration":"12.5"}}"#,
        )
        .unwrap();
        assert_eq!((clip.width, clip.height), (1280, 720));
        assert!((clip.fps - 29.97).abs() < 0.01, "{}", clip.fps);
        assert_eq!(clip.frames(), Some(375), "30 a second, capped, for 12.5 s");
        assert_eq!(
            clip.decoded_size(),
            (640, 360),
            "scaled to the widest frame"
        );
        assert!(parse_probe(br#"{"streams":[]}"#).is_err(), "no picture");
    }

    #[test]
    fn portrait_and_landscape_frames_fit_the_same_bounds() {
        for (width, height, expected) in [(720, 1280, (360, 640)), (1280, 720, (640, 360))] {
            let shape = format!(
                r#"{{"streams":[{{"width":{width},"height":{height},"avg_frame_rate":"10"}}]}}"#
            );
            assert_eq!(
                parse_probe(shape.as_bytes()).unwrap().decoded_size(),
                expected
            );
        }
    }

    #[test]
    fn invalid_dimensions_and_nonfinite_timing_are_refused() {
        for (width, height, rate, duration) in [
            (0, 1, "10", "1"),
            (u64::from(u32::MAX) + 2, 1, "10", "1"),
            (1, 8193, "10", "1"),
            (1, 1, "NaN/1", "1"),
            (1, 1, "10/0", "1"),
            (1, 1, "10/inf", "1"),
            (1, 1, "-10", "1"),
            (1, 1, "10", "NaN"),
            (1, 1, "10", "inf"),
            (1, 1, "10", "-1"),
        ] {
            let shape = format!(
                r#"{{"streams":[{{"width":{width},"height":{height},"avg_frame_rate":"{rate}"}}],"format":{{"duration":"{duration}"}}}}"#
            );
            assert!(parse_probe(shape.as_bytes()).is_err(), "{shape}");
        }
        let unknown = br#"{"streams":[{"width":1,"height":1,"avg_frame_rate":"0/0"}],"format":{"duration":"N/A"}}"#;
        assert_eq!(parse_probe(unknown).unwrap().frames(), None);
        let huge = br#"{"streams":[{"width":1,"height":1,"avg_frame_rate":"30"}],"format":{"duration":"1e308"}}"#;
        assert_eq!(parse_probe(huge).unwrap().frames(), None);
    }

    #[test]
    fn a_mime_label_cannot_make_an_avi_playable() {
        let Some(tool) = installed() else {
            available::missing("ffmpeg", "both ffmpeg and ffprobe are required");
            return;
        };
        let avi = Command::new(&tool.ffmpeg)
            .args([
                "-nostdin",
                "-v",
                "error",
                "-i",
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/clip.mp4"),
                "-map",
                "0:v:0",
                "-frames:v",
                "1",
                "-c:v",
                "rawvideo",
                "-f",
                "avi",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(
            avi.status.success(),
            "{}",
            String::from_utf8_lossy(&avi.stderr)
        );
        for media in ["video/mp4", "video/webm"] {
            let input = Input::write(&avi.stdout, media).unwrap();
            assert!(probe(&tool, &input).is_err(), "{media} accepted AVI bytes");
            let clip = Clip {
                width: 160,
                height: 120,
                fps: 10.0,
                seconds: None,
            };
            let mut playback = Playback::start(&tool, input, &clip, 0).unwrap();
            let stop = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                match playback.take() {
                    Take::Ended => break,
                    Take::Frame(_) => panic!("{media} decoded an AVI frame"),
                    Take::Waiting => {
                        assert!(
                            std::time::Instant::now() < stop,
                            "decoder did not refuse AVI"
                        );
                        std::thread::yield_now();
                    }
                }
            }
        }
    }

    #[test]
    fn copies_are_private_unique_and_owned_until_the_last_reader() {
        let input = Input::write(b"one", "video/mp4").unwrap();
        let second = Input::write(b"two", "video/mp4").unwrap();
        let reader = input.clone();
        let path = input.path().to_owned();
        assert_ne!(path, second.path());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
                0
            );
        }
        drop(input);
        assert_eq!(std::fs::read(&path).unwrap(), b"one");
        drop(reader);
        assert!(!path.exists());
        assert_eq!(std::fs::read(second.path()).unwrap(), b"two");
    }

    #[test]
    fn odd_sides_are_made_even() {
        let clip = Clip {
            width: 321,
            height: 241,
            fps: 0.0,
            seconds: None,
        };
        assert_eq!(clip.decoded_size(), (320, 240));
        assert_eq!(clip.frame_fps(), 1.0, "a clip with no rate still moves");
    }
}
