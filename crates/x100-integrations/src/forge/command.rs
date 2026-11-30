//! Only the two daemon-selected executables receive requests. Provider output stays here.
use super::*;
use std::{ffi::OsString, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

#[derive(Clone)]
pub struct ForgeClient {
    gh: OsString,
    glab: OsString,
}
impl Default for ForgeClient {
    fn default() -> Self {
        Self {
            gh: std::env::var_os("X100_GH").unwrap_or_else(|| "gh".into()),
            glab: std::env::var_os("X100_GLAB").unwrap_or_else(|| "glab".into()),
        }
    }
}
impl ForgeClient {
    pub(super) async fn api(
        &self,
        forge: Forge,
        host: &str,
        method: &str,
        path: &str,
        body: Option<Value>,
        write: bool,
    ) -> Result<Value, ForgeError> {
        if !valid_host(host) {
            return Err(ForgeError::Invalid);
        }
        let unknown = if write {
            ForgeError::Indeterminate
        } else {
            ForgeError::Transient
        };
        let mut cmd = Command::new(match forge {
            Forge::GitHub => &self.gh,
            Forge::GitLab => &self.glab,
        });
        cmd.current_dir("/")
            .env("GH_PROMPT_DISABLED", "1")
            .env("GLAB_PROMPT_DISABLED", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("NO_COLOR", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GLAB_CHECK_UPDATE", "false")
            .env_remove("GH_DEBUG")
            .env_remove("GLAB_DEBUG_HTTP")
            .args([
                "api",
                "--hostname",
                host,
                "--method",
                method,
                "--include",
                path,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let bytes = body.map(|v| v.to_string());
        if bytes.as_ref().is_some_and(|s| s.len() > 128 * 1024) {
            return Err(ForgeError::Invalid);
        }
        if bytes.is_some() {
            cmd.args(["--header", "Content-Type: application/json", "--input", "-"])
                .stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        let mut child = cmd.spawn().map_err(|_| ForgeError::Unsupported)?;
        tokio::time::timeout(Duration::from_secs(20), async {
            if let (Some(mut pipe), Some(input)) = (child.stdin.take(), bytes) {
                pipe.write_all(input.as_bytes())
                    .await
                    .map_err(|_| unknown)?;
            }
            const CAP: u64 = 2 * 1024 * 1024;
            let mut data = Vec::new();
            child
                .stdout
                .take()
                .unwrap()
                .take(CAP + 1)
                .read_to_end(&mut data)
                .await
                .map_err(|_| unknown)?;
            if data.len() as u64 > CAP {
                return Err(unknown);
            }
            let exit = child.wait().await.map_err(|_| unknown)?;
            if forge == Forge::GitHub && exit.code() == Some(4) {
                return Err(ForgeError::Authentication);
            }
            let success = exit.success();
            let raw = std::str::from_utf8(&data).map_err(|_| unknown)?;
            let (headers, payload) = raw
                .split_once("\r\n\r\n")
                .or_else(|| raw.split_once("\n\n"))
                .ok_or(unknown)?;
            let mut words = headers
                .lines()
                .next()
                .unwrap_or_default()
                .split_whitespace();
            if !words.next().is_some_and(|s| s.starts_with("HTTP/")) {
                return Err(unknown);
            }
            match words.next().and_then(|s| s.parse::<u16>().ok()) {
                Some(200..=299) if success => serde_json::from_str(payload).map_err(|_| unknown),
                Some(401) => Err(ForgeError::Authentication),
                Some(403 | 405 | 422) => Err(ForgeError::Forbidden),
                Some(404) => Err(ForgeError::Absent),
                Some(409 | 412) => Err(ForgeError::Conflict),
                Some(429) => Err(ForgeError::Transient),
                _ => Err(unknown),
            }
        })
        .await
        .map_err(|_| unknown)?
    }
}
