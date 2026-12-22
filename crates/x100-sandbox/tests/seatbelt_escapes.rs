#![cfg(target_os = "macos")]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::*;
use x100_sandbox::{Backend, Sandbox};

struct Rig {
    sandbox: Sandbox,
    work: PathBuf,
}

async fn rig(base: &Path, test: &str) -> Rig {
    let work = dir(base.join(test));
    let sandbox = seatbelt().create(spec(test, base, &work)).await.unwrap();
    Rig { sandbox, work }
}

fn host(program: &str, args: &[&str]) -> Output {
    Command::new(program).args(args).output().unwrap()
}

fn build(work: &Path, name: &str, source: &str) -> PathBuf {
    let (from, to) = (work.join(format!("{name}.c")), work.join(name));
    std::fs::write(&from, source).unwrap();
    let out = Command::new("cc").arg("-o").args([&to, &from]).output();
    let out = out.unwrap();
    assert!(out.status.success(), "{}", text(&out));
    to
}

struct Job {
    domain: String,
    label: String,
    ran: PathBuf,
}

impl Job {
    fn load(base: &Path) -> Self {
        let domain = format!("gui/{}", nix::unistd::getuid());
        let label = format!("dev.x100.test.{}", name("job"));
        let ran = base.join("job-ran");
        let plist = base.join("job.plist");
        std::fs::write(&plist, plist_of(&label, &ran)).unwrap();
        let out = host(
            "/bin/launchctl",
            &["bootstrap", &domain, plist.to_str().unwrap()],
        );
        assert!(out.status.success(), "{}", text(&out));
        Self { domain, label, ran }
    }

    fn target(&self) -> String {
        format!("{}/{}", self.domain, self.label)
    }

    fn is_disabled(&self) -> bool {
        let listed = host("/bin/launchctl", &["print-disabled", &self.domain]);
        stdout(&listed)
            .lines()
            .any(|l| l.contains(&self.label) && l.contains("disabled"))
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        let _ = host("/bin/launchctl", &["bootout", &self.target()]);
    }
}

fn plist_of(label: &str, touches: &Path) -> String {
    format!(
        r#"<?xml version="1.0"?><plist version="1.0"><dict><key>Label</key><string>{label}</string>
<key>ProgramArguments</key><array><string>/usr/bin/touch</string><string>{}</string></array>
</dict></plist>"#,
        touches.display()
    )
}

