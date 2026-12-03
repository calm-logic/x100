//! Table tests: every tool, merge, egress and command row, at every level.

mod common;

use common::*;
use x100_core::action::{ActionKind, AskMeAbout, Decision, Risk};
use x100_core::effort::{Effort, EffortRange};
use x100_core::id::JobId;
use x100_core::job::{Interval, Schedule};
use x100_core::money::Money;
use x100_core::process::ProcessName;
use x100_core::spec::{SpecKind, SpecStatus};
use x100_core::task::{Progress, Verdict};
use x100_core::team::{LeadSpec, TeamChange};
use x100_core::time::Timestamp;
use x100_core::tool::{
    AgentOutcome, Delegated, Delegatee, JobRequest, Proposal, Recipient, ToolCall,
};
use x100_gate::{holds, rule};

fn progress() -> Progress {
    Progress {
        note: "n".into(),
        done: None,
    }
}

fn lead(budget: Money) -> LeadSpec {
    LeadSpec {
        role: "Tech".into(),
        charter: "c".into(),
        effort: EffortRange::FULL,
        budget,
    }
}

/// One call of every variant, each with the row it should fall under.
fn every_tool(f: &x100_core::testing::Fernleaf) -> Vec<(ToolCall, &'static str)> {
    let t = f.landing;
    let child = Delegatee::Child(f.backend);
    let new_task = || Delegated::New {
        title: "t".into(),
        ask: "a".into(),
        attachments: vec![],
        parent: None,
        spec_links: vec![],
        spec_ids: vec![],
        codebases: vec![],
    };
    vec![
        (
            ToolCall::Delegate {
                to: child.clone(),
                task: new_task(),
                effort: Effort::High,
                priority: Default::default(),
                models: vec![],
                size: None,
                fresh: false,
            },
            "tool.delegate",
        ),
        (
            ToolCall::Review {
                task: t,
                verdict: Verdict::Accept,
            },
            "tool.routine",
        ),
        (
            ToolCall::Report {
                task: t,
                outcome: AgentOutcome::Completed,
                summary: "s".into(),
                no_evidence: None,
                evidence: vec![],
                coverage: Vec::new(),
            },
            "tool.routine",
        ),
        (
            ToolCall::Message {
                to: Recipient::Builder,
                body: "b".into(),
                attachments: vec![],
                in_reply_to: None,
                question: None,
            },
            "tool.routine",
        ),
        (
            ToolCall::Wait {
                deadline: None,
                task: t,
                progress: progress(),
            },
            "tool.routine",
        ),
        (
            ToolCall::Schedule {
                when: Schedule::Once {
                    at: Timestamp::from_millis(1),
                },
                does: JobRequest::Wake {
                    agent: f.backend,
                    note: "n".into(),
                },
            },
            "tool.schedule.once",
        ),
        (
            ToolCall::CancelJob {
                job: JobId::from_u128(1),
            },
            "tool.routine",
        ),
        (
            ToolCall::RaiseTask {
                title: "t".into(),
                ask: "a".into(),
                part: None,
                attachments: vec![],
                parent: Some(t),
                serves: None,
                spec_links: vec![],
                spec_ids: vec![],
                codebases: vec![],
                size: None,
            },
            "tool.routine",
        ),
        (ToolCall::StartTask { task: t }, "tool.routine"),
        (
            ToolCall::Comment {
                on: x100_core::comment::Target::Task(t),
                body: "Done.".into(),
                in_reply_to: None,
                mentions: vec![],
                evidence: vec![],
                request_review: false,
                no_evidence: None,
                stop: false,
            },
            "tool.routine",
        ),
        (
            ToolCall::UpdateTask {
                task: t,
                progress: progress(),
                effort: None,
                spec_links: None,
                spec_ids: None,
            },
            "tool.routine",
        ),
        (
            ToolCall::SetTaskSize {
                task: t,
                size: x100_core::size::Size::new(3).unwrap(),
                why: "a review round is likely".into(),
            },
            "tool.routine",
        ),
        (
            ToolCall::ReadSpec {
                spec: SpecKind::Brd,
            },
            "tool.recall",
        ),
        (
            ToolCall::ReadFile {
                file: x100_core::id::FileId::from_u128(1),
            },
            "tool.recall",
        ),
        (
            ToolCall::WriteSpec {
                spec: SpecKind::Brd,
                status: SpecStatus::Draft,
                body: "b".into(),
            },
            "tool.routine",
        ),
        (
            ToolCall::AddFile {
                name: "n".into(),
                media_type: "image/png".into(),
                size: 1,
                hash: x100_core::file::ContentHash("h".into()),
            },
            "tool.routine",
        ),
        (
            ToolCall::SetPreview {
                url: "http://localhost:3000".into(),
            },
            "tool.routine",
        ),
        (
            ToolCall::LoadSkill {
                skill: x100_core::testing::deploy_skill(),
            },
            "tool.routine",
        ),
        (
            ToolCall::StartProcess {
                name: ProcessName("dev".into()),
                command: "npm run dev".into(),
                port: None,
            },
            "tool.start_process",
        ),
        (
            ToolCall::StartProcess {
                name: ProcessName("dev".into()),
                command: "npm run dev".into(),
                port: Some(5173),
            },
            "tool.start_process.exposed",
        ),
        (
            ToolCall::StopProcess {
                name: ProcessName("dev".into()),
            },
            "tool.routine",
        ),
        (
            ToolCall::RecordEvidence {
                task: f.api,
                target: x100_core::evidence::Target::Page("index.html".into()),
                steps: vec![x100_core::evidence::Step::Click("#add".into())],
            },
            "tool.record_evidence",
        ),
        (
            ToolCall::Remember {
                note: x100_core::memory::NoteName("n".into()),
                body: "b".into(),
                sources: vec![],
            },
            "tool.routine",
        ),
        (
            ToolCall::ReadNote {
                note: x100_core::memory::NoteName("n".into()),
            },
            "tool.recall",
        ),
        (ToolCall::SearchNotes { query: "q".into() }, "tool.recall"),
        (
            ToolCall::SearchLog {
                query: "q".into(),
                limit: None,
            },
            "tool.recall",
        ),
        (
            ToolCall::ReadTranscript {
                before: None,
                limit: None,
            },
            "tool.recall",
        ),
        (
            ToolCall::FormTeam {
                leads: vec![lead(Money::from_dollars(5))],
            },
            "tool.team_change",
        ),
        (
            ToolCall::SetEffort {
                agent: f.backend,
                range: EffortRange::FULL,
            },
            "tool.set_effort.not_raised",
        ),
        (
            ToolCall::SetBudget {
                lead: f.tech,
                budget: Money::ZERO,
            },
            "tool.set_budget.not_raised",
        ),
        (
            ToolCall::ReadLog {
                from: x100_core::event::Seq(1),
                to: None,
            },
            "tool.routine",
        ),
        (ToolCall::ReadMemories { agent: f.backend }, "tool.routine"),
        (
            ToolCall::ScratchWrite {
                text: "the build needs the VPN".into(),
                ttl_hours: None,
            },
            "tool.routine",
        ),
        (
            ToolCall::ScratchUpdate {
                entry: x100_core::scratchpad::ScratchId(1),
                text: Some("the build needs no VPN".into()),
                ttl_hours: Some(2),
            },
            "tool.routine",
        ),
        (
            ToolCall::ScratchPrune {
                entries: vec![x100_core::scratchpad::ScratchId(1)],
                agent: Some(f.backend),
            },
            "tool.routine",
        ),
        (
            ToolCall::Promote {
                agent: f.backend,
                entry: x100_core::scratchpad::ScratchId(1),
                note: x100_core::memory::NoteName("quirks".into()),
                prune: true,
            },
            "tool.routine",
        ),
        (
            ToolCall::ProposeChange(Proposal::Trial {
                change: x100_core::trial::TrialChange::CompactMemory {
                    agent: f.tech,
                    notes: vec![(x100_core::memory::NoteName("n".into()), "b".into())],
                },
                eval: x100_core::trial::EvalSet {
                    items: vec![],
                    runs_per_arm: 3,
                },
                signals: Vec::new(),
            }),
            "tool.routine",
        ),
        (
            ToolCall::ProposeChange(Proposal::Correction {
                agent: f.tech,
                note: x100_core::memory::NoteName("deploys".into()),
                body: "b".into(),
                sources: vec![x100_core::event::Seq(1)],
                signals: Vec::new(),
            }),
            "tool.routine",
        ),
        (
            ToolCall::ProposeChange(Proposal::Team {
                changes: vec![TeamChange::Retire { agent: f.research }],
                telemetry: "t".into(),
                team_toml: String::new(),
                signals: Vec::new(),
            }),
            "tool.team_change",
        ),
        (
            ToolCall::SetUpProject {
                name: "n".into(),
                intent: "i".into(),
                brief: None,
            },
            "tool.routine",
        ),
        (ToolCall::InitializeProject {}, "tool.routine"),
        (ToolCall::ListIntegrations {}, "tool.list_integrations"),
        (
            ToolCall::LinkProject {
                homebox_project: "foobar".into(),
                environment: None,
            },
            "tool.link_project",
        ),
        (
            ToolCall::UpsertHomebox { environment: None },
            "tool.upsert_homebox",
        ),
        (
            ToolCall::Deploy { environment: None },
            "tool.deploy.publish_first",
        ),
        (
            ToolCall::RequestAccess {
                path: "~/photos".into(),
                access: x100_core::access::Access::ReadWrite,
                reason: "r".into(),
                found: None,
            },
            "tool.request_access",
        ),
        (
            ToolCall::CreateWorker {
                role: "Optimizer".into(),
                charter: "Runs competing optimization strategies.".into(),
                manager: false,
                effort: None,
                budget: None,
                max_concurrency: Some(3),
            },
            "tool.routine",
        ),
        (ToolCall::ListSecrets {}, "tool.recall"),
        (
            ToolCall::UpdateProjectSettings {
                name: Some("Fernleaf".into()),
                intent: None,
                preview: None,
                remote_repo: None,
            },
            "tool.routine",
        ),
        (ToolCall::ListSpecDocs {}, "tool.recall"),
        (
            ToolCall::SearchTasks {
                filter: Default::default(),
            },
            "tool.recall",
        ),
        (
            ToolCall::ReadTask {
                task: "T-001".into(),
            },
            "tool.recall",
        ),
        (
            ToolCall::ReadMergeRequest {
                task: f.api,
                page: Some(1),
                file: None,
            },
            "tool.recall",
        ),
        (
            ToolCall::ReassignTask {
                task: x100_core::id::TaskId::from_u128(1),
                to: x100_core::id::AgentId::from_u128(2),
            },
            "tool.routine",
        ),
        (
            ToolCall::CancelTask {
                task: x100_core::id::TaskId::from_u128(1),
                reason: "Superseded".into(),
            },
            "tool.routine",
        ),
        (
            ToolCall::ReadSpecDoc {
                doc: x100_core::id::SpecDocId::from_u128(1),
            },
            "tool.recall",
        ),
        (
            ToolCall::WriteSpecDoc {
                id: None,
                title: "Product Requirements".into(),
                description: "Core flows".into(),
                status: SpecStatus::Draft,
            },
            "tool.routine",
        ),
        (
            ToolCall::DeleteSpecDoc {
                doc: x100_core::id::SpecDocId::from_u128(1),
            },
            "tool.routine",
        ),
        (
            ToolCall::UpsertSpec {
                id: None,
                doc: x100_core::id::SpecDocId::from_u128(1),
                code: Some("PRD-1".into()),
                title: "Waitlist signup".into(),
                body: "Collect email address.".into(),
                category: "Onboarding".into(),
                subcategory: Some("Waitlist".into()),
                order: Some(0),
                status: SpecStatus::Draft,
            },
            "tool.routine",
        ),
        (
            ToolCall::DeleteSpec {
                spec: x100_core::id::SpecId::from_u128(1),
            },
            "tool.routine",
        ),
        (
            ToolCall::ReorderSpecs {
                doc: x100_core::id::SpecDocId::from_u128(1),
                order: vec![x100_core::id::SpecId::from_u128(1)],
            },
            "tool.routine",
        ),
        (ToolCall::ListCodebases {}, "tool.recall"),
        (
            ToolCall::AddCodebase {
                name: "backend".into(),
                path: "/tmp/backend".into(),
                default_branch: Some("main".into()),
                repository: None,
            },
            "tool.routine",
        ),
        (ToolCall::ListEnvironments {}, "tool.recall"),
        (
            ToolCall::UpsertEnvironment {
                id: None,
                name: "local".into(),
                kind: x100_core::environment::EnvironmentKind::Local {
                    machine: None,
                    workdir: None,
                },
                purpose: x100_core::environment::EnvironmentPurpose::Compute,
                url: None,
                status: x100_core::environment::EnvironmentStatus::Active,
            },
            "tool.routine",
        ),
        (
            ToolCall::AddEvidence {
                task: t,
                captured_on: None,
                kind: x100_core::evidence::EvidenceKind::Metric {
                    name: "p99_ms".into(),
                    value: "42".into(),
                    unit: Some("ms".into()),
                },
                file: None,
                summary: "p99 latency 42ms".into(),
            },
            "tool.routine",
        ),
        (
            ToolCall::ClassifyBatch {
                question: "Category?".into(),
                options: vec![
                    x100_core::tool::ClassifyOption {
                        name: "a".into(),
                        description: "Option A".into(),
                    },
                    x100_core::tool::ClassifyOption {
                        name: "b".into(),
                        description: "Option B".into(),
                    },
                ],
                items: vec!["item 1".into()],
            },
            "tool.classify_batch",
        ),
    ]
}

