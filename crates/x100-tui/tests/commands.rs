mod common;

use std::process::{Command, Output, Stdio};

use common::*;
use x100_core::action::{ActionState, AskMeAbout};
use x100_core::project::SettingChange;
use x100_proto::{ChangeProjectSetting, ListProjects};

const X100: &str = env!("CARGO_BIN_EXE_x100");

fn x100(run: &Run, args: &[&str]) -> Output {
    Command::new(X100)
        .arg("--socket")
        .arg(run.daemon.socket())
        .args(args)
        .env_remove("X100_PROJECT")
        .stdin(Stdio::null())
        .output()
        .expect("x100 runs")
}

fn pipeline(run: &Run, script: &str) -> Output {
    Command::new("bash")
        .arg("-c")
        .arg(format!(
            "set -o pipefail; x100() {{ \"$X100\" --socket \"$SOCK\" \"$@\"; }}; {script}"
        ))
        .env("X100", X100)
        .env("SOCK", run.daemon.socket())
        .env("BRIEF", BRIEF)
        .env_remove("X100_PROJECT")
        .stdin(Stdio::null())
        .output()
        .expect("bash runs")
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("exited")
}

#[test]
fn a_pipeline_makes_a_project_talks_to_its_lead_and_reads_the_log() {
    let run = Run::start();
    run.long_waits();
    let made = x100(&run, &["new", "--name", "Fernleaf"]);
    assert_eq!(code(&made), 0, "{}", err(&made));
    let id = out(&made).trim().to_owned();
    let project: x100_core::id::ProjectId = id.parse().expect("a project id on stdout");
    let dir = run.rt.block_on(code_dir(&run.client, project));
    commit_files(&dir, &[("specs/brief.md", FERNLEAF_SPEC)], "The brief");
    let o = pipeline(
        &run,
        &format!(
            "printf '%s' \"$BRIEF\" | x100 send --project {id} - >/dev/null \
             && x100 chat --project {id} -f --until 'Forest greens' --timeout 60"
        ),
    );
    assert_eq!(code(&o), 0, "{}", err(&o));
    let chat = out(&o);
    let rows: Vec<Vec<&str>> = chat.lines().map(|l| l.split('\t').collect()).collect();
    assert!(rows.iter().all(|r| r.len() == 3), "{chat}");
    assert_eq!(rows[0][1], "you");
    assert!(
        rows[0][2].starts_with("Launch Fernleaf\\nA landing page"),
        "{chat}"
    );
    let last = rows.last().unwrap();
    assert_eq!(
        (last[1], last[2]),
        ("lead", "Forest greens or ocean blues?")
    );

    run.settle(project);
    let p = run.client.project(project).expect("the project");
    assert_eq!(p.project().unwrap().name(), "Fernleaf");

    let all = x100(&run, &["log", "--project", &id, "--all", "--raw"]);
    assert_eq!(code(&all), 0, "{}", err(&all));
    let log = out(&all);
    let seqs: Vec<u64> = log
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            assert_eq!(f.len(), 4, "{l}");
            f[0].parse().unwrap()
        })
        .collect();
    let settled = p.seq().unwrap().0;
    let want = *seqs.last().unwrap();
    assert!(want >= settled, "{want} < {settled}");
    assert_eq!(seqs, (1..=want).collect::<Vec<_>>());
    let compact = out(&x100(&run, &["log", "--project", &id, "--all"]));
    let comment = compact
        .lines()
        .find(|line| line.contains("Which framework is the site on?"))
        .expect("the original comment is visible");
    assert!(comment.contains("\tProduct\tCommented on T-"), "{comment}");
    assert!(
        comment.contains("low risk, by rule") && comment.contains("[tool.routine]"),
        "{comment}"
    );
    assert!(!compact.contains("Completed: comment on") && !compact.contains("wants to comment on"));
    assert!(log.contains("Product wants to comment on") && log.contains("Carried out: comment on"));
    assert!(log.contains("Which framework is the site on?"));

    let few = out(&x100(&run, &["log", "--project", &id, "-n", "3", "--raw"]));
    let few: Vec<u64> = few
        .lines()
        .map(|l| l.split('\t').next().unwrap().parse().unwrap())
        .collect();
    assert_eq!(few.len(), 3);
    assert!(
        few[0] + 1 == few[1] && few[1] + 1 == few[2] && few[2] >= want,
        "{few:?}"
    );

    let early = pipeline(&run, &format!("x100 log --project {id} --all | head -2"));
    assert_eq!(code(&early), 0, "{}", err(&early));
    assert_eq!(out(&early).lines().count(), 2);
    let seen = x100(
        &run,
        &[
            "log",
            "--project",
            &id,
            "-f",
            "--housekeeping",
            "--until",
            "tokens for a turn",
            "--timeout",
            "30",
        ],
    );
    assert_eq!(code(&seen), 0, "{}", err(&seen));
    let never = x100(
        &run,
        &[
            "log",
            "--project",
            &id,
            "-f",
            "--until",
            "no such line",
            "--timeout",
            "1",
        ],
    );
    assert_eq!(code(&never), 4);

    let list = out(&x100(&run, &["projects"]));
    let f: Vec<&str> = list.trim_end().split('\t').collect();
    assert_eq!(f[0], id);
    assert_eq!(f[1], "Fernleaf");
    assert_eq!(f[2], p.agent_count().to_string());
    assert!(f[3] == "live" || f[3] == "idle");
    let chat_again = x100(&run, &["chat"]);
    assert_eq!(code(&chat_again), 0);
    assert_eq!(
        out(&chat_again).lines().count(),
        run.client.project(project).unwrap().chat().len()
    );

    let sent = pipeline(
        &run,
        &format!("printf 'Forest greens' | x100 send --project {id} -"),
    );
    assert_eq!(code(&sent), 0, "{}", err(&sent));
    let message = out(&sent).trim().to_owned();
    let m = run
        .rt
        .block_on(run.client.wait_for(WAIT, |s| {
            s.projects
                .get(&project)?
                .messages()
                .find(|m| m.message.id.to_string() == message)
                .cloned()
        }))
        .expect("the daemon holds it");
    assert_eq!(m.message.body, "free-form: Forest greens");
    assert!(m.message.in_reply_to.is_some(), "it answered the question");

    let mut follower = Command::new(X100)
        .arg("--socket")
        .arg(run.daemon.socket())
        .args([
            "log",
            "--project",
            &id,
            "-n",
            "0",
            "-f",
            "--until",
            "Follow me",
            "--timeout",
            "30",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("x100 runs");
    let until = std::time::Instant::now() + WAIT;
    let under = run.client.project(project).unwrap().roots()[0].task.id;
    let status = loop {
        run.rt
            .block_on(run.client.comment(
                project,
                x100_core::comment::Target::Task(under),
                "Follow me",
                None,
            ))
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        if let Some(status) = follower.try_wait().unwrap() {
            break status;
        }
        assert!(
            std::time::Instant::now() < until,
            "the follower never ended"
        );
    };
    let mut printed = String::new();
    std::io::Read::read_to_string(&mut follower.stdout.take().unwrap(), &mut printed).unwrap();
    assert!(status.success(), "{status:?}");
    let last = printed.lines().last().expect("a line");
    assert!(
        last.contains("Follow me") && last.split('\t').count() == 4,
        "{printed}"
    );
}

#[test]
fn exit_codes_say_how_a_command_ended() {
    let run = Run::start();
    run.long_waits();
    let usage = x100(&run, &["frobnicate"]);
    assert_eq!(code(&usage), 2);
    assert!(err(&usage).contains("no command frobnicate"));
    assert_eq!(code(&x100(&run, &["send"])), 2);
    let none = x100(&run, &["send", "hello"]);
    assert_eq!(code(&none), 1);
    assert!(err(&none).contains("no project"), "{}", err(&none));
    let gone = Command::new(X100)
        .args([
            "--socket",
            "/nonexistent/x100-test/x100d.sock",
            "--connect-timeout",
            "1",
            "projects",
        ])
        .output()
        .unwrap();
    assert_eq!(code(&gone), 3, "{}", err(&gone));
    let a = out(&x100(&run, &["new", "--name", "Fernleaf"]));
    let b = out(&x100(&run, &["new", "--name", "Fernleaf"]));
    assert_ne!(a, b);
    let which = x100(&run, &["chat"]);
    assert_eq!(code(&which), 2);
    assert!(err(&which).contains("--project"));
    let missing = x100(
        &run,
        &[
            "approve",
            "act_01M74XBRM0TJ9RTX4RWHN7NK5C",
            "--project",
            a.trim(),
        ],
    );
    assert_eq!(code(&missing), 1, "{}", err(&missing));
    assert_eq!(
        out(&x100(&run, &["help"])).lines().next().unwrap(),
        "usage: x100 [--socket PATH] [--daemon PATH] [--connect-timeout SECS] [COMMAND]"
    );
}

#[test]
fn held_actions_are_listed_and_decided_from_the_command_line() {
    let run = Run::start();
    let project = run.fernleaf_project();
    run.rt
        .block_on(run.client.request(ChangeProjectSetting {
            project,
            change: SettingChange::AskMeAbout(AskMeAbout::EveryDecision),
        }))
        .unwrap();
    let id = project.to_string();
    let sent = x100(&run, &["send", "--project", &id, BRIEF]);
    assert_eq!(code(&sent), 0, "{}", err(&sent));
    run.rt
        .block_on(run.client.wait_for(WAIT, |s| {
            (s.projects.get(&project)?.held_actions().count() == 2).then_some(())
        }))
        .expect("two actions wait");

    let listed = out(&x100(&run, &["actions", "--project", &id]));
    let rows: Vec<Vec<&str>> = listed.lines().map(|l| l.split('\t').collect()).collect();
    assert_eq!(rows.len(), 2, "{listed}");
    assert!(
        rows.iter().all(|r| r.len() == 4 && r[1] == "Lead"),
        "{listed}"
    );
    let p = run.caught_up(project);
    let held: Vec<String> = p.held_actions().map(|a| a.action.id.to_string()).collect();
    assert!(rows.iter().all(|r| held.contains(&r[0].to_owned())));

    let approved = x100(&run, &["approve", rows[0][0], "--project", &id]);
    assert_eq!(code(&approved), 0, "{}", err(&approved));
    assert_eq!(out(&approved).trim(), format!("{}\tapproved", rows[0][0]));
    let denied = x100(&run, &["deny", rows[1][0], "--project", &id]);
    assert_eq!(code(&denied), 0, "{}", err(&denied));
    let p = run.caught_up(project);
    let state = |s: &str| {
        p.actions()
            .find(|a| a.action.id.to_string() == s)
            .unwrap()
            .state
    };
    assert_eq!(state(rows[1][0]), ActionState::Denied);
    assert!(matches!(
        state(rows[0][0]),
        ActionState::Approved | ActionState::CarriedOut
    ));
    assert_eq!(
        code(&x100(&run, &["deny", rows[1][0], "--project", &id])),
        1
    );
}

#[test]
fn new_takes_its_first_message_from_a_pipe_and_prints_the_project_id() {
    let run = Run::start();
    run.long_waits();
    let o = pipeline(
        &run,
        "printf 'Hello there' | x100 new --name Greetings - | xargs -I{} \"$X100\" --socket \"$SOCK\" chat --project {} -f --until 'Hello there' --timeout 30",
    );
    assert_eq!(code(&o), 0, "{}", err(&o));
    let line = out(&o);
    let f: Vec<&str> = line.trim_end().split('\t').collect();
    assert_eq!((f[1], f[2]), ("you", "Hello there"));
    let listed = run
        .rt
        .block_on(run.client.request(ListProjects {}))
        .expect("the projects")
        .projects;
    assert_eq!(listed.len(), 1);
    let p = run.caught_up(listed[0].project);
    assert!(p.messages().any(|m| m.message.body == "Hello there"));
    let list = out(&x100(&run, &["projects"]));
    assert_eq!(list.lines().count(), 1);
    let fields: Vec<&str> = list.trim_end().split('\t').collect();
    assert_eq!(fields[0], listed[0].project.to_string());
    assert_eq!(fields[1], "Greetings");
    assert_eq!(fields[2], p.agent_count().to_string());
}

#[test]
fn skills_can_be_listed_read_and_written_from_the_command_line() {
    let run = Run::start();
    let project = run.fernleaf_project();
    let id = project.to_string();

    let listed = x100(&run, &["skills"]);
    assert_eq!(code(&listed), 0, "{}", err(&listed));
    let listed_out = out(&listed);
    for builtin in [
        "executive-summary",
        "build-and-verify",
        "design",
        "brand-kit",
        "brand-voice",
    ] {
        assert!(
            listed_out.contains(&format!("{builtin}\tlibrary\t")),
            "missing {builtin} in:\n{listed_out}"
        );
    }

    let read_out = x100(&run, &["skills", "read", "brand-kit"]);
    assert_eq!(code(&read_out), 0, "{}", err(&read_out));
    assert!(out(&read_out).contains("name: brand-kit"));

    let override_body = "---\nname: design\ndescription: Project design rules.\nversion: 1\n---\n\nProject override body.\n";
    let written = x100(
        &run,
        &[
            "skills",
            "write",
            "design",
            "--scope",
            "project",
            "--project",
            &id,
            "--",
            override_body,
        ],
    );
    assert_eq!(code(&written), 0, "{}", err(&written));
    let write_line = out(&written);
    let rev = write_line.trim().split('\t').nth(2).unwrap().to_owned();
    assert!(!rev.is_empty());

    let project_list = x100(&run, &["skills", "--project", &id]);
    assert_eq!(code(&project_list), 0, "{}", err(&project_list));
    let project_out = out(&project_list);
    assert!(
        project_out.contains("design\tproject\t") && project_out.contains("shadows:library"),
        "{project_out}"
    );

    let stale = x100(
        &run,
        &[
            "skills",
            "write",
            "design",
            "--scope",
            "project",
            "--project",
            &id,
            "--base-revision",
            "0000000000000000000000000000000000000000",
            "--",
            "---\nname: design\ndescription: Stale.\nversion: 1\n---\n\nStale.\n",
        ],
    );
    assert_eq!(code(&stale), 1, "{}", out(&stale));

    let updated = x100(
        &run,
        &[
            "skills",
            "write",
            "design",
            "--scope",
            "project",
            "--project",
            &id,
            "--base-revision",
            &rev,
            "--",
            "---\nname: design\ndescription: Updated project design rules.\nversion: 1\n---\n\nUpdated.\n",
        ],
    );
    assert_eq!(code(&updated), 0, "{}", err(&updated));

    let read_project = x100(&run, &["skills", "read", "design", "--project", &id]);
    assert_eq!(code(&read_project), 0, "{}", err(&read_project));
    assert!(out(&read_project).contains("Updated."));
}

const SCRIPT: &str = r#"
[harness]
name = "fake-quiet"

[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
repeat = true
steps = [{ text = "ready" }]
"#;

#[test]
fn a_machine_is_added_by_its_fingerprint_and_a_project_is_let_use_it() {
    let folder = tempfile::tempdir().unwrap();
    let there = x100_remote::standin::Standin::in_folder(folder.path());
    let programs = there.programs_folder().display().to_string();
    let run = Run::scripted(SCRIPT, &[("X100_SSH_PROGRAMS", programs)]);
    let done = |args: &[&str]| {
        let o = x100(&run, args);
        assert_eq!(code(&o), 0, "{args:?}: {}", err(&o));
        out(&o)
    };
    let project = done(&["new", "--name", "Fernleaf"]).trim().to_owned();

    let scanned = done(&["machines", "scan", "mac-mini"]);
    let fingerprint = scanned.trim().split('\t').nth(1).unwrap().to_owned();
    assert!(fingerprint.starts_with("SHA256:"), "{scanned}");
    let unseen = x100(&run, &["machines", "add", "mac", "mac-mini"]);
    assert_eq!(code(&unseen), 1);
    assert!(err(&unseen).contains(&fingerprint), "{}", err(&unseen));
    assert!(err(&unseen).contains("Nothing is trusted yet"));
    let other = [
        "machines",
        "add",
        "mac",
        "mac-mini",
        "--fingerprint",
        "SHA256:x",
    ];
    assert_eq!(code(&x100(&run, &other)), 1);
    assert_eq!(done(&["machines"]).lines().count(), 1);

    let add = [
        "machines",
        "add",
        "mac",
        "mac-mini",
        "--fingerprint",
        &fingerprint,
    ];
    let id = done(&add).trim().to_owned();
    assert!(done(&["machines", "probe", "mac"]).contains("Reachable"));
    let listed = done(&["machines"]);
    let row = listed.lines().find(|l| l.starts_with("mac\t")).unwrap();
    let fields: Vec<&str> = row.split('\t').collect();
    assert_eq!((fields[1], fields[3]), ("mac-mini", "Medium risk"));
    assert_eq!((fields[4], fields[5]), (fingerprint.as_str(), id.as_str()));

    let grant = [
        "environments",
        "add",
        "mac-build",
        "--machine",
        "mac",
        "--purpose",
        "development",
        "--workdir",
        "work",
        "--project",
        &project,
    ];
    let environment = done(&grant).trim().to_owned();
    let environments = done(&["environments", "--project", &project]);
    let want = format!("mac-build\tdevelopment\tmac:work\t{environment}");
    assert!(environments.lines().any(|l| l == want), "{environments}");

    there.change_host_key();
    assert!(done(&["machines", "probe", "mac"]).contains("host key changed"));
    let renewed = done(&["machines", "scan", "mac-mini"]);
    let renewed = renewed.trim().split('\t').nth(1).unwrap().to_owned();
    done(&["machines", "confirm", "mac", "--fingerprint", &renewed]);
    assert!(done(&["machines", "probe", "mac"]).contains("Reachable"));
    assert_eq!(
        done(&["machines", "floor", "mac", "high"]),
        "mac\tHigh risk\n"
    );
    done(&["environments", "remove", "mac-build", "--project", &project]);
    done(&["machines", "remove", "mac"]);
    assert_eq!(done(&["machines"]).lines().count(), 1);
    assert_eq!(there.wrong_calls(), Vec::<String>::new());
}

#[test]
fn a_send_to_another_conversation_leaves_primary_questions_open() {
    let run = Run::scripted(
        include_str!("../../x100-orch/tests/scripts-single/questions.toml"),
        &[],
    );
    let command = |args: &[&str]| {
        let result = x100(&run, args);
        assert_eq!(code(&result), 0, "{args:?}: {}", err(&result));
        out(&result)
    };
    let made = command(&["new", "--name", "Conversations"]);
    let project = made.trim().parse().unwrap();
    run.rt.block_on(seed_request(&run.client, project));
    assert!(command(&["conversations"]).is_empty());
    command(&["send", "Ask me three things"]);
    command(&[
        "chat",
        "-f",
        "--until",
        "Restart on current main?",
        "--timeout",
        "60",
    ]);
    let root = command(&["send", "--conversation", "new", "A second topic"]);
    let root = root.trim();
    let follow = command(&["send", "--conversation", root, "2"]);
    let listed = command(&["conversations"]);
    let ids: Vec<_> = listed
        .lines()
        .map(|l| l.split_once('\t').unwrap().0)
        .collect();
    assert_eq!(ids, ["primary", root]);
    let unrelated = x100(
        &run,
        &[
            "chat",
            "--conversation",
            root,
            "--until",
            "Ask me three things",
        ],
    );
    assert_eq!(code(&unrelated), 4, "{}", out(&unrelated));
    let chat = command(&["chat", "--conversation", root, "--until", "A second topic"]);
    assert!(chat.contains("\tyou\tA second topic"), "{chat}");
    assert!(!chat.contains("Ask me three things"), "{chat}");
    let chat = command(&["chat", "--conversation", root]);
    assert!(chat.lines().any(|l| l.ends_with("\tyou\t2")), "{chat}");
    let all = command(&["chat"]);
    assert!(all.contains(&format!("\tyou\t[{root}] 2")), "{all}");
    let primary = command(&["chat", "--conversation", "primary"]);
    assert!(primary.contains("Ask me three things"), "{primary}");
    assert!(!primary.contains("A second topic"), "{primary}");
    run.settle(project);
    let p = run.caught_up(project);
    let m = &p.message(follow.trim().parse().unwrap()).unwrap().message;
    assert_eq!(m.thread, Some(root.parse().unwrap()));
    assert_eq!(m.in_reply_to, None);
    let asked = [
        "Which revoke case comes first?",
        "Is the disk alert still on?",
        "Restart on current main?",
    ];
    let primary_open: Vec<String> = p
        .open_questions()
        .filter(|q| q.message.thread.is_none())
        .map(|q| q.message.body.clone())
        .collect();
    assert_eq!(primary_open, asked);
    assert_eq!(
        code(&x100(&run, &["chat", "--conversation", follow.trim()])),
        1
    );
}

#[test]
fn a_release_pipeline_is_added_listed_and_cleared_from_the_command_line() {
    let run = Run::start();
    let project = run.fernleaf_project();
    let id = project.to_string();
    let listed = |run: &Run| out(&x100(run, &["pipeline", "--project", &id]));
    assert_eq!(listed(&run), format!("{id}\tnone\n"));
    let after = x100(
        &run,
        &["after-merge", "set", "--project", &id, "make install"],
    );
    assert_eq!(code(&after), 0, "{}", err(&after));
    let add = |args: &[&str]| {
        let mut all = vec!["pipeline", "add", "--project", id.as_str()];
        all.extend_from_slice(args);
        x100(&run, &all)
    };
    let ship = add(&["ship", "staging", "make ship"]);
    assert_eq!(code(&ship), 0, "{}", err(&ship));
    let release = add(&["--yes", "release", "production", "make release"]);
    assert_eq!(code(&release), 0, "{}", err(&release));
    let shown = listed(&run);
    let rows: Vec<Vec<&str>> = shown
        .lines()
        .map(|l| l.split('\t').skip(1).collect())
        .collect();
    assert_eq!(
        rows,
        vec![
            vec!["1", "after-merge", "development", "no", "make install"],
            vec!["2", "ship", "staging", "no", "make ship"],
            vec!["3", "release", "production", "yes", "make release"],
        ],
        "{shown}"
    );
    let bad = add(&["x", "preview", "make"]);
    assert_ne!(code(&bad), 0);
    assert!(err(&bad).contains("not preview"), "{}", err(&bad));
    let empty = add(&["blank", "staging", " "]);
    assert_ne!(code(&empty), 0, "{}", out(&empty));
    assert!(
        listed(&run).lines().count() == 3,
        "a refused stage is not kept"
    );
    let clear = x100(&run, &["pipeline", "clear", "--project", &id]);
    assert_eq!(code(&clear), 0, "{}", err(&clear));
    let after_clear: Vec<String> = listed(&run).lines().map(str::to_owned).collect();
    assert_eq!(after_clear.len(), 1);
    assert!(after_clear[0].contains("\t1\tafter-merge\t"));
}
