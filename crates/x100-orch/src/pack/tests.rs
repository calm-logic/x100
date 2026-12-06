//! What a start pack and an inbox item say once something they refer to has gone or changed: a
//! removed recording, a report's removed evidence, a comment on a removed file, and a spec section
//! a later revision dropped.

use x100_core::comment::{Comment, Target};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::{Evidence, Shown};
use x100_core::file::{ContentHash, FileRef};
use x100_core::id::{CommentId, FileId};
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::spec::{SpecKind, SpecPart, SpecRevision, SpecStatus};
use x100_core::task::{Opening, Outcome, Report, Task, TaskEvent};
use x100_core::testing::{Fernleaf, fernleaf};

use super::*;

fn scenario() -> (Fernleaf, ProjectState) {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).expect("the scenario folds");
    (f, state)
}

fn push(state: &mut ProjectState, f: &Fernleaf, by: Actor, event: ProjectEvent) {
    let e = Envelope {
        seq: Seq(state.seq().unwrap().0 + 1),
        at: f.log.last().unwrap().at,
        by,
        event,
    };
    state.apply(&e).expect("folds");
}

fn file(id: FileId, by: AgentId, evidence: Option<TaskId>) -> ProjectEvent {
    ProjectEvent::FileAdded(FileRef {
        id,
        name: format!("{id}.gif"),
        media_type: "image/gif".into(),
        size: 10,
        hash: ContentHash(format!("sha256:{id}")),
        added_by: Party::Agent(by),
        attached_to: None,
        evidence: evidence.map(|task| Evidence {
            task,
            of: "index.html".into(),
            steps: vec![],
        }),
    })
}

fn pack_of(state: &ProjectState, agent: AgentId) -> String {
    let for_ = Pack {
        why: StartReason::Wake,
        workspace: String::new(),
        window_tokens: 200_000,
        share_percent: 10,
        driver_model: None,
        allowed_drivers: String::new(),
        cap: None,
        task: None,
    };
    head(state, agent, &for_, None, &history::History::default())
}

#[test]
fn a_removed_recording_leaves_the_start_pack() {
    let (f, mut s) = scenario();
    let before = pack_of(&s, f.backend);
    let gif = FileId::from_u128(950);
    push(
        &mut s,
        &f,
        Actor::Agent(f.backend),
        file(gif, f.backend, Some(f.api)),
    );
    let pack = pack_of(&s, f.backend);
    assert!(pack.contains(&format!("- Recording {gif}.gif")), "{pack}");

    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::FileRemoved { file: gif },
    );
    assert_eq!(pack_of(&s, f.backend), before);
}

#[test]
fn a_report_whose_recording_was_removed_says_so_to_its_reviewer() {
    let (f, mut s) = scenario();
    let (kept, gone) = (FileId::from_u128(951), FileId::from_u128(952));
    for id in [kept, gone] {
        push(
            &mut s,
            &f,
            Actor::Agent(f.backend),
            file(id, f.backend, Some(f.api)),
        );
    }
    let report = Report {
        outcome: Outcome::Completed,
        summary: "The API is in.".into(),
        shown: Shown::Recorded(vec![kept, gone]),
        change: None,
        coverage: Vec::new(),
    };
    push(
        &mut s,
        &f,
        Actor::Agent(f.backend),
        ProjectEvent::Task {
            task: f.api,
            event: TaskEvent::Reported(report),
        },
    );
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::FileRemoved { file: gone },
    );
    let told = describe(&s, f.tech, &InboxItem::Report { task: f.api });
    assert!(
        told.contains(&format!("Evidence: {kept}.gif ({kept}"))
            && told.contains("; 1 removed since it was reported")
            && !told.contains(&gone.to_string()),
        "{told}"
    );
}

#[test]
fn a_comment_on_a_file_removed_since_says_there_is_nothing_to_answer() {
    let (f, mut s) = scenario();
    let png = FileId::from_u128(953);
    push(
        &mut s,
        &f,
        Actor::Agent(f.backend),
        file(png, f.backend, None),
    );
    let comment = CommentId::from_u128(954);
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::Commented(Comment {
            id: comment,
            on: Target::File(png),
            by: Party::Builder,
            body: "Is this final?".into(),
            in_reply_to: None,
            at: None,
            mentions: vec![],
            evidence: vec![],
            stop: false,
        }),
    );
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::FileRemoved { file: png },
    );
    let told = describe(
        &s,
        f.tech,
        &InboxItem::Comment {
            on: Target::File(png),
            comment,
        },
    );
    assert!(
        told.starts_with(&format!(
            "A comment on {png}, which has since been removed."
        )),
        "{told}"
    );
}