/// Maps every variant, and every kind of proposal, to a number with no wildcard, so a new
/// `ToolCall` or `Proposal` variant stops this test from compiling until it is added here and
/// given a case in `every_tool`.
fn variant_index(call: &ToolCall) -> usize {
    match call {
        ToolCall::Delegate { .. } => 0,
        ToolCall::Review { .. } => 1,
        ToolCall::Report { .. } => 2,
        ToolCall::Message { .. } => 3,
        ToolCall::Wait { .. } => 4,
        ToolCall::Schedule { .. } => 5,
        ToolCall::CancelJob { .. } => 6,
        ToolCall::RaiseTask { .. } => 7,
        ToolCall::UpdateTask { .. } => 8,
        ToolCall::WriteSpec { .. } => 9,
        ToolCall::AddFile { .. } => 10,
        ToolCall::SetPreview { .. } => 11,
        ToolCall::LoadSkill { .. } => 12,
        ToolCall::StartProcess { port: None, .. } => 13,
        ToolCall::StartProcess { port: Some(_), .. } => 31,
        ToolCall::StopProcess { .. } => 14,
        ToolCall::Remember { .. } => 15,
        ToolCall::FormTeam { .. } => 16,
        ToolCall::SetEffort { .. } => 17,
        ToolCall::SetBudget { .. } => 18,
        ToolCall::ReadLog { .. } => 19,
        ToolCall::ReadMemories { .. } => 20,
        ToolCall::ProposeChange(Proposal::Trial { .. }) => 21,
        ToolCall::ProposeChange(Proposal::Team { .. }) => 29,
        ToolCall::ProposeChange(Proposal::Correction { .. }) => 30,
        ToolCall::SetUpProject { .. } => 22,
        ToolCall::InitializeProject {} => 37,
        ToolCall::ListIntegrations {} => 23,
        ToolCall::LinkProject { .. } => 24,
        ToolCall::Deploy { .. } => 25,
        ToolCall::ReadNote { .. } => 26,
        ToolCall::SearchNotes { .. } => 27,
        ToolCall::SearchLog { .. } => 28,
        ToolCall::RecordEvidence { .. } => 32,
        ToolCall::StartTask { .. } => 33,
        ToolCall::Comment { .. } => 34,
        ToolCall::RequestAccess { .. } => 35,
        ToolCall::ReadSpec { .. } => 36,
        ToolCall::CreateWorker { .. } => 38,
        ToolCall::ListSecrets {} => 39,
        ToolCall::UpdateProjectSettings { .. } => 40,
        ToolCall::ListSpecDocs {} => 41,
        ToolCall::ReadSpecDoc { .. } => 42,
        ToolCall::WriteSpecDoc { .. } => 43,
        ToolCall::DeleteSpecDoc { .. } => 44,
        ToolCall::UpsertSpec { .. } => 45,
        ToolCall::DeleteSpec { .. } => 46,
        ToolCall::ReorderSpecs { .. } => 47,
        ToolCall::ListCodebases {} => 48,
        ToolCall::AddCodebase { .. } => 49,
        ToolCall::ListEnvironments {} => 50,
        ToolCall::UpsertEnvironment { .. } => 51,
        ToolCall::AddEvidence { .. } => 52,
        ToolCall::UpsertHomebox { .. } => 53,
        ToolCall::ClassifyBatch { .. } => 54,
        ToolCall::ReadFile { .. } => 55,
        ToolCall::SearchTasks { .. } => 56,
        ToolCall::ReadTask { .. } => 58,
        ToolCall::CancelTask { .. } => 57,
        ToolCall::ScratchWrite { .. } => 59,
        ToolCall::ScratchUpdate { .. } => 60,
        ToolCall::ScratchPrune { .. } => 61,
        ToolCall::Promote { .. } => 62,
        ToolCall::SetTaskSize { .. } => 63,
        ToolCall::ReadTranscript { .. } => 64,
        ToolCall::ReassignTask { .. } => 65,
        ToolCall::ReadMergeRequest { .. } => 66,
    }
}

