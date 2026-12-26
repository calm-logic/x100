#![allow(dead_code)]

use std::fs;
use std::future::pending;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use x100_remote::standin::{Standin, quoted};
use x100_remote::{
    Address, Chunk, Directory, Ending, Found, Lifeline, Limit, OperationId, Outcome, Output,
    Programs, Run, RunError, Ssh, Stream, Survivors, Target,
};

pub fn operation() -> OperationId {
    static N: AtomicU32 = AtomicU32::new(0);
    format!(
        "t{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
    .parse()
    .unwrap()
}

pub fn seconds(count: u64) -> Limit {
    Duration::from_secs(count).try_into().unwrap()
}

pub fn command(text: &str) -> Run {
    Run {
        operation: operation(),
        command: text.parse().unwrap(),
        directory: Directory::home(),
        limit: seconds(60),
        keep: 64 * 1024,
    }
}

pub async fn confirmed(ssh: &Ssh, address: Address) -> Target {
    let host_key = ssh.scan(&address).await.unwrap().remove(0);
    ssh.confirm(&address, &host_key).await.unwrap();
    Target { address, host_key }
}

pub async fn run(ssh: &Ssh, target: &Target, run: &Run) -> Result<(Outcome, Output), RunError> {
    let ended = ssh.run(target, run, &mut |_| {}, pending()).await;
    ended.map(|(ending, output)| (whole(ending), output))
}

pub fn whole(ending: Ending) -> Outcome {
    assert_eq!(ending.survivors, Survivors::Counted(0), "{ending}");
    ending.outcome
}

pub fn ended_as(outcome: Outcome) -> Found {
    Found::Over(Ending {
        outcome,
        survivors: Survivors::Counted(0),
    })
}

pub async fn stdout_of(ssh: &Ssh, target: &Target, text: &str) -> String {
    let (outcome, output) = run(ssh, target, &command(text)).await.unwrap();
    assert_eq!(
        outcome,
        Outcome::Exited(0),
        "{text}: {}",
        text_of(&output.stderr.bytes)
    );
    text_of(&output.stdout.bytes)
}

pub async fn over(ssh: &Ssh, target: &Target, operation: &OperationId) -> Found {
    for _ in 0..60 {
        let found = ssh.find(target, operation).await.unwrap();
        if found != Found::Running {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("{operation} still runs after 15 s");
}

pub async fn run_until_heard(
    ssh: &Ssh,
    target: &Target,
    run: &Run,
    word: &str,
) -> Result<(Outcome, Output), RunError> {
    let heard = tokio::sync::Notify::new();
    let mut seen = Vec::new();
    let mut sink = |chunk: Chunk<'_>| {
        if chunk.stream == Stream::Stdout {
            seen.extend_from_slice(chunk.bytes);
        }
        if text_of(&seen).contains(word) {
            heard.notify_one();
        }
    };
    let ended = ssh.run(target, run, &mut sink, heard.notified()).await;
    ended.map(|(ending, output)| (whole(ending), output))
}

pub async fn drop_once_heard(ssh: &Ssh, target: &Target, run: &Run, word: &str) {
    let heard = tokio::sync::Notify::new();
    let mut sink = |chunk: Chunk<'_>| {
        if text_of(chunk.bytes).contains(word) {
            heard.notify_one();
        }
    };
    tokio::select! {
        ended = ssh.run(target, run, &mut sink, pending()) => panic!("it ended: {ended:?}"),
        () = heard.notified() => {}
    }
}

pub const STOPS_AT_ONCE: &str = "printf 'stop\\n'; cat";
pub const BEATS_THEN_STOPS: &str = "printf 'beat\\nstop\\n'; cat";
pub const ENDS_AT_ONCE: &str = "true";

pub fn right_behind_the_script(folder: &Path, programs: &Programs, sends: &str) -> Programs {
    let ssh = folder.join(format!("ssh-{}", operation()));
    let real = quoted(&programs.ssh.display().to_string());
    let script = format!(
        "#!/bin/sh\nall=\"$*\"\ncase $all in *ibs=1*) ;; *) exec {real} \"$@\" ;; esac\n\
         count=${{all##*ibs=1 count=}}\n\
         {{ dd ibs=1 count=\"${{count%% *}}\" 2>/dev/null; {sends}; }} | {real} \"$@\"\n"
    );
    fs::write(&ssh, script).unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).unwrap();
    Programs {
        ssh,
        keyscan: programs.keyscan.clone(),
    }
}

