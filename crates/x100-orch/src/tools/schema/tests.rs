//! Every tool's schema accepts the arguments serde writes for its call and refuses wrong ones, for
//! a sample of every variant of every argument type. The samples come from a match on [`Tool`],
//! and [`Tool::of`] matches on [`ToolCall`], so a new tool cannot be added without a schema, a
//! description and a sample here.

use std::time::Duration;

use serde_json::{Value, json};
use x100_core::capacity::Priority;
use x100_core::comment::Target as CommentTarget;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::Seq;
use x100_core::evidence::{Step, Target};
use x100_core::file::ContentHash;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, CommentId, FileId, JobId, MessageId, TaskId};
use x100_core::job::{Interval, Schedule};
use x100_core::memory::{NoteName, SkillName, SkillRef, SkillScope};
use x100_core::money::{Money, Percent};
use x100_core::process::ProcessName;
use x100_core::scratchpad::ScratchId;
use x100_core::spec::{SpecKind, SpecPart, SpecStatus};
use x100_core::task::{Progress, Verdict};
use x100_core::task_search::{TaskFilter, TaskStatus};
use x100_core::team::{LeadSpec, TeamChange};
use x100_core::time::Timestamp;
use x100_core::tool::{
    AgentOutcome, Delegated, Delegatee, JobRequest, Proposal, Recipient, ToolCall,
};
use x100_core::trial::{Check, EvalItem, EvalSet, TrialChange};

use super::schema;
use crate::tools::Tool;

fn agent(n: u128) -> AgentId {
    AgentId::from_u128(n)
}

fn progress(done: Option<u8>) -> Progress {
    Progress {
        note: "Half done.".into(),
        done: done.map(|d| Percent::new(d).unwrap()),
    }
}

fn lead() -> LeadSpec {
    LeadSpec {
        role: "Tech".into(),
        charter: "Builds it.".into(),
        effort: EffortRange::new(Effort::Low, Effort::High).unwrap(),
        budget: Money::from_dollars(5),
    }
}

fn skill(scope: SkillScope) -> SkillRef {
    SkillRef {
        scope,
        name: SkillName("deploy".into()),
    }
}

