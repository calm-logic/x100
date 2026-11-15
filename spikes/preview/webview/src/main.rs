//! The web view helper. Owns one WebKitGTK view in its own process and puts it where the app says.
//!
//! Arguments: the app window's X11 id, the URL, and the mode:
//! - `reparent`: the GTK window becomes a child of the app's window, so the X server moves, clips
//!   and hides it with its parent. Geometry is in the parent's pixels.
//! - `override`: an override-redirect toplevel kept over the panel in root coordinates.
//!
//! Lines on stdin: `show X Y W H`, `hide`, `blur`, `quit`. EOF also quits.

use std::{
    io::BufRead,
    time::{SystemTime, UNIX_EPOCH},
};

use gdk::prelude::*;
use gtk::prelude::*;
use webkit2gtk::{WebContextExt, WebView, WebViewExt};

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let parent_xid: u32 = args[1].parse().expect("parent xid");
    let url = args[2].clone();
    let mode = args[3].clone();
    let reparent = mode == "reparent";

    gtk::init().expect("gtk init");
    let window = gtk::Window::new(if reparent {
        gtk::WindowType::Toplevel
    } else {
        gtk::WindowType::Popup
    });
    window.set_decorated(false);
    window.set_default_size(400, 300);
    if std::env::var("PREVIEW_CACHE").as_deref() == Ok("viewer") {
        webkit2gtk::WebContext::default()
            .unwrap()
            .set_cache_model(webkit2gtk::CacheModel::DocumentViewer);
    }
    let webview = WebView::new();
    webview.load_uri(&url);
    window.add(&webview);
    webview.connect_load_changed(|_, ev| println!("HELPER {} load {ev:?}", now_ms()));
    window.connect_configure_event(|_, ev| {
        let (x, y) = ev.position();
        let (w, h) = ev.size();
        println!("HELPER {} configured {x} {y} {w} {h}", now_ms());
        false
    });
    window.realize();

    let display = gdk::Display::default().unwrap();
    let x11_display = display
        .clone()
        .downcast::<gdkx11::X11Display>()
        .expect("helper must run on X11");
    let parent: gdk::Window =
        gdkx11::X11Window::foreign_new_for_display(&x11_display, parent_xid as _).upcast();
    let own = window.window().unwrap();
    if reparent {
        own.reparent(&parent, 0, 0);
    }
    let own_xid = own.clone().downcast::<gdkx11::X11Window>().unwrap().xid() as u32;
    println!(
        "HELPER {} ready mode={mode} own_xid=0x{own_xid:x}",
        now_ms()
    );

    // The window manager gives keyboard focus to the app's toplevel. X sends keys to the window
    // under the pointer only while that is inside the focus window, so typing would stop as soon as
    // the pointer left the page. A click on the page takes focus; `blur` hands it back.
    let (x, _) = x11rb::connect(None).expect("x11 connection");
    let x = std::rc::Rc::new(x);
    let focus = {
        let x = x.clone();
        move |target: u32| {
            use x11rb::{connection::Connection, protocol::xproto::*};
            let _ = x.set_input_focus(InputFocus::PARENT, target, x11rb::CURRENT_TIME);
            let _ = x.flush();
            println!("HELPER {} focus 0x{target:x}", now_ms());
        }
    };
    if reparent {
        let focus = focus.clone();
        webview.connect_button_press_event(move |_, _| {
            focus(own_xid);
            gtk::Inhibit(false)
        });
    }

    let (tx, rx) = glib::MainContext::channel::<String>(glib::PRIORITY_HIGH);
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                return;
            }
        }
        let _ = tx.send("quit".into());
    });

    let shown = std::cell::Cell::new(false);
    rx.attach(None, move |line| {
        println!("HELPER {} recv {line}", now_ms());
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["show", x, y, w, h] => {
                let (mut x, mut y, w, h): (i32, i32, i32, i32) = (
                    x.parse().unwrap(),
                    y.parse().unwrap(),
                    w.parse().unwrap(),
                    h.parse().unwrap(),
                );
                if !reparent {
                    let (_, ox, oy) = parent.origin();
                    x += ox;
                    y += oy;
                }
                window.resize(w, h);
                own.move_resize(x, y, w, h);
                if !reparent {
                    window.move_(x, y);
                }
                if !shown.get() {
                    window.show_all();
                    shown.set(true);
                }
            }
            ["blur"] => focus(parent_xid),
            ["hide"] => {
                window.hide();
                shown.set(false);
            }
            ["quit"] => {
                gtk::main_quit();
                return glib::Continue(false);
            }
            _ => eprintln!("HELPER unknown command {line}"),
        }
        glib::Continue(true)
    });

    gtk::main();
}
