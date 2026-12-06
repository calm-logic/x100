//! The protocol against a daemon in this process: its limits, the methods one by one, and the
//! jobs clock. Raw sockets where the client library would hide what is being tested.

mod common;

use std::time::Duration;

use common::*;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use x100_client::{Change, Client, ClientError, Options};
use x100_core::event::ProjectEvent;
use x100_core::id::ProjectId;
use x100_core::message::{Message as ChatMessage, Route};
use x100_core::party::Actor;
use x100_proto::*;

struct Local {
    env: Env,
    handle: x100d::Handle,
    stop: x100d::Stop,
    task: Option<tokio::task::JoinHandle<x100d::Ended>>,
}

impl Local {
    async fn start(tweak: impl FnOnce(&mut x100d::Config)) -> Local {
        let env = Env::new();
        let mut config = env.config();
        tweak(&mut config);
        let daemon = x100d::Daemon::start(config)
            .await
            .expect("the daemon starts");
        let (handle, stop) = (daemon.handle(), daemon.stop_handle());
        let task = tokio::spawn(daemon.run());
        Local {
            env,
            handle,
            stop,
            task: Some(task),
        }
    }

    async fn client(&self) -> Client {
        let mut o = Options::new(self.env.socket(), "test");
        o.startup_timeout = WAIT;
        let client = Client::connect(o).await.unwrap();
        common::uncontained_if_no_sandbox(&client).await;
        client
    }

    async fn finish(mut self) {
        self.stop.now();
        self.task.take().unwrap().await.unwrap();
    }
}

fn rpc_code(e: ClientError) -> ErrorCode {
    match e {
        ClientError::Rpc(e) => e.code,
        other => panic!("not a protocol error: {other}"),
    }
}

/// A connection with no client library: lines in, lines out.
struct Raw {
    lines: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    write: tokio::net::unix::OwnedWriteHalf,
    next: u64,
}

impl Raw {
    async fn connect(env: &Env) -> Raw {
        let (r, write) = UnixStream::connect(env.socket())
            .await
            .unwrap()
            .into_split();
        Raw {
            lines: BufReader::new(r).lines(),
            write,
            next: 0,
        }
    }

    async fn send(&mut self, call: impl Into<Call>) -> Id {
        self.next += 1;
        let id = Id::Number(self.next);
        let line = Message::Request(Request {
            id: id.clone(),
            call: call.into(),
        })
        .to_line();
        self.write
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
        id
    }

    async fn read(&mut self) -> Option<Message> {
        let line = tokio::time::timeout(WAIT, self.lines.next_line())
            .await
            .expect("a line")
            .unwrap()?;
        Some(Message::parse(&line).expect("the daemon speaks the protocol"))
    }

