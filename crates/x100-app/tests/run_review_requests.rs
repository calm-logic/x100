mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use common::{bounds, click, leak, pump, pump_until, test_runtime};
use gpui::{Entity, TestAppContext, VisualTestContext, WindowHandle};
use serde::Serialize;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::mpsc;
use x100_app::agents::RunView;
use x100_app::found::FileTarget;
use x100_app::review::ReviewView;
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Open, TabId};
use x100_app::viewer::FileView;
use x100_client::{Client, Options};
use x100_core::action::{ActionEvent, ActionKind, ClassifiedBy, Decision, Request};
use x100_core::comment::Target;
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::evidence::Evidence;
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::git::CommitId;
use x100_core::id::{ActionId, CommentId, FileId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::review::{
    Changed, DiffLine, FileBody, FileDiff, FileStatus, Hunk, LineKind, MergeDiff,
};
use x100_core::run::{Run, RunPurpose};
use x100_core::testing::{FERNLEAF, LogBuilder, START, daemon_log, fernleaf};
use x100_core::thread::ThreadKey;
use x100_proto::{
    Bytes, Call, CommentPosted, ErrorCode, EventNotice, FileContent, FileFrom, FoundPath,
    FoundPaths, Id, Message, Notice, PathContent, ReadFrom, Response, RpcError, Snapshot,
    SubscriptionId,
};

type Out = mpsc::UnboundedSender<Message>;

struct Pending {
    call: Call,
    id: Id,
    out: Out,
}

impl Pending {
    fn reply(self, value: impl Serialize) {
        self.respond(Ok(serde_json::to_value(value).unwrap()));
    }

    fn refuse(self, message: &str) {
        self.respond(Err(RpcError::new(ErrorCode::Rejected, message)));
    }

    fn respond(self, outcome: Result<serde_json::Value, RpcError>) {
        self.out
            .send(Message::Response(Response {
                id: Some(self.id),
                outcome,
            }))
            .unwrap();
    }
}

async fn serve(
    listener: UnixListener,
    snapshot: Snapshot,
    requests: mpsc::UnboundedSender<Pending>,
    subscribed: mpsc::UnboundedSender<Out>,
) {
    let (stream, _) = listener.accept().await.unwrap();
    let (read, mut write) = stream.into_split();
    let (out, mut outgoing) = mpsc::unbounded_channel::<Message>();
    tokio::spawn(async move {
        while let Some(message) = outgoing.recv().await {
            write.write_all(message.to_line().as_bytes()).await.unwrap();
            write.write_all(b"\n").await.unwrap();
        }
    });

    let mut lines = BufReader::new(read).lines();
    let mut next_thread = 1;
    while let Some(line) = lines.next_line().await.unwrap() {
        let Message::Request(request) = Message::parse(&line).unwrap() else {
            panic!("a client request: {line}");
        };
        let call = Pending {
            call: request.call,
            id: request.id,
            out: out.clone(),
        };
        match &call.call {
            Call::Hello(_) => call.reply(x100_proto::handshake::welcome()),
            Call::Subscribe(_) => {
                call.reply(json!({"subscription": 1, "snapshot": snapshot}));
                subscribed.send(out.clone()).unwrap();
            }
            Call::ListThreads(_) => call.reply(json!({"threads": []})),
            Call::ReadThread(_) => call.reply(json!({"slice": {"rows": [], "more": false}})),
            Call::SubscribeThread(_) => {
                next_thread += 1;
                call.reply(json!({"subscription": next_thread}));
            }
            Call::FindPaths(find) => {
                let found = find
                    .paths
                    .iter()
                    .map(|path| {
                        (path == "site.txt").then(|| FoundPath {
                            path: path.clone(),
                            from: find.from,
                        })
                    })
                    .collect();
                call.reply(FoundPaths { found });
            }
            Call::ReadMergeDiff(_)
            | Call::PostComment(_)
            | Call::SteerAgent(_)
            | Call::DecideAction(_)
            | Call::ReadPath(_)
            | Call::ReadFile(_) => {
                requests.send(call).unwrap();
            }
            _ => call.respond(Err(RpcError::new(ErrorCode::NotFound, "no fixture data"))),
        }
    }
}

struct App {
    vcx: VisualTestContext,
    window: WindowHandle<Shell>,
    main: Entity<MainPanel>,
    requests: mpsc::UnboundedReceiver<Pending>,
    notices: Out,
    _cx: TestAppContext,
    _runtime: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
}

impl App {
    fn open(state: &ProjectState) -> Self {
        let rt = test_runtime::runtime();
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("x100d.sock");
        let snapshot = Snapshot {
            daemon: DaemonState::fold(&daemon_log(START)).unwrap(),
            projects: BTreeMap::from([(FERNLEAF, state.clone())]),
        };
        let (send, requests) = mpsc::unbounded_channel();
        let (subscribed, mut subscription) = mpsc::unbounded_channel();
        let client = rt.block_on(async {
            let listener = UnixListener::bind(&socket).unwrap();
            tokio::spawn(serve(listener, snapshot, send, subscribed));
            Client::connect(Options::new(&socket, "test"))
                .await
                .unwrap()
        });
        let cx = TestAppContext::single();
        cx.update(x100_app::init);
        let window = cx
            .update(|cx| x100_app::open_window_with(cx, client, Arc::new(|_, _| {})))
            .unwrap();
        let mut vcx = VisualTestContext::from_window(window.into(), &cx);
        pump_until(&mut vcx, "the project panel is drawn", |vcx| {
            bounds(vcx, "tab-Agents").is_some()
        });
        let main = vcx.read(|cx| {
            window
                .read(cx)
                .unwrap()
                .project(FERNLEAF)
                .unwrap()
                .main
                .clone()
        });
        let notices = subscription.try_recv().unwrap();
        Self {
            vcx,
            window,
            main,
            requests,
            notices,
            _cx: cx,
            _runtime: rt,
            _dir: dir,
        }
    }

    fn open_tab(&mut self, open: Open) {
        self.main.update(&mut self.vcx, |m, cx| m.follow(open, cx));
        pump(&mut self.vcx);
    }

    fn close_tab(&mut self) {
        let Some(TabId::Item(id)) = self.vcx.read(|cx| self.main.read(cx).strip().shown()) else {
            panic!("an item tab is selected");
        };
        click(&mut self.vcx, leak(format!("tab-item-{id}-close")));
    }

    fn view<V: 'static>(&self) -> Entity<V> {
        self.vcx.read(|cx| self.main.read(cx).shown_view().unwrap())
    }

    fn run_draft(&self) -> String {
        let run = self.vcx.read(|cx| {
            let main = self.main.read(cx);
            main.shown_view::<RunView>()
                .unwrap_or_else(|| main.agents().read(cx).run().unwrap().clone())
        });
        self.vcx.read(|cx| run.read(cx).draft(cx))
    }

    fn push(&mut self, events: impl IntoIterator<Item = Envelope<ProjectEvent>>) {
        for envelope in events {
            self.notices
                .send(Message::Notice(Notice::Event(EventNotice::Project {
                    subscription: SubscriptionId(1),
                    project: FERNLEAF,
                    envelope,
                })))
                .unwrap();
        }
    }

    fn request(&mut self) -> Pending {
        let mut pending = None;
        pump_until(&mut self.vcx, "the RPC reached the fixture", |_| {
            pending = self.requests.try_recv().ok();
            pending.is_some()
        });
        pending.unwrap()
    }

    fn no_request(&mut self) {
        pump(&mut self.vcx);
        match self.requests.try_recv() {
            Err(mpsc::error::TryRecvError::Empty) => {}
            Err(mpsc::error::TryRecvError::Disconnected) => panic!("the fixture disconnected"),
            Ok(pending) => panic!("unexpected request: {:?}", pending.call),
        }
    }

    fn submit(&mut self) {
        click(&mut self.vcx, "thread-input");
        self.vcx.simulate_keystrokes("enter");
        pump(&mut self.vcx);
    }
}

