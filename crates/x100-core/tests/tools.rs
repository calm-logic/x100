use x100_core::action::{Action, Request};
use x100_core::comment::Target;
use x100_core::effort::Effort;
use x100_core::event::Seq;
use x100_core::file::ContentHash;
use x100_core::id::*;
use x100_core::inbox::InboxItem;
use x100_core::job::{ProjectJob, ProjectRoutine, Schedule};
use x100_core::money::Percent;
use x100_core::process::ProcessName;
use x100_core::run::{Incompatible, Lease};
use x100_core::skill::{SkillChange, SkillName};
use x100_core::spec::SpecLink;
use x100_core::task::{Progress, Verdict};
use x100_core::time::Timestamp;
use x100_core::tool::{AgentOutcome, Delegated, JobRequest, Proposal, Recipient, TaskOp, ToolCall};
use x100_core::wait::WaitEnd;

fn agent(n: u128) -> AgentId {
    AgentId::from_u128(n)
}

fn skill() -> SkillName {
    SkillName("deploy".into())
}

fn at(ms: u64) -> Timestamp {
    Timestamp::from_millis(ms)
}

#[test]
fn every_tool_call_round_trips_inside_an_action() {
    let progress = Progress {
        note: "Schema done, API next.".into(),
        done: Some(Percent::new(40).unwrap()),
    };
    let calls = vec![
        ToolCall::Delegate {
            reuse: None,
            name: None,
            task: Delegated::Raised(TaskId::from_u128(3)),
            effort: Effort::Low,
            priority: Default::default(),
            image_generation: false,
            models: vec![
                x100_core::harness::ModelChoice {
                    harness: Some(x100_core::id::HarnessId::from_u128(2)),
                    model: x100_core::harness::ModelName("claude-opus-5-5".into()),
                    effort: Effort::High,
                },
                x100_core::harness::ModelChoice {
                    harness: None,
                    model: x100_core::harness::ModelName("gpt-6-luna".into()),
                    effort: Effort::Medium,
                },
            ],
            size: None,
        },
        ToolCall::Review {
            task: TaskId::from_u128(1),
            verdict: Verdict::SendBack {
                note: "Tests fail.".into(),
                effort: Some(Effort::High),
            },
        },
        ToolCall::Report {
            post: None,
            task: TaskId::from_u128(1),
            outcome: AgentOutcome::Failed {
                reason: "Blocked.".into(),
            },
            summary: "s".into(),
            no_evidence: None,
            evidence: vec![],
            coverage: Vec::new(),
        },
        ToolCall::Message {
            to: Recipient::Agent(agent(2)),
            body: "Which?".into(),
            attachments: vec![],
            in_reply_to: None,
        },
        ToolCall::Wait {
            deadline: None,
            task: TaskId::from_u128(1),
            progress: progress.clone(),
            observe: None,
        },
        ToolCall::Schedule {
            when: Schedule::Once { at: at(5) },
            does: JobRequest::Wake {
                agent: agent(2),
                note: "Check CI.".into(),
            },
        },
        ToolCall::CancelJob {
            job: JobId::from_u128(1),
        },
        ToolCall::Task(TaskOp::Raise {
            title: "Bug".into(),
            ask: "Button overlaps.".into(),
            part: None,
            attachments: vec![FileId::from_u128(2)],
            parent: Some(TaskId::from_u128(1)),
            specs: vec![
                SpecLink::parse("specs/product.md#prd-1").unwrap(),
                SpecLink::parse("specs/design.md#ui").unwrap(),
            ],
            codebases: vec![],
            size: None,
        }),
        ToolCall::Task(TaskOp::Read {
            task: "T-001".into(),
        }),
        ToolCall::Task(TaskOp::Search(x100_core::task_search::TaskFilter {
            query: Some("login".into()),
            ..Default::default()
        })),
        ToolCall::Task(TaskOp::Cancel {
            task: TaskId::from_u128(1),
            reason: "Duplicate of T-002.".into(),
        }),
        ToolCall::Task(TaskOp::Size {
            task: TaskId::from_u128(1),
            size: x100_core::size::Size::new(3).unwrap(),
            why: "Smaller than it looked.".into(),
        }),
        ToolCall::Ask {
            text: "Which palette?".into(),
            header: "Palette".into(),
            options: vec![x100_core::message::Choice {
                label: "Forest".into(),
                description: "Greens, as the shop has now.".into(),
                recommended: true,
            }],
        },
        ToolCall::StartThread {
            title: "Launch timing".into(),
            body: "The venue changed its opening date.".into(),
        },
        ToolCall::Comment {
            contains_evidence: false,
            on: x100_core::comment::Target::File(FileId::from_u128(2)),
            text: "Replaced the screenshot.".into(),
            attachments: vec![],
            in_reply_to: Some(CommentId::from_u128(1)),
            mentions: vec![],
        },
        ToolCall::Task(TaskOp::Update {
            task: TaskId::from_u128(1),
            progress: Some(progress),
            effort: Some(Effort::Max),
            specs: Some(vec![SpecLink::parse("specs/brief.md#goals").unwrap()]),
        }),
        ToolCall::AddFile {
            name: "shot.png".into(),
            media_type: "image/png".into(),
            size: 10,
            hash: ContentHash("sha256:cd".into()),
        },
        ToolCall::SetPreview {
            url: "http://localhost:5173".into(),
        },
        ToolCall::LoadSkill { name: skill() },
        ToolCall::StartProcess {
            name: ProcessName("dev".into()),
            command: "npm run dev".into(),
            port: Some(5173),
        },
        ToolCall::StopProcess {
            name: ProcessName("dev".into()),
        },
        ToolCall::SearchLog {
            query: "staging slot".into(),
            limit: Some(5),
        },
        ToolCall::Thread {
            filter: Default::default(),
        },
        ToolCall::ReadLog {
            from: Seq(1),
            to: None,
        },
        ToolCall::ProposeChange(Proposal::Skill {
            change: SkillChange::EditSkill {
                name: skill(),
                body: "---\nname: deploy\ndescription: How to deploy.\n---\n\nRun make ship.\n"
                    .into(),
            },
            signals: Vec::new(),
        }),
    ];
    for call in calls {
        let action = Action {
            id: ActionId::from_u128(1),
            agent: agent(1),
            request: Request::Tool {
                lease: Lease::first(x100_core::id::RunId::from_u128(1)),
                call,
            },
        };
        let json = serde_json::to_string(&action).unwrap();
        assert_eq!(serde_json::from_str::<Action>(&json).unwrap(), action);
    }
}

