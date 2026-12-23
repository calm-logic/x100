use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

pub use crate::script::quoted;
use crate::ssh::Programs;

const SSH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/standin/ssh.sh");
const KEYSCAN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/standin/ssh-keyscan.sh");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Behaviour {
    Reachable,
    Refuses,
    NoRoute,
    TimesOut,
    Hangs,
    HangsHere,
    NoKeyAccepted,
    BrokenShell,
    SpeaksLikeSsh,
    LosesLink,
    TurnsAway,
    ScansSlowly,
    ResolvesSlowly,
    ConnectsSlowly,
}

impl Behaviour {
    fn word(self) -> &'static str {
        match self {
            Behaviour::Reachable => "reachable",
            Behaviour::Refuses => "refuses",
            Behaviour::NoRoute => "no-route",
            Behaviour::TimesOut => "times-out",
            Behaviour::Hangs => "hangs",
            Behaviour::HangsHere => "hangs-here",
            Behaviour::NoKeyAccepted => "no-key",
            Behaviour::BrokenShell => "broken-shell",
            Behaviour::SpeaksLikeSsh => "speaks-like-ssh",
            Behaviour::LosesLink => "loses-link",
            Behaviour::TurnsAway => "turns-away",
            Behaviour::ScansSlowly => "scans-slowly",
            Behaviour::ResolvesSlowly => "resolves-slowly",
            Behaviour::ConnectsSlowly => "connects-slowly",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GssapiKeyExchange {
    Known,
    Unknown,
    NoAnswer,
}

#[derive(Debug)]
pub struct Standin {
    folder: PathBuf,
}

impl Standin {
    pub fn in_folder(folder: &Path) -> Self {
        let standin = Self {
            folder: folder.to_path_buf(),
        };
        let programs = standin.programs_folder();
        fs::create_dir_all(&programs).expect("the stand-in's folder");
        standin.write("home_name", "home");
        fs::create_dir_all(standin.home()).expect("the stand-in's home");
        fs::create_dir_all(standin.tools()).expect("the stand-in's tools");
        symlink(SSH, programs.join("ssh")).expect("the stand-in ssh");
        symlink(KEYSCAN, programs.join("ssh-keyscan")).expect("the stand-in ssh-keyscan");
        standin.behave(Behaviour::Reachable);
        standin.gssapi_key_exchange(GssapiKeyExchange::Known);
        standin.change_host_key();
        standin
    }

    pub fn programs_folder(&self) -> PathBuf {
        self.folder.join("bin")
    }

    pub fn programs(&self) -> Programs {
        Programs::in_folder(&self.programs_folder())
    }

    pub fn home(&self) -> PathBuf {
        self.folder.join(self.lines("home_name").concat())
    }

    pub fn tools(&self) -> PathBuf {
        self.folder.join("tools")
    }

    pub fn replace_tool(&self, name: &str, script: &str) {
        let path = self.tools().join(name);
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).expect("the tool");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("the tool runs");
    }

    pub fn behave(&self, behaviour: Behaviour) {
        self.write("behaviour", behaviour.word());
    }

    pub fn replace(&self) {
        let mut n = [0u8; 8];
        getrandom::fill(&mut n).expect("the system gives random bytes");
        let next = format!("home-{:016x}", u64::from_le_bytes(n));
        fs::create_dir(self.folder.join(&next)).expect("the new home");
        self.change_host_key();
        self.write("home_name", &next);
    }

    pub fn cut_link(&self) {
        self.write("cut", "");
    }

    pub fn gssapi_key_exchange(&self, is: GssapiKeyExchange) {
        let word = match is {
            GssapiKeyExchange::Known => "known",
            GssapiKeyExchange::Unknown => "unknown",
            GssapiKeyExchange::NoAnswer => "no-answer",
        };
        self.write("kerberos", word);
    }

    pub fn change_host_key(&self) {
        let mut blob = b"\0\0\0\x0bssh-ed25519\0\0\0\x20".to_vec();
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).expect("the system gives random bytes");
        blob.extend_from_slice(&key);
        self.write(
            "host_key",
            &format!("ssh-ed25519 {}", STANDARD.encode(blob)),
        );
    }

    pub fn socket(&self) -> PathBuf {
        self.lines("socket").concat().into()
    }

    pub fn calls(&self) -> Vec<String> {
        self.lines("calls")
    }

    pub fn wrong_calls(&self) -> Vec<String> {
        self.lines("wrong")
    }

    fn lines(&self, name: &str) -> Vec<String> {
        let text = fs::read_to_string(self.folder.join(name)).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.folder.join(name), format!("{text}\n")).expect("the stand-in's state");
    }
}
