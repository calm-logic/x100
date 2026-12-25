use std::path::{Path, PathBuf};
use std::process::Command;

pub const PLAYWRIGHT: &str = "1.64.1";

const NODE_MIN_MAJOR: u32 = 18;

pub const LOCKS_CARGO_GOES_ON_WITHOUT: &[&str] =
    &[".package-cache", ".package-cache-mutate", ".global-cache"];

pub fn cargo_home(programs: &[PathBuf]) -> Option<&Path> {
    programs
        .iter()
        .find(|p| p.ends_with(".cargo/registry"))
        .and_then(|p| p.parent())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub root: PathBuf,
    pub version: (u32, u32, u32),
}

impl Node {
    pub fn at(root: &Path) -> Option<Node> {
        let bin = root.join("bin/node");
        if !executable(&bin) {
            return None;
        }
        let out = Command::new(&bin).arg("--version").output().ok()?;
        let version = parse_version(String::from_utf8_lossy(&out.stdout).trim())?;
        Some(Node {
            root: root.to_path_buf(),
            version,
        })
    }

    pub fn bin(&self) -> PathBuf {
        self.root.join("bin")
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        if self.root == Path::new("/usr") {
            return Vec::new();
        }
        crate::program_paths(&self.bin().join("node"))
    }

    pub fn version_text(&self) -> String {
        let (a, b, c) = self.version;
        format!("{a}.{b}.{c}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playwright {
    pub prefix: PathBuf,
    pub browsers: PathBuf,
}

impl Playwright {
    pub fn paths(&self) -> Vec<PathBuf> {
        vec![self.prefix.clone(), self.browsers.clone()]
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Toolchain {
    pub node: Option<Node>,
    pub playwright: Option<Playwright>,
}

impl Toolchain {
    pub fn paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        out.extend(self.node.iter().flat_map(Node::paths));
        out.extend(self.playwright.iter().flat_map(Playwright::paths));
        out
    }

    pub fn path_front(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(node) = &self.node {
            out.push(node.bin());
        }
        if let Some(p) = &self.playwright {
            out.push(p.prefix.join("bin"));
        }
        out
    }

    pub fn env(&self) -> Vec<(String, String)> {
        let Some(p) = &self.playwright else {
            return Vec::new();
        };
        let s = |p: &Path| p.display().to_string();
        vec![
            ("NODE_PATH".into(), s(&p.prefix.join("lib/node_modules"))),
            ("npm_config_prefix".into(), s(&p.prefix)),
            ("PLAYWRIGHT_BROWSERS_PATH".into(), s(&p.browsers)),
            ("PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD".into(), "1".into()),
        ]
    }

    pub fn note(&self) -> Option<String> {
        let node = self.node.as_ref().map(|n| {
            format!(
                "Node {} (with npm) is first on your PATH.",
                n.version_text()
            )
        });
        let playwright = self.playwright.as_ref().map(|_| {
            format!(
                "Playwright {PLAYWRIGHT} and its Chromium are installed. Do not download browsers. Pin this exact version."
            )
        });
        match (node, playwright) {
            (None, None) => None,
            (Some(n), None) => Some(n),
            (None, Some(p)) => Some(p),
            (Some(n), Some(p)) => Some(format!("{n} {p}")),
        }
    }
}

fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let mut it = s.strip_prefix('v')?.split('.');
    let mut next = || it.next()?.parse().ok();
    Some((next()?, next()?, next()?))
}

fn executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub fn find_node(path: Option<&std::ffi::OsStr>, nvm: Option<&Path>) -> Option<Node> {
    let mut found: Vec<Node> = Vec::new();
    for dir in path.into_iter().flat_map(std::env::split_paths) {
        let bin = dir.join("node");
        let Some(root) = bin
            .canonicalize()
            .ok()
            .and_then(|real| real.parent()?.parent().map(Path::to_path_buf))
        else {
            continue;
        };
        if found.iter().any(|n| n.root == root) {
            continue;
        }
        if let Some(n) = Node::at(&root) {
            found.push(n);
        }
    }
    if let Some(versions) = nvm.map(|d| d.join("versions/node"))
        && let Ok(entries) = std::fs::read_dir(versions)
    {
        for e in entries.flatten() {
            let root = e.path();
            let Some(version) = e.file_name().to_str().and_then(parse_version) else {
                continue;
            };
            if executable(&root.join("bin/node")) {
                found.push(Node { root, version });
            }
        }
    }
    found.retain(|n| n.version.0 >= NODE_MIN_MAJOR);
    found
        .into_iter()
        .max_by_key(|n| (n.version.0 % 2 == 0, n.version))
}

pub fn nvm_dir(home: Option<&Path>) -> Option<PathBuf> {
    std::env::var_os("NVM_DIR")
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join(".nvm")))
}

