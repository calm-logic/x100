mod blob;
mod branch;
mod history;
mod private;
mod private_ref;
mod review;
mod snapshot;
mod stage;

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, LazyLock, Mutex};

use x100_core::git::CommitId;
use x100_core::id::{AgentId, RunId};
use x100_core::project::{Added, Opened};

use crate::error::{Error, Result, io};

pub use blob::Entry;
pub use branch::MergeOutcome;
pub use private::{Layout, Private, Synced};
pub use review::{CredentialFiles, DiffPage, Landed, Prepared};
pub use snapshot::{Change, ChangeKind, Diff, Undone};

pub(super) type PathLocks = Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>;

static WORKTREE_LOCKS: LazyLock<PathLocks> = LazyLock::new(Default::default);

pub(super) fn path_lock(locks: &PathLocks, path: &Path) -> Arc<Mutex<()>> {
    let key = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut map = locks.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(map.entry(key).or_default())
}

fn common_git_dir(project: &Path) -> PathBuf {
    let dot_git = project.join(".git");
    let admin = match fs::read_to_string(&dot_git) {
        Ok(text) => match text.trim().strip_prefix("gitdir:") {
            Some(raw) => project.join(raw.trim()),
            None => return project.to_path_buf(),
        },
        Err(_) if dot_git.is_dir() => dot_git,
        Err(_) => return project.to_path_buf(),
    };
    match fs::read_to_string(admin.join("commondir")) {
        Ok(rel) => admin.join(rel.trim()),
        Err(_) => admin,
    }
}

#[derive(Debug, Clone)]
pub struct Git {
    project: PathBuf,
}

pub fn short_id(id: impl std::fmt::Display) -> String {
    let s = id.to_string().to_ascii_lowercase();
    s[s.len().saturating_sub(10)..].to_owned()
}

pub(crate) const SOCKET_PATH_MAX: usize = if cfg!(target_os = "macos") { 103 } else { 107 };

pub const TEST_SOCKET: &str = "target/tmp/.tmpXXXXXX/data/x100d.sock";

pub fn socket_room(worktree: &Path) -> Option<String> {
    let socket = worktree.join(TEST_SOCKET);
    let len = socket.as_os_str().len();
    (len > SOCKET_PATH_MAX).then(|| {
        format!(
            "The worktree {} is {} bytes deep, so a Unix socket a test makes under it, such as \
             {} ({len} bytes), is longer than the {SOCKET_PATH_MAX} bytes a socket's path may \
             have and cannot be bound. Make sockets under a shorter directory such as /tmp, or \
             move the project to a shorter folder.",
            worktree.display(),
            worktree.as_os_str().len(),
            socket.display(),
        )
    })
}

impl Git {
    pub fn new(project: impl Into<PathBuf>) -> Self {
        Self {
            project: project.into(),
        }
    }

    pub(super) fn locking_worktrees<T>(&self, f: impl FnOnce() -> T) -> T {
        let lock = path_lock(&WORKTREE_LOCKS, &common_git_dir(&self.project));
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        f()
    }

    pub fn project_dir(&self) -> &Path {
        &self.project
    }

    pub(crate) fn worktrees_dir(&self) -> PathBuf {
        self.project.join(".x100").join("worktrees")
    }

    pub fn worktree_path(&self, agent: AgentId) -> PathBuf {
        self.worktrees_dir().join(short_id(agent))
    }

    pub fn run_worktree_path(&self, agent: AgentId, run: RunId) -> PathBuf {
        self.worktrees_dir()
            .join(format!("{}-{}", short_id(agent), short_id(run)))
    }

