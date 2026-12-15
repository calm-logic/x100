use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{Context, Window, canvas, div, prelude::*};
use x100_preview::{Command, Helper, Rect};

use crate::preview::PageHelper;

struct MediaServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
}

impl MediaServer {
    fn start(media_type: String, bytes: Arc<Vec<u8>>) -> Option<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").ok()?;
        let addr = listener.local_addr().ok()?;
        let _ = listener.set_nonblocking(true);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let (bytes, media_type) = (bytes.clone(), media_type.clone());
                        std::thread::spawn(move || serve(stream, &media_type, &bytes));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        });
        Some(Self { addr, stop })
    }

    fn url(&self) -> String {
        format!("http://{}/player", self.addr)
    }
}

impl Drop for MediaServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
    }
}

fn serve(mut stream: TcpStream, media_type: &str, bytes: &[u8]) {
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let mut buf = [0u8; 4096];
    let Ok(n) = stream.read(&mut buf) else {
        return;
    };
    let req = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");
    if path == "/player" || path == "/" {
        let html = format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><style>\
             html,body{{margin:0;width:100%;height:100%;background:#09090b;display:flex;\
             align-items:center;justify-content:center;overflow:hidden;}}\
             video{{max-width:100%;max-height:100%;width:100%;height:100%;object-fit:contain;\
             outline:none;background:#09090b;}}</style></head><body>\
             <video controls autoplay playsinline src=\"/media\" type=\"{media_type}\"></video>\
             </body></html>"
        );
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            html.len()
        );
        let _ = stream.write_all(head.as_bytes());
        if method != "HEAD" {
            let _ = stream.write_all(html.as_bytes());
        }
        return;
    }
    if path != "/media" {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    let total = bytes.len();
    let range = lines.find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.eq_ignore_ascii_case("range")
            .then(|| parse_range(v.trim(), total))
            .flatten()
    });
    match range {
        Some((start, end)) => {
            let slice = &bytes[start..=end];
            let head = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Type: {media_type}\r\n\
                 Accept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{total}\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n",
                slice.len()
            );
            let _ = stream.write_all(head.as_bytes());
            if method != "HEAD" {
                let _ = stream.write_all(slice);
            }
        }
        None => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {media_type}\r\n\
                 Accept-Ranges: bytes\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(head.as_bytes());
            if method != "HEAD" {
                let _ = stream.write_all(bytes);
            }
        }
    }
}

fn parse_range(header: &str, total: usize) -> Option<(usize, usize)> {
    if total == 0 {
        return None;
    }
    let spec = header.strip_prefix("bytes=")?;
    let (start_s, end_s) = spec.split_once('-')?;
    let start: usize = if start_s.is_empty() {
        let suffix: usize = end_s.parse().ok()?;
        total.saturating_sub(suffix)
    } else {
        start_s.parse().ok()?
    };
    if start >= total {
        return None;
    }
    let end = if start_s.is_empty() || end_s.is_empty() {
        total - 1
    } else {
        end_s.parse::<usize>().ok()?.min(total - 1)
    };
    (start <= end).then_some((start, end))
}

pub struct VideoPlayer {
    media_type: String,
    bytes: Arc<Vec<u8>>,
    server: Option<MediaServer>,
    helper: Option<Helper>,
    placed: Option<Rect>,
    failed: bool,
}

impl VideoPlayer {
    pub fn new(media_type: String, bytes: Vec<u8>) -> Self {
        Self {
            media_type,
            bytes: Arc::new(bytes),
            server: None,
            helper: None,
            placed: None,
            failed: false,
        }
    }

    pub fn is_embedded(&self, cx: &gpui::App) -> bool {
        cx.try_global::<PageHelper>().is_some() && !self.failed
    }

    fn start(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Ok((program, parent)) = crate::preview::embedder(window, cx) else {
            self.failed = true;
            cx.notify();
            return;
        };
        let Some(server) = MediaServer::start(self.media_type.clone(), self.bytes.clone()) else {
            self.failed = true;
            cx.notify();
            return;
        };
        let url = server.url();
        match Helper::start(&program, parent, x100_preview::Pages::Document, |_| {}) {
            Ok(mut helper) => {
                if let Err(e) = helper.send(&Command::Load { url }) {
                    log::warn!("the preview helper did not take the video: {e}");
                }
                self.server = Some(server);
                self.helper = Some(helper);
            }
            Err(e) => {
                log::warn!(
                    "the preview helper {} did not start: {e}",
                    program.display()
                );
                self.failed = true;
                cx.notify();
            }
        }
    }

    pub fn hide(&mut self) {
        if let Some(helper) = &mut self.helper {
            let _ = helper.send(&Command::Hide);
        }
        self.placed = None;
    }

    fn place(&mut self, rect: Rect) {
        if self.placed == Some(rect) {
            return;
        }
        if let Some(helper) = &mut self.helper {
            let _ = helper.send(&Command::Place(rect));
            self.placed = Some(rect);
        }
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.hide();
    }
}

impl Render for VideoPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.helper.is_none() && !self.failed {
            self.start(window, cx);
        }
        let this = cx.entity().downgrade();
        div()
            .debug_selector(|| "lightbox-video-web".into())
            .size_full()
            .relative()
            .bg(gpui::rgb(0x09090b))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let scale = window.scale_factor();
                        let device = |p: gpui::Pixels| (f32::from(p) * scale).round();
                        let rect = Rect {
                            x: device(bounds.origin.x) as i32,
                            y: device(bounds.origin.y) as i32,
                            width: device(bounds.size.width) as u32,
                            height: device(bounds.size.height) as u32,
                        };
                        let _ = this.update(cx, |v, _| v.place(rect));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_ranges_parse_closed_open_and_suffix_forms() {
        assert_eq!(parse_range("bytes=0-99", 500), Some((0, 99)));
        assert_eq!(parse_range("bytes=100-", 500), Some((100, 499)));
        assert_eq!(parse_range("bytes=-50", 500), Some((450, 499)));
        assert_eq!(parse_range("bytes=0-9999", 500), Some((0, 499)));
        assert_eq!(parse_range("bytes=500-600", 500), None);
        assert_eq!(parse_range("bytes=10-5", 500), None);
    }
}
