//! Playing a suite against an app: `x100-bench score`, the runner-owned scorer.
//!
//! It runs inside the eval's sandbox, which shows the suite (as `X100_HIDDEN`), the copy of main,
//! the browser's directory and this program, and no network but loopback. Each scenario gets a
//! fresh app on a port of its own and a page of its own, so no scenario sees another's data, and
//! a few run at once.
//!
//! A score must be a property of the app, not of how busy the machine was. So the scorer waits
//! on the page's own work, not on the clock: each page carries a watch of the requests it has in
//! flight, the short timers it has set and when it last changed (see [`WATCH`]). A step that acts
//! waits until the page has no request in flight, so a keystroke is not lost to a page still
//! finishing the last step. A check passes as soon as it holds, and fails once the page has come
//! to rest without it; [`PATIENCE`] only bounds a page that never rests.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::js_protocol::runtime::EvaluateParams;
use chromiumoxide::page::Page;
use futures::stream::{self, StreamExt};
use serde_json::Value;
use tokio::process::{Child, Command};

use crate::suite::{Request, Scenario, Step, Suite};

/// The longest a step waits for a page that never comes to rest, such as one that polls.
pub const PATIENCE: Duration = Duration::from_secs(15);
/// How often a check looks again.
const POLL: Duration = Duration::from_millis(50);

/// Run in every page before its own scripts. `window.__x100.quiet()`: the page has no request in
/// flight, nor a response body being read, and has not changed for a moment. `idle()`: quiet,
/// with no timer of a second or less pending and no animation frame asked for, and unchanged for
/// longer: nothing the page has started can still change it, so a check that does not hold now
/// never will. A request's count drops a task after it settles, so the page's own code that runs
/// when it settles, and any request that code starts, are counted first. Longer timers are taken
/// to be polling, which never ends.
const WATCH: &str = r#"(() => {
  const set = window.setTimeout.bind(window), clear = window.clearTimeout.bind(window);
  const frame = window.requestAnimationFrame.bind(window);
  const unframe = window.cancelAnimationFrame.bind(window);
  let busy = 0, changed = performance.now();
  const timers = new Set(), frames = new Set();
  const done = () => set(() => { busy--; }, 0);
  const track = (p) => { busy++; p.then(done, done); return p; };
  const fetch0 = window.fetch;
  window.fetch = function (...a) { return track(fetch0.apply(this, a)); };
  for (const m of ["text", "json", "arrayBuffer", "blob", "formData"]) {
    const read = Response.prototype[m];
    Response.prototype[m] = function (...a) { return track(read.apply(this, a)); };
  }
  const send = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.send = function (...a) {
    busy++;
    this.addEventListener("loadend", done, { once: true });
    try { return send.apply(this, a); } catch (e) { done(); throw e; }
  };
  window.setTimeout = function (fn, ms, ...a) {
    if (typeof fn !== "function" || Number(ms) > 1000) return set(fn, ms, ...a);
    const id = set((...b) => { timers.delete(id); fn(...b); }, ms, ...a);
    timers.add(id);
    return id;
  };
  window.clearTimeout = (id) => { timers.delete(id); clear(id); };
  window.requestAnimationFrame = (fn) => {
    const id = frame((t) => { frames.delete(id); fn(t); });
    frames.add(id);
    return id;
  };
  window.cancelAnimationFrame = (id) => { frames.delete(id); unframe(id); };
  new MutationObserver(() => { changed = performance.now(); }).observe(document, {
    subtree: true, childList: true, attributes: true, characterData: true,
  });
  const still = (ms) => document.readyState === "complete" && busy === 0
    && performance.now() - changed >= ms;
  Object.defineProperty(window, "__x100", { value: Object.freeze({
    quiet: () => still(100),
    idle: () => still(300) && timers.size === 0 && frames.size === 0,
  }) });
})();"#;
/// How long the app may take to answer its first request.
const READY: Duration = Duration::from_secs(20);
/// The longest one scenario may take, its app's start included.
const SCENARIO_LIMIT: Duration = Duration::from_secs(120);
/// Whether the element `e` is drawn on the page: what a check looks at is what a person sees, so
/// a book hidden by the search is not counted, whether the app removed it or hid it.
const SHOWN: &str = "e.getClientRects().length > 0";
/// Scenarios played at once.
pub const AT_ONCE: usize = 12;
/// The daemon keeps this many `summary:` lines of an eval: the count, and the first failures.
/// The public summary is part of the benchmark record, not a project Objective event.
pub const SUMMARY_LINES: usize = 19;
const SUMMARY_CHARS: usize = 200;

