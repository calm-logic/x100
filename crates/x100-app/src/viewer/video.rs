use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, Context, Entity, Subscription, Window, div, prelude::*};
use x100_preview::Pages;

use crate::web::{PageHelper, PageView};

struct MediaServer {
    addr: SocketAddr,
    secret: String,
    stop: Arc<AtomicBool>,
}

impl MediaServer {
    fn start(media_type: String, bytes: Arc<Vec<u8>>) -> Option<Self> {
        let mut secret = [0u8; 16];
        getrandom::fill(&mut secret).ok()?;
        let secret: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        let listener = TcpListener::bind("127.0.0.1:0").ok()?;
        let addr = listener.local_addr().ok()?;
        let _ = listener.set_nonblocking(true);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let key = secret.clone();
        std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let (bytes, media_type) = (bytes.clone(), media_type.clone());
                        let key = key.clone();
                        std::thread::spawn(move || serve(stream, &key, &media_type, &bytes));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        });
        Some(Self { addr, secret, stop })
    }

    fn url(&self) -> String {
        format!("http://{}/{}/player", self.addr, self.secret)
    }
}

impl Drop for MediaServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
    }
}

const LONGEST_REQUEST: usize = 64 * 1024;

fn request(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let mut req = Vec::new();
    let mut buf = [0u8; 4096];
    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut buf).ok().filter(|n| *n > 0)?;
        req.extend_from_slice(&buf[..n]);
        if req.len() > LONGEST_REQUEST {
            return None;
        }
    }
    Some(req)
}

fn serve(mut stream: TcpStream, secret: &str, media_type: &str, bytes: &[u8]) {
    if stream.set_nonblocking(false).is_err() {
        return;
    }
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let Some(req) = request(&mut stream) else {
        return;
    };
    let req = String::from_utf8_lossy(&req);
    let mut lines = req.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");
    let asked = path.strip_prefix('/').and_then(|p| p.strip_prefix(secret));
    if asked == Some("/player") {
        let html = format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><style>\
             html,body{{margin:0;width:100%;height:100%;background:#09090b;display:flex;\
             align-items:center;justify-content:center;overflow:hidden;}}\
             video{{max-width:100%;max-height:100%;width:100%;height:100%;object-fit:contain;\
             outline:none;background:#09090b;}}</style></head><body>\
             <video controls autoplay playsinline src=\"media\" type=\"{media_type}\"></video>\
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
    if asked != Some("/media") {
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
    _server: MediaServer,
    page: Entity<PageView>,
    _seen: Subscription,
}

impl VideoPlayer {
    pub fn open(media_type: String, bytes: Vec<u8>, cx: &mut App) -> Option<Entity<Self>> {
        let server = MediaServer::start(media_type, Arc::new(bytes))?;
        let page = cx.new(|_| PageView::new(server.url(), Pages::Document).above_all());
        Some(cx.new(|cx| Self {
            _server: server,
            _seen: cx.observe(&page, |_, _, cx| cx.notify()),
            page,
        }))
    }

    pub fn is_embedded(&self, cx: &App) -> bool {
        cx.try_global::<PageHelper>().is_some() && !self.page.read(cx).is_unable()
    }
}

impl Render for VideoPlayer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "lightbox-video-web".into())
            .size_full()
            .bg(gpui::rgb(0x09090b))
            .child(self.page.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(server: &MediaServer, path: &str) -> String {
        let mut stream = TcpStream::connect(server.addr).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\n\r\n").unwrap();
        let mut said = String::new();
        stream.read_to_string(&mut said).unwrap();
        said
    }

    #[test]
    fn a_video_is_served_only_to_who_knows_its_address() {
        let server = MediaServer::start("video/mp4".into(), Arc::new(b"moving".to_vec())).unwrap();
        let own = format!("/{}", server.secret);
        assert!(ask(&server, &format!("{own}/player")).contains("<video"));
        assert!(ask(&server, &format!("{own}/media")).ends_with("moving"));
        for path in ["/", "/player", "/media", "/0/media", &own] {
            assert!(ask(&server, path).starts_with("HTTP/1.1 404"), "{path}");
        }
    }

    #[test]
    fn a_request_that_comes_in_pieces_is_heard_whole() {
        let server = MediaServer::start("video/mp4".into(), Arc::new(b"moving".to_vec())).unwrap();
        let mut stream = TcpStream::connect(server.addr).unwrap();
        for piece in [
            "GET /",
            &server.secret,
            "/media HTTP/1.1\r\n",
            "Range: bytes=1-2\r\n\r\n",
        ] {
            std::thread::sleep(std::time::Duration::from_millis(60));
            stream.write_all(piece.as_bytes()).unwrap();
        }
        let mut said = String::new();
        stream.read_to_string(&mut said).unwrap();
        assert!(said.starts_with("HTTP/1.1 206"), "{said}");
        assert!(said.ends_with("\r\n\r\nov"), "{said}");
    }

    #[test]
    fn a_large_video_arrives_whole_at_a_slow_reader() {
        let video = vec![7u8; 16 * 1024 * 1024];
        let server = MediaServer::start("video/mp4".into(), Arc::new(video.clone())).unwrap();
        let mut stream = TcpStream::connect(server.addr).unwrap();
        stream
            .write_all(format!("GET /{}/media HTTP/1.1\r\n\r\n", server.secret).as_bytes())
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let mut said = Vec::new();
        stream.read_to_end(&mut said).unwrap();
        assert!(said.ends_with(&video), "{} bytes came", said.len());
    }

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
