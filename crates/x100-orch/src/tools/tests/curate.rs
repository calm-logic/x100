//! What a task is (PRD-90), as `raise_task` and `delegate` keep it: a task names what it will
//! produce and says its level, which fits under its parent; and the tools a manager curates the
//! tree with, `discard_task` and `set_level`, with the T-number and id in what they answer.

use serde_json::Value;
use x100_core::event::ProjectEvent;
use x100_core::spec::{SpecKind, SpecPart, SpecStatus};
use x100_core::task::{Level, Output, Phase, TaskEvent, TaskState};
use x100_core::tool::LevelChange;

use super::*;

fn brd() -> Vec<SpecPart> {
    vec![SpecPart {
        spec: SpecKind::Brd,
        section: Some("Waitlist".into()),
        item: None,
    }]
}

/// The scene with a BRD whose section top-level work can serve.
fn with_brd() -> Scene {
    let mut s = scene();
    let brd = ToolCall::WriteSpec {
        spec: SpecKind::Brd,
        status: SpecStatus::Draft,
        body: "# BRD\n## Waitlist\nThe form.\n".into(),
    };
    s.state = s.folds(s.f.ceo, &brd);
    s
}

fn raise(
    title: &str,
    parent: Option<TaskId>,
    level: Option<Level>,
    produces: Vec<Output>,
) -> ToolCall {
    ToolCall::RaiseTask {
        title: title.into(),
        ask: "Do it.".into(),
        part: None,
        attachments: vec![],
        parent,
        serves: None,
        spec_links: if parent.is_none() { brd() } else { vec![] },
        spec_ids: vec![],
        codebases: vec![],
        level,
        produces,
    }
}

fn delegate(
    to: AgentId,
    title: &str,
    parent: Option<TaskId>,
    level: Option<Level>,
    produces: Vec<Output>,
) -> ToolCall {
    ToolCall::Delegate {
        to: Delegatee::Child(to),
        task: Delegated::New {
            title: title.into(),
            ask: "Do it.".into(),
            attachments: vec![],
            parent,
            spec_links: vec![],
            spec_ids: vec![],
            codebases: vec![],
            level,
            produces,
        },
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
    }
}

fn opened(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .task
        .id
}

/// The call's reply, as the desk would answer it, read as JSON.
fn reply(s: &Scene, agent: AgentId, call: &ToolCall) -> Value {
    let plan = s.call(agent, call).expect("allowed");
    let events: Vec<ProjectEvent> = plan.events.into_iter().map(|(_, e)| e).collect();
    serde_json::from_str(&crate::tools::reply(&s.state, call, &events)).unwrap()
}

/// The refusal says what a task is and where a question or curation goes instead.
fn says_the_rule(why: &str) {
    for words in [
        "A task is work that results in output artifacts",
        "`produces`",
        "ask in chat",
        "the chief does it directly",
    ] {
        assert!(why.contains(words), "{words:?} missing from: {why}");
    }
}

#[test]
fn a_task_that_names_nothing_it_produces_is_refused_by_both_tools_with_the_rule() {
    let mut s = with_brd();
    // The builder's decision as a task: what PRD-90 rules out.
    let decision = raise(
        "Builder decision: the palette",
        None,
        Some(Level::Task),
        vec![],
    );
    says_the_rule(&s.refused(s.f.ceo, &decision));
    // A lead delegating curation as a task, under the work it holds.
    let curation = delegate(
        s.f.frontend,
        "Relink the tasks to the PRD",
        Some(s.f.site),
        Some(Level::Task),
        vec![],
    );
    says_the_rule(&s.refused(s.f.tech, &curation));

    // Naming what it will leave behind, each goes through and the task shows it.
    let named = raise(
        "Dark mode",
        None,
        Some(Level::Story),
        vec![Output::Code, Output::Recording],
    );
    s.state = s.folds(s.f.ceo, &named);
    let dark = opened(&s.state, "Dark mode");
    assert_eq!(
        s.state.task(dark).unwrap().task.produces,
        [Output::Code, Output::Recording]
    );
    let given = delegate(
        s.f.frontend,
        "Fix the hero",
        Some(s.f.site),
        Some(Level::Task),
        vec![Output::Code],
    );
    s.state = s.folds(s.f.tech, &given);
    let hero = opened(&s.state, "Fix the hero");
    assert_eq!(s.state.task(hero).unwrap().task.produces, [Output::Code]);
}

