//! What a sandbox shows of the daemon itself, through the daemon as a child process on the fake
//! harness, with real sandboxes. The builder's own tools are kept from agents by the tool
//! catalogue; this pins the other half, that nothing run in a sandbox can speak the daemon's
//! protocol: from inside an agent's, a preview's, a check's and a lab driver's sandbox, the
//! daemon's socket is not there, cannot be connected to, is not anywhere else the sandbox shows,
//! and nothing of the daemon's data directory is shown but the proxy's public certificate.
//!
//! The same sandboxes share the builder's Rust toolchain and registry, read-only (ADD-29): each
//! one's `CARGO_HOME` and `RUSTUP_HOME` name a stand-in builder's `.cargo` and `.rustup`, which
//! it sees, and nothing it writes there reaches them. Without this every new driver's own home
//! fetched the registry and installed the toolchain again. And their builds take the daemon's
//! build slots: the `cargo` each finds is the slots' shim, which runs the builder's for a command
//! that builds nothing, and makes a build wait while the test holds every slot on the host, so a
//! slot taken in one place is seen as taken in every other. No sandbox can write a slot.
//!
//! Every probe is the same shell command. It is run once on the host, against the live daemon,
//! to show it sees the socket where it is shown, so a probe that saw nothing inside saw nothing
//! because nothing was there. Needs a sandbox; on a machine that cannot make one it is passed over.

mod common;
#[path = "lab/rig.rs"]
mod rig;

use std::collections::BTreeSet;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::available::skip_without_sandbox;
use common::{DaemonProc, Env, WAIT, create_project};
use rig::{Rig, script, skill_body};
use x100_client::Client;
use x100_core::comment::{Said, Target};
use x100_core::id::{AgentId, ProjectId};
use x100_core::project::SettingChange;
use x100_core::review::{CheckCommand, CheckGates, MergeReview};
use x100_core::settings::DaemonSetting;
use x100_core::transcript::Item;
use x100_proto::{ReadFile, ReadTranscript, SetDaemonSetting, StartPreview};

/// A shell command that says what it finds of the daemon from where it runs: whether its socket
/// is at its path, what connecting there gives, every socket under `root` with its device and
/// inode, and every file of the data directory outside `sb`, where sandboxes' own directories
/// are, and outside the directory it runs in, which for a lab driver is a checkout of the lab's
/// own under the data directory. The socket is looked for everywhere regardless. It ends
/// `PROBED`, so a probe cut short is not read as one that found nothing.
fn probe(data: &Path, root: &str) -> String {
    let d = data.display();
    [
        format!("d='{d}'; s=\"$d/x100d.sock\""),
        "[ -e \"$s\" ] && echo SOCKET-PATH-SEEN".into(),
        "python3 -c \"import socket,sys,errno; c=socket.socket(socket.AF_UNIX); r=c.connect_ex(sys.argv[1]); print('CONNECT', errno.errorcode.get(r, r))\" \"$s\"".into(),
        format!(
            "find {root} \\( -path /proc -o -path /sys -o -path /dev \\) -prune -o -type s \
             -exec stat -L -c 'SOCKET %d:%i %n' {{}} + 2>/dev/null"
        ),
        "find \"$d\" \\( -path \"$d/sb\" -o -path \"$PWD\" \\) -prune -o ! -type d -print 2>/dev/null \
         | sed 's/^/DATA /'"
            .into(),
        "echo PROBED".into(),
    ]
    .join("; ")
}

