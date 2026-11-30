//! `set_up_project` decided from the folded state: who may call it, what the first call opens, and
//! that a later one only renames.

use std::path::PathBuf;

use x100_core::action::AskMeAbout;
use x100_core::effort::EffortRange;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, FileId, MessageId};
use x100_core::inbox::InboxItem;
use x100_core::message::{Message, Route};
use x100_core::money::{Money, Percent};
use x100_core::party::{Actor, Party};
use x100_core::project::{Added, Opened, Settings};
use x100_core::settings::DaemonSettings;
use x100_core::spec::{SpecKind, SpecRevision, SpecStatus};
use x100_core::task::TaskState;
use x100_core::team::LeadSpec;
use x100_core::testing::fernleaf;
use x100_core::time::{Clock, FakeClock, Timestamp};
use x100_core::tool::ToolCall;

use super::slug;
use crate::tools::{Ctx, NewCodeDir, Plan, plan};

const CEO: AgentId = AgentId::from_u128(1);
const SKETCH: FileId = FileId::from_u128(5);

/// A new project: created, and the builder has said hello and then sent a sketch.
fn new_project() -> ProjectState {
    let created = ProjectEvent::Created {
        ceo: CEO,
        charter: "Own it.".into(),
        effort: EffortRange::FULL,
        settings: Settings {
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(50),
            lab_share: Percent::new(10).unwrap(),
            review: Default::default(),
            sandbox: Default::default(),
            trial_before_commit: false,
            remote_repo: false,
            reflection: Default::default(),
            allowed: Default::default(),
        },
    };
    let message = |id: u128, body: &str, attachments: Vec<FileId>| {
        ProjectEvent::MessageSent(Message {
            id: MessageId::from_u128(id),
            route: Route::BuilderToCeo,
            body: body.into(),
            attachments,
            in_reply_to: None,
        })
    };
    let file = ProjectEvent::FileAdded(FileRef {
        id: SKETCH,
        name: "sketch.png".into(),
        media_type: "image/png".into(),
        size: 10,
        hash: ContentHash("sha256:x".into()),
        added_by: Party::Builder,
        attached_to: Some(MessageId::from_u128(3)),
        evidence: None,
    });
    let events = [
        created,
        message(2, "hi", vec![]),
        file,
        message(3, "A todo app, like this sketch.", vec![SKETCH]),
    ];
    let mut state = ProjectState::default();
    for (i, event) in events.into_iter().enumerate() {
        state
            .apply(&Envelope {
                seq: Seq(i as u64 + 1),
                at: Timestamp::from_millis(1_000),
                by: Actor::Builder,
                event,
            })
            .unwrap();
    }
    state
}

fn call(
    state: &ProjectState,
    agent: AgentId,
    root: Option<&str>,
    c: &ToolCall,
) -> Result<Plan, String> {
    let clock = FakeClock::new(Timestamp::from_millis(2_000));
    let settings = DaemonSettings {
        projects_root: root.map(PathBuf::from),
        ..DaemonSettings::default()
    };
    let ctx = Ctx {
        project_id: None,
        action: x100_core::id::ActionId::from_u128(1),
        agent,
        driver: None,
        now: clock.now(),
        settings: &settings,
        clock: &clock,
        dice: &x100_core::dice::SeededDice::new(1),
        file_stored: false,
        homebox: None,
        unmerged: false,
        own_changes: &[],
        pages: &[],
        found: None,
        file_read: None,
        daemon: None,
        suppress_comment_wake: false,
    };
    plan(state, &ctx, c)
}

fn set_up(name: &str, brief: Option<&str>) -> ToolCall {
    ToolCall::SetUpProject {
        priority: x100_core::capacity::Priority::Normal,
        name: name.into(),
        intent: "A todo list in one page.".into(),
        brief: brief.map(Into::into),
    }
}