#[test]
fn a_task_whose_section_a_revision_dropped_says_so_in_its_place() {
    let (f, mut s) = scenario();
    let brd = |body: &str, revision| {
        ProjectEvent::SpecWritten(SpecRevision {
            kind: SpecKind::Brd,
            author: f.ceo,
            revision,
            status: SpecStatus::Draft,
            body: body.into(),
        })
    };
    push(
        &mut s,
        &f,
        Actor::Agent(f.ceo),
        brd("# BRD\n## Waitlist\n", 7),
    );
    let task = TaskId::from_u128(955);
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::TaskOpened {
            task: Task {
                id: task,
                title: "The waitlist".into(),
                ask: "Build it.".into(),
                part: None,
                raised_by: Party::Builder,
                attachments: vec![],
                parent: None,
                serves: Some(SpecPart {
                    spec: SpecKind::Brd,
                    section: Some("Waitlist".into()),
                    item: None,
                }),
                also_serves: vec![],
                spec_ids: vec![],
                codebases: vec![],
            },
            opening: Opening::Raised,
        },
    );
    assert_eq!(place(&s, task), "Serves: BRD: Waitlist\n");
    push(
        &mut s,
        &f,
        Actor::Agent(f.ceo),
        brd("# BRD\n## Launch\n", 8),
    );
    assert_eq!(
        place(&s, task),
        "Serves: BRD: Waitlist (a section the spec's latest revision no longer has)\n"
    );
}

/// The builder's comment on a lead's story is a signal, and the reflection that follows is given
/// it in the chief's start pack, citing the comment's event and words.
#[test]
fn a_reflection_is_given_the_builders_steering_comment() {
    let (f, mut s) = scenario();
    let daily =
        x100_core::project::SettingChange::ReflectEvery(x100_core::signal::ReflectEvery::Daily);
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::SettingChanged(daily),
    );
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::Commented(Comment {
            id: CommentId::from_u128(955),
            on: Target::Task(f.site),
            by: Party::Builder,
            body: "The hero image is too tall.".into(),
            in_reply_to: None,
            at: None,
            mentions: vec![],
            evidence: vec![],
            stop: false,
        }),
    );
    let said = s.seq().unwrap();
    let clock = x100_core::time::FakeClock::new(f.log.last().unwrap().at);
    let events = crate::reflect::started(&s, &clock, &Vec::new(), |_| {
        Some(x100_core::signal::Trigger::Schedule)
    });
    assert!(!events.is_empty(), "a reflection starts");
    for (by, event) in events {
        push(&mut s, &f, by, event);
    }
    let pack = pack_of(&s, f.ceo);
    assert!(
        pack.contains(&format!("#{} a steering comment from the builder", said.0)),
        "{pack}"
    );
    assert!(pack.contains("The hero image is too tall."), "{pack}");
}

/// A charter the team's history rewrote is the one a lead's or a worker's next start pack gives
/// it, and the old one is gone.
#[test]
fn a_rewritten_charter_is_the_one_the_next_start_pack_gives() {
    use x100_core::action::{
        Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Request, Risk,
    };
    use x100_core::team::{TeamChanged, TeamStep};
    let (f, mut s) = scenario();
    let action = x100_core::id::ActionId::from_u128(0xc4a);
    let rewrites = [
        (f.product, "Only ship small changes, one a round."),
        (f.frontend, "Write the page's copy, and nothing else."),
    ];
    let steps: Vec<TeamStep> = rewrites
        .iter()
        .map(|(agent, to)| TeamStep::Charter {
            agent: *agent,
            from: s.agent(*agent).unwrap().charter.clone(),
            to: (*to).into(),
        })
        .collect();
    let old: Vec<String> = rewrites
        .iter()
        .map(|(a, _)| s.agent(*a).unwrap().charter.clone())
        .collect();
    let cited = s.signals()[0].seq;
    let call = x100_core::tool::ToolCall::ListIntegrations {};
    push(
        &mut s,
        &f,
        Actor::Agent(f.ceo),
        ProjectEvent::ActionProposed(Action {
            id: action,
            agent: f.ceo,
            request: Request::Tool {
                driver: x100_core::id::DriverId::from_u128(0xd),
                call,
            },
        }),
    );
    for event in [
        ActionEvent::Classified(Classification {
            kind: ActionKind::TeamChangeByChief,
            risk: Risk::Low,
            by: ClassifiedBy::Rules,
            why: "test".into(),
        }),
        ActionEvent::Allowed,
    ] {
        push(
            &mut s,
            &f,
            Actor::Daemon,
            ProjectEvent::Action { action, event },
        );
    }
    push(
        &mut s,
        &f,
        Actor::Agent(f.ceo),
        ProjectEvent::TeamChanged(TeamChanged {
            action: Some(action),
            signals: vec![cited],
            why: "The copy was sent back twice.".into(),
            steps,
            reverts: None,
        }),
    );
    for ((agent, new), old) in rewrites.iter().zip(&old) {
        let pack = pack_of(&s, *agent);
        assert!(pack.contains(&format!("CHARTER:\n{new}\n")), "{pack}");
        assert!(
            !pack.contains(old.as_str()),
            "the old charter is gone: {pack}"
        );
    }
}