#[test]
fn a_task_says_its_level_which_is_never_given_by_default() {
    let s = with_brd();
    for call in [
        raise("Checkout", None, None, vec![Output::Code]),
        delegate(
            s.f.frontend,
            "Polish",
            Some(s.f.site),
            None,
            vec![Output::Code],
        ),
    ] {
        let by = if matches!(call, ToolCall::RaiseTask { .. }) {
            s.f.ceo
        } else {
            s.f.tech
        };
        let why = s.refused(by, &call);
        assert!(why.contains("in `level`"), "{why}");
        assert!(why.contains("never by where it sits"), "{why}");
    }
}

/// Each of the owner's four shapes is raised and delegated through the tools, with a task five
/// deep under the epic; a shape outside them is refused with the rule.
#[test]
fn the_four_shapes_go_through_the_tools_and_no_other() {
    let mut s = with_brd();
    let code = || vec![Output::Code];
    // Epic > Story > Task > Task > Task > Task.
    s.state = s.folds(s.f.ceo, &raise("Shop", None, Some(Level::Epic), code()));
    let epic = opened(&s.state, "Shop");
    s.state = s.folds(s.f.ceo, &ToolCall::StartTask { task: epic });
    s.state = s.folds(
        s.f.ceo,
        &delegate(s.f.tech, "Checkout", Some(epic), Some(Level::Story), code()),
    );
    let story = opened(&s.state, "Checkout");
    let mut parent = story;
    for depth in 2..=5 {
        let title = format!("Step at depth {depth}");
        s.state = s.folds(
            s.f.tech,
            &raise(&title, Some(parent), Some(Level::Task), code()),
        );
        parent = opened(&s.state, &title);
    }
    assert_eq!(s.state.ancestry(parent).len() - 1, 5, "five below the epic");
    assert_eq!(s.state.level(epic), Some(Level::Epic));
    assert_eq!(s.state.level(story), Some(Level::Story));
    assert_eq!(s.state.level(parent), Some(Level::Task));

    // A story at the top with a task under it.
    s.state = s.folds(s.f.ceo, &raise("Search", None, Some(Level::Story), code()));
    let search = opened(&s.state, "Search");
    s.state = s.folds(
        s.f.ceo,
        &raise("Index", Some(search), Some(Level::Task), code()),
    );
    // Tasks under a task, and a lone task.
    s.state = s.folds(
        s.f.ceo,
        &raise("Fix the flaky tests", None, Some(Level::Task), code()),
    );
    let flaky = opened(&s.state, "Fix the flaky tests");
    s.state = s.folds(
        s.f.ceo,
        &raise("Pin the clock", Some(flaky), Some(Level::Task), code()),
    );
    s.state = s.folds(
        s.f.ceo,
        &raise("Bump the toolchain", None, Some(Level::Task), code()),
    );
    for (title, level) in [
        ("Search", Level::Story),
        ("Index", Level::Task),
        ("Fix the flaky tests", Level::Task),
        ("Pin the clock", Level::Task),
        ("Bump the toolchain", Level::Task),
    ] {
        assert_eq!(
            s.state.level(opened(&s.state, title)),
            Some(level),
            "{title}"
        );
    }

    // Outside the shapes: an epic below the top, a task straight under an epic, a story under a
    // story or a task.
    for (parent, level) in [
        (story, Level::Epic),
        (epic, Level::Task),
        (search, Level::Story),
        (flaky, Level::Story),
    ] {
        let why = s.refused(
            s.f.ceo,
            &raise("Misplaced", Some(parent), Some(level), code()),
        );
        assert!(why.contains("cannot go under"), "{why}");
        assert!(why.contains("An epic is only ever at the top"), "{why}");
    }
}