    pub fn worktrees_of(&self, agent: AgentId) -> Vec<PathBuf> {
        let own = short_id(agent);
        let mut out = Vec::new();
        for entry in fs::read_dir(self.worktrees_dir())
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if (name == own || name.strip_prefix(&own).is_some_and(|r| r.starts_with('-')))
                && entry.file_type().is_ok_and(|t| t.is_dir())
            {
                out.push(entry.path());
            }
        }
        out.sort();
        out
    }

    pub fn prepare(&self) -> Result<Vec<Added>> {
        Ok(self.prepare_holding()?.0)
    }

    pub fn prepare_holding(&self) -> Result<(Vec<Added>, bool)> {
        let mut added = Vec::new();
        fs::create_dir_all(&self.project).map_err(io(&self.project))?;
        let files = fs::read_dir(&self.project)
            .map_err(io(&self.project))?
            .filter_map(std::result::Result::ok)
            .any(|e| e.file_name() != ".git" && e.file_name() != ".x100");
        let committed = self.project.join(".git").exists()
            && run(&self.project, ["rev-parse", "--verify", "-q", "HEAD"], &[]).is_ok();
        let held = files || committed;
        if !self.project.join(".git").exists() {
            run(&self.project, ["init", "-q", "-b", "main"], &[])?;
            added.push(Added::Repository);
        }
        if self.exclude_x100()? {
            added.push(Added::Excluded);
        }
        if run(&self.project, ["rev-parse", "--verify", "-q", "HEAD"], &[]).is_err() {
            add_all(&self.project, &[], &[])?;
            run(
                &self.project,
                [
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    "x100: the project as it was",
                ],
                &[],
            )?;
            let first = out(&self.project, ["rev-parse", "HEAD"], &[])?;
            added.push(Added::FirstCommit(CommitId(first)));
        }
        Ok((added, held))
    }

    pub fn opened(&self, added: Vec<Added>, held: bool) -> Result<Opened> {
        let branch = self.current_branch(&self.project)?;
        let head = self.resolve("HEAD")?;
        let branches = out(
            &self.project,
            ["for-each-ref", "--format=%(refname)", "refs/heads/"],
            &[],
        )?
        .lines()
        .filter(|l| !l.starts_with("refs/heads/x100/"))
        .count() as u32;
        let remotes = out(&self.project, ["remote"], &[])?
            .lines()
            .map(str::to_owned)
            .collect();
        Ok(Opened {
            branch,
            head,
            branches,
            remotes,
            added,
            held,
        })
    }

    fn exclude_x100(&self) -> Result<bool> {
        let common = out(
            &self.project,
            ["rev-parse", "--path-format=absolute", "--git-common-dir"],
            &[],
        )?;
        let file = PathBuf::from(common).join("info").join("exclude");
        let current = fs::read_to_string(&file).unwrap_or_default();
        if current.lines().any(|l| l.trim() == ".x100/") {
            return Ok(false);
        }
        let parent = file.parent().expect("the exclude file has a directory");
        fs::create_dir_all(parent).map_err(io(parent))?;
        let sep = if current.is_empty() || current.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        fs::write(&file, format!("{current}{sep}.x100/\n")).map_err(io(&file))?;
        Ok(true)
    }

    pub fn current_branch(&self, dir: &Path) -> Result<String> {
        out(dir, ["symbolic-ref", "--short", "HEAD"], &[])
    }

    pub fn resolve(&self, rev: &str) -> Result<CommitId> {
        self.sync_in();
        self.resolve_now(rev)
    }

    fn resolve_now(&self, rev: &str) -> Result<CommitId> {
        name_ok(rev)?;
        let spec = format!("{rev}^{{commit}}");
        out(&self.project, ["rev-parse", "--verify", &spec], &[]).map(CommitId)
    }

    pub fn committed_text(&self, rev: &str, path: &str) -> Result<Option<String>> {
        self.sync_in();
        self.committed_text_now(rev, path)
    }

    fn committed_text_now(&self, rev: &str, path: &str) -> Result<Option<String>> {
        name_ok(rev)?;
        name_ok(path)?;
        let spec = format!("{rev}:{path}");
        let o = run_raw(&self.project, ["cat-file", "blob", &spec], &[])?;
        Ok(o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).into_owned()))
    }

    pub fn files_under(&self, rev: &str, dir: &str) -> Result<Vec<String>> {
        self.sync_in();
        name_ok(rev)?;
        name_ok(dir)?;
        let listed = out(&self.project, ["ls-tree", "-r", "-z", rev, "--", dir], &[])?;
        Ok(listed
            .split('\0')
            .filter_map(|entry| entry.split_once('\t'))
            .filter(|(meta, _)| meta.starts_with("100644 ") || meta.starts_with("100755 "))
            .map(|(_, path)| path.to_owned())
            .collect())
    }

    pub fn merge_base(&self, a: &str, b: &str) -> Result<CommitId> {
        self.sync_in();
        self.merge_base_now(a, b)
    }

    fn merge_base_now(&self, a: &str, b: &str) -> Result<CommitId> {
        name_ok(a)?;
        name_ok(b)?;
        out(&self.project, ["merge-base", a, b], &[]).map(CommitId)
    }
}

fn name_ok(name: &str) -> Result<()> {
    if name.is_empty() || name.starts_with('-') || name.contains('\0') {
        return Err(Error::BadName(name.to_owned()));
    }
    Ok(())
}

const IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "x100"),
    ("GIT_AUTHOR_EMAIL", "x100@localhost"),
    ("GIT_COMMITTER_NAME", "x100"),
    ("GIT_COMMITTER_EMAIL", "x100@localhost"),
];