#[test]
fn every_tool_variant_has_a_rule() {
    let (state, f) = fern(AskMeAbout::HighRiskOnly);
    let calls = every_tool(&f);
    let mut seen: Vec<usize> = calls.iter().map(|(c, _)| variant_index(c)).collect();
    seen.sort_unstable();
    assert_eq!(
        seen,
        (0..67).collect::<Vec<_>>(),
        "a case per variant and kind of proposal"
    );
    for (call, expected) in calls {
        let r = ruling(&state, &tool(f.backend, call.clone()));
        assert_eq!(rule_of(&r).as_deref(), Some(expected), "{call:?}");
    }
}

#[test]
fn a_ruling_is_held_exactly_when_the_level_holds_its_risk() {
    for level in LEVELS {
        let (state, f) = fern(level);
        for (call, _) in every_tool(&f) {
            let r = ruling(&state, &tool(f.backend, call.clone()));
            let c = r.classification();
            let expected = level.holds(c.risk)
                || matches!(c.kind, ActionKind::TeamChange | ActionKind::PathAccess);
            assert_eq!(r.is_held(), expected, "{level:?} {call:?} {c:?}");
            assert_eq!(r.is_held(), holds(level, c));
        }
    }
}

#[test]
fn the_team_after_the_first_is_held_at_every_level() {
    for level in LEVELS {
        let (state, f) = fern(level);
        let again = ToolCall::FormTeam {
            leads: vec![lead(Money::from_dollars(1))],
        };
        assert!(ruling(&state, &tool(f.ceo, again)).is_held(), "{level:?}");
        let propose = ToolCall::ProposeChange(Proposal::Team {
            changes: vec![TeamChange::Retire { agent: f.research }],
            telemetry: "t".into(),
            team_toml: String::new(),
            signals: Vec::new(),
        });
        assert!(ruling(&state, &tool(f.ceo, propose)).is_held(), "{level:?}");
    }
}