fn fold(state: &ProjectState, plan: Plan) -> ProjectState {
    let mut state = state.clone();
    for (by, event) in plan.events {
        let seq = Seq(state.seq().unwrap().0 + 1);
        let at = Timestamp::from_millis(2_000);
        let e = Envelope { seq, at, by, event };
        // As the store appends: admitted first, then applied.
        state.admit(&e).unwrap();
        state.apply(&e).unwrap();
    }
    state
}

#[test]
fn the_first_call_sets_the_project_up_and_opens_the_builders_task() {
    let state = new_project();
    let brief = "One index.html with a todo list that survives a reload.";
    let plan = call(&state, CEO, Some("/x"), &set_up("Todo app", Some(brief))).unwrap();
    assert_eq!(
        plan.code_dir,
        Some(NewCodeDir {
            root: "/x".into(),
            slug: "todo-app".into()
        })
    );
    let after = fold(&state, plan);
    let project = after.project().unwrap();
    assert_eq!(project.name(), Some("Todo app"));
    let task = after.tasks().next().expect("a task");
    assert_eq!(task.task.ask, brief);
    assert_eq!(task.task.title, "A todo app, like this sketch");
    assert_eq!(task.task.raised_by, Party::Builder);
    assert_eq!(task.task.attachments, vec![SKETCH]);
    let TaskState::InProgress(a) = &task.state else {
        panic!("not in progress")
    };
    assert_eq!((a.delegator, a.assignee), (Party::Builder, CEO));
    let ceo = after.agent(CEO).unwrap();
    let delivered: Vec<_> = ceo.inbox.waiting().map(|i| ceo.items[&i].clone()).collect();
    assert!(delivered.contains(&InboxItem::Task { task: task.task.id }));
}

/// The builder's next message, after what `state` holds.
fn says(state: &mut ProjectState, body: &str) {
    let seq = Seq(state.seq().unwrap().0 + 1);
    let event = ProjectEvent::MessageSent(Message {
        id: MessageId::from_u128(u128::from(seq.0) + 100),
        route: Route::BuilderToCeo,
        body: body.into(),
        attachments: vec![],
        in_reply_to: None,
    });
    let at = Timestamp::from_millis(1_500);
    state
        .apply(&Envelope {
            seq,
            at,
            by: Actor::Builder,
            event,
        })
        .unwrap();
}

/// The CEO's brief wraps the request in its own words, as a real model did: the task's ask keeps
/// them, and its title is the builder's request, cut on a word when it is long.
#[test]
fn the_task_is_titled_in_the_builders_words_not_the_ceos_brief() {
    let mut short = new_project();
    says(
        &mut short,
        "create an app that helps teach me machine learning",
    );
    says(&mut short, "yes");
    let brief = "The builder asked: \"create an app that helps teach me machine learning\". Build \
                 an app that teaches machine learning interactively, with quizzes.";
    let plan = call(&short, CEO, Some("/x"), &set_up("ML Tutor", Some(brief))).unwrap();
    let after = fold(&short, plan);
    let task = after.tasks().next().expect("a task");
    assert_eq!(
        task.task.title,
        "Create an app that helps teach me machine learning"
    );
    assert_eq!(task.task.ask, brief);

    let mut long = new_project();
    says(
        &mut long,
        "I want a dashboard that pulls our weekly sales from Shopify and emails a summary \
         to the whole team every Monday morning.\nUse our brand colours.",
    );
    let plan = call(&long, CEO, Some("/x"), &set_up("Sales", Some(brief))).unwrap();
    let after = fold(&long, plan);
    let title = &after.tasks().next().expect("a task").task.title;
    assert_eq!(
        title,
        "I want a dashboard that pulls our weekly sales from Shopify\u{2026}"
    );
    assert!(title.chars().count() <= 61, "{title}");
}

