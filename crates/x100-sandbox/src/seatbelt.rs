use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::process::Command;

use crate::{
    Access, Backend, CommandLine, Enter, Error, Layout, Mount, Sandbox, SandboxSpec, Source, io,
    mounts,
};

pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

const SYSTEM_TREES: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/System",
    "/Library/Developer",
    "/Applications/Xcode.app",
    "/opt/homebrew",
    "/private/etc",
    "/private/var/db/timezone",
    "/private/var/db/dyld",
    "/private/var/select",
];

const SYSTEM_FILES: &[&str] = &[
    "/private/var/db/xcode_select_link",
    "/Library/Preferences/com.apple.dt.Xcode.plist",
    "/dev/null",
    "/dev/zero",
    "/dev/random",
    "/dev/urandom",
    "/dev/tty",
    "/dev/dtracehelper",
];

const SYSTEM_LINKS: &[&str] = &["/tmp", "/var", "/etc"];

const DEVICES_WRITTEN: &[&str] = &["/dev/null", "/dev/tty", "/dev/dtracehelper"];

const SEARCH_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

#[derive(Debug, Clone)]
pub struct Seatbelt {
    pub helper: PathBuf,
}

impl Seatbelt {
    pub fn new(helper: impl Into<PathBuf>) -> Self {
        Self {
            helper: helper.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Profile {
    pub text: String,
    pub params: Vec<(String, String)>,
}

#[derive(Default)]
struct Rules {
    text: String,
    params: Vec<(String, String)>,
}

impl Rules {
    fn rule(&mut self, verdict: &str, ops: &str, filter: &str, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let mut filters = Vec::new();
        for p in paths {
            let name = format!("P{}", self.params.len());
            filters.push(filter.replace("{}", &format!("(param \"{name}\")")));
            self.params.push((name, p.display().to_string()));
        }
        self.text
            .push_str(&format!("({verdict} {ops}\n  {})\n", filters.join("\n  ")));
    }
}

fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn ancestors<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = paths
        .into_iter()
        .flat_map(|p| p.ancestors().skip(1).map(Path::to_path_buf))
        .collect();
    out.sort();
    out.dedup();
    out
}

fn existing(paths: &[&str]) -> Vec<PathBuf> {
    paths
        .iter()
        .map(PathBuf::from)
        .filter(|p| p.symlink_metadata().is_ok())
        .collect()
}

pub(crate) fn profile(spec: &SandboxSpec, layout: &Layout, helper: &Path) -> Profile {
    let mut r = Rules::default();
    r.text.push_str(
        "(version 1)\n(deny default)\n(import \"system.sb\")\n\
         (allow process-fork process-exec)\n(allow signal (target same-sandbox))\n",
    );
    let trees = existing(SYSTEM_TREES);
    let files = existing(SYSTEM_FILES);

    let mut read = vec![real(helper)];
    let mut write = Vec::new();
    let mut hidden = Vec::new();
    let mut named = vec![helper.to_path_buf()];
    for m in mounts(spec, layout)
        .into_iter()
        .chain([Mount::read_write(&layout.tmp)])
    {
        let at = real(&m.path);
        named.extend([m.path.clone(), at.clone()]);
        match (&m.source, m.access) {
            (Source::Nothing, _) => hidden.push(at),
            (_, Access::ReadOnly) => read.push(at),
            (_, Access::ReadWrite) => write.push(at),
        }
    }
    let mut metadata = ancestors(named.iter().chain(&trees).chain(&files));
    metadata.extend(named.into_iter().filter(|p| p.is_symlink()));
    metadata.extend(existing(SYSTEM_LINKS));
    metadata.sort();
    metadata.dedup();

    r.rule("allow", "file-read*", "(subpath {})", &trees);
    r.rule("allow", "file-read*", "(literal {})", &files);
    r.rule(
        "allow",
        "file-write-data",
        "(literal {})",
        &existing(DEVICES_WRITTEN),
    );
    r.rule("allow", "file-read-metadata", "(literal {})", &metadata);
    r.rule(
        "allow",
        "file-read-metadata",
        "(subpath {})",
        &[real(&spec.dir.join("processes"))],
    );
    r.rule("allow", "file-read*", "(subpath {})", &read);
    r.rule("allow", "file-read* file-write*", "(subpath {})", &write);
    r.rule(
        "allow",
        "network-bind network-inbound",
        "(local unix-socket (subpath {}))",
        &write,
    );
    r.rule(
        "allow",
        "network-outbound",
        "(remote unix-socket (subpath {}))",
        &write,
    );
    r.rule("deny", "file-read* file-write*", "(subpath {})", &hidden);
    Profile {
        text: r.text,
        params: r.params,
    }
}

fn refuse(spec: &SandboxSpec) -> Result<(), Error> {
    if let Some(m) = spec
        .paths
        .iter()
        .find(|m| matches!(m.source, Source::Host(_)))
    {
        return Err(Error::Spec(format!(
            "{} would be shown from another place, which Seatbelt cannot do: a path can only be \
             allowed or denied where it is",
            m.path.display()
        )));
    }
    if spec.network || !spec.endpoints.is_empty() {
        return Err(Error::Spec(
            "Seatbelt does not give a sandbox the network or addresses of the host yet".into(),
        ));
    }
    Ok(())
}

fn developer_bin() -> Option<PathBuf> {
    let out = std::process::Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .output()
        .ok()?;
    let dir = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim());
    let bin = dir.join("usr/bin");
    bin.join("git").is_file().then_some(bin)
}

fn prefix(file: &Path, profile: &Profile, tmp: &Path, developer: Option<&Path>) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec![SANDBOX_EXEC.into(), "-f".into(), file.into()];
    for (k, v) in &profile.params {
        a.push("-D".into());
        a.push(format!("{k}={v}").into());
    }
    let setup = match developer {
        Some(_) => format!(
            "export TMPDIR=\"$1\" PATH=\"$2:${{PATH:-{SEARCH_PATH}}}\"; shift 2; exec \"$@\""
        ),
        None => "export TMPDIR=\"$1\"; shift; exec \"$@\"".to_owned(),
    };
    a.extend([
        "/bin/sh".into(),
        "-c".into(),
        setup.into(),
        "x100-sandbox".into(),
    ]);
    let mut tmp = tmp.as_os_str().to_owned();
    tmp.push("/");
    a.push(tmp);
    if let Some(d) = developer {
        a.push(d.into());
    }
    a
}