#[test]
fn a_request_for_a_path_is_held_at_every_level() {
    for level in LEVELS {
        let (state, f) = fern(level);
        let ask = ToolCall::RequestAccess {
            path: "/srv/photos".into(),
            access: x100_core::access::Access::Read,
            reason: "r".into(),
            found: None,
        };
        let r = ruling(&state, &tool(f.backend, ask));
        assert!(r.is_held(), "{level:?}");
        assert_eq!(r.classification().kind, ActionKind::PathAccess);
    }
}

#[test]
fn the_first_team_is_not_held_until_every_decision() {
    for level in LEVELS {
        let (state, ceo) = bare(level);
        let first = ToolCall::FormTeam {
            leads: vec![lead(Money::from_dollars(5))],
        };
        let r = ruling(&state, &tool(ceo, first));
        assert_eq!(rule_of(&r).as_deref(), Some("tool.form_team.first"));
        assert_eq!(r.is_held(), level == AskMeAbout::EveryDecision, "{level:?}");
    }
}

#[test]
fn schedules_budgets_and_efforts_read_the_state() {
    let (state, f) = fern(AskMeAbout::MediumAndUp);
    let at = |s| {
        tool(
            f.ceo,
            ToolCall::Schedule {
                when: s,
                does: JobRequest::Wake {
                    agent: f.backend,
                    note: "n".into(),
                },
            },
        )
    };
    let every = |mins: u64| Schedule::Every {
        first: Timestamp::from_millis(1),
        every: Interval::new(std::time::Duration::from_secs(mins * 60)).expect("not zero"),
    };
    assert_eq!(
        rule_of(&ruling(&state, &at(every(60)))).as_deref(),
        Some("tool.schedule.repeating")
    );
    assert_eq!(
        rule_of(&ruling(&state, &at(every(5)))).as_deref(),
        Some("tool.schedule.repeating_fast")
    );
    assert!(
        ruling(&state, &at(every(60))).is_held(),
        "Medium is held at Medium and up"
    );

    // Budgets: raising a lead's is spend, lowering it is not, and passing the project's is High.
    let budget = |b| {
        tool(
            f.ceo,
            ToolCall::SetBudget {
                lead: f.tech,
                budget: b,
            },
        )
    };
    let now = state
        .project()
        .and_then(|p| p.team.lead_budgets().find(|(a, _)| *a == f.tech))
        .map(|(_, b)| b)
        .expect("tech is a lead");
    let up = Money::from_micros(now.micros() + 1);
    let r = ruling(&state, &budget(up));
    assert!(matches!(
        rule_of(&r).as_deref(),
        Some("tool.set_budget.raised" | "tool.set_budget.over_project")
    ));
    assert!(r.is_held());
    let r = ruling(&state, &budget(Money::from_dollars(100_000)));
    assert_eq!(rule_of(&r).as_deref(), Some("tool.set_budget.over_project"));
    assert_eq!(r.classification().risk, Risk::High);
    assert_eq!(
        rule_of(&ruling(&state, &budget(now))).as_deref(),
        Some("tool.set_budget.not_raised")
    );

    // Effort: a range above the agent's is spend; the same range is not.
    let narrow = EffortRange::new(Effort::Low, Effort::Medium).expect("a range");
    let effort = |r| {
        tool(
            f.ceo,
            ToolCall::SetEffort {
                agent: f.tech,
                range: r,
            },
        )
    };
    assert_eq!(
        rule_of(&ruling(&state, &effort(narrow))).as_deref(),
        Some("tool.set_effort.not_raised")
    );
    let current = state
        .project()
        .and_then(|p| p.team.effort(f.tech))
        .expect("a range");
    let r = ruling(&state, &effort(current));
    assert_eq!(rule_of(&r).as_deref(), Some("tool.set_effort.not_raised"));
}