/// Calls of `tool` that between them use every variant of every argument type it takes, and
/// both a set and a missing value of every optional argument.
fn samples(tool: Tool) -> Vec<ToolCall> {
    let task = TaskId::from_u128(7);
    match tool {
        Tool::Delegate => vec![
            ToolCall::Delegate {
                to: Delegatee::Child(agent(2)),
                task: Delegated::New {
                    title: "Build it".into(),
                    ask: "All of it.".into(),
                    attachments: vec![FileId::from_u128(3)],
                    parent: Some(task),
                    spec_links: vec![SpecPart {
                        spec: SpecKind::Prd,
                        section: Some("Auth".into()),
                        item: Some("PRD-1".into()),
                    }],
                    spec_ids: vec![x100_core::tool::SpecRef(
                        x100_core::id::SpecId::from_u128(11).to_string(),
                    )],
                    codebases: vec![x100_core::id::CodebaseId::from_u128(12)],
                },
                effort: Effort::Medium,
                priority: Default::default(),
                models: vec![
                    x100_core::harness::ModelChoice {
                        harness: Some(x100_core::id::HarnessId::from_u128(1)),
                        model: x100_core::harness::ModelName("gpt-6-luna".into()),
                        effort: Effort::High,
                    },
                    x100_core::harness::ModelChoice {
                        harness: None,
                        model: x100_core::harness::ModelName("claude-opus-5-5".into()),
                        effort: Effort::Medium,
                    },
                ],
                size: Some(x100_core::size::Size::new(4).unwrap()),
                fresh: false,
            },
            ToolCall::Delegate {
                to: Delegatee::NewWorker {
                    role: "Tester".into(),
                    charter: "Tests it.".into(),
                    effort: Some(EffortRange::FULL),
                    manager: true,
                    max_concurrency: Some(3),
                },
                task: Delegated::Raised(task),
                effort: Effort::Max,
                priority: Default::default(),
                models: vec![],
                size: None,
                fresh: false,
            },
            ToolCall::Delegate {
                to: Delegatee::NewWorker {
                    role: "Tester".into(),
                    charter: "Tests it.".into(),
                    effort: None,
                    manager: false,
                    max_concurrency: None,
                },
                task: Delegated::Raised(task),
                effort: Effort::Low,
                priority: Default::default(),
                models: vec![],
                size: None,
                fresh: false,
            },
            ToolCall::Delegate {
                to: Delegatee::Child(agent(2)),
                task: Delegated::Held(task),
                effort: Effort::Medium,
                priority: Default::default(),
                models: vec![],
                size: None,
                fresh: false,
            },
        ],
        Tool::Review => vec![
            ToolCall::Review {
                task,
                verdict: Verdict::Accept,
            },
            ToolCall::Review {
                task,
                verdict: Verdict::SendBack {
                    note: "Tests fail.".into(),
                    effort: Some(Effort::High),
                },
            },
            ToolCall::Review {
                task,
                verdict: Verdict::SendBack {
                    note: "Tests fail.".into(),
                    effort: None,
                },
            },
            ToolCall::Review {
                task,
                verdict: Verdict::Discard {
                    reason: "Strategy B outperformed Strategy A.".into(),
                },
            },
        ],
        Tool::Report => vec![
            ToolCall::Report {
                task,
                outcome: AgentOutcome::Completed,
                summary: "Done.".into(),
                no_evidence: None,
                evidence: vec![],
                coverage: Vec::new(),
            },
            ToolCall::Report {
                task,
                outcome: AgentOutcome::Completed,
                summary: "Done.".into(),
                no_evidence: None,
                evidence: vec![],
                coverage: vec![
                    x100_core::task::Covered {
                        requirement: "Japanese text converts.".into(),
                        spec: Some("PRD-3".into()),
                        met: true,
                        how: "Converted a file of my own.".into(),
                        evidence: vec![x100_core::id::EvidenceId::from_u128(7)],
                        ran: Some(x100_core::task::Ran {
                            command: "./convert ja.md".into(),
                            result: "exit 0, text intact".into(),
                        }),
                    },
                    x100_core::task::Covered {
                        requirement: "Tables kept.".into(),
                        spec: None,
                        met: false,
                        how: "Converted a PDF with a table.".into(),
                        evidence: vec![],
                        ran: None,
                    },
                ],
            },
            ToolCall::Report {
                task,
                outcome: AgentOutcome::Failed {
                    reason: "No access.".into(),
                },
                summary: "Stuck.".into(),
                no_evidence: Some("No browser here.".into()),
                evidence: vec![],
                coverage: Vec::new(),
            },
        ],
        Tool::Message => vec![
            ToolCall::Message {
                to: Recipient::Builder,
                body: "Hello.".into(),
                attachments: vec![],
                in_reply_to: Some(MessageId::from_u128(4)),
                question: None,
            },
            ToolCall::Message {
                to: Recipient::Builder,
                body: "Hello.".into(),
                attachments: vec![FileId::from_u128(3)],
                in_reply_to: None,
                question: None,
            },
        ],
        Tool::Wait => vec![
            ToolCall::Wait {
                deadline: Some(Timestamp::from_millis(1_794_387_600_000)),
                task,
                progress: progress(Some(40)),
            },
            ToolCall::Wait {
                deadline: None,
                task,
                progress: progress(None),
            },
        ],
        Tool::Schedule => vec![
            ToolCall::Schedule {
                when: Schedule::Once {
                    at: Timestamp::from_millis(1),
                },
                does: JobRequest::Wake {
                    agent: agent(2),
                    note: "Look again.".into(),
                },
            },
            ToolCall::Schedule {
                when: Schedule::Every {
                    first: Timestamp::from_millis(1),
                    every: Interval::new(Duration::from_millis(3_600_500)).unwrap(),
                },
                does: JobRequest::Delegate {
                    to: agent(2),
                    title: "Smoke tests".into(),
                    ask: "Run them.".into(),
                    effort: Effort::Low,
                },
            },
        ],
        Tool::CancelJob => vec![ToolCall::CancelJob {
            job: JobId::from_u128(5),
        }],
        Tool::SearchTasks => vec![
            ToolCall::SearchTasks {
                filter: TaskFilter {
                    query: Some("roadmap".into()),
                    status: vec![TaskStatus::Open, TaskStatus::InProgress],
                    assignee: vec!["Tech".into(), agent(2).to_string()],
                    parent: Some("T-001".into()),
                    under: Some("T-002".into()),
                    spec: Some("PRD-105".into()),
                    priority: vec![Priority::Urgent, Priority::Normal],
                    size: vec![x100_core::size::Size::new(2).unwrap()],
                    level: vec![x100_core::task::Level::Story],
                    opened_after: Some(Timestamp::from_millis(1_000)),
                    opened_before: Some(Timestamp::from_millis(9_000)),
                    limit: Some(5),
                },
            },
            ToolCall::SearchTasks {
                filter: TaskFilter::default(),
            },
        ],
        Tool::ReadTask => vec![ToolCall::ReadTask {
            task: "T-004".into(),
        }],
        Tool::ReadMergeRequest => vec![
            ToolCall::ReadMergeRequest {
                task,
                page: None,
                file: None,
            },
            ToolCall::ReadMergeRequest {
                task,
                page: Some(2),
                file: Some("src/lib.rs".into()),
            },
        ],
        Tool::SetTaskSize => vec![ToolCall::SetTaskSize {
            task,
            size: x100_core::size::Size::new(5).unwrap(),
            why: "Unknowns turned up.".into(),
        }],
        Tool::CancelTask => vec![ToolCall::CancelTask {
            task,
            reason: "Superseded".into(),
        }],
        Tool::ReassignTask => vec![ToolCall::ReassignTask {
            task,
            to: x100_core::id::AgentId::from_u128(2),
        }],
        Tool::RaiseTask => vec![
            ToolCall::RaiseTask {
                title: "Dark mode".into(),
                ask: "Add it.".into(),
                part: Some("Site".into()),
                attachments: vec![],
                parent: Some(task),
                serves: None,
                spec_links: vec![],
                spec_ids: vec![],
                codebases: vec![],
                size: Some(x100_core::size::Size::new(1).unwrap()),
            },
            ToolCall::RaiseTask {
                title: "Dark mode".into(),
                ask: "Add it.".into(),
                part: None,
                attachments: vec![FileId::from_u128(3)],
                parent: None,
                serves: Some(SpecPart {
                    spec: SpecKind::Prd,
                    section: Some("Themes".into()),
                    item: Some("PRD-2".into()),
                }),
                spec_links: vec![SpecPart {
                    spec: SpecKind::Add,
                    section: Some("Styling".into()),
                    item: None,
                }],
                spec_ids: vec![x100_core::tool::SpecRef(
                    x100_core::id::SpecId::from_u128(11).to_string(),
                )],
                codebases: vec![x100_core::id::CodebaseId::from_u128(12)],
                size: None,
            },
            ToolCall::RaiseTask {
                title: "Dark mode".into(),
                ask: "Add it.".into(),
                part: None,
                attachments: vec![],
                parent: None,
                serves: Some(SpecPart {
                    spec: SpecKind::Add,
                    section: None,
                    item: None,
                }),
                spec_links: vec![],
                spec_ids: vec![],
                codebases: vec![],
                size: None,
            },
        ],
        Tool::StartTask => vec![ToolCall::StartTask { task }],
        Tool::Comment => vec![
            ToolCall::Comment {
                on: CommentTarget::Task(task),
                body: "Why two steps?".into(),
                in_reply_to: None,
                mentions: vec![],
                evidence: vec![],
                request_review: false,
                no_evidence: None,
                stop: false,
            },
            ToolCall::Comment {
                on: CommentTarget::File(FileId::from_u128(3)),
                body: "One now.".into(),
                in_reply_to: Some(CommentId::from_u128(1)),
                mentions: vec![agent(2)],
                evidence: vec![],
                request_review: false,
                no_evidence: None,
                stop: false,
            },
            ToolCall::Comment {
                on: CommentTarget::SpecItem {
                    spec: SpecKind::Prd,
                    item: "PRD-1".into(),
                },
                body: "Updated the PRD item.".into(),
                in_reply_to: Some(CommentId::from_u128(2)),
                mentions: vec![],
                evidence: vec![],
                request_review: false,
                no_evidence: None,
                stop: false,
            },
            ToolCall::Comment {
                on: CommentTarget::Spec(x100_core::id::SpecId::from_u128(11)),
                body: "Clarified acceptance criteria.".into(),
                in_reply_to: None,
                mentions: vec![agent(2)],
                evidence: vec![],
                request_review: false,
                no_evidence: None,
                stop: false,
            },
            ToolCall::Comment {
                on: CommentTarget::Task(task),
                body: "Ready for review with test evidence.".into(),
                in_reply_to: None,
                mentions: vec![],
                evidence: vec![x100_core::evidence::EvidenceDraft {
                    kind: x100_core::evidence::EvidenceKind::Metric {
                        name: "tests_passed".into(),
                        value: "12".into(),
                        unit: None,
                    },
                    summary: "All tests pass".into(),
                    file: None,
                    captured_on: None,
                }],
                request_review: true,
                no_evidence: None,
                stop: false,
            },
        ],
        Tool::UpdateTask => vec![
            ToolCall::UpdateTask {
                task,
                progress: progress(Some(60)),
                effort: Some(Effort::High),
                spec_links: Some(vec![SpecPart {
                    spec: SpecKind::Brd,
                    section: Some("Goals".into()),
                    item: Some("BRD-1".into()),
                }]),
                spec_ids: Some(vec![x100_core::tool::SpecRef(
                    x100_core::id::SpecId::from_u128(11).to_string(),
                )]),
            },
            ToolCall::UpdateTask {
                task,
                progress: progress(None),
                effort: None,
                spec_links: None,
                spec_ids: None,
            },
        ],
        Tool::ReadSpec => [SpecKind::Brd, SpecKind::Prd, SpecKind::Add]
            .into_iter()
            .map(|spec| ToolCall::ReadSpec { spec })
            .collect(),
        Tool::WriteSpec => [SpecKind::Brd, SpecKind::Prd, SpecKind::Add]
            .into_iter()
            .zip([SpecStatus::Draft, SpecStatus::Approved, SpecStatus::Draft])
            .map(|(spec, status)| ToolCall::WriteSpec {
                spec,
                status,
                body: "# Spec".into(),
            })
            .collect(),
        Tool::ReadFile => vec![ToolCall::ReadFile {
            file: FileId::from_u128(3),
        }],
        Tool::AddFile => vec![ToolCall::AddFile {
            name: "logo.png".into(),
            media_type: "image/png".into(),
            size: 2048,
            hash: ContentHash("ab12".into()),
        }],
        Tool::SetPreview => vec![ToolCall::SetPreview {
            url: "http://127.0.0.1:5173".into(),
        }],
        Tool::InitializeProject => vec![ToolCall::InitializeProject {}],
        Tool::SetUpProject => vec![
            ToolCall::SetUpProject {
                name: "Todo app".into(),
                intent: "A todo list in one page.".into(),
                brief: Some("One index.html with a list that survives a reload.".into()),
            },
            ToolCall::SetUpProject {
                name: "Todo".into(),
                intent: "A todo list in one page.".into(),
                brief: None,
            },
        ],
        Tool::ListIntegrations => vec![ToolCall::ListIntegrations {}],
        Tool::LinkProject => vec![
            ToolCall::LinkProject {
                homebox_project: "foobar".into(),
                environment: None,
            },
            ToolCall::LinkProject {
                homebox_project: "builder/foobar".into(),
                environment: Some("dev".into()),
            },
        ],
        Tool::UpsertHomebox => vec![
            ToolCall::UpsertHomebox { environment: None },
            ToolCall::UpsertHomebox {
                environment: Some("production".into()),
            },
        ],
        Tool::Deploy => vec![
            ToolCall::Deploy { environment: None },
            ToolCall::Deploy {
                environment: Some("production".into()),
            },
        ],
        Tool::RequestAccess => vec![
            ToolCall::RequestAccess {
                path: "~/data/photos".into(),
                access: x100_core::access::Access::ReadWrite,
                reason: "The builder asked for these photos to be resized.".into(),
                found: None,
            },
            ToolCall::RequestAccess {
                path: "/opt/toolchain".into(),
                access: x100_core::access::Access::Read,
                reason: "The build needs its compiler.".into(),
                found: None,
            },
        ],
        Tool::CreateWorker => vec![
            ToolCall::CreateWorker {
                role: "Optimizer".into(),
                charter: "Runs competing optimization strategies.".into(),
                manager: false,
                effort: None,
                budget: None,
                max_concurrency: Some(4),
            },
            ToolCall::CreateWorker {
                role: "Platform".into(),
                charter: "Manages platform work.".into(),
                manager: true,
                effort: Some(EffortRange::FULL),
                budget: Some(Money::from_dollars(10)),
                max_concurrency: None,
            },
        ],
        Tool::ListSecrets => vec![ToolCall::ListSecrets {}],
        Tool::UpdateProjectSettings => vec![
            ToolCall::UpdateProjectSettings {
                name: Some("Renamed".into()),
                intent: Some("Updated intent.".into()),
                preview: Some("http://127.0.0.1:3000".into()),
                remote_repo: None,
            },
            ToolCall::UpdateProjectSettings {
                name: None,
                intent: None,
                preview: Some("http://127.0.0.1:4000".into()),
                remote_repo: Some(true),
            },
        ],
        Tool::ListSpecDocs => vec![ToolCall::ListSpecDocs {}],
        Tool::ReadSpecDoc => vec![ToolCall::ReadSpecDoc {
            doc: x100_core::id::SpecDocId::from_u128(1),
        }],
        Tool::WriteSpecDoc => vec![
            ToolCall::WriteSpecDoc {
                id: None,
                title: "Product Requirements".into(),
                description: "Core waitlist flow.".into(),
                status: SpecStatus::Draft,
            },
            ToolCall::WriteSpecDoc {
                id: Some(x100_core::id::SpecDocId::from_u128(1)),
                title: "Product Requirements".into(),
                description: String::new(),
                status: SpecStatus::Approved,
            },
        ],
        Tool::DeleteSpecDoc => vec![ToolCall::DeleteSpecDoc {
            doc: x100_core::id::SpecDocId::from_u128(1),
        }],
        Tool::UpsertSpec => vec![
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
            ToolCall::UpsertSpec {
                id: Some(x100_core::id::SpecId::from_u128(1)),
                doc: x100_core::id::SpecDocId::from_u128(1),
                code: None,
                title: "Waitlist signup".into(),
                body: "Collect email address.".into(),
                category: "Onboarding".into(),
                subcategory: None,
                order: None,
                status: SpecStatus::Approved,
            },
        ],
        Tool::DeleteSpec => vec![ToolCall::DeleteSpec {
            spec: x100_core::id::SpecId::from_u128(1),
        }],
        Tool::ReorderSpecs => vec![ToolCall::ReorderSpecs {
            doc: x100_core::id::SpecDocId::from_u128(1),
            order: vec![
                x100_core::id::SpecId::from_u128(1),
                x100_core::id::SpecId::from_u128(2),
            ],
        }],
        Tool::ListCodebases => vec![ToolCall::ListCodebases {}],
        Tool::AddCodebase => vec![
            ToolCall::AddCodebase {
                name: "backend".into(),
                path: "/tmp/backend".into(),
                default_branch: Some("main".into()),
                repository: Some("org/backend".into()),
            },
            ToolCall::AddCodebase {
                name: "web".into(),
                path: "/tmp/web".into(),
                default_branch: None,
                repository: None,
            },
        ],
        Tool::ListEnvironments => vec![ToolCall::ListEnvironments {}],
        Tool::UpsertEnvironment => vec![
            ToolCall::UpsertEnvironment {
                id: None,
                name: "local".into(),
                kind: x100_core::environment::EnvironmentKind::Local {
                    machine: Some(x100_core::id::MachineId::from_u128(1)),
                    workdir: Some("/tmp/project".into()),
                },
                purpose: x100_core::environment::EnvironmentPurpose::Compute,
                url: None,
                status: x100_core::environment::EnvironmentStatus::Active,
            },
            ToolCall::UpsertEnvironment {
                id: Some(x100_core::id::EnvironmentId::from_u128(1)),
                name: "production".into(),
                kind: x100_core::environment::EnvironmentKind::Homebox {
                    instance: "https://homebox.example".into(),
                    project_id: "proj_1".into(),
                    project_name: "fernleaf".into(),
                    environment: "production".into(),
                },
                purpose: x100_core::environment::EnvironmentPurpose::Production,
                url: Some("https://fernleaf.example".into()),
                status: x100_core::environment::EnvironmentStatus::Failed {
                    reason: "deploy timed out".into(),
                },
            },
        ],
        Tool::AddEvidence => vec![
            ToolCall::AddEvidence {
                task,
                captured_on: Some(x100_core::id::EnvironmentId::from_u128(1)),
                kind: x100_core::evidence::EvidenceKind::Metric {
                    name: "p99_ms".into(),
                    value: "42".into(),
                    unit: Some("ms".into()),
                },
                file: Some(FileId::from_u128(3)),
                summary: "p99 latency improved to 42ms".into(),
            },
            ToolCall::AddEvidence {
                task,
                captured_on: None,
                kind: x100_core::evidence::EvidenceKind::CommandLog {
                    command: "cargo test".into(),
                    exit_code: Some(0),
                },
                file: None,
                summary: "All tests passed".into(),
            },
            ToolCall::AddEvidence {
                task,
                captured_on: None,
                kind: x100_core::evidence::EvidenceKind::Screenshot {
                    of: "http://127.0.0.1:3000".into(),
                },
                file: None,
                summary: "Desktop layout screenshot".into(),
            },
            ToolCall::AddEvidence {
                task,
                captured_on: None,
                kind: x100_core::evidence::EvidenceKind::Artifact {
                    media_type: "application/json".into(),
                },
                file: None,
                summary: "Benchmark JSON output".into(),
            },
            ToolCall::AddEvidence {
                task,
                captured_on: None,
                kind: x100_core::evidence::EvidenceKind::BrowserRecording {
                    of: "index.html".into(),
                    steps: vec![Step::Click("#submit".into())],
                },
                file: None,
                summary: "Recorded form submission".into(),
            },
        ],
        Tool::ClassifyBatch => vec![ToolCall::ClassifyBatch {
            question: "Which subsystem owns this log line?".into(),
            options: vec![
                x100_core::tool::ClassifyOption {
                    name: "auth".into(),
                    description: "Authentication and tokens".into(),
                },
                x100_core::tool::ClassifyOption {
                    name: "db".into(),
                    description: "Database queries and migrations".into(),
                },
            ],
            items: vec!["JWT expired".into(), "SELECT 1 timed out".into()],
        }],
        Tool::LoadSkill => vec![
            ToolCall::LoadSkill {
                skill: skill(SkillScope::Shared),
            },
            ToolCall::LoadSkill {
                skill: skill(SkillScope::Agent(agent(2))),
            },
        ],
        Tool::StartProcess => vec![
            ToolCall::StartProcess {
                name: ProcessName("dev".into()),
                command: "npm run dev".into(),
                port: Some(5173),
            },
            ToolCall::StartProcess {
                name: ProcessName("worker".into()),
                command: "npm run worker".into(),
                port: None,
            },
        ],
        Tool::RecordEvidence => vec![
            ToolCall::RecordEvidence {
                task,
                target: Target::Url("http://127.0.0.1:40123/".into()),
                steps: vec![
                    Step::Type {
                        into: "#text".into(),
                        text: "buy milk".into(),
                    },
                    Step::Click("#add".into()),
                    Step::Press("Enter".into()),
                    Step::Wait(500),
                    Step::Visit("/".into()),
                ],
            },
            ToolCall::RecordEvidence {
                task,
                target: Target::Page("index.html".into()),
                steps: vec![],
            },
        ],
        Tool::StopProcess => vec![ToolCall::StopProcess {
            name: ProcessName("dev".into()),
        }],
        Tool::Remember => vec![ToolCall::Remember {
            note: NoteName("stack".into()),
            body: "We use Vite.".into(),
            sources: vec![Seq(3), Seq(9)],
        }],
        Tool::ScratchWrite => vec![ToolCall::ScratchWrite {
            text: "cargo test -p x100-core needs no network".into(),
            ttl_hours: Some(24),
        }],
        Tool::ScratchUpdate => vec![ToolCall::ScratchUpdate {
            entry: ScratchId(2),
            text: Some("it does need the registry".into()),
            ttl_hours: None,
        }],
        Tool::ScratchPrune => vec![ToolCall::ScratchPrune {
            entries: vec![ScratchId(1), ScratchId(2)],
            agent: Some(agent(2)),
        }],
        Tool::Promote => vec![ToolCall::Promote {
            agent: agent(2),
            entry: ScratchId(3),
            note: NoteName("test-quirks".into()),
            prune: true,
        }],
        Tool::ReadNote => vec![ToolCall::ReadNote {
            note: NoteName("stack".into()),
        }],
        Tool::SearchNotes => vec![ToolCall::SearchNotes {
            query: "vite".into(),
        }],
        Tool::SearchLog => vec![
            ToolCall::SearchLog {
                query: "vite".into(),
                limit: Some(5),
            },
            ToolCall::SearchLog {
                query: "vite".into(),
                limit: None,
            },
        ],
        Tool::ReadTranscript => vec![
            ToolCall::ReadTranscript {
                before: Some(40),
                limit: Some(10),
            },
            ToolCall::ReadTranscript {
                before: None,
                limit: None,
            },
        ],
        Tool::FormTeam => vec![ToolCall::FormTeam {
            leads: vec![lead(), lead()],
        }],
        Tool::SetEffort => vec![ToolCall::SetEffort {
            agent: agent(2),
            range: EffortRange::FULL,
        }],
        Tool::SetBudget => vec![ToolCall::SetBudget {
            lead: agent(2),
            budget: Money::from_micros(1_500_000),
        }],
        Tool::ReadLog => vec![
            ToolCall::ReadLog {
                from: Seq(1),
                to: Some(Seq(40)),
            },
            ToolCall::ReadLog {
                from: Seq(1),
                to: None,
            },
        ],
        Tool::ReadMemories => vec![ToolCall::ReadMemories { agent: agent(2) }],
        Tool::ProposeChange => vec![
            ToolCall::ProposeChange(Proposal::Trial {
                change: TrialChange::EditSkill {
                    skill: skill(SkillScope::Shared),
                    body: "Steps.".into(),
                },
                eval: EvalSet {
                    items: vec![
                        EvalItem::PastTask {
                            task,
                            checkpoint: CommitId("0123abcd".into()),
                        },
                        EvalItem::Check(Check::Script {
                            command: "cargo test".into(),
                        }),
                        EvalItem::Check(Check::Rubric {
                            text: "Clear.".into(),
                        }),
                        EvalItem::Probe {
                            question: "Which port?".into(),
                            answer: "5173".into(),
                        },
                    ],
                    runs_per_arm: 3,
                },
                signals: Vec::new(),
            }),
            ToolCall::ProposeChange(Proposal::Trial {
                change: TrialChange::NewSkill {
                    skill: skill(SkillScope::Agent(agent(9))),
                    body: "Steps.".into(),
                },
                eval: EvalSet {
                    items: vec![],
                    runs_per_arm: 1,
                },
                signals: Vec::new(),
            }),
            ToolCall::ProposeChange(Proposal::Trial {
                change: TrialChange::CompactMemory {
                    agent: agent(2),
                    notes: vec![(NoteName("stack".into()), "Vite.".into())],
                },
                eval: EvalSet {
                    items: vec![],
                    runs_per_arm: 1,
                },
                signals: Vec::new(),
            }),
            ToolCall::ProposeChange(Proposal::Correction {
                agent: agent(2),
                note: NoteName("stack".into()),
                body: "Vite, not webpack.".into(),
                sources: vec![Seq(12), Seq(40)],
                signals: Vec::new(),
            }),
            ToolCall::ProposeChange(Proposal::Team {
                changes: vec![
                    TeamChange::AddLead(lead()),
                    TeamChange::Fold {
                        lead: agent(2),
                        into: agent(3),
                    },
                    TeamChange::Promote {
                        worker: agent(4),
                        effort: EffortRange::FULL,
                        budget: Money::from_dollars(2),
                    },
                    TeamChange::Retire { agent: agent(5) },
                ],
                telemetry: "Tech is idle.".into(),
                team_toml: "[team]".into(),
                signals: Vec::new(),
            }),
        ],
    }
}

