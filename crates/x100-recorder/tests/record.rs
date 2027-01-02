#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use x100_core::evidence::Step;
use x100_recorder::{Chromium, HEIGHT, Record, Start, WIDTH};

const PAGE: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Todo</title>
<style>body { font: 18px sans-serif; margin: 2em; } li { margin: .3em 0; }</style></head>
<body><h1>Todo</h1>
<form id="add"><input id="text" placeholder="What needs doing?"><button>Add</button></form>
<ul id="list"></ul>
<script>
document.getElementById('add').addEventListener('submit', e => {
  e.preventDefault();
  const text = document.getElementById('text').value;
  const li = document.createElement('li');
  li.textContent = text;
  document.getElementById('list').appendChild(li);
  document.getElementById('text').value = '';
  fetch('/added?' + encodeURIComponent(text));
});
fetch('http://127.0.0.1:PROBE/escape').catch(() => {});
try { new WebSocket('ws://127.0.0.1:PROBE/escape'); } catch (e) {}
fetch('http://example.com/escape').catch(() => {});
</script></body></html>"#;

fn browser() -> Option<Chromium> {
    let chromium = Chromium::default();
    match chromium.find() {
        Ok(_) => Some(chromium),
        Err(why) => {
            available::missing(
                "browser",
                &format!("no Chrome or Chromium on this machine: {why}"),
            );
            None
        }
    }
}

async fn server(body: String) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let (body, kept) = (body.clone(), Arc::clone(&kept));
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]);
                kept.lock()
                    .unwrap()
                    .push(head.lines().next().unwrap_or_default().to_owned());
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\n\
                     connection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    (port, seen)
}

fn steps() -> Vec<Step> {
    vec![
        Step::Type {
            into: "#text".into(),
            text: "buy milk".into(),
        },
        Step::Click("#add button".into()),
        Step::Wait(300),
    ]
}