pub async fn ended_by_itself(look: impl Fn() -> Vec<String>) -> Vec<String> {
    for _ in 0..60 {
        if look().is_empty() {
            return Vec::new();
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    look()
}

pub fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub struct Mac {
    pub standin: Standin,
    pub ssh: Ssh,
    pub target: Target,
    pub folder: tempfile::TempDir,
}

impl Mac {
    pub async fn new() -> Mac {
        Mac::with(Lifeline::default()).await
    }

    pub async fn with(lifeline: Lifeline) -> Mac {
        let folder = tempfile::tempdir().unwrap();
        let standin = Standin::in_folder(&folder.path().join("mac"));
        let ssh = Ssh::open(&folder.path().join("data"))
            .unwrap()
            .with_programs(standin.programs())
            .with_lifeline(lifeline);
        let address = Address {
            host: "mini.local".parse().unwrap(),
            user: Some("ant".parse().unwrap()),
            port: None,
        };
        let target = confirmed(&ssh, address).await;
        Mac {
            standin,
            ssh,
            target,
            folder,
        }
    }

    pub fn home(&self) -> PathBuf {
        self.standin.home()
    }

    pub fn alive_in(&self, names: &[&str]) -> Vec<String> {
        let pids = names.iter().filter(|name| self.home().join(name).exists());
        pids.map(|name| self.pid_in(name))
            .filter(|pid| is_alive(pid))
            .collect()
    }

    pub async fn until_there_is(&self, name: &str) {
        while !self.home().join(name).exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub fn pid_in(&self, name: &str) -> String {
        let pid = fs::read_to_string(self.home().join(name)).unwrap();
        assert!(pid.trim().parse::<u32>().is_ok(), "{name} holds {pid:?}");
        pid.trim().to_owned()
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert_eq!(self.standin.wrong_calls(), Vec::<String>::new());
        }
    }
}

pub fn is_alive(pid: &str) -> bool {
    let shown = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let state = text_of(&shown.stdout);
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

pub const LEAVES_A_CHILD: &str = "sleep 300 & echo $! >child; echo $$ >own; echo ready;";
pub const REMOVES_THE_RECORDS: &str = "until rm -rf .x100-remote; do :; done;";

pub fn kill(pid: &str) {
    let killed = std::process::Command::new("kill")
        .args(["-9", pid])
        .status();
    assert!(killed.unwrap().success(), "{pid} could not be killed");
}

pub fn marked(operation: &OperationId) -> Vec<String> {
    let shown = std::process::Command::new("ps")
        .args(["-A", "-ww", "-o", "pid=", "-o", "args="])
        .output()
        .unwrap();
    marked_in(&text_of(&shown.stdout), operation)
}

pub fn marked_in(processes: &str, operation: &OperationId) -> Vec<String> {
    let mark = format!("x100-remote:{operation};");
    processes
        .lines()
        .filter(|line| line.ends_with(&mark) || line.contains(&format!("{mark}holder")))
        .filter_map(|line| line.split_ascii_whitespace().next())
        .map(str::to_owned)
        .collect()
}

pub async fn x100s_own(look: impl Fn() -> Vec<String>) -> Vec<String> {
    let mut mine = look();
    let mut looks = 1;
    while looks <= 5 || (mine.len() > 6 && looks <= 40) {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let still = look();
        mine.retain(|pid| still.contains(pid));
        looks += 1;
    }
    assert_eq!(mine.len(), 6, "{mine:?}");
    mine
}

pub const SUPERVISOR: usize = 2;
pub const TICKER: usize = 4;

pub const QUICK: Lifeline = Lifeline {
    beat: Duration::from_millis(500),
    silence: Duration::from_secs(3),
};