#[async_trait]
impl Backend for Seatbelt {
    async fn create(&self, spec: SandboxSpec) -> Result<Sandbox, Error> {
        refuse(&spec)?;
        if !Path::new(SANDBOX_EXEC).is_file() {
            return Err(Error::Spec(format!(
                "{SANDBOX_EXEC} is not on this machine, so no sandbox can be made"
            )));
        }
        let layout = Layout::make(&spec)?;
        let made = profile(&spec, &layout, &self.helper);
        let own = spec.dir.join("seatbelt");
        std::fs::create_dir_all(&own).map_err(io(format!("making {}", own.display())))?;
        let file = own.join("profile.sb");
        std::fs::write(&file, &made.text).map_err(io(format!("writing {}", file.display())))?;
        let enter = Enterer {
            prefix: prefix(&file, &made, &real(&layout.tmp), developer_bin().as_deref()),
        };
        let line = enter.command(CommandLine {
            program: self.helper.clone(),
            args: vec!["tunnel".into()],
        });
        let anchor = Command::new(&line.program)
            .args(&line.args)
            .env_clear()
            .env("PATH", SEARCH_PATH)
            .current_dir(&spec.worktree)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(io(format!("starting {SANDBOX_EXEC}")))?;
        Sandbox::assemble(
            spec,
            layout,
            Arc::new(enter),
            anchor,
            Duration::from_secs(10),
        )
        .await
    }
}

struct Enterer {
    prefix: Vec<OsString>,
}

impl Enter for Enterer {
    fn command(&self, line: CommandLine) -> CommandLine {
        let mut args: Vec<OsString> = self.prefix[1..].to_vec();
        args.push(line.program.into_os_string());
        args.extend(line.args);
        CommandLine {
            program: PathBuf::from(&self.prefix[0]),
            args,
        }
    }

    fn teardown(&self) -> Option<std::process::Command> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec_in(base: &Path) -> SandboxSpec {
        let work = base.join("work");
        std::fs::create_dir_all(&work).unwrap();
        SandboxSpec {
            name: "seatbelt-test".into(),
            dir: base.join("sb"),
            worktree: work,
            programs: Vec::new(),
            paths: Vec::new(),
            endpoints: Vec::new(),
            network: false,
        }
    }