fn cache_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        return home.join("Library/Caches");
    }
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".cache"))
}

pub fn browsers_dir(home: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PLAYWRIGHT_BROWSERS_PATH")
        && !p.is_empty()
        && p != "0"
    {
        return Some(PathBuf::from(p));
    }
    Some(cache_dir(home?).join("ms-playwright"))
}

pub fn toolchain_dir(home: Option<&Path>) -> Option<PathBuf> {
    Some(cache_dir(home?).join("x100/toolchain"))
}

pub fn playwright_at(prefix: &Path, browsers: &Path) -> Option<Playwright> {
    let modules = prefix.join("lib/node_modules");
    for package in ["playwright", "@playwright/test"] {
        let version = package_version(&modules.join(package))?;
        if version != PLAYWRIGHT {
            return None;
        }
    }
    let core = [
        modules.join("playwright/node_modules/playwright-core"),
        modules.join("playwright-core"),
    ]
    .into_iter()
    .find(|d| d.join("browsers.json").is_file())?;
    let listed: serde_json::Value =
        serde_json::from_slice(&std::fs::read(core.join("browsers.json")).ok()?).ok()?;
    let needed: Vec<String> = listed["browsers"]
        .as_array()?
        .iter()
        .filter_map(|b| {
            let name = b["name"].as_str()?;
            if !matches!(name, "chromium" | "chromium-headless-shell") {
                return None;
            }
            Some(format!(
                "{}-{}",
                name.replace('-', "_"),
                b["revision"].as_str()?
            ))
        })
        .collect();
    (needed.len() == 2
        && needed
            .iter()
            .all(|d| browsers.join(d).join("INSTALLATION_COMPLETE").is_file()))
    .then(|| Playwright {
        prefix: prefix.to_path_buf(),
        browsers: browsers.to_path_buf(),
    })
}

fn package_version(dir: &Path) -> Option<String> {
    let v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("package.json")).ok()?).ok()?;
    v["version"].as_str().map(str::to_owned)
}

pub fn playwright_prefix(dir: &Path) -> PathBuf {
    dir.join(format!("playwright-{PLAYWRIGHT}"))
}

