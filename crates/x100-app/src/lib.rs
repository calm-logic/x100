//! The desktop interface, in GPUI, on `x100-client`.
//!
//! The app draws and takes input, and nothing else: everything shown is read from the client's
//! folded state, and every action is a protocol request. Each area is a view over a slice of that
//! state in a module of its own:
//!
//! - [`shell`]: the window's root and its three areas.
//! - [`sidebar`]: the projects, and starting a new one.
//! - [`chat`]: the start of a new project and its first message, then the chat with the CEO and
//!   attachments.
//! - [`tabs`]: the main panel's tab bar and dots, and where each tab's view is made.
//! - [`team`]: the Team tab, its rows, the drivers list and an agent's view.
//! - One module per other tab: [`specs`], [`tasks`], [`files`], [`budget`], [`log`], [`preview`],
//!   [`infra`] and [`settings`]; [`held`] for actions waiting for the builder, and [`reflection`]
//!   for an agent's memories, skills and trials. [`notice`] is what a control says beside itself.
//! - [`term`]: the terminal an agent's live output is drawn in.
//!
//! [`face`] draws every agent's face and [`glass`] the primary button and toggles.
//!
//! [`session`] is the one connection, shared by all of them. [`other_build`] is what the window
//! says when the daemon is another build. [`loading`] is the opening: the liquid ball that spreads
//! into the window.

pub mod budget;
pub mod chat;
pub mod face;
pub mod files;
pub mod glass;
pub mod held;
pub mod infra;
pub mod input;
pub mod loading;
pub mod log;
pub mod markdown;
pub mod needs;
pub mod notice;
pub mod other_build;
pub mod platform;
pub mod preview;
pub mod reflection;
pub mod refs;
pub mod review;
pub mod select;
pub mod session;
pub mod settings;
pub mod shell;
pub mod sidebar;
pub mod specs;
pub mod tabs;
pub mod tasks;
pub mod team;
pub mod term;
pub mod theme;
pub mod thread;
pub mod viewer;
pub mod widgets;
pub mod zoom;
pub use x100_client::words;

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, AppContext, Bounds, Pixels, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions, px, size,
};
use x100_client::{Client, ClientError};

use crate::session::Session;
use crate::shell::Shell;

/// What the app sets up once, before any window.
pub fn init(cx: &mut App) {
    // Inter is bundled so the app reads the same on every platform, whatever fonts it has.
    let fonts = [
        &include_bytes!("../assets/fonts/Inter-Regular.ttf")[..],
        include_bytes!("../assets/fonts/Inter-Medium.ttf"),
        include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
        include_bytes!("../assets/fonts/Inter-Bold.ttf"),
        include_bytes!("../assets/fonts/Inter-Italic.ttf"),
    ];
    if let Err(e) = cx
        .text_system()
        .add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).collect())
    {
        ::log::warn!("could not load the bundled Inter font: {e}");
    }
    zoom::install(cx);
    input::bind_keys(cx);
    cx.set_global(platform::FileDialog::here());
    if let Some(helper) = preview::PageHelper::here() {
        cx.set_global(helper);
    }
}

/// Opens the main window with `notifier` in place of the desktop's notifications, as tests do so
/// that nothing reaches the machine's own desktop.
pub fn open_window_with(
    cx: &mut App,
    client: Client,
    notifier: session::Notifier,
) -> gpui::Result<WindowHandle<Shell>> {
    cx.open_window(window_options(cx), |_, cx| {
        let session = cx.new(|cx| Session::with_notifier(client, notifier, cx));
        cx.new(|cx| Shell::new(session, cx))
    })
}

/// Opens the main window on a client that may still be connecting: the window shows at once and
/// its projects fill in when the daemon answers. If it never does, the window says why and
/// `failed` is set.
pub fn open_main(
    cx: &mut App,
    client: Client,
    ready: tokio::sync::oneshot::Receiver<Result<(), ClientError>>,
    notifier: session::Notifier,
    failed: Rc<Cell<bool>>,
) -> gpui::Result<WindowHandle<Shell>> {
    open_main_with(cx, window_options(cx), client, ready, notifier, failed)
}

