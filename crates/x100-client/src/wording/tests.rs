use super::*;
use x100_core::testing::{daemon_log, fernleaf};

#[test]
fn every_event_of_the_fernleaf_run_reads_as_a_sentence() {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).expect("the scenario folds");
    let daemon = DaemonState::fold(&daemon_log(x100_core::testing::START)).expect("folds");
    let files = HashMap::new();
    let names = Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let lines: Vec<Line> = f.log.iter().map(|e| line(e, &names)).collect();
    assert_eq!(lines.len(), f.log.len());
    for (e, l) in f.log.iter().zip(&lines) {
        assert!(
            !l.who.is_empty() && l.text.len() > 8,
            "event {} gave {l:?}",
            e.seq.0
        );
        assert!(
            !l.text.contains("an agent") && !l.text.contains("a task"),
            "event {} named something the state does not hold: {l:?}",
            e.seq.0
        );
    }
    let all: Vec<String> = lines
        .iter()
        .map(|l| format!("{} {}", l.who, l.text))
        .collect();
    let has = |needle: &str| {
        assert!(
            all.iter().any(|l| l.contains(needle)),
            "no line says {needle:?}"
        );
    };
    // The things the Log tab is for: driver choices and handoffs, jobs, workers, files,
    // settings, held actions.
    has("Chose ");
    has("taking over from");
    has("Scheduled ");
    has("Fired ");
    has("Started a Backend agent under Tech");
    has("Added ");
    has("Held for the builder: ");
    has("Changed Ask me about to");
    has("Brought in a Tech lead");
    // The beginning: a new project, set up by the CEO, its code directory, the scratch driver.
    has("Started a new project, not set up yet");
    has("Set the project up as \u{201c}Fernleaf\u{201d}: A waitlist page");
    has("Keeps the project's code in /home/builder/x100/fernleaf");
    has("wants to set the project up as");
    has("the project was set up, and work goes on in its code directory");
}

#[test]
fn who_is_the_actor() {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let daemon = DaemonState::default();
    let files = HashMap::new();
    let names = Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let by_builder = f.log.iter().find(|e| e.by == Actor::Builder).unwrap();
    assert_eq!(line(by_builder, &names).who, "You");
    let by_daemon = f.log.iter().find(|e| e.by == Actor::Daemon).unwrap();
    assert_eq!(line(by_daemon, &names).who, "x100");
    let by_agent = f.log.iter().find(|e| e.by == Actor::Agent(f.tech)).unwrap();
    assert_eq!(line(by_agent, &names).who, "Tech");
}

#[test]
fn a_removed_file_is_named_from_the_events_that_added_it() {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let daemon = DaemonState::default();
    let mut files = HashMap::new();
    files.insert(FileId::from_u128(7), "moodboard.png".to_owned());
    let names = Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let removed = ProjectEvent::FileRemoved {
        file: FileId::from_u128(7),
    };
    assert_eq!(
        text(&removed, &names),
        "Removed moodboard.png to save space"
    );
    let unknown = ProjectEvent::FileRemoved {
        file: FileId::from_u128(8),
    };
    assert_eq!(text(&unknown, &names), "Removed a file to save space");
}

/// An automatic reflection reads in the Log with what started it, how many signals it covered,
/// and at its end what it proposed, each with the signals it cites.
#[test]
fn a_reflection_reads_with_its_trigger_and_what_it_changed() {
    use x100_core::event::{Envelope, Seq};
    use x100_core::party::Party;
    use x100_core::signal::{Reflection, SignalKind, Trigger};
    use x100_core::task::{Assignment, Opening as O, Report, Task};
    use x100_core::tool::{Proposal, ToolCall};
    let f = fernleaf();
    let mut log = f.log.clone();
    let mut state = ProjectState::fold(&log).expect("the scenario folds");
    let sent_back = state
        .signals()
        .iter()
        .find(|s| s.kind == SignalKind::SentBack)
        .expect("Fernleaf sends work back")
        .seq;
    let at = log.last().unwrap().at;
    let task = TaskId::from_u128(900);
    let action = ActionId::from_u128(900);
    let driver = state.agent(f.ceo).unwrap().drivers.last().copied().unwrap();
    let report = Report {
        outcome: Outcome::Completed,
        summary: "Corrected Tech's note.".into(),
        shown: Default::default(),
    };
    let events = vec![
        (
            Actor::Daemon,
            ProjectEvent::TaskOpened {
                task: Task {
                    id: task,
                    title: "Reflect on round 3".into(),
                    ask: "Reflect.".into(),
                    part: None,
                    raised_by: Party::Builder,
                    attachments: vec![],
                    parent: None,
                    serves: None,
                },
                opening: O::Delegated(Assignment {
                    delegator: Party::Builder,
                    assignee: f.ceo,
                    effort: x100_core::effort::Effort::Medium,
                }),
            },
        ),
        (
            Actor::Daemon,
            ProjectEvent::ReflectionStarted(Reflection {
                task,
                trigger: Trigger::Stalled {
                    round: x100_core::objective::RoundNo(3),
                },
            }),
        ),
        (
            Actor::Agent(f.ceo),
            ProjectEvent::ActionProposed(x100_core::action::Action {
                id: action,
                agent: f.ceo,
                request: x100_core::action::Request::Tool {
                    driver,
                    call: ToolCall::ProposeChange(Proposal::Correction {
                        agent: f.tech,
                        note: x100_core::memory::NoteName("deploys".into()),
                        body: "b".into(),
                        sources: vec![Seq(3)],
                        signals: vec![sent_back],
                    }),
                },
            }),
        ),
        (
            Actor::Agent(f.ceo),
            ProjectEvent::Task {
                task,
                event: TaskEvent::Reported(report),
            },
        ),
        (
            Actor::Daemon,
            ProjectEvent::Task {
                task,
                event: TaskEvent::Closed,
            },
        ),
    ];
    let first = log.len();
    for (by, event) in events {
        let e = Envelope {
            seq: Seq(log.len() as u64 + 1),
            at,
            by,
            event,
        };
        state.apply(&e).expect("it folds");
        log.push(e);
    }
    let daemon = DaemonState::fold(&daemon_log(x100_core::testing::START)).expect("folds");
    let files = HashMap::new();
    let names = Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let lines: Vec<Line> = log[first..].iter().map(|e| line(e, &names)).collect();
    let started = &lines[1];
    assert_eq!(started.who, "x100");
    assert!(
        started
            .text
            .contains("because the score has not improved for two rounds")
            && started.text.contains("signals since the last"),
        "{started:?}"
    );
    assert!(
        lines[2].text.contains(&format!(
            "correct Tech's note deploys, citing #{}",
            sent_back.0
        )),
        "{:?}",
        lines[2]
    );
    let ended = &lines[4];
    assert!(
        ended.text.starts_with("Ended the reflection")
            && ended.text.contains(&format!("citing #{}", sent_back.0)),
        "{ended:?}"
    );
}