fn command<I, S>(dir: &Path, args: I, env: &[(&str, &OsStr)]) -> Command
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(dir)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env("GIT_MERGE_AUTOEDIT", "no");
    if let Some(parent) = dir.parent().filter(|_| dir.is_absolute()) {
        c.env("GIT_CEILING_DIRECTORIES", parent);
    }
    for (k, v) in IDENTITY {
        c.env(k, v);
    }
    if dir.is_absolute()
        && let Some(view) = private::in_place_view(dir)
    {
        for (k, v) in view {
            c.env(k, v);
        }
    }
    for (k, v) in env {
        c.env(k, v);
    }
    c
}

pub(super) fn started(command: &mut Command) -> std::io::Result<std::process::Child> {
    let _starting = x100_core::starting::brief();
    command.spawn()
}

fn run_raw<I, S>(dir: &Path, args: I, env: &[(&str, &OsStr)]) -> Result<Output>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut c = command(dir, args, env);
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    started(&mut c)
        .and_then(std::process::Child::wait_with_output)
        .map_err(io(dir))
}

fn run_up_to<I, S>(dir: &Path, args: I, most: usize) -> Result<Option<Vec<u8>>>
where
    I: IntoIterator<Item = S> + Clone,
    S: AsRef<OsStr>,
{
    let mut c = command(dir, args.clone(), &[]);
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = started(&mut c).map_err(io(dir))?;
    let mut stdout = child.stdout.take().expect("the output is piped");
    let mut stderr = child.stderr.take().expect("the errors are piped");
    let mut said_out = Vec::new();
    let mut errors = Vec::new();
    let (read, drained) = std::thread::scope(|scope| {
        let draining = scope.spawn(|| {
            stderr.by_ref().take(64 * 1024).read_to_end(&mut errors)?;
            std::io::copy(&mut stderr, &mut std::io::sink())
        });
        let read = stdout
            .by_ref()
            .take(most as u64 + 1)
            .read_to_end(&mut said_out);
        if read.is_err() || said_out.len() > most {
            let _ = child.kill();
        }
        drop(stdout);
        (read, draining.join().expect("reading Git diagnostics"))
    });
    let status = child.wait().map_err(io(dir))?;
    drained.map_err(io(dir))?;
    read.map_err(io(dir))?;
    if said_out.len() > most {
        return Ok(None);
    }
    if status.success() {
        return Ok(Some(said_out));
    }
    Err(Error::Git {
        args: describe(args),
        said: said(&Output {
            status,
            stdout: vec![],
            stderr: errors,
        }),
    })
}

