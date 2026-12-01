//! What a project's sandboxes are given besides an agent's worktree: host paths shown read-only,
//! such as a toolchain and its package cache, the variables that tell the tools where those are,
//! and how much disk one agent's build may take. The builder's alone (R12).

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::capacity::ByteCount;
use crate::time::Timestamp;

/// The project's setup for its sandboxes. A project stored before R12 has none of it, which is
/// what every project had then: the daemon's `sandbox_programs` only, no variables, no reserve.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct SandboxSetup {
    /// Host paths every sandbox of the project shows read-only at the same path: each agent's,
    /// and the check command's and the objective's. Added to the daemon's `sandbox_programs`.
    #[serde(default)]
    pub show: Vec<PathBuf>,
    /// Variables every command in those sandboxes is given, on top of what the harness sets:
    /// `CARGO_HOME` and `RUSTUP_HOME` pointing at a toolchain shown above, for instance.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// How much disk one agent's build output may take. A driver of the project starts only
    /// while the disk has the daemon's floor free and this much again for it and for each of the
    /// project's live drivers, which may each be building. `None` reserves nothing.
    #[serde(default)]
    pub build_room: Option<ByteCount>,
}

/// A cargo target directory in an agent's worktree, sandbox home or sandbox `/tmp`, and how much
/// disk it takes. Found by what cargo writes in it, never by guessing at a folder's name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BuildDir {
    pub path: PathBuf,
    pub bytes: ByteCount,
}

/// What an agent's builds leave on the disk, as the daemon measured it after the agent's turn
/// (ADD-29): its cargo target directories, largest first. Recorded as a fact, so every client
/// shows the same figure, and a turn's input says to clean up once the total passes the daemon's
/// `build_output_cap`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BuildOutput {
    pub at: Timestamp,
    pub dirs: Vec<BuildDir>,
    /// The walk stopped at its bound, so the figures are least values.
    #[serde(default)]
    pub partial: bool,
}

impl BuildOutput {
    pub fn total(&self) -> ByteCount {
        ByteCount(self.dirs.iter().map(|d| d.bytes.0).sum())
    }

    /// The note that tells an agent its build output passed `cap`, naming each directory and
    /// what to do. `None` while it is under the cap or the cap is 0, which limits nothing.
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

/// Where credentials live under a home directory. A path shown to a sandbox may not be one of
/// these, inside one, or hold one: showing `~/.cargo` whole would show cargo's registry token.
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

/// Variables x100 or a harness sets itself in a sandbox, which a project may not replace.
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
    // A harness's own switches for what it sends besides the work, which x100 turns on.
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
    "DISABLE_TELEMETRY",
    "DO_NOT_TRACK",
    "DISABLE_ERROR_REPORTING",
    "CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY",
    "DISABLE_AUTOUPDATER",
    // The harness's compaction within a turn, the backstop to x100's own between turns.
    "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE",
    "DISABLE_AUTO_COMPACT",
];

/// Words in a variable's name that say it holds a secret. Agents never hold credentials, so a
/// project cannot hand one to them this way.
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
    /// Why the builder's setup cannot be used, in words for the builder, as far as it can be told
    /// without the file system. `home` is the builder's home directory.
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

    /// The variables as a command's environment.
    pub fn vars(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.env.iter().map(|(k, v)| (k.clone(), v.clone()))
    }
}

/// The credential location under `home` that showing `path` would show: one it is, one inside
/// it, or one it is inside.
pub fn shows_credentials(path: &Path, home: &Path) -> Option<PathBuf> {
    CREDENTIAL_PATHS
        .iter()
        .map(|c| home.join(c))
        .find(|c| c.starts_with(path) || path.starts_with(c))
}

/// The free disk a driver of a project needs before it starts: the daemon's floor, and the
/// project's build room for it and for each of the project's `live` drivers.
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

    /// Written out rather than read from `CREDENTIAL_PATHS`, so that an entry dropped there fails
    /// here.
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

    /// Written out rather than read from `SECRET_WORDS`, so that a word dropped there fails here.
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
    fn the_disk_a_driver_needs_grows_with_the_projects_live_drivers() {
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
