//! An agent's build output (ADD-29): the cargo target directories its builds leave in its
//! worktree, in its sandbox's home and in its sandbox's `/tmp`. Measured after each of its turns,
//! said to it in the next turn's input once past the daemon's cap, and removed by the daemon
//! when the disk runs low and the agent is idle.
//!
//! A directory is a cargo target when cargo wrote its marks in it: a `CACHEDIR.TAG` that carries
//! the cache-directory signature and says cargo made it, or a `debug/.fingerprint`. Never a
//! folder's name or size: a Java project's `target` is not one. Nothing here follows a symlink,
//! so a link planted in a sandbox's home to a folder elsewhere is neither measured nor removed.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use x100_core::agent::AgentState;
use x100_core::capacity::ByteCount;
use x100_core::fold::ProjectState;
use x100_core::id::AgentId;
use x100_core::sandbox::BuildDir;
use x100_core::settings::DaemonSettings;

/// The first line of every `CACHEDIR.TAG`, from the cache directory tagging specification.
const SIGNATURE: &str = "Signature: 8a477f597d28d172789f06886806bc55";

/// How deep below a root a target directory is looked for.
const DEPTH: usize = 6;

/// How many directory entries one walk reads before it stops and says its figures are least
/// values. A workspace's `target` holds a few hundred thousand.
pub(crate) const ENTRIES: usize = 4_000_000;

/// The file in a sandbox's home that the cargo shim holds, shared, for as long as a build it
/// took a slot for runs (`x100d::contain`). The daemon takes it exclusively before it removes
/// anything there, so a build never starts or runs in a directory being removed.
pub(crate) const BUILDING: &str = ".x100-building";

/// What a measure found.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Measured {
    /// Largest first.
    pub dirs: Vec<BuildDir>,
    /// The walk stopped at its bound.
    pub partial: bool,
}

/// Whether `dir` is a cargo target directory, by what cargo wrote in it. A symlink is not.
pub(crate) fn is_cargo_target(dir: &Path) -> bool {
    match fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => {}
        _ => return false,
    }
    let tag = dir.join("CACHEDIR.TAG");
    if let Ok(m) = fs::symlink_metadata(&tag)
        && m.is_file()
        && let Ok(mut f) = File::open(&tag)
    {
        let mut head = [0u8; 256];
        let n = f.read(&mut head).unwrap_or(0);
        let head = String::from_utf8_lossy(&head[..n]);
        if head.lines().next().is_some_and(|l| l.trim() == SIGNATURE) && head.contains("cargo") {
            return true;
        }
    }
    ["debug", "release"].iter().any(|profile| {
        fs::symlink_metadata(dir.join(profile).join(".fingerprint")).is_ok_and(|m| m.is_dir())
    })
}

/// The cargo target directories under `roots` and the disk each takes, largest first.
pub(crate) fn measure(roots: &[PathBuf]) -> Measured {
    measure_within(roots, ENTRIES)
}

fn measure_within(roots: &[PathBuf], entries: usize) -> Measured {
    let mut budget = entries;
    let mut found = Vec::new();
    for root in roots {
        find(root, 0, &mut budget, &mut found);
    }
    let mut seen = HashSet::new();
    let mut dirs: Vec<BuildDir> = found
        .into_iter()
        .map(|path| {
            let bytes = ByteCount(size(&path, &mut budget, &mut seen));
            BuildDir { path, bytes }
        })
        .collect();
    dirs.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    Measured {
        dirs,
        partial: budget == 0,
    }
}

fn find(dir: &Path, depth: usize, budget: &mut usize, out: &mut Vec<PathBuf>) {
    if is_cargo_target(dir) {
        out.push(dir.to_owned());
        return;
    }
    if depth >= DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        // `file_type` does not follow a link.
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if matches!(entry.file_name().to_str(), Some(".git" | "node_modules")) {
            continue;
        }
        find(&entry.path(), depth + 1, budget, out);
    }
}

/// The disk `path` takes: the blocks its files hold, a file with several links once.
fn size(path: &Path, budget: &mut usize, seen: &mut HashSet<(u64, u64)>) -> u64 {
    let mut total = 0;
    let mut stack = vec![path.to_owned()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if *budget == 0 {
                return total;
            }
            *budget -= 1;
            let Ok(m) = entry.metadata() else { continue };
            if m.is_dir() {
                stack.push(entry.path());
            } else if m.nlink() <= 1 || seen.insert((m.dev(), m.ino())) {
                total += m.blocks() * 512;
            }
        }
    }
    total
}

