//! A stand-in for x100-app: a GPUI window with a tab strip and a Preview panel. It starts the web
//! view helper as a child process and tells it, over the helper's stdin, where the panel is.
//!
//! Lines read on stdin drive it from a script: `tab chat`, `tab preview`, `resize W H`, `quit`.
//! Environment: `PREVIEW_URL`, `PREVIEW_MODE` (passed to the helper), `PREVIEW_HELPER` (its path).

use std::{
    cell::RefCell,
    io::{BufRead, Write},
    process::{Child, ChildStdin, Command, Stdio},
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use futures::StreamExt;
use gpui::{
    App, Bounds, Context, IntoElement, ParentElement, Pixels, Render, Styled, TitlebarOptions,
    Window, WindowBounds, WindowOptions, canvas, div, prelude::*, px, rgb, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Chat,
    Preview,
}

struct Link {
    child: Child,
    stdin: ChildStdin,
    last: String,
}

impl Link {
    fn send(&mut self, line: String) {
        if line == self.last {
            return;
        }
        eprintln!("SHELL {} send {line}", now_ms());
        let _ = writeln!(self.stdin, "{line}");
        let _ = self.stdin.flush();
        self.last = line;
    }
}

impl Link {
    fn send_always(&mut self, line: String) {
        eprintln!("SHELL {} send {line}", now_ms());
        let _ = writeln!(self.stdin, "{line}");
        let _ = self.stdin.flush();
    }
}

struct Root {
    tab: Tab,
    link: Rc<RefCell<Option<Link>>>,
}

fn x11_window_id(window: &Window) -> u32 {
    match HasWindowHandle::window_handle(window)
        .expect("window handle")
        .as_raw()
    {
        RawWindowHandle::Xcb(h) => h.window.get(),
        RawWindowHandle::Xlib(h) => h.window as u32,
        other => panic!("not an X11 window: {other:?}"),
    }
}

impl Root {
    fn start_helper(&mut self, window: &Window) {
        if self.link.borrow().is_some() {
            return;
        }
        let xid = x11_window_id(window);
        let helper = std::env::var("PREVIEW_HELPER").unwrap_or_else(|_| "webview".into());
        let url = std::env::var("PREVIEW_URL").unwrap_or_else(|_| "http://127.0.0.1:47311/".into());
        let mode = std::env::var("PREVIEW_MODE").unwrap_or_else(|_| "reparent".into());
        eprintln!(
            "SHELL {} gpui xid=0x{xid:x} scale={}",
            now_ms(),
            window.scale_factor()
        );
        let mut child = Command::new(helper)
            .args([format!("{xid}"), url, mode])
            .stdin(Stdio::piped())
            .spawn()
            .expect("start helper");
        let stdin = child.stdin.take().unwrap();
        *self.link.borrow_mut() = Some(Link {
            child,
            stdin,
            last: String::new(),
        });
    }

    fn tab_button(
        &self,
        tab: Tab,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.tab == tab;
        div()
            .id(label)
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(if active { 0x30363d } else { 0x161b22 }))
            .text_color(rgb(0xe6edf3))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.tab = tab;
                cx.notify();
            }))
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.start_helper(window);
        let scale = window.scale_factor();
        let body = match self.tab {
            Tab::Chat => {
                if let Some(link) = self.link.borrow_mut().as_mut() {
                    link.send("hide".into());
                }
                div()
                    .flex_1()
                    .p_4()
                    .text_color(rgb(0xe6edf3))
                    .child("Chat tab. The web view must not show here.")
            }
            Tab::Preview => {
                let link = self.link.clone();
                div().flex_1().p_2().child(
                    div()
                        .size_full()
                        .relative()
                        .bg(rgb(0x8b0000))
                        .text_color(rgb(0xffffff))
                        .child("If you can see this red, the web view is not covering the panel.")
                        .child(
                            canvas(
                                move |bounds: Bounds<Pixels>, _, _| {
                                    let f = |p: Pixels| (f32::from(p) * scale).round() as i32;
                                    if let Some(link) = link.borrow_mut().as_mut() {
                                        link.send(format!(
                                            "show {} {} {} {}",
                                            f(bounds.origin.x),
                                            f(bounds.origin.y),
                                            f(bounds.size.width),
                                            f(bounds.size.height)
                                        ));
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                        ),
                )
            }
        };
        div()
            .size_full()
            .flex()
            .bg(rgb(0x0d1117))
            .on_mouse_down(gpui::MouseButton::Left, {
                let link = self.link.clone();
                move |_, _, _| {
                    if let Some(link) = link.borrow_mut().as_mut() {
                        link.send_always("blur".into());
                    }
                }
            })
            .font_family("DejaVu Sans")
            .text_size(px(13.))
            .child(
                div()
                    .w(px(180.))
                    .h_full()
                    .bg(rgb(0x161b22))
                    .p_3()
                    .text_color(rgb(0x9198a1))
                    .child("x100 preview spike"),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(40.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .child(self.tab_button(Tab::Chat, "Chat", cx))
                            .child(self.tab_button(Tab::Preview, "Preview", cx)),
                    )
                    .child(div().flex_1().relative().flex().child(body)),
            )
    }
}

fn main() {
    let app = gpui_platform::linux(gpui::WindowingModes::X11);
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.unbounded_send(line).is_err() {
                break;
            }
        }
    });
    app.run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(900.), px(600.)), cx);
        let link: Rc<RefCell<Option<Link>>> = Rc::default();
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("x100 preview spike".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|_| Root {
                        tab: Tab::Preview,
                        link: link.clone(),
                    })
                },
            )
            .expect("open window");
        let quit_link = link.clone();
        cx.spawn(async move |cx| {
            while let Some(line) = rx.next().await {
                eprintln!("SHELL {} cmd {line}", now_ms());
                let words: Vec<&str> = line.split_whitespace().collect();
                let _ = handle.update(cx, |root, window, cx| match words.as_slice() {
                    ["tab", "chat"] => {
                        root.tab = Tab::Chat;
                        cx.notify();
                    }
                    ["tab", "preview"] => {
                        root.tab = Tab::Preview;
                        cx.notify();
                    }
                    ["resize", w, h] => {
                        window.resize(size(px(w.parse().unwrap()), px(h.parse().unwrap())));
                    }
                    ["minimize"] => window.minimize_window(),
                    ["quit"] => cx.quit(),
                    _ => eprintln!("SHELL unknown command {line}"),
                });
            }
        })
        .detach();
        cx.on_window_closed(move |cx, _| {
            if let Some(mut link) = quit_link.borrow_mut().take() {
                let _ = writeln!(link.stdin, "quit");
                let _ = link.child.wait();
            }
            cx.quit()
        })
        .detach();
        cx.activate(true);
    });
}
