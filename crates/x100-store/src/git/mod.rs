//! Git for one project directory, by running the `git` command line.
//!
//! Why the command line and not `git2` or `gix`: the checkpoint is "commit the working files,
//! untracked ones included, without touching the branch or the index", which git does with a
//! throwaway `GIT_INDEX_FILE`, `add -A`, `write-tree`, `commit-tree` and `update-ref`. Those
//! plumbing commands are stable and behave the same on Linux and macOS. `git2` can build the same
//! tree but needs libgit2's index handling worked around, and `gix` cannot yet add a linked
//! worktree or write an index the way this needs. x100's agents run `git` in their sandboxes
//! anyway, so it is already a requirement.
//!
//! Every command runs with hooks off, no prompts, and a fixed identity, so what the user has
//! configured cannot change what x100 does, and x100 never asks for a password.

mod branch;
mod private;
mod private_ref;
mod review;
mod snapshot;

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use x100_core::git::CommitId;
use x100_core::id::{AgentId, TaskId};
use x100_core::project::{Added, Opened};

use crate::error::{Error, Result, io};

pub use branch::MergeOutcome;
pub use private::{Private, Synced};
pub use review::{DiffPage, Landed, Prepared};
pub use snapshot::{Change, ChangeKind, Diff, Undone};

/// A project's code directory: its own repository, and `.x100/` beside it with the agents' worktrees
/// and what x100 writes there for people, kept out of the repository.
#[derive(Debug, Clone)]
pub struct Git {
    project: PathBuf,
}

/// The last ten characters of an id, lowercase: what x100 names a worktree, a sandbox and its
/// other directories by. An id ends in 50 random bits, so ten characters are unique among the
/// ids of a daemon, and short, since socket paths are made under these directories.
pub fn short_id(id: impl std::fmt::Display) -> String {
    let s = id.to_string().to_ascii_lowercase();
    s[s.len().saturating_sub(10)..].to_owned()
}

/// The longest path a Unix socket may have: `sun_path` holds 108 bytes on Linux and 104 on macOS,
/// a closing NUL among them.
pub(crate) const SOCKET_PATH_MAX: usize = if cfg!(target_os = "macos") { 103 } else { 107 };

/// What a test's socket adds to its worktree's path when the test makes it under cargo's
/// temporary directory, as x100's own tests do: a typical socket an agent's test run makes.
pub const TEST_SOCKET: &str = "target/tmp/.tmpXXXXXX/data/x100d.sock";

/// Says why sockets may not fit under `worktree`, if a test's socket ([`TEST_SOCKET`]) there
/// would be longer than [`SOCKET_PATH_MAX`]: the project's folder is too deep for one. Binding
/// such a socket fails with an error that does not name the length, so the cause is told up
/// front.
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

    pub fn project_dir(&self) -> &Path {
        &self.project
    }

    /// Where the agents' worktrees are.
    pub(crate) fn worktrees_dir(&self) -> PathBuf {
        self.project.join(".x100").join("worktrees")
    }

    /// Where an agent's worktree is: named by [`short_id`], since a Unix socket's path is short
    /// and an agent's tests make sockets under its worktree.
    pub fn worktree_path(&self, agent: AgentId) -> PathBuf {
        self.worktrees_dir().join(short_id(agent))
    }

    /// Where an agent's worktree for one task is, used when it runs several tasks at once. Named
    /// for the agent as well as the task: a task handed on between two such agents has a worktree
    /// for each, so neither works on the other's checkout.
    pub fn task_worktree_path(&self, agent: AgentId, task: TaskId) -> PathBuf {
        self.worktrees_dir()
            .join(format!("{}-{}", short_id(agent), short_id(task)))
    }

    /// Every worktree of `agent` there is: its own, and one for each task it ran several of at
    /// once.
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

    /// Makes the directory ready for x100: starts a repository if there is none, keeps `.x100/`
    /// out of it through `.git/info/exclude` (the project's own `.gitignore` is never edited), and
    /// makes a first commit of the files already there if the repository has none, since a
    /// worktree needs a commit to branch from. Says what it added, which is nothing the second
    /// time. Nothing else of the folder is touched: not its history, branches, remotes, ignored
    /// or uncommitted files.
    pub fn prepare(&self) -> Result<Vec<Added>> {
        Ok(self.prepare_holding()?.0)
    }

    /// `prepare`, also saying whether the folder held anything before it: a file other than
    /// `.git` and `.x100`, or a commit. Asked before anything is added or committed, since the
    /// first commit of an empty folder is x100's own.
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
            add_all(&self.project, &[])?;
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

    /// What the repository holds now, for the record of opening it: the branch checked out,
    /// where it is, how many branches and which remotes. Fails on a detached checkout, since the
    /// builder's tasks merge into the branch checked out.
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

    /// Adds `.x100/` to the repository's own exclude file unless it is there. True if it added it.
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

    /// The branch the directory has checked out.
    pub fn current_branch(&self, dir: &Path) -> Result<String> {
        out(dir, ["symbolic-ref", "--short", "HEAD"], &[])
    }

    /// The commit a branch or ref points at.
    pub fn resolve(&self, rev: &str) -> Result<CommitId> {
        self.sync_in();
        self.resolve_now(rev)
    }

    fn resolve_now(&self, rev: &str) -> Result<CommitId> {
        name_ok(rev)?;
        let spec = format!("{rev}^{{commit}}");
        out(&self.project, ["rev-parse", "--verify", &spec], &[]).map(CommitId)
    }

    /// The text of `path` as committed at `rev` in the project's repository, or `None` when it
    /// has no such file. What is uncommitted, in the checkout or an agent's worktree, is not read.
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

    /// The newest commit both revisions have, as the project's checkout sees them.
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