fn posted() -> CommentPosted {
    CommentPosted {
        comment: CommentId::from_u128(1),
        evidence: vec![],
    }
}

fn assert_task_message(request: &Pending, task: TaskId, body: &str) {
    assert!(
        matches!(&request.call, Call::PostComment(p)
        if p.project == FERNLEAF && p.on == Target::Task(task) && p.body == body && p.at.is_none()),
        "{:?}",
        request.call
    );
}

#[test]
fn run_sends_keep_their_recipient_and_revision_when_views_disappear() {
    let f = fernleaf();
    let mut log = LogBuilder::after(f.log);
    let old = ThreadKey::run(f.backend, f.backend_lease.run);
    let parent = log.state().run(old.run).unwrap().run.parent;
    assert_eq!(log.state().run(old.run).unwrap().run.task, Some(f.api));
    let task = log.open_delegated(
        Party::Agent(f.tech),
        f.backend,
        "Another assignment",
        "New work",
        Effort::Medium,
    );
    let new = ThreadKey::run(f.backend, log.id(x100_core::id::RunId::new));
    log.push(
        Actor::Daemon,
        ProjectEvent::RunOpened(Run {
            id: new.run,
            task: Some(task),
            agent: new.agent,
            purpose: RunPurpose::Work,
            parent,
            continues: None,
        }),
    );
    assert_eq!(log.state().current_task(f.backend).unwrap().task.id, task);
    let mut app = App::open(log.state());
    let old_row = leak(format!("run-{}", old.run));
    let new_row = leak(format!("run-{}", new.run));

    click(&mut app.vcx, old_row);
    click(&mut app.vcx, "message-target");
    click(&mut app.vcx, "thread-input");
    app.vcx.simulate_input("To the earlier assignment");
    click(&mut app.vcx, "run-dismiss");
    click(&mut app.vcx, old_row);
    assert_eq!(app.run_draft(), "To the earlier assignment");

    app.open_tab(Open::Run(old.clone()));
    assert_eq!(app.run_draft(), "To the earlier assignment");
    app.submit();
    let earlier = app.request();
    assert_task_message(&earlier, f.api, "To the earlier assignment");

    app.close_tab();
    click(&mut app.vcx, "tab-Agents");
    app.submit();
    app.no_request();
    assert_eq!(app.run_draft(), "To the earlier assignment");

    click(&mut app.vcx, new_row);
    assert_eq!(app.run_draft(), "");
    app.open_tab(Open::Run(new.clone()));
    click(&mut app.vcx, "thread-input");
    app.vcx.simulate_input("A message to Backend");
    click(&mut app.vcx, "thread-send");
    let later = app.request();
    assert!(
        matches!(&later.call, Call::SteerAgent(s)
        if s.project == FERNLEAF && s.agent == f.backend && s.body == "A message to Backend"),
        "{:?}",
        later.call
    );
    app.close_tab();
    click(&mut app.vcx, "tab-Agents");
    click(&mut app.vcx, "run-dismiss");
    app.open_tab(Open::Run(new.clone()));
    assert_eq!(app.run_draft(), "A message to Backend");
    app.submit();
    app.no_request();
    app.close_tab();

    later.refuse("The agent is busy.");
    earlier.reply(posted());
    app.open_tab(Open::Run(old.clone()));
    pump_until(
        &mut app.vcx,
        "the successful send reached the reopened view",
        |vcx| {
            let main = &app.main;
            vcx.read(|cx| {
                main.read(cx)
                    .shown_view::<RunView>()
                    .unwrap()
                    .read(cx)
                    .draft(cx)
                    .is_empty()
            })
        },
    );
    app.submit();
    app.no_request();

    app.open_tab(Open::Run(new));
    assert_eq!(app.run_draft(), "A message to Backend");
    click(&mut app.vcx, "message-target");
    app.submit();
    let retry = app.request();
    assert_task_message(&retry, task, "A message to Backend");

    app.vcx.simulate_input("!");
    app.vcx.simulate_keystrokes("backspace");
    assert_eq!(app.run_draft(), "A message to Backend");
    retry.reply(posted());
    pump(&mut app.vcx);
    assert_eq!(app.run_draft(), "A message to Backend");
    app.submit();
    let revised = app.request();
    assert_task_message(&revised, task, "A message to Backend");
    revised.reply(posted());
    let run = app.view::<RunView>();
    pump_until(&mut app.vcx, "the submitted revision is removed", |vcx| {
        vcx.read(|cx| run.read(cx).draft(cx).is_empty())
    });
}

