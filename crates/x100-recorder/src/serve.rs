//! The two servers a recording runs beside the browser: one that serves an agent's page from its
//! working directory, read-only and only from inside it, and the proxy that refuses everything
//! else the page asks for.

use std::convert::Infallible;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use bytes::Bytes;
use http::{Request, Response, StatusCode, header};
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// Where the page comes from. A server of the recorder's own stops when this is dropped.
pub(crate) enum Served {
    /// An address something else serves.
    External(String),
    Dir {
        origin: String,
        task: JoinHandle<()>,
    },
}

impl Served {
    /// Serves the files under `root`, once `page` is found to be one of them.
    pub async fn dir(root: &Path, page: &str) -> Result<Served, String> {
        let root = root
            .canonicalize()
            .map_err(|e| format!("the working directory {}: {e}", root.display()))?;
        if resolve(&root, page).is_none() {
            return Err(format!("there is no page {page} in your working directory"));
        }
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("could not serve the page: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("could not serve the page: {e}"))?
            .port();
        let root = Arc::new(root);
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let root = Arc::clone(&root);
                tokio::spawn(async move {
                    let service = service_fn(move |req| answer(Arc::clone(&root), req));
                    let _ = http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        Ok(Served::Dir {
            origin: format!("http://127.0.0.1:{port}"),
            task,
        })
    }

    pub fn origin(&self) -> &str {
        match self {
            Served::External(o) | Served::Dir { origin: o, .. } => o,
        }
    }

    pub fn host_port(&self) -> &str {
        self.origin().trim_start_matches("http://")
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        if let Served::Dir { task, .. } = self {
            task.abort();
        }
    }
}

async fn answer(
    root: Arc<PathBuf>,
    req: Request<Incoming>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let found = (req.method() == http::Method::GET)
        .then(|| resolve(&root, req.uri().path()))
        .flatten();
    let reply = match found {
        Some(path) => match tokio::fs::read(&path).await {
            Ok(bytes) => Response::builder()
                .header(header::CONTENT_TYPE, media_type(&path))
                .body(Full::new(Bytes::from(bytes))),
            Err(_) => status(StatusCode::NOT_FOUND),
        },
        None => status(StatusCode::NOT_FOUND),
    };
    Ok(reply.unwrap_or_else(|_| Response::new(Full::new(Bytes::new()))))
}

fn status(code: StatusCode) -> http::Result<Response<Full<Bytes>>> {
    Response::builder()
        .status(code)
        .body(Full::new(Bytes::new()))
}

/// The file a request path names under `root`: a directory's `index.html`, and nothing a `..` or
/// a link leads outside `root` to.
fn resolve(root: &Path, path: &str) -> Option<PathBuf> {
    let rel = Path::new(path.trim_start_matches('/'));
    if rel
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    let mut full = root.join(rel).canonicalize().ok()?;
    if full.is_dir() {
        full = full.join("index.html").canonicalize().ok()?;
    }
    (full.starts_with(root) && full.is_file()).then_some(full)
}

fn media_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// A proxy that takes each connection and closes it, so whatever the browser sends through it
/// fails at once instead of waiting out a timeout.
pub(crate) struct Refusing {
    address: String,
    task: JoinHandle<()>,
}

impl Refusing {
    pub async fn start() -> Result<Refusing, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("could not close the browser's network: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("could not close the browser's network: {e}"))?
            .port();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                drop(stream);
            }
        });
        Ok(Refusing {
            address: format!("http://127.0.0.1:{port}"),
            task,
        })
    }

    pub fn address(&self) -> &String {
        &self.address
    }
}

impl Drop for Refusing {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_inside_the_root_are_served() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join("index.html"), "home").unwrap();
        std::fs::write(root.join("app/index.html"), "app").unwrap();
        std::fs::write(dir.path().join("secret.env"), "no").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("secret.env"), root.join("leak.txt")).unwrap();
        let root = root.canonicalize().unwrap();

        assert_eq!(resolve(&root, "/"), Some(root.join("index.html")));
        assert_eq!(resolve(&root, "/app/"), Some(root.join("app/index.html")));
        assert_eq!(resolve(&root, "/../secret.env"), None);
        assert_eq!(resolve(&root, "/app/../../secret.env"), None);
        assert_eq!(resolve(&root, "/leak.txt"), None, "a link out of the root");
        assert_eq!(resolve(&root, "/missing.html"), None);
    }
}
