mod common;

use std::time::Duration;

use common::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use x100_client::{Change, Client, ClientError, Options};
use x100_core::event::ProjectEvent;
use x100_core::id::{ProjectId, RunId};
use x100_core::message::{Message as ChatMessage, Route};
use x100_core::party::Actor;
use x100_core::testing::START;
use x100_core::thread::{ItemBody, NewThreadItem, Pos, ThreadAddress};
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
        common::on_any_host(&client).await;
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_line_over_the_limit_is_refused_and_ends_the_connection() {
    let d = Local::start(|c| c.max_line = 4096).await;
    let mut raw = Raw::connect(&d.env).await;
    raw.hello().await;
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
    let mut other = Raw::connect(&d.env).await;
    other.hello().await;
    d.finish().await;
}

fn big(body: usize) -> ChatMessage {
    ChatMessage::new(
        x100_core::id::MessageId::from_u128(rand_id()),
        Route::BuilderToLead,
        "x".repeat(body),
    )
}

fn rand_id() -> u128 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    u128::from(NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) << 64 | 7
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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
    let sub = raw
        .call(Subscribe {
            resume: None,
            only: None,
        })
        .await
        .unwrap();
    let mut state = sub.snapshot.unwrap().projects.remove(&project).unwrap();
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

    let cursor = Cursor {
        daemon: None,
        projects: [(project, applied)].into(),
    };
    let again = raw
        .call(Subscribe {
            resume: Some(cursor),
            only: None,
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

async fn seed_thread_refresh(d: &Local, project: ProjectId, backlog: usize) -> Pos {
    let store = d.handle.project_store(project).unwrap();
    tokio::task::spawn_blocking(move || {
        let mut last = Pos(0);
        for n in 0..=backlog {
            let text = if n == 0 {
                "x".repeat(2_000_000)
            } else {
                n.to_string()
            };
            let row = NewThreadItem::for_lead(
                format!("post:{n}"),
                None,
                None,
                "builder",
                START,
                ItemBody::Text { text },
            );
            last = store.threads.upsert(row).unwrap().1.position;
        }
        last
    })
    .await
    .unwrap()
}

fn thread_refresh(project: ProjectId) -> SubscribeThread {
    SubscribeThread {
        project,
        thread: ThreadAddress::lead(),
        after: Some(Pos(1)),
        refresh: vec![Pos(1)],
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_thread_refresh_response_cannot_make_the_backlog_lag_before_it_starts() {
    let d = Local::start(|c| {
        c.queue_capacity = 1;
        c.lag_after = Duration::from_millis(300);
    })
    .await;
    let client = d.client().await;
    let project = create_project(&client, &d.env, "slow-thread").await;
    let last = seed_thread_refresh(&d, project, 1_000).await;

    let mut raw = Raw::connect(&d.env).await;
    raw.hello().await;
    let id = raw.send(thread_refresh(project)).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let (answer, notices) = raw.answer(&id).await;
    assert!(notices.is_empty());
    let sub = answer.into_result::<SubscribeThread>().unwrap();
    assert_eq!(sub.refreshed.len(), 1);
    assert_eq!(sub.refreshed[0].position, Pos(1));
    let mut cursor = Pos(1);
    while cursor < last {
        let Message::Notice(Notice::ThreadRows(batch)) = raw.read().await.unwrap() else {
            panic!("expected backlog rows after the refresh");
        };
        assert_eq!(batch.subscription, sub.subscription);
        for row in batch.rows {
            assert_eq!(row.position, Pos(cursor.0 + 1));
            cursor = row.position;
        }
    }
    d.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_thread_refresh_response_closes_both_halves_of_the_connection() {
    let subscribe_response_timeout = Duration::from_secs(1);
    let d = Local::start(|c| {
        c.queue_capacity = 1;
        c.lag_after = Duration::from_millis(100);
        c.subscribe_response_timeout = subscribe_response_timeout;
    })
    .await;
    let client = d.client().await;
    let project = create_project(&client, &d.env, "stalled-thread").await;
    seed_thread_refresh(&d, project, 2).await;

    let mut raw = Raw::connect(&d.env).await;
    raw.hello().await;
    raw.call(Subscribe {
        resume: None,
        only: None,
    })
    .await
    .unwrap();
    let id = raw.send(thread_refresh(project)).await;
    let mut reader = raw.lines.into_inner();
    let start = tokio::time::timeout(WAIT, reader.fill_buf())
        .await
        .unwrap()
        .unwrap();
    assert!(start.starts_with(b"{"));
    tokio::time::sleep(2 * subscribe_response_timeout).await;

    let mut partial = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), reader.read_to_end(&mut partial))
        .await
        .expect("the server closed the socket")
        .unwrap();
    let last_line = partial.rsplit(|byte| *byte == b'\n').next().unwrap();
    let id = serde_json::to_string(&id).unwrap();
    let response = format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{{"#);
    assert!(
        last_line.starts_with(response.as_bytes()) && last_line.len() < 2_000_000,
        "the response should be cut off mid-line"
    );
    assert!(
        raw.write.write_all(b"\n").await.is_err(),
        "the server also stopped reading"
    );
    assert!(client.request(GetDaemon {}).await.is_ok());
    d.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_created_later_is_followed_from_its_first_event() {
    let d = Local::start(|_| {}).await;
    let client = d.client().await;
    let mut changes = client.changes();
    let project = create_project(&client, &d.env, "late").await;
    assert_eq!(
        client.project(project).unwrap().seq().map(|s| s.0 >= 1),
        Some(true)
    );
    while let Ok(c) = changes.try_recv() {
        assert_ne!(c, Change::Reset);
    }
    let mut raw = Raw::connect(&d.env).await;
    raw.hello().await;
    let id = raw
        .send(Subscribe {
            resume: Some(Cursor::default()),
            only: None,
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_project_gets_the_effort_range_low_to_high() {
    use x100_core::effort::{Effort, EffortRange};
    let d = Local::start(|_| {}).await;
    let c = d.client().await;
    let project = create_project(&c, &d.env, "ranged").await;
    let got = c.request(GetProject { project }).await.unwrap();
    assert_eq!(
        got.project().unwrap().settings.effort,
        EffortRange::new(Effort::Low, Effort::High).unwrap()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn projects_files_tasks_and_settings_work_through_the_protocol() {
    use x100_core::project::SettingChange;
    let d = Local::start(|_| {}).await;
    let c = d.client().await;

    for dir in ["relative".to_owned(), d.env.project_dir("missing")] {
        let bad = c
            .request(CreateProject {
                source: x100_proto::ProjectSource::Local {
                    path: dir,
                    name: None,
                },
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
                name: None,
            },
            settings: None,
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(again), ErrorCode::Rejected);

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
    let brief = "A site for plants.\nWith a waitlist.";
    c.send_chat(project, brief, vec![up.file.id], None)
        .await
        .unwrap();
    let s = c
        .wait_for(WAIT, |s| {
            let p = &s.projects[&project];
            p.messages()
                .any(|m| m.message.route == Route::LeadToBuilder)
                .then(|| p.clone())
        })
        .await
        .unwrap();
    assert_eq!(s.tasks().count(), 0);
    let reply = s
        .messages()
        .find(|m| m.message.route == Route::LeadToBuilder)
        .unwrap();
    assert!(
        reply
            .message
            .body
            .contains(&format!("Attached: {} (sketch.png)", up.file.id)),
        "{}",
        reply.message.body
    );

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

    let used = c.discard_upload(project, up.file.id).await.unwrap_err();
    assert_eq!(rpc_code(used), ErrorCode::WrongState, "a message names it");
    c.remove_file(project, up.file.id).await.unwrap();
    let gone = c
        .request(ReadFile {
            project,
            file: up.file.id,
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(gone), ErrorCode::NotFound);

    let missing_spec = c
        .request(ReadSpec {
            project,
            path: "specs/brd.md".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_code(missing_spec), ErrorCode::NotFound);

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

    let lead = s.project().unwrap().lead;
    let inbox = c
        .request(ReadInbox {
            project,
            agent: lead,
        })
        .await
        .unwrap();
    assert!(inbox.items.len() <= 2, "{:?}", inbox.items);

    let lease = s.agent(lead).unwrap().leases[0];
    let pack = common::start_pack(&c, project, lease)
        .await
        .expect("the lead's run thread holds its start pack");
    assert!(
        pack.starts_with("PROJECT:") && pack.contains("NAME: Lead\n"),
        "{pack}"
    );
    assert!(!pack.contains("A site for plants."));
    assert_eq!(reply.message.body.matches(brief).count(), 1);
    let waits = c
        .request(ReadWaits {
            project,
            agent: lead,
        })
        .await
        .unwrap();
    assert!(
        waits.waits.is_empty(),
        "the fake's project lead never waits"
    );
    let unknown = c
        .request(x100_proto::ReadThread {
            project,
            thread: x100_core::thread::ThreadKey::run(lead, RunId::from_u128(9)).into(),
            after: None,
            limit: 10,
        })
        .await
        .unwrap_err();
    assert_eq!(
        rpc_code(unknown),
        ErrorCode::NotFound,
        "a run the log does not hold has no thread"
    );
    d.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_that_wakes_an_agent_fires_and_a_cancelled_one_does_not() {
    use x100_core::job::{ProjectJob, Schedule};
    let d = Local::start(|_| {}).await;
    let c = d.client().await;
    let project = create_project(&c, &d.env, "jobs").await;
    let lead = c.with_state(|s| s.projects[&project].project().unwrap().lead);
    let log = d.handle.project_log(project).unwrap();
    let scheduler = d.handle.scheduler(project).unwrap();
    let _ = &log;
    let job = |note: &str| ProjectJob::Wake {
        conversation: None,
        reflects: false,
        scheduled_by: lead,
        agent: lead,
        note: note.into(),
    };
    let min = x100_core::job::Interval::new(Duration::from_secs(1)).unwrap();

    let later = {
        let (s, j) = (scheduler.clone(), job("never"));
        tokio::task::spawn_blocking(move || {
            s.schedule_after(Actor::Agent(lead), Duration::from_secs(3600), j, min)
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
            s.schedule(Actor::Agent(lead), Schedule::Once { at: now.now() }, j, min)
                .unwrap()
        })
        .await
        .unwrap()
    };
    let reply = c
        .wait_for(WAIT, |s| {
            s.projects[&project]
                .messages()
                .find(|m| m.message.route == Route::LeadToBuilder)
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_builders_controls_for_connections_work_through_the_protocol() {
    let d = Local::start(|_| {}).await;
    let c = d.client().await;
    let project = create_project(&c, &d.env, "plants").await;
    let code = |r: Result<Done, ClientError>| rpc_code(r.unwrap_err());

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

    let room = c.request(x100_proto::GetRoom {}).await.unwrap();
    assert_eq!(room.machine, machine);
    let measured = room.room.expect("this machine can be measured");
    assert!(measured.memory_free <= measured.memory_total && measured.memory_total.0 > 0);
    assert!(measured.disk_free <= measured.disk_total && measured.disk_total.0 > 0);
    use x100_core::settings::DaemonSetting;
    let set = |setting| x100_proto::SetDaemonSetting { setting };
    let pct = |n| x100_core::money::Percent::new(n).unwrap();
    assert_eq!(
        code(c.request(set(DaemonSetting::NewWorkBelow(pct(98)))).await),
        ErrorCode::Rejected
    );
    assert_eq!(
        code(
            c.request(set(DaemonSetting::LeadAndDelegatorsBelow(pct(40))))
                .await
        ),
        ErrorCode::Rejected
    );
    c.request(set(DaemonSetting::NewWorkBelow(pct(85))))
        .await
        .unwrap();

    let known: Vec<_> = c.with_state(|s| s.daemon.harnesses().map(|h| h.id).collect());
    let found = c.request(RescanHarnesses {}).await.unwrap();
    assert_eq!(found.harnesses, known);

    let range = x100_core::effort::EffortRange::new(
        x100_core::effort::Effort::Low,
        x100_core::effort::Effort::High,
    )
    .unwrap();
    c.request(ChangeProjectSetting {
        project,
        change: x100_core::project::SettingChange::Effort(range),
    })
    .await
    .unwrap();
    c.wait_for(WAIT, |s| {
        let settings = &s.projects.get(&project)?.project()?.settings;
        (settings.effort == range).then_some(())
    })
    .await
    .expect("the range reaches the client");
    d.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn start_preview_runs_the_recorded_command_on_main_and_stop_preview_clears_it() {
    let d = Local::start(|_| {}).await;
    let c = d.client().await;
    let project = create_project(&c, &d.env, "site").await;

    let err = c
        .request(StartPreview { project })
        .await
        .expect_err("no preview command yet");
    assert_eq!(rpc_code(err), ErrorCode::WrongState);

    let (lead, code_dir) = c.with_state(|s| {
        let p = s.projects[&project].project().unwrap();
        (p.lead, p.code_dir.clone().unwrap())
    });
    std::fs::write(code_dir.join("index.html"), "hello preview").unwrap();
    let (mut hold, port) = common::server_port();
    hold.free();
    let command = "python3 -m http.server $PORT --bind 127.0.0.1".to_owned();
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
                Actor::Agent(lead),
                ProjectEvent::ProcessStarted(x100_core::process::Process {
                    agent: lead,
                    name: name_for_log.clone(),
                    command: cmd_for_log,
                }),
            ),
            (
                Actor::Agent(lead),
                ProjectEvent::PortExposed {
                    agent: lead,
                    name: name_for_log.clone(),
                    exposed,
                },
            ),
            (
                Actor::Agent(lead),
                ProjectEvent::PreviewSet { url: exposed.url() },
            ),
            (
                Actor::Daemon,
                ProjectEvent::ProcessStopped {
                    agent: lead,
                    name: name_for_log,
                    end: x100_core::process::ProcessEnd::SandboxDestroyed,
                },
            ),
        ])
        .unwrap();
    })
    .await
    .unwrap();

    c.wait_for(WAIT, |s| {
        let p = s.projects.get(&project)?.project()?;
        (p.preview.is_none()
            && p.preview_command.as_ref().map(|c| (&c.command, c.port)) == Some((&command, port)))
        .then_some(())
    })
    .await
    .expect("preview_command persisted after process stopped");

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_chat_with_effort_override_starts_lead_outside_standing_range() {
    let d = Local::start(|_| {}).await;
    let c = d.client().await;
    let project = create_project(&c, &d.env, "override").await;
    let lead = c.with_state(|s| s.projects[&project].project().unwrap().lead);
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
                .any(|m| m.message.route == Route::LeadToBuilder)
                .then(|| p.clone())
        })
        .await
        .expect("project lead replies on the effort override turn");
    let lease = s.agent(lead).unwrap().leases[0];
    assert_eq!(
        s.lease(lease).unwrap().grant.effort,
        x100_core::effort::Effort::Low
    );
    d.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paused_builder_edits_record_revisions_and_notices_without_starting_a_turn() {
    let d = Local::start(|_| {}).await;
    let c = d.client().await;
    let project = create_project(&c, &d.env, "builder-issues").await;
    c.request(PauseProject { project }).await.unwrap();
    let dir = std::path::PathBuf::from(d.env.project_dir("builder-issues"));
    commit_files(
        &dir,
        &[(
            "specs/release.md",
            "# Release\n\n## Direct edits\nSave updates.\n",
        )],
        "The release spec",
    );
    let link = x100_core::spec::SpecLink::parse("specs/release.md#direct-edits").unwrap();
    let new = CreateTasks {
        project,
        items: vec![
            serde_json::json!({"title":"Record changes","request_id":"release-1","assignee":"builder","specs":[link]}),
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
    let state = c.request(GetProject { project }).await.unwrap();
    assert_eq!(state.leases().count(), 0);
    let project_lead = state.agent(state.project().unwrap().lead).unwrap();
    assert!(
        !state
            .signals()
            .iter()
            .any(|s| s.kind == x100_core::signal::SignalKind::SteeringComment)
    );
    assert_eq!(project_lead.inbox.waiting().count(), 4);
    assert!(
        project_lead
            .inbox
            .waiting()
            .all(|id| !project_lead.inbox.wakes(id))
    );
    let issue = state.task(first.task).unwrap();
    assert!(
        issue
            .thread
            .iter()
            .filter_map(|e| e.comment())
            .all(|c| !c.body.contains("ignored"))
    );
    assert_eq!(issue.task.specs, [link]);
    d.finish().await;
}

fn said(text: &str) -> ProjectEvent {
    let message = x100_core::id::MessageId::from_u128(rand_id());
    ProjectEvent::MessageSent(ChatMessage::new(message, Route::BuilderToLead, text))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subscription_to_only_some_projects_is_sent_nothing_of_the_others() {
    let d = Local::start(|_| {}).await;
    let client = d.client().await;
    let asked = create_project(&client, &d.env, "asked").await;
    let other = create_project(&client, &d.env, "other").await;

    let mut raw = Raw::connect(&d.env).await;
    raw.hello().await;
    let none = Subscribe {
        resume: None,
        only: Some(Default::default()),
    };
    let light = raw.call(none).await.unwrap();
    let snapshot = light.snapshot.unwrap();
    assert!(snapshot.projects.is_empty());
    assert_eq!(snapshot.daemon.projects().count(), 2);

    raw.call(Unsubscribe {
        subscription: light.subscription,
    })
    .await
    .unwrap();
    let gone = ProjectId::from_u128(rand_id());
    let more = Subscribe {
        resume: Some(snapshot.cursor()),
        only: Some([asked, gone].into()),
    };
    let more = raw.call(more).await.unwrap();
    assert!(more.snapshot.is_none());
    assert_eq!(more.added.keys().collect::<Vec<_>>(), [&asked]);
    let log = d.handle.project_log(asked).unwrap();
    assert_eq!(more.added[&asked], log.state());

    create_project(&client, &d.env, "later").await;
    let elsewhere = d.handle.project_log(other).unwrap();
    let last = tokio::task::spawn_blocking(move || {
        elsewhere.append(Actor::Builder, said("elsewhere")).unwrap();
        log.append(Actor::Builder, said("here")).unwrap();
        log.last().unwrap()
    })
    .await
    .unwrap();
    loop {
        if let Message::Notice(Notice::Event(EventNotice::Project {
            project, envelope, ..
        })) = raw.read().await.unwrap()
        {
            assert_eq!(project, asked);
            if envelope.seq == last {
                break;
            }
        }
    }
    d.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_on_demand_holds_the_projects_it_asks_for_and_follows_them() {
    let d = Local::start(|_| {}).await;
    let client = d.client().await;
    let first = create_project(&client, &d.env, "first").await;
    let second = create_project(&client, &d.env, "second").await;
    let mut options = Options::new(d.env.socket(), "test").on_demand();
    options.startup_timeout = WAIT;
    let light = Client::connect(options).await.unwrap();
    let held = |c: &Client| c.with_state(|s| s.projects.keys().copied().collect::<Vec<_>>());
    assert!(held(&light).is_empty());

    let listed = light.request(ListProjects {}).await.unwrap().projects;
    assert_eq!(listed.len(), 2);
    let waiting = client.with_state(|s| {
        let p = &s.projects[&first];
        x100_client::waiting::open(p, &s.daemon).len()
    });
    let row = listed.iter().find(|p| p.project == first).unwrap();
    assert_eq!((row.waiting as usize, row.paused), (waiting, false));

    for project in [first, second] {
        light.hold(project).await.unwrap();
        let log = d.handle.project_log(project).unwrap();
        let last = tokio::task::spawn_blocking(move || {
            log.append(Actor::Builder, said("hello")).unwrap();
            log.last()
        })
        .await
        .unwrap();
        light
            .wait_for(WAIT, |s| {
                (s.projects.get(&project)?.seq() >= last).then_some(())
            })
            .await
            .unwrap();
        assert_eq!(held(&light).contains(&second), project == second);
    }

    client
        .request(PauseProject { project: first })
        .await
        .unwrap();
    let listed = light.request(ListProjects {}).await.unwrap().projects;
    let row = listed.iter().find(|p| p.project == first).unwrap();
    assert!(row.paused && row.waiting as usize > waiting);

    let third = create_project(&client, &d.env, "third").await;
    assert!(!held(&light).contains(&third));
    light.hold_everything().await.unwrap();
    assert_eq!(held(&light).len(), 3);
    d.finish().await;
}