    /// The response to `id`, collecting the notices before it.
    async fn answer(&mut self, id: &Id) -> (Response, Vec<Notice>) {
        let mut notices = Vec::new();
        loop {
            match self.read().await.expect("still connected") {
                Message::Response(r) if r.id.as_ref() == Some(id) => return (r, notices),
                Message::Notice(n) => notices.push(n),
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    async fn call<M: Method + Into<Call>>(&mut self, params: M) -> Result<M::Result, RpcError> {
        let id = self.send(params).await;
        self.answer(&id).await.0.into_result::<M>()
    }

    async fn hello(&mut self) {
        self.call(Hello {
            client: "raw".into(),
            protocol: PROTOCOL_VERSION,
            build: BUILD.into(),
            replace_if_idle: false,
        })
        .await
        .unwrap();
    }

    /// Sends a hello as another build would, whatever its shape, and reads the answer.
    async fn hello_as(&mut self, params: serde_json::Value) -> Response {
        let line =
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "hello", "params": params});
        self.write
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
        match self.read().await.expect("an answer") {
            Message::Response(r) => r,
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hello_comes_first_and_the_same_build_is_welcomed() {
    let d = Local::start(|_| {}).await;
    let mut raw = Raw::connect(&d.env).await;
    let early = raw.call(GetDaemon {}).await.unwrap_err();
    assert_eq!(early.code, ErrorCode::InvalidRequest);
    let welcome = raw
        .call(Hello {
            client: "raw".into(),
            protocol: PROTOCOL_VERSION,
            build: BUILD.into(),
            replace_if_idle: false,
        })
        .await
        .unwrap();
    assert_eq!(
        (welcome.protocol, welcome.build, welcome.pid),
        (PROTOCOL_VERSION, BUILD.into(), std::process::id())
    );
    raw.write.write_all(b"not json\n").await.unwrap();
    match raw.read().await.unwrap() {
        Message::Response(r) => assert_eq!(r.outcome.unwrap_err().code, ErrorCode::ParseError),
        other => panic!("{other:?}"),
    }
    raw.write.write_all(b"[]\n").await.unwrap();
    match raw.read().await.unwrap() {
        Message::Response(r) => assert_eq!(r.outcome.unwrap_err().code, ErrorCode::InvalidRequest),
        other => panic!("{other:?}"),
    }
    d.finish().await;
}

/// A client of another build, the owner's of 2026-11-14 among them, is refused with the daemon's
/// welcome, which names its build, and the connection ends. Nothing else is read from it.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_of_another_build_is_told_this_daemons_build_and_the_connection_ends() {
    let d = Local::start(|_| {}).await;
    for theirs in [
        serde_json::json!({"client": "x100-app", "protocol": 1}),
        serde_json::json!({"client": "x100", "protocol": PROTOCOL_VERSION, "build": "000000000000"}),
        serde_json::json!({"protocol": PROTOCOL_VERSION + 1, "build": BUILD, "shape": "new"}),
    ] {
        let mut raw = Raw::connect(&d.env).await;
        let refused = raw.hello_as(theirs.clone()).await.outcome.unwrap_err();
        assert_eq!(refused.code, ErrorCode::UnsupportedProtocol, "{theirs}");
        assert!(
            refused
                .message
                .starts_with(&format!("this daemon is build {BUILD} and the client is")),
            "{}",
            refused.message
        );
        let welcome: Welcome = serde_json::from_value(*refused.data.unwrap()).unwrap();
        assert_eq!(
            (welcome.protocol, welcome.build.as_str()),
            (PROTOCOL_VERSION, BUILD)
        );
        assert!(raw.read().await.is_none(), "the connection is closed");
    }
    d.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_over_the_limit_is_refused_and_ends_the_connection() {
    let d = Local::start(|c| c.max_line = 4096).await;
    let mut raw = Raw::connect(&d.env).await;
    raw.hello().await;
    // Under the limit is fine.
    let ok = raw
        .call(UploadFile {
            project: ProjectId::from_u128(1),
            name: "a".into(),
            media_type: "text/plain".into(),
            data: Bytes(vec![1; 1000]),
        })
        .await;
    assert_eq!(
        ok.unwrap_err().code,
        ErrorCode::NotFound,
        "read and understood"
    );
    raw.write.write_all(&vec![b'x'; 10_000]).await.unwrap();
    raw.write.write_all(b"\n").await.unwrap();
    match raw.read().await.unwrap() {
        Message::Response(r) => assert_eq!(r.outcome.unwrap_err().code, ErrorCode::TooLarge),
        other => panic!("{other:?}"),
    }
    assert!(raw.read().await.is_none(), "the connection is closed");
    // Another connection is unaffected.
    let mut other = Raw::connect(&d.env).await;
    other.hello().await;
    d.finish().await;
}

fn big(body: usize) -> ChatMessage {
    ChatMessage {
        id: x100_core::id::MessageId::from_u128(rand_id()),
        route: Route::BuilderToCeo,
        body: "x".repeat(body),
        attachments: vec![],
        in_reply_to: None,
        question: None,
    }
}

fn rand_id() -> u128 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    u128::from(NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) << 64 | 7
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subscriber_that_lags_is_cut_off_and_resumes_without_a_gap() {
    let d = Local::start(|c| {
        c.queue_capacity = 8;
        c.lag_after = Duration::from_millis(300);
    })
    .await;
    let client = d.client().await;
    let project = create_project(&client, &d.env, "lag").await;
    let log = d.handle.project_log(project).unwrap();

    let mut raw = Raw::connect(&d.env).await;
    raw.hello().await;
    let sub = raw.call(Subscribe { resume: None }).await.unwrap();
    let mut state = sub.snapshot.unwrap().projects.remove(&project).unwrap();
    // The client reads nothing while a few megabytes of events pass: far more than the socket
    // buffers and the queue hold.
    for _ in 0..100 {
        let log = log.clone();
        tokio::task::spawn_blocking(move || {
            log.append(Actor::Builder, ProjectEvent::MessageSent(big(200_000)))
                .unwrap()
        })
        .await
        .unwrap();
    }
    let last = log.last().unwrap();
    // Long enough for the full queue to pass the limit and the cut to be made.
    tokio::time::sleep(Duration::from_secs(1)).await;

    let mut applied = state.seq().unwrap();
    let closed = loop {
        match raw.read().await.expect("still connected") {
            Message::Notice(Notice::Event(EventNotice::Project { envelope, .. })) => {
                state
                    .apply(&envelope)
                    .expect("in order, none missed before the cut");
                applied = envelope.seq;
            }
            Message::Notice(Notice::Closed(c)) => break c,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert_eq!(closed.because, ClosedBecause::Lagged);
    assert_eq!(closed.subscription, sub.subscription);
    assert!(applied < last, "it was cut off before the end");

    // Subscribing again with a cursor gives the rest, once, on the same connection.
    let cursor = Cursor {
        daemon: None,
        projects: [(project, applied)].into(),
    };
    let again = raw
        .call(Subscribe {
            resume: Some(cursor),
        })
        .await
        .unwrap();
    assert!(again.snapshot.is_none());
    while applied < last {
        match raw.read().await.expect("still connected") {
            Message::Notice(Notice::Event(EventNotice::Project {
                subscription,
                envelope,
                ..
            })) => {
                assert_eq!(subscription, again.subscription);
                state.apply(&envelope).expect("no gap and no repeat");
                applied = envelope.seq;
            }
            Message::Notice(_) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(state, log.state());
    d.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_created_later_is_followed_from_its_first_event() {
    let d = Local::start(|_| {}).await;
    let client = d.client().await;
    let mut changes = client.changes();
    let project = create_project(&client, &d.env, "late").await;
    // The client had no state for it, and applied its log from `Created`: no fold error, so the
    // state was never replaced.
    assert_eq!(
        client.project(project).unwrap().seq().map(|s| s.0 >= 1),
        Some(true)
    );
    while let Ok(c) = changes.try_recv() {
        assert_ne!(c, Change::Reset);
    }
    // A cursor that does not name the project reads it from the start.
    let mut raw = Raw::connect(&d.env).await;
    raw.hello().await;
    let id = raw
        .send(Subscribe {
            resume: Some(Cursor::default()),
        })
        .await;
    let (_, _) = raw.answer(&id).await;
    let mut seen = Vec::new();
    while seen.is_empty() {
        if let Message::Notice(Notice::Event(EventNotice::Project { envelope, .. })) =
            raw.read().await.unwrap()
        {
            seen.push(envelope.seq.0);
        }
    }
    assert_eq!(seen[0], 1);
    d.finish().await;
}

#[test]
fn every_method_is_real_and_listed_here() {
    // A method added to the protocol has to be added here, so nothing ships that answers nothing.
    let real = [
        "hello",
        "events.subscribe",
        "unsubscribe",
        "events.read",
        "transcript.read",
        "transcript.subscribe",
        // Shown through the daemon in `threads.rs`.
        "threads.list",
        "threads.read",
        "threads.search",
        "threads.subscribe",
        "terminal.read",
        "terminal.subscribe",
        "terminal.resize",
        "daemon.get",
        "daemon.set_setting",
        "projects.list",
        "projects.get",
        "projects.create",
        "projects.set",
        "projects.rename",
        "chat.send",
        "files.upload",
        "files.read",
        "files.remove",
        "jobs.cancel",
        "actions.decide",
        "agents.inbox",
        "agents.steer",
        "agents.waits",
        "drivers.start_pack",
        "drivers.stop",
        "agents.interrupt_turn",
        "agents.replace_driver",
        "daemon.set_clock",
        "machines.set_cap",
        "machines.room",
        "harnesses.rescan",
        "harnesses.release_window",
        "harnesses.connect",
        "harnesses.disconnect",
        "agents.set_budget",
        "agents.set_effort",
        "agents.set_appearance",
        "credentials.add",
        "credentials.replace",
        "credentials.set_scope",
        "credentials.remove",
        "decision_model.connect",
        "decision_model.disconnect",
        "decision_model.set_enabled",
        "projects.archive",
        "projects.delete",
        "integrations.list",
        "integrations.connect_homebox",
        "integrations.connect_github",
        "integrations.connect_gitlab",
        "integrations.disconnect",
        "integrations.homebox_projects",
        "projects.link_homebox",
        "projects.unlink_homebox",
        "projects.deploy",
        "projects.start_preview",
        "projects.stop_preview",
        "memories.list",
        "skills.list",
        "skills.write",
        "tasks.create",
        "tasks.update",
        "specs.create_document",
        "specs.create",
        "specs.update",
        "tasks.set_size",
        "tasks.review",
        "tasks.series",
        "tasks.times",
        "projects.reflect",
        "projects.set_objective",
        "comments.post",
        "projects.pause",
        "projects.resume",
        "projects.stop",
        "projects.start_again",
        "daemon.stop_everything",
        "team.revert",
        // R7's, shown through the daemon in `review.rs`.
        "merges.diff",
        "merges.send_back",
        "merges.check_again",
        // R16's, shown through the daemon in `access.rs`.
        "projects.revoke_access",
        // Shown through the daemon in `after_merge.rs`.
        "projects.run_after_merge",
        // Shown through the daemon in x100-mcp's `builder.rs`, with the CLI.
        "tasks.throughput",
        // Shown through the daemon in `environment_http.rs`.
        "environments.set_http",
        "environments.reconcile_http",
    ];
    let mut named: Vec<&str> = real.to_vec();
    named.sort_unstable();
    let mut all: Vec<&str> = METHODS.iter().map(|m| m.name).collect();
    all.sort_unstable();
    assert_eq!(named, all);
}

#[tokio::test(flavor = "multi_thread")]
async fn projects_files_tasks_and_settings_work_through_the_protocol() {
    use x100_core::project::SettingChange;
    let d = Local::start(|_| {}).await;
    let c = d.client().await;

    // Starting on a folder: a relative path, a missing folder and a folder twice are refused.
    for dir in ["relative".to_owned(), d.env.project_dir("missing")] {
        let bad = c
            .request(CreateProject {
                source: x100_proto::ProjectSource::Local { path: dir },
                settings: None,
            })
            .await
            .unwrap_err();
        assert_eq!(rpc_code(bad), ErrorCode::Rejected);
    }
    let project = create_project(&c, &d.env, "plants").await;
    let again = c
        .request(CreateProject {
            source: x100_proto::ProjectSource::Local {
                path: d.env.project_dir("plants"),
            },
            settings: None,
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(again), ErrorCode::Rejected);

    // A local project takes its folder name and can be renamed before the chief runs.
    let list = c.request(ListProjects {}).await.unwrap();
    assert_eq!(list.projects.len(), 1);
    let plants = std::fs::canonicalize(d.env.project_dir("plants")).unwrap();
    assert_eq!(
        (
            list.projects[0].name.as_deref(),
            list.projects[0].dir.as_deref(),
            list.projects[0].agents,
            list.projects[0].live
        ),
        (Some("plants"), Some(&*plants.to_string_lossy()), 1, false)
    );
    c.request(RenameProject {
        project,
        name: "Plants".into(),
    })
    .await
    .unwrap();
    let got = c.request(GetProject { project }).await.unwrap();
    // The client follows the log on its own, so compare once it has applied what the daemon
    // answered from.
    c.wait_for(WAIT, |s| {
        (s.projects.get(&project)?.seq() == got.seq()).then_some(())
    })
    .await
    .expect("the client reaches the daemon's answer");
    assert_eq!(got, c.project(project).unwrap());
    let missing = c
        .request(GetProject {
            project: ProjectId::from_u128(9),
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(missing), ErrorCode::NotFound);
    assert!(
        std::path::Path::new(&d.env.project_dir("plants"))
            .join(".git")
            .exists()
    );

    // Settings of the project and of the daemon.
    c.request(ChangeProjectSetting {
        project,
        change: SettingChange::Budget(x100_core::money::Money::from_dollars(7)),
    })
    .await
    .unwrap();
    c.wait_for(WAIT, |s| {
        (s.projects[&project].project()?.settings.budget
            == x100_core::money::Money::from_dollars(7))
        .then_some(())
    })
    .await
    .unwrap();
    let zero = c
        .request(SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::StallTimeout(Duration::ZERO),
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(zero), ErrorCode::Rejected);
    c.request(SetDaemonSetting {
        setting: x100_core::settings::DaemonSetting::StallTimeout(Duration::from_secs(90)),
    })
    .await
    .unwrap();
    let daemon = c.request(GetDaemon {}).await.unwrap();
    assert_eq!(daemon.settings().stall_timeout, Duration::from_secs(90));
    c.wait_for(WAIT, |s| {
        (s.daemon.settings().stall_timeout == Duration::from_secs(90)).then_some(())
    })
    .await
    .unwrap();

    // Files: upload, read, attach to a message, remove.
    let up = c
        .request(UploadFile {
            project,
            name: "sketch.png".into(),
            media_type: "image/png".into(),
            data: Bytes(vec![1, 2, 3]),
        })
        .await
        .unwrap();
    assert_eq!((up.file.size, up.file.attached_to), (3, None));
    let read = c
        .request(ReadFile {
            project,
            file: up.file.id,
        })
        .await
        .unwrap();
    assert_eq!(read.data, Bytes(vec![1, 2, 3]));
    let ghost = x100_core::id::FileId::from_u128(5);
    let no = c
        .send_chat(project, "b", vec![ghost], None)
        .await
        .unwrap_err();
    assert_eq!(rpc_code(no), ErrorCode::NotFound);
    c.send_chat(
        project,
        "A site for plants.\nWith a waitlist.",
        vec![up.file.id],
        None,
    )
    .await
    .unwrap();
    // The scripted CEO replies to the message with its attachment and opens no task.
    let s = c
        .wait_for(WAIT, |s| {
            let p = &s.projects[&project];
            p.messages()
                .any(|m| m.message.route == Route::CeoToBuilder)
                .then(|| p.clone())
        })
        .await
        .unwrap();
    assert_eq!(s.tasks().count(), 0);
    let reply = s
        .messages()
        .find(|m| m.message.route == Route::CeoToBuilder)
        .unwrap();
    assert!(
        reply
            .message
            .body
            .contains(&format!("Attached: {} (sketch.png)", up.file.id)),
        "{}",
        reply.message.body
    );

    // Standalone file comments are refused under Rule 1 (comments belong on tasks and
    // specifications only). A reply to nothing is rejected too.
    let on = x100_core::comment::Target::File(up.file.id);
    let refused = c
        .request(PostComment {
            project,
            on: on.clone(),
            body: "Use this one for the hero.".into(),
            in_reply_to: None,
            at: None,
            evidence: vec![],
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(refused), ErrorCode::Rejected);
    let stray = c
        .request(PostComment {
            project,
            on,
            body: "Answering nothing.".into(),
            in_reply_to: Some(x100_core::id::CommentId::from_u128(9)),
            at: None,
            evidence: vec![],
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(stray), ErrorCode::Rejected);
    let missing = c
        .request(PostComment {
            project,
            on: x100_core::comment::Target::File(ghost),
            body: "On nothing.".into(),
            in_reply_to: None,
            at: None,
            evidence: vec![],
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(missing), ErrorCode::NotFound);

    c.request(RemoveFile {
        project,
        file: up.file.id,
    })
    .await
    .unwrap();
    let gone = c
        .request(ReadFile {
            project,
            file: up.file.id,
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(gone), ErrorCode::NotFound);

    // Commenting on a spec item before that spec is written is refused as NotFound.
    let missing_spec = c
        .request(PostComment {
            project,
            on: x100_core::comment::Target::SpecItem {
                spec: x100_core::spec::SpecKind::Brd,
                item: "BRD-1".into(),
            },
            body: "Not written yet.".into(),
            in_reply_to: None,
            at: None,
            evidence: vec![],
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(missing_spec), ErrorCode::NotFound);

    // The log reads back a page at a time, newest first.
    let page = c
        .request(ReadLog {
            log: LogId::Project(project),
            page: Page::NewestFirst {
                before: None,
                limit: 3,
            },
        })
        .await
        .unwrap();
    let LogPage::Project { events } = page else {
        panic!()
    };
    assert_eq!(events.len(), 3);
    assert!(events[0].seq > events[1].seq);
    let daemon_page = c
        .request(ReadLog {
            log: LogId::Daemon,
            page: Page::OldestFirst {
                after: None,
                limit: 1000,
            },
        })
        .await
        .unwrap();
    let LogPage::Daemon { events } = daemon_page else {
        panic!()
    };
    assert!(events.len() >= 3, "harness, machine, project and settings");

    let ceo = s.project().unwrap().ceo;
    let inbox = c
        .request(ReadInbox {
            project,
            agent: ceo,
        })
        .await
        .unwrap();
    // Its message and the builder's comment, at most, each waiting for or in a turn.
    assert!(inbox.items.len() <= 2, "{:?}", inbox.items);

    // The CEO's driver started from a start pack, which reads back as it was given.
    let driver = s.agent(ceo).unwrap().drivers[0];
    let pack = c.request(ReadStartPack { project, driver }).await.unwrap();
    assert!(
        pack.text.starts_with("PROJECT:") && pack.text.contains("ROLE: Chief\n"),
        "{}",
        pack.text
    );
    assert!(pack.text.contains("A site for plants."), "{}", pack.text);
    let waits = c
        .request(ReadWaits {
            project,
            agent: ceo,
        })
        .await
        .unwrap();
    assert!(waits.waits.is_empty(), "the fake's CEO never waits");
    let no_pack = c
        .request(ReadStartPack {
            project,
            driver: x100_core::id::DriverId::from_u128(9),
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(no_pack), ErrorCode::NotFound);
    d.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_wakes_an_agent_fires_and_a_cancelled_one_does_not() {
    use x100_core::job::{ProjectJob, Schedule};
    let d = Local::start(|_| {}).await;
    let c = d.client().await;
    let project = create_project(&c, &d.env, "jobs").await;
    let ceo = c.with_state(|s| s.projects[&project].project().unwrap().ceo);
    let log = d.handle.project_log(project).unwrap();
    let scheduler = d.handle.scheduler(project).unwrap();
    let _ = &log;
    let job = |note: &str| ProjectJob::Wake {
        scheduled_by: ceo,
        agent: ceo,
        note: note.into(),
    };
    let min = x100_core::job::Interval::new(Duration::from_secs(1)).unwrap();

    let later = {
        let (s, j) = (scheduler.clone(), job("never"));
        tokio::task::spawn_blocking(move || {
            s.schedule_after(Actor::Agent(ceo), Duration::from_secs(3600), j, min)
                .unwrap()
        })
        .await
        .unwrap()
    };
    c.request(CancelJob {
        project,
        job: later,
    })
    .await
    .unwrap();
    let twice = c
        .request(CancelJob {
            project,
            job: later,
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(twice), ErrorCode::WrongState);
    let none = c
        .request(CancelJob {
            project,
            job: x100_core::id::JobId::from_u128(3),
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(none), ErrorCode::NotFound);

    let now = x100_jobs::SystemClock;
    let due = {
        let (s, j) = (scheduler.clone(), job("time to check the site"));
        tokio::task::spawn_blocking(move || {
            use x100_core::time::Clock;
            s.schedule(Actor::Agent(ceo), Schedule::Once { at: now.now() }, j, min)
                .unwrap()
        })
        .await
        .unwrap()
    };
    // Firing delivers the note to the CEO, whose driver answers it.
    let reply = c
        .wait_for(WAIT, |s| {
            s.projects[&project]
                .messages()
                .find(|m| m.message.route == Route::CeoToBuilder)
                .cloned()
        })
        .await
        .unwrap();
    assert!(
        reply
            .message
            .body
            .contains("A scheduled job woke you: time to check the site")
    );
    let fired = c.project(project).unwrap().job(due).unwrap().fired;
    assert_eq!(fired, 1);
    assert_eq!(c.project(project).unwrap().job(later).unwrap().fired, 0);
    d.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_builders_controls_for_drivers_work_through_the_protocol() {
    let d = Local::start(|_| {}).await;
    let c = d.client().await;
    let project = create_project(&c, &d.env, "plants").await;
    let code = |r: Result<Done, ClientError>| rpc_code(r.unwrap_err());

    // A machine's cap: known machines only.
    let machine = c.with_state(|s| s.daemon.machines().next().unwrap().id);
    c.request(SetMachineCap { machine, cap: 3 }).await.unwrap();
    c.wait_for(WAIT, |s| {
        (s.daemon.machines().next()?.cap == 3).then_some(())
    })
    .await
    .expect("the cap reaches the client");
    let unknown = x100_core::id::MachineId::from_u128(999);
    assert_eq!(
        code(
            c.request(SetMachineCap {
                machine: unknown,
                cap: 3
            })
            .await
        ),
        ErrorCode::NotFound
    );

    // The machine's room, measured now, with the drivers live on it.
    let room = c.request(x100_proto::GetRoom {}).await.unwrap();
    assert_eq!(room.machine, machine);
    let measured = room.room.expect("this machine can be measured");
    assert!(measured.memory_free <= measured.memory_total && measured.memory_total.0 > 0);
    assert!(measured.disk_free <= measured.disk_total && measured.disk_total.0 > 0);
    // The reserve for the chief and the leads stays above where new work stops.
    use x100_core::settings::DaemonSetting;
    let set = |setting| x100_proto::SetDaemonSetting { setting };
    let pct = |n| x100_core::money::Percent::new(n).unwrap();
    assert_eq!(
        code(c.request(set(DaemonSetting::NewWorkBelow(pct(98)))).await),
        ErrorCode::Rejected
    );
    assert_eq!(
        code(
            c.request(set(DaemonSetting::ChiefAndLeadsBelow(pct(40))))
                .await
        ),
        ErrorCode::Rejected
    );
    c.request(set(DaemonSetting::NewWorkBelow(pct(85))))
        .await
        .unwrap();

    // A rescan finds the same harnesses again, under the ids the log already gave them.
    let known: Vec<_> = c.with_state(|s| s.daemon.harnesses().map(|h| h.id).collect());
    let found = c.request(RescanHarnesses {}).await.unwrap();
    assert_eq!(found.harnesses, known);

    // An effort range for the CEO, and a budget only for a lead, inside the project's total.
    let ceo = c.with_state(|s| s.projects[&project].project().unwrap().ceo);
    let range = x100_core::effort::EffortRange::new(
        x100_core::effort::Effort::Low,
        x100_core::effort::Effort::High,
    )
    .unwrap();
    c.request(SetEffortRange {
        project,
        agent: ceo,
        range,
    })
    .await
    .unwrap();
    c.wait_for(WAIT, |s| {
        let team = &s.projects.get(&project)?.project()?.team;
        (team.effort(ceo) == Some(range)).then_some(())
    })
    .await
    .expect("the range reaches the client");
    let budget = x100_core::money::Money::from_dollars(1);
    assert_eq!(
        code(
            c.request(SetLeadBudget {
                project,
                lead: ceo,
                budget
            })
            .await
        ),
        ErrorCode::Rejected,
        "the CEO has no budget of its own"
    );
    let nobody = x100_core::id::AgentId::from_u128(999);
    assert_eq!(
        code(
            c.request(SetLeadBudget {
                project,
                lead: nobody,
                budget
            })
            .await
        ),
        ErrorCode::NotFound
    );
    d.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn start_preview_runs_the_recorded_command_on_main_and_stop_preview_clears_it() {
    let d = Local::start(|_| {}).await;
    let c = d.client().await;
    let project = create_project(&c, &d.env, "site").await;

    // Without a recorded preview command, starting preview is refused as wrong_state.
    let err = c
        .request(StartPreview { project })
        .await
        .expect_err("no preview command yet");
    assert_eq!(rpc_code(err), ErrorCode::WrongState);

    // Put a page in the project's code directory (main) and simulate a previously exposed process
    // that ended when an earlier daemon stopped.
    let (ceo, code_dir) = c.with_state(|s| {
        let p = s.projects[&project].project().unwrap();
        (p.ceo, p.code_dir.clone().unwrap())
    });
    std::fs::write(code_dir.join("index.html"), "hello preview").unwrap();
    let (mut hold, port) = common::server_port();
    hold.free();
    let command = format!("python3 -m http.server {port} --bind 127.0.0.1");
    let log = d.handle.project_log(project).unwrap();
    let proc_name = x100_core::process::ProcessName("dev".into());
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let exposed = x100_core::process::Exposed {
        port,
        address: addr,
    };
    let cmd_for_log = command.clone();
    let name_for_log = proc_name.clone();
    tokio::task::spawn_blocking(move || {
        log.append_all(vec![
            (
                Actor::Agent(ceo),
                ProjectEvent::ProcessStarted(x100_core::process::Process {
                    agent: ceo,
                    name: name_for_log.clone(),
                    command: cmd_for_log,
                }),
            ),
            (
                Actor::Agent(ceo),
                ProjectEvent::PortExposed {
                    agent: ceo,
                    name: name_for_log.clone(),
                    exposed,
                },
            ),
            (
                Actor::Agent(ceo),
                ProjectEvent::PreviewSet { url: exposed.url() },
            ),
            (
                Actor::Daemon,
                ProjectEvent::ProcessStopped {
                    agent: ceo,
                    name: name_for_log,
                    end: x100_core::process::ProcessEnd::SandboxDestroyed,
                },
            ),
        ])
        .unwrap();
    })
    .await
    .unwrap();

    // After the process stopped, `preview` is cleared but `preview_command` is remembered.
    c.wait_for(WAIT, |s| {
        let p = s.projects.get(&project)?.project()?;
        (p.preview.is_none()
            && p.preview_command.as_ref().map(|c| (&c.command, c.port)) == Some((&command, port)))
        .then_some(())
    })
    .await
    .expect("preview_command persisted after process stopped");

    // Starting the preview launches the command on main, exposes it, and serves the page.
    let started = c
        .request(StartPreview { project })
        .await
        .expect("preview starts");
    assert!(
        started.url.starts_with("http://127.0.0.1:"),
        "{}",
        started.url
    );
    c.wait_for(WAIT, |s| {
        let p = s.projects.get(&project)?.project()?;
        (p.preview.as_deref() == Some(started.url.as_str())).then_some(())
    })
    .await
    .expect("project.preview updated");

    let addr = started.url.strip_prefix("http://").unwrap();
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("preview server accepts connections");
    stream
        .write_all(b"GET /index.html HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut body = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut stream, &mut body)
        .await
        .unwrap();
    assert!(body.contains("hello preview"), "{body}");

    // Stopping the preview clears `project.preview` while keeping `preview_command`.
    c.request(StopPreview { project })
        .await
        .expect("preview stops");
    c.wait_for(WAIT, |s| {
        let p = s.projects.get(&project)?.project()?;
        (p.preview.is_none() && p.preview_command.is_some()).then_some(())
    })
    .await
    .expect("preview cleared");

    d.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn send_chat_with_effort_override_starts_chief_outside_standing_range() {
    let d = Local::start(|_| {}).await;
    let c = d.client().await;
    let project = create_project(&c, &d.env, "override").await;
    let ceo = c.with_state(|s| s.projects[&project].project().unwrap().ceo);
    // Default chief effort range is Medium..=High; selecting Low in chat overrides that turn
    // without the event log refusing DriverStarted as out of range.
    c.send_chat_with(
        project,
        "Run this turn at low effort.",
        vec![],
        None,
        Some(x100_core::message::ChatPick {
            model: Some(x100_core::harness::ModelName("fake-small".into())),
            effort: Some(x100_core::effort::Effort::Low),
            fix_subagents: false,
        }),
    )
    .await
    .unwrap();
    let s = c
        .wait_for(WAIT, |s| {
            let p = &s.projects[&project];
            p.messages()
                .any(|m| m.message.route == Route::CeoToBuilder)
                .then(|| p.clone())
        })
        .await
        .expect("chief replies on the effort override turn");
    let driver = s.agent(ceo).unwrap().drivers[0];
    assert_eq!(
        s.driver(driver).unwrap().driver.effort,
        x100_core::effort::Effort::Low
    );
    d.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn paused_builder_edits_record_revisions_and_notices_without_starting_a_turn() {
    let d = Local::start(|_| {}).await;
    let c = d.client().await;
    let project = create_project(&c, &d.env, "builder-issues").await;
    c.request(PauseProject { project }).await.unwrap();
    let doc = c
        .request(CreateSpecDocument {
            project,
            title: "Requirements".into(),
            description: "Release criteria".into(),
        })
        .await
        .unwrap();
    let spec = c
        .request(CreateSpecification {
            project,
            item: x100_core::builder_edit::NewSpecification {
                document: doc.id,
                section: None,
                title: "Direct edits".into(),
                text: "Save updates.".into(),
                status: None,
            },
        })
        .await
        .unwrap();
    let new = CreateTasks {
        project,
        items: vec![
            serde_json::json!({"title":"Record changes","request_id":"release-1","assignee":"builder","specs":[spec.id]}),
        ],
    };
    let one = c.request(new.clone()).await.unwrap();
    assert_eq!(one, c.request(new).await.unwrap());
    let TaskEditResult::Applied(first) = &one[0] else {
        panic!("task creation failed: {one:?}")
    };
    let result=c.request(UpdateTasks{project,items:vec![serde_json::json!({"task":first.task,"title":"Record releases","if_revision":first.revision})]}).await.unwrap();
    assert!(matches!(&result[0],TaskEditResult::Applied(r) if r.revision>first.revision));
    let git = x100_store::Git::new(std::path::PathBuf::from(
        d.env.project_dir("builder-issues"),
    ));
    let commit = git.resolve("HEAD").unwrap();
    let transitions=c.request(UpdateTasks {project,items:vec![
        serde_json::json!({"task":first.task,"state":"done","sha":commit}),
        serde_json::json!({"task":first.task,"assignee":"unassigned"}),
        serde_json::json!({"task":first.task,"state":"reopen","size":2,"priority":"urgent","sha":"ignored"})
    ]}).await.unwrap();
    assert!(
        matches!(
            transitions[..],
            [
                TaskEditResult::Applied(_),
                TaskEditResult::Refused { .. },
                TaskEditResult::Applied(_)
            ]
        ),
        "{transitions:?}"
    );
    let changed = c
        .request(UpdateSpecification {
            project,
            item: x100_core::builder_edit::ChangeSpecification {
                spec: spec.id,
                if_revision: Some(1),
                title: None,
                text: Some("Retired.".into()),
                status: Some(x100_core::spec::SpecStatus::Withdrawn),
            },
        })
        .await
        .unwrap();
    assert_eq!(changed.revision, 2);
    let state = c.request(GetProject { project }).await.unwrap();
    assert_eq!(state.drivers().count(), 0);
    let chief = state.agent(state.project().unwrap().ceo).unwrap();
    assert!(
        !state
            .signals()
            .iter()
            .any(|s| s.kind == x100_core::signal::SignalKind::SteeringComment)
    );
    assert_eq!(chief.inbox.waiting().count(), 7);
    assert!(chief.inbox.waiting().all(|id| !chief.inbox.wakes(id)));
    let issue = state.task(first.task).unwrap();
    assert!(
        issue
            .thread
            .iter()
            .filter_map(|e| e.comment())
            .all(|c| !c.body.contains("ignored"))
    );
    assert_eq!(issue.spec_ids(), &[spec.id]);
    d.finish().await;
}
