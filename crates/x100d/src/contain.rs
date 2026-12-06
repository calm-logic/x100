//! What contains drivers on this machine: the sandbox backend, tried once at start so a machine
//! that cannot make a sandbox says why before any driver is started, and the programs every
//! sandbox shows.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use x100_sandbox::toolchain::Node;
use x100_sandbox::{Backend, Bubblewrap, Container, Runtime, SandboxSpec, Toolchain};

use crate::config::{Config, SandboxKind};

/// Where sandboxes keep their own directories, under the data directory. Short, since a Codex
/// driver's socket is made under it.
pub fn dir(config: &Config) -> PathBuf {
    config.data_dir.join("sb")
}

/// Unique to this daemon's data directory, which no other daemon can hold at the same time: a
/// sandbox's name starts with it, so one daemon's leftovers are told from another's.
pub fn tag(config: &Config) -> String {
    let path = config.data_dir.display().to_string();
    // FNV-1a: a stable hash with no dependency, for a name, not for security.
    let hash = path.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("x{:08x}", hash as u32)
}

/// The `cargo` every sandbox finds first on its `PATH`, made by [`build_shim`] with `{real}`, the
/// cargo it runs. What it limits builds by comes from the command's environment, which the
/// daemon sets from its settings (`x100_orch::sandbox`, `build_env`): the slots' folder
/// (`X100_BUILD_SLOTS`), how many (`X100_BUILD_SLOT_COUNT`) and the free memory a build waits
/// for (`X100_BUILD_MEMORY_FLOOR`, bytes).
///
/// A command that compiles takes the first free `slot<i>` there with `flock -n`, exclusive, the
/// way the builder's own wrapper does, so the two can share a folder. It holds it for as long as
/// cargo runs; `-o` keeps the lock from what cargo starts, so a server a test left running holds
/// nothing. Inside the slot it waits for the memory floor, then runs cargo at the lowest CPU and
/// IO priority: `nice` and `ionice` on Linux, `taskpolicy -b` where there is no `ionice`, as on
/// macOS (not tried there), and as it is where neither is found. While every slot is held it says so once and tries again every two seconds. The
/// held slot is passed down as `X100_BUILD_SLOT`, so a cargo started under it takes no second
/// one and never waits on its own. While it runs it also holds `X100_BUILD_LOCK`, a file in the
/// agent's sandbox home, shared with the agent's other builds: the daemon removes an idle agent's
/// build output only holding that lock exclusively. Anything that compiles nothing goes straight through, and so
/// does `cargo run`, which would hold a slot as long as what it runs. Without `flock`, or with no
/// slots, it runs cargo as is.
const SHIM: &str = r#"#!/bin/sh
# Made by x100d (ADD-29): builds in all of its sandboxes together take a slot.
real={real}
# The cargo found when the daemon started may not be shown in this sandbox, such as a wrapper of
# the builder's earlier on the daemon's PATH: then the toolchain the sandbox is told of, then the
# next cargo on PATH that is not this shim.
if [ ! -x "$real" ]; then
  if [ -n "${CARGO_HOME:-}" ] && [ -x "$CARGO_HOME/bin/cargo" ]; then
    real=$CARGO_HOME/bin/cargo
  else
    found=
    rest=$PATH
    while [ -n "$rest" ]; do
      d=${rest%%:*}
      case "$rest" in *:*) rest=${rest#*:} ;; *) rest= ;; esac
      [ -n "$d" ] && [ -x "$d/cargo" ] && ! [ "$d/cargo" -ef "$0" ] && { found=$d/cargo; break; }
    done
    if [ -z "$found" ]; then
      echo "x100: no cargo is shown in this sandbox: not $real, nor in \$CARGO_HOME/bin or on PATH. Show the Rust toolchain in the project's sandbox setup." >&2
      exit 127
    fi
    real=$found
  fi
fi
if [ -n "${X100_BUILD_SLOT_TAKEN:-}" ]; then
  unset X100_BUILD_SLOT_TAKEN
  floor=${X100_BUILD_MEMORY_FLOOR:-0}
  total=$(awk '/^MemTotal:/ {print $2 * 1024}' /proc/meminfo 2>/dev/null)
  if [ -n "$total" ] && [ "$total" -ge "$floor" ]; then
    told=
    while :; do
      free=$(awk '/^MemAvailable:/ {print $2 * 1024}' /proc/meminfo 2>/dev/null)
      [ -z "$free" ] || [ "$free" -ge "$floor" ] && break
      if [ -z "$told" ]; then
        echo "x100: this build waits until $floor bytes of memory are free" >&2
        told=1
      fi
      sleep 2
    done
  fi
  set -- "$real" "$@"
  if command -v ionice >/dev/null 2>&1; then
    set -- ionice -c 2 -n 7 "$@"
  elif command -v taskpolicy >/dev/null 2>&1; then
    set -- taskpolicy -b "$@"
  fi
  command -v nice >/dev/null 2>&1 && set -- nice -n 19 "$@"
  # The agent's own lock, shared with its other builds: while any holds it, the daemon removes
  # nothing the agent built, and a removal under way makes the build wait for it.
  if [ -n "${X100_BUILD_LOCK:-}" ] && command -v flock >/dev/null 2>&1; then
    set -- flock -s -o "$X100_BUILD_LOCK" "$@"
  fi
  exec "$@"
fi
sub=
for a in "$@"; do
  case "$a" in
    +*|-*) ;;
    *) sub=$a; break ;;
  esac
