use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(target_os = "macos")]
use x100_sandbox::Seatbelt;
use x100_sandbox::toolchain::Node;
use x100_sandbox::{Backend, Bubblewrap, Container, Runtime, SandboxSpec, Toolchain};

use crate::config::{Config, SandboxKind};

pub fn dir(config: &Config) -> PathBuf {
    config.data_dir.join("sb")
}

pub fn tag(config: &Config) -> String {
    let path = config.data_dir.display().to_string();
    let hash = path.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("x{:08x}", hash as u32)
}

const SHIM: &str = r#"#!/bin/sh
# Made by x100d (ADD-29): builds in all of its sandboxes together take a slot.
real={real}
helper={helper}
locker=
if command -v flock >/dev/null 2>&1; then
  locker=flock
elif [ -x "$helper" ]; then
  locker=helper
fi
memory() {
  if [ -r /proc/meminfo ]; then
    awk '/^MemTotal:/ {t = $2 * 1024} /^MemAvailable:/ {a = $2 * 1024} END {if (t) printf "%.0f %.0f\n", t, a}' /proc/meminfo
  elif [ -x "$helper" ]; then
    "$helper" memory
  fi
}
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
  total=$(memory | awk '{print $1}')
  if [ -n "$total" ] && [ "$total" -ge "$floor" ]; then
    told=
    while :; do
      free=$(memory | awk '{print $2}')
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
  if [ -n "${X100_BUILD_LOCK:-}" ]; then
    case "$locker" in
      flock) set -- flock -s -o "$X100_BUILD_LOCK" "$@" ;;
      helper) set -- "$helper" lock -s -o "$X100_BUILD_LOCK" "$@" ;;
    esac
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
  || [ -z "$locker" ]; then
  exec "$real" "$@"
fi
told=
while :; do
  i=0
  while [ "$i" -lt "$n" ]; do
    slot="$slots/slot$i"
    if [ -f "$slot" ]; then
      case "$locker" in
        flock) X100_BUILD_SLOT=$slot X100_BUILD_SLOT_TAKEN=1 flock -n -o -E 249 "$slot" "$0" "$@" ;;
        helper) X100_BUILD_SLOT=$slot X100_BUILD_SLOT_TAKEN=1 "$helper" lock -n -E 249 "$slot" "$0" "$@" ;;
      esac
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

pub fn builds_dir_of(data: &Path) -> PathBuf {
    data.join("sb").join("builds")
}

pub fn build_shim(config: &Config, n: u32) -> Option<PathBuf> {
    let real = home()
        .map(|h| h.join(".cargo/bin/cargo"))
        .filter(|p| p.is_file())
        .or_else(|| on_path("cargo"))?;
    let helper = sandbox_helper(config).unwrap_or_default();
    let at = builds_dir_of(&config.data_dir);
    match write_shim(&at, &real, &helper).and_then(|()| x100_orch::ensure_slots(&at, n)) {
        Ok(()) => Some(at),
        Err(e) => {
            eprintln!("x100: no build slots, so sandboxes' builds are not limited: {e}");
            None
        }
    }
}

fn quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

pub fn write_shim(at: &Path, real: &Path, helper: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(at.join("bin"))?;
    let shim = at.join("bin").join("cargo");
    let text = SHIM
        .replace("{real}", &quoted(real))
        .replace("{helper}", &quoted(helper));
    std::fs::write(&shim, text)?;
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))
}