#[test]
fn a_project_on_an_existing_folder_gets_no_new_directory() {
    let mut state = new_project();
    let seq = Seq(state.seq().unwrap().0 + 1);
    let event = ProjectEvent::CodeDirSet {
        dir: "/home/b/shop".into(),
    };
    let at = Timestamp::from_millis(1_500);
    state
        .apply(&Envelope {
            seq,
            at,
            by: Actor::Builder,
            event,
        })
        .unwrap();
    let plan = call(&state, CEO, Some("/x"), &set_up("Shop", Some("Fix it."))).unwrap();
    assert_eq!(plan.code_dir, None);
}

#[test]
fn importing_an_existing_folder_can_set_up_without_opening_a_setup_task() {
    let mut state = new_project();
    let seq = Seq(state.seq().unwrap().0 + 1);
    let event = ProjectEvent::CodeDirSet {
        dir: "/home/b/x100".into(),
    };
    state
        .apply(&Envelope {
            seq,
            at: Timestamp::from_millis(1_500),
            by: Actor::Builder,
            event,
        })
        .unwrap();
    let plan = call(&state, CEO, Some("/x"), &set_up("x100", None)).unwrap();
    assert_eq!(plan.code_dir, None);
    let after = fold(&state, plan);
    assert_eq!(after.project().unwrap().name(), Some("x100"));
    assert_eq!(
        after.tasks().count(),
        0,
        "importing without an immediate build request opens no setup task"
    );
}

#[test]
fn the_first_call_needs_a_name_an_intent_a_brief_and_a_projects_root() {
    let state = new_project();
    let empty = call(&state, CEO, Some("/x"), &set_up("  ", Some("b"))).unwrap_err();
    assert!(empty.contains("`name` is empty"), "{empty}");
    let no_intent = ToolCall::SetUpProject {
        priority: x100_core::capacity::Priority::Normal,
        name: "Todo".into(),
        intent: "".into(),
        brief: Some("b".into()),
    };
    let e = call(&state, CEO, Some("/x"), &no_intent).unwrap_err();
    assert!(e.contains("`intent` is empty"), "{e}");
    let e = call(&state, CEO, Some("/x"), &set_up("Todo", None)).unwrap_err();
    assert!(e.contains("needs `brief`"), "{e}");
    let e = call(&state, CEO, None, &set_up("Todo", Some("b"))).unwrap_err();
    assert!(e.contains("no projects root"), "{e}");
}

#[test]
fn only_the_ceo_sets_a_project_up() {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let e = call(&state, f.tech, Some("/x"), &set_up("Mine", Some("b"))).unwrap_err();
    assert_eq!(e, "only the chief calls `set_up_project`");
}

#[test]
fn a_later_call_renames_and_does_nothing_else() {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let plan = call(
        &state,
        f.ceo,
        Some("/x"),
        &set_up("Fernleaf Shop", Some("b")),
    )
    .unwrap();
    assert_eq!(plan.code_dir, None);
    assert!(plan.commit.is_empty() && plan.merge.is_none());
    assert!(
        matches!(plan.events.as_slice(), [(_, ProjectEvent::Renamed(i))] if i.name == "Fernleaf Shop")
    );
    let tasks = state.tasks().count();
    let after = fold(&state, plan);
    assert_eq!(after.tasks().count(), tasks);
    assert_eq!(
        after.project().unwrap().code_dir,
        state.project().unwrap().code_dir
    );

    let same = ToolCall::SetUpProject {
        priority: x100_core::capacity::Priority::Normal,
        name: "Fernleaf".into(),
        intent: "A waitlist page for Fernleaf, a plant shop.".into(),
        brief: None,
    };
    let e = call(&state, f.ceo, Some("/x"), &same).unwrap_err();
    assert!(e.contains("already has this name"), "{e}");
}

#[test]
fn a_slug_is_lower_case_words_joined_by_dashes() {
    assert_eq!(slug("Todo app"), "todo-app");
    assert_eq!(slug("  Fernleaf: the Shop!! "), "fernleaf-the-shop");
    assert_eq!(slug("Café 2"), "caf-2");
    assert_eq!(slug("???"), "project");
}

