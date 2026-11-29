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
                    also_serves: vec![],
                    spec_ids: vec![],
                    codebases: vec![],
                },
                opening: O::Delegated(Assignment {
                    delegator: Party::Builder,
                    assignee: f.ceo,
                    effort: x100_core::effort::Effort::Medium,
                    models: vec![],
                    handed_from: None,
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

/// The rating's own line, and the line of the chief's first driver after it, which puts the tier
/// and why first: for a rating, without one, and when the builder allows nothing on the rated
/// tier. The chief's later drivers say nothing of it.
#[test]
fn the_chiefs_first_driver_after_its_rating_says_its_tier_and_why() {
    use x100_core::effort::{Effort, EffortRange};
    use x100_core::id::{AgentId, MessageId, OneOffCallId};
    use x100_core::message::{Message, Route};
    use x100_core::money::{Money, Percent};
    use x100_core::project::Settings;
    use x100_core::rating::{ChiefRating, Difficulty, Rated};
    use x100_core::testing::{LogBuilder, START, opus, sonnet};

    let daemon = DaemonState::fold(&daemon_log(START)).expect("folds");
    let files = HashMap::new();
    let ceo = AgentId::from_u128(1);
    let lines = |rated: Rated, on: x100_core::harness::HarnessModel| -> Vec<String> {
        let mut b = LogBuilder::new(START);
        b.push(
            Actor::Builder,
            ProjectEvent::Created {
                ceo,
                charter: "c".into(),
                effort: EffortRange::FULL,
                settings: Settings {
                    ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
                    budget: Money::from_dollars(50),
                    lab_share: Percent::new(10).unwrap(),
                    review: Default::default(),
                    sandbox: Default::default(),
                    trial_before_commit: false,
                    remote_repo: false,
                    reflection: Default::default(),
                    allowed: Default::default(),
                },
            },
        );
        let message = MessageId::from_u128(1);
        b.push(
            Actor::Builder,
            ProjectEvent::MessageSent(Message {
                id: message,
                route: Route::BuilderToCeo,
                body: "build it".into(),
                attachments: Vec::new(),
                in_reply_to: None,
            }),
        );
        b.push(
            Actor::Daemon,
            ProjectEvent::ChiefRated(ChiefRating::new(message, rated)),
        );
        let first = b.start_driver(ceo, on.clone(), Effort::High, StartReason::Wake);
        b.push(
            Actor::Daemon,
            ProjectEvent::Driver {
                driver: first,
                event: x100_core::driver::DriverEvent::Failed(
                    x100_core::driver::Failure::StreamBroke,
                ),
            },
        );
        b.start_driver(ceo, on, Effort::High, StartReason::Wake);
        let state = b.state().clone();
        let names = Names {
            project: &state,
            daemon: &daemon,
            files: &files,
        };
        let log = b.finish();
        log[2..]
            .iter()
            .filter(|e| {
                matches!(
                    e.event,
                    ProjectEvent::ChiefRated(_) | ProjectEvent::DriverStarted(_)
                )
            })
            .map(|e| line(e, &names).text)
            .collect()
    };
    let hard = Rated::Answered {
        call: OneOffCallId::from_u128(1),
        difficulty: Difficulty::Hard,
        confidence: Percent::new(86).unwrap(),
    };
    assert_eq!(
        lines(hard.clone(), opus()),
        [
            "Rated the builder's first message hard, 86% sure: the chief gets the top tier at \
             high effort",
            "Chose the top tier for a first message rated hard: Claude Code \u{b7} claude-opus \
             at high effort for Chief to wake it",
            "Chose Claude Code \u{b7} claude-opus at high effort for Chief to wake it",
        ]
    );
    assert_eq!(
        lines(hard, sonnet())[1],
        "Chose the mid tier for a first message rated hard, as the builder allows nothing on \
         the top tier: Claude Code \u{b7} claude-sonnet at high effort for Chief to wake it"
    );
    assert_eq!(
        lines(Rated::NotConnected, sonnet())[..2],
        [
            "Did not rate the builder's first message, as no decision model is connected: the \
             chief gets the mid tier at the effort of its range",
            "Chose the mid tier, as the first message was not rated: Claude Code \u{b7} \
             claude-sonnet at high effort for Chief to wake it",
        ]
    );
}

#[test]
fn held_team_change_names_what_it_changes_and_its_details() {
    use x100_core::action::Request;
    use x100_core::effort::{Effort, EffortRange};
    use x100_core::money::Money;
    use x100_core::team::{LeadSpec, TeamChange};
    use x100_core::tool::{Proposal, ToolCall};

    let f = fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let daemon = DaemonState::fold(&daemon_log(x100_core::testing::START)).unwrap();
    let files = HashMap::new();
    let names = Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let req = Request::Tool {
        driver: DriverId::from_u128(1),
        call: ToolCall::ProposeChange(Proposal::Team {
            changes: vec![TeamChange::AddLead(LeadSpec {
                role: "Design".into(),
                charter: "Makes mockups with an image model and hands them to Tech.".into(),
                effort: EffortRange::new(Effort::Low, Effort::High).unwrap(),
                budget: Money::from_dollars(5),
            })],
            telemetry: "Builder requested a Codex Design subagent for mockups.".into(),
            team_toml: String::new(),
            signals: Vec::new(),
        }),
    };
    let headline = request(&names, &req);
    assert!(
        headline.contains("propose a change to the team")
            && headline.contains("add lead Design")
            && headline.contains("$5.00"),
        "{headline}"
    );
    let details = request_details(&names, &req);
    assert!(
        details.iter().any(|l| l.contains("Add lead Design")),
        "{details:?}"
    );
    assert!(
        details
            .iter()
            .any(|l| l.contains("Charter:") && l.contains("mockups")),
        "{details:?}"
    );
    assert!(
        details
            .iter()
            .any(|l| l.contains("Reason:") && l.contains("Codex Design")),
        "{details:?}"
    );
}

#[test]
fn initialization_reads_as_a_sentence() {
    use x100_core::event::Seq;
    use x100_core::time::Timestamp;
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let daemon = DaemonState::default();
    let files = HashMap::new();
    let names = Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let at = Timestamp::from_millis(1_000);
    let initialized = Envelope {
        seq: Seq(1),
        at,
        by: Actor::Agent(f.ceo),
        event: ProjectEvent::ProjectInitialized,
    };
    assert_eq!(
        line(&initialized, &names).text,
        "Initialized the project: its team can be formed"
    );
}

/// PRD-84: a driver that stopped on a spent account says which account, why and until when.
#[test]
fn a_driver_stopped_on_a_spent_account_names_the_account_why_and_until_when() {
    use x100_core::driver::{DriverEvent, Failure};
    use x100_core::effort::{Effort, EffortRange};
    use x100_core::harness::ProviderFailure;
    use x100_core::id::AgentId;
    use x100_core::money::{Money, Percent};
    use x100_core::project::Settings;
    use x100_core::testing::{LogBuilder, START, opus};

    let daemon = DaemonState::fold(&daemon_log(START)).expect("folds");
    let files = HashMap::new();
    let ceo = AgentId::from_u128(1);
    let said = "You have exhausted your quota on this model.";
    let text = |resets_at, backoff| -> String {
        let mut b = LogBuilder::new(START);
        b.push(
            Actor::Builder,
            ProjectEvent::Created {
                ceo,
                charter: "c".into(),
                effort: EffortRange::FULL,
                settings: Settings {
                    ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
                    budget: Money::from_dollars(50),
                    lab_share: Percent::new(10).unwrap(),
                    review: Default::default(),
                    sandbox: Default::default(),
                    trial_before_commit: false,
                    remote_repo: false,
                    reflection: Default::default(),
                    allowed: Default::default(),
                },
            },
        );
        let driver = b.start_driver(ceo, opus(), Effort::High, StartReason::Wake);
        b.push(
            Actor::Daemon,
            ProjectEvent::Driver {
                driver,
                event: DriverEvent::Failed(Failure::Error {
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
            "Chief's driver stopped because the Claude Code account is out of usage, and it is \
             skipped until {}: {said}",
            crate::words::moment(until)
        )
    );
    assert!(
        text(None, None).contains("skipped until it resets, at a time it did not give"),
        "{}",
        text(None, None)
    );
    // A limit with no reset given: the account's cool-off and its count, and nothing of the key.
    let held = START + std::time::Duration::from_secs(8 * 60);
    let backoff = x100_core::capacity::Backoff {
        count: 3,
        lasts: std::time::Duration::from_secs(8 * 60),
    };
    assert_eq!(
        text(Some(held), Some(backoff)),
        format!(
            "Chief's driver stopped because the Claude Code account is out of usage, and it is \
             skipped until {}, a cool-off of 8m, number 3 in a row with no reset given: {said}",
            crate::words::moment(held)
        )
    );
}

/// PRD-83 and T-005: the Log says when the builder's pick changes, and for each driver what chose
/// its model: the builder's pick, which entry of its task's list, or the router past the list.
#[test]
fn the_log_says_what_chose_each_drivers_model_and_when_the_pick_changes() {
    use x100_core::driver::Chosen;
    use x100_core::effort::{Effort, EffortRange};
    use x100_core::harness::ModelName;
    use x100_core::id::AgentId;
    use x100_core::message::ChatPick;
    use x100_core::money::{Money, Percent};
    use x100_core::project::Settings;
    use x100_core::testing::{LogBuilder, START, opus};

    let daemon = DaemonState::fold(&daemon_log(START)).expect("folds");
    let files = HashMap::new();
    let ceo = AgentId::from_u128(1);
    let mut b = LogBuilder::new(START);
    b.push(
        Actor::Builder,
        ProjectEvent::Created {
            ceo,
            charter: "c".into(),
            effort: EffortRange::FULL,
            settings: Settings {
                ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(50),
                lab_share: Percent::new(10).unwrap(),
                review: Default::default(),
                sandbox: Default::default(),
                trial_before_commit: false,
                remote_repo: false,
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
        })),
    );
    b.push(Actor::Builder, ProjectEvent::ChatPickSet(None));
    let mut drivers = Vec::new();
    for chosen in [Chosen::Pick, Chosen::List { entry: 1 }, Chosen::PastList] {
        let d = b.start_driver(ceo, opus(), Effort::High, StartReason::Wake);
        drivers.push((d, chosen));
        b.push(
            Actor::Daemon,
            ProjectEvent::Driver {
                driver: d,
                event: x100_core::driver::DriverEvent::Failed(
                    x100_core::driver::Failure::StreamBroke,
                ),
            },
        );
    }
    let mut log = b.finish();
    for e in log.iter_mut() {
        if let ProjectEvent::DriverStarted(d) = &mut e.event
            && let Some((_, chosen)) = drivers.iter().find(|(id, _)| *id == d.id)
        {
            d.chosen = *chosen;
        }
    }
    let state = ProjectState::fold(&log).unwrap();
    let names = Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let lines: Vec<String> = log[1..].iter().map(|e| line(e, &names).text).collect();
    assert_eq!(
        lines[0],
        "Picked claude-opus at high effort for the chief, until the pick is changed"
    );
    assert!(
        lines[1].starts_with("Set the chief back to Auto"),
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
}

/// PRD-87: an Antigravity call of a tool Google runs itself reads as what it is, with what it
/// searched for, and a Gemini request the proxy refused for such a tool names the harness first,
/// then the tool and why.
#[test]
fn a_hosted_tool_and_its_refusal_at_the_proxy_say_who_what_and_why() {
    use x100_core::action::{ActionKind, Ended, RoutineEgress};
    use x100_core::harness::{HarnessProvider, HostedToolUse};
    use x100_core::id::{ActionId, DriverId};

    let f = fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let daemon = DaemonState::default();
    let files = HashMap::new();
    let names = Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let used = |said: &str| {
        ProjectEvent::HostedToolUsed(HostedToolUse {
            agent: f.tech,
            driver: DriverId::from_u128(3),
            provider: HarnessProvider::Antigravity,
            tool: "search_web".into(),
            said: said.into(),
        })
    };
    let e = x100_core::event::Envelope {
        seq: x100_core::event::Seq(1),
        at: x100_core::testing::START,
        by: Actor::Agent(f.tech),
        event: used("plant shop waitlist pages"),
    };
    let l = line(&e, &names);
    assert_eq!(
        (l.who.as_str(), l.text.as_str()),
        (
            "Tech",
            "Used Antigravity's search_web, which Google runs outside x100's sight: plant shop \
             waitlist pages"
        )
    );
    assert_eq!(
        text(&used(""), &names),
        "Used Antigravity's search_web, which Google runs outside x100's sight"
    );

    // As the orchestrator records it: the harness before the proxy's own reason, and the rule
    // the gate settled it under.
    let error = "Antigravity: the proxy refuses a Gemini request with the hosted tool \
                 `googleSearch`: Google would run it off the machine, where the gate cannot see it";
    let path = "/v1beta/models/gemini-3.1-flash-lite-preview:streamGenerateContent";
    let refused = ProjectEvent::RoutineEgress(RoutineEgress {
        action: ActionId::from_u128(9),
        agent: f.tech,
        driver: DriverId::from_u128(3),
        host: "generativelanguage.googleapis.com".into(),
        method: "POST".into(),
        path: path.into(),
        git: None,
        kind: ActionKind::Other,
        why: format!(
            "Nothing went out: the proxy refused it. [egress.refused_by_proxy: POST \
             generativelanguage.googleapis.com{path}]"
        ),
        ended: Ended::Failed {
            error: error.into(),
        },
    });
    let said = text(&refused, &names);
    assert!(
        said.starts_with("Refused by the proxy, so nothing went out: POST "),
        "{said}"
    );
    let reason = &said[said.find('(').expect("the reason") + 1..];
    assert!(
        reason.starts_with("Antigravity: "),
        "the harness comes first: {said}"
    );
    for word in ["`googleSearch`", "where the gate cannot see it"] {
        assert!(said.contains(word), "{word} in {said}");
    }
    // The key never reaches the error: `x100-vault --test hosted_tools` checks the report.
    assert!(!said.contains("let through"), "{said}");
}
