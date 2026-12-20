use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::capacity::ByteCount;
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct SandboxSetup {
    #[serde(default)]
    pub show: Vec<PathBuf>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub build_room: Option<ByteCount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BuildDir {
    pub path: PathBuf,
    pub bytes: ByteCount,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BuildOutput {
    pub at: Timestamp,
    pub dirs: Vec<BuildDir>,
    #[serde(default)]
    pub partial: bool,
}

impl BuildOutput {
    pub fn total(&self) -> ByteCount {
        ByteCount(self.dirs.iter().map(|d| d.bytes.0).sum())
    }

    pub fn over(&self, cap: ByteCount) -> Option<String> {
        let total = self.total();
        if cap.0 == 0 || total <= cap {
            return None;
        }
        let dirs: Vec<String> = self
            .dirs
            .iter()
            .map(|d| format!("{} ({})", d.path.display(), d.bytes))
            .collect();
        Some(format!(
            "Your builds take {total}{}, over the {cap} the daemon allows each agent. Free the \
             disk now: run `cargo clean`, or remove these directories, which are cargo target \
             directories: {}.",
            if self.partial { " at least" } else { "" },
            dirs.join(", ")
        ))
    }
}

pub const CREDENTIAL_PATHS: &[&str] = &[
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".git-credentials",
    ".config/git/credentials",
    ".config/gh",
    ".ssh",
    ".gnupg",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".aws",
    ".docker/config.json",
    ".kube",
    ".claude",
    ".claude.json",
    ".codex",
    ".local/share/x100",
];

const SET_BY_X100: &[&str] = &[
    "HOME",
    "PATH",
    "TMPDIR",
    "USER",
    "LANG",
    "LC_ALL",
    "TERM",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "SSL_CERT_FILE",
    "CURL_CA_BUNDLE",
    "GIT_SSL_CAINFO",
    "NODE_EXTRA_CA_CERTS",
    "REQUESTS_CA_BUNDLE",
    "CODEX_CA_CERTIFICATE",
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
    "DISABLE_TELEMETRY",
    "DO_NOT_TRACK",
    "DISABLE_ERROR_REPORTING",
    "CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY",
    "DISABLE_AUTOUPDATER",
    "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE",
    "CLAUDE_CODE_AUTO_COMPACT_WINDOW",
    "DISABLE_AUTO_COMPACT",
];

const SECRET_WORDS: &[&str] = &[
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "PASSWD",
    "CREDENTIAL",
    "API_KEY",
    "APIKEY",
    "PRIVATE_KEY",
    "AUTH",
];

impl SandboxSetup {
    pub fn check(&self, home: &Path) -> Result<(), String> {
        for p in &self.show {
            if !p.is_absolute() || p.components().any(|c| c == Component::ParentDir) {
                return Err(format!(
                    "{} must be an absolute path without `..`",
                    p.display()
                ));
            }
            if let Some(found) = shows_credentials(p, home) {
                return Err(format!(
                    "{} would show {}, where credentials are kept; list the directories the \
                     tools need instead, such as ~/.cargo/bin, ~/.cargo/registry and ~/.cargo/git",
                    p.display(),
                    found.display()
                ));
            }
        }
        for (name, value) in &self.env {
            let ok = name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !ok {
                return Err(format!("{name:?} is not a variable's name"));
            }
            let upper = name.to_ascii_uppercase();
            if SET_BY_X100.contains(&upper.as_str()) || upper.starts_with("X100_") {
                return Err(format!("{name} is set by x100 itself"));
            }
            if let Some(word) = SECRET_WORDS.iter().find(|w| upper.contains(*w)) {
                return Err(format!(
                    "{name} names a secret ({word}): agents never hold credentials, so a project \
                     cannot give them one"
                ));
            }
            if value.contains('\0') {
                return Err(format!("{name}'s value cannot hold a NUL character"));
            }
        }
        Ok(())
    }

    pub fn vars(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.env.iter().map(|(k, v)| (k.clone(), v.clone()))
    }
}

pub fn shows_credentials(path: &Path, home: &Path) -> Option<PathBuf> {
    CREDENTIAL_PATHS
        .iter()
        .map(|c| home.join(c))
        .find(|c| c.starts_with(path) || path.starts_with(c))
}

pub fn disk_needed(floor: ByteCount, build_room: Option<ByteCount>, live: u32) -> ByteCount {
    let room = build_room.map_or(0, |r| r.0);
    ByteCount(
        floor
            .0
            .saturating_add(room.saturating_mul(u64::from(live) + 1)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(show: &[&str], env: &[(&str, &str)]) -> SandboxSetup {
        SandboxSetup {
            show: show.iter().map(PathBuf::from).collect(),
            env: env
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            build_room: None,
        }
    }

    #[test]
    fn a_path_that_is_holds_or_sits_in_a_credential_location_is_refused() {
        let home = Path::new("/home/b");
        for refused in [
            "/home/b/.cargo",
            "/home/b",
            "/home",
            "/",
            "/home/b/.ssh/keys",
            "/home/b/.config",
            "/home/b/.cargo/credentials.toml",
        ] {
            let why = setup(&[refused], &[]).check(home).unwrap_err();
            assert!(why.contains("credentials"), "{refused}: {why}");
        }
        setup(
            &[
                "/home/b/.cargo/bin",
                "/home/b/.cargo/registry",
                "/home/b/.cargo/git",
                "/home/b/.rustup",
                "/opt/toolchain",
            ],
            &[],
        )
        .check(home)
        .unwrap();
        assert!(setup(&["relative/bin"], &[]).check(home).is_err());
        assert!(
            setup(&["/home/b/.rustup/../.ssh"], &[])
                .check(home)
                .is_err()
        );
    }

    #[test]
    fn a_variable_x100_sets_or_one_that_names_a_secret_is_refused() {
        let home = Path::new("/home/b");
        setup(
            &[],
            &[
                ("CARGO_HOME", "/home/b/.cargo"),
                ("RUSTUP_HOME", "/home/b/.rustup"),
                ("CARGO_INCREMENTAL", "0"),
            ],
        )
        .check(home)
        .unwrap();
        for (name, word) in [
            ("HOME", "set by x100"),
            ("path", "set by x100"),
            ("HTTPS_PROXY", "set by x100"),
            ("X100_ANYTHING", "set by x100"),
            ("CARGO_REGISTRY_TOKEN", "secret"),
            ("GH_TOKEN", "secret"),
            ("ANTHROPIC_API_KEY", "secret"),
            ("DB_PASSWORD", "secret"),
            ("1ABC", "not a variable"),
            ("A-B", "not a variable"),
        ] {
            let why = setup(&[], &[(name, "x")]).check(home).unwrap_err();
            assert!(why.contains(word), "{name}: {why}");
        }
    }

    const EVERY_CREDENTIAL: &[&str] = &[
        ".cargo/credentials",
        ".cargo/credentials.toml",
        ".git-credentials",
        ".config/git/credentials",
        ".config/gh",
        ".ssh",
        ".gnupg",
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".aws",
        ".docker/config.json",
        ".kube",
        ".claude",
        ".claude.json",
        ".codex",
        ".local/share/x100",
    ];

    #[test]
    fn every_credential_location_is_refused_itself_from_a_folder_that_holds_it_and_inside_it() {
        let home = Path::new("/home/b");
        for entry in EVERY_CREDENTIAL {
            let at = home.join(entry);
            let holder = at.parent().unwrap().to_owned();
            let inside = at.join("inside");
            for shown in [&at, &inside] {
                let why = setup(&[&shown.to_string_lossy()], &[])
                    .check(home)
                    .unwrap_err();
                assert!(
                    why.contains(&format!("would show {}, where credentials", at.display())),
                    "{}: {why}",
                    shown.display()
                );
            }
            let why = setup(&[&holder.to_string_lossy()], &[])
                .check(home)
                .unwrap_err();
            assert!(why.contains("where credentials are kept"), "{entry}: {why}");
        }
    }

    const EVERY_SECRET_WORD: &[&str] = &[
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "API_KEY",
        "APIKEY",
        "PRIVATE_KEY",
        "AUTH",
    ];

    #[test]
    fn every_secret_word_refuses_a_variable_that_holds_it() {
        let home = Path::new("/home/b");
        for word in EVERY_SECRET_WORD {
            for name in [
                format!("MY_{word}_X"),
                format!("my_{}_x", word.to_lowercase()),
            ] {
                let why = setup(&[], &[(&name, "x")]).check(home).unwrap_err();
                assert!(
                    why.contains(&format!("names a secret ({word})")),
                    "{name}: {why}"
                );
            }
        }
    }

    #[test]
    fn the_disk_a_connection_needs_grows_with_the_projects_live_connections() {
        let floor = ByteCount::gib(50);
        assert_eq!(disk_needed(floor, None, 7), floor);
        assert_eq!(
            disk_needed(floor, Some(ByteCount::gib(40)), 0),
            ByteCount::gib(90)
        );
        assert_eq!(
            disk_needed(floor, Some(ByteCount::gib(40)), 3),
            ByteCount::gib(210)
        );
    }
}