/// The arguments a client sends for `call`: its variant's serde form, without the name.
fn arguments(call: &ToolCall) -> Value {
    match serde_json::to_value(call).unwrap() {
        Value::Object(m) => m.into_iter().next().unwrap().1,
        other => panic!("a call serialises as an object: {other}"),
    }
}

fn validator(tool: Tool) -> jsonschema::Validator {
    let schema = schema(tool);
    assert_eq!(
        schema["type"],
        "object",
        "{}: MCP needs an object",
        tool.name()
    );
    jsonschema::draft202012::new(&schema)
        .unwrap_or_else(|e| panic!("{}'s schema is not valid JSON Schema: {e}", tool.name()))
}

#[test]
fn every_tool_has_a_name_a_description_and_a_schema_that_fits_serde() {
    for tool in Tool::ALL {
        assert_eq!(Tool::named(tool.name()), Some(tool));
        assert!(
            tool.description().len() > 30,
            "{} says too little",
            tool.name()
        );
        let valid = validator(tool);
        for call in samples(tool) {
            assert_eq!(Tool::of(&call), tool);
            let args = arguments(&call);
            let errors: Vec<String> = valid.iter_errors(&args).map(|e| e.to_string()).collect();
            assert!(
                errors.is_empty(),
                "{} refuses {args}: {errors:?}",
                tool.name()
            );
            assert_eq!(tool.parse(args).as_ref(), Ok(&call));
        }
    }
}

