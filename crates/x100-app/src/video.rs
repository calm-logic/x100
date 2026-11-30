//! Plays an uploaded video through `ffmpeg`, when the machine has it, frame by frame, the way a GIF
//! plays. ffmpeg is optional: without it, or for a format this module does not decode, the viewer
//! shows the video's name with Save and Open, as it does for any file.
//!
//! One ffmpeg process plays one open video. It runs as a child process, not on the window's
//! thread: a reader thread turns its raw frames into images and waits while the window is behind,
//! so a paused video holds only a few frames. The input is a local copy of the file, read with a
//! protocol whitelist that admits no network input, with nothing on stdin. Frames come out at no
//! more than `MAX_FPS` and no wider than `MAX_WIDTH`. The process stops when the viewer closes or
//! moves to another item. Audio is not played.

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;

use gpui::RenderImage;
use image::{Frame, RgbaImage};

/// The most frames a second a video plays at; a faster one is sampled down to this.
pub const MAX_FPS: f64 = 30.0;
/// The widest a frame is decoded. A wider video is scaled down to this, keeping its shape.
pub const MAX_WIDTH: u32 = 640;
/// Frames the reader may hold ahead of the window. A paused video holds no more than this.
const AHEAD: usize = 4;

/// The media types this module plays, which are read from a local copy only. Any other video is
/// saved or opened, not played.
pub fn playable(media_type: &str) -> bool {
    matches!(
        media_type,
        "video/mp4" | "video/x-m4v" | "video/quicktime" | "video/webm" | "video/x-matroska"
    )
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
pub struct Clip {
    pub width: u32,
    pub height: u32,
    /// The video's own frame rate; zero when it says none.
    pub fps: f64,
    /// Its length in seconds, when the file says.
    pub seconds: Option<f64>,
}

impl Clip {
    /// The rate frames are played at.
    pub fn frame_fps(&self) -> f64 {
        self.fps.clamp(1.0, MAX_FPS)
    }

    /// The size frames are decoded at: the video's, scaled down to `MAX_WIDTH`, with even sides.
    pub fn decoded_size(&self) -> (u32, u32) {
        let width = self.width.min(MAX_WIDTH);
        let height = (f64::from(self.height) * f64::from(width) / f64::from(self.width)).round();
        (even(width), even(height as u32))
    }

    /// How many frames it has at the rate they play at, when its length is known.
    pub fn frames(&self) -> Option<usize> {
        self.seconds
            .map(|s| (s * self.frame_fps()).round() as usize)
    }
}

fn even(n: u32) -> u32 {
    n.max(2) & !1
}

/// Reads a local file's shape with ffprobe.
pub fn probe(tool: &Tool, path: &Path) -> Result<Clip, String> {
    let out = Command::new(&tool.ffprobe)
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,avg_frame_rate:format=duration",
            "-of",
            "json",
        ])
        .arg(path)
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
    let width = stream["width"].as_u64().unwrap_or(0) as u32;
    let height = stream["height"].as_u64().unwrap_or(0) as u32;
    if width == 0 || height == 0 {
        return Err("it has no picture size".into());
    }
    Ok(Clip {
        width,
        height,
        fps: parse_rate(stream["avg_frame_rate"].as_str().unwrap_or("0/0")),
        seconds: value["format"]["duration"]
            .as_str()
            .and_then(|d| d.parse().ok()),
    })
}

/// A frame rate as ffprobe writes it: `30000/1001`, or a plain number.
fn parse_rate(text: &str) -> f64 {
    match text.split_once('/') {
        Some((n, d)) => {
            let (n, d): (f64, f64) = (n.parse().unwrap_or(0.0), d.parse().unwrap_or(0.0));
            if d > 0.0 { n / d } else { 0.0 }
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
}

impl Playback {
    /// Starts decoding `path` at its frame `from`, at the clip's frame rate.
    pub fn start(tool: &Tool, path: &Path, clip: &Clip, from: usize) -> Result<Self, String> {
        let fps = clip.frame_fps();
        let (width, height) = clip.decoded_size();
        let mut child = Command::new(&tool.ffmpeg)
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-protocol_whitelist",
                "file",
            ])
            .arg("-ss")
            .arg(format!("{:.4}", from as f64 / fps))
            .arg("-i")
            .arg(path)
            .args(["-map", "0:v:0", "-an", "-sn", "-dn"])
            .arg("-vf")
            .arg(format!("fps={fps},scale={width}:{height}"))
            .args(["-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("ffmpeg did not start: {e}"))?;
        let mut out = child.stdout.take().ok_or("ffmpeg gave no pipe to read")?;
        let (tx, rx) = mpsc::sync_channel::<Arc<RenderImage>>(AHEAD);
        let len = width as usize * height as usize * 4;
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
        Ok(Self {
            child,
            frames: Some(rx),
            reader: Some(reader),
        })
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

/// A local copy of an uploaded video, which ffmpeg reads. It is removed when the viewer lets go.
pub struct Copy(pub PathBuf);

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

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
