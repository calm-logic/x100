//! The full-screen evidence viewer: one overlay over the window that every place evidence shows
//! opens, from a task's thread, a file's own thread and the media of a comment. It shows the item
//! at full size with a caption (what it is, its task and who made it); the arrow keys go through
//! the same list, which stops at either end; Esc, a click outside the panel and × close it.
//!
//! A GIF is decoded frame by frame, so Play, Pause and the frame steps work on it (Space and `,`
//! and `.` too). A video plays through the machine's ffmpeg when it has one (see `video`), with the
//! same controls; without it, or for a format it does not play, the video is shown by name, with
//! Save and Open, which hands the file to the system's own app. Text and logs show as scrollable
//! monospace.
//!
//! The view holds no state beyond what it has read, decoded or is playing: what is shown, and
//! where the arrow keys go, comes from the session.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton, RenderImage,
    Subscription, Task, Window, div, img, prelude::*, px, relative,
};
use x100_client::viewer::{Item, Kind};
use x100_core::id::{FileId, ProjectId};

use crate::animation::{self, Reel};
use crate::session::{Session, SessionEvent};
use crate::video::{self, Playback, Take};
use crate::{files, platform, select, theme, widgets};

/// How long a step waits for the decoder, in all, and how often it looks again.
const PULL_TRIES: usize = 500;
const PULL_WAIT: Duration = Duration::from_millis(10);

/// A text file read for the viewer.
enum Text {
    Loading,
    Ready(String),
    Failed(String),
}

/// A GIF on show: decoded and ready to play, or not decoded.
enum Motion {
    Loading,
    Ready(Animation),
    /// Not decoded, for the reason given, so the GIF plays as GPUI plays it, with no controls.
    Native(String),
}

/// A GIF's frames as the viewer holds them: its bytes, how long each frame stays, and the one
/// frame on show. The reel decodes forward on the window's thread, one frame at a time.
struct Animation {
    bytes: Arc<Vec<u8>>,
    delays: Vec<Duration>,
    at: usize,
    shown: Arc<RenderImage>,
    reel: Option<Reel>,
    playing: bool,
}

impl Animation {
    /// Shows frame `target`. The reel moves on from where it is, or starts again from the file's
    /// beginning when it is past the frame.
    fn goto(&mut self, target: usize) -> Result<(), String> {
        let reel = self.reel.take();
        let (reel, shown) = animation::show(&self.bytes, reel, target)?;
        self.reel = Some(reel);
        self.shown = shown;
        self.at = target;
        Ok(())
    }
}

/// A video on show, playing through ffmpeg. The window pulls its frames as it plays.
struct Video {
    tool: video::Tool,
    clip: video::Clip,
    /// The local copy ffmpeg reads; removed when the viewer lets go of the video.
    input: video::Input,
    /// The playback, which is `None` while a step's restart is starting.
    playback: Option<Playback>,
    /// The index of the frame the playback yields next.
    next: usize,
    /// The frame on show, with its index.
    shown: Option<(usize, Arc<RenderImage>)>,
    playing: bool,
    ended: bool,
}

/// A video on show: being read, playing, or not playable.
enum Playing {
    Loading,
    Ready(Box<Video>),
    Failed(String),
}

/// A new open or seek supersedes earlier work, even for the same file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VideoRequest {
    file: FileId,
    generation: u64,
}

impl VideoRequest {
    fn state(self, slot: &mut Option<(Self, Playing)>) -> Option<&mut Playing> {
        let (active, state) = slot.as_mut()?;
        (*active == self).then_some(state)
    }
}

/// What a step found: a frame shown, a decoder still behind, or the end of the video.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pulled {
    Shown,
    Waiting,
    Ended,
    Gone,
}