#[test]
fn delegating_at_max_effort_is_spend() {
    let (state, f) = fern(AskMeAbout::MediumAndUp);
    let delegate = |effort| {
        tool(
            f.ceo,
            ToolCall::Delegate {
                to: Delegatee::Child(f.backend),
                task: Delegated::New {
                    title: "t".into(),
                    ask: "a".into(),
                    attachments: vec![],
                    parent: None,
                    spec_links: vec![],
                    spec_ids: vec![],
                    codebases: vec![],
                },
                effort,
                priority: Default::default(),
                models: vec![],
                size: None,
                fresh: false,
            },
        )
    };
    assert!(ruling(&state, &delegate(Effort::Max)).is_held());
    assert!(!ruling(&state, &delegate(Effort::High)).is_held());
    let worker = tool(
        f.ceo,
        ToolCall::Delegate {
            to: Delegatee::NewWorker {
                role: "r".into(),
                charter: "c".into(),
                effort: Some(EffortRange::FULL),
                manager: false,
                max_concurrency: None,
            },
            task: Delegated::New {
                title: "t".into(),
                ask: "a".into(),
                attachments: vec![],
                parent: None,
                spec_links: vec![],
                spec_ids: vec![],
                codebases: vec![],
            },
            effort: Effort::Low,
            priority: Default::default(),
            models: vec![],
            size: None,
            fresh: false,
        },
    );
    assert_eq!(
        rule_of(&ruling(&state, &worker)).as_deref(),
        Some("tool.delegate.max_effort")
    );
}

#[test]
fn a_started_process_is_read_as_a_command() {
    let (state, f) = fern(AskMeAbout::HighRiskOnly);
    let start = |command: &str, port: Option<u16>| {
        tool(
            f.backend,
            ToolCall::StartProcess {
                name: ProcessName("p".into()),
                command: command.into(),
                port,
            },
        )
    };
    assert_eq!(
        rule_of(&ruling(&state, &start("npm run dev", None))).as_deref(),
        Some("tool.start_process")
    );
    for port in [None, Some(3000)] {
        let r = ruling(&state, &start("sudo npm run dev", port));
        assert_eq!(rule_of(&r).as_deref(), Some("command.sudo"));
        assert!(r.is_held());
    }
}

