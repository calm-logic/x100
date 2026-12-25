#![cfg(target_os = "macos")]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::*;
use x100_sandbox::toolchain::LOCKS_CARGO_GOES_ON_WITHOUT;
use x100_sandbox::{Backend, Mount, Sandbox};

struct Ended(std::process::Child);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Defaults(String);

impl Drop for Defaults {
    fn drop(&mut self) {
        let _ = host("defaults", &["delete", &self.0]);
    }
}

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
#include <mach/mach.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ptrace.h>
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
    mach_port_t port = MACH_PORT_NULL;
    int task = !task_for_pid(mach_task_self(), pid, &port);
    int task_name = !task_name_for_pid(mach_task_self(), pid, &port);
    int traced = !ptrace(PT_ATTACHEXC, pid, 0, 0);
    if (traced) ptrace(PT_DETACH, pid, 0, 0);
    printf("taken %d name %d secret %d table %d list %d path %d info %d\n",
           task || traced, task_name, secret, table,
           proc_listallpids(0, 0) > 0, named, described);
}
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_learns_nothing_of_the_processes_outside() {
    let base = scratch();
    let rig = rig(base.path(), "snoop").await;
    let snoop = build(&rig.work, "snoop", SNOOP);
    let outside = Command::new(HELPER)
        .arg("lingering")
        .env("A_TOKEN", "an-outside-secret")
        .stdout(Stdio::null())
        .spawn();
    let outside = Ended(outside.unwrap());
    let pid = outside.0.id().to_string();
    let seen = host(snoop.to_str().unwrap(), &[&pid]);
    let out = run(&rig.sandbox, &format!("./snoop {pid}")).await;
    let own = run(
        &rig.sandbox,
        "A_TOKEN=an-outside-secret sleep 5 & ./snoop $!; kill $!",
    )
    .await;
    assert!(
        stdout(&seen).ends_with("name 1 secret 1 table 1 list 1 path 1 info 1"),
        "{}",
        text(&seen)
    );
    assert_eq!(
        stdout(&out),
        "taken 0 name 0 secret 0 table 0 list 0 path 0 info 0",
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
    let _deleted = Defaults(domain.clone());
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_outside_is_refused_by_each_of_its_names() {
    use std::os::unix::fs::MetadataExt;
    let base = scratch();
    let rig = rig(base.path(), "names").await;
    let secret = base.path().canonicalize().unwrap().join("secret");
    std::fs::write(&secret, "theirs").unwrap();
    let at = secret.metadata().unwrap();
    let names = [
        secret.display().to_string(),
        format!("/System/Volumes/Data{}", secret.display()),
        format!("/.vol/{}/{}", at.dev(), at.ino()),
    ];
    for name in &names {
        assert_eq!(std::fs::read_to_string(name).unwrap(), "theirs", "{name}");
        let script = format!(
            "cat {name} && echo READ; ls {name} && echo SEEN; (echo mine >> {name}) && echo WROTE; echo done"
        );
        let out = run(&rig.sandbox, &script).await;
        assert_eq!(stdout(&out), "done", "{name}: {}", text(&out));
    }
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "theirs");
    rig.sandbox.destroy().await.unwrap();
}

const BY_NUMBER: &str = r#"
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/attr.h>
#include <sys/fsgetpath.h>
#include <sys/mount.h>
#include <sys/syscall.h>
#include <unistd.h>
int openbyid_np(fsid_t *, fsobj_id_t *, int);
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
int main(int c, char **a) {
    struct statfs at;
    char path[4096];
    if (statfs(a[1], &at)) return 1;
    unsigned long long number = strtoull(a[2], 0, 10);
    fsobj_id_t id = {(unsigned)number, (unsigned)(number >> 32)};
    int named = fsgetpath(path, sizeof path, &at.f_fsid, number) > 0;
    int named_too = syscall(SYS_fsgetpath_ext, path, sizeof path, &at.f_fsid, number, 0) > 0;
    int opened = openbyid_np(&at.f_fsid, &id, O_RDONLY) >= 0;
    printf("named %d %d opened %d\n", named, named_too, opened);
}
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_is_not_named_or_opened_by_its_number() {
    use std::os::unix::fs::MetadataExt;
    let base = scratch();
    let rig = rig(base.path(), "number").await;
    let program = build(&rig.work, "number", BY_NUMBER);
    let secret = base.path().join("secret");
    std::fs::write(&secret, "theirs").unwrap();
    let number = secret.metadata().unwrap().ino().to_string();
    let work = rig.work.to_str().unwrap();
    let outside = stdout(&host(program.to_str().unwrap(), &[work, &number]));
    assert!(outside.starts_with("named 1"), "{outside}");
    let out = run(&rig.sandbox, &format!("./number . {number}")).await;
    assert_eq!(stdout(&out), "named 0 0 opened 0", "{}", text(&out));
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_homebrews_services_keep_is_not_read() {
    let kept = Path::new("/opt/homebrew/var");
    if !kept.is_dir() {
        return missing("homebrew", "there is no /opt/homebrew/var on this machine");
    }
    let base = scratch();
    let work = dir(base.path().join("whole"));
    let mut whole = spec("whole", base.path(), &work);
    whole.programs.push("/opt/homebrew".into());
    let sandbox = seatbelt().create(whole).await.unwrap();
    let script = "ls /opt/homebrew/bin >/dev/null && echo programs
         ls /opt/homebrew/var 2>/dev/null; ls /opt/homebrew/etc 2>/dev/null
         ls /opt/homebrew/etc/openssl@*/private 2>/dev/null; echo done";
    let out = run(&sandbox, script).await;
    assert_eq!(stdout(&out), "programs\ndone", "{}", text(&out));
    sandbox.destroy().await.unwrap();

    let rig = rig(base.path(), "homebrew").await;
    let script = "ls /opt/homebrew/bin >/dev/null && echo programs
         ls /opt/homebrew/var 2>/dev/null; ls /opt/homebrew/etc 2>/dev/null; echo done";
    let out = run(&rig.sandbox, script).await;
    assert!(std::fs::read_dir(kept).unwrap().next().is_some());
    assert_eq!(stdout(&out), "programs\ndone", "{}", text(&out));
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_homebrews_programs_need_of_its_settings_is_read() {
    let etc = Path::new("/opt/homebrew/etc");
    let openssl = std::fs::read_dir(etc).ok().and_then(|entries| {
        entries
            .flatten()
            .map(|e| e.path())
            .find(|p| p.join("openssl.cnf").is_file() && p.join("private").is_dir())
    });
    let Some(openssl) = openssl else {
        return missing("homebrew", "Homebrew's OpenSSL is not on this machine");
    };
    let base = scratch();
    let rig = rig(base.path(), "settings").await;
    let script = format!(
        "head -c 1 {0}/openssl.cnf >/dev/null && echo settings
         ls {0}/certs >/dev/null && echo certificates
         ls {0}/private 2>/dev/null && echo KEYS
         ls {1} 2>/dev/null && echo THE REST
         [ ! -x /opt/homebrew/bin/node ] || /opt/homebrew/bin/node -e 'console.log(\"node\")'",
        openssl.display(),
        etc.display()
    );
    let out = run(&rig.sandbox, &script).await;
    let mut expected = vec!["settings", "certificates"];
    if Path::new("/opt/homebrew/bin/node").exists() {
        expected.push("node");
    }
    assert_eq!(stdout(&out), expected.join("\n"), "{}", text(&out));
    rig.sandbox.destroy().await.unwrap();

    let work = dir(base.path().join("shared"));
    let mut spec = spec("shared", base.path(), &work);
    spec.paths = vec![Mount::read_only(etc)];
    let sandbox = seatbelt().create(spec).await.unwrap();
    let out = run(
        &sandbox,
        &format!("ls {} >/dev/null && echo all", etc.display()),
    )
    .await;
    assert_eq!(stdout(&out), "all", "{}", text(&out));
    sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_socket_in_a_hidden_folder_is_not_reached() {
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    let base = scratch();
    let work = dir(base.path().join("w"));
    let shared = dir(base.path().join("s")).canonicalize().unwrap();
    let hidden = dir(shared.join("h"));
    for (folder, says) in [(&shared, "shared"), (&hidden, "hidden")] {
        let server = UnixListener::bind(folder.join("k")).unwrap();
        std::thread::spawn(move || {
            for client in server.incoming() {
                let _ = client.unwrap().write_all(says.as_bytes());
            }
        });
    }
    let mut spec = spec("sockets", base.path(), &work);
    spec.paths = vec![Mount::read_write(&shared), Mount::hidden(&hidden)];
    let sandbox = seatbelt().create(spec).await.unwrap();
    let script = format!(
        "cd {} && ln -s h l && ln -s h/k m; ln h/k n 2>/dev/null
         for s in k h/k H/k l/k m n; do nc -U -w 2 $s </dev/null; echo; done
         nc -l -U h/mine & sleep 0.5; kill $! 2>/dev/null; echo done",
        shared.display()
    );
    let out = run(&sandbox, &script).await;
    let refused = "\n".repeat(5);
    assert_eq!(
        stdout(&out),
        format!("shared\n{refused}done"),
        "{}",
        text(&out)
    );
    assert!(!hidden.join("mine").exists());
    for name in ["h/k", "l/k", "m"] {
        let mut said = String::new();
        let mut client = UnixStream::connect(shared.join(name)).unwrap();
        client.read_to_string(&mut said).unwrap();
        assert_eq!(said, "hidden", "{name}");
    }
    sandbox.destroy().await.unwrap();
}

const FILE_ASKS: &str = "cat 'P'; stat 'P'; echo mine > 'P'";

const FOLDER_ASKS: &str = "ls 'P'; stat 'P'; echo mine > 'P/new'";

async fn answer_for(sandbox: &Sandbox, path: &Path, asks: &str) -> String {
    let p = path.display().to_string();
    let script = asks.replace('P', &p);
    let out = run(sandbox, &format!("({script}; echo done) 2>&1")).await;
    stdout(&out).replace(&p, "P")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_path_looks_like_one_that_does_not_exist() {
    let base = scratch();
    let real = base.path().canonicalize().unwrap();
    let work = dir(real.join("w"));
    let shared = dir(real.join("s"));
    let hidden = dir(shared.join("h"));
    std::fs::write(hidden.join("f"), "hidden").unwrap();
    let theirs = dir(real.join("theirs"));
    std::fs::write(theirs.join("f"), "theirs").unwrap();
    std::fs::write(real.join("secret"), "theirs").unwrap();
    let mut spec = spec("missing", base.path(), &work);
    spec.paths = vec![Mount::read_write(&shared), Mount::hidden(&hidden)];
    let sandbox = seatbelt().create(spec).await.unwrap();

    let nowhere = real.join("nowhere");
    let files = [
        real.join("secret"),
        theirs.join("f"),
        hidden.join("f"),
        hidden.join("nowhere"),
    ];
    let folders = [theirs.clone(), hidden.clone()];
    for (asks, refused) in [(FILE_ASKS, &files[..]), (FOLDER_ASKS, &folders[..])] {
        let missing = answer_for(&sandbox, &nowhere, asks).await;
        for path in refused {
            let said = answer_for(&sandbox, path, asks).await;
            assert_eq!(said, missing, "{} with {asks}", path.display());
        }
        assert_eq!(
            missing.matches("No such file or directory").count(),
            3,
            "{missing}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(real.join("secret")).unwrap(),
        "theirs"
    );
    assert_eq!(std::fs::read_to_string(hidden.join("f")).unwrap(), "hidden");
    assert!(!hidden.join("nowhere").exists() && !nowhere.exists());
    assert!(!theirs.join("new").exists() && !hidden.join("new").exists());
    sandbox.destroy().await.unwrap();
}

const CARGO_INSTALL_RECORDS: &[&str] = &[".crates.toml", ".crates2.json"];

const FINDERS_OWN: &str = ".DS_Store";

fn locked_version(name: &str) -> String {
    let lock = include_str!("../../../Cargo.lock");
    let entry = format!("name = \"{name}\"\nversion = \"");
    let at = lock.find(&entry).expect("the workspace locks the crate") + entry.len();
    lock[at..].split('"').next().unwrap().to_owned()
}

fn unexpected_cargo_files(home: &Path) -> Vec<String> {
    std::fs::read_dir(home)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('.'))
        .filter(|n| !LOCKS_CARGO_GOES_ON_WITHOUT.contains(&n.as_str()))
        .filter(|n| !CARGO_INSTALL_RECORDS.contains(&n.as_str()))
        .filter(|n| n != FINDERS_OWN)
        .collect()
}

#[test]
fn cargo_home_listing_ignores_only_the_finders_file() {
    let base = scratch();
    let home = dir(base.path().join("cargo"));
    assert_eq!(unexpected_cargo_files(&home), Vec::<String>::new());
    std::fs::write(home.join(FINDERS_OWN), "").unwrap();
    assert_eq!(unexpected_cargo_files(&home), Vec::<String>::new());
    std::fs::write(home.join(".stray"), "").unwrap();
    assert_eq!(unexpected_cargo_files(&home), [".stray".to_owned()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cargo_builds_offline_with_its_locks_refused() {
    let Some(cargo) = installed("cargo") else {
        return;
    };
    let cargo_home = std::env::var_os("CARGO_HOME").map_or_else(
        || PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cargo"),
        PathBuf::from,
    );
    let rustup = std::env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| cargo_home.with_file_name(".rustup"));
    assert_eq!(
        unexpected_cargo_files(&cargo_home),
        Vec::<String>::new(),
        "cargo keeps a file in its home that the profile does not refuse plainly"
    );

    let base = scratch();
    let project = dir(base.path().join("p"));
    let version = locked_version("itoa");
    std::fs::write(
        project.join("Cargo.toml"),
        format!(
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n\n\
             [dependencies]\nitoa = \"={version}\"\n"
        ),
    )
    .unwrap();
    dir(project.join("src"));
    std::fs::write(
        project.join("src/main.rs"),
        "fn main() { println!(\"{}\", itoa::Buffer::new().format(18)); }\n",
    )
    .unwrap();
    let mut spec = spec("cargo", base.path(), &project);
    spec.programs = ["bin", "registry", "git"]
        .iter()
        .map(|d| cargo_home.join(d))
        .filter(|d| d.is_dir())
        .chain([rustup.clone()])
        .collect();
    let sandbox = seatbelt().create(spec).await.unwrap();
    let mut env = base_env(&sandbox);
    env.retain(|(k, _)| k != "PATH");
    env.extend([
        (
            "PATH".into(),
            format!("{}:/usr/bin:/bin", cargo.parent().unwrap().display()),
        ),
        ("CARGO_HOME".into(), cargo_home.display().to_string()),
        ("RUSTUP_HOME".into(), rustup.display().to_string()),
    ]);

    let built = run_env(&sandbox, "cargo build --offline && ./target/debug/p", &env).await;
    assert!(built.status.success(), "{}", text(&built));
    assert_eq!(stdout(&built), "18");
    for lock in LOCKS_CARGO_GOES_ON_WITHOUT {
        let at = cargo_home.join(lock);
        let read = run(&sandbox, &format!("cat '{}' 2>&1", at.display())).await;
        assert!(
            stdout(&read).ends_with("Operation not permitted"),
            "{lock}: {}",
            text(&read)
        );
    }
    assert_eq!(
        unexpected_cargo_files(&cargo_home),
        Vec::<String>::new(),
        "cargo keeps a file in its home that the profile does not refuse plainly"
    );
    sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_program_that_runs_as_another_user_does_not_start() {
    let base = scratch();
    let rig = rig(base.path(), "setuid").await;
    let programs = [
        "/usr/bin/crontab",
        "/usr/bin/at",
        "/usr/bin/su",
        "/usr/bin/sudo",
        "/bin/ps",
    ];
    for program in programs {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(program).unwrap().permissions().mode();
        assert!(mode & 0o6000 != 0, "{program} is an ordinary program");
        let out = run(&rig.sandbox, &format!("{program} -l </dev/null")).await;
        assert_eq!(out.status.code(), Some(126), "{program}: {}", text(&out));
    }
    rig.sandbox.destroy().await.unwrap();
}

const KEEPS_NO_FILES: &str =
    r#"for n in $(ls /dev/fd); do [ "$n" -gt 2 ] && eval "exec $n>&-"; done; exec "$@""#;

const KERNEL: &str = r#"
#include <CoreFoundation/CoreFoundation.h>
#include <IOKit/IOKitLib.h>
#include <fcntl.h>
#include <mach/mach.h>
#include <stdio.h>
#include <sys/ipc.h>
#include <sys/msg.h>
#include <sys/sem.h>
#include <sys/shm.h>
#include <sys/socket.h>
#include <sys/sys_domain.h>
#include <sys/sysctl.h>
static int opens(const char *driver) {
    io_service_t service = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching(driver));
    io_connect_t held = 0;
    if (!service || IOServiceOpen(service, mach_task_self(), 0, &held)) return 0;
    IOServiceClose(held);
    return 1;
}
static int lists(const char *name) {
    size_t size = 0;
    return !sysctlbyname(name, 0, &size, 0, 0) && size > 0;
}
int main(void) {
    int drivers = opens("IOHIDSystem") + opens("IOSurfaceRoot") + opens("IOPMrootDomain") + opens("AppleSMC");
    io_service_t mac = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("IOPlatformExpertDevice"));
    int serial = mac && IORegistryEntryCreateCFProperty(mac, CFSTR("IOPlatformSerialNumber"), 0, 0) != 0;
    int memory = shmget(IPC_PRIVATE, 4096, 0600), locks = semget(IPC_PRIVATE, 1, 0600), queue = msgget(IPC_PRIVATE, 0600);
    int shared = (memory >= 0) + (locks >= 0) + (queue >= 0);
    if (memory >= 0) shmctl(memory, IPC_RMID, 0);
    if (locks >= 0) semctl(locks, 0, IPC_RMID);
    if (queue >= 0) msgctl(queue, IPC_RMID, 0);
    int control = socket(PF_SYSTEM, SOCK_DGRAM, SYSPROTO_CONTROL) >= 0;
    int connections = lists("net.inet.tcp.pcblist") + lists("net.inet.udp.pcblist") + lists("net.local.stream.pcblist");
    int crashes = 0;
    for (int kind = 1; kind < EXC_TYPES_COUNT; kind++) {
        exception_mask_t mask; mach_msg_type_number_t count = 1;
        exception_handler_t port = MACH_PORT_NULL; exception_behavior_t how; thread_state_flavor_t flavor;
        if (!task_get_exception_ports(mach_task_self(), 1 << kind, &mask, &count, &port, &how, &flavor) && count)
            crashes += port != MACH_PORT_NULL;
    }
    int files = 0;
    for (int file = 3; file < 1024; file++) files += fcntl(file, F_GETFD) >= 0;
    printf("drivers %d serial %d shared %d control %d connections %d crashes %d files %d\n",
           drivers, serial, shared, control, connections, crashes > 0, files);
}
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_gets_nothing_of_the_machine_from_the_kernel() {
    let base = scratch();
    let rig = rig(base.path(), "kernel").await;
    let (from, to) = (rig.work.join("kernel.c"), rig.work.join("kernel"));
    std::fs::write(&from, KERNEL).unwrap();
    let built = Command::new("cc")
        .args(["-framework", "IOKit", "-framework", "CoreFoundation", "-o"])
        .args([&to, &from])
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", text(&built));
    let outside = stdout(&host(to.to_str().unwrap(), &[]));
    let line = rig.sandbox.wrap().apply(sh("./kernel"));
    let out = Command::new("/bin/sh")
        .args(["-c", KEEPS_NO_FILES, "sh"])
        .arg(&line.program)
        .args(&line.args)
        .env_clear()
        .envs(base_env(&rig.sandbox))
        .current_dir(&rig.work)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        !outside.starts_with("drivers 0")
            && outside.contains("serial 1 shared 3 control 1 connections 3 crashes 1"),
        "{outside}"
    );
    assert_eq!(
        stdout(&out),
        "drivers 0 serial 0 shared 0 control 0 connections 0 crashes 0 files 0",
        "{}",
        text(&out)
    );
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_terminal_of_the_builders_is_not_opened() {
    let base = scratch();
    let named = base.path().join("named");
    let hold = format!("tty > '{}'; sleep 60", named.display());
    let _held = Ended(
        Command::new("/usr/bin/script")
            .args(["-q", "/dev/null", "/bin/sh", "-c", &hold])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let until = Instant::now() + Duration::from_secs(10);
    let terminal = loop {
        let said = std::fs::read_to_string(&named).unwrap_or_default();
        if said.ends_with('\n') {
            break said.trim().to_owned();
        }
        assert!(Instant::now() < until, "no terminal was made");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(terminal.starts_with("/dev/ttys"), "{terminal}");
    let tries = format!(
        "(: < {terminal}) 2>/dev/null && echo read
         (: > {terminal}) 2>/dev/null && echo written
         (: <> {terminal}) 2>/dev/null && echo both
         stty -f {terminal} 2>/dev/null
         echo done"
    );
    let outside = host("/bin/sh", &["-c", &tries]);
    assert!(
        stdout(&outside).starts_with("read\nwritten\nboth\nspeed"),
        "{}",
        text(&outside)
    );
    let rig = rig(base.path(), "terminals").await;
    let out = run(&rig.sandbox, &tries).await;
    assert_eq!(stdout(&out), "done", "{}", text(&out));
    rig.sandbox.destroy().await.unwrap();
}

const TYPES: &str = r#"
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
int main(void) {
    int terminal = open("/dev/tty", O_RDWR);
    if (terminal < 0) return 1;
    int typed = ioctl(terminal, TIOCSTI, "x") == 0;
    printf("%s\n", typed ? "TYPED" : strerror(errno));
    return 0;
}
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_does_not_type_into_its_own_terminal() {
    let base = scratch();
    let rig = rig(base.path(), "types").await;
    let types = build(&rig.work, "types", TYPES);
    let in_a_terminal = |line: String| {
        let out = Command::new("/usr/bin/script")
            .args(["-q", "/dev/null", "/bin/sh", "-c", &line])
            .env_clear()
            .envs(base_env(&rig.sandbox))
            .current_dir(&rig.work)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        stdout(&out)
    };
    let outside = in_a_terminal(types.display().to_string());
    assert!(outside.contains("TYPED"), "{outside}");
    let line = rig.sandbox.wrap().apply(sh("./types"));
    let quoted: Vec<String> = std::iter::once(line.program.into_os_string())
        .chain(line.args)
        .map(|a| format!("'{}'", a.to_string_lossy().replace('\'', "'\\''")))
        .collect();
    let inside = in_a_terminal(quoted.join(" "));
    assert!(inside.contains("Operation not permitted"), "{inside}");
    assert!(!inside.contains("TYPED"), "{inside}");
    rig.sandbox.destroy().await.unwrap();
}

const TERMINAL: &str = "X100_TEST_IN_A_TERMINAL";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_does_not_get_the_terminal_the_daemon_was_started_from() {
    if let Some(base) = std::env::var_os(TERMINAL) {
        assert!(std::fs::File::open("/dev/tty").is_ok(), "no terminal here");
        let rig = rig(Path::new(&base), "tty").await;
        let line = sh("(echo typed > /dev/tty) 2>/dev/null && echo HELD; echo done");
        let env = base_env(&rig.sandbox);
        let started = rig.sandbox.start_process(line, env, None).await.unwrap();
        started.exit.wait().await;
        let log = &rig.sandbox.processes()[0].log;
        std::fs::copy(log, Path::new(&base).join("said")).unwrap();
        rig.sandbox.destroy().await.unwrap();
        return;
    }
    let base = scratch();
    let me = std::env::current_exe().unwrap();
    let again = format!(
        "{} --exact a_server_does_not_get_the_terminal_the_daemon_was_started_from; true",
        me.display()
    );
    let out = Command::new("/usr/bin/script")
        .args(["-q", "/dev/null", "/bin/sh", "-c", &again])
        .env(TERMINAL, base.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = std::fs::read_to_string(base.path().join("said"));
    assert_eq!(
        said.unwrap_or_else(|_| panic!("{}", text(&out))),
        "done\n",
        "{}",
        text(&out)
    );
}

fn nice_of(pid: &str) -> String {
    stdout(&host(
        "perl",
        &["-e", &format!("print getpriority(0, {pid})")],
    ))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_program_lowers_its_own_priority_and_no_other() {
    use std::os::unix::process::CommandExt;
    let base = scratch();
    let rig = rig(base.path(), "priority").await;
    let own = r#"perl -e 'print getpriority(0, 0), " ", getpriority(4, 0), "\n"'"#;
    let leaves = r#"perl -e 'setpriority(4, 0, 0); print getpriority(4, 0), "\n"'"#;
    let script = format!(
        "nice -n 3 {own}
         nice -n 5 nice -n -5 {own} 2>/dev/null
         /usr/sbin/taskpolicy -b {own}
         /usr/sbin/taskpolicy -b {leaves}
         sleep 5 >/dev/null & renice -n 1 -p $! >/dev/null 2>&1 && echo CHILD; kill $!"
    );
    let started_at: i32 = nice_of("0").parse().unwrap();
    let out = run(&rig.sandbox, &script).await;
    assert_eq!(
        stdout(&out),
        format!(
            "{} 0\n{} 0\n{started_at} 1\n0",
            started_at + 3,
            started_at + 5
        ),
        "{}",
        text(&out)
    );

    let outside = Command::new("/bin/sleep")
        .arg("60")
        .process_group(0)
        .spawn();
    let outside = Ended(outside.unwrap());
    let pid = outside.0.id().to_string();
    let before: i32 = nice_of(&pid).parse().unwrap();
    let theirs = format!("renice -n 1 -p {pid} && echo PID; renice -n 1 -g {pid} && echo GROUP");
    let out = run(&rig.sandbox, &format!("({theirs}) 2>/dev/null; echo done")).await;
    assert_eq!(stdout(&out), "done", "{}", text(&out));
    assert_eq!(nice_of(&pid), before.to_string());
    let seen = host("/bin/sh", &["-c", &format!("({theirs}) >/dev/null")]);
    assert!(seen.status.success(), "{}", text(&seen));
    assert_eq!(nice_of(&pid), (before + 2).to_string());

    let user = format!("renice -n 0 -u {}", nix::unistd::getuid());
    let seen = host("/bin/sh", &["-c", &user]);
    assert!(
        !text(&seen).contains("Operation not permitted"),
        "{}",
        text(&seen)
    );
    let out = run(&rig.sandbox, &user).await;
    let the_kernel_refuses_it_anywhere = text(&seen).contains("Permission denied");
    assert!(
        !out.status.success()
            && (text(&out).contains("Operation not permitted") || the_kernel_refuses_it_anywhere),
        "{}",
        text(&out)
    );
    rig.sandbox.destroy().await.unwrap();
}
