//! An agent's page shows its memory notes and its skills as the daemon lists them from the
//! repositories, and the trials about it as the daemon lists them, against a scripted daemon on a
//! socket. The state is core's Fernleaf, whose agents have loaded the deploy skill and whose CEO
//! put a change to it on trial; the daemon here lists notes the state knows nothing of, as files a
//! driver wrote after the snapshot would be.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{Modifiers, TestAppContext, prelude::*};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::mpsc;
use x100_app::reflection::{Listed, Reflection, Section};
use x100_app::session::Session;
use x100_client::{Client, Options};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::git::CommitId;
use x100_core::id::AgentId;
use x100_core::memory::{NoteName, SkillName, SkillRef, SkillScope, SkillVersion};
use x100_core::party::Actor;
use x100_core::scratchpad::ScratchId;
use x100_core::testing::{FERNLEAF, START, daemon_log, deploy_skill, fernleaf};
use x100_core::time::Timestamp;
use x100_proto::{
    Call, ErrorCode, Id, LogPage, Memories, MemoryNote, Message, Page, Response, RpcError,
    ScratchNote, SkillInfo, Skills, Snapshot, Trials,
};

const WAIT: Duration = Duration::from_secs(20);

struct World {
    snapshot: Snapshot,
    /// An agent that has loaded the deploy skill, and the CEO, who has not.
    agent: AgentId,
    other: AgentId,
}