/// Refuses a name that git could read as an option.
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
            // A sandbox writes the worktrees these runs are in; nothing there may name a program
            // for them to run (see `Git::head_is_own` in `private.rs`).
            "-c",
            "core.fsmonitor=false",
            // x100 never packs refs or objects itself: a sandbox's view does not depend on it,
            // but the builder's repository is the builder's to tidy.
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env("GIT_MERGE_AUTOEDIT", "no");
    // Git looks for the repository in `dir` alone. A project's folder whose `.git` was removed
    // would otherwise be taken for part of a repository above it, such as the builder's own
    // checkout around a test's folder, and an agent's worktree would be added there.
    if let Some(parent) = dir.parent().filter(|_| dir.is_absolute()) {
        c.env("GIT_CEILING_DIRECTORIES", parent);
    }
    for (k, v) in IDENTITY {
        c.env(k, v);
    }
    for (k, v) in env {
        c.env(k, v);
    }
    c
}

/// Runs git and returns its output, whatever its exit status.
fn run_raw<I, S>(dir: &Path, args: I, env: &[(&str, &OsStr)]) -> Result<Output>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut c = command(dir, args, env);
    c.output().map_err(io(dir))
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

/// What git said when it failed, for an error the daemon reports: its standard error, then its
/// standard output, where some failures give their only reason. A URL in it is cut as egress
/// lines are: no user information, and no part of its path that looks like a secret.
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

/// `text` with each URL in it cut: `scheme://user:token@host/path` keeps its scheme and host,
/// and its path loses whatever [`x100_core::action::cut_secrets`] cuts.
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

/// Runs git and fails on a non-zero exit, with git's own message.
/// What x100's own commits of a working directory leave out, whatever the project's `.gitignore`
/// says: the folders package managers install into, and the output of builds and test runs. Each
/// is a pathspec with git's `glob` magic, at any depth but `build`, which is left out at the top
/// alone, since a folder of that name further down is as often source (a Rust module, a Gradle
/// convention). They apply only to the daemon's own commits, through the pathspec of its `add`
/// ([`add_all`]): an agent's own `git add` is unchanged, and a file already tracked under one of
/// them keeps what was committed of it until an agent commits a change to it itself.
///
/// Why: an agent's driver failed before it had written a `.gitignore`, and the daemon's commit of
/// its working directory took the 6,536 files `npm install` had put in `node_modules` (75 MB),
/// which every later branch of that project carried (2026-12-02).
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
];

/// Stages everything in the working directory at `dir` but what [`LEFT_OUT`] names: what x100
/// itself commits.
fn add_all(dir: &Path, env: &[(&str, &OsStr)]) -> Result<()> {
    let mut args = vec!["add".to_owned(), "-A".into(), "--".into(), ".".into()];
    args.extend(LEFT_OUT.iter().map(|p| format!(":(exclude,glob){p}")));
    run(dir, &args, env).map(drop)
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

/// Runs git and returns its trimmed standard output as text.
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

    /// A failure git explains only on its standard output still says why.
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

    /// A URL keeps its scheme, host and plain path, and loses its user information and any part
    /// of its path that looks like a secret; the rest of the text, commit names among it, stays.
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
