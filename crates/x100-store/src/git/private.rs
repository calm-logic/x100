//! What an agent's sandbox writes of the project's repository, kept apart until the daemon takes
//! it.
//!
//! A sandbox cannot be given the repository's own `objects` or ref directory to write: an agent
//! could then delete or rewrite any object, or move any branch beside its own. Nor can it be shown
//! the repository's git directory with private directories bound over parts of it: the builder's
//! own git removes and renames what is there (`pack-refs` prunes an empty `refs/heads/x100`, `git
//! config` renames over `config`), and a mount point removed on the host is detached in every
//! sandbox. So each worktree's branch has a private store under `.x100/git/`, holding a git
//! directory of its own, `common`, which its sandbox's git takes for the repository's common
//! directory. The daemon alone writes its top: a sanitized `config`, `HEAD`, and a `packed-refs`
//! that copies the repository's refs but the agents' branches. The sandbox writes `objects`, an
//! object directory whose only alternate is the repository's own (shown read-only), `refs`, where
//! its branch's ref is, and `logs`. The daemon brings what the sandbox wrote into the repository
//! before it reads or moves a branch ([`Git::sync_in`]), recomputing every object's name as it
//! does, and writes the branch back after it moved it ([`Git::sync_out`]). Nothing it reads in the
//! sandbox's parts is followed through a link, and nothing it writes there is written through one.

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
    /// The git directory a sandboxed git takes for the repository's common one, shown
    /// read-only: its `config` holds only what git needs to open the repository, so a remote's
    /// address, which may carry a token, is not in it.
    pub common: PathBuf,
    /// New objects, shown read-write.
    pub objects: PathBuf,
    /// The private objects' `info`, shown read-only, whose `alternates` names [`Private::shared`].
    pub info: PathBuf,
    /// Where the repository's own objects are shown inside, read-only.
    pub shared: PathBuf,
    /// The private refs, the branch's own among them, shown read-write.
    pub refs: PathBuf,
    /// Their logs, likewise.
    pub logs: PathBuf,
    /// A file naming [`Private::common`], shown in place of the worktree's own `commondir`.
    pub commondir: PathBuf,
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

/// A ref the sandbox wrote, read only if it is a short file of its own: never through a link,
/// which could name any file the daemon can read.
fn read_ref(p: &Path) -> Option<String> {
    let md = fs::symlink_metadata(p).ok()?;
    if !md.file_type().is_file() || md.len() > 200 {
        return None;
    }
    read_trim(p)
}

/// Where the branch's own ref is in the store at `dir`.
fn own_ref(dir: &Path, branch: &str) -> PathBuf {
    dir.join("common").join("refs").join("heads").join(branch)
}

fn objects_of(dir: &Path) -> PathBuf {
    dir.join("common").join("objects")
}

/// Makes `rel` under `base` a directory, each part of it a directory of its own: what is there
/// instead, a link above all, is removed first, so nothing made under it lands elsewhere.
pub(crate) fn real_dir(base: &Path, rel: &Path) -> Result<PathBuf> {
    let mut at = base.to_path_buf();
    for part in rel.components() {
        at.push(part);
        match fs::symlink_metadata(&at) {
            Ok(md) if md.file_type().is_dir() => continue,
            Ok(_) => fs::remove_file(&at).map_err(io(&at))?,
            Err(_) => {}
        }
        match fs::create_dir(&at) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io(&at)(e)),
        }
    }
    Ok(at)
}