#[test]
fn static_system_prompt_puts_shared_project_prefix_first_and_keeps_volatile_state_in_initial() {
    let (f, s) = scenario();
    let for_ = Pack {
        why: StartReason::Wake,
        workspace: "Your working directory is a worktree.".into(),
        window_tokens: 200_000,
        share_percent: 50,
        driver_model: None,
        allowed_drivers: String::new(),
        cap: None,
        task: None,
    };
    let (backend_sys, backend_init) = head_split(
        &s,
        f.backend,
        &for_,
        None,
        None,
        None,
        &history::History::default(),
    );
    let (frontend_sys, frontend_init) = head_split(
        &s,
        f.frontend,
        &for_,
        None,
        None,
        None,
        &history::History::default(),
    );

    // Project-wide static sections come ahead of `ROLE:` and are byte-identical across workers.
    let role_pos_b = backend_sys.find("\nROLE: ").expect("ROLE in system");
    let role_pos_f = frontend_sys.find("\nROLE: ").expect("ROLE in system");
    assert_eq!(
        &backend_sys[..role_pos_b],
        &frontend_sys[..role_pos_f],
        "workers on the same project share an identical project-wide static prefix"
    );
    assert!(backend_sys.starts_with("PROJECT: "));
    assert!(backend_sys.contains("HOW YOU WORK:"));

    // Volatile runtime state stays out of the static system prompt and lives in initial context.
    for volatile in [
        "CURRENT TASK:",
        "OPEN BUSINESS:",
        "WHY THIS DRIVER IS STARTING:",
    ] {
        assert!(
            !backend_sys.contains(volatile),
            "{volatile} must not appear in the static system prompt"
        );
        assert!(
            !frontend_sys.contains(volatile),
            "{volatile} must not appear in the static system prompt"
        );
    }
    assert!(
        backend_init.contains("WHY THIS DRIVER IS STARTING:"),
        "{backend_init}"
    );
    assert!(
        frontend_init.contains("WHY THIS DRIVER IS STARTING:"),
        "{frontend_init}"
    );
    assert!(!backend_init.contains("YOUR MEMORY:"), "{backend_init}");
    assert!(!frontend_init.contains("YOUR MEMORY:"), "{frontend_init}");
}

#[test]
fn imported_folder_start_pack_describes_the_scope_of_project_specs() {
    use x100_core::action::AskMeAbout;
    use x100_core::effort::EffortRange;
    use x100_core::money::Money;
    use x100_core::project::Settings;

    let ceo = AgentId::from_u128(1);
    let mut s = ProjectState::default();
    let events = [
        ProjectEvent::Created {
            name: "Fernleaf".into(),
            ceo,
            charter: "Own the project.".into(),
            effort: EffortRange::FULL,
            settings: Settings {
                ask_me_about: AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(50),

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                after_merge: None,
                reflection: Default::default(),
                allowed: Default::default(),
            },
        },
        ProjectEvent::CodeDirSet {
            dir: "/home/b/x100".into(),
        },
        ProjectEvent::Opened(x100_core::project::Opened {
            branch: "main".into(),
            head: x100_core::git::CommitId("0123abcd".into()),
            branches: 1,
            remotes: Vec::new(),
            added: vec![x100_core::project::Added::Excluded],
            held: true,
        }),
    ];
    for (i, event) in events.into_iter().enumerate() {
        s.apply(&Envelope {
            seq: Seq(i as u64 + 1),
            at: x100_core::time::Timestamp::from_millis(1_000),
            by: Actor::Builder,
            event,
        })
        .unwrap();
    }
    let for_ = Pack {
        why: StartReason::Wake,
        workspace: "Your working directory is a worktree.".into(),
        window_tokens: 200_000,
        share_percent: 50,
        driver_model: None,
        allowed_drivers: String::new(),
        cap: None,
        task: None,
    };
    let (sys, _init) = head_split(
        &s,
        ceo,
        &for_,
        None,
        None,
        None,
        &history::History::default(),
    );
    assert!(
        sys.contains("never a single task, import, or project setup"),
        "guide must warn against task-scoped specs: {sys}"
    );
}

