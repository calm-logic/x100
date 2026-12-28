use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex};

use super::{Git, command, out, run, run_raw};

static TOLD: std::sync::Mutex<std::collections::BTreeSet<(PathBuf, String)>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());
use crate::error::{Error, Result, io};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Bound,
    InPlace,
}

const IN_PLACE: &str = "in-place";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Private {
    pub layout: Layout,
    pub admin: Option<PathBuf>,
    pub repository_objects: PathBuf,
    pub branch: String,
    pub common: PathBuf,
    pub objects: PathBuf,
    pub info: PathBuf,
    pub shared: PathBuf,
    pub refs: PathBuf,
    pub logs: PathBuf,
    pub commondir: PathBuf,
}

#[derive(Debug, Default)]
pub struct Synced(Vec<(PathBuf, String, String)>, Vec<(PathBuf, String)>);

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

type UpstreamTips = BTreeMap<PathBuf, String>;

struct UpstreamRefresh {
    tips: Arc<UpstreamTips>,
    dirs: [(u64, u64); 2],
}

static UPSTREAM_REFRESHES: LazyLock<Mutex<HashMap<PathBuf, UpstreamRefresh>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn upstream_tips(tips: &HashMap<String, String>) -> Arc<UpstreamTips> {
    Arc::new(
        tips.iter()
            .filter_map(|(name, id)| Some((name.strip_prefix("refs/heads/")?, id)))
            .filter(|(name, _)| !name.starts_with("x100/"))
            .map(|(name, id)| (PathBuf::from(name), id.clone()))
            .collect(),
    )
}

fn directory_id(path: &Path) -> Option<(u64, u64)> {
    let md = fs::symlink_metadata(path).ok()?;
    md.is_dir().then(|| (md.dev(), md.ino()))
}

fn objects_of(dir: &Path) -> PathBuf {
    dir.join("common").join("objects")
}

fn in_place(dir: &Path) -> bool {
    read_trim(&dir.join("layout")).as_deref() == Some(IN_PLACE)
}

fn upstream_dirs(dir: &Path) -> (PathBuf, PathBuf) {
    if in_place(dir) {
        (
            PathBuf::from("common/refs/remotes"),
            PathBuf::from("common/upstream"),
        )
    } else {
        (PathBuf::from("upstream-names"), PathBuf::from("upstream"))
    }
}