fn world() -> World {
    let f = fernleaf();
    let project = ProjectState::fold(&f.log).expect("the log folds");
    let agent = project
        .agents()
        .find(|a| !a.skills.is_empty())
        .map(|a| a.id)
        .expect("an agent that has loaded a skill");
    let daemon = DaemonState::fold(&daemon_log(START)).expect("the daemon's log folds");
    World {
        snapshot: Snapshot {
            daemon,
            projects: BTreeMap::from([(FERNLEAF, project)]),
        },
        agent,
        other: f.ceo,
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

fn skill(scope: SkillScope, name: &str, version: u32, description: &str) -> SkillInfo {
    SkillInfo {
        skill: SkillRef {
            scope,
            name: SkillName(name.into()),
        },
        version: SkillVersion(version),
        description: description.into(),
        body: format!(
            "---\nname: {name}\ndescription: {description}\nversion: {version}\n---\n\nSteps for {name}.\n"
        ),
    }
}

/// What the daemon lists: two notes, one of which the state does not know, and skills of the
/// project and of two agents.
fn memories(w: &World) -> Memories {
    let note = |name: &str, body: &str, sources: Vec<Seq>| MemoryNote {
        name: NoteName(name.into()),
        commit: CommitId("c0ffee".into()),
        written: Timestamp::from_millis(START.as_millis()),
        sources,
        body: body.into(),
    };
    let _ = w;
    Memories {
        notes: vec![
            note("stack.md", "We build on SQLite.", vec![Seq(2), Seq(5)]),
            note("auth.md", "Sessions live in KV.", vec![]),
            note("ship-needs-vpn", "make ship needs the VPN", vec![Seq(900)]),
        ],
        scratchpad: vec![ScratchNote {
            id: ScratchId(2),
            text: "tests live in crates/*/tests".into(),
            written: Timestamp::from_millis(START.as_millis() + 1_000),
            touched: Timestamp::from_millis(START.as_millis() + 2_000),
            expires: Some(Timestamp::from_millis(START.as_millis() + 7 * 86_400_000)),
            source: Seq(901),
        }],
    }
}

/// The log's events about the agent's memory, oldest first: two entries written, the first
/// promoted into a note and pruned with it, and a third written and pruned.
fn memory_events(w: &World) -> Vec<Envelope<ProjectEvent>> {
    let agent = w.agent;
    let at = |secs: u64| Timestamp::from_millis(START.as_millis() + secs * 1_000);
    let event = |seq: u64, event: ProjectEvent| Envelope {
        seq: Seq(seq),
        at: at(seq),
        by: Actor::Agent(agent),
        event,
    };
    let write = |seq: u64, entry: u32, text: &str| {
        event(
            seq,
            ProjectEvent::ScratchWritten {
                agent,
                entry: ScratchId(entry),
                text: text.into(),
                expires: None,
            },
        )
    };
    vec![
        write(900, 1, "make ship needs the VPN"),
        write(901, 2, "tests live in crates/*/tests"),
        event(
            902,
            ProjectEvent::ScratchPromoted {
                agent,
                entry: ScratchId(1),
                source: Seq(900),
                into: agent,
                note: NoteName("ship-needs-vpn".into()),
                commit: CommitId("c0ffee".into()),
                pruned: true,
            },
        ),
        write(903, 3, "a stale guess"),
        event(
            904,
            ProjectEvent::ScratchPruned {
                agent,
                entries: vec![ScratchId(3)],
            },
        ),
    ]
}

fn skills(w: &World) -> Skills {
    Skills {
        skills: vec![
            skill(SkillScope::Shared, "deploy", 3, "How to deploy."),
            skill(SkillScope::Shared, "lint", 1, "How to lint."),
            skill(SkillScope::Agent(w.agent), "tuning", 2, "Its own tuning."),
            skill(SkillScope::Agent(w.other), "secret", 1, "Another agent's."),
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
                Call::ListMemories(m) if m.agent == w.agent => {
                    send(ok(id, serde_json::to_value(memories(&w)).unwrap()))
                }
                Call::ListMemories(_) => send(ok(
                    id,
                    serde_json::to_value(Memories {
                        notes: vec![],
                        scratchpad: vec![],
                    })
                    .unwrap(),
                )),
                Call::ReadLog(r) => {
                    let mut events = memory_events(&w);
                    let Page::NewestFirst { before, limit } = r.page else {
                        panic!("the view reads the newest events: {:?}", r.page);
                    };
                    events.reverse();
                    let events = events
                        .into_iter()
                        .filter(|e| before.is_none_or(|b| e.seq < b))
                        .take(limit as usize)
                        .collect();
                    send(ok(
                        id,
                        serde_json::to_value(LogPage::Project { events }).unwrap(),
                    ))
                }
                Call::ListSkills(_) => send(ok(id, serde_json::to_value(skills(&w)).unwrap())),
                Call::ListTrials(_) => {
                    let trials = w.snapshot.projects[&FERNLEAF].trials().cloned().collect();
                    send(ok(id, serde_json::to_value(Trials { trials }).unwrap()))
                }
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
fn an_agents_page_lists_its_notes_and_skills_from_the_repositories() {
    // As the window tests: a plain test, since the client wakes GPUI's tasks from Tokio's threads.
    let mut cx = TestAppContext::single();
    let rt = tokio::runtime::Runtime::new().unwrap();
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
        let asked_trials = asked.lock().unwrap().contains(&"trials.list".to_owned());
        if listed.notes.len() == 3
            && !listed.scratchpad.is_empty()
            && listed.notes.iter().all(|n| n.body.is_some())
            && !listed.memory.scratchpad.history.is_empty()
            && listed.skills.len() == 3
            && asked_trials
        {
            break listed;
        }
        assert!(
            Instant::now() < until,
            "the page never listed them: {listed:#?}"
        );
    };

    // The notes are the files', including one the state has no record of, with what they cite.
    assert_eq!(
        names(&listed.notes),
        ["stack.md", "auth.md", "ship-needs-vpn"]
    );
    assert!(
        listed.notes[0].subtitle.ends_with("from log events #2, #5"),
        "{:?}",
        listed.notes[0]
    );
    assert_eq!(listed.notes[0].body.as_deref(), Some("We build on SQLite."));
    assert!(!listed.notes[1].subtitle.contains("from log events"));

    // The scratchpad is a section of its own: its entry is not among the notes, and it says when
    // it expires and how full the scratchpad is. Each tier's history has the promotion; the
    // prune of the third entry is only the scratchpad's.
    assert_eq!(names(&listed.scratchpad), ["Entry 2"]);
    assert!(
        listed.scratchpad[0].subtitle.contains("expires "),
        "{:?}",
        listed.scratchpad[0]
    );
    assert_eq!(
        listed.memory.scratchpad.usage.as_deref(),
        Some("1 of 24 entries, 28 of 8000 characters")
    );
    let history =
        |rows: &[x100_client::memory::HistoryRow]| rows.iter().map(|r| r.seq.0).collect::<Vec<_>>();
    assert_eq!(
        history(&listed.memory.scratchpad.history),
        [904, 903, 902, 901, 900]
    );
    assert_eq!(history(&listed.memory.long_term.history), [902]);
    assert!(
        listed.memory.scratchpad.history[0]
            .text
            .starts_with("Pruned 1 scratchpad entries")
    );

    // The skills are the project's and its own, not another agent's, with versions, and the one
    // it has loaded says so.
    assert_eq!(names(&listed.skills), ["deploy", "lint", "tuning"]);
    assert_eq!(
        listed.skills[0].subtitle,
        "shared \u{b7} version 3 \u{b7} loaded"
    );
    assert_eq!(listed.skills[1].subtitle, "shared \u{b7} version 1");
    assert_eq!(listed.skills[2].subtitle, "its own \u{b7} version 2");
    let body = listed.skills[0].body.as_deref().unwrap();
    assert!(
        body.contains("How to deploy.") && body.contains("Steps for deploy."),
        "{body}"
    );
    assert!(
        !body.contains("name: deploy"),
        "the front matter is not shown: {body}"
    );
    assert_eq!(deploy_skill().name.0, "deploy");

    let asked = asked.lock().unwrap().clone();
    assert!(asked.contains(&"memories.list".to_owned()), "{asked:?}");
    assert!(asked.contains(&"skills.list".to_owned()), "{asked:?}");

    // The trial of the deploy skill is about an agent that loaded it, with each arm's scores. The
    // other trial, of another agent's own skill, is not about this one.
    assert_eq!(listed.trials.len(), 1, "{:#?}", listed.trials);
    let t = &listed.trials[0];
    assert_eq!(t.change, "A change to the skill deploy");
    assert_eq!(t.state, "Committed");
    assert!(
        t.without
            .starts_with("Without the change: 6 of 9 checks passed over 3 runs"),
        "{t:#?}"
    );
    assert!(
        t.with
            .starts_with("With the change: 9 of 9 checks passed over 3 runs"),
        "{t:#?}"
    );
    assert_eq!(t.why, None);

    // Each part is folded to its row, with how many it holds, and draws no cards.
    let counts = |vcx: &gpui::VisualTestContext| {
        vcx.read(|cx| {
            view.read(cx)
                .sections(cx)
                .map(|s| (s.section, s.count, s.open))
        })
    };
    // The signals are the state's own, about this agent's work, newest first.
    let mine: Vec<_> = w.snapshot.projects[&FERNLEAF]
        .signals()
        .iter()
        .rev()
        .filter(|s| s.agent == Some(w.agent))
        .collect();
    assert!(
        !mine.is_empty(),
        "Fernleaf signals something about this agent"
    );
    assert_eq!(listed.signals.len(), mine.len());
    assert!(
        listed.signals[0]
            .subtitle
            .contains(&format!("event {}", mine[0].seq.0)),
        "{:#?}",
        listed.signals[0]
    );
    assert_eq!(
        counts(&vcx),
        [
            (Section::LongTerm, 3, false),
            (Section::Scratchpad, 1, false),
            (Section::Skills, 3, false),
            (Section::Trials, 1, false),
            (Section::Signals, mine.len(), false)
        ]
    );
    for row in [
        "section-long-term",
        "section-scratchpad",
        "section-skills",
        "section-trials",
        "section-signals",
    ] {
        assert!(vcx.debug_bounds(row).is_some(), "{row}");
    }
    for card in [
        "note-0",
        "scratch-0",
        "history-scratchpad",
        "skill-0",
        "trial-0",
    ] {
        assert!(
            vcx.debug_bounds(card).is_none(),
            "{card} drawn while folded"
        );
    }
    let folded = vcx.debug_bounds("section-skills").unwrap().top();

    // A click opens one part and shows its cards; the others stay folded.
    let click = |vcx: &mut gpui::VisualTestContext, row: &'static str| {
        let b = vcx.debug_bounds(row).unwrap();
        vcx.simulate_click(b.center(), Modifiers::none());
        vcx.run_until_parked();
    };
    click(&mut vcx, "section-long-term");
    assert!(vcx.debug_bounds("note-0").is_some() && vcx.debug_bounds("note-1").is_some());
    assert!(vcx.debug_bounds("history-long-term").is_some());
    assert!(
        vcx.debug_bounds("scratch-0").is_none(),
        "the tiers fold apart"
    );
    assert!(vcx.debug_bounds("skill-0").is_none());
    assert!(
        vcx.debug_bounds("section-skills").unwrap().top() > folded,
        "the cards push the next row down"
    );
    click(&mut vcx, "section-scratchpad");
    assert!(vcx.debug_bounds("scratch-0").is_some());
    assert!(vcx.debug_bounds("usage-scratchpad").is_some());
    assert!(vcx.debug_bounds("history-scratchpad").is_some());
    // Folded again, so the later parts have the window's room.
    click(&mut vcx, "section-long-term");
    click(&mut vcx, "section-scratchpad");
    click(&mut vcx, "section-skills");
    assert!(vcx.debug_bounds("skill-2").is_some());
    click(&mut vcx, "section-trials");
    assert!(vcx.debug_bounds("trial-0").is_some());
    assert!(vcx.debug_bounds("signal-0").is_none());
    click(&mut vcx, "section-signals");
    assert!(vcx.debug_bounds("signal-0").is_some());
    assert_eq!(
        counts(&vcx).map(|(_, _, open)| open),
        [false, false, true, true, true]
    );

    // Data arriving again leaves them open, and a second click folds one.
    vcx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("skill-0").is_some());
    click(&mut vcx, "section-skills");
    assert!(vcx.debug_bounds("skill-0").is_none());
    assert!(vcx.debug_bounds("trial-0").is_some());
}
