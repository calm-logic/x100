use super::*;
use x100_core::task::{Outcome, TaskEvent};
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
    has("Chose ");
    has("taking over from");
    has("Scheduled ");
    has("Fired ");
    has("Started Backend for Tech");
    has("Added ");
    has("Held for the builder: ");
    has("Changed Ask me about to");
    has("Started Tech for Lead");
    has("Created project \u{201c}Fernleaf\u{201d}");
    has("Renamed the project \u{201c}Fernleaf\u{201d}: A waitlist page");
    has("Keeps the project's code in /home/builder/x100/fernleaf");
    has(": Waiting on inbox until ");
    has("'s wait on its inbox ended: something reached it");
    assert!(
        !all.iter().any(|l| l.contains("began waiting for")),
        "a wait names what it waits for"
    );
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
    let lease = state.agent(f.lead).unwrap().leases.last().copied().unwrap();
    let report = Report {
        outcome: Outcome::Completed,
        summary: "Corrected Tech's note.".into(),
        shown: Default::default(),
        change: None,
        coverage: Vec::new(),
    };
    let events = vec![
        (
            Actor::Daemon,
            ProjectEvent::TaskOpened {
                task: Task {
                    id: task,
                    title: "Reflect on the work since the last reflection".into(),
                    ask: "Reflect.".into(),
                    part: None,
                    conversation: None,
                    raised_by: Party::Builder,
                    attachments: vec![],
                    parent: None,
                    specs: vec![],
                    codebases: vec![],
                },
                opening: O::Delegated(Assignment {
                    reuse: None,
                    delegator: Party::Builder,
                    assignee: f.lead,
                    effort: x100_core::effort::Effort::Medium,
                    image_generation: false,
                    models: vec![],
                    parent_tier: None,
                    handed_from: None,
                    parent_run: None,
                }),
            },
        ),
        (
            Actor::Daemon,
            ProjectEvent::ReflectionStarted(Reflection {
                task,
                trigger: Trigger::Schedule,
            }),
        ),
        (
            Actor::Agent(f.lead),
            ProjectEvent::ActionProposed(x100_core::action::Action {
                id: action,
                agent: f.lead,
                request: x100_core::action::Request::Tool {
                    lease,
                    call: ToolCall::ProposeChange(Proposal::Skill {
                        change: x100_core::skill::SkillChange::EditSkill {
                            name: x100_core::skill::SkillName("deploy".into()),
                            body: "b".into(),
                        },
                        signals: vec![sent_back],
                    }),
                },
            }),
        ),
        (
            Actor::Agent(f.lead),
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
        started.text.contains("because the schedule came round")
            && started.text.contains("signals since the last"),
        "{started:?}"
    );
    assert!(
        lines[2].text.contains(&format!(
            "propose an edit to skill deploy, citing #{}",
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

#[test]
fn a_connection_stopped_on_a_spent_account_names_the_account_why_and_until_when() {
    use x100_core::effort::{Effort, EffortRange};
    use x100_core::harness::ProviderFailure;
    use x100_core::id::AgentId;
    use x100_core::money::Money;
    use x100_core::project::Settings;
    use x100_core::run::{Failure, LeaseEvent};
    use x100_core::testing::{LogBuilder, START, opus};

    let daemon = DaemonState::fold(&daemon_log(START)).expect("folds");
    let files = HashMap::new();
    let lead = AgentId::from_u128(1);
    let said = "You have exhausted your quota on this model.";
    let text = |resets_at, backoff| -> String {
        let mut b = LogBuilder::new(START);
        b.push(
            Actor::Builder,
            ProjectEvent::Created {
                name: "Fernleaf".into(),
                lead,
                settings: Settings {
                    effort: EffortRange::FULL,
                    ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
                    budget: Money::from_dollars(50),

                    review: Default::default(),
                    sandbox: Default::default(),

                    remote_repo: false,
                    specs: true,
                    spec_dir: "specs".into(),
                    max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
                    max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
                    code_mode: false,
                    after_merge: None,
                    pipeline: Vec::new(),
                    reflection: Default::default(),
                    allowed: Default::default(),
                },
            },
        );
        let lease = b.grant_lease(lead, opus(), Effort::High, LeaseStart::Wake);
        b.push(
            Actor::Daemon,
            ProjectEvent::Lease {
                lease,
                event: LeaseEvent::Failed(Failure::Error {
                    detail: said.into(),
                    provider: Some(ProviderFailure::UsageLimit {
                        said: said.into(),
                        resets_at,
                        backoff,
                    }),
                }),
            },
        );
        let state = b.state().clone();
        let names = Names {
            project: &state,
            daemon: &daemon,
            files: &files,
        };
        let log = b.finish();
        line(log.last().unwrap(), &names).text
    };
    let until = START + std::time::Duration::from_secs(5 * 3600);
    assert_eq!(
        text(Some(until), None),
        format!(
            "Lead's connection stopped because the Claude Code account is out of usage, and it is \
             skipped until {}: {said}",
            crate::words::moment(until)
        )
    );
    assert!(
        text(None, None).contains("skipped until it resets, at a time it did not give"),
        "{}",
        text(None, None)
    );
    let held = START + std::time::Duration::from_secs(8 * 60);
    let backoff = x100_core::capacity::Backoff {
        count: 3,
        lasts: std::time::Duration::from_secs(8 * 60),
    };
    assert_eq!(
        text(Some(held), Some(backoff)),
        format!(
            "Lead's connection stopped because the Claude Code account is out of usage, and it is \
             skipped until {}, a cool-off of 8m, number 3 in a row with no reset given: {said}",
            crate::words::moment(held)
        )
    );
}

#[test]
fn the_log_says_what_chose_each_connections_model_and_when_the_pick_changes() {
    use x100_core::effort::{Effort, EffortRange};
    use x100_core::harness::ModelName;
    use x100_core::id::AgentId;
    use x100_core::message::ChatPick;
    use x100_core::money::Money;
    use x100_core::project::Settings;
    use x100_core::run::Chosen;
    use x100_core::testing::{LogBuilder, START, opus};

    let daemon = DaemonState::fold(&daemon_log(START)).expect("folds");
    let files = HashMap::new();
    let lead = AgentId::from_u128(1);
    let mut b = LogBuilder::new(START);
    b.push(
        Actor::Builder,
        ProjectEvent::Created {
            name: "Fernleaf".into(),
            lead,
            settings: Settings {
                effort: EffortRange::FULL,
                ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(50),

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                specs: true,
                spec_dir: "specs".into(),
                max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
                max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
                code_mode: false,
                after_merge: None,
                pipeline: Vec::new(),
                reflection: Default::default(),
                allowed: Default::default(),
            },
        },
    );
    b.push(
        Actor::Builder,
        ProjectEvent::ChatPickSet(Some(ChatPick {
            model: Some(ModelName("claude-opus".into())),
            effort: Some(Effort::High),
            fix_subagents: false,
        })),
    );
    b.push(Actor::Builder, ProjectEvent::ChatPickSet(None));
    let mut leases = Vec::new();
    for chosen in [
        Chosen::Pick,
        Chosen::List { entry: 1 },
        Chosen::PastList,
        Chosen::Delegated {
            target: x100_core::harness::Tier::Top,
            actual: x100_core::harness::Tier::Mid,
            past_list: true,
        },
        Chosen::Fixed,
    ] {
        let d = b.grant_lease(lead, opus(), Effort::High, LeaseStart::Wake);
        leases.push((d, chosen));
        b.push(
            Actor::Daemon,
            ProjectEvent::Lease {
                lease: d,
                event: x100_core::run::LeaseEvent::Failed(x100_core::run::Failure::StreamBroke),
            },
        );
    }
    b.push(
        Actor::Builder,
        ProjectEvent::ChatPickSet(Some(ChatPick {
            model: Some(ModelName("claude-haiku".into())),
            effort: None,
            fix_subagents: true,
        })),
    );
    let mut log = b.finish();
    for (lease, grant) in x100_core::testing::grants_mut(&mut log) {
        if let Some((_, chosen)) = leases.iter().find(|(id, _)| *id == lease) {
            grant.chosen = *chosen;
        }
    }
    let state = ProjectState::fold(&log).unwrap();
    let names = Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let lines: Vec<String> = log[1..]
        .iter()
        .filter(|e| !matches!(e.event, ProjectEvent::RunOpened(_)))
        .map(|e| line(e, &names).text)
        .collect();
    assert_eq!(
        lines[0],
        "Picked claude-opus at high effort for the project lead, until the pick is changed"
    );
    assert!(
        lines[1].starts_with("Set the project lead back to Auto"),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].ends_with(", as the builder picked in the chat"),
        "{}",
        lines[2]
    );
    assert!(
        lines[4].ends_with(", entry 2 of its task's list of models"),
        "{}",
        lines[4]
    );
    assert!(
        lines[6].contains("no entry of its task's list"),
        "{}",
        lines[6]
    );
    assert!(lines[8].contains("on the mid tier after trying its task's preferred Top tier"));
    assert!(lines[8].ends_with("after its task's list was exhausted"));
    assert!(
        lines[10].ends_with(", as subagents are fixed to the chat pick"),
        "{}",
        lines[10]
    );
    assert_eq!(
        lines[12],
        "Picked claude-haiku at the router's choice of effort for the project lead, with every other \
         agent fixed to its model, until the pick is changed"
    );
}

#[test]
fn each_step_of_an_upgrade_names_the_builds_and_what_waits() {
    use x100_core::event::Upgrade as U;
    let (old, new) = ("0123456789ab".to_owned(), "ba9876543210".to_owned());
    assert_eq!(
        super::upgrade(&U::Pending { build: old.clone() }),
        "the daemon's program was replaced: the daemon of build 0123456789ab starts again on the \
         new one at the first moment no agent turn runs"
    );
    assert!(
        super::upgrade(&U::Draining { turns: 1 })
            .ends_with("once 1 running turn ends or the stall timeout passes")
    );
    assert!(
        super::upgrade(&U::Draining { turns: 3 })
            .ends_with("once 3 running turns end or the stall timeout passes")
    );
    assert_eq!(
        super::upgrade(&U::Started {
            from: old.clone(),
            to: new
        }),
        "the daemon started again on build ba9876543210, in place of build 0123456789ab"
    );
    assert_eq!(
        super::upgrade(&U::Started {
            from: old.clone(),
            to: old
        }),
        "the daemon started again on its new program, of the same build 0123456789ab"
    );
}

#[test]
fn a_connection_given_up_for_its_own_agents_next_task_says_so() {
    use x100_core::run::{NextTask, RetireReason};
    assert_eq!(
        leases::retired(RetireReason::SlotNeeded),
        "another agent needed its connection slot while it sat warm"
    );
    for next in [NextTask::Carried, NextTask::NoSession, NextTask::Kept] {
        let said = leases::retired(RetireReason::NextTask(next));
        assert!(said.starts_with("its agent "), "{next:?}: {said}");
        assert!(!said.contains("another agent"), "{next:?}: {said}");
    }
    assert!(
        leases::retired(RetireReason::NextTask(NextTask::Carried))
            .contains("its conversation goes on")
    );
    assert_eq!(
        leases::retired(RetireReason::AssignmentEnded),
        "the work it was given ended"
    );
}