#[test]
fn specs_summary_lives_in_volatile_init_and_place_flags_dropped_line_items() {
    let (f, mut s) = scenario();
    let brd = |body: &str, rev| {
        ProjectEvent::SpecWritten(SpecRevision {
            kind: SpecKind::Brd,
            author: f.ceo,
            revision: rev,
            status: SpecStatus::Draft,
            body: body.into(),
        })
    };
    push(
        &mut s,
        &f,
        Actor::Agent(f.ceo),
        brd(
            "# BRD\n## Goals\n- BRD-1: Fast sync\n- BRD-2: Offline mode\n",
            9,
        ),
    );
    let task = TaskId::from_u128(956);
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::TaskOpened {
            task: Task {
                id: task,
                title: "Sync engine".into(),
                ask: "Build it.".into(),
                part: None,
                raised_by: Party::Builder,
                attachments: vec![],
                parent: None,
                serves: Some(SpecPart {
                    spec: SpecKind::Brd,
                    section: Some("Goals".into()),
                    item: Some("BRD-1: Fast sync".into()),
                }),
                also_serves: vec![SpecPart {
                    spec: SpecKind::Brd,
                    section: Some("Goals".into()),
                    item: Some("BRD-2: Offline mode".into()),
                }],
                spec_ids: vec![],
                codebases: vec![],
            },
            opening: Opening::Raised,
        },
    );
    assert_eq!(
        place(&s, task),
        "Serves: BRD: Goals > BRD-1: Fast sync\nServes: BRD: Goals > BRD-2: Offline mode\n"
    );

    let for_ = Pack {
        why: StartReason::Wake,
        workspace: "Your working directory is a worktree.".into(),
        window_tokens: 200_000,
        share_percent: 50,
        driver_model: None,
        allowed_drivers: String::new(),
        cap: None,
        task: None,
    };
    let (sys, init) = head_split(
        &s,
        f.tech,
        &for_,
        None,
        None,
        None,
        &history::History::default(),
    );
    assert!(
        !sys.contains("PROJECT SPECS"),
        "volatile spec summary must stay out of static sys prompt"
    );
    assert!(init.contains("PROJECT SPECS"), "{init}");
    assert!(init.contains("BRD-1: Fast sync"), "{init}");

    // Drop BRD-2 from the BRD and verify place flags only the dropped item.
    push(
        &mut s,
        &f,
        Actor::Agent(f.ceo),
        brd("# BRD\n## Goals\n- BRD-1: Fast sync\n", 10),
    );
    let placed = place(&s, task);
    assert!(
        placed.contains("Serves: BRD: Goals > BRD-1: Fast sync\n"),
        "{placed}"
    );
    assert!(
        placed
            .contains("BRD-2: Offline mode (a line item the spec's latest revision no longer has)"),
        "{placed}"
    );
}

#[test]
fn chief_and_lead_packs_enforce_internal_send_back_and_worker_reuse() {
    let (f, mut s) = scenario();
    let for_ = Pack {
        why: StartReason::Wake,
        workspace: "Your working directory is a worktree.".into(),
        window_tokens: 200_000,
        share_percent: 50,
        driver_model: None,
        allowed_drivers: String::new(),
        cap: None,
        task: None,
    };

    // Chief's guide tells it to send incomplete or failing work back to leads across as many
    // internal rounds as needed instead of offloading fixes to the builder.
    let (ceo_sys, _) = head_split(
        &s,
        f.ceo,
        &for_,
        None,
        None,
        None,
        &history::History::default(),
    );
    assert!(
        ceo_sys.contains("as many internal rounds as needed")
            && ceo_sys.contains("Never ask the builder to edit code"),
        "{ceo_sys}"
    );

    // Lead's guide tells it to prefer team permanence and reuse existing workers; its child
    // workers live in volatile `init` (not static `sys`) with status and charter.
    let (tech_sys, tech_init) = head_split(
        &s,
        f.tech,
        &for_,
        None,
        None,
        None,
        &history::History::default(),
    );
    assert!(
        tech_sys.contains("Prefer team permanence")
            && tech_sys.contains("Backend worker, Frontend worker, and Evaluator")
            && tech_sys.contains("to: { child }"),
        "{tech_sys}"
    );
    assert!(
        !tech_sys.contains("YOUR AGENTS"),
        "dynamic worker roster must live in volatile init, not static sys"
    );
    assert!(
        tech_init.contains("YOUR WORKERS (prefer reusing an existing worker")
            && tech_init.contains(&format!("Worker Backend: {}", f.backend))
            && tech_init.contains("status:")
            && tech_init.contains("charter:"),
        "{tech_init}"
    );

    // Warm turns for a lead carry its existing workers; the chief does not get that line.
    let tech_turn = turn_input(&s, f.tech, None, &[], &[]);
    assert!(
        tech_turn.contains("Your existing agents (prefer reusing with `delegate`")
            && tech_turn.contains(&format!("Backend ({}", f.backend)),
        "{tech_turn}"
    );
    let ceo_turn = turn_input(&s, f.ceo, None, &[], &[]);
    assert!(!ceo_turn.contains("Your existing agents"), "{ceo_turn}");

    // Failed reports instruct the reviewer to send them back rather than casually accepting them.
    let failed = Report {
        outcome: Outcome::Failed(x100_core::task::TaskFailure::NoProgress { turns: 3 }),
        summary: "3 turns in a row ended with the task neither reported nor waited on.".into(),
        shown: Shown::Nothing,
        change: None,
        coverage: Vec::new(),
    };
    push(
        &mut s,
        &f,
        Actor::Daemon,
        ProjectEvent::Task {
            task: f.api,
            event: TaskEvent::Reported(failed),
        },
    );
    let told = describe(&s, f.tech, &InboxItem::Report { task: f.api });
    assert!(
        told.contains("Send it back with `review` (`send_back`"),
        "{told}"
    );
}