fn prepare(log: &mut LogBuilder, task: TaskId, commit: &CommitId) -> ActionId {
    let run = log.state().merge_key(task).unwrap().run;
    let agent = log.state().run(run).unwrap().run.agent;
    log.push(
        Actor::Daemon,
        ProjectEvent::MergePrepared {
            run,
            task: Some(task),
            commit: commit.clone(),
        },
    );
    log.held(
        agent,
        Request::Merge {
            run,
            task: Some(task),
        },
        ActionKind::Merge,
        ClassifiedBy::Rules,
        "Review the merge.",
    )
}

fn diff(task: TaskId, commit: &CommitId, page: usize) -> MergeDiff {
    let path = "site.txt".to_owned();
    MergeDiff {
        task,
        base: CommitId("base".into()),
        commit: commit.clone(),
        page,
        pages: 2,
        changed: vec![Changed {
            path: path.clone(),
            old_path: None,
            status: FileStatus::Added,
            added: Some(1),
            removed: Some(0),
            page,
        }],
        files: vec![FileDiff {
            path,
            old_path: None,
            status: FileStatus::Added,
            body: FileBody::Hunks(vec![Hunk {
                old_start: 0,
                new_start: 1,
                header: String::new(),
                lines: vec![DiffLine {
                    kind: LineKind::Added,
                    old: None,
                    new: Some(1),
                    text: commit.0.clone(),
                }],
            }]),
        }],
    }
}