#[test]
fn a_manager_discards_a_planned_task_and_it_leaves_the_tree_with_its_reason_in_the_log() {
    let mut s = with_brd();
    // One of the old decision tasks, as an earlier build let it be raised.
    s.state = s.folds(
        s.f.ceo,
        &raise(
            "Builder decision: R7",
            None,
            Some(Level::Task),
            vec![Output::Files],
        ),
    );
    let decision = opened(&s.state, "Builder decision: R7");
    let code = s.state.task(decision).unwrap().code();
    let call = ToolCall::DiscardTask {
        task: decision,
        reason: "A decision for the builder: asked in chat instead.".into(),
    };
    // A lead does not curate the chief's work at the top.
    assert!(
        s.refused(s.f.tech, &call)
            .contains("not in a branch you hold")
    );
    // A worker has no such tool.
    assert!(s.refused(s.f.research, &call).contains("only managers"));
    let empty = ToolCall::DiscardTask {
        task: decision,
        reason: " ".into(),
    };
    assert!(s.refused(s.f.ceo, &empty).contains("`reason`"));

    let answer = reply(&s, s.f.ceo, &call);
    assert_eq!(answer["discarded"][0]["task"], decision.to_string());
    assert_eq!(answer["discarded"][0]["number"], code);
    let plan = s.call(s.f.ceo, &call).unwrap();
    s.state = s.folds(s.f.ceo, &call);
    let rec = s.state.task(decision).unwrap();
    assert_eq!(rec.state, TaskState::Discarded);
    assert_eq!(s.state.rollup(decision).unwrap().phase, Phase::Done);
    assert_eq!(
        rec.discarded.as_deref(),
        Some("A decision for the builder: asked in chat instead.")
    );
    // The log's words name it by number and id, with the reason.
    let event = plan
        .events
        .iter()
        .map(|(_, e)| e)
        .find(|e| matches!(e, ProjectEvent::Task { .. }))
        .unwrap();
    let (kind, words) = crate::recall::readable(&s.state, event).unwrap();
    assert_eq!(kind, "discarded");
    assert_eq!(
        words,
        format!("{code} {decision}: A decision for the builder: asked in chat instead.")
    );
    // Nothing more is done with it.
    assert!(s.refused(s.f.ceo, &call).contains("Discarded"));
    assert!(
        s.refused(s.f.ceo, &ToolCall::StartTask { task: decision })
            .contains("Discarded")
    );
}

#[test]
fn a_lead_discards_planned_work_in_its_branch_but_not_work_delegated_to_it() {
    let mut s = scene();
    let bug = s.f.bug;
    assert_eq!(s.state.task(bug).unwrap().state, TaskState::NewIdea);
    let call = ToolCall::DiscardTask {
        task: bug,
        reason: "Fixed by the landing page's rework.".into(),
    };
    s.state = s.folds(s.f.tech, &call);
    assert_eq!(s.state.task(bug).unwrap().state, TaskState::Discarded);

    // The story the chief gave it is the chief's to decide on: Tech reports it instead.
    let site = ToolCall::DiscardTask {
        task: s.f.site,
        reason: "Not needed.".into(),
    };
    let why = s.refused(s.f.tech, &site);
    assert!(why.contains("report"), "{why}");
}

#[test]
fn the_chief_discards_a_builders_task_it_holds_once_nothing_under_it_is_open() {
    let mut s = with_brd();
    s.state = s.folds(
        s.f.ceo,
        &raise("Gift cards", None, Some(Level::Task), vec![Output::Code]),
    );
    let gift = opened(&s.state, "Gift cards");
    s.state = s.folds(s.f.ceo, &ToolCall::StartTask { task: gift });
    s.state = s.folds(
        s.f.ceo,
        &delegate(
            s.f.tech,
            "Card form",
            Some(gift),
            Some(Level::Task),
            vec![Output::Code],
        ),
    );
    let call = ToolCall::DiscardTask {
        task: gift,
        reason: "The builder dropped gift cards.".into(),
    };
    let why = s.refused(s.f.ceo, &call);
    assert!(why.contains("nothing open under it"), "{why}");

    // A planned part goes with it.
    let mut s = with_brd();
    s.state = s.folds(
        s.f.ceo,
        &raise("Gift cards", None, Some(Level::Task), vec![Output::Code]),
    );
    let gift = opened(&s.state, "Gift cards");
    s.state = s.folds(s.f.ceo, &ToolCall::StartTask { task: gift });
    s.state = s.folds(
        s.f.ceo,
        &raise(
            "Card art",
            Some(gift),
            Some(Level::Task),
            vec![Output::Files],
        ),
    );
    let art = opened(&s.state, "Card art");
    let call = ToolCall::DiscardTask {
        task: gift,
        reason: "The builder dropped gift cards.".into(),
    };
    s.state = s.folds(s.f.ceo, &call);
    for t in [gift, art] {
        assert_eq!(s.state.task(t).unwrap().state, TaskState::Discarded);
    }
    assert!(
        !s.state.agent(s.f.ceo).unwrap().open_tasks.contains(&gift),
        "no longer the chief's to report"
    );
}