/// Writes `text` to `path` by a new file renamed over it, which replaces a link there rather than
/// writing through it.
pub(crate) fn write_new(path: &Path, text: &str) -> Result<()> {
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!(
        ".{name}.x100-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(io(&tmp))?;
    f.write_all(text.as_bytes()).map_err(io(&tmp))?;
    drop(f);
    fs::rename(&tmp, path).map_err(io(path))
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
        write_new(&path, &text)?;
        Ok(path)
    }

    /// The repository's refs as a sandboxed git sees them, in `packed-refs` form: every ref but the
    /// agents' branches, x100's checkpoints and the builder's stash. The branch's own ref is the
    /// store's, loose, and `refs/x100`, where the settled refs are, is read-only inside.
    fn packed_view(&self) -> String {
        let o = run_raw(
            &self.project,
            ["for-each-ref", "--format=%(objectname) %(refname)"],
            &[],
        );
        let listed = o
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let mut text = String::new();
        for line in listed.lines() {
            let refname = line.split_once(' ').map_or("", |(_, r)| r);
            // The settled refs say where the daemon left each chief's branch, which a chief
            // resets to; the checkpoints hold other agents' uncommitted work.
            let x100_own =
                refname.starts_with("refs/x100/") && !refname.starts_with("refs/x100/settled/");
            // The builder's own stash is their uncommitted work, and a sandbox that saw it with no
            // reflog of it took it for a broken stash: `git stash` deleted it first, which needs
            // the lock on `packed-refs` that the read-only common directory refuses.
            if refname.starts_with("refs/heads/x100/") || x100_own || refname == "refs/stash" {
                continue;
            }
            text.push_str(line);
            text.push('\n');
        }
        text
    }

    /// Writes the view of the repository's refs in the store at `dir`, if it changed.
    fn refresh_view(dir: &Path, view: &str) {
        let path = dir.join("common").join("packed-refs");
        if fs::read_to_string(&path).ok().as_deref() != Some(view) {
            let _ = write_new(&path, view);
        }
    }

    /// Makes the private store of `worktree`, which has `branch` checked out, or brings an
    /// existing one up to date: what an earlier sandbox of the worktree left is taken first, then
    /// the private ref is set to the branch.
    pub fn private_for(&self, worktree: &Path, branch: &str) -> Result<Private> {
        super::name_ok(branch)?;
        let branch = branch.to_owned();
        let dir = self.private_dir(&branch);
        fs::create_dir_all(&dir).map_err(io(&dir))?;
        let common = real_dir(&dir, Path::new("common"))?;
        let p = Private {
            branch: branch.clone(),
            objects: real_dir(&common, Path::new("objects"))?,
            info: real_dir(&common, Path::new("objects/info"))?,
            shared: real_dir(&dir, Path::new("shared"))?,
            refs: real_dir(&common, Path::new("refs"))?,
            logs: real_dir(&common, Path::new("logs"))?,
            commondir: dir.join("commondir"),
            common: common.clone(),
        };
        real_dir(&common, Path::new("refs/tags"))?;
        real_dir(&common, Path::new("refs/x100"))?;
        if let Some(parent) = Path::new("refs/heads").join(&branch).parent() {
            real_dir(&common, parent)?;
        }
        let config = self.sanitized_config()?;
        let config = fs::read_to_string(&config).map_err(io(&config))?;
        // A sandbox shows none of the builder's own git config, so without a name of its own a
        // worker's `git commit` fails. The branch names the agent, or the task of a swarm.
        let who = branch.rsplit('/').next().unwrap_or(&branch);
        let config =
            format!("{config}[user]\n\tname = x100 {who}\n\temail = {who}@x100.localhost\n");
        write_new(&common.join("config"), &config)?;
        let real = self.project.join(".git");
        let head = read_trim(&real.join("HEAD")).unwrap_or_else(|| "ref: refs/heads/main".into());
        write_new(&common.join("HEAD"), &format!("{head}\n"))?;
        real_dir(&common, Path::new("info"))?;
        let exclude = fs::read_to_string(real.join("info").join("exclude")).unwrap_or_default();
        write_new(&common.join("info").join("exclude"), &exclude)?;
        if let Ok(shallow) = fs::read_to_string(real.join("shallow")) {
            write_new(&common.join("shallow"), &shallow)?;
        }
        write_new(
            &p.info.join("alternates"),
            &format!("{}\n", p.shared.display()),
        )?;
        write_new(&p.commondir, &format!("{}\n", common.display()))?;
        for (name, text) in [
            ("branch", branch.clone()),
            ("worktree", worktree.display().to_string()),
        ] {
            write_new(&dir.join(name), &text)?;
        }
        // A repair turn must see the private refs exactly as its previous driver left them.
        let repairing = self.unresolved_head(worktree, &branch)?.is_some();
        let own = own_ref(&dir, &branch);
        let taken = (!repairing && self.sync_in().0.iter().any(|(d, _, _)| d == &dir))
            || read_ref(&own).is_none();
        if taken {
            let name = format!("refs/heads/{branch}");
            let tip = run_raw(
                &self.project,
                ["rev-parse", "--verify", "--quiet", &name],
                &[],
            )?;
            if tip.status.success() {
                write_new(&own, &String::from_utf8_lossy(&tip.stdout))?;
            } else if tip.status.code() != Some(1) || !repairing {
                return Err(Error::Git {
                    args: format!("rev-parse --verify {name}"),
                    said: super::said(&tip),
                });
            }
        }
        Self::refresh_view(&dir, &self.packed_view());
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
        let objects = objects_of(&dir);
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

    /// A private topic can resolve inside the sandbox even when the daemon only sees its name.
    /// Leave both views and the working files intact so the agent can repair its checkout.
    pub fn unresolved_head(&self, worktree: &Path, expected: &str) -> Result<Option<String>> {
        let result = run_raw(
            worktree,
            ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
            &[],
        )?;
        if result.status.success() {
            return Ok(None);
        }
        if result.status.code() != Some(1) {
            return Err(Error::Git {
                args: "rev-parse --verify HEAD^{commit}".into(),
                said: super::said(&result),
            });
        }
        let symbolic = run_raw(worktree, ["symbolic-ref", "-q", "HEAD"], &[])?;
        let name = if symbolic.status.success() {
            String::from_utf8_lossy(&symbolic.stdout).trim().to_owned()
        } else {
            "detached HEAD".into()
        };
        Ok(Some(format!(
            "The daemon cannot resolve HEAD ({name}) in {}. Its expected branch is {expected}. Preserve your work and restore the checkout before reporting or merging.",
            worktree.display()
        )))
    }

    pub(super) fn require_resolved_head(&self, worktree: &Path) -> Result<()> {
        // A worktree's name is too short to say its branch, so one no sandbox wrote yet is
        // checked against the x100 branch it was made on, unnamed.
        let expected = self.own_branch(worktree).or_else(|| {
            (worktree.parent() == Some(self.worktrees_dir().as_path()))
                .then(|| "the x100 branch it was made on".to_owned())
        });
        if let Some(expected) = expected
            && let Some(said) = self.unresolved_head(worktree, &expected)?
        {
            return Err(Error::Git {
                args: "rev-parse HEAD".into(),
                said,
            });
        }
        Ok(())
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
            said: why,
        };
        let admin = out(
            worktree,
            ["rev-parse", "--path-format=absolute", "--git-dir"],
            &[],
        )?;
        let admin = Path::new(&admin);
        // What says which repository the worktree is in, and its own configuration, must each be
        // a file of its own: a link there would have x100's git read what it names.
        for file in [
            worktree.join(".git"),
            admin.join("commondir"),
            admin.join("gitdir"),
            admin.join("config.worktree"),
        ] {
            if fs::symlink_metadata(&file).is_ok_and(|m| !m.file_type().is_file()) {
                return Err(refuse(format!(
                    "{} is not a file of its own, which x100 does not run git with",
                    file.display()
                )));
            }
        }
        let config = admin.join("config.worktree");
        if fs::symlink_metadata(&config).is_ok_and(|m| m.len() > 0) {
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
            let Some(tip) = read_ref(&own_ref(&dir, &branch)) else {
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
        // Each store's view of the repository's refs, kept as the repository's own move.
        let view = self.packed_view();
        for dir in synced
            .0
            .iter()
            .map(|(d, _, _)| d)
            .chain(synced.1.iter().map(|(d, _)| d))
        {
            Self::refresh_view(dir, &view);
        }
        synced
    }

    fn import(&self, dir: &Path, branch: &str, tip: &str) -> Result<()> {
        let refuse = |why: String| Error::Git {
            args: format!("import {branch}"),
            said: why,
        };
        if !hex(tip) {
            // Never what it holds: whatever it holds came from the sandbox.
            return Err(refuse("its ref does not hold a commit's name".into()));
        }
        let name = format!("refs/heads/{branch}");
        let real = run_raw(&self.project, ["rev-parse", "--verify", "-q", &name], &[])?;
        let real = String::from_utf8_lossy(&real.stdout).trim().to_owned();
        if real == tip {
            return Ok(());
        }
        let objects = objects_of(dir);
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
        let view = self.packed_view();
        for (dir, branch, was) in &seen.0 {
            Self::refresh_view(dir, &view);
            let own = own_ref(dir, branch);
            let Some(now) = tips.get(&format!("refs/heads/{branch}")) else {
                continue;
            };
            if now != was && read_ref(&own).as_deref() == Some(was.as_str()) {
                let _ = write_new(&own, &format!("{now}\n"));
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
            said: format!(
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
            args: super::cut_urls(&args.join(" ")),
            said: super::said(&o),
        });
    }
    Ok(o.stdout)
}
