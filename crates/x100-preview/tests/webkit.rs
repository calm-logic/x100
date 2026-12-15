#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ConnectionExt, CreateWindowAux, MOTION_NOTIFY_EVENT,
    WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x100_preview::{Command, Event, Helper, Page, Pages, Rect, Refusal};

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
#[path = "../../x100-sandbox/tests/common/program.rs"]
mod program;

const WAIT: Duration = Duration::from_secs(30);
const ROW: i16 = 60;

struct Screen {
    sockets: tempfile::TempDir,
    server: Child,
    name: String,
    x: RustConnection,
    window: u32,
}

impl Screen {
    fn start() -> Option<Screen> {
        let program = available::installed("Xvfb")?;
        if available::unusable("bwrap", available::bubblewrap_works()) {
            return None;
        }
        let sockets = tempfile::tempdir().unwrap();
        std::fs::set_permissions(sockets.path(), PermissionsExt::from_mode(0o1777)).unwrap();
        let first = 100 + std::process::id() % 20_000;
        let (server, name, x) = (first..first + 20)
            .find_map(|number| Self::at(&program, sockets.path(), number))
            .expect("an X display starts");
        let root = x.setup().roots[0].root;
        let window = x.generate_id().unwrap();
        x.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            root,
            0,
            0,
            800,
            700,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new(),
        )
        .unwrap();
        x.map_window(window).unwrap();
        x.flush().unwrap();
        Some(Screen {
            sockets,
            server,
            name,
            x,
            window,
        })
    }

    fn at(program: &Path, sockets: &Path, number: u32) -> Option<(Child, String, RustConnection)> {
        let name = format!(":{number}");
        let mut server = Process::new("bwrap")
            .args(["--die-with-parent", "--dev-bind", "/", "/", "--bind"])
            .arg(sockets)
            .args(["/tmp/.X11-unix", "--"])
            .arg(program)
            .args([&name, "-screen", "0", "800x700x24", "-nolisten", "tcp"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("Xvfb starts");
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until && matches!(server.try_wait(), Ok(None)) {
            if let Ok((x, _)) = x11rb::connect(Some(&name)) {
                return Some((server, name, x));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = server.kill();
        let _ = server.wait();
        None
    }

    fn click(&self, at: (i16, i16), button: u8) {
        let fake = |kind, detail| {
            self.x
                .xtest_fake_input(kind, detail, 0, x11rb::NONE, at.0, at.1, 0)
                .unwrap();
            self.x.flush().unwrap();
            std::thread::sleep(Duration::from_millis(40));
        };
        fake(MOTION_NOTIFY_EVENT, 0);
        fake(BUTTON_PRESS_EVENT, button);
        fake(BUTTON_RELEASE_EVENT, button);
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

#[derive(Clone, Default)]
struct Asked(Arc<Mutex<Vec<(String, String)>>>);

impl Asked {
    fn cookie_of(&self, path: &str) -> Option<String> {
        let asked = self.0.lock().unwrap();
        let found = asked.iter().rev().find(|(p, _)| p == path);
        found.map(|(_, cookie)| cookie.clone())
    }

    fn starting(&self, with: &str) -> Option<String> {
        let asked = self.0.lock().unwrap();
        let found = asked.iter().find(|(p, _)| p.starts_with(with));
        found.map(|(p, _)| p.clone())
    }
}

const LINKS: &str = r#"<!doctype html><title>Links</title><style>
body{margin:0} a,button,input{display:block;box-sizing:border-box;width:780px;height:60px;margin:0;border:0}
</style>
<a target="_blank" href="/new">new tab</a>
<a href="/next">a link for the middle button</a>
<a href="/kept.bin">unknown kind</a>
<a href="/kept.txt">attachment</a>
<a href="file:///etc/hostname">file</a>
<a href="mailto:a@example.test">mail</a>
<input type="file">
<button onclick="navigator.geolocation.getCurrentPosition(()=>{},()=>{})">place</button>
<iframe src="file:///etc/hostname" style="display:none"></iframe>
<script>
window.open('/popup');
const reach = async (url) => { try { await fetch(url); return 'read' } catch (e) { return 'no' } };
(async () => {
  const said = [await reach('file:///etc/hostname'), typeof window.x100, typeof window.chrome,
    String(window.webkit && window.webkit.messageHandlers && Object.keys(window.webkit.messageHandlers).length),
    typeof navigator.mediaDevices, typeof RTCPeerConnection];
  fetch('/report?' + said.join(','));
})();
</script>"#;

fn serve() -> (SocketAddr, Asked) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let asked = Asked::default();
    let log = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let Some(Ok(first)) = lines.next() else {
                continue;
            };
            let path = first.split(' ').nth(1).unwrap_or("/").to_owned();
            let cookie = lines
                .map_while(Result::ok)
                .take_while(|l| !l.is_empty())
                .find_map(|l| l.strip_prefix("Cookie: ").map(str::to_owned));
            log.0
                .lock()
                .unwrap()
                .push((path.clone(), cookie.unwrap_or_default()));
            let (head, body) = match path.as_str() {
                "/kept.bin" => ("Content-Type: application/octet-stream", "bytes"),
                "/kept.txt" => (
                    "Content-Type: text/plain\r\nContent-Disposition: attachment; filename=\"a.txt\"",
                    "bytes",
                ),
                "/sign-in" => (
                    "Content-Type: text/html\r\nSet-Cookie: who=builder; Max-Age=86400; Path=/",
                    "<title>Signed in</title>",
                ),
                "/" => ("Content-Type: text/html", LINKS),
                _ => ("Content-Type: text/html", "<title>Other</title>"),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\n{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (address, asked)
}

struct Home {
    dir: tempfile::TempDir,
    program: PathBuf,
}

impl Home {
    fn new(screen: &Screen) -> Home {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("helper.sh");
        let path = |name: &str| dir.path().join(name).display().to_string();
        program::write_program(
            &program,
            &format!(
                "#!/bin/sh\nmkdir -p '{home}'\ncd '{home}'\nexec env DISPLAY='{display}' HOME='{home}' XDG_DATA_HOME='{data}' \
                 XDG_CACHE_HOME='{home}/.cache' XDG_DOWNLOAD_DIR='{home}/Downloads' \
                 LIBGL_ALWAYS_SOFTWARE=1 \
                 bwrap --die-with-parent --dev-bind / / --bind '{sockets}' /tmp/.X11-unix -- \
                 '{helper}' \"$@\"\n",
                home = path("home"),
                data = path("data"),
                display = screen.name,
                sockets = screen.sockets.path().display(),
                helper = env!("CARGO_BIN_EXE_x100-preview"),
            ),
        );
        Home { dir, program }
    }

    fn open(&self, screen: &Screen, pages: Pages, url: &str) -> Shown {
        let (tx, heard) = channel();
        let mut helper = Helper::start(&self.program, screen.window.into(), pages, move |event| {
            let _ = tx.send(event);
        })
        .expect("the helper starts");
        helper.send(&Command::Load { url: url.into() }).unwrap();
        helper
            .send(&Command::Place(Rect {
                x: 0,
                y: 0,
                width: 800,
                height: 700,
            }))
            .unwrap();
        Shown {
            _helper: helper,
            heard,
        }
    }

    fn files(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut folders = vec![self.dir.path().to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                let name = path.strip_prefix(self.dir.path()).unwrap();
                found.push(name.display().to_string());
                if path.is_dir() {
                    folders.push(path);
                }
            }
        }
        found
    }
}

struct Shown {
    _helper: Helper,
    heard: Receiver<Option<Event>>,
}

impl Shown {
    fn until(&self, what: &str, mut is_it: impl FnMut(&Event) -> bool) -> Vec<Event> {
        let until = Instant::now() + WAIT;
        let mut seen = Vec::new();
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.heard.recv_timeout(left) {
                Ok(Some(event)) => {
                    let is_last = is_it(&event);
                    seen.push(event);
                    if is_last {
                        return seen;
                    }
                }
                Ok(None) => panic!("the helper ended before {what}: {seen:?}"),
                Err(_) => panic!("timed out waiting for {what}: {seen:?}"),
            }
        }
    }

    fn until_loaded(&self, title: &str) -> Page {
        let seen = self.until(
            title,
            |e| matches!(e, Event::Page(p) if !p.loading && p.title == title),
        );
        match seen.last() {
            Some(Event::Page(page)) => page.clone(),
            _ => unreachable!(),
        }
    }

    fn until_refused(&self, what: Refusal) {
        self.until(what.words(), |e| *e == Event::Refused { what });
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < until, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn row(n: i16) -> (i16, i16) {
    (300, n * ROW + ROW / 2)
}

#[test]
fn a_web_page_reaches_nothing_here_and_its_windows_become_tabs() {
    let Some(screen) = Screen::start() else {
        return;
    };
    let home = Home::new(&screen);
    let (address, asked) = serve();
    let start = format!("http://{address}/");
    let page = home.open(&screen, Pages::Web, &start);
    let loaded = page.until_loaded("Links");
    assert_eq!((loaded.url.as_str(), loaded.can_go_back), (&*start, false));
    wait("the page has tried what it can reach", || {
        asked.starting("/report").is_some()
    });
    assert_eq!(
        asked.starting("/report").unwrap(),
        "/report?no,undefined,undefined,undefined,undefined,undefined",
        "no file, no object of x100's and no camera"
    );
    assert_eq!(asked.starting("/popup"), None, "it opened no window");
    std::thread::sleep(Duration::from_millis(500));

    for (n, button) in [(0, 1), (1, 2)] {
        screen.click(row(n), button);
        let seen = page.until("a new tab", |e| matches!(e, Event::Open { .. }));
        let path = if n == 0 { "new" } else { "next" };
        assert_eq!(
            seen.last(),
            Some(&Event::Open {
                url: format!("{start}{path}")
            })
        );
        assert_eq!(
            asked.starting(&format!("/{path}")),
            None,
            "not fetched here"
        );
    }
    for n in [2, 3] {
        screen.click(row(n), 1);
        page.until_refused(Refusal::Download);
    }
    screen.click(row(4), 1);
    screen.click(row(5), 1);
    let seen = page.until("the mail link is refused", |e| {
        *e == Event::Refused {
            what: Refusal::Address,
        }
    });
    assert!(
        seen.iter()
            .all(|e| !matches!(e, Event::Page(p) if p.url != start)),
        "the file link went nowhere: {seen:?}"
    );
    for (n, what) in [(6, Refusal::File), (7, Refusal::Permission)] {
        screen.click(row(n), 1);
        page.until_refused(what);
    }
    drop(page);
    let files = home.files();
    assert!(
        !files
            .iter()
            .any(|f| f.contains("kept") || f.contains("a.txt")),
        "nothing was downloaded: {files:#?}"
    );
    let outside: Vec<&String> = files
        .iter()
        .filter(|f| !f.starts_with("data/x100") && !f.starts_with("home/.cache"))
        .filter(|f| !matches!(f.as_str(), "data" | "home" | "helper.sh"))
        .collect();
    println!("outside x100's own folder: {outside:?}");
    assert!(
        !files
            .iter()
            .any(|f| f.starts_with("home/.local/share/webkit") || f.ends_with("keyring")),
        "{files:#?}"
    );
}

#[test]
fn a_sign_in_is_kept_for_web_pages_in_x100s_own_folder_and_a_document_never_sees_it() {
    let Some(screen) = Screen::start() else {
        return;
    };
    let home = Home::new(&screen);
    let (address, asked) = serve();
    let first = home.open(&screen, Pages::Web, &format!("http://{address}/sign-in"));
    first.until_loaded("Signed in");
    let beside = home.open(&screen, Pages::Web, &format!("http://{address}/beside"));
    beside.until_loaded("Other");
    drop(first);
    drop(beside);
    let again = home.open(&screen, Pages::Web, &format!("http://{address}/again"));
    again.until_loaded("Other");
    assert_eq!(asked.cookie_of("/again").as_deref(), Some("who=builder"));
    let cookies = home.dir.path().join("data/x100/webkit/cookies.sqlite");
    assert!(cookies.is_file(), "{:#?}", home.files());

    let document = home.open(
        &screen,
        Pages::Document,
        &format!("http://{address}/document"),
    );
    document.until_loaded("Other");
    assert_eq!(asked.cookie_of("/document").as_deref(), Some(""));
}

#[test]
fn a_document_shows_its_own_folder_and_opens_the_web_in_a_tab() {
    let Some(screen) = Screen::start() else {
        return;
    };
    let home = Home::new(&screen);
    let site = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(site.path().join(name), text).unwrap();
    std::fs::create_dir(site.path().join("dist")).unwrap();
    let (address, asked) = serve();
    let web = format!("http://{address}/web");
    write(
        "dist/index.html",
        &format!(
            "<title>Built</title><style>body{{margin:0}}a{{display:block;height:60px}}</style>\
             <a href=\"../secret.html\">out</a><a href=\"{web}\">web</a>\
             <a href=\"about.html\">about</a>"
        ),
    );
    write("dist/about.html", "<title>About</title>");
    write("secret.html", "<title>Secret</title>");
    let url = format!("file://{}", site.path().join("dist/index.html").display());
    let page = home.open(&screen, Pages::Document, &url);
    page.until_loaded("Built");
    std::thread::sleep(Duration::from_millis(500));
    screen.click(row(0), 1);
    page.until_refused(Refusal::Address);
    screen.click(row(1), 1);
    page.until(
        "the web as a tab",
        |e| matches!(e, Event::Open { url } if *url == web),
    );
    assert_eq!(asked.starting("/web"), None);
    screen.click(row(2), 1);
    assert!(page.until_loaded("About").can_go_back);
}

#[test]
fn a_page_whose_process_dies_ends_the_helper() {
    let Some(screen) = Screen::start() else {
        return;
    };
    let home = Home::new(&screen);
    let (address, _) = serve();
    let page = home.open(&screen, Pages::Web, &format!("http://{address}/other"));
    page.until_loaded("Other");
    let pid = child_named(std::process::id(), "WebKitWebProces").expect("the page's process");
    let net = |pid: u32| std::fs::read_link(format!("/proc/{pid}/ns/net")).unwrap();
    assert_ne!(
        net(pid),
        net(std::process::id()),
        "the page is in a sandbox"
    );
    Process::new("kill")
        .args(["-KILL", &pid.to_string()])
        .status()
        .unwrap();
    let until = Instant::now() + WAIT;
    while Instant::now() < until {
        if let Ok(None) = page.heard.recv_timeout(WAIT) {
            return;
        }
    }
    panic!("the app never hears that the page ended");
}

fn child_named(of: u32, name: &str) -> Option<u32> {
    let mut parents = vec![of];
    while let Some(parent) = parents.pop() {
        for entry in std::fs::read_dir("/proc").ok()?.flatten() {
            let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            let Some((comm, above)) = stat(&entry.path()) else {
                continue;
            };
            if above != parent {
                continue;
            }
            if comm == name {
                return Some(pid);
            }
            parents.push(pid);
        }
    }
    None
}

fn stat(process: &Path) -> Option<(String, u32)> {
    let mut text = String::new();
    std::fs::File::open(process.join("stat"))
        .ok()?
        .read_to_string(&mut text)
        .ok()?;
    let (head, tail) = text.rsplit_once(") ")?;
    let comm = head.split_once('(')?.1.to_owned();
    Some((comm, tail.split(' ').nth(1)?.parse().ok()?))
}