#[test]
fn chief_pack_warns_against_idle_checking_promises_and_shows_failed_epic_recovery() {
    let (f, mut s) = scenario();
    let for_ = Pack {
        why: StartReason::Wake,
        workspace: "Your working directory is a worktree.".into(),
        window_tokens: 200_000,
        share_percent: 50,
        driver_model: None,
        allowed_drivers: String::new(),
        cap: None,
        task: None,
    };

    // Fail the chief's top-level builder task into InReview.
    let failed = Report {
        outcome: Outcome::Failed(x100_core::task::TaskFailure::NoProgress { turns: 3 }),
        summary: "stopped without progress".into(),
        shown: Shown::Nothing,
        change: None,
        coverage: Vec::new(),
    };
    push(
        &mut s,
        &f,
        Actor::Daemon,
        ProjectEvent::Task {
            task: f.brief,
            event: TaskEvent::Reported(failed),
        },
    );

    let (ceo_sys, ceo_init) = head_split(
        &s,
        f.ceo,
        &for_,
        None,
        None,
        None,
        &history::History::default(),
    );
    assert!(
        ceo_sys.contains("Ending a turn with no open task and no `wait` leaves you idle")
            && ceo_sys.contains("I'll check on that"),
        "{ceo_sys}"
    );
    assert!(
        ceo_init.contains(&format!(
            "Recovery: call `start_task` on {} to resume it, or `report` to submit a new report directly.",
            f.brief
        )),
        "{ceo_init}"
    );
}

fn call(n: u128, task: TaskId, note: String) -> history::Call {
    history::Call {
        action: x100_core::id::ActionId::from_u128(n),
        call: x100_core::tool::ToolCall::UpdateTask {
            task,
            progress: x100_core::task::Progress { note, done: None },
            effort: None,
            spec_links: None,
            spec_ids: None,
        },
        result: Some(Ok("ok".into())),
    }
}

#[test]
fn five_hundred_long_calls_keep_the_newest_and_count_the_rest() {
    let (f, _) = scenario();
    let calls: Vec<_> = (0..500)
        .map(|i| call(i + 1, f.api, format!("note {i} {}", "z".repeat(5_000))))
        .collect();
    let text = calls_section(&calls, 20_000);
    assert!(text.len() <= 20_000, "{}", text.len());
    assert!(text.contains("note 499 "));
    assert!(!text.contains("note 0 "));
    assert!(
        text.contains(&format!(
            "and {} earlier calls: {} update_task",
            500 - RECENT_CALLS,
            500 - RECENT_CALLS
        )),
        "{text}"
    );
    assert!(!text.contains(&"z".repeat(CALL_ARG_CHARS + 50)));
}

#[test]
fn the_whole_pack_stays_inside_its_budget_whatever_the_sections_hold() {
    let (f, _) = scenario();
    let calls: Vec<_> = (0..500)
        .map(|i| call(i + 1, f.api, "q".repeat(5_000)))
        .collect();
    let budget = 60_000;
    let split = assemble(
        "S".repeat(5_000),
        "head\n".repeat(2_000),
        &calls,
        budget,
        |room| "tail line\n".repeat(room / 5),
    );
    assert!(split.system.len() + split.initial.len() <= budget);
    assert!(split.initial.contains("DAEMON TOOL CALLS"));
    assert!(split.initial.contains("YOUR TRANSCRIPT, LATEST LAST"));
}