done
case "$sub" in
  build|b|check|c|clippy|test|t|bench|doc|d|rustc|fix) ;;
  *) exec "$real" "$@" ;;
esac
slots=${X100_BUILD_SLOTS:-}
n=${X100_BUILD_SLOT_COUNT:-0}
if [ -n "${X100_BUILD_SLOT:-}" ] || [ -z "$slots" ] || [ "$n" -lt 1 ] \
  || ! command -v flock >/dev/null 2>&1; then
  exec "$real" "$@"
fi
told=
while :; do
  i=0
  while [ "$i" -lt "$n" ]; do
    slot="$slots/slot$i"
    if [ -f "$slot" ]; then
      X100_BUILD_SLOT=$slot X100_BUILD_SLOT_TAKEN=1 flock -n -o -E 249 "$slot" "$0" "$@"
      rc=$?
      [ "$rc" -ne 249 ] && exit "$rc"
    fi
    i=$((i + 1))
  done
  if [ -z "$told" ]; then
    echo "x100: all $n build slots in $slots are taken; this build waits for one" >&2
    told=1
  fi
  sleep 2
done
"#;

/// Where x100's own build slots and the shim that takes them go: beside the sandboxes' own
/// directories, so they are no sandbox's.
pub fn builds_dir_of(data: &Path) -> PathBuf {
    data.join("sb").join("builds")
}

/// Makes `builds/bin/cargo`, the shim every sandbox runs for cargo, after [`backend`] has
/// cleared the sandboxes' directory, for the cargo in `~/.cargo/bin`, which every sandbox
/// shows, or else the first on `PATH`, with x100's own `n` slots beside it. `None` where there
/// is no cargo. Returns `builds`, where the slots are taken from when no folder is set for them.
pub fn build_shim(config: &Config, n: u32) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let real = home
        .map(|h| h.join(".cargo/bin/cargo"))
        .filter(|p| p.is_file())
        .or_else(|| on_path("cargo"))?;
    let at = builds_dir_of(&config.data_dir);
    match write_shim(&at, &real).and_then(|()| x100_orch::ensure_slots(&at, n)) {
        Ok(()) => Some(at),
        Err(e) => {
            eprintln!("x100: no build slots, so sandboxes' builds are not limited: {e}");
            None
        }
    }
}

/// Writes the shim that runs `real` as `at/bin/cargo`.
pub fn write_shim(at: &Path, real: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(at.join("bin"))?;
    let quoted = format!("'{}'", real.display().to_string().replace('\'', "'\\''"));
    let shim = at.join("bin").join("cargo");
    std::fs::write(&shim, SHIM.replace("{real}", &quoted))?;
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))
}

fn sandbox_runs_host_binary(sandbox: SandboxKind, host_is_linux: bool) -> bool {
    match sandbox {
        SandboxKind::Bubblewrap => true,
        SandboxKind::Docker | SandboxKind::Podman => host_is_linux,
    }
}