pub(super) fn in_place_view(dir: &Path) -> Option<[(&'static str, PathBuf); 3]> {
    let worktrees = dir.parent()?;
    let x100 = worktrees.parent()?;
    if worktrees.file_name()? != "worktrees" || x100.file_name()? != ".x100" {
        return None;
    }
    let store = fs::read_dir(x100.join("git"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|d| {
            in_place(d) && read_trim(&d.join("worktree")).is_some_and(|w| Path::new(&w) == dir)
        })?;
    let repository = PathBuf::from(read_trim(&store.join("repository-admin"))?);
    let admin = store.join("admin");
    if let Some(head) = read_trim(&admin.join("HEAD"))
        && read_trim(&repository.join("HEAD")).as_deref() != Some(head.as_str())
    {
        write_new(&repository.join("HEAD"), &format!("{head}\n")).ok()?;
    }
    Some([
        ("GIT_DIR", repository),
        ("GIT_WORK_TREE", dir.to_path_buf()),
        ("GIT_INDEX_FILE", admin.join("index")),
    ])
}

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

fn copy_keeping_time(from: &Path, to: &Path) -> Result<()> {
    let modified = fs::metadata(from)
        .and_then(|m| m.modified())
        .map_err(io(from))?;
    fs::copy(from, to).map_err(io(to))?;
    fs::File::options()
        .write(true)
        .open(to)
        .and_then(|f| f.set_modified(modified))
        .map_err(io(to))
}

pub(crate) fn write_new(path: &Path, text: &str) -> Result<()> {
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = path.with_file_name(format!(
        ".x100-{}-{}.lock",
        std::process::id(),
        SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(io(&tmp))?;
    if let Err(e) = f.write_all(text.as_bytes()) {
        drop(f);
        let _ = fs::remove_file(&tmp);
        return Err(io(&tmp)(e));
    }
    drop(f);
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(io(path)(e));
    }
    Ok(())
}

impl Git {
    fn privates(&self) -> PathBuf {
        self.project.join(".x100").join("git")
    }

    fn private_dir(&self, branch: &str) -> PathBuf {
        self.privates().join(branch.replace('/', "-"))
    }

    pub(crate) fn sanitized_config(&self) -> Result<PathBuf> {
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

    fn refresh_upstream(dir: &Path, tips: &Arc<UpstreamTips>) -> Result<()> {
        let mut refreshed = UPSTREAM_REFRESHES.lock().unwrap_or_else(|e| e.into_inner());
        let (names_at, values_at) = upstream_dirs(dir);
        let names = dir.join(&names_at);
        let values = dir.join(&values_at);
        let dirs = || Some([directory_id(&names)?, directory_id(&values)?]);
        if let Some(previous) = refreshed.get(dir)
            && previous.tips == *tips
            && dirs() == Some(previous.dirs)
        {
            return Ok(());
        }
        refreshed.remove(dir);
        real_dir(dir, &names_at)?;
        real_dir(dir, &values_at)?;
        Self::write_upstream(&values, tips, false)?;
        Self::write_upstream(&names, tips, true)?;
        if let Some(dirs) = dirs() {
            refreshed.insert(
                dir.to_owned(),
                UpstreamRefresh {
                    tips: tips.clone(),
                    dirs,
                },
            );
        }
        Ok(())
    }

    fn write_upstream(upstream: &Path, wanted: &UpstreamTips, symbolic: bool) -> Result<()> {
        let mut dirs = vec![upstream.to_owned()];
        let mut visited = Vec::new();
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).map_err(io(&dir))? {
                let entry = entry.map_err(io(&dir))?;
                let path = entry.path();
                if entry.file_type().map_err(io(&path))?.is_dir() {
                    visited.push(path.clone());
                    dirs.push(path);
                } else if !wanted.contains_key(path.strip_prefix(upstream).expect("below upstream"))
                {
                    fs::remove_file(&path).map_err(io(&path))?;
                }
            }
        }
        for path in visited.into_iter().rev() {
            if fs::read_dir(&path).map_err(io(&path))?.next().is_none() {
                fs::remove_dir(&path).map_err(io(&path))?;
            }
        }
        for (name, id) in wanted {
            let path = upstream.join(name);
            let value = if symbolic {
                format!("ref: upstream/{}", name.display())
            } else {
                id.clone()
            };
            if read_trim(&path).as_deref() != Some(&value) {
                real_dir(upstream, name.parent().unwrap())?;
                write_new(&path, &format!("{value}\n"))?;
            }
        }
        Ok(())
    }

    pub fn private_for(&self, worktree: &Path, branch: &str) -> Result<Private> {
        self.private_with(worktree, branch, Layout::Bound)
    }

    pub fn private_in_place(&self, worktree: &Path, branch: &str) -> Result<Private> {
        self.private_with(worktree, branch, Layout::InPlace)
    }

    fn repository_admin(&self, worktree: &Path) -> Result<PathBuf> {
        let marker = worktree.join(".git");
        let wanted = marker.canonicalize().unwrap_or(marker);
        let admins = self.project.join(".git").join("worktrees");
        fs::read_dir(&admins)
            .map_err(io(&admins))?
            .flatten()
            .map(|e| e.path())
            .find(|a| {
                read_trim(&a.join("gitdir")).is_some_and(|g| {
                    let g = PathBuf::from(g);
                    g.canonicalize().unwrap_or(g) == wanted
                })
            })
            .ok_or_else(|| Error::Git {
                args: "worktree list".into(),
                said: format!(
                    "the repository has no worktree registered at {}",
                    worktree.display()
                ),
            })
    }

    fn in_place_admin(&self, dir: &Path, common: &Path, worktree: &Path) -> Result<PathBuf> {
        let repository = self.repository_admin(worktree)?;
        let admin = real_dir(dir, Path::new("admin"))?;
        if !admin.join("HEAD").exists() {
            let head = read_trim(&repository.join("HEAD")).ok_or_else(|| Error::Git {
                args: "worktree HEAD".into(),
                said: format!("{} has no HEAD", repository.display()),
            })?;
            let index = repository.join("index");
            if index.exists() {
                copy_keeping_time(&index, &admin.join("index"))?;
            }
            write_new(&admin.join("HEAD"), &format!("{head}\n"))?;
        }
        write_new(&admin.join("commondir"), &format!("{}\n", common.display()))?;
        write_new(
            &admin.join("gitdir"),
            &format!("{}\n", worktree.join(".git").display()),
        )?;
        write_new(&admin.join("config.worktree"), "")?;
        write_new(
            &dir.join("repository-admin"),
            &repository.display().to_string(),
        )?;
        write_new(&dir.join("layout"), IN_PLACE)?;
        write_new(
            &worktree.join(".git"),
            &format!("gitdir: {}\n", admin.display()),
        )?;
        Ok(admin)
    }

    fn give_back(dir: &Path, worktree: &Path) {
        if !in_place(dir) {
            return;
        }
        let Some(repository) = read_trim(&dir.join("repository-admin")).map(PathBuf::from) else {
            return;
        };
        let admin = dir.join("admin");
        for file in ["HEAD", "index"] {
            if admin.join(file).exists() {
                let _ = copy_keeping_time(&admin.join(file), &repository.join(file));
            }
        }
        let _ = write_new(
            &worktree.join(".git"),
            &format!("gitdir: {}\n", repository.display()),
        );
        let _ = fs::remove_file(dir.join("layout"));
    }

    fn private_with(&self, worktree: &Path, branch: &str, layout: Layout) -> Result<Private> {
        static PREPARE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = PREPARE.lock().unwrap_or_else(|e| e.into_inner());
        super::name_ok(branch)?;
        run(
            &self.project,
            ["check-ref-format", &format!("refs/heads/{branch}")],
            &[],
        )?;
        let branch = branch.to_owned();
        let dir = self.private_dir(&branch);
        fs::create_dir_all(&dir).map_err(io(&dir))?;
        let common = real_dir(&dir, Path::new("common"))?;
        let initialized = dir.join("initialized");
        let fresh = !initialized.exists();
        for path in [
            "objects",
            "objects/info",
            "refs",
            "refs/remotes",
            "worktrees",
            "upstream",
            "refs/x100",
            "logs",
        ] {
            if fresh {
                real_dir(&common, Path::new(path))?;
            } else {
                super::private_ref::directory(&common, Path::new(path))
                    .map_err(io(common.join(path)))?;
            }
        }
        let repository_objects = self.project.join(".git").join("objects");
        let repository_objects = repository_objects
            .canonicalize()
            .unwrap_or(repository_objects);
        if layout == Layout::Bound {
            Self::give_back(&dir, worktree);
        }
        let p = Private {
            layout,
            admin: None,
            repository_objects: repository_objects.clone(),
            branch: branch.clone(),
            objects: common.join("objects"),
            info: common.join("objects/info"),
            shared: real_dir(&dir, Path::new("shared"))?,
            refs: common.join("refs"),
            logs: common.join("logs"),
            commondir: dir.join("commondir"),
            common: common.clone(),
        };
        if fresh {
            UPSTREAM_REFRESHES
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&dir);
            let config = self.sanitized_config()?;
            let config = fs::read_to_string(&config).map_err(io(&config))?;
            let who = branch.rsplit('/').next().unwrap_or(&branch);
            let config = format!(
                "{config}[user]\n\tname = x100 {who}\n\temail = {who}@x100.localhost\n\
                 [gc]\n\tauto = 0\n[maintenance]\n\tauto = false\n"
            );
            write_new(&common.join("config"), &config)?;
            let real = self.project.join(".git");
            let head =
                read_trim(&real.join("HEAD")).unwrap_or_else(|| "ref: refs/heads/main".into());
            write_new(&common.join("HEAD"), &format!("{head}\n"))?;
            real_dir(&common, Path::new("info"))?;
            let exclude = fs::read_to_string(real.join("info").join("exclude")).unwrap_or_default();
            write_new(&common.join("info").join("exclude"), &exclude)?;
            if let Ok(shallow) = fs::read_to_string(real.join("shallow")) {
                write_new(&common.join("shallow"), &shallow)?;
            }

            let packed = common.join("packed-refs");
            if packed.exists() {
                fs::remove_file(&packed).map_err(io(&packed))?;
            }
            write_new(&initialized, "1\n")?;
        }
        let alternate = match layout {
            Layout::Bound => &p.shared,
            Layout::InPlace => &repository_objects,
        };
        write_new(
            &p.info.join("alternates"),
            &format!("{}\n", alternate.display()),
        )?;
        write_new(&p.commondir, &format!("{}\n", common.display()))?;
        for (name, text) in [
            ("branch", branch.clone()),
            ("worktree", worktree.display().to_string()),
        ] {
            write_new(&dir.join(name), &text)?;
        }
        let mut p = p;
        if layout == Layout::InPlace {
            p.admin = Some(self.in_place_admin(&dir, &common, worktree)?);
        }
        Self::refresh_upstream(&dir, &upstream_tips(&self.tips()?))?;
        let repairing = self.unresolved_head(worktree, &branch)?.is_some();
        let previous = super::private_ref::tip(&common, &branch);
        if !repairing {
            self.sync_in();
        }
        if previous.is_none() {
            let name = format!("refs/heads/{branch}");
            let tip = run_raw(
                &self.project,
                ["rev-parse", "--verify", "--quiet", &name],
                &[],
            )?;
            if tip.status.success() {
                super::private_ref::set(
                    &common,
                    &branch,
                    &String::from_utf8_lossy(&tip.stdout),
                    previous.as_deref(),
                )
                .map_err(io(&common))?;
            } else if tip.status.code() != Some(1) || !repairing {
                return Err(Error::Git {
                    args: format!("rev-parse --verify {name}"),
                    said: super::said(&tip),
                });
            }
        }

        Ok(p)
    }

    pub fn forget_private(&self, worktree: &Path) {
        self.sync_in();
        if self.store_of(worktree).is_some_and(|d| in_place(&d)) {
            let _ = self.take_index(worktree);
        }
        let Ok(entries) = fs::read_dir(self.privates()) else {
            return;
        };
        for e in entries.flatten() {
            let dir = e.path();
            if read_trim(&dir.join("worktree")).is_some_and(|w| Path::new(&w) == worktree) {
                Self::give_back(&dir, worktree);
                let mut refreshed = UPSTREAM_REFRESHES.lock().unwrap_or_else(|e| e.into_inner());
                refreshed.remove(&dir);
                let _ = fs::remove_dir_all(&dir);
            }
        }
    }

    pub(super) fn own_branch(&self, worktree: &Path) -> Option<String> {
        self.store_of(worktree)
            .and_then(|d| read_trim(&d.join("branch")))
    }

    fn store_of(&self, worktree: &Path) -> Option<PathBuf> {
        fs::read_dir(self.privates())
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|d| read_trim(&d.join("worktree")).is_some_and(|w| Path::new(&w) == worktree))
    }

    pub(super) fn take_index(&self, worktree: &Path) -> Result<()> {
        let Some(dir) = self.store_of(worktree) else {
            return Ok(());
        };
        let staged = run(worktree, ["ls-files", "-s", "-z"], &[])?.stdout;
        let mut ids = Vec::new();
        for entry in staged
            .split(|b| *b == 0)
            .filter(|e| !e.is_empty() && !e.starts_with(b"160000 "))
        {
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

    pub(super) fn nothing_in_progress(&self, worktree: &Path, action: &str) -> Result<()> {
        let admin = match self.store_of(worktree).filter(|d| in_place(d)) {
            Some(store) => store.join("admin"),
            None => PathBuf::from(out(
                worktree,
                ["rev-parse", "--path-format=absolute", "--git-dir"],
                &[],
            )?),
        };
        let admin = admin.as_path();
        let found: Vec<(&str, &str)> = [
            ("MERGE_HEAD", "git merge --abort"),
            ("CHERRY_PICK_HEAD", "git cherry-pick --abort"),
            ("REVERT_HEAD", "git revert --abort"),
            ("rebase-merge", "git rebase --abort"),
            ("rebase-apply", "git rebase --abort"),
            ("sequencer", "git cherry-pick --abort"),
        ]
        .into_iter()
        .filter(|(name, _)| fs::symlink_metadata(admin.join(name)).is_ok())
        .collect();
        let Some((_, abort)) = found.first() else {
            return Ok(());
        };
        let names: Vec<&str> = found.iter().map(|(name, _)| *name).collect();
        Err(Error::Git {
            args: action.into(),
            said: format!(
                "{} has a merge, cherry-pick, revert or rebase in progress ({}). Finish it, or drop \
                 it with `{abort}`, then try again, so that x100's {action} does not end it for you.",
                worktree.display(),
                names.join(", ")
            ),
        })
    }

    fn tips(&self) -> Result<HashMap<String, String>> {
        run(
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
    }

    pub fn sync_in(&self) -> Synced {
        let mut synced = Synced::default();
        let Ok(entries) = fs::read_dir(self.privates()) else {
            return synced;
        };
        let Ok(tips) = self.tips() else {
            return synced;
        };
        let upstream = upstream_tips(&tips);
        for e in entries.flatten() {
            let dir = e.path();
            let Some(branch) = read_trim(&dir.join("branch")) else {
                continue;
            };
            let _ = Self::refresh_upstream(&dir, &upstream);
            let Some(tip) = super::private_ref::tip(&dir.join("common"), &branch) else {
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
            said: why,
        };
        if !hex(tip) {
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
        let list = self
            .locking_worktrees(|| {
                run(
                    &self.project,
                    ["rev-list", "--objects", tip, "--not", "--all"],
                    &alt,
                )
            })?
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
        self.locking_worktrees(|| {
            run(
                &self.project,
                ["rev-list", "--objects", "--quiet", tip, "--not", "--all"],
                &[],
            )
        })
        .map_err(|e| refuse(format!("it names objects the repository lacks: {e}")))?;
        let mut args = vec![
            "update-ref",
            "-m",
            "x100: taken from its sandbox",
            &name,
            tip,
        ];
        if !real.is_empty() {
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
        }
        args.push(&real);
        run(&self.project, args, &[]).map(drop)
    }

    pub fn sync_out(&self, seen: &Synced) {
        if seen.0.is_empty() {
            return;
        }
        let Ok(tips) = self.tips() else {
            return;
        };

        let upstream = upstream_tips(&tips);
        for (dir, branch, was) in &seen.0 {
            let _ = Self::refresh_upstream(dir, &upstream);
            let Some(now) = tips.get(&format!("refs/heads/{branch}")) else {
                continue;
            };
            if now != was {
                let _ = super::private_ref::set(&dir.join("common"), branch, now, Some(was));
            }
        }
    }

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

    pub(super) fn synced<T>(&self, f: impl FnOnce(&Synced) -> Result<T>) -> Result<T> {
        let seen = self.sync_in();
        let r = f(&seen);
        self.sync_out(&seen);
        r
    }
}

pub(super) fn piped(
    dir: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    input: &[u8],
) -> Result<Vec<u8>> {
    let mut c = command(dir, args, env);
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = super::started(&mut c).map_err(io(dir))?;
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