/// Opening a served port on the builder's machine is low risk by rule, since it is on the
/// loopback and nothing beyond the machine reaches it, and it waits like any other action at
/// "Every decision".
#[test]
fn a_port_opened_on_the_builders_machine_is_low_risk_and_waits_only_for_every_decision() {
    for level in LEVELS {
        let (state, f) = fern(level);
        let call = tool(
            f.backend,
            ToolCall::StartProcess {
                name: ProcessName("web".into()),
                command: "npm run dev".into(),
                port: Some(5173),
            },
        );
        let r = ruling(&state, &call);
        assert_eq!(rule_of(&r).as_deref(), Some("tool.start_process.exposed"));
        assert_eq!(r.classification().risk, x100_core::action::Risk::Low);
        assert_eq!(r.is_held(), level == AskMeAbout::EveryDecision, "{level:?}");
    }
}

#[test]
fn a_landing_and_the_builders_close_are_rated_apart_and_held_alike() {
    // The brief is the builder's task for the CEO, closed by its report. The landing page was
    // delegated between agents, and lands on main when accepted. Every landing is on main, so
    // the level holds both alike, whatever each is rated.
    for level in LEVELS {
        let (state, f) = fern(level);
        let main = ruling(&state, &merge(f.ceo, f.brief));
        let branch = ruling(&state, &merge(f.tech, f.landing));
        assert_eq!(rule_of(&main).as_deref(), Some("merge.main"));
        assert_eq!(rule_of(&branch).as_deref(), Some("merge.branch"));
        assert_eq!(main.classification().kind, ActionKind::Merge);
        assert_eq!(
            main.is_held(),
            matches!(level, AskMeAbout::MediumAndUp | AskMeAbout::EveryDecision)
        );
        assert_eq!(branch.is_held(), main.is_held());
    }
    let (state, f) = fern(AskMeAbout::MediumAndUp);
    let unknown = ruling(
        &state,
        &merge(f.ceo, x100_core::id::TaskId::from_u128(999_999)),
    );
    assert_eq!(rule_of(&unknown).as_deref(), Some("merge.main"));
}

/// R7: which merges wait for the builder, for each value of the project's setting and each kind
/// of merge, with the answers written out. Unset, the setting follows "Ask me about" as merges did
/// before R7; set, it alone decides, whatever the level.
#[test]
fn the_review_setting_says_which_merges_wait() {
    use x100_core::party::Party;
    use x100_core::review::MergeReview;
    // (setting, level, every landing held). Every accepted task lands on main, so whoever
    // accepted it, a lead or the chief, the setting holds it or not alike.
    let table: [(Option<MergeReview>, AskMeAbout, bool); 10] = [
        (None, AskMeAbout::Nothing, false),
        (None, AskMeAbout::HighRiskOnly, false),
        (None, AskMeAbout::MediumAndUp, true),
        (None, AskMeAbout::EveryDecision, true),
        (Some(MergeReview::None), AskMeAbout::EveryDecision, false),
        (Some(MergeReview::None), AskMeAbout::MediumAndUp, false),
        (Some(MergeReview::Main), AskMeAbout::Nothing, true),
        (Some(MergeReview::Main), AskMeAbout::EveryDecision, true),
        (Some(MergeReview::All), AskMeAbout::Nothing, true),
        (Some(MergeReview::All), AskMeAbout::MediumAndUp, true),
    ];
    for (setting, level, held_all) in table {
        let (mut state, f) = fern(level);
        push(
            &mut state,
            x100_core::party::Actor::Builder,
            x100_core::event::ProjectEvent::SettingChanged(
                x100_core::project::SettingChange::MergeReview(setting),
            ),
        );
        let delegator = |t| state.task(t).unwrap().state.assignment().unwrap().delegator;
        assert_eq!(
            delegator(f.landing),
            Party::Agent(f.tech),
            "a worker's task"
        );
        assert_eq!(delegator(f.site), Party::Agent(f.ceo), "a lead's task");
        assert_eq!(delegator(f.brief), Party::Builder, "the builder's task");
        let held = |agent, task| ruling(&state, &merge(agent, task)).is_held();
        for (agent, task, whose) in [
            (f.tech, f.landing, "worker"),
            (f.ceo, f.site, "lead"),
            (f.ceo, f.brief, "chief"),
        ] {
            assert_eq!(
                held(agent, task),
                held_all,
                "{setting:?} at {level:?}: {whose}"
            );
        }
    }
}