#[test]
fn inbox_items_and_routines_round_trip() {
    let items = [
        InboxItem::WaitEnded {
            wait: WaitId::from_u128(1),
            end: WaitEnd::Expired,
        },
        InboxItem::NoRoom {
            agent: agent(2),
            why: vec![Incompatible::MachineFull {
                machine: MachineId::from_u128(1),
            }],
        },
        InboxItem::Nudge {
            task: TaskId::from_u128(1),
            turns: 2,
        },
        InboxItem::Raised {
            task: TaskId::from_u128(2),
        },
        InboxItem::Comment {
            on: Target::Task(TaskId::from_u128(1)),
            comment: CommentId::from_u128(1),
        },
    ];
    for item in items {
        let json = serde_json::to_string(&item).unwrap();
        assert_eq!(serde_json::from_str::<InboxItem>(&json).unwrap(), item);
    }
    let routines = [
        ProjectRoutine::WaitDeadline {
            agent: agent(1),
            wait: WaitId::from_u128(1),
        },
        ProjectRoutine::RoomWaitDeadline { agent: agent(1) },
    ];
    for routine in routines.map(ProjectJob::Routine) {
        let json = serde_json::to_string(&routine).unwrap();
        assert_eq!(serde_json::from_str::<ProjectJob>(&json).unwrap(), routine);
    }
}