/// Parses scorer output without depending on x100-core's project scoring types.
pub fn read_output(stdout: &str) -> (Option<f64>, Vec<String>) {
    let score = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .and_then(|line| line.parse::<f64>().ok())
        .filter(|score| score.is_finite());
    let summary = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("summary: "))
        .map(|line| {
            line.chars()
                .filter(|c| !c.is_control() && !is_format(*c))
                .take(SUMMARY_CHARS)
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .filter(|line| !line.is_empty())
        .take(SUMMARY_LINES)
        .collect();
    (score, summary)
}

fn is_format(c: char) -> bool {
    matches!(c as u32, 0x00AD | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F
        | 0x0890..=0x0891 | 0x08E2 | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0x110BD
        | 0x110CD | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A
        | 0xE0001 | 0xE0020..=0xE007F)
}

/// One scenario's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub name: String,
    /// Why it failed, for the person running the suite by hand. Never printed for agents.
    pub failed: Option<String>,
}

/// Plays every scenario of `suite` against the app in `app`, with the browser at `browser`.
pub async fn play(suite: &Suite, app: &Path, browser: &Path) -> Result<Vec<Outcome>, String> {
    // A directory no other eval can have, for the browser's profile and every program's
    // temporary files, so two evals on one machine share nothing on disk.
    let scratch = tempfile::Builder::new()
        .prefix("x100-bench-eval-")
        .tempdir()
        .map_err(|e| format!("no temporary directory: {e}"))?;
    let profile = scratch.path().join("profile");
    std::fs::create_dir_all(&profile)
        .map_err(|e| format!("no profile directory {}: {e}", profile.display()))?;
    // The eval's sandbox contains the browser, and a browser's own sandbox needs namespaces a
    // sandbox cannot nest; /dev/shm is not there either.
    let config = BrowserConfig::builder()
        .chrome_executable(browser)
        .user_data_dir(&profile)
        .env("TMPDIR", scratch.path().display().to_string())
        .no_sandbox()
        .arg("--disable-dev-shm-usage")
        .arg("--disable-gpu")
        .build()
        .map_err(|e| format!("the browser could not be set up: {e}"))?;
    let (mut chrome, mut handler) = Browser::launch(config)
        .await
        .map_err(|e| format!("{} could not start: {e}", browser.display()))?;
    let events = tokio::spawn(async move { while handler.next().await.is_some() {} });
    let chrome_ref = &chrome;
    let scratch_ref = scratch.path();
    let outcomes: Vec<Outcome> = stream::iter(suite.scenarios.iter().enumerate())
        .map(|(n, s)| async move {
            let tmp = scratch_ref.join(format!("app-{n}"));
            let played = scenario(chrome_ref, suite, app, &tmp, s);
            let failed = tokio::time::timeout(SCENARIO_LIMIT, played)
                .await
                .unwrap_or_else(|_| Err(format!("it took longer than {SCENARIO_LIMIT:?}")))
                .err();
            Outcome {
                name: s.name.clone(),
                failed,
            }
        })
        .buffered(AT_ONCE)
        .collect()
        .await;
    let _ = chrome.close().await;
    let _ = chrome.wait().await;
    events.abort();
    Ok(outcomes)
}

/// What the eval prints: the count and the failures' names as `summary:` lines, which the daemon
/// passes to agents, and the score as the last line.
pub fn printed(outcomes: &[Outcome]) -> String {
    let passed = outcomes.iter().filter(|o| o.failed.is_none()).count();
    let mut out = format!("summary: {passed} of {} passed\n", outcomes.len());
    for o in outcomes
        .iter()
        .filter(|o| o.failed.is_some())
        .take(SUMMARY_LINES - 1)
    {
        out.push_str(&format!("summary: failed: {}\n", o.name));
    }
    out.push_str(&format!("{passed}\n"));
    out
}