/// Why a directory was not removed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// It is not under one of the agent's own roots, or a link lies on the way to it.
    Outside,
    /// It is not a cargo target directory now, whatever it was when measured.
    NotATarget,
    /// A build of the agent holds its building lock.
    Building,
    Failed(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Outside => write!(f, "it is not inside the agent's own folders"),
            Refused::NotATarget => write!(f, "it is not a cargo target directory"),
            Refused::Building => write!(f, "a build of the agent is running"),
            Refused::Failed(why) => write!(f, "{why}"),
        }
    }
}

/// Removes `path`, a cargo target directory under one of `roots`, and says how much disk it
/// took. First the checks that keep this from removing anything else: it must lie inside a root
/// by a path with no link in it, and be a cargo target now. The agent's `locks` are taken
/// exclusively without waiting, and held while it is removed: a build that holds one is a build
/// running, and one that starts meanwhile waits for it.
pub(crate) fn remove(
    roots: &[PathBuf],
    locks: &[PathBuf],
    path: &Path,
) -> Result<ByteCount, Refused> {
    if !roots.iter().any(|root| inside(root, path)) {
        return Err(Refused::Outside);
    }
    if !is_cargo_target(path) {
        return Err(Refused::NotATarget);
    }
    let mut held = Vec::new();
    for lock in locks {
        if let Some(file) = lock_file(lock) {
            match nix::fcntl::Flock::lock(file, nix::fcntl::FlockArg::LockExclusiveNonblock) {
                Ok(guard) => held.push(guard),
                Err(_) => return Err(Refused::Building),
            }
        }
    }
    let mut budget = usize::MAX;
    let bytes = size(path, &mut budget, &mut HashSet::new());
    fs::remove_dir_all(path).map_err(|e| Refused::Failed(format!("{}: {e}", path.display())))?;
    drop(held);
    Ok(ByteCount(bytes))
}

/// The lock file as the daemon opens it: only where the sandbox's home exists, and never made
/// by the daemon, whose open would otherwise make a file in a home that is gone.
fn lock_file(lock: &Path) -> Option<File> {
    File::open(lock).ok()
}

/// Whether `path` lies below `root` with no symlink anywhere from `root` down to it.
fn inside(root: &Path, path: &Path) -> bool {
    let Ok(rest) = path.strip_prefix(root) else {
        return false;
    };
    if rest.as_os_str().is_empty() {
        return false;
    }
    let mut at = root.to_owned();
    for part in rest.components() {
        match part {
            std::path::Component::Normal(name) => at.push(name),
            _ => return false,
        }
        if !fs::symlink_metadata(&at).is_ok_and(|m| !m.file_type().is_symlink()) {
            return false;
        }
    }
    true
}