fn expect_page(app: &mut App, task: TaskId, page: usize) -> Pending {
    let pending = app.request();
    assert!(
        matches!(&pending.call, Call::ReadMergeDiff(p)
        if p.project == FERNLEAF && p.task == task && p.page == page),
        "{:?}",
        pending.call
    );
    pending
}

fn assert_review_blocked(app: &mut App, view: &Entity<ReviewView>) {
    for selector in [
        "review-approve",
        "review-comment-send",
        "review-line-site.txt-1",
    ] {
        assert!(
            bounds(&mut app.vcx, selector).is_none(),
            "{selector} is still drawn"
        );
    }
    assert!(app.vcx.read(|cx| view.read(cx).rows().is_empty()));
    view.update(&mut app.vcx, |r, cx| r.post(cx));
    app.no_request();
}

#[test]
fn a_review_rejects_stale_pages_errors_and_a_diff_for_the_wrong_commit() {
    let f = fernleaf();
    let mut log = LogBuilder::after(f.log);
    let (a, b) = (
        CommitId("candidate-a".into()),
        CommitId("candidate-b".into()),
    );
    let held_a = prepare(&mut log, f.landing, &a);
    let mut app = App::open(log.state());
    app.open_tab(Open::Review(f.landing));
    let view = app.view::<ReviewView>();
    let late_a = expect_page(&mut app, f.landing, 0);
    view.update(&mut app.vcx, |r, cx| r.load(0, cx));
    expect_page(&mut app, f.landing, 0).reply(diff(f.landing, &a, 0));
    pump_until(&mut app.vcx, "the first candidate is visible", |vcx| {
        bounds(vcx, "review-approve").is_some()
    });
    click(&mut app.vcx, "review-line-site.txt-1-row-0");
    app.vcx.simulate_input("A comment on candidate A");
    click(&mut app.vcx, "review-comment-send");
    let comment_a = app.request();
    assert!(
        matches!(&comment_a.call, Call::PostComment(p)
            if p.on == Target::Task(f.landing) && p.body == "A comment on candidate A"
                && p.at.as_ref().is_some_and(|at| at.commit == a && at.file == "site.txt" && at.line == 1)),
        "{:?}",
        comment_a.call
    );

    let before = log.state().seq().unwrap().0 as usize;
    log.decide(held_a, Decision::Approved);
    log.push(
        Actor::Daemon,
        ProjectEvent::Action {
            action: held_a,
            event: ActionEvent::CarriedOut,
        },
    );
    let held_b = prepare(&mut log, f.landing, &b);
    app.push(log.finish().into_iter().skip(before));
    let first_b = expect_page(&mut app, f.landing, 0);
    assert_review_blocked(&mut app, &view);
    assert_eq!(app.vcx.read(|cx| view.read(cx).picked()), None);

    first_b.refuse("Cannot read candidate B.");
    pump_until(&mut app.vcx, "the failed diff is shown", |vcx| {
        bounds(vcx, "review-diff-error").is_some()
    });
    late_a.reply(diff(f.landing, &a, 0));
    assert_review_blocked(&mut app, &view);
    assert!(app.vcx.read(|cx| matches!(view.read(cx).diff(), Some(Err(why)) if why.contains("Cannot read candidate B"))));

    click(&mut app.vcx, "review-retry");
    expect_page(&mut app, f.landing, 0).reply(diff(f.landing, &a, 0));
    pump_until(&mut app.vcx, "the mismatched commit is rejected", |vcx| {
        bounds(vcx, "review-diff-error").is_some()
    });
    assert_review_blocked(&mut app, &view);
    click(&mut app.vcx, "review-retry");
    expect_page(&mut app, f.landing, 0).reply(diff(f.landing, &b, 0));
    pump_until(&mut app.vcx, "candidate B can be reviewed", |vcx| {
        bounds(vcx, "review-approve").is_some()
    });
    assert!(
        app.vcx
            .read(|cx| matches!(view.read(cx).diff(), Some(Ok(d)) if d.commit == b))
    );

    click(&mut app.vcx, "review-line-site.txt-1-row-0");
    app.vcx.simulate_keystrokes("enter");
    app.no_request();
    let comment = "A comment for candidate B";
    app.vcx.simulate_input(comment);
    click(&mut app.vcx, "review-comment-send");
    let pending = app.request();
    assert!(
        matches!(&pending.call, Call::PostComment(p)
        if p.on == Target::Task(f.landing) && p.body == comment
            && p.at.as_ref().is_some_and(|at| at.commit == b && at.file == "site.txt" && at.line == 1)),
        "{:?}",
        pending.call
    );
    comment_a.reply(posted());
    pump(&mut app.vcx);
    assert_eq!(
        app.vcx.read(|cx| view.read(cx).picked()),
        Some(("site.txt".into(), 1, false))
    );
    click(&mut app.vcx, "review-comment-send");
    app.no_request();
    pending.reply(posted());
    pump_until(&mut app.vcx, "the comment has finished", |vcx| {
        vcx.read(|cx| view.read(cx).picked().is_none())
    });

    click(&mut app.vcx, "review-approve");
    let approval = app.request();
    assert!(
        matches!(&approval.call, Call::DecideAction(p)
        if p.project == FERNLEAF && p.action == held_b && p.decision == Decision::Approved),
        "{:?}",
        approval.call
    );
    approval.reply(json!({}));
}