fn orchestrate_helper_with(
    config: &Config,
    host_is_linux: bool,
    sibling: Option<PathBuf>,
) -> Option<PathBuf> {
    let found = match &config.orchestrate_helper {
        Some(path) => path.clone(),
        None if sandbox_runs_host_binary(config.sandbox, host_is_linux) => sibling?,
        None => return None,
    };
    found.is_file().then_some(found)
}

pub fn orchestrate_helper(config: &Config) -> Option<PathBuf> {
    let sibling = std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name("x100-orchestrate"));
    orchestrate_helper_with(config, cfg!(target_os = "linux"), sibling)
}

pub fn install_orchestrate_helper(config: &Config) {
    let helper = orchestrate_helper(config);
    if helper.is_none() {
        eprintln!("x100d: the orchestration helper is missing, so agents get none");
    }
    if let Err(e) = x100_skills::install_helper(&config.data_dir, helper.as_deref()) {
        eprintln!("x100d: the orchestration helper could not be installed: {e}");
    }
}

/// The backend this machine can make sandboxes with, or why it cannot: it makes one and destroys
/// it. Before that, whatever a daemon killed on this data directory left is removed: the
/// directories of its sandboxes, and the containers of a container backend, whose client's death
/// does not stop them. A bubblewrap sandbox's anchor was reaped with the drivers.
pub async fn backend(config: &Config) -> Result<Arc<dyn Backend>, String> {
    let base = dir(config);
    let _ = std::fs::remove_dir_all(&base);
    let helper = match &config.sandbox_helper {
        Some(h) => h.clone(),
        None => std::env::current_exe()
            .map_err(|e| format!("cannot find the sandbox's helper: {e}"))?
            .with_file_name("x100d-sandbox"),
    };
    if !helper.is_file() {
        return Err(format!(
            "the sandbox's helper {} is missing",
            helper.display()
        ));
    }
    let backend: Arc<dyn Backend> = match config.sandbox {
        SandboxKind::Bubblewrap => Arc::new(Bubblewrap::new(&helper)),
        SandboxKind::Docker | SandboxKind::Podman => {
            let runtime = match config.sandbox {
                SandboxKind::Podman => Runtime::podman(),
                _ => Runtime::docker(),
            };
            let container = Container::new(runtime, &helper);
            container
                .kill_leftovers(&format!("{}-", tag(config)))
                .await
                .map_err(|e| e.to_string())?;
            container.ensure_image().await.map_err(|e| e.to_string())?;
            Arc::new(container)
        }
    };
    probe(&*backend, config, &base).await?;
    Ok(backend)
}

async fn probe(backend: &dyn Backend, config: &Config, base: &Path) -> Result<(), String> {
    let work = base.join("probe-work");
    std::fs::create_dir_all(&work).map_err(|e| format!("making {}: {e}", work.display()))?;
    let paths = x100_sandbox::skill_asset_mounts(&config.data_dir).map_err(|e| e.to_string())?;
    let spec = SandboxSpec {
        name: format!("{}-probe", tag(config)),
        dir: base.join("probe"),
        worktree: work.clone(),
        programs: Vec::new(),
        paths,
        endpoints: Vec::new(),
        network: false,
    };
    let made = backend.create(spec).await;
    let _ = std::fs::remove_dir_all(&work);
    let sandbox = made.map_err(|e| e.to_string())?;
    sandbox.destroy().await.map_err(|e| e.to_string())
}

/// What a sandbox shows read-only so drivers can run: each program's install, found on the
/// daemon's search path, and the Rust toolchain's parts. Never the whole of `~/.cargo`, which can
/// hold a registry token.
pub fn programs(names: &[&str], extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = names
        .iter()
        .filter_map(|n| on_path(n))
        .flat_map(|p| x100_sandbox::program_paths(&p))
        .collect();
    out.extend(toolchain());
    out.extend(extra.iter().filter(|p| p.exists()).cloned());
    out.sort();
    out.dedup();
    // Drop paths already covered by an earlier parent directory mount so bwrap never tries to
    // bind-mount a symlink (like ~/.local/bin/claude) inside an already-mounted read-only parent
    // (like ~/.local).
    let mut compact: Vec<PathBuf> = Vec::with_capacity(out.len());
    for p in out {
        if compact
            .last()
            .is_some_and(|prev| prev.is_dir() && p.starts_with(prev))
        {
            continue;
        }
        compact.push(p);
    }
    compact
}