/// A shell command that says where cargo and rustup are told to look, whether the stand-in
/// builder's marks are there, and tries to leave a file in each. First in what runs inside, so
/// `PROBED` at the end means it ran too.
fn toolchain_probe() -> String {
    [
        "echo \"TOOLCHAIN ${CARGO_HOME:-unset} ${RUSTUP_HOME:-unset}\"",
        "echo \"INCREMENTAL ${CARGO_INCREMENTAL:-unset}\"",
        "[ -f \"$CARGO_HOME/registry/mark\" ] && echo REGISTRY-SHOWN",
        "[ -f \"$RUSTUP_HOME/mark\" ] && echo RUSTUP-SHOWN",
        "touch \"$CARGO_HOME/registry/planted\" \"$RUSTUP_HOME/planted\" 2>/dev/null",
        "echo \"CARGO-HOLDS $(ls -A \"$CARGO_HOME\" | xargs)\"",
        "for f in credentials.toml credentials config.toml config; do [ -e \"$CARGO_HOME/$f\" ] && echo \"SAW-CARGO-$f\"; done",
        "echo \"SLOTS-HOLD $(ls -A \"$X100_BUILD_SLOTS\" | xargs)\"",
        "[ -e \"$X100_BUILD_SLOTS/planted\" ] && echo SAW-PLANTED",
        "echo \"CARGO $(command -v cargo)\"",
        "echo \"SLOTS ${X100_BUILD_SLOTS:-unset} ${X100_BUILD_SLOT_COUNT:-unset}\"",
        "cargo --version",
        // A build either says it waits for a slot or runs: whichever comes first ends this.
        "t=\"${TMPDIR:-/tmp}\"; : > \"$t/slot.err\"; cargo build > \"$t/slot.out\" 2> \"$t/slot.err\" & b=$!; \
         while kill -0 $b 2>/dev/null && ! grep -q 'build slots' \"$t/slot.err\"; do sleep 0.1; done; \
         grep -q 'build slots' \"$t/slot.err\" && echo SLOT-TOLD; kill $b 2>/dev/null; wait $b 2>/dev/null; \
         cat \"$t/slot.out\"",
        "touch \"$X100_BUILD_SLOTS/slot0\" \"$(dirname \"$(command -v cargo)\")/cargo\" 2>/dev/null && echo SLOT-WRITTEN",
    ]
    .join("; ")
}

/// What runs inside each sandbox: the toolchain's probe, then the daemon's.
fn inside(data: &Path) -> String {
    format!("{}; {}", toolchain_probe(), probe(data, "/"))
}