#[test]
fn egress_is_ruled_by_host_and_method() {
    let (state, f) = fern(AskMeAbout::HighRiskOnly);
    let cases = [
        ("registry.npmjs.org", "GET", "egress.registry.read", false),
        ("registry.npmjs.org", "POST", "egress.registry.write", false),
        ("registry.npmjs.org", "PUT", "egress.registry.publish", true),
        ("crates.io:443", "put", "egress.registry.publish", true),
        ("github.com", "GET", "egress.forge.read", false),
        ("api.github.com", "POST", "egress.forge.write", false),
        ("api.github.com", "DELETE", "egress.forge.delete", true),
        ("hooks.slack.com", "POST", "egress.messaging.write", true),
        ("api.sendgrid.com", "POST", "egress.messaging.write", true),
        ("api.vercel.com", "POST", "egress.deploy.write", true),
        ("api.vercel.com", "GET", "egress.deploy.read", false),
        ("api.stripe.com", "POST", "egress.payment.write", true),
        ("api.stripe.com", "GET", "egress.payment.read", false),
        ("oauth2.googleapis.com", "POST", "egress.auth.write", true),
        // A host that only ends the same way is not that host.
        ("notgithub.com", "GET", "", false),
    ];
    for (host, method, rule_id, held) in cases {
        let a = egress(f.backend, host, method);
        if rule_id.is_empty() {
            assert!(asks(&state, &a), "{host}");
            continue;
        }
        let r = ruling(&state, &a);
        assert_eq!(rule_of(&r).as_deref(), Some(rule_id), "{method} {host}");
        assert_eq!(r.is_held(), held, "{method} {host}");
    }
}

/// PRD-75: git over HTTPS is told from its path and, for the discovery, the service in its query.
/// A fetch is a read on any host and a push is high risk on any host, held at "High risk only";
/// a code host's other writes keep their own rows. Every ruling names the method and the path,
/// and nothing of the query.
#[test]
fn a_git_fetch_is_a_read_and_a_push_to_any_remote_is_held() {
    let (state, f) = fern(AskMeAbout::HighRiskOnly);
    let cases = [
        (
            "github.com",
            "POST",
            "/o/r.git/git-upload-pack",
            "egress.git.fetch",
            false,
            "POST /o/r.git/git-upload-pack to github.com",
        ),
        (
            "github.com",
            "GET",
            "/o/r.git/info/refs?service=git-upload-pack",
            "egress.git.fetch",
            false,
            "GET /o/r.git/info/refs to github.com",
        ),
        (
            "git.example.org",
            "GET",
            "/o/r.git/info/refs?service=git-receive-pack&access_token=s3cret",
            "egress.git.push",
            true,
            "GET /o/r.git/info/refs to git.example.org",
        ),
        (
            "github.com",
            "POST",
            "/o/r.git/git-receive-pack",
            "egress.git.push",
            true,
            "POST /o/r.git/git-receive-pack to github.com",
        ),
        (
            "gitlab.example.com",
            "POST",
            "/group/r.git/git-receive-pack",
            "egress.git.push",
            true,
            "POST /group/r.git/git-receive-pack to gitlab.example.com",
        ),
        (
            "api.github.com",
            "POST",
            "/repos/o/r/issues?per_page=1",
            "egress.forge.write",
            false,
            "POST /repos/o/r/issues to api.github.com",
        ),
        (
            "api.github.com",
            "PATCH",
            "/repos/o/r",
            "egress.forge.write",
            false,
            "PATCH /repos/o/r to api.github.com",
        ),
        (
            "api.github.com",
            "DELETE",
            "/repos/o/r",
            "egress.forge.delete",
            true,
            "DELETE /repos/o/r to api.github.com",
        ),
    ];
    for (host, method, target, rule_id, held, line) in cases {
        let a = egress_at(f.backend, host, method, target);
        let r = ruling(&state, &a);
        assert_eq!(
            rule_of(&r).as_deref(),
            Some(rule_id),
            "{method} {host}{target}"
        );
        assert_eq!(r.is_held(), held, "{method} {host}{target}");
        let why = &r.classification().why;
        assert!(why.contains(line), "{why}");
        assert!(!why.contains('?') && !why.contains("s3cret"), "{why}");
        if rule_id == "egress.git.push" {
            assert_eq!(r.classification().risk, Risk::High);
        }
    }
}

/// A push however its path is spelled for a server that normalises it, or sent to any path with
/// git's push content type, is held at High; a path that does not decode is held too; a code
/// host's plain API POST is still Medium, and git's fetch content type alone does not lower it.
#[test]
fn a_push_however_spelled_is_held_at_high() {
    let (state, f) = fern(AskMeAbout::HighRiskOnly);
    let push = Some("application/x-git-receive-pack-request");
    let fetch = Some("application/x-git-upload-pack-request");
    let cases = [
        ("/o/r.git/git%2Dreceive-pack", None, "egress.git.push", true),
        ("/o/r.git/git-receive-pack/", None, "egress.git.push", true),
        ("/o/r.git//git-receive-pack", None, "egress.git.push", true),
        (
            "/o/r.git/git-receive-pack;v=2",
            None,
            "egress.git.push",
            true,
        ),
        ("/repos/o/r/issues", push, "egress.git.push", true),
        ("/o/r.git/git-upload-pack", push, "egress.git.push", true),
        (
            "/o/r.git/git%ZZreceive-pack",
            None,
            "egress.path.unclear",
            true,
        ),
        ("/repos/o/r/issues", None, "egress.forge.write", false),
        ("/repos/o/r/issues", fetch, "egress.forge.write", false),
        ("/o/r.git/git-upload-pack", fetch, "egress.git.fetch", false),
    ];
    for (target, content_type, rule_id, held) in cases {
        let a = egress_with(f.backend, "github.com", "POST", target, content_type);
        let r = ruling(&state, &a);
        assert_eq!(
            rule_of(&r).as_deref(),
            Some(rule_id),
            "{target} {content_type:?}"
        );
        assert_eq!(r.is_held(), held, "{target} {content_type:?}");
        if held {
            assert_eq!(r.classification().risk, Risk::High, "{target}");
        }
        // The line shows the path as sent, and nothing of the headers.
        let why = &r.classification().why;
        assert!(
            why.contains(&format!("POST {target} to github.com")),
            "{why}"
        );
        assert!(!why.contains("application/"), "{why}");
    }
}