/// The app, started in its own process group so stopping it stops everything it started.
struct App {
    child: Child,
    origin: String,
    /// Held while the app runs, so no other eval on this machine is given its port.
    port: Port,
}

impl App {
    async fn start(command: &str, dir: &Path, tmp: &Path) -> Result<App, String> {
        let port = Port::claim()?;
        std::fs::create_dir_all(tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        let child = Command::new("/bin/sh")
            .args(["-c", command])
            .current_dir(dir)
            .env("PORT", port.number.to_string())
            .env("TMPDIR", tmp)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("`{command}` could not start: {e}"))?;
        let mut app = App {
            child,
            origin: format!("http://127.0.0.1:{}", port.number),
            port,
        };
        app.ready().await?;
        Ok(app)
    }

    /// Whether the app still runs: one that could not have its port exits, and whatever answered
    /// there was something else.
    fn running(&mut self) -> Result<(), String> {
        match self.child.try_wait() {
            Ok(None) => Ok(()),
            Ok(Some(status)) => Err(format!("the app exited ({status})")),
            Err(e) => Err(format!("the app cannot be watched: {e}")),
        }
    }

    /// Waits until the app answers on its port. Nothing else can be listening there, since the
    /// port is held, so an answer while the app still runs is the app's.
    async fn ready(&mut self) -> Result<(), String> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let port = self.port.number;
        let until = tokio::time::Instant::now() + READY;
        loop {
            let answered = async {
                let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
                    .await
                    .ok()?;
                let ask = format!(
                    "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
                );
                s.write_all(ask.as_bytes()).await.ok()?;
                let mut first = [0u8; 5];
                s.read_exact(&mut first).await.ok()?;
                (&first == b"HTTP/").then_some(())
            };
            if tokio::time::timeout(Duration::from_secs(2), answered)
                .await
                .ok()
                .flatten()
                .is_some()
            {
                return self.running();
            }
            self.running()?;
            if tokio::time::Instant::now() >= until {
                return Err(format!("the app did not answer within {READY:?}"));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(pid) = self.child.id() {
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(pid as i32),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
    }
}

async fn scenario(
    browser: &Browser,
    suite: &Suite,
    app_dir: &Path,
    tmp: &Path,
    scenario: &Scenario,
) -> Result<(), String> {
    let mut app = App::start(&suite.start, app_dir, tmp).await?;
    let page = browser
        .new_page("about:blank")
        .await
        .map_err(|e| format!("the page could not be opened: {e}"))?;
    let played = steps(&page, &app.origin, scenario).await;
    let _ = page.close().await;
    let ran = app.running();
    drop(app);
    played.and(ran)
}

/// A loopback port held for one app. Ports come from below the range the system hands out for
/// its own connections, so no browser connection or other program is given one by chance, and
/// each is held by a lock on a file every eval on the machine honours, so two evals never share
/// one. Inside a sandbox the network and the temporary directory are the sandbox's own, and so
/// are the locks.
struct Port {
    number: u16,
    _lock: File,
}

impl Port {
    fn claim() -> Result<Port, String> {
        Port::claim_in(
            &std::env::temp_dir().join("x100-bench-ports"),
            below_ephemeral(),
        )
    }

    /// A port of `range`, its lock file in `dir`.
    fn claim_in(dir: &Path, range: std::ops::Range<u16>) -> Result<Port, String> {
        use std::sync::atomic::{AtomicU32, Ordering};
        // A port given once in this eval is not given again: a page of a later scenario on the
        // same origin would see what an earlier app left in the browser's storage.
        static GIVEN: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());
        static NEXT: AtomicU32 = AtomicU32::new(0);
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let span = u32::from(range.end.saturating_sub(range.start));
        if span == 0 {
            return Err("no loopback port lies below the system's own range".into());
        }
        let start = std::process::id()
            .wrapping_mul(7919)
            .wrapping_add(NEXT.fetch_add(1, Ordering::Relaxed));
        for i in 0..span {
            let number = range.start + ((start.wrapping_add(i)) % span) as u16;
            let mut given = GIVEN.lock().expect("ports lock");
            if given.contains(&number) {
                continue;
            }
            let Ok(lock) = File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(dir.join(format!("{number}.lock")))
            else {
                continue;
            };
            if lock.try_lock().is_err()
                || std::net::TcpListener::bind(("127.0.0.1", number)).is_err()
            {
                continue;
            }
            given.push(number);
            return Ok(Port {
                number,
                _lock: lock,
            });
        }
        Err("no loopback port was free".into())
    }
}

/// The ten thousand ports below the first the system gives its own sockets.
fn below_ephemeral() -> std::ops::Range<u16> {
    let low = std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range")
        .ok()
        .and_then(|t| t.split_whitespace().next()?.parse::<u16>().ok())
        // Where there is no such file, as on macOS, the system's range starts here.
        .unwrap_or(49152);
    low.saturating_sub(10_000).max(1024)..low
}

async fn steps(page: &Page, origin: &str, scenario: &Scenario) -> Result<(), String> {
    page.evaluate_on_new_document(WATCH)
        .await
        .map_err(|e| format!("the page could not be watched: {e}"))?;
    page.goto(format!("{origin}/"))
        .await
        .map_err(|e| format!("the page did not open: {e}"))?;
    loaded(page).await?;
    for (n, step) in scenario.steps.iter().enumerate() {
        one(page, step)
            .await
            .map_err(|e| format!("step {}: {e}", n + 1))?;
    }
    Ok(())
}

async fn one(page: &Page, step: &Step) -> Result<(), String> {
    match step {
        // Typed once the page has nothing in flight, so no answer to an earlier step redraws the
        // field under the keys. What the field then holds is said, so a lost keystroke reads
        // apart from an app that changes what was typed.
        Step::Type { into, text } => {
            quiet(page).await;
            let el = found(page, into).await?;
            el.focus().await.map_err(|e| e.to_string())?;
            el.type_str(text).await.map_err(|e| e.to_string())?;
            let field = format!("document.querySelector({})", js_string(into));
            let js = format!("(e => !!e && e.value === {})({field})", js_string(text));
            let held = until(page, &js, || format!("{field} ? {field}.value : null")).await;
            held.map_err(|seen| format!("{into} holds {seen} once {text:?} was typed"))
        }
        // The element's own click, not a mouse event at where it was drawn: a page still laying
        // itself out under a loaded machine would take the mouse's click elsewhere.
        Step::Click(selector) => {
            quiet(page).await;
            let el = found(page, selector).await?;
            el.call_js_fn("function() { this.click(); }", false)
                .await
                .map_err(|e| e.to_string())?;
            Ok(())
        }
        Step::See { within, text } => {
            let js = format!(
                "Array.from(document.querySelectorAll({})).some(e => {SHOWN} && e.innerText.includes({}))",
                js_string(within),
                js_string(text)
            );
            until(page, &js, body)
                .await
                .map_err(|seen| format!("no {within} reads {text:?} (the page reads: {seen})"))
        }
        Step::Filled(selector) => {
            let js = format!(
                "(e => !!e && {SHOWN} && e.innerText.trim().length > 0)(document.querySelector({}))",
                js_string(selector)
            );
            until(page, &js, body)
                .await
                .map_err(|seen| format!("{selector} is empty (the page reads: {seen})"))
        }
        Step::Count { of, is } => {
            let js = format!(
                "Array.from(document.querySelectorAll({})).filter(e => {SHOWN}).length === {is}",
                js_string(of)
            );
            until(page, &js, body)
                .await
                .map_err(|seen| format!("{of} is not {is} elements (the page reads: {seen})"))
        }
        // The old page is marked first, so the wait is for the new one to load, not the old one
        // still standing.
        Step::Reload => {
            page.evaluate("window.x100Reloading = true")
                .await
                .map_err(|e| e.to_string())?;
            page.reload().await.map_err(|e| e.to_string())?;
            loaded(page).await
        }
        Step::Request(r) => request(page, r).await,
    }
}

/// Waits for the page's scripts to have run, as a person waits for a page to finish loading: a
/// click before then can submit a form the page has not taken over yet.
async fn loaded(page: &Page) -> Result<(), String> {
    page.wait_for_navigation()
        .await
        .map_err(|e| format!("the page did not load: {e}"))?;
    let until = tokio::time::Instant::now() + PATIENCE;
    while !holds(
        page,
        "!window.x100Reloading && document.readyState === 'complete'",
    )
    .await
    {
        if tokio::time::Instant::now() >= until {
            return Err("the page did not finish loading".into());
        }
        tokio::time::sleep(POLL).await;
    }
    Ok(())
}

/// Waits until the page has nothing in flight, as a person waits for what they did last to
/// show before doing the next thing. A page that never settles is acted on after [`PATIENCE`].
async fn quiet(page: &Page) {
    let until = tokio::time::Instant::now() + PATIENCE;
    while !holds(page, "!!window.__x100 && window.__x100.quiet()").await
        && tokio::time::Instant::now() < until
    {
        tokio::time::sleep(POLL).await;
    }
}

/// The first element matching `selector`, once there is one.
async fn found(page: &Page, selector: &str) -> Result<chromiumoxide::element::Element, String> {
    let js = format!("document.querySelector({}) !== null", js_string(selector));
    until(page, &js, body)
        .await
        .map_err(|seen| format!("nothing matches {selector} (the page reads: {seen})"))?;
    page.find_element(selector)
        .await
        .map_err(|e| format!("{selector} went away: {e}"))
}

/// Waits until `check` holds. It fails once the page is idle and `check` still does not hold,
/// since nothing the page has started can change it now, or after [`PATIENCE`]. The error is
/// what `seen` evaluates to then, for the person reading why.
async fn until(page: &Page, check: &str, seen: impl Fn() -> String) -> Result<(), String> {
    let js = format!(
        "(() => {{ const ok = !!({check}); \
         return {{ ok, idle: !ok && !!window.__x100 && window.__x100.idle() }}; }})()"
    );
    let until = tokio::time::Instant::now() + PATIENCE;
    loop {
        let now: Value = page
            .evaluate(js.as_str())
            .await
            .ok()
            .and_then(|r| r.into_value().ok())
            .unwrap_or(Value::Null);
        if now["ok"] == Value::Bool(true) {
            return Ok(());
        }
        if now["idle"] == Value::Bool(true) || tokio::time::Instant::now() >= until {
            let seen: Value = page
                .evaluate(seen())
                .await
                .ok()
                .and_then(|r| r.into_value().ok())
                .unwrap_or(Value::Null);
            return Err(match seen {
                Value::String(s) => {
                    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
                    format!("{:?}", s.chars().take(300).collect::<String>())
                }
                other => other.to_string(),
            });
        }
        tokio::time::sleep(POLL).await;
    }
}

/// Whether `js` is true on the page now.
async fn holds(page: &Page, js: &str) -> bool {
    page.evaluate(js)
        .await
        .ok()
        .and_then(|r| r.into_value::<bool>().ok())
        .unwrap_or(false)
}

/// The page's text, for a failure's reason.
fn body() -> String {
    "document.body ? document.body.innerText : ''".into()
}

async fn request(page: &Page, r: &Request) -> Result<(), String> {
    let body = match &r.body {
        Some(b) => format!(", body: {}", js_string(&b.to_string())),
        None => String::new(),
    };
    let js = format!(
        "fetch({}, {{ method: {}, headers: {{ 'Content-Type': 'application/json' }}{body} }})\
         .then(async r => ({{ status: r.status, text: await r.text() }}))",
        js_string(&r.path),
        js_string(&r.method)
    );
    let params = EvaluateParams::builder()
        .expression(js)
        .await_promise(true)
        .return_by_value(true)
        .build()
        .map_err(|e| e.to_string())?;
    let answer: Value = page
        .evaluate_expression(params)
        .await
        .map_err(|e| format!("{} {} could not be sent: {e}", r.method, r.path))?
        .into_value()
        .map_err(|e| e.to_string())?;
    let status = answer["status"].as_u64().unwrap_or(0) as u16;
    r.check(status, answer["text"].as_str().unwrap_or(""))
}

fn js_string(s: &str) -> String {
    Value::String(s.to_owned()).to_string()
}

/// The browser the suite plays in: one that can run inside a sandbox, so not a snap's launcher,
/// which needs snapd's confinement. `X100_BENCH_BROWSER` names one; otherwise Chrome or Chromium
/// is looked for where they install, then in Playwright's downloads.
pub fn find_browser() -> Result<PathBuf, String> {
    if let Some(named) = std::env::var_os("X100_BENCH_BROWSER") {
        let path = PathBuf::from(named);
        return usable(&path).map(|()| path);
    }
    let mut tried = Vec::new();
    for candidate in candidates() {
        match usable(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(why) => tried.push(why),
        }
    }
    Err(format!(
        "no browser that runs in a sandbox was found. Install Google Chrome, or Chromium from \
         Playwright (`npx playwright install chromium`), or set X100_BENCH_BROWSER to a Chrome \
         or Chromium executable that is not a snap's. Tried: {}",
        if tried.is_empty() {
            "nothing".to_owned()
        } else {
            tried.join("; ")
        }
    ))
}

fn candidates() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = [
        "/opt/google/chrome/chrome",
        "/usr/lib/chromium/chromium",
        "/usr/lib/chromium-browser/chromium-browser",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
    ]
    .iter()
    .map(PathBuf::from)
    .filter(|p| p.exists())
    .collect();
    if let Some(home) = std::env::var_os("HOME") {
        let cache = PathBuf::from(home).join(".cache/ms-playwright");
        let mut found: Vec<PathBuf> = std::fs::read_dir(&cache)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("chromium-"))
            })
            .flat_map(|d| {
                ["chrome-linux64/chrome", "chrome-linux/chrome"]
                    .map(|rel| d.join(rel))
                    .into_iter()
                    .filter(|p| p.exists())
            })
            .collect();
        // The newest download first.
        found.sort();
        found.reverse();
        out.extend(found);
    }
    out
}