#[test]
fn every_tool_refuses_arguments_of_the_wrong_shape_as_serde_does() {
    for tool in Tool::ALL {
        let valid = validator(tool);
        let mut wrong = vec![json!([]), json!("text")];
        // An empty object is wrong only for a tool that requires something.
        if schema(tool)["required"]
            .as_array()
            .is_some_and(|r| !r.is_empty())
        {
            wrong.push(json!({}));
        }
        for call in samples(tool) {
            let args = arguments(&call);
            // Each argument in turn replaced by a value of a type none of them takes.
            for key in args.as_object().unwrap().keys() {
                let mut bad = args.clone();
                bad[key] = if args[key].is_boolean() {
                    json!("wrong")
                } else {
                    json!(true)
                };
                wrong.push(bad);
            }
            let mut extra = args.clone();
            extra["surprise"] = json!(1);
            assert!(
                !valid.is_valid(&extra),
                "{} takes an unknown field",
                tool.name()
            );
        }
        for bad in wrong {
            assert!(!valid.is_valid(&bad), "{} accepts {bad}", tool.name());
            assert!(tool.parse(bad.clone()).is_err(), "serde accepts {bad}");
        }
    }
}

#[test]
fn every_tool_accepts_a_client_injected_top_level_wrapper_property() {
    // MCP clients such as Antigravity inject a required top-level `toolSummary` into each tool's
    // `properties` and `required`. Every tool's schema must still validate its calls when that
    // property is added, without a `oneOf` branch's `additionalProperties: false` rejecting it.
    for tool in Tool::ALL {
        let mut wrapped = schema(tool);
        let obj = wrapped.as_object_mut().expect("object schema");
        obj.entry("properties")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("properties object")
            .insert("toolSummary".into(), json!({ "type": "string" }));
        obj.entry("required")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .expect("required array")
            .push(json!("toolSummary"));
        let valid = jsonschema::validator_for(&wrapped).unwrap();
        for call in samples(tool) {
            let mut args = arguments(&call);
            args["toolSummary"] = json!("Summary");
            let errors: Vec<_> = valid.iter_errors(&args).map(|e| e.to_string()).collect();
            assert!(
                errors.is_empty(),
                "{} rejects wrapped args {args}: {errors:?}",
                tool.name()
            );
        }
    }
}

