pub mod acknowledgement;
pub mod agents;
pub mod budget;
pub mod chat;
pub(crate) mod diff;
pub mod dock;
pub mod files;
pub mod found;
pub mod git;
pub mod glass;
pub mod infra;
pub mod input;
pub mod lightbox;
pub(crate) mod listbox;
pub mod loading;
pub mod log;
pub mod markdown;
pub mod notice;
pub mod other_build;
pub mod platform;
pub mod preview;
pub mod refs;
pub mod review;
pub mod select;
pub mod session;
pub mod settings;
pub mod shell;
pub mod sidebar;
pub mod specs;
pub mod status;
pub mod tabs;
pub mod tasks;
pub mod term;
pub mod theme;
pub mod thread;
pub mod viewer;
pub mod web;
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

pub fn init(cx: &mut App) {
    let fonts = [
        &include_bytes!("../assets/fonts/Geist-Regular.ttf")[..],
        include_bytes!("../assets/fonts/Geist-Medium.ttf"),
        include_bytes!("../assets/fonts/Geist-SemiBold.ttf"),
        include_bytes!("../assets/fonts/Geist-Bold.ttf"),
        include_bytes!("../assets/fonts/Geist-Italic.ttf"),
        include_bytes!("../assets/fonts/Geist-BoldItalic.ttf"),
        include_bytes!("../assets/fonts/GeistMono-Regular.ttf"),
        include_bytes!("../assets/fonts/GeistMono-Bold.ttf"),
        include_bytes!("../assets/fonts/GeistMono-Italic.ttf"),
        include_bytes!("../assets/fonts/GeistMono-BoldItalic.ttf"),
    ];
    if let Err(e) = cx
        .text_system()
        .add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).collect())
    {
        ::log::warn!("could not load the bundled fonts: {e}");
    }
    input::bind_keys(cx);
    zoom::init(cx);
    cx.set_global(platform::FileDialog::here());
    if let Some(helper) = web::PageHelper::here() {
        cx.set_global(helper);
    }
}

pub fn open_window_with(
    cx: &mut App,
    client: Client,
    notifier: session::Notifier,
) -> gpui::Result<WindowHandle<Shell>> {
    cx.open_window(window_options(cx), |window, cx| {
        zoom::apply(window);
        let session = cx.new(|cx| Session::with_notifier(client, notifier, cx));
        cx.new(|cx| Shell::new(session, cx))
    })
}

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
    cx.open_window(options, |window, cx| {
        zoom::apply(window);
        let session = cx.new(|cx| Session::connecting(client, ready, notifier, failed, cx));
        cx.new(|cx| Shell::new(session, cx))
    })
}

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
