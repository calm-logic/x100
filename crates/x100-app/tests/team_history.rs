//! The Team tab's History, against a scripted daemon on a socket: the state is core's Fernleaf
//! with the project's setting on and a change the chief made by itself from a reflection. The
//! history shows it newest first with the signal behind it, the first team under it with no
//! Revert, and Revert sends `team.revert` for that change.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{Modifiers, TestAppContext, prelude::*};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::mpsc;
use x100_app::session::Session;
use x100_app::team::TeamHistory;
use x100_client::{Client, Options};
use x100_core::action::{
    Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::agent::{Agent, Position};
use x100_core::effort::EffortRange;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{ActionId, AgentId, DriverId, TaskId};
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::project::SettingChange;
use x100_core::signal::{Reflection, Trigger};
use x100_core::task::{Assignment, Opening, Task};
use x100_core::team::{TeamChanged, TeamStep};
use x100_core::testing::{FERNLEAF, START, daemon_log, fernleaf};
use x100_proto::{Call, ErrorCode, Id, Message, Response, RpcError, Snapshot};

const WAIT: Duration = Duration::from_secs(20);

fn push(state: &mut ProjectState, by: Actor, event: ProjectEvent) -> Seq {
    let seq = Seq(state.seq().unwrap().0 + 1);
    let at = state.project().unwrap().created;
    state.apply(&Envelope { seq, at, by, event }).unwrap();
    seq
}

/// Fernleaf, then the setting turned on, a reflection, and a lead the chief added under it, as
/// the desk appends them. Returns the state, the change's event and the signal it cites.
fn world() -> (ProjectState, Seq, Seq) {
    let f = fernleaf();
    let mut s = ProjectState::fold(&f.log).unwrap();
    let ceo = f.ceo;
    let on = ProjectEvent::SettingChanged(SettingChange::ReshapeTeam(true));
    push(&mut s, Actor::Builder, on);
    let task = TaskId::from_u128(0x5ef);
    let opened = ProjectEvent::TaskOpened {
        task: Task {
            id: task,
            title: "Reflect".into(),
            ask: "Reflect.".into(),
            part: None,
            raised_by: Party::Builder,
            attachments: vec![],
            parent: None,
            serves: None,
        },
        opening: Opening::Delegated(Assignment {
            delegator: Party::Builder,
            assignee: ceo,
            effort: x100_core::effort::Effort::Medium,
        }),
    };
    push(&mut s, Actor::Daemon, opened);
    let started = ProjectEvent::ReflectionStarted(Reflection {
        task,
        trigger: Trigger::Schedule,
    });
    push(&mut s, Actor::Daemon, started);
    let signal = s.signals().last().unwrap().seq;
    let action = ActionId::from_u128(0xc0de);
    let proposed = ProjectEvent::ActionProposed(Action {
        id: action,
        agent: ceo,
        request: Request::Tool {
            driver: DriverId::from_u128(1),
            call: x100_core::tool::ToolCall::ProposeChange(x100_core::tool::Proposal::Team {
                changes: vec![],
                telemetry: String::new(),
                team_toml: String::new(),
                signals: vec![signal],
            }),
        },
    });
    push(&mut s, Actor::Agent(ceo), proposed);
    let classified = ActionEvent::Classified(Classification {
        kind: ActionKind::TeamChange,
        risk: Risk::Low,
        by: ClassifiedBy::Rules,
        why: "the chief's own [tool.team_change.chief]".into(),
    });
    for event in [classified, ActionEvent::Allowed] {
        push(
            &mut s,
            Actor::Daemon,
            ProjectEvent::Action { action, event },
        );
    }
    let research = Agent {
        id: AgentId::from_u128(0x7ea),
        role: "Research".into(),
        charter: "Finds out why the score is flat.".into(),
        position: Position::Lead {
            effort: EffortRange::FULL,
            budget: Money::from_dollars(1),
        },
        appearance: Default::default(),
    };
    let changed = ProjectEvent::TeamChanged(TeamChanged {
        action: Some(action),
        signals: vec![signal],
        why: "The score has been flat for three rounds.".into(),
        steps: vec![TeamStep::Join(research)],
        reverts: None,
    });
    let seq = push(&mut s, Actor::Agent(ceo), changed);
    let done = ProjectEvent::Action {
        action,
        event: ActionEvent::CarriedOut,
    };
    push(&mut s, Actor::Daemon, done);
    (s, seq, signal)
}

fn ok(id: Id, result: serde_json::Value) -> String {
    Message::Response(Response {
        id: Some(id),
        outcome: Ok(result),
    })
    .to_line()
}

async fn serve(listener: UnixListener, snapshot: Snapshot, asked: Arc<Mutex<Vec<Call>>>) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        let (read, mut write) = stream.into_split();
        let (out, mut lines_out) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = lines_out.recv().await {
                write.write_all(line.as_bytes()).await.unwrap();
                write.write_all(b"\n").await.unwrap();
            }
        });
        let mut lines = BufReader::new(read).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(Message::Request(request)) = Message::parse(&line) else {
                panic!("not a request: {line}");
            };
            asked.lock().unwrap().push(request.call.clone());
            let id = request.id.clone();
            let send = |line: String| out.send(line).unwrap();
            match request.call {
                Call::Hello(_) => send(ok(
                    id,
                    serde_json::to_value(x100_proto::handshake::welcome()).unwrap(),
                )),
                Call::Subscribe(_) => send(ok(
                    id,
                    serde_json::json!({"subscription": 1, "snapshot": snapshot}),
                )),
                Call::RevertTeamChange(_) | Call::Unsubscribe(_) => {
                    send(ok(id, serde_json::json!({})))
                }
                _ => send(
                    Message::Response(Response::err(
                        Some(id),
                        RpcError::new(ErrorCode::NotFound, "not scripted"),
                    ))
                    .to_line(),
                ),
            }
        }
    }
}