fn describe<I, S>(args: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let line = args
        .into_iter()
        .map(|a| a.as_ref().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    cut_urls(&line)
}

pub(crate) fn said(o: &Output) -> String {
    let text = [&o.stderr, &o.stdout]
        .iter()
        .map(|b| String::from_utf8_lossy(b).trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() {
        return format!("it said nothing ({})", o.status);
    }
    cut_urls(&text)
}

pub(crate) fn cut_urls(text: &str) -> String {
    text.split_inclusive(char::is_whitespace)
        .map(|piece| {
            let word = piece.trim_end();
            let space = &piece[word.len()..];
            let Some((scheme, rest)) = word.split_once("://") else {
                return piece.to_owned();
            };
            let (authority, path) = match rest.find('/') {
                Some(i) => rest.split_at(i),
                None => (rest, ""),
            };
            let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            format!(
                "{scheme}://{host}{}{space}",
                x100_core::action::cut_secrets(path)
            )
        })
        .collect()
}

pub(crate) const LEFT_OUT: &[&str] = &[
    "**/node_modules/**",
    "**/bower_components/**",
    "**/target/**",
    "**/.venv/**",
    "**/venv/**",
    "**/__pycache__/**",
    "**/*.pyc",
    "**/.pytest_cache/**",
    "**/.mypy_cache/**",
    "**/.ruff_cache/**",
    "**/.tox/**",
    "**/dist/**",
    "**/.next/**",
    "**/.nuxt/**",
    "**/.svelte-kit/**",
    "**/.turbo/**",
    "**/.parcel-cache/**",
    "**/.gradle/**",
    "**/coverage/**",
    "**/playwright-report/**",
    "**/test-results/**",
    "build/**",
    "**/.claude/scheduled_tasks.lock",
    "**/.claude/scheduled_tasks.json",
    "**/.claude/agent-registry.json",
    "**/.claude/first-run",
    "**/.claude/worktrees/**",
    "**/.claude/checkpoints/**",
    "**/.claude/mailbox/**",
    "**/.claude/routines/.state/**",
];

const UNBORN_NESTED: &str = "does not have a commit checked out";

fn add_all(dir: &Path, only: &[String], env: &[(&str, &OsStr)]) -> Result<()> {
    match add_all_excluding(dir, only, env, &[]) {
        Ok(()) => Ok(()),
        Err(err) => {
            let empty = unborn_nested(dir, env, &err)?;
            if empty.is_empty() {
                return Err(err);
            }
            add_all_excluding(dir, only, env, &empty)
        }
    }
}

fn add_all_excluding(
    dir: &Path,
    only: &[String],
    env: &[(&str, &OsStr)],
    exclude: &[Vec<u8>],
) -> Result<()> {
    let mut args: Vec<OsString> = vec!["add".into(), "-A".into(), "--".into()];
    if only.is_empty() {
        args.push(".".into());
    }
    args.extend(
        only.iter()
            .map(|p| OsString::from(format!(":(literal){p}"))),
    );
    args.extend(
        LEFT_OUT
            .iter()
            .map(|p| OsString::from(format!(":(exclude,glob){p}"))),
    );
    for path in exclude {
        let mut spec = b":(exclude,literal)".to_vec();
        spec.extend(path);
        args.push(OsStr::from_bytes(&spec).to_owned());
    }
    run(dir, &args, env).map(drop)
}

fn unborn_nested(dir: &Path, env: &[(&str, &OsStr)], err: &Error) -> Result<Vec<Vec<u8>>> {
    if !matches!(err, Error::Git { said, .. } if said.contains(UNBORN_NESTED)) {
        return Ok(Vec::new());
    }
    let mut args: Vec<OsString> = vec![
        "ls-files".into(),
        "--others".into(),
        "--exclude-standard".into(),
        "-z".into(),
        "--".into(),
        ".".into(),
    ];
    args.extend(
        LEFT_OUT
            .iter()
            .map(|p| OsString::from(format!(":(exclude,glob){p}"))),
    );
    let listed = run(dir, &args, env)?.stdout;
    let mut empty = Vec::new();
    for entry in listed.split(|b| *b == 0) {
        let Some(path) = entry.strip_suffix(b"/") else {
            continue;
        };
        if path.is_empty() {
            continue;
        }
        let mut spec = b":(literal)".to_vec();
        spec.extend(path);
        let check = run_raw(
            dir,
            [
                OsStr::new("add"),
                OsStr::new("-n"),
                OsStr::new("--"),
                OsStr::from_bytes(&spec),
            ],
            env,
        )?;
        if !check.status.success() && said(&check).contains(UNBORN_NESTED) {
            empty.push(path.to_vec());
        }
    }
    Ok(empty)
}

fn unmerged(dir: &Path, env: &[(&str, &OsStr)]) -> Result<Vec<String>> {
    let listed = run(dir, ["ls-files", "-u", "-z"], env)?.stdout;
    let mut files: Vec<String> = listed
        .split(|b| *b == 0)
        .filter_map(|e| e.splitn(2, |b| *b == b'\t').nth(1))
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    files.dedup();
    Ok(files)
}

fn run<I, S>(dir: &Path, args: I, env: &[(&str, &OsStr)]) -> Result<Output>
where
    I: IntoIterator<Item = S> + Clone,
    S: AsRef<OsStr>,
{
    let o = run_raw(dir, args.clone(), env)?;
    if o.status.success() {
        Ok(o)
    } else {
        Err(Error::Git {
            args: describe(args),
            said: said(&o),
        })
    }
}

fn out<I, S>(dir: &Path, args: I, env: &[(&str, &OsStr)]) -> Result<String>
where
    I: IntoIterator<Item = S> + Clone,
    S: AsRef<OsStr>,
{
    let o = run(dir, args, env)?;
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

#[cfg(test)]
mod said_tests {
    use super::{cut_urls, run};

    #[test]
    fn a_failure_git_explains_on_its_standard_output_says_why() {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), ["init", "-q"], &[]).unwrap();
        let e = run(
            dir.path(),
            [
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@x",
                "commit",
                "-q",
                "--allow-empty-message",
                "-m",
                "",
            ],
            &[],
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("nothing to commit"), "{e}");
    }

    #[test]
    fn a_url_in_what_git_said_loses_its_secrets() {
        let said = "fatal: could not read from 'https://x-access-token:ghp_s3cretT0ken@github.com/o/r.git' \
                    at 4fa332f63365b2e47ba66bc10fca495195ab5c47\n\
                    hint: see https://example.com/hooks/T0123/B4567/abcdefghijklmnopqrstuvwxyz123456 now";
        let cut = cut_urls(said);
        assert!(!cut.contains("ghp_s3cretT0ken"), "{cut}");
        assert!(!cut.contains("x-access-token"), "{cut}");
        assert!(!cut.contains("abcdefghijklmnopqrstuvwxyz123456"), "{cut}");
        assert!(cut.contains("'https://github.com/o/r.git'"), "{cut}");
        assert!(
            cut.contains("4fa332f63365b2e47ba66bc10fca495195ab5c47"),
            "{cut}"
        );
        assert!(
            cut.contains("\nhint: see https://example.com/hooks/"),
            "{cut}"
        );
    }
}