pub fn prepare_playwright(dir: &Path, node: &Node, browsers: &Path) -> Result<Playwright, String> {
    let prefix = playwright_prefix(dir);
    if let Some(ready) = playwright_at(&prefix, browsers) {
        return Ok(ready);
    }
    let path = {
        let mut p = vec![node.bin()];
        p.extend(
            std::env::var_os("PATH")
                .iter()
                .flat_map(std::env::split_paths),
        );
        std::env::join_paths(p).map_err(|e| e.to_string())?
    };
    let run = |what: &str, cmd: &mut Command| -> Result<(), String> {
        let out = cmd
            .env("PATH", &path)
            .env("PLAYWRIGHT_BROWSERS_PATH", browsers)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("{what}: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = said.lines().rev().take(5).collect();
        Err(format!(
            "{what} failed ({}): {}",
            out.status,
            tail.into_iter().rev().collect::<Vec<_>>().join(" / ")
        ))
    };
    let cli = prefix.join("lib/node_modules/playwright/cli.js");
    let installed = || {
        cli.is_file()
            && package_version(&prefix.join("lib/node_modules/@playwright/test")).as_deref()
                == Some(PLAYWRIGHT)
            && package_version(&prefix.join("lib/node_modules/playwright")).as_deref()
                == Some(PLAYWRIGHT)
    };
    if !installed() {
        std::fs::create_dir_all(dir).map_err(|e| format!("making {}: {e}", dir.display()))?;
        let part = dir.join(format!(".part-{PLAYWRIGHT}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&part);
        run(
            "installing Playwright with npm",
            Command::new(node.bin().join("npm"))
                .args(["install", "--global", "--prefix"])
                .arg(&part)
                .args([
                    "--ignore-scripts",
                    "--no-audit",
                    "--no-fund",
                    "--loglevel=error",
                ])
                .arg(format!("playwright@{PLAYWRIGHT}"))
                .arg(format!("@playwright/test@{PLAYWRIGHT}")),
        )?;
        if installed() {
            let _ = std::fs::remove_dir_all(&part);
        } else {
            let _ = std::fs::remove_dir_all(&prefix);
            let moved = std::fs::rename(&part, &prefix);
            let _ = std::fs::remove_dir_all(&part);
            if !installed() {
                moved.map_err(|e| format!("moving {} into place: {e}", part.display()))?;
            }
        }
    }
    std::fs::create_dir_all(browsers).map_err(|e| format!("making {}: {e}", browsers.display()))?;
    run(
        "installing Playwright's Chromium",
        Command::new(node.bin().join("node"))
            .arg(&cli)
            .args(["install", "chromium"]),
    )?;
    playwright_at(&prefix, browsers).ok_or_else(|| {
        format!(
            "Playwright {PLAYWRIGHT} was installed in {} but its Chromium is not complete in {}",
            prefix.display(),
            browsers.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_node(root: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(root.join("bin")).unwrap();
        let node = root.join("bin/node");
        std::fs::write(&node, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn the_newest_long_term_node_is_chosen_over_an_older_default_and_a_newer_odd_one() {
        let home = tempfile::tempdir().unwrap();
        let versions = home.path().join(".nvm/versions/node");
        for v in ["v14.18.3", "v22.14.0", "v24.22.0", "v25.1.0", "v16.20.2"] {
            fake_node(&versions.join(v));
        }
        fake_node(&versions.join("system"));
        let nvm = home.path().join(".nvm");
        let node = find_node(None, Some(&nvm)).expect("a node");
        assert_eq!(node.root, versions.join("v24.22.0"));
        assert_eq!(node.version_text(), "24.22.0");

        let old = tempfile::tempdir().unwrap();
        fake_node(&old.path().join(".nvm/versions/node/v14.18.3"));
        let old_nvm = old.path().join(".nvm");
        assert_eq!(
            find_node(None, Some(&old_nvm)),
            None,
            "too old for Playwright"
        );
    }

    #[test]
    fn a_playwright_is_ready_only_of_the_pinned_version_with_both_chromium_builds_complete() {
        let base = tempfile::tempdir().unwrap();
        let prefix = playwright_prefix(base.path());
        let browsers = base.path().join("browsers");
        let modules = prefix.join("lib/node_modules");
        let package = |dir: &Path, version: &str| {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(
                dir.join("package.json"),
                format!("{{\"version\":\"{version}\"}}"),
            )
            .unwrap();
        };
        package(&modules.join("playwright"), PLAYWRIGHT);
        package(&modules.join("@playwright/test"), PLAYWRIGHT);
        let core = modules.join("playwright/node_modules/playwright-core");
        std::fs::create_dir_all(&core).unwrap();
        std::fs::write(
            core.join("browsers.json"),
            r#"{"browsers":[{"name":"chromium","revision":"1248"},
                {"name":"chromium-headless-shell","revision":"1248"},
                {"name":"firefox","revision":"1500"}]}"#,
        )
        .unwrap();
        let complete = |d: &str| {
            std::fs::create_dir_all(browsers.join(d)).unwrap();
            std::fs::write(browsers.join(d).join("INSTALLATION_COMPLETE"), "").unwrap();
        };
        complete("chromium-1248");
        assert_eq!(playwright_at(&prefix, &browsers), None, "no headless shell");
        complete("chromium_headless_shell-1248");
        let ready = playwright_at(&prefix, &browsers).expect("ready");
        assert_eq!(ready.prefix, prefix);

        package(&modules.join("@playwright/test"), "1.20.2");
        assert_eq!(playwright_at(&prefix, &browsers), None, "another version");
    }

    #[test]
    fn the_note_names_what_is_there_and_nothing_when_nothing_is() {
        assert_eq!(Toolchain::default().note(), None);
        let node = Node {
            root: "/opt/node".into(),
            version: (24, 22, 0),
        };
        let only_node = Toolchain {
            node: Some(node.clone()),
            playwright: None,
        };
        assert_eq!(
            only_node.note().unwrap(),
            "Node 24.22.0 (with npm) is first on your PATH."
        );
        assert!(only_node.env().is_empty());
        let both = Toolchain {
            node: Some(node),
            playwright: Some(Playwright {
                prefix: "/x/playwright".into(),
                browsers: "/b".into(),
            }),
        };
        let note = both.note().unwrap();
        assert!(
            note.contains("Node 24.22.0") && note.contains(PLAYWRIGHT),
            "{note}"
        );
        assert!(note.contains("Do not download browsers"), "{note}");
        let system = Node {
            root: "/usr".into(),
            version: (22, 0, 0),
        };
        assert!(
            system.paths().is_empty(),
            "the system's /usr is never shown over a sandbox's"
        );
        assert_eq!(
            both.path_front(),
            vec![PathBuf::from("/opt/node/bin"), "/x/playwright/bin".into()]
        );
    }
}
