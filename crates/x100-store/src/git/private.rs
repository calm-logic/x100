//! What an agent's sandbox writes of the project's repository, kept apart until the daemon takes
//! it.
//!
//! A sandbox cannot be given the repository's own `objects` or ref directory to write: an agent
//! could then delete or rewrite any object, or move any branch beside its own. So each worktree's
//! branch has a private store under `.x100/git/`, which its sandbox shows in place of those
//! directories: new objects go into a private object directory whose only alternate is the
//! repository's (shown read-only), and the branch's ref into a private directory holding that
//! ref alone. The daemon brings both into the repository before it reads or moves a branch
//! ([`Git::sync_in`]), recomputing every object's name as it does, and writes the branch back
//! after it moved it ([`Git::sync_out`]).

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::{Git, command, out, run, run_raw};

/// The refusals already written to the daemon's error output, each once.
static TOLD: std::sync::Mutex<std::collections::BTreeSet<(PathBuf, String)>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());
use crate::error::{Error, Result, io};

/// A worktree's private store, as its sandbox is to show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Private {
    /// The branch the worktree has checked out, such as `x100/agt_...`.
    pub branch: String,
    /// New objects, shown read-write at the repository's `objects`.
    pub objects: PathBuf,
    /// The private objects' `info`, shown read-only, whose `alternates` names [`Private::shared`].
    pub info: PathBuf,
    /// Where the repository's own objects are shown inside, read-only.
    pub shared: PathBuf,
    /// The branch's ref alone, shown read-write in place of the directory that holds it.
    pub refs: PathBuf,
    /// The branch's reflog, likewise.
    pub logs: PathBuf,
    /// The repository's configuration with only what git needs to open it, shown read-only in
    /// place of `config`: a remote's address, which may carry a token, is not in it.
    pub config: PathBuf,
}

/// Each private store and the value its ref had once [`Git::sync_in`] was done with it.
#[derive(Debug, Default)]
pub struct Synced(Vec<(PathBuf, String, String)>, Vec<(PathBuf, String)>);

/// The keys of the repository's configuration a sandboxed git is shown: what opening the
/// repository and reading its files need, and nothing that names a remote or a command.
const CONFIG_KEYS: &[&str] = &[
    "core.repositoryformatversion",
    "core.bare",
    "core.filemode",
    "core.symlinks",
    "core.ignorecase",
    "core.precomposeunicode",
    "core.autocrlf",
    "core.eol",
    "core.logallrefupdates",
];

fn hex(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read_trim(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_owned())
}

/// The file the branch's ref is kept in, inside [`Private::refs`].
fn leaf(branch: &str) -> &str {
    branch.rsplit('/').next().unwrap_or(branch)
}

impl Git {
    fn privates(&self) -> PathBuf {
        self.project.join(".x100").join("git")
    }

    fn private_dir(&self, branch: &str) -> PathBuf {
        self.privates().join(branch.replace('/', "-"))
    }