pub struct FullScreen {
    session: Entity<Session>,
    focus: FocusHandle,
    /// The text file on show, once it has been read.
    text: Option<(FileId, Text)>,
    /// The GIF on show, once it has been decoded.
    motion: Option<(FileId, Motion)>,
    /// The video on show, while it is read and played.
    video: Option<(VideoRequest, Playing)>,
    video_generation: u64,
    /// The timer that moves a playing GIF or video on. Dropping it stops it.
    ticker: Option<Task<()>>,
    /// Play was asked for while the item was still loading: it starts once the frames are here.
    play_when_ready: bool,
    /// What Save or Open said, when it was used.
    saved: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl FullScreen {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            // A preview that has arrived may be the GIF or text on show, so it is looked at again.
            if matches!(event, SessionEvent::Viewer) {
                // Opening the same item again still starts a fresh playback.
                this.stop();
            }
            if matches!(event, SessionEvent::Viewer | SessionEvent::Preview) {
                this.load(cx);
                cx.notify();
            }
        });
        let mut this = Self {
            session,
            focus: cx.focus_handle(),
            text: None,
            motion: None,
            video: None,
            video_generation: 0,
            ticker: None,
            play_when_ready: false,
            saved: None,
            _subscriptions: vec![subscription],
        };
        this.load(cx);
        this
    }

    /// The handle the viewer takes the keyboard with, so the arrow keys and Esc reach it.
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn current(&self, cx: &gpui::App) -> Option<Item> {
        self.session.read(cx).viewing().map(|v| v.current().clone())
    }

    fn project(&self, cx: &gpui::App) -> Option<ProjectId> {
        self.session.read(cx).selected()
    }

    /// Reads or decodes what is on show, if it is text, a GIF or a video and not done already.
    /// What was on show before and is not now stops: a GIF's or a video's playback ends.
    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.current(cx) else {
            self.stop();
            return;
        };
        if item.kind != Kind::Gif {
            self.motion = None;
        }
        if item.kind != Kind::Video {
            self.video = None;
        }
        if !matches!(item.kind, Kind::Gif | Kind::Video) {
            self.stop();
        }
        match item.kind {
            Kind::Text => self.load_text(&item, cx),
            Kind::Gif => self.load_gif(&item, cx),
            Kind::Video => self.load_video(&item, cx),
            _ => {}
        }
    }

    /// Stops everything on show: a playing GIF or video, and a request to play once loaded.
    fn stop(&mut self) {
        self.ticker = None;
        self.play_when_ready = false;
        self.motion = None;
        self.video = None;
    }

    /// Reads the file on show, if it is text and was not read already.
    fn load_text(&mut self, item: &Item, cx: &mut Context<Self>) {
        if self.text.as_ref().is_some_and(|(f, _)| *f == item.file) {
            return;
        }
        let file = item.file;
        let Some(project) = self.project(cx) else {
            return;
        };
        let client = self.session.read(cx).client().clone();
        self.text = Some((file, Text::Loading));
        cx.spawn(async move |this, cx| {
            let text = match client.read_file(project, file).await {
                Ok((_, bytes)) => Text::Ready(String::from_utf8_lossy(&bytes).into_owned()),
                Err(e) => Text::Failed(e.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                if this.text.as_ref().is_some_and(|(f, _)| *f == file) {
                    this.text = Some((file, text));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the GIF on show once its bytes are here, and decodes its frame timing and first
    /// frame in the background. Until then, and while that runs, it stays loading.
    fn load_gif(&mut self, item: &Item, cx: &mut Context<Self>) {
        let file = item.file;
        if self
            .motion
            .as_ref()
            .is_some_and(|(f, m)| *f == file && !matches!(m, Motion::Loading))
        {
            return;
        }
        self.ticker = None;
        self.play_when_ready = false;
        let Some(project) = self.project(cx) else {
            return;
        };
        let image = self
            .session
            .update(cx, |s, cx| s.image(project, file, &item.media_type, cx));
        let Some(image) = image else {
            let failed = self.session.read(cx).preview_failed(file);
            self.motion = Some((
                file,
                if failed {
                    Motion::Native("its bytes could not be read".into())
                } else {
                    Motion::Loading
                },
            ));
            return;
        };
        self.motion = Some((file, Motion::Loading));
        let bytes: Arc<Vec<u8>> = Arc::new(image.bytes.clone());
        let shared = bytes.clone();
        let task = cx.background_executor().spawn(async move {
            let delays = animation::delays(&shared)?;
            let (_, shown) = animation::show(&shared, None, 0)?;
            Ok::<_, String>((delays, shown))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.motion.as_ref().is_some_and(|(f, _)| *f == file) {
                    this.motion = Some((
                        file,
                        match result {
                            Ok((delays, shown)) => Motion::Ready(Animation {
                                bytes,
                                delays,
                                at: 0,
                                shown,
                                reel: None,
                                playing: false,
                            }),
                            Err(why) => Motion::Native(why),
                        },
                    ));
                    if std::mem::take(&mut this.play_when_ready) {
                        this.play(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts reading a video on show and playing it through ffmpeg, when the machine has ffmpeg
    /// and the format is one it plays. Otherwise there is no state, and the video is shown by name.
    fn load_video(&mut self, item: &Item, cx: &mut Context<Self>) {
        let file = item.file;
        if self.video.as_ref().is_some_and(|(r, _)| r.file == file) {
            return;
        }
        self.stop();
        let Some(tool) = self.session.read(cx).video_tool().cloned() else {
            return;
        };
        if !video::playable(&item.media_type) {
            return;
        }
        let Some(project) = self.project(cx) else {
            return;
        };
        let client = self.session.read(cx).client().clone();
        let request = self.video_request(file);
        self.video = Some((request, Playing::Loading));
        let media_type = item.media_type.clone();
        cx.spawn(async move |this, cx| {
            let result = match client.read_file(project, file).await {
                Ok((_, bytes)) => {
                    cx.background_executor()
                        .spawn(async move { open_video(&tool, &bytes, &media_type) })
                        .await
                }
                Err(e) => Err(e.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                let Some(state) = request.state(&mut this.video) else {
                    return;
                };
                *state = match result {
                    Ok(video) => Playing::Ready(Box::new(video)),
                    Err(why) => Playing::Failed(why),
                };
                this.video_started(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn video_request(&mut self, file: FileId) -> VideoRequest {
        self.video_generation += 1;
        VideoRequest {
            file,
            generation: self.video_generation,
        }
    }

    fn video_started(&mut self, cx: &mut Context<Self>) {
        let play = std::mem::take(&mut self.play_when_ready);
        if self.video_ready() {
            if play {
                self.play(cx);
            } else {
                self.pull(cx);
            }
        }
    }

    fn animation(&self) -> Option<&Animation> {
        match self.motion.as_ref() {
            Some((_, Motion::Ready(a))) => Some(a),
            _ => None,
        }
    }

    fn animation_mut(&mut self) -> Option<&mut Animation> {
        match self.motion.as_mut() {
            Some((_, Motion::Ready(a))) => Some(a),
            _ => None,
        }
    }

    fn video_ready(&self) -> bool {
        matches!(self.video, Some((_, Playing::Ready(_))))
    }

    fn video_ref(&self) -> Option<&Video> {
        match self.video.as_ref() {
            Some((_, Playing::Ready(v))) => Some(v),
            _ => None,
        }
    }

    fn video_mut(&mut self) -> Option<&mut Video> {
        match self.video.as_mut() {
            Some((_, Playing::Ready(v))) => Some(v),
            _ => None,
        }
    }

    /// The GIF on show, decoded: which frame is on show from 1, how many there are, and whether it
    /// is playing. `None` for anything else, or while it is still decoding.
    pub fn frame_state(&self) -> Option<(usize, usize, bool)> {
        self.animation()
            .map(|a| (a.at + 1, a.delays.len(), a.playing))
    }

    /// The video on show: which frame is on show from 1 (0 before the first), how many there are
    /// (0 when the file does not say), and whether it is playing. `None` unless it is playing.
    pub fn video_state(&self) -> Option<(usize, usize, bool)> {
        self.video_ref().map(|v| {
            (
                v.shown.as_ref().map_or(0, |(i, _)| i + 1),
                v.clip.frames().unwrap_or(0),
                v.playing,
            )
        })
    }

    /// The temporary copy used by the decoder currently on show.
    #[doc(hidden)]
    pub fn video_path(&self) -> Option<&std::path::Path> {
        self.video_ref().map(|v| v.input.path())
    }

    fn playing(&self) -> bool {
        self.animation().is_some_and(|a| a.playing) || self.video_ref().is_some_and(|v| v.playing)
    }

    /// Whether the item on show is still being read, so a play asked for now waits for it.
    fn loading(&self) -> bool {
        matches!(self.motion, Some((_, Motion::Loading)))
            || matches!(self.video, Some((_, Playing::Loading)))
            || self.video_ref().is_some_and(|v| v.playback.is_none())
    }

    /// Plays the item on show from where it is. A timer moves a GIF on by each frame's delay, and
    /// a video's frames come from its playback.
    fn play(&mut self, cx: &mut Context<Self>) {
        if self.loading() {
            // Asked for before the frames are here: it starts when they are.
            self.play_when_ready = true;
            cx.notify();
            return;
        }
        if self.video_ready() {
            return self.play_video(cx);
        }
        let Some(anim) = self.animation_mut() else {
            return;
        };
        if anim.playing {
            return;
        }
        anim.playing = true;
        self.ticker = Some(cx.spawn(async move |this, cx| {
            while let Some(delay) = this.update(cx, |this, _| this.frame_delay()).ok().flatten() {
                cx.background_executor().timer(delay).await;
                if this.update(cx, |this, cx| this.advance(cx)).is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// How long the frame on show stays, while the GIF plays.
    fn frame_delay(&self) -> Option<Duration> {
        self.animation()
            .filter(|a| a.playing)
            .map(|a| a.delays[a.at])
    }

    /// Moves a playing GIF to its next frame, back to the first after the last.
    fn advance(&mut self, cx: &mut Context<Self>) {
        let result = match self.animation_mut().filter(|a| a.playing) {
            Some(anim) => {
                let target = (anim.at + 1) % anim.delays.len();
                anim.goto(target)
            }
            None => return,
        };
        if let Err(why) = result {
            self.fail(why);
        }
        cx.notify();
    }

    /// The GIF cannot be decoded any further: it is shown as GPUI shows it, and stops.
    fn fail(&mut self, why: String) {
        self.ticker = None;
        if let Some((file, _)) = self.motion.take() {
            self.motion = Some((file, Motion::Native(why)));
        }
    }

    /// Plays the video on show from its frame on show, a frame each time its rate says. At its end
    /// it stops, and a play after that starts it again from the first frame.
    fn play_video(&mut self, cx: &mut Context<Self>) {
        let Some((request, Playing::Ready(video))) = self.video.as_mut() else {
            return;
        };
        if video.playing {
            return;
        }
        if video.ended {
            self.play_when_ready = true;
            return self.seek_video(0, cx);
        }
        let request = *request;
        video.playing = true;
        let frame = Duration::from_secs_f64(1.0 / video.clip.frame_fps());
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(frame).await;
                let step = this
                    .update(cx, |this, cx| {
                        if matches!(request.state(&mut this.video), Some(Playing::Ready(v)) if v.playing) {
                            this.take_frame(request, cx)
                        } else {
                            Pulled::Gone
                        }
                    })
                    .unwrap_or(Pulled::Gone);
                if matches!(step, Pulled::Gone | Pulled::Ended) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn pause(&mut self, cx: &mut Context<Self>) {
        self.ticker = None;
        self.play_when_ready = false;
        if let Some(anim) = self.animation_mut() {
            anim.playing = false;
        }
        if let Some(video) = self.video_mut() {
            video.playing = false;
        }
        cx.notify();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.playing() || self.play_when_ready {
            self.pause(cx);
        } else {
            self.play(cx);
        }
    }

    /// Steps a GIF or a video one frame back or forward. It pauses first, and stops at either end.
    fn frame(&mut self, by: isize, cx: &mut Context<Self>) {
        self.pause(cx);
        if self.video_ready() {
            return self.frame_video(by, cx);
        }
        let result = match self.animation_mut() {
            Some(anim) => {
                let last = anim.delays.len() as isize - 1;
                let target = (anim.at as isize + by).clamp(0, last) as usize;
                if target == anim.at {
                    return;
                }
                anim.goto(target)
            }
            None => return,
        };
        if let Err(why) = result {
            self.fail(why);
        }
        cx.notify();
    }

    /// Shows the video's next frame, or restarts it one frame back.
    fn frame_video(&mut self, by: isize, cx: &mut Context<Self>) {
        // A restart in flight has the next frame still to come: a step waits for it.
        if self.video_ref().is_some_and(|v| v.playback.is_none()) {
            return;
        }
        let shown = self
            .video_ref()
            .and_then(|v| v.shown.as_ref().map(|(i, _)| *i))
            .unwrap_or(0);
        if by > 0 {
            self.pull(cx);
        } else if shown > 0 {
            self.seek_video(shown - 1, cx);
        }
    }

    /// Takes the video's next frame if its playback has one ready, without waiting.
    fn take_frame(&mut self, request: VideoRequest, cx: &mut Context<Self>) -> Pulled {
        let Some(Playing::Ready(video)) = request.state(&mut self.video) else {
            return Pulled::Gone;
        };
        let Some(playback) = video.playback.as_mut() else {
            return Pulled::Waiting;
        };
        let pulled = match playback.take() {
            Take::Frame(image) => {
                video.shown = Some((video.next, image));
                video.next += 1;
                Pulled::Shown
            }
            Take::Waiting => Pulled::Waiting,
            Take::Ended => {
                if video.shown.is_none() {
                    self.video = Some((request, Playing::Failed("ffmpeg gave no picture".into())));
                } else {
                    video.ended = true;
                    video.playing = false;
                }
                Pulled::Ended
            }
        };
        cx.notify();
        pulled
    }

    /// Shows the video's next frame, waiting a little for the decoder when it is behind.
    fn pull(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.video.as_ref().map(|(request, _)| *request) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            for _ in 0..PULL_TRIES {
                let step = this
                    .update(cx, |this, cx| this.take_frame(request, cx))
                    .unwrap_or(Pulled::Gone);
                if step != Pulled::Waiting {
                    break;
                }
                cx.background_executor().timer(PULL_WAIT).await;
            }
        })
        .detach();
    }

    /// Starts the video's playback again from frame `target`. The old one stops first.
    fn seek_video(&mut self, target: usize, cx: &mut Context<Self>) {
        self.ticker = None;
        let Some((active, Playing::Ready(video))) = self.video.as_mut() else {
            return;
        };
        self.video_generation += 1;
        active.generation = self.video_generation;
        let request = *active;
        video.playing = false;
        video.ended = false;
        video.next = target;
        let old = video.playback.take();
        let (tool, input, clip) = (video.tool.clone(), video.input.clone(), video.clip.clone());
        // Stopping a process waits for it, so the old playback is let go off the window's thread.
        cx.spawn(async move |this, cx| {
            let started = cx
                .background_executor()
                .spawn(async move {
                    drop(old);
                    Playback::start(&tool, input, &clip, target)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(Playing::Ready(video)) = request.state(&mut this.video) else {
                    return;
                };
                match started {
                    Ok(playback) => video.playback = Some(playback),
                    Err(why) => this.video = Some((request, Playing::Failed(why))),
                }
                this.video_started(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| s.close_viewer(cx));
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| s.step_viewer(by, cx));
    }

    /// Writes the file on show into a folder the builder picks, then reveals it there.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.current(cx) else {
            return;
        };
        let Some(project) = self.project(cx) else {
            return;
        };
        let client = self.session.read(cx).client().clone();
        let picked = platform::choose_folder(cx, "Save the file to");
        cx.spawn(async move |this, cx| {
            let folder = match picked.await {
                Ok(Some(folder)) => folder,
                Ok(None) => return,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.saved = Some(format!("Could not choose a folder: {e}"));
                        cx.notify();
                    });
                    return;
                }
            };
            let result = async {
                let (_, bytes) = client
                    .read_file(project, item.file)
                    .await
                    .map_err(|e| e.to_string())?;
                let path = folder.join(name_of(&item));
                std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
                Ok::<_, String>(path)
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(path) => {
                        cx.reveal_path(&path);
                        this.saved = Some(format!("Saved to {}", path.display()));
                    }
                    Err(e) => this.saved = Some(format!("Could not save it: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Writes the file on show into a temporary folder and opens it with the system's own app.
    fn open(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.current(cx) else {
            return;
        };
        let Some(project) = self.project(cx) else {
            return;
        };
        let client = self.session.read(cx).client().clone();
        cx.spawn(async move |this, cx| {
            let result = async {
                let (_, bytes) = client
                    .read_file(project, item.file)
                    .await
                    .map_err(|e| e.to_string())?;
                let dir = std::env::temp_dir().join("x100-viewer");
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let path = dir.join(format!(
                    "{}-{}",
                    item.file,
                    name_of(&item).to_string_lossy()
                ));
                std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
                Ok::<_, String>(path)
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(path) => {
                        cx.open_with_system(&path);
                        this.saved = Some(format!("Opened {}", path.display()));
                    }
                    Err(e) => this.saved = Some(format!("Could not open it: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn text_body(&self, file: FileId) -> AnyElement {
        match &self.text {
            Some((f, Text::Ready(s))) if *f == file => div()
                .id("viewer-text")
                .debug_selector(|| "viewer-text".into())
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(12.))
                .rounded(px(8.))
                .bg(theme::bg())
                .font_family(theme::MONO)
                .text_size(px(theme::SMALL))
                .text_color(theme::body())
                .child(select::text(s.clone()))
                .into_any_element(),
            Some((f, Text::Failed(why))) if *f == file => div()
                .text_size(px(theme::SMALL))
                .text_color(theme::error())
                .child(select::text(format!("Could not read it: {why}")))
                .into_any_element(),
            _ => loading("Reading it\u{2026}"),
        }
    }

    /// A GIF decoded: its current frame at full size, drawn with no animation of its own.
    fn frame_body(&self, anim: &Animation, max_w: gpui::Pixels, max_h: gpui::Pixels) -> AnyElement {
        let (w, h) = fitted(&anim.shown, max_w, max_h);
        div()
            .debug_selector(|| "viewer-frame-image".into())
            .w_full()
            .h(max_h)
            .flex()
            .items_center()
            .justify_center()
            .child(img(anim.shown.clone()).w(w).h(h))
            .into_any_element()
    }

    fn gif_body(
        &self,
        item: &Item,
        max_w: gpui::Pixels,
        max_h: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match &self.motion {
            Some((f, Motion::Ready(anim))) if *f == item.file => {
                self.frame_body(anim, max_w, max_h)
            }
            Some((f, Motion::Native(why))) if *f == item.file => {
                let Some(project) = self.project(cx) else {
                    return loading("Reading it\u{2026}");
                };
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .child(files::recording(
                        &self.session,
                        project,
                        item.file,
                        &item.media_type,
                        max_h,
                        cx,
                    ))
                    .child(
                        div()
                            .debug_selector(|| "viewer-native".into())
                            .text_size(px(theme::TINY))
                            .text_color(theme::dim())
                            .child(select::text(format!(
                                "It plays on its own here: {why}, so it has no play or frame controls."
                            ))),
                    )
                    .into_any_element()
            }
            _ => loading("Reading it\u{2026}"),
        }
    }

    /// A video: its frame on show when it plays, or why it cannot play here, with Save and Open.
    fn video_body(
        &self,
        item: &Item,
        max_w: gpui::Pixels,
        max_h: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !video::playable(&item.media_type) {
            return by_name(
                item,
                "This format has no player here. Save it, or open it in its own app.",
            );
        }
        match self.video.as_ref() {
            Some((request, Playing::Ready(video))) if request.file == item.file => {
                match &video.shown {
                    Some((_, image)) => {
                        let (w, h) = fitted(image, max_w, max_h);
                        div()
                            .debug_selector(|| "viewer-video-frame".into())
                            .w_full()
                            .h(max_h)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(img(image.clone()).w(w).h(h))
                            .into_any_element()
                    }
                    None => loading("Reading it\u{2026}"),
                }
            }
            Some((request, Playing::Failed(why))) if request.file == item.file => by_name(
                item,
                &format!("Could not play it: {why}. Save it, or open it in its own app."),
            ),
            Some((request, Playing::Loading)) if request.file == item.file => {
                loading("Reading it\u{2026}")
            }
            _ if self.session.read(cx).video_tool().is_none() => by_name(
                item,
                "Playing a video needs ffmpeg, which is not installed on this machine. Save it, or open it in its own app.",
            ),
            _ => loading("Reading it\u{2026}"),
        }
    }

    /// Play, Pause and the frame steps, with where the GIF or video is. Only while one is decoded.
    fn frame_controls(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, of, playing) = if let Some(anim) = self.animation() {
            (anim.at + 1, Some(anim.delays.len()), anim.playing)
        } else {
            let video = self.video_ref()?;
            let (at, _) = video.shown.as_ref()?;
            (*at + 1, video.clip.frames(), video.playing)
        };
        let label = match of {
            Some(of) => format!("Frame {at} of {of}"),
            None => format!("Frame {at}"),
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    widgets::button("viewer-play", if playing { "Pause" } else { "Play" })
                        .debug_selector(|| "viewer-play".into())
                        .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
                )
                .child(
                    widgets::button("viewer-frame-back", "\u{25c0} Frame")
                        .debug_selector(|| "viewer-frame-back".into())
                        .on_click(cx.listener(|this, _, _, cx| this.frame(-1, cx))),
                )
                .child(
                    widgets::button("viewer-frame-next", "Frame \u{25b6}")
                        .debug_selector(|| "viewer-frame-next".into())
                        .on_click(cx.listener(|this, _, _, cx| this.frame(1, cx))),
                )
                .child(
                    div()
                        .debug_selector(|| "viewer-frame".into())
                        .text_size(px(theme::TINY))
                        .text_color(theme::dim())
                        .child(label),
                )
                .into_any_element(),
        )
    }
}

/// The size a frame is drawn at: as large as fits the box, keeping its shape, and no more than
/// twice its own size, so a small video is not blown up past what it holds.
fn fitted(
    image: &RenderImage,
    max_w: gpui::Pixels,
    max_h: gpui::Pixels,
) -> (gpui::Pixels, gpui::Pixels) {
    let size = image.size(0);
    let (w, h) = (size.width.0 as f32, size.height.0 as f32);
    let scale = (f32::from(max_w) / w).min(f32::from(max_h) / h).min(2.0);
    (px(w * scale), px(h * scale))
}

/// A file's name as it is saved or opened: its own name, or its id where it has none.
fn name_of(item: &Item) -> std::ffi::OsString {
    std::path::Path::new(&item.name)
        .file_name()
        .map(|n| n.to_owned())
        .unwrap_or_else(|| item.file.to_string().into())
}

/// Writes a video's bytes into the temporary folder, reads its shape, and starts it at its first
/// frame. Runs off the window's thread: it reads a file and starts a process.
fn open_video(tool: &video::Tool, bytes: &[u8], media_type: &str) -> Result<Video, String> {
    let input = video::Input::write(bytes, media_type)?;
    let clip = video::probe(tool, &input)?;
    let playback = Playback::start(tool, input.clone(), &clip, 0)?;
    Ok(Video {
        tool: tool.clone(),
        clip,
        input,
        playback: Some(playback),
        next: 0,
        shown: None,
        playing: false,
        ended: false,
    })
}

/// A file shown by name, with why it has no picture here.
fn by_name(item: &Item, why: &str) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.))
        .text_size(px(theme::SMALL))
        .text_color(theme::muted())
        .child(select::text(item.name.clone()))
        .child(
            div()
                .text_size(px(theme::TINY))
                .text_color(theme::dim())
                .child(select::text(why.to_owned())),
        )
        .into_any_element()
}

fn loading(text: &str) -> AnyElement {
    div()
        .text_size(px(theme::SMALL))
        .text_color(theme::dim())
        .child(text.to_owned())
        .into_any_element()
}

impl Render for FullScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(item) = self.current(cx) else {
            return div().into_any_element();
        };
        let (at, of) = self
            .session
            .read(cx)
            .viewing()
            .map(|v| v.position())
            .unwrap_or((1, 1));
        let height = window.viewport_size().height * 0.7;
        let max_w = window.viewport_size().width * 0.9;
        let body = match item.kind {
            Kind::Image => match self.project(cx) {
                Some(p) => {
                    files::recording(&self.session, p, item.file, &item.media_type, height, cx)
                }
                None => div().into_any_element(),
            },
            Kind::Gif => self.gif_body(&item, max_w, height, cx),
            Kind::Video => self.video_body(&item, max_w, height, cx),
            Kind::Text => self.text_body(item.file),
            Kind::Other => by_name(
                &item,
                &format!(
                    "{} has no preview here. Save it, or open it in its own app.",
                    item.media_type
                ),
            ),
        };
        let caption = item.caption();
        let saved = self.saved.clone();
        let controls = self.frame_controls(cx);

        div()
            .id("viewer")
            .debug_selector(|| "viewer".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(
                |this, e: &KeyDownEvent, _, cx| match e.keystroke.key.as_str() {
                    "escape" => this.close(cx),
                    "left" | "up" => this.step(-1, cx),
                    "right" | "down" => this.step(1, cx),
                    "space" => this.toggle(cx),
                    "," => this.frame(-1, cx),
                    "." => this.frame(1, cx),
                    _ => {}
                },
            ))
            // A click on the dark backdrop closes; a click inside the panel does not reach it.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x000000d9))
            .child(
                div()
                    .debug_selector(|| "viewer-panel".into())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .w(relative(0.94))
                    .h(relative(0.92))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(14.))
                    .rounded(px(12.))
                    .bg(theme::raised())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(theme::TEXT))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .child(select::text(caption)),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "viewer-position".into())
                                    .flex_none()
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::dim())
                                    .child(format!("{at} of {of}")),
                            )
                            .child(
                                widgets::clickable("viewer-close")
                                    .debug_selector(|| "viewer-close".into())
                                    .flex_none()
                                    .size(px(28.))
                                    .rounded(px(7.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT))
                                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                                    .child("\u{00d7}"),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(body),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .children(controls)
                            .child(
                                widgets::button("viewer-previous", "Previous")
                                    .debug_selector(|| "viewer-previous".into())
                                    .on_click(cx.listener(|this, _, _, cx| this.step(-1, cx))),
                            )
                            .child(
                                widgets::button("viewer-next", "Next")
                                    .debug_selector(|| "viewer-next".into())
                                    .on_click(cx.listener(|this, _, _, cx| this.step(1, cx))),
                            )
                            .child(
                                widgets::button("viewer-save", "Save\u{2026}")
                                    .debug_selector(|| "viewer-save".into())
                                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                            )
                            .child(
                                widgets::button("viewer-open", "Open")
                                    .debug_selector(|| "viewer-open".into())
                                    .on_click(cx.listener(|this, _, _, cx| this.open(cx))),
                            )
                            .children(saved.map(|s| {
                                div()
                                    .min_w_0()
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::muted())
                                    .child(select::text(s))
                            })),
                    ),
            )
            .into_any_element()
    }
}

/// The viewer's entity, made by the window when the session has something open.
pub type View = Entity<FullScreen>;

#[cfg(test)]
mod video_requests {
    use super::*;

    #[test]
    fn late_load_and_seek_results_cannot_change_the_current_video() {
        let file = FileId::from_u128(1);
        let opened = VideoRequest {
            file,
            generation: 1,
        };
        let seek = VideoRequest {
            file,
            generation: 2,
        };
        let newer_seek = VideoRequest {
            file,
            generation: 3,
        };
        let reopened = VideoRequest {
            file,
            generation: 5,
        };
        let other_file = VideoRequest {
            file: FileId::from_u128(2),
            generation: 4,
        };
        for (late, active) in [
            (opened, seek),
            (seek, newer_seek),
            (seek, other_file),
            (opened, reopened),
            (seek, reopened),
            (
                VideoRequest {
                    file: other_file.file,
                    generation: 5,
                },
                reopened,
            ),
        ] {
            let mut slot = Some((active, Playing::Loading));
            // Both callbacks obtain their mutable slot here before installing any result.
            if let Some(state) = late.state(&mut slot) {
                *state = Playing::Failed("late error".into());
            }
            assert!(
                matches!(active.state(&mut slot), Some(Playing::Loading)),
                "{late:?} replaced {active:?}"
            );
        }
        assert!(
            seek.state(&mut None).is_none(),
            "closed viewer still accepts a seek"
        );
    }
}
