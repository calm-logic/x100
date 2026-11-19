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
//! [`session`] is the one connection, shared by all of them. [`other_build`] is what shows instead
//! when the daemon is another build.

pub mod budget;
pub mod chat;
pub mod face;
pub mod files;
pub mod glass;
pub mod held;
pub mod infra;
pub mod input;
pub mod log;
pub mod markdown;
pub mod needs;
pub mod notice;
pub mod other_build;
pub mod platform;
pub mod preview;
pub mod reflection;
pub mod review;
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
pub mod widgets;
pub use x100_client::words;

use gpui::{
    App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowHandle, WindowOptions, px, size,
};
use x100_client::Client;

use crate::session::Session;
use crate::shell::Shell;

/// What the app sets up once, before any window.
pub fn init(cx: &mut App) {
    input::bind_keys(cx);
    cx.set_global(platform::FileDialog::here());
    if let Some(helper) = preview::PageHelper::here() {
        cx.set_global(helper);
    }
}

/// Opens the main window on a connected client, notifying the desktop of what needs the builder.
pub fn open_window(cx: &mut App, client: Client) -> gpui::Result<WindowHandle<Shell>> {
    open_window_with(cx, client, session::desktop())
}

/// Opens the main window with `notifier` in place of the desktop's notifications, as tests do so
/// that nothing reaches the machine's own desktop.
pub fn open_window_with(
    cx: &mut App,
    client: Client,
    notifier: session::Notifier,
) -> gpui::Result<WindowHandle<Shell>> {
    let bounds = Bounds::centered(None, size(px(1400.), px(900.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("x100".into()),
                ..Default::default()
            }),
            app_id: Some("x100".into()),
            window_min_size: Some(size(px(900.), px(560.))),
            ..Default::default()
        },
        |_, cx| {
            let session = cx.new(|cx| Session::with_notifier(client, notifier, cx));
            cx.new(|cx| Shell::new(session, cx))
        },
    )
}