fn usable(path: &Path) -> Result<(), String> {
    let real = path
        .canonicalize()
        .map_err(|_| format!("{} does not exist", path.display()))?;
    if real.components().any(|c| c.as_os_str() == "snap") {
        return Err(format!(
            "{} is a snap, which cannot run inside a sandbox",
            path.display()
        ));
    }
    if !real.is_file() {
        return Err(format!("{} is not a program", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_is_held_from_every_other_claim_and_lies_below_the_system_s_own() {
        let dir = tempfile::tempdir().unwrap();
        // A port free now, and three below it that another eval holds.
        let free = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let range = free - 3..free + 1;
        let held: Vec<File> = (free - 3..free)
            .map(|n| {
                let f = File::create(dir.path().join(format!("{n}.lock"))).unwrap();
                f.try_lock().unwrap();
                f
            })
            .collect();
        let port = Port::claim_in(dir.path(), range.clone()).unwrap();
        assert_eq!(
            port.number, free,
            "the ports another eval holds are passed over"
        );
        assert!(
            Port::claim_in(dir.path(), range.clone()).is_err(),
            "a port held is given to no one else"
        );
        drop(port);
        assert!(
            Port::claim_in(dir.path(), range).is_err(),
            "a port given once in an eval is not given again"
        );
        drop(held);

        let ours = below_ephemeral();
        if let Ok(text) = std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range") {
            let low: u16 = text.split_whitespace().next().unwrap().parse().unwrap();
            assert_eq!(ours.end, low, "below the first port the system hands out");
            assert_eq!(ours.len(), 10_000);
        }
    }

    #[test]
    fn the_printed_result_names_failures_and_ends_with_the_score() {
        let outcomes: Vec<Outcome> = (0..50)
            .map(|i| Outcome {
                name: format!("flow {i}"),
                failed: (i % 2 == 0).then(|| "step 2: no #books reads \"Dune\"".to_owned()),
            })
            .collect();
        let text = printed(&outcomes);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.first(), Some(&"summary: 25 of 50 passed"));
        assert_eq!(lines.last(), Some(&"25"));
        assert_eq!(
            lines.iter().filter(|l| l.starts_with("summary: ")).count(),
            19
        );
        assert_eq!(lines[1], "summary: failed: flow 0");
        assert!(
            !text.contains("step 2"),
            "a scenario's steps never reach agents: {text}"
        );
    }
}
