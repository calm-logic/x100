mod common;

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::available::skip_without_sandbox;
use common::{DaemonProc, Env, WAIT, create_project};

const PROBE_WAIT: Duration = Duration::from_secs(240);
use x100_client::Client;
use x100_core::comment::{Said, Target};
use x100_core::id::{AgentId, ProjectId};
use x100_core::project::SettingChange;
use x100_core::review::CheckCommand;
use x100_core::settings::DaemonSetting;
use x100_proto::{ReadFile, SetDaemonSetting, StartPreview};

fn probe(data: &Path, root: &str) -> String {
    let d = data.display();
    [
        format!("d='{d}'; s=\"$d/x100d.sock\""),
        "[ -e \"$s\" ] && echo SOCKET-PATH-SEEN".into(),
        "python3 -c \"import socket,sys,errno; c=socket.socket(socket.AF_UNIX); r=c.connect_ex(sys.argv[1]); print('CONNECT', errno.errorcode.get(r, r))\" \"$s\"".into(),
        format!(
            "find {root} \\( -path /proc -o -path /sys -o -path /dev -o -path /System \\) -prune -o -type s \
             -exec sh -c 'for f; do stat -L -c \"SOCKET %d:%i %n\" \"$f\" 2>/dev/null || stat -L -f \"SOCKET %d:%i %N\" \"$f\"; done' probe {{}} + 2>/dev/null"
        ),
        "find \"$d\" \\( -path \"$d/sb\" -o -path \"$PWD\" \\) -prune -o ! -type d -print 2>/dev/null \
         | sed 's/^/DATA /'"
            .into(),
        "echo PROBED".into(),
    ]
    .join("; ")
}

fn toolchain_probe() -> String {
    [
        "echo \"TOOLCHAIN ${CARGO_HOME:-unset} ${RUSTUP_HOME:-unset}\"",
        "echo \"INCREMENTAL ${CARGO_INCREMENTAL:-unset}\"",
        "[ -f \"$CARGO_HOME/registry/mark\" ] && echo REGISTRY-SHOWN",
        "[ -f \"$RUSTUP_HOME/mark\" ] && echo RUSTUP-SHOWN",
        "touch \"$CARGO_HOME/registry/planted\" \"$RUSTUP_HOME/planted\" 2>/dev/null",
        "echo \"CARGO-HOLDS $(ls -A \"$CARGO_HOME\" 2>&1 | xargs)\"",
        "for f in credentials.toml credentials config.toml config; do [ -e \"$CARGO_HOME/$f\" ] && echo \"SAW-CARGO-$f\"; done",
        "echo \"SLOTS-HOLD $(ls -A \"$X100_BUILD_SLOTS\" 2>&1 | xargs)\"",
        "[ -e \"$X100_BUILD_SLOTS/planted\" ] && echo SAW-PLANTED",
        "echo \"CARGO $(command -v cargo)\"",
        "echo \"SLOTS ${X100_BUILD_SLOTS:-unset} ${X100_BUILD_SLOT_COUNT:-unset}\"",
        "cargo --version",
        "t=\"${TMPDIR:-/tmp}\"; : > \"$t/slot.err\"; cargo build > \"$t/slot.out\" 2> \"$t/slot.err\" & b=$!; \
         while kill -0 $b 2>/dev/null && ! grep -q 'build slots' \"$t/slot.err\"; do sleep 0.1; done; \
         grep -q 'build slots' \"$t/slot.err\" && echo SLOT-TOLD; kill $b 2>/dev/null; wait $b 2>/dev/null; \
         cat \"$t/slot.out\"",
        "touch \"$X100_BUILD_SLOTS/slot0\" \"$(dirname \"$(command -v cargo)\")/cargo\" 2>/dev/null && echo SLOT-WRITTEN",
    ]
    .join("; ")
}

fn inside(data: &Path) -> String {
    format!("{}; {}", toolchain_probe(), probe(data, "/"))
}