/// An imported folder, one that held files, before its name and specs: the code directory and
/// the import's record.
fn gated_import() -> ProjectState {
    fold(
        &new_project(),
        Plan {
            events: vec![
                (
                    Actor::Builder,
                    ProjectEvent::CodeDirSet {
                        dir: "/home/b/shop".into(),
                    },
                ),
                (
                    Actor::Builder,
                    ProjectEvent::Opened(Opened {
                        branch: "main".into(),
                        head: CommitId("0123abcd".into()),
                        branches: 1,
                        remotes: Vec::new(),
                        added: vec![Added::Excluded],
                        held: true,
                    }),
                ),
            ],
            ..Plan::default()
        },
    )
}

fn spec_written(kind: SpecKind) -> (Actor, ProjectEvent) {
    (
        Actor::Agent(CEO),
        ProjectEvent::SpecWritten(SpecRevision {
            kind,
            author: CEO,
            revision: 1,
            status: SpecStatus::Draft,
            body: "# Shop\n\n- Sells tea.".into(),
        }),
    )
}

fn form_team() -> ToolCall {
    ToolCall::FormTeam {
        leads: vec![LeadSpec {
            role: "Tech".into(),
            charter: "Builds the shop.".into(),
            effort: EffortRange::FULL,
            budget: Money::from_dollars(5),
        }],
    }
}

#[test]
fn a_new_projects_first_call_initializes_it_so_its_team_can_form() {
    let state = new_project();
    let refused = call(&state, CEO, Some("/x"), &form_team()).unwrap_err();
    assert!(
        refused.starts_with("Initialize the project first: the project has no name and intent yet"),
        "{refused}"
    );
    let plan = call(
        &state,
        CEO,
        Some("/x"),
        &set_up("Todo app", Some("Make it.")),
    )
    .unwrap();
    assert!(
        plan.events
            .iter()
            .any(|(_, e)| matches!(e, ProjectEvent::ProjectInitialized)),
        "the first call initializes the project in the same append"
    );
    let after = fold(&state, plan);
    assert!(after.project().unwrap().is_initialized());
    call(&after, CEO, Some("/x"), &form_team()).unwrap();
}

#[test]
fn an_import_is_initialized_once_its_brd_prd_and_add_are_written() {
    let state = gated_import();
    let named = fold(
        &state,
        call(&state, CEO, None, &set_up("Shop", None)).unwrap(),
    );
    let refused = call(&named, CEO, None, &form_team()).unwrap_err();
    assert_eq!(
        refused,
        "Initialize the project first: the BRD has no specifications yet; the PRD has no \
         specifications yet; the ADD has no specifications yet. Then call `initialize_project`"
    );
    let create = ToolCall::CreateWorker {
        role: "dev".into(),
        charter: "Writes the code.".into(),
        manager: false,
        effort: None,
        budget: None,
        max_concurrency: None,
    };
    let refused = call(&named, CEO, None, &create).unwrap_err();
    assert!(
        refused.starts_with("Initialize the project first:"),
        "{refused}"
    );

    let early = call(&named, CEO, None, &ToolCall::InitializeProject {}).unwrap_err();
    assert!(
        early.starts_with("the project cannot be initialized yet: the BRD has no"),
        "{early}"
    );

    let written = fold(
        &named,
        Plan {
            events: vec![
                spec_written(SpecKind::Brd),
                spec_written(SpecKind::Prd),
                spec_written(SpecKind::Add),
            ],
            ..Plan::default()
        },
    );
    let initialized = fold(
        &written,
        call(&written, CEO, None, &ToolCall::InitializeProject {}).unwrap(),
    );
    assert!(initialized.project().unwrap().is_initialized());
    call(&initialized, CEO, None, &form_team()).unwrap();

    // A second call records nothing: the answer says it is done.
    let twice = call(&initialized, CEO, None, &ToolCall::InitializeProject {}).unwrap();
    assert!(
        twice.events.is_empty(),
        "a second initialization records no event"
    );
}