fn read_gif(bytes: &[u8]) -> (u16, u16, usize, u32) {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = options.read_info(bytes).expect("a GIF");
    let (w, h) = (decoder.width(), decoder.height());
    let (mut frames, mut ms) = (0, 0);
    while let Some(frame) = decoder.read_next_frame().unwrap() {
        frames += 1;
        ms += u32::from(frame.delay) * 10;
    }
    (w, h, frames, ms)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_the_test_serves_is_recorded_playing_its_steps_and_reaches_nothing_else() {
    let Some(chromium) = browser() else { return };
    let (probe, escaped) = server("no".into()).await;
    let (port, seen) = server(PAGE.replace("PROBE", &probe.to_string())).await;

    let recording = chromium
        .record(Start::Url(format!("http://127.0.0.1:{port}/")), steps())
        .await
        .expect("the recording");

    let (w, h, frames, ms) = read_gif(&recording.gif);
    eprintln!(
        "recorded a {w}x{h} GIF of {} bytes, {frames} frames, {ms} ms a loop",
        recording.gif.len()
    );
    if let Some(path) = std::env::var_os("X100_KEEP_RECORDING") {
        std::fs::write(&path, &recording.gif).expect("the recording is kept");
    }
    assert_eq!((u32::from(w), u32::from(h)), (WIDTH, HEIGHT));
    assert_eq!(frames, recording.frames);
    assert!(frames >= 4, "the load, the typing and the click: {frames}");
    assert!(
        ms >= 3_000,
        "each frame is held long enough to read: {ms} ms"
    );
    let seen = seen.lock().unwrap().clone();
    assert!(
        seen.iter().any(|l| l.starts_with("GET /added?buy%20milk ")),
        "the steps added the todo: {seen:?}"
    );
    assert!(
        escaped.lock().unwrap().is_empty(),
        "another port was reached: {:?}",
        escaped.lock().unwrap()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_in_a_working_directory_is_served_for_the_recording_alone() {
    let Some(chromium) = browser() else { return };
    let (probe, escaped) = server("no".into()).await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("index.html"),
        PAGE.replace("PROBE", &probe.to_string()),
    )
    .unwrap();

    let recording = chromium
        .record(
            Start::Page {
                root: dir.path().to_path_buf(),
                page: "index.html".into(),
            },
            steps(),
        )
        .await
        .expect("the recording");
    let (_, _, frames, _) = read_gif(&recording.gif);
    assert!(frames >= 4, "{frames}");
    assert!(escaped.lock().unwrap().is_empty());

    let missing = chromium
        .record(
            Start::Page {
                root: dir.path().to_path_buf(),
                page: "nope.html".into(),
            },
            steps(),
        )
        .await
        .unwrap_err();
    assert!(missing.contains("no page nope.html"), "{missing}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_that_cannot_be_played_says_which_and_why() {
    let Some(chromium) = browser() else { return };
    let (port, _) = server(PAGE.replace("PROBE", "9")).await;
    let why = chromium
        .record(
            Start::Url(format!("http://127.0.0.1:{port}/")),
            vec![Step::Click("#missing".into())],
        )
        .await
        .unwrap_err();
    assert!(
        why.contains("step 1 (click #missing): nothing on the page matches #missing"),
        "{why}"
    );
}

#[tokio::test]
async fn without_a_browser_the_builder_is_told_what_to_install() {
    let chromium = Chromium {
        executable: Some("/nonexistent/chrome".into()),
    };
    let why = chromium
        .record(Start::Url("http://127.0.0.1:1/".into()), vec![])
        .await
        .unwrap_err();
    assert!(why.contains("/nonexistent/chrome does not exist"), "{why}");
}

#[tokio::test]
async fn only_an_address_on_loopback_is_recorded() {
    let chromium = Chromium {
        executable: Some(std::env::current_exe().unwrap()),
    };
    for url in [
        "http://example.com:80/",
        "file:///etc/passwd",
        "http://127.0.0.1/",
    ] {
        let why = chromium
            .record(Start::Url(url.into()), vec![])
            .await
            .unwrap_err();
        assert!(why.contains(url), "{url}: {why}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_narrow_recording_uses_the_requested_size_from_the_first_frame() {
    let Some(browser) = browser() else { return };
    let (port, _) = server("<p>Small screen</p>".into()).await;
    let capture = browser
        .record(
            Start::Url(format!("http://127.0.0.1:{port}/")),
            vec![
                Step::Viewport {
                    width: 390,
                    height: 844,
                },
                Step::Wait(50),
            ],
        )
        .await
        .unwrap();
    let (w, h, frames, _) = read_gif(&capture.gif);
    assert_eq!((w, h), (390, 844));
    assert!(frames > 0);
}

const KEYS: &str = r#"<!doctype html><input id="text" autofocus><script>
const text = document.getElementById('text');
addEventListener('keydown', e => {
  const held = ['alt', 'ctrl', 'meta', 'shift'].filter(m => e[m + 'Key']).join('-');
  fetch('/key?' + held + ':' + e.key);
});
text.addEventListener('input', () => fetch('/text?' + encodeURIComponent(text.value)));
</script>"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_is_pressed_with_the_keys_held_before_it() {
    let Some(chromium) = browser() else { return };
    let (port, seen) = server(KEYS.into()).await;
    let press = |k: &str| Step::Press(k.into());
    let steps = vec![
        Step::Click("#text".into()),
        press("a"),
        press("Shift+b"),
        press("+"),
        press("Shift+ArrowLeft"),
        press("Control+k"),
        press("Control+Shift+z"),
        press("Backspace"),
        press("Enter"),
        Step::Wait(300),
    ];
    chromium
        .record(Start::Url(format!("http://127.0.0.1:{port}/")), steps)
        .await
        .unwrap();
    let asked: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .filter_map(|l| l.split(' ').nth(1).map(str::to_owned))
        .collect();
    let has = |path: &str| asked.iter().any(|a| a == path);
    for path in [
        "/key?:a",
        "/key?shift:B",
        "/key?:+",
        "/key?shift:ArrowLeft",
        "/key?ctrl:k",
        "/key?ctrl-shift:Z",
        "/key?:Enter",
        "/text?a",
        "/text?aB",
        "/text?aB%2B",
    ] {
        assert!(has(path), "{path} in {asked:#?}");
    }
    let last = asked.iter().rfind(|a| a.starts_with("/text?")).unwrap();
    assert_eq!(last, "/text?aB", "what Shift+ArrowLeft selected is deleted");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_that_does_not_exist_is_named() {
    let Some(chromium) = browser() else { return };
    let (port, _) = server("<p>Keys</p>".into()).await;
    for (words, named) in [("Shift+Rigth", "no key Rigth"), ("Hyper+a", "no key Hyper")] {
        let why = chromium
            .record(
                Start::Url(format!("http://127.0.0.1:{port}/")),
                vec![Step::Press(words.into())],
            )
            .await
            .unwrap_err();
        assert!(
            why.contains(named) && why.contains("Shift+ArrowRight"),
            "{why}"
        );
    }
}