#[test]
fn a_head_alone_over_the_budget_is_cut_with_a_note() {
    let split = assemble("S".repeat(100), "h".repeat(10_000), &[], 1_000, |_| {
        String::new()
    });
    assert!(split.system.len() + split.initial.len() <= 1_000);
    assert!(
        split
            .initial
            .contains("[cut: this start pack is over its budget]")
    );
}

/// The task a pack's reader holds shows its priority and size, and every list of tasks shows them
/// after the title: the ones it delegated, the epics at the top, and the ones it reported.
#[test]
fn a_start_pack_shows_each_tasks_size_next_to_its_priority() {
    let (f, mut s) = scenario();
    let current = s.current_task(f.backend).expect("the worker holds a task");
    let (id, title) = (current.task.id, current.task.title.clone());
    let delegator = match current.state.assignment().unwrap().delegator {
        Party::Agent(a) => a,
        Party::Builder => panic!("a worker's task comes from its manager"),
    };
    let plain = pack_of(&s, f.backend);
    assert!(
        plain.contains("Priority: normal. Size: not set.\n"),
        "{plain}"
    );
    push(
        &mut s,
        &f,
        Actor::Agent(delegator),
        ProjectEvent::Task {
            task: id,
            event: TaskEvent::SizeSet {
                size: x100_core::size::Size::new(4).unwrap(),
                why: "set when delegated".into(),
            },
        },
    );
    push(
        &mut s,
        &f,
        Actor::Agent(delegator),
        ProjectEvent::Task {
            task: id,
            event: TaskEvent::PrioritySet(x100_core::capacity::Priority::Urgent),
        },
    );
    let pack = pack_of(&s, f.backend);
    assert!(
        pack.contains("Priority: urgent. Size: 4 (Complex).\n"),
        "{pack}"
    );
    // Its delegator lists it among what it delegated, with the marks after the title.
    let lists = pack_of(&s, delegator);
    assert!(
        lists.contains(&format!(
            "- Task {id} \"{title}\" [urgent, S4] delegated to "
        )),
        "{lists}"
    );
    // A task nobody sized has no badge.
    assert!(!plain.contains("[S"), "{plain}");
}

/// Managers are told to size what they raise and hand out, in the scale core words, and a worker,
/// which neither raises nor delegates, is not.
#[test]
fn managers_are_told_to_size_tasks_with_the_scale_and_workers_are_not() {
    let (f, s) = scenario();
    let said = format!(
        "Sizing. When you `raise_task` or `delegate` a task, set its `size`. {}",
        x100_core::size::guidance()
    );
    for manager in [f.ceo, f.tech] {
        let pack = pack_of(&s, manager);
        assert!(pack.contains(&said), "{pack}");
    }
    let worker = pack_of(&s, f.backend);
    assert!(!worker.contains("Sizing."), "{worker}");
}

/// A driver started for a task names that task as current on each turn, not whatever task its
/// agent took up last: an agent that handed its task on whole holds none, yet its driver for that
/// task still has its waits and merges to act on.
#[test]
fn a_turn_names_the_task_its_driver_was_started_for() {
    let (f, s) = scenario();
    let current = s.current_task(f.tech).map(|t| t.task.id);
    let other = [f.site, f.api, f.landing, f.schema]
        .into_iter()
        .find(|t| Some(*t) != current)
        .unwrap();
    let turn = turn_input(&s, f.tech, Some(other), &[], &[]);
    assert!(turn.ends_with(&format!("Current task: {other}")), "{turn}");
    if let Some(current) = current {
        assert!(
            !turn.contains(&format!("Current task: {current}")),
            "{turn}"
        );
        let unstarted = turn_input(&s, f.tech, None, &[], &[]);
        assert!(
            unstarted.ends_with(&format!("Current task: {current}")),
            "{unstarted}"
        );
    }
}

/// A failed report waits for its delegator: Tech's start pack says so under open business, with
/// the reason and what closes it, until Tech reviews it.
#[test]
fn a_failed_report_stays_in_its_delegators_open_business_until_reviewed() {
    let (f, mut s) = scenario();
    let reason = "The schema needs a decision I cannot make.";
    let report = Report {
        outcome: Outcome::Failed(x100_core::task::TaskFailure::Assignee {
            reason: reason.into(),
        }),
        summary: "Stopped at the schema.".into(),
        shown: Shown::Nothing,
        change: None,
        coverage: Vec::new(),
    };
    push(
        &mut s,
        &f,
        Actor::Agent(f.backend),
        ProjectEvent::Task {
            task: f.api,
            event: TaskEvent::Reported(report),
        },
    );
    let line = format!(
        "  Reported failed: {reason}. It stays open until you `review` it: send it back, discard \
         it, or accept it as failed.\n"
    );
    let business = open_business(&s, f.tech);
    assert!(
        business.contains(&format!("in_review\n{line}")),
        "{business}"
    );
    assert!(!open_business(&s, f.backend).contains("Reported failed"));
    push(
        &mut s,
        &f,
        Actor::Agent(f.tech),
        ProjectEvent::Task {
            task: f.api,
            event: TaskEvent::Reviewed(x100_core::task::Verdict::SendBack {
                note: "Pick the simpler schema.".into(),
                effort: None,
            }),
        },
    );
    assert!(!open_business(&s, f.tech).contains("Reported failed"));
}

