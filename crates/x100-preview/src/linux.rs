//! Linux preview helper: one WebKitGTK view in a process of its own, inside the app's X11 window.

use std::io::BufRead;
use std::rc::Rc;

use gtk::prelude::*;
use webkit2gtk::{WebView, WebViewExt};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, InputFocus};
use x100_preview::{Command, Event, Page, Rect};

fn emit(event: &Event) {
    if let Ok(line) = serde_json::to_string(event) {
        println!("{line}");
    }
}

fn page_of(view: &WebView) -> Event {
    Event::Page(Page {
        url: view.uri().map(|u| u.to_string()).unwrap_or_default(),
        can_go_back: view.can_go_back(),
        loading: view.is_loading(),
    })
}

pub fn run(parent: u64) -> Result<(), String> {
    if let Err(e) = gtk::init() {
        return Err(format!("GTK could not start: {e}"));
    }
    let display = gdk::Display::default().ok_or("no display")?;
    let x11_display = display
        .downcast::<gdkx11::X11Display>()
        .map_err(|_| "the preview needs X11")?;

    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_decorated(false);
    let view = WebView::new();
    window.add(&view);
    window.realize();
    let own = window.window().ok_or("the window was not realized")?;
    let app: gdk::Window =
        gdkx11::X11Window::foreign_new_for_display(&x11_display, parent as _).upcast();
    own.reparent(&app, 0, 0);
    let own_id = own
        .downcast_ref::<gdkx11::X11Window>()
        .ok_or("not an X11 window")?
        .xid() as u32;

    view.connect_load_changed(|view, _| emit(&page_of(view)));
    view.connect_uri_notify(|view| emit(&page_of(view)));

    // The window manager gives keyboard focus to the app's own window, and X sends keys to a
    // window under the pointer only while the pointer is inside the focused window. A click on the
    // page takes focus so typing works wherever the pointer goes; `Blur` hands it back.
    let (x, _) = x11rb::connect(None).map_err(|e| format!("X11: {e}"))?;
    let x = Rc::new(x);
    let focus = {
        let x = x.clone();
        move |target: u32| {
            let _ = x.set_input_focus(InputFocus::PARENT, target, x11rb::CURRENT_TIME);
            let _ = x.flush();
        }
    };
    view.connect_button_press_event({
        let focus = focus.clone();
        move |_, _| {
            focus(own_id);
            emit(&Event::Focused);
            glib::Propagation::Proceed
        }
    });

    let (tx, rx) = async_channel::unbounded::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send_blocking(line).is_err() {
                return;
            }
        }
    });

    let scale = window.scale_factor().max(1);
    glib::MainContext::default().spawn_local(async move {
        let mut shown = false;
        while let Ok(line) = rx.recv().await {
            let command = match serde_json::from_str::<Command>(&line) {
                Ok(command) => command,
                Err(e) => {
                    eprintln!("x100-preview: not a command: {line:?}: {e}");
                    continue;
                }
            };
            match command {
                Command::Load { url } => view.load_uri(&url),
                Command::Place(Rect {
                    x,
                    y,
                    width,
                    height,
                }) => {
                    // GDK places windows in its own units, which are device pixels over its scale.
                    let (w, h) = (
                        (width as i32 / scale).max(1),
                        (height as i32 / scale).max(1),
                    );
                    window.resize(w, h);
                    own.move_resize(x / scale, y / scale, w, h);
                    if !shown {
                        window.show_all();
                        shown = true;
                    }
                }
                Command::Hide => {
                    window.hide();
                    shown = false;
                }
                Command::Blur => focus(parent as u32),
                Command::Back => view.go_back(),
                Command::Reload => view.reload(),
            }
        }
        gtk::main_quit();
    });

    gtk::main();
    Ok(())
}