#[test]
fn the_history_shows_the_chiefs_change_with_its_signal_and_reverts_it() {
    let mut cx = TestAppContext::single();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (project, change, signal) = world();
    let snapshot = Snapshot {
        daemon: DaemonState::fold(&daemon_log(START)).unwrap(),
        projects: BTreeMap::from([(FERNLEAF, project)]),
    };
    let asked = Arc::new(Mutex::new(Vec::new()));
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x100d.sock");
    let client = rt.block_on(async {
        let listener = UnixListener::bind(&socket).unwrap();
        tokio::spawn(serve(listener, snapshot, Arc::clone(&asked)));
        Client::connect(Options::new(&socket, "test"))
            .await
            .unwrap()
    });
    let (view, vcx) = cx.add_window_view(move |_, cx| {
        let session =
            cx.new(|cx| Session::with_notifier(client, std::sync::Arc::new(|_, _| {}), cx));
        TeamHistory::new(session, FERNLEAF, cx)
    });
    let mut vcx = vcx.clone();
    let until = Instant::now() + WAIT;
    let lines = loop {
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
        let lines = vcx.read(|cx| view.read(cx).lines().to_vec());
        if !lines.is_empty() {
            break lines;
        }
        assert!(Instant::now() < until, "the history never filled");
    };

    // Newest first: the chief's change by the setting, then the first team, which has no Revert.
    assert_eq!(lines.len(), 2, "{lines:#?}");
    let chief = &lines[0];
    assert_eq!(chief.seq, change);
    assert_eq!(chief.by, "The chief, by the project's setting");
    assert_eq!(chief.what, "added Research as a lead");
    assert_eq!(chief.why, "The score has been flat for three rounds.");
    assert_eq!(chief.signals.len(), 1);
    assert!(
        chief.signals[0].starts_with(&format!("#{} ", signal.0)),
        "{:?}",
        chief.signals
    );
    assert_eq!(chief.revert, Ok(()));
    assert_eq!(lines[1].by, "The chief formed the team");
    assert!(lines[1].revert.is_err());

    let selector: &'static str = Box::leak(format!("revert-{}", change.0).into_boxed_str());
    let b = vcx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("nothing drawn as {selector}"));
    vcx.simulate_click(b.center(), Modifiers::none());
    let until = Instant::now() + WAIT;
    loop {
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
        let sent = asked.lock().unwrap().iter().any(|c| {
            matches!(c, Call::RevertTeamChange(r) if r.project == FERNLEAF && r.change == change)
        });
        if sent {
            break;
        }
        assert!(Instant::now() < until, "Revert sent no team.revert");
    }
    let formed: &'static str = Box::leak(format!("revert-{}", lines[1].seq.0).into_boxed_str());
    assert!(
        vcx.debug_bounds(formed).is_none(),
        "the first team has no Revert"
    );
}