/// The worktrees of `agent` under a project's `.x100/worktrees`: its own, and one for each task
/// it ran several of at once.
pub(crate) fn worktrees(project_dir: &Path, agent: AgentId) -> Vec<PathBuf> {
    let base = project_dir.join(".x100").join("worktrees");
    let own = agent.to_string();
    let mut out = Vec::new();
    for entry in fs::read_dir(&base).into_iter().flatten().flatten() {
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

/// Whether `free` disk is under the daemon's start floor and the margin above it, which is when
/// idle agents' build output goes. Exactly at it is not short.
pub(crate) fn short_of_disk(settings: &DaemonSettings, free: ByteCount) -> bool {
    free.0
        < settings
            .disk_floor
            .0
            .saturating_add(settings.build_cleanup_margin.0)
}

/// The cargo target directories the daemon may remove for want of disk: those last measured for
/// agents that are idle or between tasks, largest first. Not an agent that is working, one that
/// is `busy` (a driver mid-turn, starting or stopping), or one running a process: it is building,
/// or may be.
pub(crate) fn idle_targets(
    state: &ProjectState,
    busy: &HashSet<AgentId>,
) -> Vec<(AgentId, BuildDir)> {
    let mut out: Vec<(AgentId, BuildDir)> = state
        .agents()
        .filter(|a| {
            a.state != AgentState::Working && a.processes.is_empty() && !busy.contains(&a.id)
        })
        .flat_map(|a| {
            a.build_output
                .iter()
                .flat_map(|o| o.dirs.iter().map(|d| (a.id, d.clone())))
        })
        .collect();
    out.sort_by(|a, b| {
        b.1.bytes
            .cmp(&a.1.bytes)
            .then_with(|| a.1.path.cmp(&b.1.path))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::event::{Envelope, ProjectEvent, Seq};
    use x100_core::party::Actor;
    use x100_core::process::{Process, ProcessName};
    use x100_core::sandbox::BuildOutput;
    use x100_core::testing::fernleaf;
    use x100_core::time::Timestamp;

    const CARGO_TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n";

    fn write(path: &Path, bytes: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![7u8; bytes]).unwrap();
    }

    /// A target directory as cargo leaves one, holding `files` files of 64 KiB.
    fn target(at: &Path, files: usize) {
        fs::create_dir_all(at.join("debug/.fingerprint")).unwrap();
        fs::write(at.join("CACHEDIR.TAG"), CARGO_TAG).unwrap();
        for i in 0..files {
            write(&at.join(format!("debug/deps/lib{i}.rlib")), 64 * 1024);
        }
    }

    fn tree() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn a_directory_is_a_cargo_target_by_what_cargo_wrote_in_it() {
        let dir = tree();
        let root = dir.path();
        target(&root.join("a/target"), 1);
        assert!(is_cargo_target(&root.join("a/target")));
        // Cargo's marks without the tag: an older cargo's directory.
        fs::create_dir_all(root.join("old/release/.fingerprint")).unwrap();
        assert!(is_cargo_target(&root.join("old")));
        // The name is not enough, nor the size, nor another tool's cache tag.
        write(&root.join("java/target/classes/A.class"), 1024);
        assert!(!is_cargo_target(&root.join("java/target")));
        fs::create_dir_all(root.join("cache")).unwrap();
        fs::write(
            root.join("cache/CACHEDIR.TAG"),
            "Signature: 8a477f597d28d172789f06886806bc55\n# a browser's cache\n",
        )
        .unwrap();
        assert!(!is_cargo_target(&root.join("cache")));
        fs::create_dir_all(root.join("faked")).unwrap();
        fs::write(root.join("faked/CACHEDIR.TAG"), "cargo made this\n").unwrap();
        assert!(!is_cargo_target(&root.join("faked")), "no signature");
        // A link to a target is not one, so it is neither measured nor removed through.
        std::os::unix::fs::symlink(root.join("a/target"), root.join("link")).unwrap();
        assert!(!is_cargo_target(&root.join("link")));
    }

    #[test]
    fn a_measure_finds_each_cargo_target_and_only_those_largest_first() {
        let dir = tree();
        let root = dir.path();
        target(&root.join("work/target"), 8);
        target(&root.join("work/crates/x/target"), 2);
        write(&root.join("work/src/main.rs"), 100_000);
        write(&root.join("work/java/target/classes/A.class"), 5_000_000);
        write(&root.join("work/.git/objects/big"), 5_000_000);
        target(&root.join("work/.git/target"), 4);
        std::os::unix::fs::symlink(root.join("work/target"), root.join("work/alias")).unwrap();
        let outside = tree();
        target(&outside.path().join("elsewhere/target"), 3);
        std::os::unix::fs::symlink(outside.path().join("elsewhere"), root.join("work/escape"))
            .unwrap();

        let found = measure(&[root.join("work")]);
        let paths: Vec<_> = found.dirs.iter().map(|d| d.path.clone()).collect();
        assert_eq!(
            paths,
            vec![root.join("work/target"), root.join("work/crates/x/target")],
            "the Java target, .git, the link and what it points outside to are not counted"
        );
        assert!(!found.partial);
        assert!(
            found.dirs[0].bytes.0 >= 8 * 64 * 1024,
            "{:?}",
            found.dirs[0]
        );
        assert!(found.dirs[0].bytes > found.dirs[1].bytes);
        assert!(
            found.dirs[0].bytes.0 < 8 * 64 * 1024 + 64 * 1024,
            "a source file and the Java target are not in it: {:?}",
            found.dirs[0]
        );
    }

    #[test]
    fn a_file_with_several_links_is_counted_once() {
        let dir = tree();
        let root = dir.path();
        target(&root.join("t"), 1);
        let from = root.join("t/debug/deps/lib0.rlib");
        for i in 0..4 {
            fs::hard_link(&from, root.join(format!("t/debug/linked{i}"))).unwrap();
        }
        let found = measure(&[root.to_owned()]);
        assert_eq!(found.dirs.len(), 1);
        assert!(found.dirs[0].bytes.0 < 2 * 64 * 1024, "{:?}", found.dirs[0]);
    }

    #[test]
    fn a_walk_past_its_bound_stops_and_says_so() {
        let dir = tree();
        target(&dir.path().join("t"), 40);
        let found = measure_within(&[dir.path().to_owned()], 10);
        assert!(found.partial);
        let all = measure_within(&[dir.path().to_owned()], 1_000_000);
        assert!(!all.partial);
        assert!(
            found.dirs.iter().map(|d| d.bytes.0).sum::<u64>()
                < all.dirs.iter().map(|d| d.bytes.0).sum::<u64>()
        );
    }

    #[test]
    fn a_removal_takes_the_target_and_nothing_beside_it() {
        let dir = tree();
        let root = dir.path();
        target(&root.join("work/target"), 3);
        write(&root.join("work/src/main.rs"), 10);
        write(&root.join("work/.git/HEAD"), 10);
        write(&root.join("work/log.txt"), 10);
        let lock = root.join("home/.x100-building");
        write(&lock, 0);
        let bytes = remove(&[root.join("work")], &[lock], &root.join("work/target")).unwrap();
        assert!(bytes.0 >= 3 * 64 * 1024, "{bytes:?}");
        assert!(!root.join("work/target").exists());
        for kept in ["work/src/main.rs", "work/.git/HEAD", "work/log.txt"] {
            assert!(root.join(kept).exists(), "{kept} was removed");
        }
    }

    #[test]
    fn a_removal_refuses_what_is_not_the_agents_cargo_target() {
        let dir = tree();
        let root = dir.path();
        let outside = tree();
        target(&outside.path().join("their/target"), 1);
        write(&root.join("work/java/target/classes/A.class"), 10);
        target(&root.join("work/target"), 1);
        std::os::unix::fs::symlink(outside.path().join("their"), root.join("work/link")).unwrap();
        std::os::unix::fs::symlink(root.join("work/target"), root.join("work/alias")).unwrap();
        let roots = [root.join("work")];
        let no = |path: PathBuf| remove(&roots, &[], &path).unwrap_err();
        assert_eq!(no(outside.path().join("their/target")), Refused::Outside);
        assert_eq!(
            no(root.join("work/link/target")),
            Refused::Outside,
            "a link on the way"
        );
        assert_eq!(
            no(root.join("work/alias")),
            Refused::Outside,
            "a link to the target"
        );
        assert_eq!(no(root.join("work")), Refused::Outside, "a root itself");
        assert_eq!(no(root.join("work/../work/target")), Refused::Outside);
        assert_eq!(no(root.join("work/java/target")), Refused::NotATarget);
        assert_eq!(no(root.join("work/java")), Refused::NotATarget);
        assert!(root.join("work/java/target/classes/A.class").exists());
        assert!(root.join("work/target").exists());
        assert!(outside.path().join("their/target/CACHEDIR.TAG").exists());
    }

    #[test]
    fn a_target_whose_build_holds_the_lock_is_left_alone_and_a_build_waits_for_a_removal() {
        use nix::fcntl::{Flock, FlockArg};
        let dir = tree();
        let root = dir.path();
        target(&root.join("work/target"), 2);
        let lock = root.join("home/.x100-building");
        write(&lock, 0);
        let roots = [root.join("work")];
        // The cargo shim holds it shared for as long as a build runs.
        let build = Flock::lock(File::open(&lock).unwrap(), FlockArg::LockSharedNonblock)
            .map_err(|(_, e)| e)
            .unwrap();
        let again = remove(
            &roots,
            std::slice::from_ref(&lock),
            &root.join("work/target"),
        );
        assert_eq!(again.unwrap_err(), Refused::Building);
        assert!(root.join("work/target/CACHEDIR.TAG").exists());
        drop(build);
        remove(
            &roots,
            std::slice::from_ref(&lock),
            &root.join("work/target"),
        )
        .unwrap();
        assert!(!root.join("work/target").exists());
    }

    #[test]
    fn an_agents_worktrees_are_its_own_and_its_tasks() {
        let dir = tree();
        let agent = AgentId::from_u128(5);
        let other = AgentId::from_u128(6);
        let base = dir.path().join(".x100/worktrees");
        for name in [
            agent.to_string(),
            format!("{agent}-tsk_one"),
            other.to_string(),
            format!("{other}-{agent}"),
        ] {
            fs::create_dir_all(base.join(name)).unwrap();
        }
        let found: Vec<_> = worktrees(dir.path(), agent)
            .into_iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(found, vec![agent.to_string(), format!("{agent}-tsk_one")]);
    }

    /// The fernleaf scenario with a measure for each of `agents`.
    fn measured(agents: &[AgentId]) -> ProjectState {
        let f = fernleaf();
        let mut state = ProjectState::fold(&f.log).unwrap();
        for (seq, (i, agent)) in (f.log.len() as u64 + 1..).zip(agents.iter().enumerate()) {
            let output = BuildOutput {
                at: Timestamp::from_millis(1),
                dirs: vec![x100_core::sandbox::BuildDir {
                    path: format!("/work/{i}/target").into(),
                    bytes: ByteCount::gib(10 + i as u64),
                }],
                partial: false,
            };
            state
                .apply(&Envelope {
                    seq: Seq(seq),
                    at: Timestamp::from_millis(2),
                    by: Actor::Daemon,
                    event: ProjectEvent::BuildOutputMeasured {
                        agent: *agent,
                        output,
                    },
                })
                .unwrap();
        }
        state
    }

    #[test]
    fn the_disk_is_short_under_the_floor_and_its_margin() {
        let settings = DaemonSettings::default();
        assert_eq!(settings.disk_floor, ByteCount::gib(50));
        assert_eq!(settings.build_cleanup_margin, ByteCount::gib(20));
        assert_eq!(settings.build_output_cap, ByteCount::gib(30));
        assert!(short_of_disk(&settings, ByteCount::gib(39)));
        assert!(short_of_disk(
            &settings,
            ByteCount(ByteCount::gib(70).0 - 1)
        ));
        assert!(!short_of_disk(&settings, ByteCount::gib(70)));
        assert!(!short_of_disk(&settings, ByteCount::gib(275)));
    }

    #[test]
    fn only_agents_that_are_idle_are_chosen_and_the_largest_goes_first() {
        let f = fernleaf();
        let all = [f.backend, f.frontend, f.research, f.migrations];
        let mut state = measured(&all);
        let idle: Vec<AgentId> = all
            .into_iter()
            .filter(|id| {
                let a = state.agent(*id).unwrap();
                a.state != AgentState::Working && a.processes.is_empty()
            })
            .collect();
        assert!(idle.len() >= 2, "the scenario leaves agents idle: {idle:?}");
        let (x, y) = (idle[0], idle[1]);
        let chosen = |state: &ProjectState, busy: &[AgentId]| -> Vec<AgentId> {
            idle_targets(state, &busy.iter().copied().collect())
                .into_iter()
                .map(|(agent, _)| agent)
                .filter(|agent| [x, y].contains(agent))
                .collect()
        };
        assert_eq!(chosen(&state, &[]).len(), 2);
        let sizes: Vec<u64> = idle_targets(&state, &HashSet::new())
            .iter()
            .map(|(_, d)| d.bytes.0)
            .collect();
        assert!(
            sizes.windows(2).all(|w| w[0] >= w[1]),
            "largest first: {sizes:?}"
        );
        // A driver mid-turn: its agent is left alone, and the other is still chosen.
        assert_eq!(chosen(&state, &[y]), vec![x]);
        // A process the agent runs: it may be building.
        state
            .apply(&Envelope {
                seq: Seq(state.seq().map_or(1, |s| s.0 + 1)),
                at: Timestamp::from_millis(3),
                by: Actor::Daemon,
                event: ProjectEvent::ProcessStarted(Process {
                    agent: x,
                    name: ProcessName("server".into()),
                    command: "cargo run".into(),
                }),
            })
            .unwrap();
        assert_eq!(chosen(&state, &[]), vec![y]);
        assert!(chosen(&state, &[y]).is_empty());
    }
}