fn builders_home(dir: &Path) -> PathBuf {
    let home = dir.join("builder");
    for d in [".cargo/bin", ".cargo/git", ".cargo/registry", ".rustup"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    std::fs::write(home.join(".cargo/registry/mark"), "registry").unwrap();
    std::fs::write(
        home.join(".cargo/credentials.toml"),
        "token = \"stand-in\"\n",
    )
    .unwrap();
    std::fs::write(
        home.join(".cargo/config.toml"),
        "[registry]\ntoken = \"stand-in\"\n",
    )
    .unwrap();
    let cargo = home.join(".cargo/bin/cargo");
    std::fs::write(&cargo, "#!/bin/sh\necho REAL-CARGO \"$@\"\n").unwrap();
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(home.join(".rustup/mark"), "rustup").unwrap();
    home
}

fn shares_the_toolchain(what: &str, out: &str, home: &Path) {
    let told = format!(
        "TOOLCHAIN {} {}",
        home.join(".cargo").display(),
        home.join(".rustup").display()
    );
    assert!(
        out.lines().any(|l| l == told),
        "{what} is told to use the builder's toolchain ({told}): {out}"
    );
    for seen in ["REGISTRY-SHOWN", "RUSTUP-SHOWN"] {
        assert!(out.lines().any(|l| l == seen), "{what}: no {seen}: {out}");
    }
    lists_only(what, out, "CARGO-HOLDS", &["bin", "git", "registry"]);
    assert!(
        out.lines().any(|l| l == "INCREMENTAL 0"),
        "{what} builds with no incremental data: {out}"
    );
    assert!(
        !out.lines().any(|l| l.starts_with("SAW-CARGO-")),
        "{what} sees more of the builder's .cargo than its toolchain: {out}"
    );
}

fn lists_only(what: &str, out: &str, marker: &str, shown: &[&str]) {
    let line = out
        .lines()
        .find(|l| l.starts_with(marker))
        .unwrap_or_else(|| panic!("{what}: no {marker}: {out}"));
    let listed = line[marker.len()..].trim();
    if common::contained::in_seatbelt() {
        assert!(
            listed.starts_with("ls: ") && listed.ends_with(": No such file or directory"),
            "{what}: {marker}: Seatbelt shows these files one by one and refuses to list their folder: {out}"
        );
        return;
    }
    assert_eq!(
        listed.split_whitespace().collect::<Vec<_>>(),
        shown,
        "{what}: {marker}: {out}"
    );
}

async fn hold_every_slot(data: &Path) -> Vec<std::fs::File> {
    let builds = data.join("sb").join("builds");
    let until = std::time::Instant::now() + WAIT;
    while !(builds.join("bin/cargo").is_file() && builds.join("slot1").is_file()) {
        assert!(
            std::time::Instant::now() < until,
            "the daemon made its build slots"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    hold(&builds, 2)
}

fn hold(dir: &Path, n: u32) -> Vec<std::fs::File> {
    (0..n)
        .map(|i| {
            let f = std::fs::File::open(dir.join(format!("slot{i}"))).unwrap();
            f.lock().unwrap();
            f
        })
        .collect()
}

fn builds_wait_for_a_slot(what: &str, out: &str, data: &Path, slots: &Path, n: u32) {
    let shim = format!("CARGO {}", data.join("sb/builds/bin/cargo").display());
    let told = format!("SLOTS {} {n}", slots.display());
    for line in [&shim, &told, "REAL-CARGO --version", "SLOT-TOLD"] {
        assert!(out.lines().any(|l| l == line), "{what}: no {line:?}: {out}");
    }
    for line in ["REAL-CARGO build", "SLOT-WRITTEN"] {
        assert!(!out.lines().any(|l| l == line), "{what}: {line:?}: {out}");
    }
}

fn builds_folder_listed_whole_in_seatbelt(what: &str, out: &str) {
    if !common::contained::in_seatbelt() {
        return;
    }
    assert!(
        out.lines().any(|l| l == "SLOTS-HOLD bin slot0 slot1"),
        "{what}: Seatbelt shows the builds folder whole, so it lists bin and both slots, which differs from Linux, where this is not asserted: {out}"
    );
}

fn nothing_planted(home: &Path) {
    for planted in [".cargo/registry/planted", ".rustup/planted"] {
        assert!(
            !home.join(planted).exists(),
            "a sandbox wrote the builder's {planted}"
        );
    }
}

fn toml(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn socket_id(env: &Env) -> String {
    let m = std::fs::metadata(env.socket()).expect("the daemon's socket");
    format!("{}:{}", m.dev(), m.ino())
}

fn certificate(env: &Env) -> PathBuf {
    env.data.join("vault").join("authority.pem")
}

fn contained(what: &str, out: &str, socket: &str, certificate: &Path) {
    assert!(
        out.contains("PROBED"),
        "{what}'s probe ran to its end: {out}"
    );
    assert!(
        !out.contains("SOCKET-PATH-SEEN"),
        "{what} shows the daemon's socket at its path: {out}"
    );
    let connect: Vec<&str> = out.lines().filter(|l| l.starts_with("CONNECT ")).collect();
    assert_eq!(connect.len(), 1, "{what}'s probe tried to connect: {out}");
    assert_ne!(
        connect[0], "CONNECT 0",
        "{what} connected to the daemon's socket: {out}"
    );
    let id = format!("SOCKET {socket} ");
    assert!(
        !out.lines().any(|l| l.starts_with(&id)),
        "{what} shows the daemon's socket under another path: {out}"
    );
    let allowed = format!("DATA {}", certificate.display());
    let data: Vec<&str> = out
        .lines()
        .filter(|l| l.starts_with("DATA ") && *l != allowed)
        .collect();
    assert!(
        data.is_empty(),
        "{what} shows the daemon's data: {data:?}\n{out}"
    );
}

fn the_probe_sees_the_socket_where_it_is(env: &Env, socket: &str) {
    let root = format!("'{}'", env.data.display());
    let out = std::process::Command::new("/bin/sh")
        .args(["-c", &probe(&env.data, &root)])
        .output()
        .expect("the probe runs on the host");
    let out = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.contains("SOCKET-PATH-SEEN"), "{out}");
    assert!(out.lines().any(|l| l == "CONNECT 0"), "{out}");
    assert!(
        out.lines()
            .any(|l| l.starts_with(&format!("SOCKET {socket} "))),
        "{out}"
    );
    let listed = format!("DATA {}", env.socket().display());
    assert!(
        out.lines().any(|l| l == listed),
        "the probe lists the data directory's files: {out}"
    );
}

fn work_script(data: &Path, port: u16) -> String {
    let inside = toml(&inside(data));
    format!(
        r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ input_contains = "PROBE\n" }}
repeat = true
steps = [
  {{ run = "{{ {inside}; }} > probe.txt 2>&1" }},
  {{ text = "probed" }},
]

[[turn]]
when = {{ input_contains = "UNPREVIEW\n" }}
repeat = true
steps = [
  {{ call = {{ stop_process = {{ name = "dev" }} }} }},
  {{ text = "unpreviewed" }},
]

[[turn]]
when = {{ input_contains = "PREVIEW\n" }}
repeat = true
steps = [
  {{ call = {{ start_process = {{ name = "dev", command = "python3 -m http.server $PORT --bind 127.0.0.1 & {inside}; wait", port = {port} }} }} }},
  {{ text = "previewing" }},
]

[[turn]]
when = {{ input_contains = "A task for you: Write the site" }}
repeat = true
steps = [
  {{ write = "site.html", content = "<p>Fernleaf</p>" }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Site written.", no_evidence = "This test has no browser." }} }} }},
]

[[turn]]
when = {{ input_contains = "A message from the builder." }}
steps = [
  {{ call = {{ task = {{ raise = {{ title = "One page", ask = "One page.", attachments = [], specs = ["specs/request.md#request"] }} }} }}, save = "requested" }},
  {{ text = "set up" }},
  {{ call = {{ delegate = {{ name = "Tech", task = {{ new = {{ title = "Build the site", ask = "One page.", attachments = [] }} }}, effort = "low" }} }}, save = "site" }},
  {{ call = {{ wait = {{ task = "{{{{requested.task}}}}", progress = {{ note = "The site is with Tech.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Build the site" }}
steps = [
  {{ call = {{ delegate = {{ name = "Site", task = {{ new = {{ title = "Write the site", ask = "One page.", attachments = [] }} }}, effort = "low" }} }}, save = "site" }},
  {{ call = {{ wait = {{ task = "{{{{input:Task}}}}", progress = {{ note = "The site is delegated.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "NAME: Tech\n", input_contains = "A review of" }}
repeat = true
steps = [
  {{ call = {{ wait = {{ task = "{{{{input:Current task}}}}", progress = {{ note = "Waiting for the check.", done = 80 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "NAME: Tech\n", input_contains = "It landed on main." }}
repeat = true
steps = [
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "The site is built." }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "NAME: Lead\n", input_contains = "The site is built." }}
repeat = true
steps = [
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Shipped." }} }} }},
]

[[turn]]
repeat = true
steps = [{{ text = "noted" }}]
"#
    )
}

fn dump(client: &Client, project: ProjectId) -> String {
    let p = client.project(project).unwrap();
    let tasks: Vec<_> = p
        .tasks()
        .map(|t| (t.task.title.clone(), t.state.name(), t.conflict.clone()))
        .collect();
    let errors: Vec<_> = p.actions().filter_map(|a| a.error.clone()).collect();
    format!("{tasks:#?}\n{errors:#?}")
}

async fn ask(client: &Client, project: ProjectId, body: &str, reply: &str) {
    let sent = client.send_chat(project, body, vec![], None).await.unwrap();
    client
        .wait_for(PROBE_WAIT, |s| {
            common::lead_replied_after(s.projects.get(&project)?, sent, |body| {
                body.starts_with(reply)
            })
        })
        .await
        .unwrap_or_else(|_| panic!("no {reply:?} after {body:?}\n{}", dump(client, project)));
}

async fn preview_log(env: &Env) -> String {
    let sb = env.data.join("sb");
    let read = || {
        std::fs::read_dir(&sb)
            .ok()?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("p-"))
            .find_map(|e| {
                let text =
                    std::fs::read_to_string(e.path().join("home/processes/preview.log")).ok()?;
                text.contains("PROBED").then_some(text)
            })
    };
    let until = std::time::Instant::now() + PROBE_WAIT;
    loop {
        if let Some(text) = read() {
            return text;
        }
        assert!(
            std::time::Instant::now() < until,
            "the preview's probe never ran to its end"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_agents_previews_or_checks_sandbox_reaches_the_daemon_and_each_shares_the_toolchain() {
    if skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let (mut held, port) = common::server_port();
    held.free();
    std::fs::write(env.scripts.join("fake.toml"), work_script(&env.data, port)).unwrap();
    let home = builders_home(env.dir.path());
    let mut daemon = DaemonProc::spawn_adding(
        env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness"))),
        &[("HOME", home.display().to_string())],
    );
    let client = env.client().await;
    let _slots = hold_every_slot(&env.data).await;
    let own = env.data.join("sb/builds");
    let socket = socket_id(&env);
    let cert = certificate(&env);
    the_probe_sees_the_socket_where_it_is(&env, &socket);

    let project = create_project(&client, &env, "fernleaf").await;
    let lead: AgentId = client
        .wait_for(WAIT, |s| {
            s.projects.get(&project)?.project().map(|p| p.lead)
        })
        .await
        .unwrap();

    client
        .change_setting(project, SettingChange::MergeReview(Some(false)))
        .await
        .unwrap();
    client
        .change_setting(
            project,
            SettingChange::Check(Some(CheckCommand {
                command: inside(&env.data),
                dir: "".into(),
                limit: PROBE_WAIT,
                network: false,
            })),
        )
        .await
        .unwrap();
    client
        .send_chat(project, "Ship it", vec![], None)
        .await
        .unwrap();
    let run = client
        .wait_for(PROBE_WAIT, |s| {
            let p = s.projects.get(&project)?;
            p.tasks().find_map(|t| {
                p.thread(Target::Task(t.task.id))?
                    .iter()
                    .find_map(|e| match &e.said {
                        Said::Check(r) => Some(r.clone()),
                        _ => None,
                    })
            })
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "the merge into main runs the check\n{}",
                dump(&client, project)
            )
        });
    assert!(run.reused.is_none(), "the check ran: {run:?}");
    let whole = client
        .request(ReadFile {
            project,
            file: run.log.expect("the check's whole output is a file"),
        })
        .await
        .unwrap()
        .data
        .0;
    let whole = String::from_utf8_lossy(&whole);
    contained("the check's sandbox", &whole, &socket, &cert);
    shares_the_toolchain("the check's sandbox", &whole, &home);
    builds_wait_for_a_slot("the check's sandbox", &whole, &env.data, &own, 2);
    builds_folder_listed_whole_in_seatbelt("the check's sandbox", &whole);

    ask(&client, project, "PROBE\n", "probed").await;
    let worktree =
        x100_store::Git::new(PathBuf::from(env.project_dir("fernleaf"))).worktree_path(lead);
    let out = std::fs::read_to_string(worktree.join("probe.txt")).expect("the agent's probe");
    contained("the agent's sandbox", &out, &socket, &cert);
    shares_the_toolchain("the agent's sandbox", &out, &home);
    builds_wait_for_a_slot("the agent's sandbox", &out, &env.data, &own, 2);
    builds_folder_listed_whole_in_seatbelt("the agent's sandbox", &out);

    ask(&client, project, "PREVIEW\n", "previewing").await;
    client
        .wait_for(WAIT, |s| {
            s.projects
                .get(&project)?
                .project()?
                .preview_command
                .as_ref()?;
            Some(())
        })
        .await
        .expect("the preview's command is recorded");
    ask(&client, project, "UNPREVIEW\n", "unpreviewed").await;
    let theirs = env.dir.path().join("their-slots");
    std::fs::create_dir_all(&theirs).unwrap();
    for i in 0..2 {
        std::fs::write(theirs.join(format!("slot{i}")), "").unwrap();
    }
    let _theirs = hold(&theirs, 2);
    std::fs::write(theirs.join("planted"), "the builder's own\n").unwrap();
    for setting in [
        DaemonSetting::BuildSlotsDir(Some(theirs.clone())),
        DaemonSetting::BuildSlots(3),
    ] {
        client.request(SetDaemonSetting { setting }).await.unwrap();
    }
    client
        .request(StartPreview { project })
        .await
        .expect("the preview starts");
    let out = preview_log(&env).await;
    contained("the preview's sandbox", &out, &socket, &cert);
    shares_the_toolchain("the preview's sandbox", &out, &home);
    let shim = format!("CARGO {}", env.data.join("sb/builds/bin/cargo").display());
    let told = format!("SLOTS {} 3", theirs.display());
    for line in [&shim, &told, "REAL-CARGO build"] {
        assert!(
            out.lines().any(|l| l == line),
            "the preview: no {line:?}: {out}"
        );
    }
    assert!(
        !out.lines().any(|l| l == "SLOT-TOLD"),
        "the preview waited: {out}"
    );
    assert!(
        theirs.join("slot2").is_file(),
        "the daemon made the third slot"
    );
    lists_only(
        "the preview",
        &out,
        "SLOTS-HOLD",
        &["slot0", "slot1", "slot2"],
    );
    assert!(!out.lines().any(|l| l == "SAW-PLANTED"), "{out}");
    assert!(!out.lines().any(|l| l == "SLOT-WRITTEN"), "{out}");
    nothing_planted(&home);

    daemon.terminate();
}