async fn appears(path: &Path) -> bool {
    for _ in 0..100 {
        if path.exists() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_cannot_see_start_disable_or_add_a_launchd_job() {
    let base = scratch();
    let job = Job::load(base.path());
    let rig = rig(base.path(), "launchd").await;
    let own = format!("{}.own", job.label);
    let added = rig.work.join("added");
    std::fs::write(rig.work.join("own.plist"), plist_of(&own, &added)).unwrap();
    let script = format!(
        "for c in 'print {t}' 'print {d}' 'disable {t}' 'kickstart {t}' 'bootstrap {d} own.plist' \
           'submit -l {own} -- /usr/bin/touch added'; do
           /bin/launchctl $c >/dev/null 2>&1 && echo \"DID $c\"
         done; echo done",
        t = job.target(),
        d = job.domain,
    );
    let out = run(&rig.sandbox, &script).await;
    assert_eq!(stdout(&out), "done", "{}", text(&out));
    assert!(!job.is_disabled());
    assert!(!job.ran.exists() && !added.exists());
    let listed = host("/bin/launchctl", &["list", &own]);
    assert!(!listed.status.success(), "{}", text(&listed));

    let started = host("/bin/launchctl", &["kickstart", &job.target()]);
    assert!(started.status.success(), "{}", text(&started));
    assert!(appears(&job.ran).await, "the job can be started outside");
    rig.sandbox.destroy().await.unwrap();
}

const REACH: &str = r#"
#include <mach/mach.h>
#include <servers/bootstrap.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>
static int asks(mach_port_t launchd, const char *name) {
    mach_port_t found = MACH_PORT_NULL;
    return launchd != MACH_PORT_NULL && bootstrap_look_up(launchd, name, &found) == 0;
}
static mach_port_t inherited(int which) {
    mach_port_t port = MACH_PORT_NULL;
    if (which < 32) {
        task_get_special_port(mach_task_self(), which, &port);
        return port;
    }
    mach_port_array_t ports; mach_msg_type_number_t count = 0;
    mach_ports_lookup(mach_task_self(), &ports, &count);
    return which - 32 < count ? ports[which - 32] : MACH_PORT_NULL;
}
static int answers(int which) {
    pid_t child = fork();
    if (!child) _exit(asks(inherited(which), "com.apple.system.opendirectoryd.libinfo") ? 0 : 1);
    int status = 1;
    waitpid(child, &status, 0);
    return status == 0;
}
int main(void) {
    int ways = 0, reached = 0;
    for (int which = 1; which < 35; which++) ways += answers(which);
    mach_port_t launchd = inherited(TASK_BOOTSTRAP_PORT);
    char name[1024];
    while (fgets(name, sizeof name, stdin)) {
        name[strcspn(name, "\n")] = 0;
        reached += asks(launchd, name);
    }
    printf("%d %d\n", ways > 0, reached);
}
"#;

fn service_names() -> String {
    let uid = nix::unistd::getuid();
    let mut names: Vec<String> = ["system".to_owned(), format!("gui/{uid}")]
        .iter()
        .flat_map(|domain| {
            stdout(&host("/bin/launchctl", &["print", domain]))
                .split_whitespace()
                .filter(|w| w.starts_with("com.apple."))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();
    names.sort();
    names.dedup();
    names.join("\n") + "\n"
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_reaches_none_of_the_machines_services() {
    let base = scratch();
    let rig = rig(base.path(), "services").await;
    let reach = build(&rig.work, "reach", REACH);
    let names = rig.work.join("names");
    std::fs::write(&names, service_names()).unwrap();
    let outside = Command::new(&reach)
        .stdin(std::fs::File::open(&names).unwrap())
        .output()
        .unwrap();
    let said = stdout(&outside);
    let (way, reached) = said.split_once(' ').unwrap();
    assert_eq!(way, "1");
    assert!(
        reached.parse::<u32>().unwrap() > 100,
        "only {reached} answer outside"
    );
    let out = run(&rig.sandbox, "./reach < names").await;
    assert_eq!(stdout(&out), "0 0", "{}", text(&out));
    rig.sandbox.destroy().await.unwrap();
}

const SNOOP: &str = r#"
#include <libproc.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/sysctl.h>
static char seen[1 << 20];
int main(int argc, char **argv) {
    int pid = atoi(argv[1]);
    int args[3] = {CTL_KERN, KERN_PROCARGS2, pid};
    size_t size = sizeof seen;
    int read = !sysctl(args, 3, seen, &size, 0, 0);
    int secret = read && memmem(seen, size, "an-outside-secret", 17) != 0;
    int all[3] = {CTL_KERN, KERN_PROC, KERN_PROC_ALL};
    size = 0;
    int table = !sysctl(all, 3, 0, &size, 0, 0) && size > 0;
    char path[PROC_PIDPATHINFO_MAXSIZE];
    struct proc_bsdinfo info;
    int named = proc_pidpath(pid, path, sizeof path) > 0;
    int described = proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, sizeof info) > 0;
    printf("secret %d table %d list %d path %d info %d\n",
           secret, table, proc_listallpids(0, 0) > 0, named, described);
}
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_learns_nothing_of_the_processes_outside() {
    let base = scratch();
    let rig = rig(base.path(), "snoop").await;
    let snoop = build(&rig.work, "snoop", SNOOP);
    let mut outside = Command::new(HELPER)
        .arg("lingering")
        .env("A_TOKEN", "an-outside-secret")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = outside.id().to_string();
    let seen = host(snoop.to_str().unwrap(), &[&pid]);
    let out = run(&rig.sandbox, &format!("./snoop {pid}")).await;
    let own = run(
        &rig.sandbox,
        "A_TOKEN=an-outside-secret sleep 5 & ./snoop $!; kill $!",
    )
    .await;
    outside.kill().unwrap();
    outside.wait().unwrap();
    assert_eq!(stdout(&seen), "secret 1 table 1 list 1 path 1 info 1");
    assert_eq!(
        stdout(&out),
        "secret 0 table 0 list 0 path 0 info 0",
        "{}",
        text(&out)
    );
    assert!(stdout(&own).ends_with("path 1 info 1"), "{}", text(&own));
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_connects_to_no_socket_outside_its_own_folders() {
    let base = scratch();
    let short = tempfile::tempdir_in("/tmp").unwrap();
    let theirs = short.path().canonicalize().unwrap().join("daemon.sock");
    let _daemon = std::os::unix::net::UnixListener::bind(&theirs).unwrap();
    let rig = rig(base.path(), "sockets").await;
    let connects = r#"
        use Socket;
        for my $at (@ARGV) {
            for my $kind (SOCK_STREAM, SOCK_DGRAM) {
                socket(my $s, PF_UNIX, $kind, 0) or die $!;
                print "REACHED $at\n" if connect($s, pack_sockaddr_un($at));
            }
        }
        print "done\n";
    "#;
    std::fs::write(rig.work.join("connects.pl"), connects).unwrap();
    let mut asked = vec![
        theirs.display().to_string(),
        "/var/run/syslog".into(),
        "/var/run/mDNSResponder".into(),
        "/var/run/docker.sock".into(),
    ];
    asked.extend(std::env::var("SSH_AUTH_SOCK"));
    let script = rig.work.join("connects.pl");
    let mut outside = vec![script.to_str().unwrap()];
    outside.extend(asked.iter().map(String::as_str));
    let seen = stdout(&host("perl", &outside));
    for at in &asked[..3] {
        assert!(seen.contains(&format!("REACHED {at}")), "{seen}");
    }
    let out = run(
        &rig.sandbox,
        &format!("perl connects.pl {}", asked.join(" ")),
    )
    .await;
    assert_eq!(stdout(&out), "done", "{}", text(&out));
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_has_no_hand_on_the_desktop_or_its_settings() {
    let base = scratch();
    let rig = rig(base.path(), "desktop").await;
    let domain = format!("dev.x100.test.{}", name("defaults"));
    let set = host("defaults", &["write", &domain, "theirs", "kept"]);
    assert!(set.status.success(), "{}", text(&set));
    let made = rig.work.join("by-an-event");
    let script = format!(
        r#"
        defaults read {domain} theirs 2>/dev/null
        defaults write {domain} theirs changed 2>/dev/null && echo WROTE
        echo {domain} | pbcopy -pboard find 2>/dev/null && echo COPIED
        open -g -a TextEdit 2>/dev/null && echo OPENED
        open -g . 2>/dev/null && echo OPENED
        osascript -e 'tell application "Finder" to make new folder at (POSIX file "{work}") with properties {{name:"by-an-event"}}' 2>/dev/null
        security list-keychains 2>/dev/null
        screencapture -x shot.png 2>/dev/null; [ -s shot.png ] && echo SHOT
        echo done
        "#,
        work = rig.work.display()
    );
    let out = run(&rig.sandbox, &script).await;
    let kept = host("defaults", &["read", &domain, "theirs"]);
    let _ = host("defaults", &["delete", &domain]);
    assert_eq!(stdout(&out), "done", "{}", text(&out));
    assert_eq!(stdout(&kept), "kept");
    assert!(!made.exists());
    let copied = host("pbpaste", &["-pboard", "find"]);
    assert!(!stdout(&copied).contains(&domain));
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn everyday_programs_need_none_of_the_services() {
    let base = scratch();
    let rig = rig(base.path(), "everyday").await;
    let script = r#"
        t=$(mktemp) && case "$t" in "$TMPDIR"*) echo mktemp ;; esac
        printf '#include <stdio.h>\nint main(){puts("cc");}' > a.c && cc a.c -o a && ./a
        python3 -c 'import ssl, sqlite3, subprocess; print("python3")' 2>/dev/null
        perl -e 'print "perl\n"'
        zsh -c 'echo zsh'
        printf 'all:\n\t@echo make\n' > Makefile && make
        git init -q r && cd r && git -c user.name=a -c user.email=a@b commit -q --allow-empty -m x && echo git
        date +date
    "#;
    let out = run(&rig.sandbox, script).await;
    assert_eq!(
        stdout(&out),
        "mktemp\ncc\npython3\nperl\nzsh\nmake\ngit\ndate",
        "{}",
        text(&out)
    );
    rig.sandbox.destroy().await.unwrap();
}