/// The shared toolchain as it is on this machine now: the Node [`x100_sandbox::toolchain::find_node`]
/// chooses from the daemon's `PATH` and `nvm`'s installs, and x100's Playwright in the builder's
/// cache folder if it is ready, its browsers in the builder's Playwright cache. With a Node and no
/// Playwright ready, also what [`prepare_shared_toolchain`] needs to make one: the Node, x100's
/// folder in the cache and the browsers' folder.
pub fn shared_toolchain() -> (Toolchain, Option<(Node, PathBuf, PathBuf)>) {
    use x100_sandbox::toolchain::{
        browsers_dir, find_node, nvm_dir, playwright_at, playwright_prefix, toolchain_dir,
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let node = find_node(
        std::env::var_os("PATH").as_deref(),
        nvm_dir(home.as_deref()).as_deref(),
    );
    let places = toolchain_dir(home.as_deref()).zip(browsers_dir(home.as_deref()));
    let playwright = places
        .as_ref()
        .and_then(|(dir, browsers)| playwright_at(&playwright_prefix(dir), browsers));
    let missing = match (&node, &playwright, places) {
        (Some(node), None, Some((dir, browsers))) => Some((node.clone(), dir, browsers)),
        _ => None,
    };
    (Toolchain { node, playwright }, missing)
}

/// Installs x100's Playwright in `dir` with `node`'s npm, and its Chromium into `browsers`, as
/// the builder, and returns the toolchain with it. Blocks for as long as the downloads take.
pub fn prepare_shared_toolchain(
    node: Node,
    dir: &Path,
    browsers: &Path,
) -> Result<Toolchain, String> {
    let playwright = x100_sandbox::toolchain::prepare_playwright(dir, &node, browsers)?;
    Ok(Toolchain {
        node: Some(node),
        playwright: Some(playwright),
    })
}

/// The parts of the builder's Rust toolchain every sandbox shows read-only, those there are: never
/// the whole of `~/.cargo`, which can hold a registry token.
pub fn toolchain() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    [".cargo/bin", ".cargo/registry", ".cargo/git", ".rustup"]
        .iter()
        .map(|d| home.join(d))
        .filter(|d| d.is_dir())
        .collect()
}