fn open_main_with(
    cx: &mut App,
    options: WindowOptions,
    client: Client,
    ready: tokio::sync::oneshot::Receiver<Result<(), ClientError>>,
    notifier: session::Notifier,
    failed: Rc<Cell<bool>>,
) -> gpui::Result<WindowHandle<Shell>> {
    cx.open_window(options, |_, cx| {
        let session = cx.new(|cx| Session::connecting(client, ready, notifier, failed, cx));
        cx.new(|cx| Shell::new(session, cx))
    })
}

/// Starts the app: the liquid ball on a window of its own, spreading to the window's size, then
/// the main window under it as it fades. With `reduce_motion`, the main window opens at once.
/// Neither waits for the daemon.
pub fn start(
    cx: &mut App,
    client: Client,
    ready: tokio::sync::oneshot::Receiver<Result<(), ClientError>>,
    failed: Rc<Cell<bool>>,
    reduce_motion: bool,
) -> gpui::Result<()> {
    let splash_window: Rc<Cell<Option<gpui::AnyWindowHandle>>> = Rc::default();
    let opening = splash_window.clone();
    let main = move |cx: &mut App, revealed: Option<loading::Revealed>| {
        // On Windows the window is shown only once Windows' animation of it appearing is off,
        // so it is there at once, under the opening's.
        let options = WindowOptions {
            show: !cfg!(windows),
            ..window_options(cx)
        };
        let opened = open_main_with(
            cx,
            options,
            client,
            ready,
            session::desktop(),
            failed.clone(),
        );
        let handle = match opened {
            Ok(handle) => handle,
            Err(e) => {
                eprintln!("x100-app: could not open a window: {e:#}");
                failed.set(true);
                cx.quit();
                return;
            }
        };
        platform::startup("the main window opened");
        let _ = handle.update(cx, |_, window, _| {
            platform::window_transitions(window, false);
            window.activate_window();
            let shown: Shown = Box::new(move |window, cx| {
                platform::startup("the main window shown");
                platform::window_transitions(window, true);
                if let (Some(splash), Some(inside)) =
                    (opening.get(), platform::inside_on_screen(window))
                {
                    let _ = splash.update(cx, |_, splash, _| platform::fit_inside(splash, inside));
                }
                if let Some(revealed) = revealed {
                    revealed(cx);
                }
            });
            when_shown(window, std::time::Instant::now(), shown);
        });
    };
    if reduce_motion {
        main(cx, None);
        return Ok(());
    }
    let splash = cx.open_window(platform::splash_options(main_bounds(cx)), move |_, cx| {
        cx.new(|_| loading::Splash::new(move |revealed, cx| main(cx, Some(revealed))))
    })?;
    splash_window.set(Some(splash.into()));
    platform::startup("the ball's window opened");
    splash.update(cx, |_, window, _| platform::show_frameless(window))?;
    Ok(())
}

type Shown = Box<dyn FnOnce(&mut Window, &mut App)>;

/// Calls `shown` once `window` has the focus and has drawn a frame since: the nearest sign GPUI
/// gives that the desktop shows it. Under WSLg a window's first frame comes long before Windows
/// puts it on the screen. After a second it gives up waiting and calls `shown` anyway.
fn when_shown(window: &mut Window, since: std::time::Instant, shown: Shown) {
    let active = window.is_window_active();
    window.on_next_frame(move |window, cx| {
        if active || since.elapsed() > std::time::Duration::from_secs(1) {
            shown(window, cx);
        } else {
            window.refresh();
            when_shown(window, since, shown);
        }
    });
}

fn main_bounds(cx: &App) -> Bounds<Pixels> {
    Bounds::centered(None, size(px(1400.), px(900.)), cx)
}

fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(main_bounds(cx))),
        titlebar: Some(TitlebarOptions {
            title: Some("x100".into()),
            ..Default::default()
        }),
        app_id: Some("x100".into()),
        window_min_size: Some(size(px(900.), px(560.))),
        ..Default::default()
    }
}