/// A worker's queue is in its own start pack, in the order it starts, and its manager sees how
/// full its slots are among its workers.
#[test]
fn a_queued_task_is_in_its_workers_queue_and_its_managers_list_of_workers() {
    let (f, mut s) = scenario();
    let tech = f.tech;
    assert!(
        s.current_task(f.backend).is_some(),
        "Backend's one slot is taken"
    );
    let queued = TaskId::from_u128(0x71);
    push(
        &mut s,
        &f,
        Actor::Agent(tech),
        ProjectEvent::TaskOpened {
            task: Task {
                id: queued,
                title: "Paginate the API".into(),
                ask: "Pages of fifty.".into(),
                part: None,
                raised_by: Party::Agent(tech),
                attachments: vec![],
                parent: Some(f.site),
                serves: None,
                also_serves: vec![],
                spec_ids: vec![],
                codebases: vec![],
            },
            opening: Opening::Delegated(x100_core::task::Assignment::new(
                Party::Agent(tech),
                f.backend,
                x100_core::effort::Effort::Low,
            )),
        },
    );
    let worker = pack_of(&s, f.backend);
    let number = x100_core::task::task_code(s.task(queued).unwrap().seq + 1);
    assert!(
        worker.contains("YOUR QUEUE (tasks given to you that start")
            && worker.contains(&format!("- {number} {queued} (Paginate the API)\n")),
        "{worker}"
    );
    let manager = pack_of(&s, tech);
    assert!(
        manager.contains("; tasks: 0 of 1 in progress, 1 of 3 in review, 1 pending"),
        "{manager}"
    );
    // A lead is started on everything it is given, so its own room is not shown.
    let chief = pack_of(&s, f.ceo);
    assert!(!chief.contains("; tasks: "), "{chief}");
}

/// Every position is told to show coverage of the ask; the chief and leads, who review and write
/// tasks, are told to read the work before they accept it and to name the inputs that make a task
/// hard. A worker, which neither reviews nor writes tasks, is told neither.
#[test]
fn reviewers_read_the_work_and_task_writers_name_the_hard_inputs() {
    let (f, s) = scenario();
    let for_ = Pack {
        why: StartReason::Wake,
        workspace: "Your working directory is a worktree.".into(),
        window_tokens: 200_000,
        share_percent: 50,
        driver_model: None,
        allowed_drivers: String::new(),
        cap: None,
        task: None,
    };
    let sys = |agent| {
        head_split(
            &s,
            agent,
            &for_,
            None,
            None,
            None,
            &history::History::default(),
        )
        .0
    };
    let coverage = [
        "check it yourself against each requirement of the ask and each hard input it names, \
         with inputs of your own and not only the happy path",
        "Give the list as `coverage` on `report`, every spec item the task links among it.",
        "A known limit that breaks something the ask requires is not met, not a footnote.",
    ];
    let review = [
        "Read it before you accept",
        "`read_merge_request` the diff and any file at that commit",
        "send back any required item that is not met, missing, or has no evidence",
        "When the work is risky, try at least one hard case yourself.",
        "Refuse a diff that deletes work outside the task's scope.",
        "If you cannot see the work, that is an x100 blocker to report up to the builder, never a \
         reason to accept on the worker's word.",
        "for text, non-Latin scripts, emoji and right-to-left; for documents, embedded images, \
         tables, links and nested structure; empty, very large and corrupt inputs",
    ];
    for agent in [f.ceo, f.tech] {
        let text = sys(agent);
        for what in coverage.iter().chain(&review) {
            assert!(text.contains(what), "{agent} is not told {what:?}");
        }
    }
    let worker = sys(f.backend);
    for what in coverage {
        assert!(worker.contains(what), "the worker is not told {what:?}");
    }
    for what in review {
        assert!(!worker.contains(what), "the worker is told {what:?}");
    }
}