    /// The repository's configuration as a sandboxed git is shown it, written now.
    pub fn sanitized_config(&self) -> Result<PathBuf> {
        let o = run_raw(
            &self.project,
            ["config", "--local", "--get-regexp", r"^(core|extensions)\."],
            &[],
        )?;
        let mut core = String::new();
        let mut extensions = String::new();
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let Some((key, value)) = line.split_once(' ') else {
                continue;
            };
            if CONFIG_KEYS.contains(&key) {
                core.push_str(&format!("\t{} = {value}\n", &key["core.".len()..]));
            } else if let Some(name) = key.strip_prefix("extensions.") {
                extensions.push_str(&format!("\t{name} = {value}\n"));
            }
        }
        let mut text = format!("[core]\n{core}");
        if !extensions.is_empty() {
            text.push_str(&format!("[extensions]\n{extensions}"));
        }
        let dir = self.privates();
        fs::create_dir_all(&dir).map_err(io(&dir))?;
        let path = dir.join("config");
        fs::write(&path, text).map_err(io(&path))?;
        Ok(path)
    }

    /// Makes the private store of `worktree`, which has `branch` checked out, or brings an
    /// existing one up to date: what an earlier
    /// sandbox of the worktree left is taken first, then the private ref is set to the branch.
    pub fn private_for(&self, worktree: &Path, branch: &str) -> Result<Private> {
        super::name_ok(branch)?;
        let branch = branch.to_owned();
        let dir = self.private_dir(&branch);
        let p = Private {
            branch: branch.clone(),
            objects: dir.join("objects"),
            info: dir.join("objects").join("info"),
            shared: dir.join("shared"),
            refs: dir.join("refs"),
            logs: dir.join("logs"),
            config: self.sanitized_config()?,
        };
        for d in [&p.info, &p.shared, &p.refs, &p.logs] {
            fs::create_dir_all(d).map_err(io(d))?;
        }
        let alternates = p.info.join("alternates");
        fs::write(&alternates, format!("{}\n", p.shared.display())).map_err(io(&alternates))?;
        for (name, text) in [
            ("branch", branch.clone()),
            ("worktree", worktree.display().to_string()),
        ] {
            let f = dir.join(name);
            fs::write(&f, text).map_err(io(&f))?;
        }
        let seen = self.sync_in();
        let own = p.refs.join(leaf(&branch));
        let taken = seen.0.iter().any(|(d, _, _)| d == &dir) || !own.exists();
        if taken {
            let tip = out(
                &self.project,
                ["rev-parse", "--verify", &format!("refs/heads/{branch}")],
                &[],
            )?;
            fs::write(&own, format!("{tip}\n")).map_err(io(&own))?;
        }
        Ok(p)
    }

    /// Removes the private store of the worktree at `worktree`, once what it holds is taken.
    pub fn forget_private(&self, worktree: &Path) {
        self.sync_in();
        let Ok(entries) = fs::read_dir(self.privates()) else {
            return;
        };
        for e in entries.flatten() {
            let dir = e.path();
            if read_trim(&dir.join("worktree")).is_some_and(|w| Path::new(&w) == worktree) {
                let _ = fs::remove_dir_all(&dir);
            }
        }
    }

    /// The branch `worktree` must have checked out, if a sandbox writes it.
    fn own_branch(&self, worktree: &Path) -> Option<String> {
        self.store_of(worktree)
            .and_then(|d| read_trim(&d.join("branch")))
    }

    /// The private store of the worktree at `worktree`, if a sandbox writes it.
    fn store_of(&self, worktree: &Path) -> Option<PathBuf> {
        fs::read_dir(self.privates())
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|d| read_trim(&d.join("worktree")).is_some_and(|w| Path::new(&w) == worktree))
    }

    /// Takes the objects `worktree`'s index names that only its private store has: what an agent
    /// staged and did not commit, which the daemon's own commit of the worktree would otherwise
    /// name without having.
    pub(super) fn take_index(&self, worktree: &Path) -> Result<()> {
        let Some(dir) = self.store_of(worktree) else {
            return Ok(());
        };
        let staged = run(worktree, ["ls-files", "-s", "-z"], &[])?.stdout;
        let mut ids = Vec::new();
        for entry in staged.split(|b| *b == 0).filter(|e| !e.is_empty()) {
            let entry = String::from_utf8_lossy(entry);
            if let Some(id) = entry.split_whitespace().nth(1).filter(|id| hex(id)) {
                ids.push(format!("{id}\n"));
            }
        }
        if ids.is_empty() {
            return Ok(());
        }
        let have = piped(
            &self.project,
            &["cat-file", "--batch-check"],
            &[],
            ids.concat().as_bytes(),
        )?;
        let missing: String = String::from_utf8_lossy(&have)
            .lines()
            .filter_map(|l| l.strip_suffix(" missing"))
            .map(|id| format!("{id}\n"))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let objects = dir.join("objects");
        let alt = [("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects.as_os_str())];
        let pack = piped(
            &self.project,
            &["pack-objects", "--stdout"],
            &alt,
            missing.as_bytes(),
        )?;
        piped(
            &self.project,
            &["index-pack", "--stdin", "--strict"],
            &[],
            &pack,
        )
        .map(drop)
    }

    /// Refuses to commit, merge or land in an agent's worktree whose `HEAD` an agent pointed at
    /// another branch, which would move that branch, main among them, or whose administrative
    /// directory holds a per-worktree configuration, which git reads when the repository enables
    /// `extensions.worktreeConfig` and x100 never writes. Every git x100 runs also has
    /// `core.fsmonitor` and `core.hooksPath` off whatever the configuration says.
    pub(super) fn head_is_own(&self, worktree: &Path) -> Result<()> {
        let Some(branch) = self.own_branch(worktree) else {
            return Ok(());
        };
        let refuse = |why: String| Error::Git {
            args: "symbolic-ref HEAD".into(),
            stderr: why,
        };
        let admin = out(
            worktree,
            ["rev-parse", "--path-format=absolute", "--git-dir"],
            &[],
        )?;
        let config = Path::new(&admin).join("config.worktree");
        if fs::metadata(&config).is_ok_and(|m| m.len() > 0) {
            return Err(refuse(format!(
                "{} holds a configuration of its own ({}), which x100 does not run git with",
                worktree.display(),
                config.display()
            )));
        }
        let head = run_raw(worktree, ["symbolic-ref", "-q", "HEAD"], &[])?;
        let head = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        if head == format!("refs/heads/{branch}") {
            return Ok(());
        }
        Err(refuse(format!(
            "{} has {} checked out, not its own branch {branch}",
            worktree.display(),
            if head.is_empty() { "no branch" } else { &head }
        )))
    }

    /// Every branch's tip, by ref name, in one call.
    fn tips(&self) -> std::collections::HashMap<String, String> {
        run_raw(
            &self.project,
            [
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/heads",
            ],
            &[],
        )
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|l| l.split_once(' '))
                .map(|(r, t)| (r.to_owned(), t.to_owned()))
                .collect()
        })
        .unwrap_or_default()
    }

    /// Brings what every sandbox committed into the repository: each private store's new objects,
    /// by a pack whose objects' names are computed again as it is indexed, then the branch, once
    /// everything its new tip names is in the repository itself. A store whose tip fails any of
    /// that is left as it is, the branch unmoved, and the failure is written to the daemon's
    /// error output. Returns what each private ref was after.
    pub fn sync_in(&self) -> Synced {
        let mut synced = Synced::default();
        let Ok(entries) = fs::read_dir(self.privates()) else {
            return synced;
        };
        // Every branch's tip in one call, so a store whose ref has not moved costs no more.
        let tips = self.tips();
        for e in entries.flatten() {
            let dir = e.path();
            let Some(branch) = read_trim(&dir.join("branch")) else {
                continue;
            };
            let Some(tip) = read_trim(&dir.join("refs").join(leaf(&branch))) else {
                continue;
            };
            if tips.get(&format!("refs/heads/{branch}")) == Some(&tip) {
                synced.0.push((dir, branch, tip));
                continue;
            }
            match self.import(&dir, &branch, &tip) {
                Ok(()) => synced.0.push((dir, branch, tip)),
                Err(e) => {
                    let said = e.to_string();
                    let mut told = TOLD.lock().unwrap_or_else(|p| p.into_inner());
                    if told.insert((dir.clone(), tip.clone())) {
                        eprintln!(
                            "x100: the work on {branch} was not taken from its sandbox: {said}"
                        );
                    }
                    synced.1.push((dir, said));
                }
            }
        }
        synced
    }

    fn import(&self, dir: &Path, branch: &str, tip: &str) -> Result<()> {
        let refuse = |why: String| Error::Git {
            args: format!("import {branch}"),
            stderr: why,
        };
        if !hex(tip) {
            return Err(refuse(format!(
                "its ref holds {tip:?}, not a commit's name"
            )));
        }
        let name = format!("refs/heads/{branch}");
        let real = run_raw(&self.project, ["rev-parse", "--verify", "-q", &name], &[])?;
        let real = String::from_utf8_lossy(&real.stdout).trim().to_owned();
        if real == tip {
            return Ok(());
        }
        let objects = dir.join("objects");
        let alt = [("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects.as_os_str())];
        let kind = out(&self.project, ["cat-file", "-t", tip], &alt)?;
        if kind != "commit" {
            return Err(refuse(format!("{tip} is a {kind}, not a commit")));
        }
        let list = run(
            &self.project,
            ["rev-list", "--objects", tip, "--not", "--all"],
            &alt,
        )?
        .stdout;
        if !list.is_empty() {
            let pack = piped(&self.project, &["pack-objects", "--stdout"], &alt, &list)?;
            piped(
                &self.project,
                &["index-pack", "--stdin", "--strict"],
                &[],
                &pack,
            )?;
        }
        // Everything the tip names must now be in the repository itself, under its true name.
        // What the existing refs reach is in it already, so only the rest is walked.
        run(
            &self.project,
            ["rev-list", "--objects", "--quiet", tip, "--not", "--all"],
            &[],
        )
        .map_err(|e| refuse(format!("it names objects the repository lacks: {e}")))?;
        let mut args = vec![
            "update-ref",
            "-m",
            "x100: taken from its sandbox",
            &name,
            tip,
        ];
        if !real.is_empty() {
            // Only forward: a rewound or rewritten history is refused, and said so at the next
            // commit of the worktree (`Git::refused`), never followed or dropped unsaid.
            let ancestor = |a: &str, b: &str| {
                run_raw(&self.project, ["merge-base", "--is-ancestor", a, b], &[])
                    .map(|o| o.status.success())
            };
            if !ancestor(&real, tip)? {
                let how = if ancestor(tip, &real)? {
                    "is behind"
                } else {
                    "does not follow"
                };
                return Err(refuse(format!(
                    "its tip {tip} {how} the branch's {real}, and a branch only moves forward"
                )));
            }
            args.push(&real);
        }
        run(&self.project, args, &[]).map(drop)
    }

    /// Writes each branch the daemon moved since `seen` back to its private store, unless its
    /// sandbox moved the private ref meanwhile.
    pub fn sync_out(&self, seen: &Synced) {
        if seen.0.is_empty() {
            return;
        }
        let tips = self.tips();
        for (dir, branch, was) in &seen.0 {
            let own = dir.join("refs").join(leaf(branch));
            let Some(now) = tips.get(&format!("refs/heads/{branch}")) else {
                continue;
            };
            if now != was && read_trim(&own).as_deref() == Some(was.as_str()) {
                let _ = fs::write(&own, format!("{now}\n"));
            }
        }
    }

    /// Fails when what `worktree`'s sandbox committed was refused by `seen`'s taking, in words the
    /// agent gets back from the report or review that asked for the commit.
    pub(super) fn refused(&self, worktree: &Path, seen: &Synced) -> Result<()> {
        let Some(dir) = self.store_of(worktree) else {
            return Ok(());
        };
        let Some((_, why)) = seen.1.iter().find(|(d, _)| d == &dir) else {
            return Ok(());
        };
        let branch = read_trim(&dir.join("branch")).unwrap_or_default();
        let real = out(
            &self.project,
            ["rev-parse", "--verify", &format!("refs/heads/{branch}")],
            &[],
        )
        .unwrap_or_default();
        Err(Error::Git {
            args: format!("commit {branch}"),
            stderr: format!(
                "the commits on {branch} in your sandbox were not taken ({why}). x100 takes only \
                 commits that follow the branch as it has it, {real}. Put your work on top of it, \
                 for example with `git reset --soft {real}` and a new commit, then try again."
            ),
        })
    }

    /// Runs `f` with every sandbox's work taken first and every branch it moves written back.
    pub(super) fn synced<T>(&self, f: impl FnOnce(&Synced) -> Result<T>) -> Result<T> {
        let seen = self.sync_in();
        let r = f(&seen);
        self.sync_out(&seen);
        r
    }
}

/// Runs git with `input` on its standard input, returning its standard output.
fn piped(
    dir: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    input: &[u8],
) -> Result<Vec<u8>> {
    let mut c = command(dir, args, env);
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().map_err(io(dir))?;
    let mut stdin = child.stdin.take().expect("piped");
    let input = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let o = child.wait_with_output().map_err(io(dir))?;
    let _ = writer.join();
    if !o.status.success() {
        return Err(Error::Git {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&o.stderr).trim().to_owned(),
        });
    }
    Ok(o.stdout)
}
