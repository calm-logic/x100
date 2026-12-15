use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};

use gpui::{App, Global, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tokio::sync::{OwnedSemaphorePermit, mpsc::UnboundedSender};
use x100_preview::{Command, Event, Helper, Pages};

pub(super) fn run(
    program: PathBuf,
    parent: u64,
    pages: Pages,
    slot: OwnedSemaphorePermit,
    events: UnboundedSender<Option<Event>>,
) -> std::io::Result<Sender<Command>> {
    let (send, commands) = mpsc::channel();
    std::thread::Builder::new()
        .name("x100-preview commands".into())
        .spawn(move || {
            let _slot = slot;
            let heard = events.clone();
            let mut helper = match Helper::start(&program, parent, pages, move |event| {
                let _ = heard.send(event);
            }) {
                Ok(helper) => helper,
                Err(e) => {
                    log::warn!(
                        "the preview helper {} did not start: {e}",
                        program.display()
                    );
                    let _ = events.send(None);
                    return;
                }
            };
            for command in commands {
                if let Err(e) = helper.send(&command) {
                    log::warn!("the preview helper did not take {command:?}: {e}");
                    let _ = events.send(None);
                    break;
                }
            }
        })?;
    Ok(send)
}

pub struct PageHelper {
    pub program: PathBuf,
    pub window: Option<u64>,
}

impl Global for PageHelper {}

impl PageHelper {
    pub fn here() -> Option<Self> {
        let program = match std::env::var_os("X100_PREVIEW_HELPER") {
            Some(path) => PathBuf::from(path),
            None => {
                let name = format!("x100-preview{}", std::env::consts::EXE_SUFFIX);
                std::env::current_exe().ok()?.parent()?.join(name)
            }
        };
        program.is_file().then_some(Self {
            program,
            window: None,
        })
    }
}

const NOT_EMBEDDABLE: &str =
    "x100 can show a web page inside the app on Windows and on Linux under X11.";
const NO_HELPER: &str =
    "To show web pages inside the app, install the preview helper, x100-preview, beside it.";

pub fn embedder(window: &Window, cx: &App) -> Result<(PathBuf, u64), &'static str> {
    let helper = cx.try_global::<PageHelper>();
    let id = helper
        .and_then(|h| h.window)
        .or_else(|| native_window(window))
        .ok_or(NOT_EMBEDDABLE)?;
    let helper = helper.ok_or(NO_HELPER)?;
    Ok((helper.program.clone(), id))
}

fn native_window(window: &Window) -> Option<u64> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(h) => Some(h.window.get().into()),
        #[allow(clippy::useless_conversion)]
        RawWindowHandle::Xlib(h) => Some(h.window.into()),
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as usize as u64),
        _ => None,
    }
}