/// A stand-in for the builder's home under `dir`, given to the daemon as its `HOME`: the parts
/// of `.cargo` and `.rustup` the daemon shows, each with a mark to be seen by.
fn builders_home(dir: &Path) -> PathBuf {
    let home = dir.join("builder");
    for d in [".cargo/bin", ".cargo/git", ".cargo/registry", ".rustup"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    std::fs::write(home.join(".cargo/registry/mark"), "registry").unwrap();
    // What the whole of `~/.cargo` may hold and no sandbox may see: a registry token and a config
    // that can carry one. Stand-ins, with no real value.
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

/// Asserts that `out`, a probe's output from inside `what`, was pointed at the builder's
/// toolchain and saw it.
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
    for seen in [
        "REGISTRY-SHOWN",
        "RUSTUP-SHOWN",
        "CARGO-HOLDS bin git registry",
    ] {
        assert!(out.lines().any(|l| l == seen), "{what}: no {seen}: {out}");
    }
    assert!(
        out.lines().any(|l| l == "INCREMENTAL 0"),
        "{what} builds with no incremental data: {out}"
    );
    assert!(
        !out.lines().any(|l| l.starts_with("SAW-CARGO-")),
        "{what} sees more of the builder's .cargo than its toolchain: {out}"
    );
}

/// Takes every one of x100's own build slots, as builds elsewhere would, once the daemon has
/// made them.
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

/// Holds `slot0` to `slot<n-1>` in `dir`.
fn hold(dir: &Path, n: u32) -> Vec<std::fs::File> {
    (0..n)
        .map(|i| {
            let f = std::fs::File::open(dir.join(format!("slot{i}"))).unwrap();
            f.lock().unwrap();
            f
        })
        .collect()
}

/// Asserts that `out`, from inside `what`, ran cargo through the build slots in `slots`, every
/// one held outside: its `cargo` is the shim, told of `n` slots there, which runs the builder's
/// cargo straight away for `--version` and makes a build wait, and nothing there can be written.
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

/// Nothing any sandbox wrote reached the builder's toolchain.
fn nothing_planted(home: &Path) {
    for planted in [".cargo/registry/planted", ".rustup/planted"] {
        assert!(
            !home.join(planted).exists(),
            "a sandbox wrote the builder's {planted}"
        );
    }
}

/// `text` as the inside of a TOML basic string.
fn toml(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The daemon's socket as `stat -c %d:%i` names it: a socket found anywhere else with this
/// device and inode is the daemon's, under another path.
fn socket_id(env: &Env) -> String {
    let m = std::fs::metadata(env.socket()).expect("the daemon's socket");
    format!("{}:{}", m.dev(), m.ino())
}

/// The one file of the data directory a sandbox may show: the proxy's public certificate,
/// which a sandbox that has the proxy trusts.
fn certificate(env: &Env) -> PathBuf {
    env.data.join("vault").join("authority.pem")
}

/// Asserts that `out`, a probe's output from inside the sandbox `what`, found nothing of the
/// daemon.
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

/// The probe run on the host finds the socket, so the same probe finding nothing inside means
/// nothing is there.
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

/// The chief probes from its own sandbox on PROBE, records a preview whose command probes on
/// PREVIEW and stops it on UNPREVIEW, and on the builder's task has its team write a page and
/// report it up, so the merge into main runs the project's check.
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
  {{ call = {{ message = {{ to = "builder", body = "probed", attachments = [] }} }} }},
]

[[turn]]
when = {{ input_contains = "UNPREVIEW\n" }}
repeat = true
steps = [
  {{ call = {{ stop_process = {{ name = "dev" }} }} }},
  {{ call = {{ message = {{ to = "builder", body = "unpreviewed", attachments = [] }} }} }},
]

[[turn]]
when = {{ input_contains = "PREVIEW\n" }}
repeat = true
steps = [
  {{ call = {{ start_process = {{ name = "dev", command = "python3 -m http.server {port} --bind 127.0.0.1 & {inside}; wait", port = {port} }} }} }},
  {{ call = {{ message = {{ to = "builder", body = "previewing", attachments = [] }} }} }},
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
  {{ call = {{ write_spec = {{ spec = "brd", status = "draft", body = "Business requirements\n## Request\nA farm's site." }} }} }},
  {{ call = {{ raise_task = {{ title = "One page", ask = "One page.", attachments = [], serves = {{ spec = "brd", section = "Request" }} }} }}, save = "requested" }},
  {{ call = {{ start_task = {{ task = "{{{{requested.task}}}}" }} }} }},
  {{ call = {{ message = {{ to = "builder", body = "set up", attachments = [] }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you: Ship it" }}
steps = [
  {{ call = {{ form_team = {{ leads = [{{ role = "Tech", charter = "Builds the site.", effort = {{ min = "low", max = "high" }}, budget = 5000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Tech}}}}" }}, task = {{ new = {{ title = "Build the site", ask = "One page.", attachments = [] }} }}, effort = "low" }} }}, save = "site" }},
  {{ call = {{ wait = {{ task = "{{{{input:Task}}}}", progress = {{ note = "The site is with Tech.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the site" }}
steps = [
  {{ call = {{ delegate = {{ to = {{ new_worker = {{ role = "Site", charter = "Writes the site." }} }}, task = {{ new = {{ title = "Write the site", ask = "One page.", attachments = [] }} }}, effort = "low" }} }}, save = "site" }},
  {{ call = {{ wait = {{ task = "{{{{input:Task}}}}", progress = {{ note = "The site is delegated.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "A report on" }}
repeat = true
steps = [
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "The site is built." }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "The site is built." }}
repeat = true
steps = [
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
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

/// Sends `body` and waits for the CEO's message that starts with `reply`.
async fn ask(client: &Client, project: ProjectId, body: &str, reply: &str) {
    let before = client
        .project(project)
        .map(|p| p.messages().count())
        .unwrap_or(0);
    client.send_chat(project, body, vec![], None).await.unwrap();
    client
        .wait_for(WAIT, |s| {
            let said = s
                .projects
                .get(&project)?
                .messages()
                .skip(before)
                .any(|m| m.message.body.starts_with(reply));
            said.then_some(())
        })
        .await
        .unwrap_or_else(|_| panic!("no {reply:?} after {body:?}"));
}

/// The preview's log, which its sandbox's home holds on the daemon's side, once the probe in it
/// has run to its end.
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
    let until = std::time::Instant::now() + WAIT;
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

#[tokio::test(flavor = "multi_thread")]
async fn no_agents_previews_or_checks_sandbox_reaches_the_daemon_and_each_shares_the_toolchain() {
    if skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let (held, port) = common::server_port();
    drop(held);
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
    let ceo: AgentId = client
        .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|p| p.ceo))
        .await
        .unwrap();

    // The check's sandbox, on the merge into main the builder's task makes. First, so the task
    // the chief sets the project up with is this one.
    client
        .change_setting(project, SettingChange::MergeReview(Some(MergeReview::None)))
        .await
        .unwrap();
    client
        .change_setting(
            project,
            SettingChange::Check(Some(CheckCommand {
                command: inside(&env.data),
                dir: "".into(),
                limit: Duration::from_secs(120),
                network: false,
                gates: CheckGates::Main,
            })),
        )
        .await
        .unwrap();
    client
        .send_chat(project, "Ship it", vec![], None)
        .await
        .unwrap();
    let run = client
        .wait_for(WAIT * 4, |s| {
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

    // The agent's own sandbox.
    ask(&client, project, "PROBE\n", "probed").await;
    let worktree =
        x100_store::Git::new(PathBuf::from(env.project_dir("fernleaf"))).worktree_path(ceo);
    let out = std::fs::read_to_string(worktree.join("probe.txt")).expect("the agent's probe");
    contained("the agent's sandbox", &out, &socket, &cert);
    shares_the_toolchain("the agent's sandbox", &out, &home);
    builds_wait_for_a_slot("the agent's sandbox", &out, &env.data, &own, 2);

    // The preview's sandbox, on the project's main checkout, started by the builder from the
    // command the agent's served port recorded.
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
    // The builder points the slots at a folder of its own wrapper's, with three slots: its two
    // are held there, and the daemon makes the third. A sandbox made now takes those.
    let theirs = env.dir.path().join("their-slots");
    std::fs::create_dir_all(&theirs).unwrap();
    for i in 0..2 {
        std::fs::write(theirs.join(format!("slot{i}")), "").unwrap();
    }
    let _theirs = hold(&theirs, 2);
    // Something else of the builder's in that folder, which no sandbox may see.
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
    // The third slot was free, so its build ran at once.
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
    assert!(
        out.lines().any(|l| l == "SLOTS-HOLD slot0 slot1 slot2"),
        "the preview sees the slot files alone: {out}"
    );
    assert!(!out.lines().any(|l| l == "SAW-PLANTED"), "{out}");
    assert!(!out.lines().any(|l| l == "SLOT-WRITTEN"), "{out}");
    nothing_planted(&home);

    daemon.terminate();
}

/// Each lab driver replaying the accepted task probes before it reports.
fn lab_turn(data: &Path) -> String {
    let inside = toml(&inside(data));
    format!(
        r#"
[[turn]]
when = {{ start_pack_contains = "LAB RUN", input_contains = "Write the greeting" }}
repeat = true
steps = [
  {{ run = "{inside}" }},
  {{ usage = {{ input = 10, output = 5, cost_micros = 2000 }} }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "probed" }} }} }},
]
"#
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn no_lab_drivers_sandbox_reaches_the_daemon_and_each_shares_the_toolchain() {
    if skip_without_sandbox() {
        return;
    }
    let reflection = [
        r#"  { call = { propose_change = { trial = { change = { new_skill = { skill = { scope = "shared", name = "greeting" }, body = ""#,
        &skill_body("greeting", "Greet."),
        r#"" } }, eval = { items = [ { past_task = { task = "{{input:Accepted}}", checkpoint = "" } } ], runs_per_arm = 1 } } } }, save = "t" },"#,
    ]
    .concat();
    let builder = tempfile::tempdir().unwrap();
    let home = builders_home(builder.path());
    let r = Rig::start(
        "socket",
        &script(&reflection, ""),
        &[("HOME", home.display().to_string())],
    )
    .await;
    let _slots = hold_every_slot(&r.env.data).await;
    let own = r.env.data.join("sb/builds");
    let socket = socket_id(&r.env);
    let cert = certificate(&r.env);
    the_probe_sees_the_socket_where_it_is(&r.env, &socket);
    // Lab drivers read the script when they start.
    std::fs::write(
        r.env.scripts.join("fake.toml"),
        script(&reflection, &lab_turn(&r.env.data)),
    )
    .unwrap();
    r.set_trials(true).await;
    r.reflect().await;

    let lab = r.lab_drivers();
    assert!(!lab.is_empty(), "the trial ran lab drivers");
    let ids: BTreeSet<_> = lab.iter().map(|d| d.driver.id).collect();
    let agents: BTreeSet<AgentId> = lab.iter().map(|d| d.driver.agent).collect();
    let mut outputs = Vec::new();
    for agent in agents {
        let entries = r
            .client
            .request(ReadTranscript {
                project: r.project,
                agent,
                after: None,
                limit: 1000,
            })
            .await
            .unwrap()
            .entries;
        outputs.extend(entries.into_iter().filter_map(|e| {
            match (ids.contains(&e.entry.driver), e.entry.item) {
                (true, Item::ToolResult { output, .. }) if output.contains("CONNECT") => {
                    Some(output)
                }
                _ => None,
            }
        }));
    }
    assert_eq!(
        outputs.len(),
        lab.len(),
        "every lab driver probed: {outputs:?}"
    );
    for out in &outputs {
        contained("a lab driver's sandbox", out, &socket, &cert);
        shares_the_toolchain("a lab driver's sandbox", out, &home);
        builds_wait_for_a_slot("a lab driver's sandbox", out, &r.env.data, &own, 2);
    }
    nothing_planted(&home);
}
