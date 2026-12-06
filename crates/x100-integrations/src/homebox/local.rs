use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use x100_vault::SecretValue;

pub const CONTAINER: &str = "homebox-admin";

const INNER_PORT: &str = "8000/tcp";

pub(crate) const MINT_SCRIPT: &str = "import asyncio
from app.db import SessionLocal, engine
from app.models import Identity
from app.routes.identities import _new_token
async def main():
    tok, h, prefix = _new_token()
    async with SessionLocal() as s:
        s.add(Identity(kind=\"token\", name=\"x100\", email=None, enabled=True, token_hash=h, token_prefix=prefix, role=\"edit\"))
        await s.commit()
    await engine.dispose()
    print(tok)
asyncio.run(main())";

pub(crate) fn mint_args() -> Vec<&'static str> {
    vec!["exec", "-w", "/srv", CONTAINER, "python", "-c", MINT_SCRIPT]
}

const WITHIN: Duration = Duration::from_secs(30);

#[async_trait]
pub trait LocalHomebox: Send + Sync {
    async fn port(&self) -> Option<u16>;

    async fn mint(&self) -> Result<SecretValue, String>;
}

pub struct Docker {
    pub program: PathBuf,
}

#[async_trait]
impl LocalHomebox for Docker {
    async fn port(&self) -> Option<u16> {
        let out = run(&self.program, &["port", CONTAINER, INNER_PORT])
            .await
            .ok()?;
        if !out.status.success() {
            return None;
        }
        published_port(&String::from_utf8_lossy(&out.stdout))
    }

    async fn mint(&self) -> Result<SecretValue, String> {
        let mut out = run(&self.program, &mint_args()).await?;
        let printed = out.stdout.trim_ascii();
        let looks_right = printed.starts_with(b"hbk_") && printed.len() > 12;
        let key = SecretValue::new(printed.to_vec());
        out.stdout.fill(0);
        std::hint::black_box(&out.stdout);
        if !out.status.success() {
            return Err(format!(
                "minting a key in {CONTAINER} failed ({}): {}",
                out.status,
                crate::api::short(&String::from_utf8_lossy(&out.stderr))
            ));
        }
        if !looks_right {
            return Err(format!(
                "minting a key in {CONTAINER} printed something that is not a key"
            ));
        }
        Ok(key)
    }
}

async fn run(program: &std::path::Path, args: &[&str]) -> Result<std::process::Output, String> {
    let child = tokio::process::Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(WITHIN, child).await {
        Ok(Ok(out)) => Ok(out),
        Ok(Err(e)) => Err(format!("{} could not be run: {e}", program.display())),
        Err(_) => Err(format!("{} did not finish in time", program.display())),
    }
}

fn published_port(out: &str) -> Option<u16> {
    out.lines().find_map(|line| {
        let (host, port) = line.trim().rsplit_once(':')?;
        let local = matches!(host, "127.0.0.1" | "0.0.0.0" | "[::1]" | "[::]" | "::");
        local.then(|| port.parse().ok()).flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_published_loopback_port_is_read() {
        assert_eq!(published_port("127.0.0.1:7765\n"), Some(7765));
        assert_eq!(published_port("0.0.0.0:9000\n[::]:9000\n"), Some(9000));
        assert_eq!(published_port("192.168.1.2:7765\n"), None);
        assert_eq!(published_port(""), None);
    }

    #[test]
    fn the_mint_command_is_fixed() {
        let args = mint_args();
        assert_eq!(
            &args[..6],
            ["exec", "-w", "/srv", CONTAINER, "python", "-c"]
        );
        assert!(MINT_SCRIPT.contains("role=\"edit\"") && MINT_SCRIPT.contains("name=\"x100\""));
    }
}