#[test]
fn message_names_no_agent_only_the_builder() {
    let valid = validator(Tool::Message);
    let to = |to: Value| json!({ "to": to, "body": "Hello.", "attachments": [] });
    assert!(valid.is_valid(&to(json!("builder"))));
    assert!(!valid.is_valid(&to(json!({ "agent": agent(2).to_string() }))));
}

#[test]
fn an_id_of_the_wrong_kind_is_refused() {
    let valid = validator(Tool::CancelJob);
    let job = json!({ "job": JobId::from_u128(5) });
    assert!(valid.is_valid(&job));
    let task = json!({ "job": TaskId::from_u128(5) });
    assert!(!valid.is_valid(&task));
    assert!(Tool::CancelJob.parse(task).is_err());
}

/// A model may cite events as the reflection's ask writes them, as text. The call reads them as
/// numbers, and a cite that is no number is refused, saying so.
#[test]
fn a_proposal_reads_event_numbers_written_as_text() {
    let team = |signals: Value| {
        json!({ "team": {
            "changes": [{ "retire": { "agent": AgentId::from_u128(1) } }],
            "telemetry": "t",
            "team_toml": "",
            "signals": signals,
        }})
    };
    let call = Tool::ProposeChange
        .parse(team(json!([12, "13", "#14", " #15 "])))
        .unwrap();
    let ToolCall::ProposeChange(p) = call else {
        panic!("{call:?}")
    };
    assert_eq!(p.signals(), [Seq(12), Seq(13), Seq(14), Seq(15)]);
    // Each cited once, in the order first cited, however often the model repeats one.
    let cited = |signals: Value| {
        let call = Tool::ProposeChange.parse(team(signals)).unwrap();
        let ToolCall::ProposeChange(p) = call else {
            panic!("{call:?}")
        };
        p.signals().to_vec()
    };
    assert_eq!(
        cited(json!([14, "#12", 14, "14", " #12", 9])),
        [Seq(14), Seq(12), Seq(9)]
    );
    assert_eq!(cited(json!(vec![json!("#7"); 20_000])), [Seq(7)]);
    for bad in ["the stall", "", "-1"] {
        let refused = Tool::ProposeChange.parse(team(json!([bad]))).unwrap_err();
        assert!(
            refused.contains(&format!("{bad:?} is not an event number")),
            "{refused}"
        );
    }
    // What is stored reads numbers only, as before.
    let stored = json!({ "propose_change": team(json!(["13"])) });
    assert!(serde_json::from_value::<ToolCall>(stored).is_err());
}

