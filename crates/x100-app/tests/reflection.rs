#[path = "../../x100d/tests/common/runtime.rs"]
mod test_runtime;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{TestAppContext, prelude::*};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::mpsc;
use x100_app::reflection::{Listed, Pane, Reflection};
use x100_app::session::Session;
use x100_client::{Client, Options};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::git::CommitId;
use x100_core::id::AgentId;
use x100_core::skill::{SkillName, SkillOrigin, SkillVersion};
use x100_core::testing::{FERNLEAF, START, daemon_log, deploy_skill, fernleaf};
use x100_proto::{Call, ErrorCode, Id, Message, Response, RpcError, SkillInfo, Skills, Snapshot};

const WAIT: Duration = Duration::from_secs(20);

struct World {
    snapshot: Snapshot,
    agent: AgentId,
}

fn world() -> World {
    let f = fernleaf();
    let project = ProjectState::fold(&f.log).expect("the log folds");
    let agent = project
        .agents()
        .find(|a| !a.skills.is_empty() && project.signals().iter().any(|s| s.agent == Some(a.id)))
        .map(|a| a.id)
        .expect("an agent that has loaded a skill and has a signal");
    let daemon = DaemonState::fold(&daemon_log(START)).expect("the daemon's log folds");
    World {
        snapshot: Snapshot {
            daemon,
            projects: BTreeMap::from([(FERNLEAF, project)]),
        },
        agent,
    }
}

fn ok(id: Id, result: serde_json::Value) -> String {
    Message::Response(Response {
        id: Some(id),
        outcome: Ok(result),
    })
    .to_line()
}

fn err(id: Id, code: ErrorCode, message: &str) -> String {
    Message::Response(Response::err(Some(id), RpcError::new(code, message))).to_line()
}

fn skill(
    origin: SkillOrigin,
    shadows: Option<SkillOrigin>,
    name: &str,
    version: u32,
    rev: &str,
    description: &str,
) -> SkillInfo {
    SkillInfo {
        name: SkillName(name.into()),
        origin,
        version: SkillVersion(version),
        revision: Some(CommitId(rev.into())),
        shadows,
        shadowed: false,
        description: description.into(),
        body: format!(
            "---\nname: {name}\ndescription: {description}\nversion: {version}\n---\n\nSteps for {name}.\n"
        ),
        assets_path: None,
    }
}

fn skills() -> Skills {
    Skills {
        skills: vec![
            skill(
                SkillOrigin::Project,
                Some(SkillOrigin::Library),
                "deploy",
                3,
                "1234567890abcdef",
                "How to deploy.",
            ),
            skill(
                SkillOrigin::Library,
                None,
                "lint",
                1,
                "abcdef1234567890",
                "How to lint.",
            ),
        ],
    }
}

async fn serve(listener: UnixListener, w: Arc<World>, asked: Arc<Mutex<Vec<String>>>) {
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
            asked.lock().unwrap().push(request.call.method().to_owned());
            let id = request.id.clone();
            let send = |line: String| out.send(line).unwrap();
            match request.call {
                Call::Hello(_) => send(ok(
                    id,
                    serde_json::to_value(x100_proto::handshake::welcome()).unwrap(),
                )),
                Call::Subscribe(_) => send(ok(
                    id,
                    serde_json::json!({"subscription": 1, "snapshot": w.snapshot}),
                )),
                Call::ListSkills(_) => send(ok(id, serde_json::to_value(skills()).unwrap())),
                Call::Unsubscribe(_) => send(ok(id, serde_json::json!({}))),
                _ => send(err(id, ErrorCode::NotFound, "not scripted")),
            }
        }
    }
}

fn names(cards: &[x100_app::reflection::Card]) -> Vec<&str> {
    cards.iter().map(|c| c.name.as_str()).collect()
}

#[test]
fn an_agents_page_lists_skills_and_events_with_no_memory_pane() {
    assert_eq!(Pane::ALL.len(), 2);
    assert!(Pane::ALL.iter().all(|(_, name, _)| *name != "Memory"));

    let mut cx = TestAppContext::single();
    let rt = test_runtime::runtime();
    let w = Arc::new(world());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x100d.sock");
    let client = rt.block_on(async {
        let listener = UnixListener::bind(&socket).unwrap();
        tokio::spawn(serve(listener, Arc::clone(&w), Arc::clone(&asked)));
        Client::connect(Options::new(&socket, "test"))
            .await
            .unwrap()
    });
    let agent = w.agent;
    let (view, vcx) = cx.add_window_view(move |_, cx| {
        let session =
            cx.new(|cx| Session::with_notifier(client, std::sync::Arc::new(|_, _| {}), cx));
        Reflection::new(session, FERNLEAF, agent, cx)
    });
    let mut vcx = vcx.clone();

    let until = Instant::now() + WAIT;
    let listed: Listed = loop {
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
        let listed = vcx.read(|cx| view.read(cx).listed(cx));
        if listed.skills.len() == 2 && listed.skills.iter().all(|s| s.body.is_some()) {
            break listed;
        }
        assert!(
            Instant::now() < until,
            "the page never listed them: {listed:#?}"
        );
    };

    assert_eq!(names(&listed.skills), ["deploy", "lint"]);
    assert_eq!(
        listed.skills[0].subtitle,
        "project \u{b7} shadows library \u{b7} version 3 \u{b7} 1234567 \u{b7} loaded"
    );
    assert_eq!(
        listed.skills[1].subtitle,
        "library \u{b7} version 1 \u{b7} abcdef1"
    );
    let body = listed.skills[0].body.as_deref().unwrap();
    assert!(
        body.contains("How to deploy.") && body.contains("Steps for deploy."),
        "{body}"
    );
    assert!(!body.contains("name: deploy"), "{body}");
    assert_eq!(deploy_skill().0, "deploy");

    let asked = asked.lock().unwrap().clone();
    assert!(!asked.contains(&"memories.list".to_owned()), "{asked:?}");
    assert!(asked.contains(&"skills.list".to_owned()), "{asked:?}");

    let mine: Vec<_> = w.snapshot.projects[&FERNLEAF]
        .signals()
        .iter()
        .rev()
        .filter(|s| s.agent == Some(w.agent))
        .collect();
    assert!(!mine.is_empty());
    assert_eq!(listed.signals.len(), mine.len());
    assert!(vcx.debug_bounds("section-trials").is_none());
    for (kind, shown, hidden) in [
        (Pane::Skills, "skill-0", "signal-0"),
        (Pane::Events, "signal-0", "skill-0"),
    ] {
        view.update(&mut vcx, |r, cx| {
            r.pane = Some(kind);
            cx.notify();
        });
        vcx.run_until_parked();
        assert!(vcx.debug_bounds(shown).is_some(), "{shown}");
        assert!(vcx.debug_bounds(hidden).is_none(), "{hidden}");
    }
}