fn upload(
    log: &mut LogBuilder,
    name: &str,
    media_type: &str,
    size: u64,
    evidence: Option<Evidence>,
) -> FileRef {
    let file = FileRef {
        id: log.id(FileId::new),
        name: name.into(),
        media_type: media_type.into(),
        size,
        hash: ContentHash(format!("fixture:{name}")),
        added_by: Party::Builder,
        attached_to: None,
        evidence,
    };
    log.push(Actor::Builder, ProjectEvent::FileAdded(file.clone()));
    file
}

fn assert_loaded(app: &mut App, expected: &[u8]) {
    let view = app.view::<FileView>();
    pump_until(
        &mut app.vcx,
        "the selected file's content is displayed",
        |vcx| vcx.read(|cx| view.read(cx).loaded().is_some_and(|f| f.data == expected)),
    );
}

#[test]
fn review_links_open_the_changed_file_full_check_log_and_recording() {
    use x100_core::repo_file::FileKind;
    use x100_core::review::{CheckOutcome, CheckRun, CheckSpec};

    let f = fernleaf();
    let mut log = LogBuilder::after(f.log);
    let commit = CommitId("candidate-with-evidence".into());
    prepare(&mut log, f.landing, &commit);
    let check_output = b"Earlier line from the full check output.\n";
    let check = upload(
        &mut log,
        "check-output.log",
        "text/plain",
        check_output.len() as u64,
        None,
    );
    let run = log.state().merge_key(f.landing).unwrap().run;
    log.push(
        Actor::Daemon,
        ProjectEvent::Checked(Box::new(CheckRun {
            run,
            task: Some(f.landing),
            commit: commit.clone(),
            tree: "tree".into(),
            of: CheckSpec {
                command: "make check".into(),
                dir: "".into(),
                network: false,
            },
            outcome: CheckOutcome::Passed,
            output: "Passed".into(),
            took: Duration::from_secs(1),
            reused: None,
            log: Some(check.id),
        })),
    );
    let mut gif = Vec::new();
    image::codecs::gif::GifEncoder::new(&mut gif)
        .encode(&[0, 160, 0, 255], 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    let recording = upload(
        &mut log,
        "recording.gif",
        "image/gif",
        gif.len() as u64,
        Some(Evidence {
            task: f.landing,
            of: "The changed site".into(),
            steps: vec![],
        }),
    );
    let mut app = App::open(log.state());
    app.open_tab(Open::Review(f.landing));
    expect_page(&mut app, f.landing, 0).reply(diff(f.landing, &commit, 0));

    pump_until(&mut app.vcx, "the changed file has resolved", |vcx| {
        bounds(vcx, "review-file-site.txt").is_some()
    });
    click(&mut app.vcx, "review-file-site.txt");
    let file_request = app.request();
    let from = FileFrom::Worktree { agent: f.frontend };
    assert!(
        matches!(&file_request.call, Call::ReadPath(p)
        if p.project == FERNLEAF && p.path == "site.txt" && p.from == from && p.offset == 0),
        "{:?}",
        file_request.call
    );
    let file = b"The page source.\n";
    file_request.reply(PathContent {
        path: "site.txt".into(),
        absolute: "/fixture/site.txt".into(),
        read_from: ReadFrom::Worktree { agent: f.frontend },
        size: file.len() as u64,
        kind: FileKind::Text,
        media_type: "text/plain".into(),
        offset: 0,
        data: Bytes(file.to_vec()),
        cut: false,
    });
    assert_loaded(&mut app, file);

    app.open_tab(Open::Review(f.landing));
    click(&mut app.vcx, "review-check-log-0");
    let read_log = app.request();
    assert!(
        matches!(&read_log.call, Call::ReadFile(p) if p.project == FERNLEAF && p.file == check.id),
        "{:?}",
        read_log.call
    );
    let log_view = app.view::<FileView>();
    assert_eq!(
        app.vcx.read(|cx| log_view.read(cx).target().clone()),
        FileTarget::Upload {
            project: FERNLEAF,
            file: check.id
        }
    );
    read_log.reply(FileContent {
        file: check,
        data: Bytes(check_output.to_vec()),
    });
    assert_loaded(&mut app, check_output);

    app.open_tab(Open::Review(f.landing));
    click(
        &mut app.vcx,
        leak(format!("review-evidence-{}", recording.id)),
    );
    let play = app.request();
    assert!(
        matches!(&play.call, Call::ReadFile(p) if p.project == FERNLEAF && p.file == recording.id),
        "{:?}",
        play.call
    );
    play.reply(FileContent {
        file: recording,
        data: Bytes(gif),
    });
    let session = app
        .vcx
        .read(|cx| app.window.read(cx).unwrap().session().clone());
    pump_until(
        &mut app.vcx,
        "the recording opens and decodes in the lightbox",
        |vcx| {
            bounds(vcx, "lightbox").is_some()
                && vcx.read(|cx| {
                    session
                        .read(cx)
                        .lightbox()
                        .is_some_and(|lightbox| lightbox.read(cx).frame().is_some())
                })
        },
    );
    assert_eq!(
        app.view::<ReviewView>()
            .read_with(&app.vcx, |r, _| r.task()),
        f.landing
    );
}