/// Every string in a schema that a model reads: descriptions, and nothing else that holds prose.
fn descriptions(schema: &Value, out: &mut Vec<String>) {
    match schema {
        Value::Object(map) => {
            for (key, value) in map {
                match value {
                    Value::String(s) if key == "description" => out.push(s.clone()),
                    other => descriptions(other, out),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|v| descriptions(v, out)),
        _ => {}
    }
}

/// A string continued across source lines with a missing `\` keeps the next line's indent, and a
/// stray line break reads as broken text: both reach the model as they are.
#[test]
fn no_text_a_model_reads_about_its_tools_has_a_run_of_spaces_or_a_line_break() {
    let mut texts: Vec<(String, String)> = vec![
        ("SET_UP".into(), crate::tools::catalogue::SET_UP.into()),
        (
            "SET_UP_IMPORTED".into(),
            crate::tools::catalogue::SET_UP_IMPORTED.into(),
        ),
        (
            "SET_UP_READY".into(),
            crate::tools::catalogue::SET_UP_READY.into(),
        ),
        (
            "END_THE_TURN".into(),
            crate::tools::catalogue::END_THE_TURN.into(),
        ),
        ("ON_MAIN".into(), crate::tools::catalogue::ON_MAIN.into()),
    ];
    for tool in Tool::ALL {
        texts.push((tool.name().into(), tool.description().into()));
        let mut found = Vec::new();
        descriptions(&schema(tool), &mut found);
        texts.extend(
            found
                .into_iter()
                .map(|d| (format!("{}'s schema", tool.name()), d)),
        );
    }
    let bad: Vec<_> = texts
        .iter()
        .filter(|(_, t)| t.contains("  ") || t.contains('\n') || t.trim() != t)
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A size outside 1 to 5 is refused whichever tool carries it, in words that quote the scale; the
/// schema says the same range to the model before it calls.
#[test]
fn a_size_outside_one_to_five_is_refused_with_the_scale_and_the_schema_gives_the_range() {
    let task = x100_core::id::TaskId::from_u128(7).to_string();
    let scale = x100_core::size::scale();
    for n in [0, 6, 300, -2] {
        let calls = [
            (
                Tool::SetTaskSize,
                json!({ "task": task, "size": n, "why": "Because." }),
            ),
            (
                Tool::RaiseTask,
                json!({ "title": "T", "ask": "A", "attachments": [], "size": n }),
            ),
            (
                Tool::Delegate,
                json!({
                    "to": { "child": agent(2).to_string() },
                    "task": { "raised": task },
                    "effort": "low",
                    "size": n,
                }),
            ),
        ];
        for (tool, args) in calls {
            let refusal = tool.parse(args).unwrap_err();
            assert_eq!(
                refusal,
                format!(
                    "the arguments do not fit `{}`: {n} is not a size: a size is a whole number \
                     from 1 to 5. The scale:\n{scale}",
                    tool.name()
                )
            );
        }
    }
    for tool in [Tool::SetTaskSize, Tool::RaiseTask, Tool::Delegate] {
        let schema = schema(tool);
        let property = &schema["properties"]["size"];
        // An optional argument is the schema or null.
        let size = property.get("anyOf").map_or(property, |any| &any[0]);
        assert_eq!(size["type"], "integer", "{}", tool.name());
        assert_eq!(size["minimum"], 1, "{}", tool.name());
        assert_eq!(size["maximum"], 5, "{}", tool.name());
        assert_eq!(size["description"], x100_core::size::guidance());
        assert!(
            tool.description().ends_with(x100_core::size::guidance()),
            "{}",
            tool.name()
        );
    }
    assert_eq!(
        schema(Tool::SetTaskSize)["required"],
        json!(["task", "size", "why"])
    );
    // Optional where it is set with the task, and left out, the task has none.
    for tool in [Tool::RaiseTask, Tool::Delegate] {
        let required = schema(tool)["required"].clone();
        assert!(!required.to_string().contains("size"), "{}", tool.name());
    }
}
