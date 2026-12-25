#![cfg(target_os = "macos")]

mod common;

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use common::*;
use nix::sys::signal::{Signal, kill, killpg};
use nix::unistd::Pid;
use x100_sandbox::{Backend, Error, Mount, Sandbox};

struct Rig {
    sandbox: Sandbox,
    work: PathBuf,
}

async fn rig(base: &Path, test: &str) -> Rig {
    let work = dir(base.join(test));
    let sandbox = seatbelt().create(spec(test, base, &work)).await.unwrap();
    Rig { sandbox, work }
}

impl Rig {
    fn beat(&self, file: &str) -> tokio::process::Child {
        spawn(
            &self.sandbox,
            &format!("{} & sleep 1000", beating(file)),
            &base_env(&self.sandbox),
        )
    }

    fn marks(&self) -> PathBuf {
        self.sandbox.dir().join("seatbelt/marks")
    }
}

fn pid(child: &tokio::process::Child) -> Pid {
    Pid::from_raw(child.id().unwrap() as i32)
}

fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

async fn still_grows(path: &Path) {
    let was = size(path);
    for _ in 0..100 {
        if size(path) > was {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} stopped growing", path.display());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ending_one_connection_leaves_the_others_and_the_servers() {
    let base = scratch();
    let rig = rig(base.path(), "one").await;
    let mut first = rig.beat("first");
    let _second = rig.beat("second");
    let server = rig
        .sandbox
        .start_process(
            sh(&format!("{} & sleep 1000", beating("server"))),
            base_env(&rig.sandbox),
            None,
        )
        .await
        .unwrap();
    for file in ["second", "server"] {
        grows(&rig.work.join(file)).await;
    }
    assert_stops(&rig.work.join("first"), async {
        killpg(pid(&first), Signal::SIGTERM).unwrap();
        first.wait().await.unwrap();
    })
    .await;
    still_grows(&rig.work.join("second")).await;
    still_grows(&rig.work.join("server")).await;

    assert_stops(&rig.work.join("server"), async {
        rig.sandbox.stop_process(server.id).await.unwrap();
    })
    .await;
    still_grows(&rig.work.join("second")).await;
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn destroying_one_sandbox_leaves_another_and_the_hosts_own_processes() {
    let base = scratch();
    let (a, b) = (rig(base.path(), "a").await, rig(base.path(), "b").await);
    let start = |program: &str, args: &[&str]| {
        tokio::process::Command::new(program)
            .args(args)
            .kill_on_drop(true)
            .spawn()
            .unwrap()
    };
    let may_read_everything = ["-p", "(version 1)(allow default)", "/bin/sleep", "1000"];
    let mut outside = [
        start("/bin/sleep", &["1000"]),
        start("/usr/bin/sandbox-exec", &may_read_everything),
    ];
    let (_in_a, _in_b) = (a.beat("beat"), b.beat("beat"));
    grows(&b.work.join("beat")).await;
    assert_stops(&a.work.join("beat"), async {
        a.sandbox.destroy().await.unwrap();
    })
    .await;
    still_grows(&b.work.join("beat")).await;
    for process in &mut outside {
        assert!(process.try_wait().unwrap().is_none());
    }
    b.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_killed_outright_ends_its_background() {
    let base = scratch();
    let rig = rig(base.path(), "killed").await;
    let mut child = rig.beat("beat");
    assert_stops(&rig.work.join("beat"), async {
        kill(pid(&child), Signal::SIGKILL).unwrap();
        child.wait().await.unwrap();
    })
    .await;
    rig.sandbox.destroy().await.unwrap();
}

const DODGES: &str = r#"
#include <fcntl.h>
#include <signal.h>
#include <unistd.h>
int main(void) {
    int beat = open("beat", O_WRONLY | O_CREAT | O_APPEND, 0600);
    signal(SIGCHLD, SIG_IGN);
    signal(SIGTERM, SIG_IGN);
    signal(SIGHUP, SIG_IGN);
    for (int chain = 0; chain < 7 && fork(); chain++) {}
    for (;;) {
        pid_t child = fork();
        if (child > 0) _exit(0);
        if (child < 0) continue;
        setsid();
        write(beat, "x", 1);
    }
}
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn processes_that_never_keep_a_pid_are_ended() {
    let base = scratch();
    let rig = rig(base.path(), "dodges").await;
    let source = rig.work.join("dodge.c");
    std::fs::write(&source, DODGES).unwrap();
    let built = std::process::Command::new("cc")
        .args(["-O2", "-o"])
        .arg(rig.work.join("dodge"))
        .arg(&source)
        .status()
        .unwrap();
    assert!(built.success());
    let started = rig
        .sandbox
        .start_process(sh("./dodge; sleep 1000"), base_env(&rig.sandbox), None)
        .await
        .unwrap();
    let beat = rig.work.join("beat");
    grows(&beat).await;
    rig.sandbox.stop_process(started.id).await.unwrap();
    let after = size(&beat);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(size(&beat), after, "a chain still runs");
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_servers_background_has_ended_when_stop_returns() {
    let base = scratch();
    let rig = rig(base.path(), "returns").await;
    for round in 0..10 {
        let beat = rig.work.join(format!("beat{round}"));
        let line = sh(&format!(
            "{DETACHED} sh -c 'while :; do echo x >> beat{round}; done' & sleep 1000"
        ));
        let started = rig
            .sandbox
            .start_process(line, base_env(&rig.sandbox), None)
            .await
            .unwrap();
        grows(&beat).await;
        rig.sandbox.stop_process(started.id).await.unwrap();
        let after = size(&beat);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(size(&beat), after, "round {round}");
    }
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_sandbox_ends_everything() {
    let base = scratch();
    let rig = rig(base.path(), "dropped").await;
    let _connection = rig.beat("beat");
    let beat = rig.work.join("beat");
    let _kept_by_a_harness = rig.sandbox.wrap();
    assert_stops(&beat, async { drop(rig) }).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_sandbox_whose_folder_is_removed_ends_everything() {
    let base = scratch();
    let beat = base.path().join("beats/beat");
    std::fs::create_dir_all(beat.parent().unwrap()).unwrap();
    let work = dir(base.path().join("removed"));
    let mut spec = spec("removed", base.path(), &work);
    spec.paths = vec![Mount::read_write(beat.parent().unwrap())];
    let sandbox = seatbelt().create(spec).await.unwrap();
    let folder = sandbox.dir().to_path_buf();
    let _connection = spawn(
        &sandbox,
        &format!("{} & sleep 1000", beating(beat.to_str().unwrap())),
        &base_env(&sandbox),
    );
    assert_stops(&beat, async {
        drop(sandbox);
        let _ = std::fs::remove_dir_all(&folder);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sandbox_whose_folder_was_already_gone_is_ended_and_leaves_no_folder() {
    let base = scratch();
    let beat = base.path().join("beats/beat");
    std::fs::create_dir_all(beat.parent().unwrap()).unwrap();
    let work = dir(base.path().join("gone"));
    let mut spec = spec("gone", base.path(), &work);
    spec.paths = vec![Mount::read_write(beat.parent().unwrap())];
    let sandbox = seatbelt().create(spec).await.unwrap();
    let folder = sandbox.dir().to_path_buf();
    let _connection = spawn(
        &sandbox,
        &format!("{} & sleep 1000", beating(beat.to_str().unwrap())),
        &base_env(&sandbox),
    );
    grows(&beat).await;
    std::fs::remove_dir_all(&folder).unwrap();
    assert_stops(&beat, async { drop(sandbox) }).await;
    for _ in 0..100 {
        if !folder.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} was left", folder.display());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_cannot_read_list_or_change_the_marks() {
    let base = scratch();
    let rig = rig(base.path(), "marks").await;
    let _other = rig.beat("beat");
    grows(&rig.work.join("beat")).await;
    let marks = rig.marks().canonicalize().unwrap();
    let names: Vec<String> = std::fs::read_dir(&marks)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 4, "{names:?}");
    let script = format!(
        "cd {m} 2>/dev/null; ls {m} && echo LISTED
         for f in {names}; do
           cat {m}/$f </dev/null && echo READ $f
           (echo x >> {m}/$f) && echo WROTE $f
           rm {m}/$f </dev/null && echo REMOVED $f
         done
         touch {m}/new && echo MADE
         mv {m} {m}-gone && echo MOVED
         echo done",
        m = marks.display(),
        names = names.join(" ")
    );
    let out = run(&rig.sandbox, &script).await;
    assert_eq!(stdout(&out), "READ sandbox\ndone", "{}", text(&out));
    for name in names {
        assert!(marks.join(&name).exists(), "{name} is gone");
    }
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn marks_lost_on_the_host_do_not_keep_a_sandbox_running() {
    let base = scratch();
    let rig = rig(base.path(), "lost").await;
    let _connection = rig.beat("beat");
    let beat = rig.work.join("beat");
    grows(&beat).await;
    std::fs::remove_dir_all(rig.marks()).unwrap();
    let out = run(&rig.sandbox, "echo started").await;
    assert_eq!(out.status.code(), Some(125), "{}", text(&out));
    assert!(text(&out).contains("this sandbox has ended"));
    assert_stops(&beat, async { rig.sandbox.destroy().await.unwrap() }).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_dead_watcher_left_is_ended_from_its_folder() {
    let base = scratch();
    let rig = rig(base.path(), "left").await;
    let mut connection = rig.beat("beat");
    let beat = rig.work.join("beat");
    grows(&beat).await;
    let watcher = Pid::from_raw(rig.sandbox.anchor() as i32);
    kill(watcher, Signal::SIGKILL).unwrap();
    while rig.sandbox.is_alive() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    connection.start_kill().unwrap();
    connection.wait().await.unwrap();
    still_grows(&beat).await;
    assert!(run_refused(&rig.sandbox).await);
    assert_stops(&beat, async {
        seatbelt().end_leftovers(base.path()).await.unwrap();
    })
    .await;
    seatbelt()
        .end_leftovers(&base.path().join("none"))
        .await
        .unwrap();
    rig.sandbox.destroy().await.unwrap();
}

async fn run_refused(sandbox: &Sandbox) -> bool {
    let line = sandbox.wrap().apply(sh("true"));
    tokio::process::Command::new(&line.program)
        .args(&line.args)
        .spawn()
        .is_err()
}

const DAEMON_WORK: &str = "X100_TEST_DAEMON_THAT_DIES";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_that_dies_takes_its_sandboxes_with_it() {
    if let Some(base) = std::env::var_os(DAEMON_WORK) {
        let rig = rig(Path::new(&base), "orphan").await;
        let _connection = rig.beat("beat");
        grows(&rig.work.join("beat")).await;
        tokio::time::sleep(Duration::from_secs(60)).await;
        return;
    }
    let base = scratch();
    let mut daemon = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_daemon_that_dies_takes_its_sandboxes_with_it"])
        .env(DAEMON_WORK, base.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    assert_stops(&base.path().join("orphan/beat"), async {
        daemon.start_kill().unwrap();
        daemon.wait().await.unwrap();
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_commands_environment_loads_nothing_outside() {
    let protection = std::process::Command::new("/usr/bin/csrutil")
        .arg("status")
        .output()
        .unwrap();
    if !stdout(&protection).contains("status: enabled") {
        return missing("system-protection", &stdout(&protection));
    }
    let base = scratch();
    let rig = rig(base.path(), "loads").await;
    let mut env = base_env(&rig.sandbox);
    env.push(("DYLD_PRINT_LIBRARIES".into(), "1".into()));
    let helper = tokio::process::Command::new(HELPER)
        .env("DYLD_PRINT_LIBRARIES", "1")
        .output()
        .await
        .unwrap();
    assert!(text(&helper).contains("dyld["), "{}", text(&helper));
    let out = run_env(&rig.sandbox, "echo ran", &env).await;
    assert_eq!(stdout(&out), "ran", "{}", text(&out));
    assert!(!text(&out).contains("dyld["), "{}", text(&out));
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_helper_env_would_take_for_a_variable_is_refused() {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let refused = x100_sandbox::Seatbelt::new("/opt/a=b/x100-sandbox")
        .create(spec("named", base.path(), &work))
        .await;
    assert!(matches!(refused, Err(Error::Spec(why)) if why.contains("a=b")));
}