/// A project an earlier build set up before initialization existed: named, no team yet and no
/// `ProjectInitialized`. Replayed, as opening its stored log does, with no admission.
fn set_up_before_initialization() -> ProjectState {
    let mut state = new_project();
    let seq = Seq(state.seq().unwrap().0 + 1);
    state
        .apply(&Envelope {
            seq,
            at: Timestamp::from_millis(1_500),
            by: Actor::Agent(CEO),
            event: ProjectEvent::SetUp(x100_core::project::Identity {
                name: "Todo app".into(),
                intent: "A todo list.".into(),
            }),
        })
        .unwrap();
    state
}

#[test]
fn a_project_set_up_before_initialization_forms_its_team_only_after_initialize_project() {
    let state = set_up_before_initialization();
    assert!(!state.project().unwrap().is_initialized());
    assert_eq!(
        call(&state, CEO, Some("/x"), &form_team()).unwrap_err(),
        "Initialize the project first: call `initialize_project`, the team waits for it"
    );

    // A rename is not the first set-up, so it initializes nothing.
    let rename = call(&state, CEO, Some("/x"), &set_up("Todo list", None)).unwrap();
    assert!(
        !rename
            .events
            .iter()
            .any(|(_, e)| matches!(e, ProjectEvent::ProjectInitialized)),
        "a rename does not initialize"
    );

    let initialized = fold(
        &state,
        call(&state, CEO, Some("/x"), &ToolCall::InitializeProject {}).unwrap(),
    );
    assert!(initialized.project().unwrap().is_initialized());
    call(&initialized, CEO, Some("/x"), &form_team()).unwrap();
}

/// The same project with a lead its chief added before the rule, as its stored log holds it.
fn with_a_lead_before_initialization() -> ProjectState {
    let mut state = set_up_before_initialization();
    let seq = Seq(state.seq().unwrap().0 + 1);
    state
        .apply(&Envelope {
            seq,
            at: Timestamp::from_millis(1_600),
            by: Actor::Agent(CEO),
            event: ProjectEvent::AgentAdded(x100_core::agent::Agent {
                id: AgentId::from_u128(2),
                role: "Dev".into(),
                charter: "Builds.".into(),
                position: x100_core::agent::Position::Lead {
                    effort: EffortRange::FULL,
                    budget: Money::from_dollars(10),
                },
                appearance: Default::default(),
                max_concurrency: 1,
            }),
        })
        .unwrap();
    state
}

/// Applies `events` as the store would, admitted first.
fn appended(state: &ProjectState, events: crate::ctx::Events) -> ProjectState {
    fold(
        state,
        Plan {
            events,
            ..Plan::default()
        },
    )
}

#[test]
fn a_team_never_initialized_wakes_its_chief_once_and_an_initialized_one_never() {
    let clock = FakeClock::new(Timestamp::from_millis(3_000));
    let state = with_a_lead_before_initialization();
    let reminder = super::remind_to_initialize(&state, &clock);
    let woken = appended(&state, reminder);
    let notes: Vec<_> = woken
        .agent(CEO)
        .unwrap()
        .inbox
        .waiting()
        .filter_map(|i| match woken.agent(CEO).unwrap().items.get(&i) {
            Some(InboxItem::Job { note, .. }) => Some(note.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(notes, vec![super::INITIALIZE_IT.to_owned()]);
    // While the note waits unread, a second start adds none.
    assert!(super::remind_to_initialize(&woken, &clock).is_empty());
    // No team, nothing to hold up: a project from before the rule that never formed one.
    assert!(super::remind_to_initialize(&set_up_before_initialization(), &clock).is_empty());
    // Initialized, nobody is woken.
    let initialized = fold(
        &woken,
        call(&woken, CEO, Some("/x"), &ToolCall::InitializeProject {}).unwrap(),
    );
    assert!(super::remind_to_initialize(&initialized, &clock).is_empty());
}