/// What x100 settled itself, the driver's own provider and a host the proxy refuses, is recorded
/// as allowed at every level, under a row of the table, and never asks the classifier.
#[test]
fn egress_x100_settled_is_recorded_under_its_own_rows() {
    for (how, id) in [
        (x100_gate::Settled::Provider, "egress.own_provider"),
        (
            x100_gate::Settled::RefusedByProxy,
            "egress.refused_by_proxy",
        ),
        (x100_gate::Settled::LabRead, "egress.lab.read"),
        (x100_gate::Settled::LabWrite, "egress.lab.write"),
    ] {
        let r = x100_gate::settled(how, "API.Example.com:443", "post", "");
        assert!(!r.is_held());
        assert_eq!(rule_of(&r).as_deref(), Some(id));
        assert!(r.classification().why.contains("POST api.example.com"));
        assert!(rule::ALL.iter().any(|row| row.id == id));
    }
}

/// A lab driver's request is settled by its method alone: it may read, and never write.
#[test]
fn a_lab_drivers_request_reads_or_is_a_refused_write() {
    for m in ["GET", "head", "OPTIONS"] {
        assert_eq!(
            x100_gate::Settled::lab(m, None),
            x100_gate::Settled::LabRead,
            "{m}"
        );
    }
    for m in ["POST", "put", "PATCH", "DELETE", "PROPFIND"] {
        assert_eq!(
            x100_gate::Settled::lab(m, None),
            x100_gate::Settled::LabWrite,
            "{m}"
        );
    }
}

/// A proposed team change is held with what it changes and the telemetry behind it.
#[test]
fn a_team_change_shows_its_changes_and_its_telemetry() {
    let (state, f) = fern(AskMeAbout::Nothing);
    let call = ToolCall::ProposeChange(Proposal::Team {
        changes: vec![
            TeamChange::AddLead(lead(Money::from_dollars(1))),
            TeamChange::Retire { agent: f.research },
        ],
        telemetry: "Research was idle for 9 of the last 10 tasks (events 40 to 90).".into(),
        team_toml: String::new(),
        signals: Vec::new(),
    });
    let action = tool(f.ceo, call);
    let r = ruling(&state, &action);
    assert!(r.is_held(), "held even at Nothing");
    let held = x100_core::fold::ActionRecord {
        action,
        state: x100_core::action::ActionState::Held,
        proposed: Timestamp::from_millis(0),
        classification: Some(r.classification().clone()),
        decided: None,
        error: None,
    };
    let shown = x100_gate::Shown::of(&state, &held).expect("shown");
    assert!(shown.what.contains("add a lead"), "{}", shown.what);
    assert!(shown.what.contains("retire"), "{}", shown.what);
    assert!(
        shown
            .what
            .contains("Research was idle for 9 of the last 10 tasks"),
        "{}",
        shown.what
    );
}

#[test]
fn a_new_host_goes_to_the_classifier_and_a_host_the_builder_approved_does_not() {
    let (mut state, f) = fern(AskMeAbout::HighRiskOnly);
    let new = egress(f.backend, "api.acme.example", "POST");
    assert!(asks(&state, &new));
    assert!(asks(&state, &egress(f.backend, "api.acme.example", "GET")));

    // A request the classifier let through does not make the host familiar...
    let first = egress(f.backend, "api.acme.example", "GET");
    decide(&mut state, &first, Decision::Denied);
    assert!(
        asks(&state, &new),
        "a denied request makes nothing familiar"
    );

    // ...a request the builder approved does.
    let approved = egress(f.backend, "API.acme.example.", "POST");
    decide(&mut state, &approved, Decision::Approved);
    let r = ruling(&state, &new);
    assert_eq!(rule_of(&r).as_deref(), Some("egress.seen_host.write"));
    assert!(!r.is_held(), "Medium is not held at High risk only");
    let r = ruling(&state, &egress(f.backend, "api.acme.example", "GET"));
    assert_eq!(rule_of(&r).as_deref(), Some("egress.seen_host.read"));
}

#[test]
fn the_rule_table_has_unique_ids_and_every_ruling_names_one() {
    let mut ids: Vec<_> = rule::ALL.iter().map(|r| r.id).collect();
    let n = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), n, "ids are unique");
    let (state, f) = fern(AskMeAbout::HighRiskOnly);
    for (call, _) in every_tool(&f) {
        let r = ruling(&state, &tool(f.backend, call));
        assert!(
            rule::ALL
                .iter()
                .any(|row| Some(row.id) == rule_of(&r).as_deref())
        );
    }
}

/// Prints the table for the report: `cargo test -p x100-gate print_the_table -- --nocapture`.
#[test]
fn print_the_table() {
    for row in rule::ALL {
        println!("{row}\n    {}", row.why);
    }
}
