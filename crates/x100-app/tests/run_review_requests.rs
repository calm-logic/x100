mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use common::{bounds, click, icon_with_tip, leak, pump, pump_until, test_runtime};
use gpui::{
    ElementInputHandler, Entity, InputHandler, TestAppContext, VisualTestContext, WindowHandle,
};
use serde::Serialize;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::mpsc;
use x100_app::agents::RunView;
use x100_app::found::FileTarget;
use x100_app::review::ReviewView;
use x100_app::shell::Shell;
use x100_app::tabs::{Item, MainPanel, Open, TabId};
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
use x100_core::id::{ActionId, AgentId, CommentId, FileId, MessageId, TaskId};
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
            Call::ListThreads(list) => {
                let threads: Vec<_> = snapshot.projects[&list.project]
                    .runs()
                    .map(|r| &r.run)
                    .filter(|r| list.agent.is_none_or(|agent| agent == r.agent))
                    .map(|r| {
                        json!({
                            "key": ThreadKey::run(r.agent, r.id),
                            "run": r.id,
                            "task": r.task,
                            "state": "running",
                            "entries": 0,
                            "capture": {"type": "whole"},
                            "terminal": false
                        })
                    })
                    .collect();
                call.reply(json!({"threads": threads}));
            }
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
                        let from = match path.as_str() {
                            "site.txt" | "deleted.txt" => find.from,
                            "main-only.txt" => FileFrom::Main,
                            _ => return None,
                        };
                        Some(FoundPath {
                            path: path.clone(),
                            from,
                        })
                    })
                    .collect();
                call.reply(FoundPaths { found });
            }
            Call::ReadMergeDiff(_)
            | Call::SendChat(_)
            | Call::PostComment(_)
            | Call::SteerAgent(_)
            | Call::SendBackMerge(_)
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
            bounds(vcx, "tab-Tasks").is_some()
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

    fn run_view(&self) -> Entity<RunView> {
        self.vcx.read(|cx| {
            let main = self.main.read(cx);
            main.shown_view::<RunView>().expect("a run's tab is shown")
        })
    }

    fn run_draft(&self) -> String {
        self.run_view()
            .read_with(&self.vcx, |run, cx| run.draft(cx))
    }

    fn wait_for_send(&mut self) {
        let run = self.run_view();
        pump_until(&mut self.vcx, "the send has completed", |vcx| {
            !run.read_with(vcx, |run, cx| run.is_sending(cx))
        });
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

fn assert_agent_message(request: &Pending, agent: AgentId, body: &str) {
    assert!(
        matches!(&request.call, Call::SteerAgent(s)
            if s.project == FERNLEAF && s.agent == agent && s.body == body),
        "{:?}",
        request.call
    );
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
    let subagent = old.child("toolu_helper");

    app.open_tab(Open::Run(old.clone()));
    assert!(bounds(&mut app.vcx, "message-target").is_none());
    assert!(bounds(&mut app.vcx, "add-files").is_some());
    click(&mut app.vcx, "thread-input");
    app.vcx.simulate_input("To the earlier assignment");
    app.close_tab();
    app.open_tab(Open::Run(old.clone()));
    assert_eq!(app.run_draft(), "To the earlier assignment");
    click(&mut app.vcx, "thread-task-run");
    assert_eq!(
        app.vcx.read(|cx| app.main.read(cx).shown_item().cloned()),
        Some(x100_app::tabs::Item::Task(f.api))
    );
    click(&mut app.vcx, "thread-input");
    app.vcx.simulate_input("On the earlier task");
    app.submit();
    let comment = app.request();
    assert_task_message(&comment, f.api, "On the earlier task");
    comment.reply(posted());
    app.close_tab();

    app.open_tab(Open::Run(subagent));
    assert_eq!(app.run_draft(), "");
    click(&mut app.vcx, "thread-input");
    app.vcx.simulate_input("Separate child draft");
    app.open_tab(Open::Run(old.clone()));
    assert_eq!(app.run_draft(), "To the earlier assignment");
    app.submit();
    let earlier = app.request();
    assert_agent_message(&earlier, f.backend, "To the earlier assignment");

    app.close_tab();
    app.open_tab(Open::Run(old.clone()));
    app.submit();
    app.no_request();
    assert_eq!(app.run_draft(), "To the earlier assignment");

    app.open_tab(Open::Run(new.clone()));
    assert_eq!(app.run_draft(), "");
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
    app.open_tab(Open::Run(new.clone()));
    assert_eq!(app.run_draft(), "A message to Backend");
    app.submit();
    app.no_request();
    app.close_tab();

    later.refuse("The agent is busy.");
    earlier.reply(json!({}));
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
    app.wait_for_send();
    assert_eq!(app.run_draft(), "A message to Backend");
    assert!(bounds(&mut app.vcx, "message-target").is_none());
    app.submit();
    let retry = app.request();
    assert_agent_message(&retry, f.backend, "A message to Backend");

    app.vcx.simulate_input("!");
    app.vcx.simulate_keystrokes("backspace");
    assert_eq!(app.run_draft(), "A message to Backend");
    retry.reply(json!({}));
    app.wait_for_send();
    assert_eq!(app.run_draft(), "A message to Backend");
    app.submit();
    let revised = app.request();
    assert_agent_message(&revised, f.backend, "A message to Backend");
    revised.reply(json!({}));
    let run = app.view::<RunView>();
    pump_until(&mut app.vcx, "the submitted revision is removed", |vcx| {
        vcx.read(|cx| run.read(cx).draft(cx).is_empty())
    });
}

#[test]
fn the_lead_run_focuses_chat_each_time_it_opens_and_answers_the_open_question() {
    let f = fernleaf();
    let at = f
        .log
        .iter()
        .position(|envelope| {
            matches!(&envelope.event,
        ProjectEvent::MessageSent(message) if message.id == f.question)
        })
        .unwrap();
    let state = ProjectState::fold(&f.log[..=at]).unwrap();
    let lead = ThreadKey::run(f.lead, state.latest_run(f.lead).unwrap().run.id);
    assert!(state.open_questions().any(|q| q.message.id == f.question));

    let mut app = App::open(&state);
    click(&mut app.vcx, "lead-run");
    assert_eq!(
        app.vcx.read(|cx| app.main.read(cx).shown_item().cloned()),
        Some(Item::Run(lead.clone()))
    );
    assert!(bounds(&mut app.vcx, "thread-input").is_none());
    icon_with_tip(
        &mut app.vcx,
        "focus-lead-composer",
        "Focus the Lead chat composer",
    );
    click(&mut app.vcx, "focus-lead-composer");
    app.vcx.simulate_input("Forest");

    app.close_tab();
    app.open_tab(Open::Run(lead.clone()));
    assert!(bounds(&mut app.vcx, "thread-input").is_none());
    click(&mut app.vcx, "focus-lead-composer");
    app.vcx.simulate_input(" greens, please.");
    app.no_request();
    app.vcx.simulate_keystrokes("enter");

    let response = app.request();
    assert!(
        matches!(&response.call, Call::SendChat(p)
        if p.project == FERNLEAF && p.body == "free-form: Forest greens, please."
            && p.in_reply_to == Some(f.question)),
        "{:?}",
        response.call
    );
    response.reply(x100_proto::ChatSent {
        message: MessageId::from_u128(7),
        granted: vec![],
    });
    app.no_request();

    let mut log = LogBuilder::after(f.log[..=at].to_vec());
    let task = log.open_delegated(
        Party::Builder,
        f.lead,
        "A lead task",
        "Follow up",
        Effort::Medium,
    );
    let bound = ThreadKey::run(f.lead, log.id(x100_core::id::RunId::new));
    log.push(
        Actor::Daemon,
        ProjectEvent::RunOpened(Run {
            id: bound.run,
            agent: bound.agent,
            task: Some(task),
            purpose: RunPurpose::Work,
            parent: Some(lead.run),
            continues: None,
        }),
    );
    app.push(log.finish().into_iter().skip(at + 1));
    app.open_tab(Open::Run(bound));
    pump_until(
        &mut app.vcx,
        "the bound lead run has a task comment composer",
        |vcx| bounds(vcx, "thread-input").is_some() && bounds(vcx, "focus-lead-composer").is_some(),
    );
    click(&mut app.vcx, "thread-input");
    let composer = app
        .run_view()
        .read_with(&app.vcx, |v, _| v.composer().clone());
    composer.update(&mut app.vcx, |v, cx| {
        v.attach(vec!["not-a-file".into()], cx)
    });
    app.no_request();
    app.vcx.simulate_input("A comment for the task");
    app.vcx.simulate_keystrokes("enter");
    assert!(
        app.run_view().read_with(&app.vcx, |v, cx| v.is_sending(cx)),
        "task send did not start, draft {:?}",
        app.run_draft()
    );
    let comment = app.request();
    assert_task_message(&comment, task, "A comment for the task");
    comment.reply(posted());
    app.wait_for_send();
}

#[test]
fn a_native_child_of_lead_addresses_its_parent_and_keeps_the_question() {
    let f = fernleaf();
    let at = f
        .log
        .iter()
        .position(|e| matches!(&e.event, ProjectEvent::MessageSent(m) if m.id == f.question))
        .unwrap();
    let state = ProjectState::fold(&f.log[..=at]).unwrap();
    let key = ThreadKey::run(f.lead, state.latest_run(f.lead).unwrap().run.id);
    let mut app = App::open(&state);
    app.open_tab(Open::Run(key.child("toolu_sub")));
    click(&mut app.vcx, "thread-input");
    app.vcx.simulate_input("Forest");
    app.submit();
    let request = app.request();
    assert!(
        matches!(&request.call, Call::SendChat(p) if p.body == "free-form: Forest" && p.in_reply_to == Some(f.question))
    );
    request.reply(x100_proto::ChatSent {
        message: MessageId::from_u128(7),
        granted: vec![],
    });
    app.wait_for_send();
}

#[test]
fn the_workers_model_goes_only_to_that_agent() {
    let f = fernleaf();
    let mut log = LogBuilder::after(f.log);
    log.push(
        Actor::Builder,
        ProjectEvent::AgentPickSet {
            agent: f.tech,
            pick: Some(x100_core::message::ChatPick {
                model: Some(x100_core::harness::ModelName(
                    "temporarily-unavailable".into(),
                )),
                ..Default::default()
            }),
        },
    );
    let state = log.state();
    let mut app = App::open(state);
    app.open_tab(Open::Run(ThreadKey::run(f.backend, f.backend_lease.run)));
    click(&mut app.vcx, "run-model-picker");
    assert!(bounds(&mut app.vcx, "model-fix-subagents").is_none());
    click(&mut app.vcx, "model-option-gpt-codex");
    app.vcx.simulate_keystrokes("escape");
    click(&mut app.vcx, "thread-input");
    app.vcx.simulate_input("Check this endpoint");
    app.submit();
    let request = app.request();
    assert!(
        matches!(&request.call, Call::SteerAgent(s)
        if s.agent == f.backend && s.pick.as_ref().is_some_and(|pick|
        !pick.fix_subagents && pick.model.as_ref().is_some_and(|m| m.0 == "gpt-codex"))),
        "{:?}",
        request.call
    );
    request.reply(json!({}));
    app.wait_for_send();
    app.open_tab(Open::Run(ThreadKey::run(
        f.tech,
        state.latest_run(f.tech).unwrap().run.id,
    )));
    click(&mut app.vcx, "thread-input");
    app.vcx.simulate_input("Hello Tech");
    app.submit();
    let request = app.request();
    assert!(matches!(&request.call, Call::SteerAgent(s) if s.agent == f.tech && s.pick.is_none()));
    request.reply(json!({}));
    app.wait_for_send();
}

#[test]
fn composition_survives_the_other_view_acknowledging_a_send_and_commits_on_unmark() {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let key = ThreadKey::run(f.backend, f.backend_lease.run);
    let other = ThreadKey::run(f.tech, state.latest_run(f.tech).unwrap().run.id);
    let mut app = App::open(&state);
    app.open_tab(Open::Run(other));
    click(&mut app.vcx, "thread-input");
    app.vcx.simulate_input("To Tech");
    app.vcx.simulate_keystrokes("enter");
    let other_send = app.request();
    assert!(matches!(&other_send.call, Call::SteerAgent(s) if s.agent == f.tech));
    let other_view = app.run_view();
    app.open_tab(Open::Run(key.child("toolu_helper")));
    click(&mut app.vcx, "thread-input");
    app.vcx.simulate_input("Hello ");
    app.vcx.simulate_keystrokes("enter");
    let earlier = app.request();
    assert!(matches!(&earlier.call, Call::SteerAgent(s)
        if s.body == "Hello " && s.agent == f.backend));

    let child_view = app.run_view();
    app.open_tab(Open::Run(key));
    assert_eq!(app.run_draft(), "");
    click(&mut app.vcx, "thread-input");
    app.vcx.simulate_input("Hello ");
    app.submit();
    let current = app.request();
    assert!(matches!(&current.call, Call::SteerAgent(s)
        if s.body == "Hello " && s.agent == f.backend));
    app.vcx.simulate_keystrokes("end");
    let run = app.run_view();
    let input = run.read_with(&app.vcx, |run, _| run.input().clone());
    let input_bounds = bounds(&mut app.vcx, "thread-input").unwrap();
    let mut ime = ElementInputHandler::new(input_bounds, input);
    app.vcx.update(|window, cx| {
        ime.replace_and_mark_text_in_range(None, "漢", Some(0..1), window, cx);
    });
    app.no_request();
    other_send.reply(json!({}));
    pump_until(&mut app.vcx, "the other run's send has completed", |vcx| {
        !other_view.read_with(vcx, |run, cx| run.is_sending(cx))
    });
    assert_eq!(app.run_draft(), "Hello 漢");
    earlier.reply(json!({}));
    pump_until(
        &mut app.vcx,
        "the child's acknowledged draft clears",
        |vcx| {
            child_view.read_with(vcx, |run, cx| {
                !run.is_sending(cx) && run.draft(cx).is_empty()
            })
        },
    );

    current.reply(json!({}));
    app.wait_for_send();
    assert_eq!(app.run_draft(), "Hello 漢");
    app.vcx.simulate_keystrokes("enter");
    click(&mut app.vcx, "thread-send");
    app.no_request();
    assert!(bounds(&mut app.vcx, "message-target").is_none());
    assert_eq!(app.run_draft(), "Hello 漢");
    app.vcx.update(|window, cx| {
        assert_eq!(ime.marked_text_range(window, cx), Some(6..7));
        assert_eq!(
            ime.selected_text_range(false, window, cx).unwrap().range,
            6..7
        );
        ime.unmark_text(window, cx);
        assert_eq!(ime.marked_text_range(window, cx), None);
    });
    app.vcx.update(|window, cx| {
        assert_eq!(
            ime.selected_text_range(false, window, cx).unwrap().range,
            6..7
        );
    });
    click(&mut app.vcx, "thread-send");
    let sent = app.request();
    assert_agent_message(&sent, f.backend, "Hello 漢");
    sent.reply(json!({}));
    app.wait_for_send();
    assert!(app.run_draft().is_empty());

    click(&mut app.vcx, "thread-input");
    app.vcx.update(|window, cx| {
        ime.replace_and_mark_text_in_range(None, "仮", None, window, cx);
        ime.replace_and_mark_text_in_range(None, "", None, window, cx);
    });
    assert!(app.run_draft().is_empty());
    app.vcx.update(|window, cx| {
        ime.replace_and_mark_text_in_range(None, "仮", None, window, cx);
        ime.replace_text_in_range(None, "確", window, cx);
        ime.replace_and_mark_text_in_range(None, "定", Some(0..1), window, cx);
    });
    assert!(bounds(&mut app.vcx, "finish-composition").is_none());
    click(&mut app.vcx, "composer-input");
    assert!(bounds(&mut app.vcx, "finish-composition").is_some());
    click(&mut app.vcx, "finish-composition");
    app.vcx.update(|window, cx| {
        assert_eq!(
            ime.selected_text_range(false, window, cx).unwrap().range,
            1..2
        );
    });
    app.no_request();
    assert!(bounds(&mut app.vcx, "finish-composition").is_none());
    app.vcx.simulate_keystrokes("enter");
    let sent = app.request();
    assert_agent_message(&sent, f.backend, "確定");
    sent.reply(json!({}));
    app.wait_for_send();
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
    app.vcx
        .simulate_resize(gpui::size(gpui::px(1560.), gpui::px(1050.)));
    app.open_tab(Open::Review(f.landing));
    let view = app.view::<ReviewView>();
    let late_a = expect_page(&mut app, f.landing, 0);
    view.update(&mut app.vcx, |r, cx| r.load(1, cx));
    let late_page = expect_page(&mut app, f.landing, 1);
    view.update(&mut app.vcx, |r, cx| r.load(0, cx));
    expect_page(&mut app, f.landing, 0).reply(diff(f.landing, &a, 0));
    pump_until(&mut app.vcx, "the first candidate is visible", |vcx| {
        bounds(vcx, "review-approve").is_some()
    });
    late_page.reply(diff(f.landing, &a, 1));
    pump(&mut app.vcx);
    assert!(view.read_with(
        &app.vcx,
        |r, _| matches!(r.diff(), Some(Ok(d)) if d.commit == a && d.page == 0)
    ));
    click(&mut app.vcx, "review-note");
    app.vcx.simulate_input("An old send-back note");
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
    click(&mut app.vcx, "review-comment-input");
    app.vcx.simulate_keystrokes("enter");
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
    pump_until(&mut app.vcx, "approval has completed", |vcx| {
        !view.read_with(vcx, |r, _| r.is_working())
    });

    for (sent, edited) in [("", Some("A new note")), ("A new note", None), ("", None)] {
        click(&mut app.vcx, "review-send-back");
        let send_back = app.request();
        assert!(
            matches!(&send_back.call, Call::SendBackMerge(p)
            if p.project == FERNLEAF && p.task == f.landing && p.note == sent),
            "{:?}",
            send_back.call
        );
        if let Some(edit) = edited {
            click(&mut app.vcx, "review-note");
            app.vcx.simulate_input(edit);
        }
        send_back.reply(json!({}));
        pump_until(&mut app.vcx, "send back has completed", |vcx| {
            !view.read_with(vcx, |r, _| r.is_working())
        });
    }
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
fn review_links_open_current_files_full_logs_recordings_and_report_references() {
    use x100_core::repo_file::FileKind;
    use x100_core::review::{CheckOutcome, CheckRun, CheckSpec};
    use x100_core::task::TaskEvent;

    let mut f = fernleaf();
    let report = f
        .log
        .iter_mut()
        .find_map(|e| match &mut e.event {
            ProjectEvent::Task {
                task,
                event: TaskEvent::Reported(report),
            } if *task == f.landing => Some(report),
            _ => None,
        })
        .expect("the landing page report");
    report.summary = format!("`{}` needs a follow-up.", f.bug);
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
    let mut page = diff(f.landing, &commit, 0);
    for (path, status) in [
        ("main-only.txt", FileStatus::Modified),
        ("deleted.txt", FileStatus::Deleted),
        ("absent.txt", FileStatus::Added),
    ] {
        page.changed.push(Changed {
            path: path.into(),
            old_path: None,
            status,
            added: Some(u32::from(status != FileStatus::Deleted)),
            removed: Some(u32::from(status != FileStatus::Added)),
            page: 0,
        });
        page.files.push(FileDiff {
            path: path.into(),
            old_path: None,
            status,
            body: FileBody::Nothing,
        });
    }
    expect_page(&mut app, f.landing, 0).reply(page);

    pump_until(&mut app.vcx, "the changed file has resolved", |vcx| {
        bounds(vcx, "review-file-site.txt").is_some()
    });
    let review = app.view::<ReviewView>();
    assert!(
        review.read_with(&app.vcx, |r, _| r.rows().iter().any(|row| matches!(row,
        x100_client::review::Row::Line { text, .. } if text == &commit.0)))
    );
    pump_until(&mut app.vcx, "the main fallback has resolved", |vcx| {
        bounds(vcx, "review-file-main-only.txt").is_some()
    });
    for path in ["deleted.txt", "absent.txt"] {
        assert!(bounds(&mut app.vcx, leak(format!("review-file-text-{path}"))).is_some());
        assert!(bounds(&mut app.vcx, leak(format!("review-file-{path}"))).is_none());
    }
    let link = bounds(&mut app.vcx, "review-file-site.txt").unwrap();
    app.vcx
        .simulate_mouse_move(link.center(), None, gpui::Modifiers::none());
    app.vcx.executor().advance_clock(Duration::from_millis(500));
    pump(&mut app.vcx);
    assert!(
        bounds(
            &mut app.vcx,
            "hover-tip: Open the current file in Frontend’s worktree for this review, with main as a fallback."
        )
        .is_some()
    );
    click(&mut app.vcx, "review-file-site.txt");
    let file_request = app.request();
    let from = FileFrom::Run {
        agent: f.frontend,
        run,
    };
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
        read_from: ReadFrom::Run {
            agent: f.frontend,
            run,
        },
        size: file.len() as u64,
        kind: FileKind::Text,
        media_type: "text/plain".into(),
        offset: 0,
        data: Bytes(file.to_vec()),
        cut: false,
    });
    assert_loaded(&mut app, file);

    app.open_tab(Open::Review(f.landing));
    click(&mut app.vcx, "review-file-main-only.txt");
    let fallback = app.request();
    assert!(matches!(&fallback.call, Call::ReadPath(p)
        if p.project == FERNLEAF && p.path == "main-only.txt" && p.from == FileFrom::Main));
    let main_copy = b"Current main bytes.";
    fallback.reply(PathContent {
        path: "main-only.txt".into(),
        absolute: "/fixture/main-only.txt".into(),
        read_from: ReadFrom::Main {
            commit: CommitId("main-now".into()),
        },
        size: main_copy.len() as u64,
        kind: FileKind::Text,
        media_type: "text/plain".into(),
        offset: 0,
        data: Bytes(main_copy.to_vec()),
        cut: false,
    });
    assert_loaded(&mut app, main_copy);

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
    click(&mut app.vcx, "lightbox-close");
    let report = bounds(&mut app.vcx, "review-report").unwrap();
    app.vcx.simulate_click(
        gpui::point(report.left() + gpui::px(8.), report.top() + gpui::px(9.)),
        gpui::Modifiers::none(),
    );
    pump(&mut app.vcx);
    assert_eq!(
        app.vcx.read(|cx| app.main.read(cx).shown_item().cloned()),
        Some(x100_app::tabs::Item::Task(f.bug))
    );
}