    fn name_of<'a>(made: &'a Profile, path: &Path) -> &'a str {
        let path = real(path).display().to_string();
        made.params
            .iter()
            .find(|(_, v)| *v == path)
            .map(|(k, _)| k.as_str())
            .unwrap_or_else(|| panic!("{path} is not a parameter: {made:?}"))
    }

    #[test]
    fn no_path_is_pasted_into_the_profile_text() {
        let base = tempfile::tempdir().unwrap();
        let odd = base.path().join("a\") (allow default) (\"b");
        std::fs::create_dir_all(&odd).unwrap();
        let mut spec = spec_in(base.path());
        spec.paths = vec![Mount::read_only(&odd)];
        let layout = Layout::make(&spec).unwrap();
        let made = profile(&spec, &layout, Path::new("/usr/bin/true"));
        assert!(!made.text.contains("allow default"), "{}", made.text);
        assert!(!made.text.contains('/'), "{}", made.text);
        name_of(&made, &odd);
    }

    #[test]
    fn a_hidden_path_is_denied_after_everything_is_allowed() {
        let base = tempfile::tempdir().unwrap();
        let secret = base.path().join("work/secret");
        std::fs::create_dir_all(&secret).unwrap();
        let mut spec = spec_in(base.path());
        spec.paths = vec![Mount::hidden(&secret)];
        let layout = Layout::make(&spec).unwrap();
        let made = profile(&spec, &layout, Path::new("/usr/bin/true"));
        let deny = made.text.find("(deny file-read* file-write*").unwrap();
        assert!(made.text.rfind("(allow").unwrap() < deny, "{}", made.text);
        let name = name_of(&made, &secret);
        assert!(
            made.text[deny..].contains(&format!("\"{name}\"")),
            "{}",
            made.text
        );
    }

    #[test]
    fn the_worktree_home_and_tmp_are_writable_and_a_shown_path_only_readable() {
        let base = tempfile::tempdir().unwrap();
        let shown = base.path().join("shown");
        std::fs::create_dir_all(&shown).unwrap();
        let mut spec = spec_in(base.path());
        spec.paths = vec![Mount::read_only(&shown)];
        let layout = Layout::make(&spec).unwrap();
        let made = profile(&spec, &layout, Path::new("/usr/bin/true"));
        let writable = made.text.find("(allow file-read* file-write*").unwrap();
        for p in [&spec.worktree, &layout.home, &layout.tmp] {
            let at = made
                .text
                .find(&format!("\"{}\"", name_of(&made, p)))
                .unwrap();
            assert!(
                at > writable,
                "{} is not writable: {}",
                p.display(),
                made.text
            );
        }
        let at = made
            .text
            .find(&format!("\"{}\"", name_of(&made, &shown)))
            .unwrap();
        assert!(at < writable, "{}", made.text);
    }

    #[test]
    fn a_path_shown_from_another_place_is_refused() {
        let base = tempfile::tempdir().unwrap();
        let mut spec = spec_in(base.path());
        spec.paths = vec![Mount::bound(
            base.path(),
            "/x100/orchestration",
            Access::ReadWrite,
        )];
        let refused = refuse(&spec).unwrap_err().to_string();
        assert!(refused.contains("/x100/orchestration"), "{refused}");
    }

    #[test]
    fn the_network_is_refused_until_it_is_built() {
        let base = tempfile::tempdir().unwrap();
        let spec = SandboxSpec {
            network: true,
            ..spec_in(base.path())
        };
        assert!(refuse(&spec).is_err());
        let spec = SandboxSpec {
            endpoints: vec!["127.0.0.1:9".parse().unwrap()],
            ..spec_in(base.path())
        };
        assert!(refuse(&spec).is_err());
    }

    #[test]
    fn metadata_is_allowed_on_the_ancestors_of_what_is_shown_only() {
        let shown = [PathBuf::from("/a/b/c"), PathBuf::from("/a/d")];
        assert_eq!(
            ancestors(&shown),
            ["/", "/a", "/a/b"].map(PathBuf::from).to_vec()
        );
    }
}