fn sandbox_runs_host_binary(sandbox: SandboxKind, host_is_linux: bool) -> bool {
    match sandbox {
        SandboxKind::Bubblewrap => true,
        #[cfg(target_os = "macos")]
        SandboxKind::Seatbelt => true,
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

fn sandbox_helper(config: &Config) -> Result<PathBuf, String> {
    match &config.sandbox_helper {
        Some(h) => Ok(h.clone()),
        None => Ok(std::env::current_exe()
            .map_err(|e| format!("cannot find the sandbox's helper: {e}"))?
            .with_file_name("x100d-sandbox")),
    }
}

#[cfg(target_os = "macos")]
async fn end_leftovers(base: &Path, helper: &Path) -> Result<(), String> {
    Seatbelt::new(helper)
        .end_leftovers(base)
        .await
        .map_err(|e| format!("the sandboxes an earlier daemon left could not be ended: {e}"))
}

#[cfg(target_os = "macos")]
fn seatbelt(helper: &Path) -> Seatbelt {
    Seatbelt {
        browsers: x100_sandbox::toolchain::browsers_dir(home().as_deref()),
        ..Seatbelt::new(helper)
    }
}

pub async fn first_backend(config: &Config) -> Result<Arc<dyn Backend>, String> {
    let helper = end_earlier(config).await?;
    let _ = std::fs::remove_dir_all(dir(config));
    tried_backend(config, &helper).await
}

pub async fn backend_again(config: &Config) -> Result<Arc<dyn Backend>, String> {
    let helper = end_earlier(config).await?;
    let _ = std::fs::remove_dir_all(probe_dir(config));
    tried_backend(config, &helper).await
}

fn probe_dir(config: &Config) -> PathBuf {
    dir(config).join("probe")
}

async fn end_earlier(config: &Config) -> Result<PathBuf, String> {
    let helper = sandbox_helper(config)?;
    if !helper.is_file() {
        return Err(format!(
            "the sandbox's helper {} is missing",
            helper.display()
        ));
    }
    #[cfg(target_os = "macos")]
    end_leftovers(&dir(config), &helper).await?;
    Ok(helper)
}

async fn tried_backend(config: &Config, helper: &Path) -> Result<Arc<dyn Backend>, String> {
    let backend: Arc<dyn Backend> = match config.sandbox {
        SandboxKind::Bubblewrap => Arc::new(Bubblewrap::new(helper)),
        #[cfg(target_os = "macos")]
        SandboxKind::Seatbelt => Arc::new(seatbelt(helper)),
        SandboxKind::Docker | SandboxKind::Podman => {
            let runtime = match config.sandbox {
                SandboxKind::Podman => Runtime::podman(),
                _ => Runtime::docker(),
            };
            let container = Container::new(runtime, helper);
            container
                .kill_leftovers(&format!("{}-", tag(config)))
                .await
                .map_err(|e| e.to_string())?;
            container.ensure_image().await.map_err(|e| e.to_string())?;
            Arc::new(container)
        }
    };
    probe(&*backend, config).await?;
    Ok(backend)
}

async fn probe(backend: &dyn Backend, config: &Config) -> Result<(), String> {
    let work = dir(config).join("probe-work");
    std::fs::create_dir_all(&work).map_err(|e| format!("making {}: {e}", work.display()))?;
    let paths = x100_sandbox::skill_asset_mounts(&config.data_dir, backend.placing())
        .map_err(|e| e.to_string())?;
    let spec = SandboxSpec {
        name: format!("{}-probe", tag(config)),
        dir: probe_dir(config),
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

pub fn shared_toolchain() -> (Toolchain, Option<(Node, PathBuf, PathBuf)>) {
    use x100_sandbox::toolchain::{
        browsers_dir, find_node, nvm_dir, playwright_at, playwright_prefix, toolchain_dir,
    };
    let home = home();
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

pub fn toolchain() -> Vec<PathBuf> {
    let Some(home) = home() else {
        return Vec::new();
    };
    [".cargo/bin", ".cargo/registry", ".cargo/git", ".rustup"]
        .iter()
        .map(|d| home.join(d))
        .filter(|d| d.is_dir())
        .collect()
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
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

#[cfg(all(test, target_os = "linux"))]
#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;

#[cfg(test)]
mod slot_tests {
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use super::write_shim;

    const LIMIT: Duration = Duration::from_secs(60);

    #[derive(Default)]
    struct Groups(std::cell::RefCell<Vec<i32>>);

    trait SpawnIn {
        fn spawn_in(&mut self, groups: &Groups) -> Child;
    }

    impl SpawnIn for Command {
        fn spawn_in(&mut self, groups: &Groups) -> Child {
            let child = self.process_group(0).spawn().unwrap();
            groups.0.borrow_mut().push(child.id() as i32);
            child
        }
    }

    impl Drop for Groups {
        fn drop(&mut self) {
            if !std::thread::panicking() {
                return;
            }
            for id in self.0.borrow().iter() {
                let group = nix::unistd::Pid::from_raw(*id);
                let _ = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
            }
        }
    }

    fn helper() -> PathBuf {
        let exe = std::env::current_exe().unwrap();
        let helper = exe.parent().unwrap().with_file_name("x100d-sandbox");
        assert!(
            helper.is_file(),
            "{} is missing: build the workspace first",
            helper.display()
        );
        helper
    }

    fn write(at: &Path, real: &Path) {
        write_shim(at, real, &helper()).unwrap();
    }

    fn wrapper_lock() -> Command {
        match super::on_path("flock") {
            Some(flock) => Command::new(flock),
            None => {
                let mut c = Command::new(helper());
                c.arg("lock");
                c
            }
        }
    }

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
            .stdin(Stdio::null());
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

    #[test]
    fn three_builds_for_two_slots_run_two_at_a_time_and_a_nested_one_takes_none() {
        let groups = Groups::default();
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let real = fake_cargo(d);
        let at = d.join("builds");
        write(&at, &real);
        x100_orch::ensure_slots(&at, 2).unwrap();
        let builds: Vec<Child> = (0..3)
            .map(|i| {
                let err = std::fs::File::create(d.join(format!("err-{i}"))).unwrap();
                shim(&at, &at, 2, 0)
                    .args(["+stable", "build", &format!("hold{i}")])
                    .stdout(Stdio::piped())
                    .stderr(err)
                    .spawn_in(&groups)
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
            .spawn_in(&groups);
        assert_eq!(
            String::from_utf8_lossy(&wait_out(quick).stdout),
            "ran --version\n"
        );
        let nested = shim(&at, &at, 2, 0)
            .env("X100_BUILD_SLOT", at.join("slot0"))
            .args(["build", "nested"])
            .stdout(Stdio::piped())
            .spawn_in(&groups);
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

    #[test]
    fn a_build_holds_its_agents_lock_shared_and_waits_for_a_removal_in_progress() {
        use std::fs::File;
        let groups = Groups::default();
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let real = fake_cargo(d);
        let at = d.join("builds");
        write(&at, &real);
        x100_orch::ensure_slots(&at, 2).unwrap();
        let lock = d.join("home").join(".x100-building");
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        std::fs::write(&lock, "").unwrap();
        let build = |name: &str| {
            shim(&at, &at, 2, 0)
                .env("X100_BUILD_LOCK", &lock)
                .args(["build", name])
                .stdout(Stdio::piped())
                .spawn_in(&groups)
        };
        let daemon_can_take_it = || {
            let f = File::open(&lock).unwrap();
            f.try_lock().is_ok()
        };
        assert!(daemon_can_take_it(), "no build, so nothing holds it");

        let (first, second) = (build("hold0"), build("hold1"));
        until("both builds start", || started(d) == 2);
        assert!(!daemon_can_take_it(), "the daemon finds the agent building");
        std::fs::write(d.join("release"), "").unwrap();
        for b in [first, second] {
            assert!(wait_out(b).status.success());
        }
        assert!(daemon_can_take_it(), "released when the builds end");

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

    #[test]
    fn the_builders_wrapper_and_the_shim_share_the_slots() {
        let groups = Groups::default();
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let real = fake_cargo(d);
        let at = d.join("theirs");
        write(&d.join("builds"), &real);
        x100_orch::ensure_slots(&at, 2).unwrap();
        let wrapper = wrapper_lock()
            .arg("-n")
            .arg(at.join("slot0"))
            .args([
                "sh",
                "-c",
                "touch \"$0/wrapper-holds\"; while [ ! -e \"$0/release\" ]; do sleep 0.05; done",
            ])
            .arg(d)
            .spawn_in(&groups);
        until("the wrapper holds slot0", || {
            d.join("wrapper-holds").exists()
        });
        assert_eq!(held(&at, 2), 1);
        let shim_at = d.join("builds");
        let first = shim(&shim_at, &at, 2, 0)
            .args(["build", "hold0"])
            .stdout(Stdio::piped())
            .spawn_in(&groups);
        until("the build starts", || started(d) == 1);
        let took = std::fs::read_to_string(d.join("started-hold0")).unwrap();
        assert_eq!(
            took.trim(),
            at.join("slot1").display().to_string(),
            "it skipped slot0"
        );
        assert_eq!(held(&at, 2), 2, "the wrapper's slot and the build's");
        let theirs = wrapper_lock()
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
            .spawn_in(&groups);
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

    #[test]
    fn a_cargo_the_sandbox_does_not_show_is_found_in_the_toolchain_it_is_told_of() {
        let groups = Groups::default();
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let real = fake_cargo(d);
        let at = d.join("builds");
        write(&at, &d.join("gone/cargo"));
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
            let out = wait_out(
                shim(&at, &at, 1, 0)
                    .args(args)
                    .env("CARGO_HOME", &toolchain)
                    .env("PATH", path(&[&shim_bin]))
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn_in(&groups),
            );
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                format!("ran {}", args.join(" "))
            );
            let out = wait_out(
                shim(&at, &at, 1, 0)
                    .args(args)
                    .env_remove("CARGO_HOME")
                    .env("PATH", path(&[&shim_bin, &other]))
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn_in(&groups),
            );
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                format!("ran {}", args.join(" "))
            );
        }
        let out = wait_out(
            shim(&at, &at, 1, 0)
                .args(["build"])
                .env_remove("CARGO_HOME")
                .env("PATH", &shim_bin)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn_in(&groups),
        );
        assert_eq!(out.status.code(), Some(127), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Show the Rust toolchain"),
            "{out:?}"
        );
    }

    #[test]
    fn a_build_waits_in_its_slot_for_the_memory_floor() {
        waits_for_the_floor(None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_build_waits_for_the_memory_floor_where_awk_is_mawk() {
        if let Some(mawk) = super::available::installed("mawk") {
            waits_for_the_floor(Some(&mawk));
        }
    }

    fn waits_for_the_floor(awk: Option<&Path>) {
        let groups = Groups::default();
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let real = fake_cargo(d);
        let at = d.join("builds");
        write(&at, &real);
        x100_orch::ensure_slots(&at, 1).unwrap();
        let (_, total) = x100_sandbox::memory::memory();
        let floor = total - 1024;
        let err = d.join("err");
        let tools = d.join("tools");
        std::fs::create_dir(&tools).unwrap();
        if let Some(awk) = awk {
            std::os::unix::fs::symlink(awk, tools.join("awk")).unwrap();
        }
        let path = std::env::var("PATH").unwrap();
        let child = shim(&at, &at, 1, floor)
            .env("PATH", format!("{}:{path}", tools.display()))
            .args(["build", "quick"])
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&err).unwrap())
            .spawn_in(&groups);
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
