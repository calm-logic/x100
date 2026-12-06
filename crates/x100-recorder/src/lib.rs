//! Evidence recordings: a headless Chrome or Chromium on the builder's machine opens an agent's
//! page, plays its steps as a person would, and the frames become a looping GIF.
//!
//! The page is an agent's work, run on the host and outside its sandbox, so the browser reaches
//! nothing but the page's own address: every other request, loopback included, goes to a proxy
//! that refuses it. Chrome keeps its own sandbox on.

mod encode;
mod play;
mod serve;

use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::detection::{DetectionOptions, default_executable};
use chromiumoxide::handler::viewport::Viewport;
use futures::StreamExt;
use x100_core::evidence::Step;

/// The page's size in the recording.
pub const WIDTH: u32 = 1024;
pub const HEIGHT: u32 = 640;
/// The longest a recording may take, browser start included. A script has up to 30 steps, each
/// waiting up to 3 s for its selector and a `wait` step up to 5 s, so waits alone run to 150 s;
/// measured here, a browser start and a 3-step recording took 46 to 48 s on a busy machine, and
/// the 90 s limit that was here ended recordings that were only slow (22 of the 43 failed
/// `record_evidence` calls in the builder's logs). 300 s is the waits' worst case with the start and the
/// steps' own time under load; a page that needs more is not recording something short.
const LIMIT: Duration = Duration::from_secs(300);
/// How long a server may take to answer its first request.
const READY: Duration = Duration::from_secs(15);

/// Where a recording starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// An address on the builder's machine, such as a port the daemon exposed.
    Url(String),
    /// A file under `root`, served read-only from a loopback port of the recorder's own.
    Page { root: PathBuf, page: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    pub gif: Vec<u8>,
    /// The distinct frames in it.
    pub frames: usize,
}

/// Makes recordings. The daemon's is [`Chromium`]; tests give one of their own.
#[async_trait]
pub trait Record: Send + Sync {
    /// Plays `steps` from `start`, or says why it could not, in words an agent can act on.
    async fn record(&self, start: Start, steps: Vec<Step>) -> Result<Recording, String>;
}

/// Records with Chrome or Chromium. Which one is looked for at each recording, so a browser
/// installed while the daemon runs is found.
#[derive(Debug, Clone, Default)]
pub struct Chromium {
    /// A browser to use instead of looking for one.
    pub executable: Option<PathBuf>,
}

/// What the builder is told to do when no browser is found.
pub(crate) const INSTALL: &str = "No Chrome or Chromium was found on the builder's machine, so x100 \
     cannot record evidence. The builder installs Google Chrome or Chromium (for example `sudo \
     snap install chromium`, or Chrome from google.com/chrome on a Mac), or sets CHROME to a \
     browser's path. The next recording looks again, with no restart.";

impl Chromium {
    /// The browser a recording would use now, or what to install.
    pub fn find(&self) -> Result<PathBuf, String> {
        match &self.executable {
            Some(path) if path.exists() => Ok(path.clone()),
            Some(path) => Err(format!("the browser {} does not exist", path.display())),
            None => default_executable(DetectionOptions::default()).map_err(|_| INSTALL.into()),
        }
    }
}

#[async_trait]
impl Record for Chromium {
    async fn record(&self, start: Start, steps: Vec<Step>) -> Result<Recording, String> {
        for (n, step) in steps.iter().enumerate() {
            step.check()
                .map_err(|e| format!("step {} ({}): {e}", n + 1, step.describe()))?;
        }
        let exe = self.find()?;
        let served = match &start {
            Start::Url(url) => {
                let origin = origin(url)?;
                answers(&origin).await?;
                serve::Served::External(origin)
            }
            Start::Page { root, page } => serve::Served::dir(root, page).await?,
        };
        let url = match &start {
            Start::Url(url) => url.clone(),
            Start::Page { page, .. } => format!("{}/{}", served.origin(), page),
        };
        let frames = tokio::time::timeout(LIMIT, run(&exe, &served, &url, &steps))
            .await
            .map_err(|_| format!("the recording took longer than {}s", LIMIT.as_secs()))??;
        tokio::task::spawn_blocking(move || encode::gif(frames))
            .await
            .map_err(|e| format!("the recording could not be encoded: {e}"))?
    }
}

/// `scheme://host:port` of an address on loopback, the only kind a recording may start from.
fn origin(url: &str) -> Result<String, String> {
    let uri: http::Uri = url
        .parse()
        .map_err(|e| format!("{url} is not an address: {e}"))?;
    let (Some("http"), Some(host), Some(port)) = (uri.scheme_str(), uri.host(), uri.port_u16())
    else {
        return Err(format!(
            "{url} is not an http address with a port on this machine"
        ));
    };
    if host != "127.0.0.1" {
        return Err(format!(
            "{url} is not on this machine's loopback, 127.0.0.1"
        ));
    }
    Ok(format!("http://{host}:{port}"))
}

/// Waits for the server at `origin` to answer HTTP. An agent records right after
/// `start_process`, and the daemon's port on the host takes connections before the server in the
/// sandbox listens, so only an answer shows it is up.
async fn answers(origin: &str) -> Result<(), String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let host = origin.trim_start_matches("http://");
    let ask = format!("HEAD / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    let until = tokio::time::Instant::now() + READY;
    loop {
        let answered = async {
            let mut stream = tokio::net::TcpStream::connect(host).await.ok()?;
            stream.write_all(ask.as_bytes()).await.ok()?;
            let mut first = [0u8; 5];
            stream.read_exact(&mut first).await.ok()?;
            (&first == b"HTTP/").then_some(())
        };
        if tokio::time::timeout(Duration::from_secs(2), answered)
            .await
            .ok()
            .flatten()
            .is_some()
        {
            return Ok(());
        }
        if tokio::time::Instant::now() >= until {
            return Err(format!(
                "nothing answered at {origin} within {}s: is the server running, and listening \
                 on the port given to `start_process`?",
                READY.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn run(
    exe: &Path,
    served: &serve::Served,
    url: &str,
    steps: &[Step],
) -> Result<Vec<play::Frame>, String> {
    let refuse = serve::Refusing::start().await?;
    // Its own profile, so recordings at once do not share one.
    let profile = tempfile::tempdir().map_err(|e| format!("no profile directory: {e}"))?;
    let config = BrowserConfig::builder()
        .chrome_executable(exe)
        .user_data_dir(profile.path())
        .window_size(WIDTH, HEIGHT)
        .viewport(Viewport {
            width: WIDTH,
            height: HEIGHT,
            ..Viewport::default()
        })
        .arg(("proxy-server", refuse.address().as_str()))
        // Loopback is never proxied unless `<-loopback>` says so, and it must come first: then
        // the page's own address is the one thing reached directly.
        .arg((
            "proxy-bypass-list",
            format!("<-loopback>;{}", served.host_port()).as_str(),
        ))
        .build()
        .map_err(|e| format!("the browser could not be set up: {e}"))?;
    let (mut browser, mut handler) = Browser::launch(config)
        .await
        .map_err(|e| format!("{} could not start: {e}", exe.display()))?;
    let events = tokio::spawn(async move { while handler.next().await.is_some() {} });
    let played = play::play(&browser, served.origin(), url, steps).await;
    let _ = browser.close().await;
    let _ = browser.wait().await;
    events.abort();
    played
}