pub fn on_path(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

#[cfg(test)]
mod slot_tests {
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use super::write_shim;

    /// Long enough for anything here that happens at once; only a failure waits this long.
    const LIMIT: Duration = Duration::from_secs(60);

    /// A stand-in for cargo: a build named `hold…` writes down that it started and runs until
    /// the test releases it; anything else ends at once. Each says what it ran.
    fn fake_cargo(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let at = dir.join("real-cargo");
        std::fs::write(
            &at,
            format!(
                "#!/bin/sh\nd='{d}'\nfor a in \"$@\"; do case \"$a\" in hold*) \
                 echo \"$X100_BUILD_SLOT\" > \"$d/started-$a\"; while [ ! -e \"$d/release\" ]; do sleep 0.05; done ;; \
                 esac; done\necho \"ran $*\"\n",
                d = dir.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
        at
    }

    fn shim(at: &Path, slots: &Path, n: u32, floor: u64) -> Command {
        let mut c = Command::new(at.join("bin/cargo"));
        c.env("X100_BUILD_SLOTS", slots)
            .env("X100_BUILD_SLOT_COUNT", n.to_string())
            .env("X100_BUILD_MEMORY_FLOOR", floor.to_string())
            .env_remove("X100_BUILD_SLOT")
            .env_remove("X100_BUILD_SLOT_TAKEN")
            .stdin(Stdio::null())
            .process_group(0);
        c
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + LIMIT;
        while !done() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn started(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("started-"))
            .count()
    }

    /// How many of the slots are held now, read with the lock itself.
    fn held(slots: &Path, n: u32) -> usize {
        (0..n)
            .filter(|i| {
                let f = std::fs::File::open(slots.join(format!("slot{i}"))).unwrap();
                f.try_lock().is_err()
            })
            .count()
    }

    fn wait_out(child: Child) -> std::process::Output {
        let id = child.id();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(child.wait_with_output()));
        rx.recv_timeout(LIMIT)
            .unwrap_or_else(|_| panic!("{id} ended"))
            .unwrap()
    }

    /// Three builds for two slots: two run, each holding a slot as the lock shows, and the third
    /// says it waits and does not start until one ends. A cargo that builds nothing, and one
    /// started under a held slot, run at once with every slot held, so neither waits on itself.
    /// Then all three finish, each with what cargo said.
    #[test]
    fn three_builds_for_two_slots_run_two_at_a_time_and_a_nested_one_takes_none() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let real = fake_cargo(d);
        let at = d.join("builds");
        write_shim(&at, &real).unwrap();
        x100_orch::ensure_slots(&at, 2).unwrap();
        let builds: Vec<Child> = (0..3)
            .map(|i| {
                let err = std::fs::File::create(d.join(format!("err-{i}"))).unwrap();
                shim(&at, &at, 2, 0)
                    .args(["+stable", "build", &format!("hold{i}")])
                    .stdout(Stdio::piped())
                    .stderr(err)
                    .spawn()
                    .unwrap()
            })
            .collect();
        let waits = || {
            (0..3).any(|i| {
                std::fs::read_to_string(d.join(format!("err-{i}")))
                    .unwrap()
                    .contains("this build waits for one")
            })
        };
        until("two builds start and the third waits", || {
            started(d) == 2 && waits()
        });
        assert_eq!(started(d), 2, "only two run");
        assert_eq!(held(&at, 2), 2, "each running build holds a slot");

        let quick = shim(&at, &at, 2, 0)
            .arg("--version")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&wait_out(quick).stdout),
            "ran --version\n"
        );
        let nested = shim(&at, &at, 2, 0)
            .env("X100_BUILD_SLOT", at.join("slot0"))
            .args(["build", "nested"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&wait_out(nested).stdout),
            "ran build nested\n"
        );
        assert_eq!(started(d), 2, "still only two run");

        std::fs::write(d.join("release"), "").unwrap();
        let mut ran: Vec<String> = builds
            .into_iter()
            .map(|b| {
                let out = wait_out(b);
                assert!(out.status.success());
                String::from_utf8_lossy(&out.stdout).into_owned()
            })
            .collect();
        ran.sort();
        assert_eq!(
            ran,
            [
                "ran +stable build hold0\n",
                "ran +stable build hold1\n",
                "ran +stable build hold2\n"
            ]
        );
        assert_eq!(started(d), 3);
        assert_eq!(held(&at, 2), 0, "every slot is free again");
    }

    /// While a build runs it holds the agent's lock, shared with the agent's other builds, so
    /// the daemon, which takes it exclusively, finds the agent building and removes nothing of
    /// its. A build that finds the daemon holding it waits for the removal to end.
    #[test]
    fn a_build_holds_its_agents_lock_shared_and_waits_for_a_removal_in_progress() {
        use std::fs::File;
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let real = fake_cargo(d);
        let at = d.join("builds");
        write_shim(&at, &real).unwrap();
        x100_orch::ensure_slots(&at, 2).unwrap();
        let lock = d.join("home").join(".x100-building");
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        std::fs::write(&lock, "").unwrap();
        let build = |name: &str| {
            shim(&at, &at, 2, 0)
                .env("X100_BUILD_LOCK", &lock)
                .args(["build", name])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        };
        let daemon_can_take_it = || {
            let f = File::open(&lock).unwrap();
            f.try_lock().is_ok()
        };
        assert!(daemon_can_take_it(), "no build, so nothing holds it");

        // Two builds of one agent run at once, both holding it shared.
        let (first, second) = (build("hold0"), build("hold1"));
        until("both builds start", || started(d) == 2);
        assert!(!daemon_can_take_it(), "the daemon finds the agent building");
        std::fs::write(d.join("release"), "").unwrap();
        for b in [first, second] {
            assert!(wait_out(b).status.success());
        }
        assert!(daemon_can_take_it(), "released when the builds end");

        // The daemon removing: a build takes its slot and waits for the lock.
        std::fs::remove_file(d.join("release")).unwrap();
        for f in std::fs::read_dir(d).unwrap().flatten() {
            if f.file_name().to_string_lossy().starts_with("started-") {
                std::fs::remove_file(f.path()).unwrap();
            }
        }
        let removing = File::open(&lock).unwrap();
        removing.lock().unwrap();
        let waiting = build("hold2");
        until("the build holds a slot", || held(&at, 2) == 1);
        assert_eq!(
            started(d),
            0,
            "cargo does not start while the daemon removes"
        );
        drop(removing);
        until("the build starts once the removal ends", || started(d) == 1);
        std::fs::write(d.join("release"), "").unwrap();
        assert!(wait_out(waiting).status.success());
        assert!(daemon_can_take_it());
    }

    /// The builder's own wrapper and the shim share one folder: a stand-in for the wrapper takes
    /// `slot0` with `flock -n`, and a build in a sandbox skips it and takes `slot1`; the wrapper
    /// then finds `slot1` taken, and a second build waits until one is free.
    #[test]
    fn the_builders_wrapper_and_the_shim_share_the_slots() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let real = fake_cargo(d);
        let at = d.join("theirs");
        write_shim(&d.join("builds"), &real).unwrap();
        x100_orch::ensure_slots(&at, 2).unwrap();
        let wrapper = Command::new("flock")
            .arg("-n")
            .arg(at.join("slot0"))
            .args([
                "sh",
                "-c",
                "touch \"$0/wrapper-holds\"; while [ ! -e \"$0/release\" ]; do sleep 0.05; done",
            ])
            .arg(d)
            .spawn()
            .unwrap();
        until("the wrapper holds slot0", || {
            d.join("wrapper-holds").exists()
        });
        assert_eq!(held(&at, 2), 1);
        let shim_at = d.join("builds");
        let first = shim(&shim_at, &at, 2, 0)
            .args(["build", "hold0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        until("the build starts", || started(d) == 1);
        let took = std::fs::read_to_string(d.join("started-hold0")).unwrap();
        assert_eq!(
            took.trim(),
            at.join("slot1").display().to_string(),
            "it skipped slot0"
        );
        assert_eq!(held(&at, 2), 2, "the wrapper's slot and the build's");
        let theirs = Command::new("flock")
            .args(["-n", "-E", "249"])
            .arg(at.join("slot1"))
            .arg("true")
            .status()
            .unwrap();
        assert_eq!(
            theirs.code(),
            Some(249),
            "the wrapper finds the build's slot taken"
        );
        let err = d.join("err");
        let second = shim(&shim_at, &at, 2, 0)
            .args(["build", "hold1"])
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(&err).unwrap())
            .spawn()
            .unwrap();
        until("the second build waits", || {
            std::fs::read_to_string(&err)
                .unwrap()
                .contains("this build waits for one")
        });
        assert_eq!(started(d), 1, "only one build of the shim's runs");
        std::fs::write(d.join("release"), "").unwrap();
        for b in [first, second] {
            assert!(wait_out(b).status.success());
        }
        assert!(wait_out(wrapper).status.success());
        assert_eq!(started(d), 2);
        assert_eq!(held(&at, 2), 0);
    }

    /// A build that has its slot waits while the machine has less free memory than the floor,
    /// holding the slot, and says so.
    /// tsk_01M8JJVSTY92NFNZE6SKAFR9BD: x100d `dogfood` failed because the cargo the shim was
    /// written for, the first on the daemon's PATH, was not shown in the sandbox, and every cargo
    /// there, the merge's check among them, exited 127 ("ionice: failed to execute …"). The shim
    /// now takes the cargo of the toolchain the sandbox is told of, else the next on PATH that is
    /// not itself, and with none says what to show.
    #[test]
    fn a_cargo_the_sandbox_does_not_show_is_found_in_the_toolchain_it_is_told_of() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let real = fake_cargo(d);
        let at = d.join("builds");
        write_shim(&at, &d.join("gone/cargo")).unwrap();
        x100_orch::ensure_slots(&at, 1).unwrap();
        let toolchain = d.join("cargo-home");
        std::fs::create_dir_all(toolchain.join("bin")).unwrap();
        std::os::unix::fs::symlink(&real, toolchain.join("bin/cargo")).unwrap();
        let other = d.join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::os::unix::fs::symlink(&real, other.join("cargo")).unwrap();
        let path = |dirs: &[&Path]| {
            std::env::join_paths(
                dirs.iter()
                    .map(|p| p.to_path_buf())
                    .chain([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]),
            )
            .unwrap()
        };
        let shim_bin = at.join("bin");
        for args in [&["build", "quick"][..], &["metadata"][..]] {
            // The toolchain the sandbox is told of.
            let out = wait_out(
                shim(&at, &at, 1, 0)
                    .args(args)
                    .env("CARGO_HOME", &toolchain)
                    .env("PATH", path(&[&shim_bin]))
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap(),
            );
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                format!("ran {}", args.join(" "))
            );
            // No toolchain named: the next cargo on PATH after the shim itself.
            let out = wait_out(
                shim(&at, &at, 1, 0)
                    .args(args)
                    .env_remove("CARGO_HOME")
                    .env("PATH", path(&[&shim_bin, &other]))
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap(),
            );
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                format!("ran {}", args.join(" "))
            );
        }
        // None at all, with the shim alone on PATH: it says what to show, as a command not
        // found.
        let out = wait_out(
            shim(&at, &at, 1, 0)
                .args(["build"])
                .env_remove("CARGO_HOME")
                .env("PATH", &shim_bin)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        assert_eq!(out.status.code(), Some(127), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Show the Rust toolchain"),
            "{out:?}"
        );
    }

    #[test]
    fn a_build_waits_in_its_slot_for_the_memory_floor() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let real = fake_cargo(d);
        let at = d.join("builds");
        write_shim(&at, &real).unwrap();
        x100_orch::ensure_slots(&at, 1).unwrap();
        let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap();
        let total: u64 = meminfo
            .lines()
            .find_map(|l| l.strip_prefix("MemTotal:"))
            .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
            .unwrap();
        // All of it but one kilobyte: never free while the machine runs anything.
        let floor = total * 1024 - 1024;
        let err = d.join("err");
        let child = shim(&at, &at, 1, floor)
            .args(["build", "quick"])
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&err).unwrap())
            .spawn()
            .unwrap();
        until("it says it waits for memory", || {
            std::fs::read_to_string(&err)
                .unwrap()
                .contains("waits until")
        });
        assert_eq!(held(&at, 1), 1, "it waits holding its slot");
        let group = nix::unistd::Pid::from_raw(child.id() as i32);
        nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL).unwrap();
        let _ = wait_out(child);
    }

    #[test]
    fn non_linux_container_hosts_withhold_the_host_orchestrate_helper() {
        use super::{Config, SandboxKind, orchestrate_helper_with};

        let dir = tempfile::tempdir().unwrap();
        let sibling = dir.path().join("x100-orchestrate");
        std::fs::write(&sibling, b"host binary").unwrap();
        let linux_bin = dir.path().join("linux-orchestrate");
        std::fs::write(&linux_bin, b"linux binary").unwrap();

        for kind in [SandboxKind::Docker, SandboxKind::Podman] {
            let mut config = Config::new(dir.path());
            config.sandbox = kind;
            assert_eq!(
                orchestrate_helper_with(&config, false, Some(sibling.clone())),
                None
            );
            assert_eq!(
                orchestrate_helper_with(&config, true, Some(sibling.clone())),
                Some(sibling.clone())
            );
            config.orchestrate_helper = Some(linux_bin.clone());
            assert_eq!(
                orchestrate_helper_with(&config, false, Some(sibling.clone())),
                Some(linux_bin.clone())
            );
        }

        let mut bwrap = Config::new(dir.path());
        bwrap.sandbox = SandboxKind::Bubblewrap;
        assert_eq!(
            orchestrate_helper_with(&bwrap, true, Some(sibling.clone())),
            Some(sibling)
        );
    }

    #[test]
    fn programs_drops_paths_covered_by_an_earlier_parent_dir() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("local");
        let bin = parent.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let target = dir.path().join("real-tool");
        std::fs::write(&target, b"bin").unwrap();
        let nested_file = bin.join("nested");
        std::fs::write(&nested_file, b"file").unwrap();
        let nested_link = bin.join("tool-link");
        std::os::unix::fs::symlink(&target, &nested_link).unwrap();

        let mounts = super::programs(
            &[],
            &[parent.clone(), nested_file.clone(), nested_link.clone()],
        );
        assert!(mounts.contains(&parent));
        assert!(!mounts.contains(&nested_file));
        assert!(!mounts.contains(&nested_link));
    }
}