#[test]
fn a_lead_paces_the_build_and_a_worker_bounds_its_tests() {
    let (f, s) = scenario();
    let for_ = Pack {
        why: StartReason::Wake,
        workspace: "Your working directory is a worktree.".into(),
        window_tokens: 200_000,
        share_percent: 50,
        driver_model: None,
        allowed_drivers: String::new(),
        cap: None,
        task: None,
    };
    let sys = |agent| {
        head_split(
            &s,
            agent,
            &for_,
            None,
            None,
            None,
            &history::History::default(),
        )
        .0
    };
    let pace = [
        "start an independent evaluator at the same time as the build, not after it",
        "Build with at most two workers at first, and only along clean boundaries in the code",
        "Collect every finding into one repair batch per worker, then verify the integrated result \
         once.",
        "minor issues go in your report as known limits",
    ];
    let tests = [
        "run the full suite once, before you report",
        "Bound every whole test command, setup and teardown included",
    ];
    let (chief, lead, worker) = (sys(f.ceo), sys(f.tech), sys(f.backend));
    for what in pace {
        assert!(lead.contains(what), "the lead is not told {what:?}");
        assert!(!chief.contains(what), "the chief is told {what:?}");
        assert!(!worker.contains(what), "the worker is told {what:?}");
    }
    for what in tests {
        assert!(worker.contains(what), "the worker is not told {what:?}");
        assert!(!lead.contains(what), "the lead is told {what:?}");
    }
}

#[test]
fn no_guide_says_chief() {
    for position in [
        guide::Position::Ceo,
        guide::Position::Lead,
        guide::Position::Worker,
    ] {
        assert!(
            !guide::guide(position).to_lowercase().contains("chief"),
            "the guide of {position:?} says chief"
        );
    }
}

#[test]
fn no_start_pack_says_chief_for_a_team_lead_named_lead() {
    let (f, mut s) = scenario();
    let tech = s.agent(f.tech).unwrap().clone();
    let position = s.project().unwrap().team.position(f.tech).unwrap().clone();
    let lead = x100_core::id::AgentId::from_u128(9_000);
    push(
        &mut s,
        &f,
        Actor::Agent(f.ceo),
        ProjectEvent::AgentAdded(x100_core::agent::Agent {
            id: lead,
            role: "Lead".into(),
            charter: "Leads a team.".into(),
            position,
            appearance: tech.appearance,
            max_concurrency: 1,
        }),
    );
    let for_ = Pack {
        why: StartReason::Wake,
        workspace: String::new(),
        window_tokens: 200_000,
        share_percent: 50,
        driver_model: None,
        allowed_drivers: String::new(),
        cap: None,
        task: None,
    };
    for agent in [f.ceo, f.tech, lead, f.backend] {
        let (system, initial) = head_split(
            &s,
            agent,
            &for_,
            None,
            None,
            None,
            &history::History::default(),
        );
        let turn = turn_input(&s, agent, None, &[], &[]);
        for (part, text) in [("system", system), ("initial", initial), ("turn", turn)] {
            let lines: Vec<_> = text
                .lines()
                .filter(|l| l.to_lowercase().contains("chief"))
                .collect();
            assert!(
                lines.is_empty(),
                "the {part} of {agent} says chief: {lines:#?}"
            );
        }
    }
    assert!(pack_of(&s, f.ceo).contains(&format!("Team lead Lead: {lead}")));
    assert!(!pack_of(&s, f.ceo).contains("Lead Lead"));
}

#[test]
fn start_pack_lists_on_demand_skills_within_limit_and_omits_memory_and_scratchpad() {
    let (f, s) = scenario();
    for agent in [f.ceo, f.tech, f.backend] {
        let pack = pack_of(&s, agent);
        assert!(!pack.contains("YOUR MEMORY"), "{pack}");
        assert!(!pack.contains("YOUR SCRATCHPAD"), "{pack}");
        assert!(!pack.contains("`remember`"), "{pack}");
        assert!(!pack.contains("`read_note`"), "{pack}");
        assert!(!pack.contains("`scratch_write`"), "{pack}");
        assert!(pack.contains("SKILLS YOU CAN LOAD"), "{pack}");
        for name in [
            x100_skills::BRAND_KIT,
            x100_skills::BRAND_VOICE,
            x100_skills::BUILD_AND_VERIFY,
            x100_skills::DESIGN,
            x100_skills::ORCHESTRATE_PLAN,
            x100_skills::ORCHESTRATE,
        ] {
            assert!(pack.contains(name), "missing {name} in {agent}'s pack");
        }
        let start = pack.find("SKILLS YOU CAN LOAD").unwrap();
        let end = pack[start..].find("\n\n").unwrap_or(pack.len() - start);
        assert!(end <= x100_skills::SKILLS_LIMIT);
    }
    assert!(pack_of(&s, f.ceo).contains("SKILL executive-summary"));
    assert!(!pack_of(&s, f.backend).contains("executive-summary"));
}
