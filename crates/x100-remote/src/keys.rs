use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use sha2::{Digest, Sha256};
use x100_core::machine::HostKey;

use crate::unreachable::Unreachable;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error(transparent)]
    Unreachable(#[from] Unreachable),
    #[error(
        "your SSH config reaches this machine through another one, and x100 cannot read a host key that way"
    )]
    BehindAnother,
    #[error("the machine does not offer a key with this fingerprint now")]
    NotOffered { offered: Vec<HostKey> },
    #[error("x100's list of known hosts could not be read or written: {0}")]
    List(String),
}

impl From<io::Error> for KeyError {
    fn from(e: io::Error) -> Self {
        KeyError::List(e.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PublicKey {
    algorithm: String,
    blob: String,
}

impl PublicKey {
    fn from_words<'a>(mut words: impl Iterator<Item = &'a str>) -> Option<Self> {
        let key = Self {
            algorithm: words.next()?.to_owned(),
            blob: words.next()?.to_owned(),
        };
        let plain = key
            .algorithm
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '@'));
        (plain && STANDARD.decode(&key.blob).is_ok()).then_some(key)
    }

    pub(crate) fn host_key(&self) -> HostKey {
        let blob = STANDARD.decode(&self.blob).unwrap_or_default();
        HostKey {
            algorithm: self.algorithm.clone(),
            sha256: STANDARD_NO_PAD.encode(Sha256::digest(blob)),
        }
    }

    fn line(&self, name: &str) -> String {
        format!("{name} {} {}", self.algorithm, self.blob)
    }

    pub(crate) fn pin(&self, name: &str, path: &Path) -> io::Result<()> {
        let mut file = private(OpenOptions::new().create_new(true)).open(path)?;
        writeln!(file, "{}", self.line(name))
    }

    pub(crate) fn digest_for(&self, name: &str) -> String {
        short_digest(format!("{name} {}", self.blob).as_bytes())
    }
}

pub(crate) fn short_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn from_keyscan(said: &str) -> Vec<PublicKey> {
    let mut keys: Vec<PublicKey> = said
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| PublicKey::from_words(line.split_ascii_whitespace().skip(1)))
        .collect();
    keys.sort_by_key(|key| (key.algorithm != "ssh-ed25519", key.algorithm.clone()));
    keys
}

#[derive(Debug)]
pub(crate) struct KnownHosts {
    path: PathBuf,
}

impl KnownHosts {
    pub(crate) fn in_folder(folder: &Path) -> Self {
        Self {
            path: folder.join("known_hosts"),
        }
    }

    pub(crate) fn key_of(&self, name: &str) -> io::Result<Option<PublicKey>> {
        Ok(self
            .lines()?
            .iter()
            .find(|line| is_for(line, name))
            .and_then(|line| PublicKey::from_words(line.split_ascii_whitespace().skip(1))))
    }

    pub(crate) fn confirm(&self, name: &str, key: &PublicKey) -> io::Result<Option<PublicKey>> {
        self.replace(name, Some(key.line(name)))
    }

    pub(crate) fn forget(&self, name: &str) -> io::Result<Option<PublicKey>> {
        self.replace(name, None)
    }

    fn replace(&self, name: &str, line: Option<String>) -> io::Result<Option<PublicKey>> {
        let lock = private(OpenOptions::new().create(true).truncate(false))
            .open(self.path.with_extension("lock"))?;
        File::lock(&lock)?;
        let old = self.key_of(name)?;
        let mut lines = self.lines()?;
        lines.retain(|line| !is_for(line, name));
        lines.extend(line);
        let new = self.path.with_extension("new");
        let mut file = private(OpenOptions::new().create(true).truncate(true)).open(&new)?;
        for line in &lines {
            writeln!(file, "{line}")?;
        }
        file.sync_all()?;
        fs::rename(&new, &self.path)?;
        Ok(old)
    }

    fn lines(&self) -> io::Result<Vec<String>> {
        match fs::read_to_string(&self.path) {
            Ok(text) => Ok(text.lines().map(str::to_owned).collect()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }
}

fn is_for(line: &str, name: &str) -> bool {
    line.split_ascii_whitespace().next() == Some(name)
}

fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    options.write(true).mode(0o600)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_come_in_one_order_whatever_order_they_were_scanned_in() {
        let lines = [
            "h ssh-rsa AAAA",
            "# h:22 SSH-2.0-x",
            "h ssh-ed25519 AAAB",
            "h ecdsa-sha2-nistp256 AAAC",
            "h broken !",
        ];
        let reversed: Vec<&str> = lines.iter().rev().copied().collect();
        let keys = from_keyscan(&lines.join("\n"));
        assert_eq!(keys, from_keyscan(&reversed.join("\n")));
        let algorithms: Vec<&str> = keys.iter().map(|key| key.algorithm.as_str()).collect();
        assert_eq!(
            algorithms,
            ["ssh-ed25519", "ecdsa-sha2-nistp256", "ssh-rsa"]
        );
    }
}