#[test]
fn a_manager_relevels_a_branch_in_one_call_checked_as_a_whole() {
    let mut s = with_brd();
    let code = || vec![Output::Code];
    // Today's shape: a plain task at the top with plain tasks under it.
    s.state = s.folds(s.f.ceo, &raise("Launch", None, Some(Level::Task), code()));
    let top = opened(&s.state, "Launch");
    s.state = s.folds(
        s.f.ceo,
        &raise("Site", Some(top), Some(Level::Task), code()),
    );
    s.state = s.folds(
        s.f.ceo,
        &raise("Waitlist", Some(top), Some(Level::Task), code()),
    );
    let site = opened(&s.state, "Site");
    let waitlist = opened(&s.state, "Waitlist");
    s.state = s.folds(
        s.f.ceo,
        &raise("Hero", Some(site), Some(Level::Task), code()),
    );

    // The top alone cannot be an epic over plain tasks.
    let alone = ToolCall::SetLevel {
        levels: vec![LevelChange {
            task: top,
            level: Level::Epic,
        }],
    };
    let why = s.refused(s.f.ceo, &alone);
    assert!(why.contains("in the same call"), "{why}");

    let all = ToolCall::SetLevel {
        levels: vec![
            LevelChange {
                task: top,
                level: Level::Epic,
            },
            LevelChange {
                task: site,
                level: Level::Story,
            },
            LevelChange {
                task: waitlist,
                level: Level::Story,
            },
        ],
    };
    // A lead curates only its own branch.
    assert!(
        s.refused(s.f.tech, &all)
            .contains("not in a branch you hold")
    );
    let answer = reply(&s, s.f.ceo, &all);
    assert_eq!(
        answer["levels"][0]["number"],
        s.state.task(top).unwrap().code()
    );
    assert_eq!(answer["levels"][0]["level"], "epic");
    s.state = s.folds(s.f.ceo, &all);
    assert_eq!(
        [top, site, waitlist].map(|t| s.state.level(t)),
        [Some(Level::Epic), Some(Level::Story), Some(Level::Story)]
    );
    assert_eq!(
        s.state.level(opened(&s.state, "Hero")),
        Some(Level::Task),
        "the task under the story is left as it is"
    );
}

#[test]
fn what_the_tools_answer_names_each_task_by_its_number_and_id() {
    let mut s = with_brd();
    let raised = raise("Dark mode", None, Some(Level::Story), vec![Output::Code]);
    let next = format!("T-{:03}", s.state.tasks().count() + 1);
    let answer = reply(&s, s.f.ceo, &raised);
    assert_eq!(answer["number"], next);
    assert!(answer["task"].as_str().unwrap().starts_with("tsk_"));
    s.state = s.folds(s.f.ceo, &raised);
    let dark = opened(&s.state, "Dark mode");
    let start = ToolCall::StartTask { task: dark };
    assert_eq!(reply(&s, s.f.ceo, &start)["number"], next);
    s.state = s.folds(s.f.ceo, &start);
    let given = delegate(
        s.f.tech,
        "Theme toggle",
        Some(dark),
        Some(Level::Task),
        vec![Output::Code],
    );
    let answer = reply(&s, s.f.ceo, &given);
    assert_eq!(
        answer["number"],
        format!("T-{:03}", s.state.tasks().count() + 1)
    );
    // The log's words for a new task carry both too.
    s.state = s.folds(s.f.ceo, &given);
    let toggle = opened(&s.state, "Theme toggle");
    let rec = s.state.task(toggle).unwrap();
    let opening = ProjectEvent::TaskOpened {
        task: rec.task.clone(),
        opening: x100_core::task::Opening::Raised,
    };
    let (_, words) = crate::recall::readable(&s.state, &opening).unwrap();
    assert!(
        words.starts_with(&format!("{} {toggle} (task): Theme toggle", rec.code())),
        "{words}"
    );
    let set = ProjectEvent::Task {
        task: toggle,
        event: TaskEvent::LevelSet(Level::Task),
    };
    let (_, words) = crate::recall::readable(&s.state, &set).unwrap();
    assert_eq!(words, format!("{} {toggle} is now a task", rec.code()));
}
