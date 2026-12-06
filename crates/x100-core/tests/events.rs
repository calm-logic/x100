//! Every event of both logs survives the trip to JSON and back.

use std::collections::BTreeSet;
use std::time::Duration;

use x100_core::action::{
    Action, ActionEvent, ActionKind, AskMeAbout, Classification, ClassifiedBy, Decision, Ended,
    Request, Risk, RoutineEgress,
};
use x100_core::agent::{Agent, AgentEvent, Position};
use x100_core::appearance::{Appearance, Hue, Outline};
use x100_core::capacity::{Account, Backoff, UsageWindow};
use x100_core::comment::{Comment, Target};
use x100_core::credential::{
    Credential, CredentialScope, CredentialUse, Projects, Refusal, UseOutcome, Via,
};
use x100_core::decision::{DecisionModel, DecisionProvider};
use x100_core::driver::{
    Driver, DriverEvent, Failure, Handoff, HandoffCause, InFlight, Incompatible, Purpose,
    RetireReason, StartReason, TakeoverCause, Unfit, View,
};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq, Upgrade};
use x100_core::evidence::{Evidence, Shown, Step};
use x100_core::file::{ContentHash, FileRef};
use x100_core::git::CommitId;
use x100_core::harness::{
    Blocked, CoolOff, Harness, HarnessKind, HarnessModel, Login, Machine, ModelName, ModelOffer,
    OneOffCall, OneOffPurpose, PassedOver, ProviderFailure, Support, Tier,
};
use x100_core::id::*;
use x100_core::inbox::InboxItem;
use x100_core::job::{DaemonJob, Interval, Job, JobEvent, ProjectJob, Schedule};
use x100_core::ledger::{BudgetReached, Charge, ChargeSource, CostBasis, Payer};
use x100_core::memory::{NoteName, SkillName, SkillRef, SkillScope, SkillVersion};
use x100_core::message::{Message, Route};
use x100_core::money::{LongContext, Money, Percent, Price, Rates, Usage};
use x100_core::objective::{
    Direction, EvalFailure, EvalOutcome, Objective, Round, RoundEnd, RoundEvent, RoundNo, Score,
    Scored,
};
use x100_core::party::{Actor, Party};
use x100_core::process::{Exposed, Process, ProcessEnd, ProcessName};
use x100_core::project::{Identity, SettingChange, Settings};
use x100_core::rating::{ChiefRating, Difficulty, Rated};
use x100_core::scratchpad::ScratchId;
use x100_core::settings::DaemonSetting;
use x100_core::spec::{SpecKind, SpecPart, SpecRevision, SpecStatus};
use x100_core::task::{Assignment, Opening, Outcome, Report, Task, TaskEvent, TaskFailure};
use x100_core::time::Timestamp;
use x100_core::tool::{Delegated, Delegatee, ToolCall};
use x100_core::wait::Wait;

fn agent(n: u128) -> AgentId {
    AgentId::from_u128(n)
}

fn hm() -> HarnessModel {
    HarnessModel {
        harness: HarnessId::from_u128(1),
        model: ModelName("model-a".into()),
    }
}

fn skill() -> SkillRef {
    SkillRef {
        scope: SkillScope::Shared,
        name: SkillName("deploy".into()),
    }
}

fn commit() -> CommitId {
    CommitId("0123abcd".into())
}

fn at(ms: u64) -> Timestamp {
    Timestamp::from_millis(ms)
}

fn project_events() -> Vec<ProjectEvent> {
    use ProjectEvent as P;
    let settings = Settings {
        ask_me_about: AskMeAbout::HighRiskOnly,
        budget: Money::from_dollars(50),

        review: Default::default(),
        sandbox: Default::default(),

        remote_repo: false,
        after_merge: None,
        reflection: Default::default(),
        allowed: BTreeSet::from([hm().harness]),
    };
    let assignment = Assignment {
        delegator: Party::Builder,
        assignee: agent(0),
        effort: Effort::High,
        models: vec![],
        parent_tier: None,
        handed_from: None,
        fresh: false,
    };
    let wait = Wait {
        id: WaitId::from_u128(1),
        deadline: at(9),
        deadline_job: JobId::from_u128(2),
    };
    vec![
        P::Created {
            name: "Fernleaf".into(),
            ceo: agent(0),
            charter: "Own the outcome.".into(),
            effort: EffortRange::FULL,
            settings,
        },
        P::CodeDirSet {
            dir: "/home/b/x100/fernleaf".into(),
        },
        P::Opened(x100_core::project::Opened {
            branch: "main".into(),
            head: x100_core::git::CommitId("2030983".into()),
            branches: 2,
            remotes: vec!["origin".into()],
            added: vec![x100_core::project::Added::Excluded],
            held: true,
        }),
        P::SettingChanged(SettingChange::Sandbox(x100_core::sandbox::SandboxSetup {
            show: vec!["/home/b/.rustup".into()],
            env: [("RUSTUP_HOME".to_owned(), "/home/b/.rustup".to_owned())]
                .into_iter()
                .collect(),
            build_room: Some(x100_core::capacity::ByteCount::gib(70)),
        })),
        P::Renamed(Identity {
            name: "Fernleaf shop".into(),
            intent: "A waitlist page for a plant shop.".into(),
        }),
        P::SettingChanged(SettingChange::Allow {
            harness: hm().harness,
            allowed: false,
        }),
        P::SettingChanged(SettingChange::RemoteRepo(true)),
        P::SettingChanged(SettingChange::Reflect {
            when: x100_core::signal::AutoTrigger::Stalled,
            on: false,
        }),
        P::SettingChanged(SettingChange::ReflectEvery(
            x100_core::signal::ReflectEvery::Daily,
        )),
        P::PreviewSet {
            url: "http://localhost:3000".into(),
        },
        P::AgentAdded(Agent {
            id: agent(1),
            role: "Tech".into(),
            charter: "Build it.".into(),
            position: Position::Lead {
                effort: EffortRange::new(Effort::Medium, Effort::Max).unwrap(),
                budget: Money::from_dollars(10),
            },
            appearance: Appearance {
                outline: Outline::Hexagon,
                hue: Some(Hue::Teal),
            },
            max_concurrency: 1,
        }),
        P::Agent {
            agent: agent(1),
            event: AgentEvent::AppearanceSet(Appearance {
                outline: Outline::Shield,
                hue: None,
            }),
        },
        P::Agent {
            agent: agent(1),
            event: AgentEvent::Delivered {
                item: InboxItemId::from_u128(1),
                what: InboxItem::Decision {
                    action: ActionId::from_u128(1),
                    decision: Decision::Approved,
                    result: Some("done".into()),
                },
            },
        },
        P::Agent {
            agent: agent(1),
            event: AgentEvent::WaitOpened(wait),
        },
        P::Agent {
            agent: agent(1),
            event: AgentEvent::NoDriver(vec![
                Incompatible::CoolingOff(hm()),
                Incompatible::LoginFull {
                    login: Login("/home/b/.claude".into()),
                },
                Incompatible::Budget(BudgetReached::Lead(agent(1))),
                Incompatible::RoundOver(RoundNo(2)),
                Incompatible::HarnessBlocked(HarnessId::from_u128(1)),
            ]),
        },
        P::Agent {
            agent: agent(1),
            event: AgentEvent::Delivered {
                item: InboxItemId::from_u128(9),
                what: InboxItem::Scored { round: RoundNo(1) },
            },
        },
        P::JobScheduled(Job {
            id: JobId::from_u128(9),
            when: Schedule::Once { at: at(9_000) },
            does: ProjectJob::Routine(x100_core::job::ProjectRoutine::RoundTime {
                round: RoundNo(1),
            }),
        }),
        P::DriverStarted(Driver {
            id: DriverId::from_u128(2),
            agent: agent(1),
            harness: HarnessId::from_u128(1),
            model: ModelName("model-a".into()),
            effort: Effort::High,
            machine: MachineId::from_u128(1),
            purpose: Purpose::Work,
            view: View::Terminal,
            why: StartReason::Handoff(Handoff {
                replaces: DriverId::from_u128(1),
                cause: HandoffCause::Takeover(TakeoverCause::Failed(Failure::Stalled {
                    silent_for: Duration::from_secs(300),
                })),
                in_flight: InFlight::Command {
                    command: "cargo test".into(),
                },
            }),
            chosen: Default::default(),
            task: None,
        }),
        P::Driver {
            driver: DriverId::from_u128(2),
            event: DriverEvent::TurnStarted {
                given: vec![InboxItemId::from_u128(1)],
            },
        },
        P::Driver {
            driver: DriverId::from_u128(2),
            event: DriverEvent::Retired(RetireReason::Unfit(Unfit::CoolingOff)),
        },
        P::Driver {
            driver: DriverId::from_u128(2),
            event: DriverEvent::Retired(RetireReason::Unfit(Unfit::HarnessBlocked)),
        },
        P::Driver {
            driver: DriverId::from_u128(3),
            event: DriverEvent::Failed(Failure::Unusable {
                why: Blocked::ProgramMissing,
                detail: "/usr/bin/claude is not there".into(),
            }),
        },
        P::Driver {
            driver: DriverId::from_u128(3),
            event: DriverEvent::Retired(RetireReason::SandboxChanged),
        },
        // A limit that named no reset, held for the account's backoff.
        P::Driver {
            driver: DriverId::from_u128(4),
            event: DriverEvent::Failed(Failure::Error {
                detail: "Error 429, Status: RESOURCE_EXHAUSTED".into(),
                provider: Some(ProviderFailure::UsageLimit {
                    said: "Error 429, Status: RESOURCE_EXHAUSTED".into(),
                    resets_at: Some(at(240_000)),
                    backoff: Some(Backoff {
                        count: 2,
                        lasts: Duration::from_secs(240),
                    }),
                }),
            }),
        },
        P::ProcessStarted(Process {
            agent: agent(1),
            name: ProcessName("dev".into()),
            command: "npm run dev".into(),
        }),
        P::PortExposed {
            agent: agent(1),
            name: ProcessName("dev".into()),
            exposed: Exposed {
                port: 5173,
                address: "127.0.0.1:41234".parse().unwrap(),
            },
        },
        P::ProcessStopped {
            agent: agent(1),
            name: ProcessName("dev".into()),
            end: ProcessEnd::Exited { code: Some(1) },
        },
        P::BranchRefreshed {
            agent: agent(1),
            from: Party::Agent(agent(0)),
            commit: commit(),
        },
        P::Checkpointed {
            agent: agent(1),
            commit: commit(),
        },
        P::BuildOutputMeasured {
            agent: agent(1),
            output: x100_core::sandbox::BuildOutput {
                at: at(61_000),
                dirs: vec![x100_core::sandbox::BuildDir {
                    path: "/work/target".into(),
                    bytes: x100_core::capacity::ByteCount::gib(12),
                }],
                partial: false,
            },
        },
        P::BuildOutputRemoved {
            agent: agent(1),
            path: "/work/target".into(),
            bytes: x100_core::capacity::ByteCount::gib(12),
        },
        P::BuildOutputKept {
            agent: agent(1),
            path: "/work/target".into(),
            why: "git tracks files in it".into(),
        },
        P::OneOffCalled(OneOffCall {
            id: OneOffCallId::from_u128(1),
            purpose: OneOffPurpose::Classify {
                action: ActionId::from_u128(1),
            },
            provider: DecisionProvider::Jev,
            model: ModelName("jev-1.14.0".into()),
        }),
        P::OneOffCalled(OneOffCall {
            id: OneOffCallId::from_u128(2),
            purpose: OneOffPurpose::Rate {
                message: MessageId::from_u128(1),
            },
            provider: DecisionProvider::Gemini,
            model: ModelName("gemini-decision-1".into()),
        }),
        P::OneOffCalled(OneOffCall {
            id: OneOffCallId::from_u128(3),
            purpose: OneOffPurpose::RouteTurn { agent: agent(1) },
            provider: DecisionProvider::Jev,
            model: ModelName("jev-1.14.0".into()),
        }),
        P::OneOffCalled(OneOffCall {
            id: OneOffCallId::from_u128(4),
            purpose: OneOffPurpose::TriageComment { agent: agent(1) },
            provider: DecisionProvider::Jev,
            model: ModelName("jev-1.14.0".into()),
        }),
        P::OneOffCalled(OneOffCall {
            id: OneOffCallId::from_u128(5),
            purpose: OneOffPurpose::TriageFailure {
                task: TaskId::from_u128(1),
            },
            provider: DecisionProvider::Jev,
            model: ModelName("jev-1.14.0".into()),
        }),
        P::OneOffCalled(OneOffCall {
            id: OneOffCallId::from_u128(6),
            purpose: OneOffPurpose::ClassifyBatch { agent: agent(1) },
            provider: DecisionProvider::Jev,
            model: ModelName("jev-1.14.0".into()),
        }),
        P::OneOffCalled(OneOffCall {
            id: OneOffCallId::from_u128(7),
            purpose: OneOffPurpose::RateTask {
                task: TaskId::from_u128(1),
            },
            provider: DecisionProvider::Gemini,
            model: ModelName("gemini-decision-1".into()),
        }),
        P::ChiefRated(ChiefRating::new(TaskId::from_u128(1), Rated::NotConnected)),
        P::ChiefRated(ChiefRating::new(
            MessageId::from_u128(1),
            Rated::Answered {
                call: OneOffCallId::from_u128(2),
                difficulty: Difficulty::VeryHard,
                confidence: Percent::new(88).unwrap(),
            },
        )),
        P::Charged(Charge {
            payer: Payer::Lead(agent(1)),
            source: ChargeSource::Turn {
                driver: DriverId::from_u128(2),
                agent: agent(1),
            },
            usage: Usage {
                input: 10,
                output: 20,
                cache_read: 0,
                cache_write_short: 5,
                cache_write_long: 0,
            },
            cost: Money::from_micros(400),
            basis: CostBasis::Listed,
        }),
        P::BudgetReached(BudgetReached::Project),
        P::BuilderNotice {
            agent: AgentId::from_u128(2),
            item: InboxItemId::from_u128(3),
            what: InboxItem::Raised {
                task: TaskId::from_u128(5),
            },
        },
        P::BuilderNotice {
            agent: agent(1),
            item: InboxItemId::from_u128(4),
            what: InboxItem::BuilderDocument {
                document: x100_core::id::SpecDocId::from_u128(1),
            },
        },
        P::Task {
            task: TaskId::from_u128(1),
            event: TaskEvent::BuilderCompleted {
                commit: x100_core::git::CommitId("a".repeat(40)),
                note: None,
            },
        },
        P::Task {
            task: TaskId::from_u128(1),
            event: TaskEvent::BuilderReopened,
        },
        P::BuilderTaskEdited {
            task: TaskId::from_u128(5),
            request_id: Some("issue-123".into()),
            fields: Default::default(),
        },
        P::TaskOpened {
            task: Task {
                id: TaskId::from_u128(1),
                title: "Build the landing page".into(),
                ask: "As in the brief.".into(),
                part: Some("Website".into()),
                raised_by: Party::Builder,
                attachments: vec![FileId::from_u128(1)],
                parent: None,
                serves: None,
                also_serves: vec![],
                spec_ids: vec![],
                codebases: vec![],
            },
            opening: Opening::Delegated(assignment.clone()),
        },
        P::TaskOpened {
            task: Task {
                id: TaskId::from_u128(2),
                title: "Sign-up flow".into(),
                ask: "The waitlist form.".into(),
                part: None,
                raised_by: Party::Agent(AgentId::from_u128(1)),
                attachments: vec![],
                parent: Some(TaskId::from_u128(1)),
                serves: Some(SpecPart {
                    spec: SpecKind::Brd,
                    section: Some("Waitlist".into()),
                    item: Some("Email waitlist".into()),
                }),
                also_serves: vec![],
                spec_ids: vec![],
                codebases: vec![],
            },
            opening: Opening::Raised,
        },
        P::Commented(Comment {
            id: CommentId::from_u128(1),
            on: Target::Task(TaskId::from_u128(2)),
            by: Party::Builder,
            body: "Ask for the email only.".into(),
            in_reply_to: None,
            at: None,
            mentions: vec![],
            evidence: vec![],
            stop: false,
        }),
        P::Commented(Comment {
            id: CommentId::from_u128(2),
            on: Target::Task(TaskId::from_u128(2)),
            by: Party::Agent(AgentId::from_u128(1)),
            body: "Done: one field now.".into(),
            in_reply_to: Some(CommentId::from_u128(1)),
            at: None,
            mentions: vec![],
            evidence: vec![],
            stop: false,
        }),
        P::Task {
            task: TaskId::from_u128(1),
            event: TaskEvent::Reported(Report {
                outcome: Outcome::Failed(TaskFailure::DriverFailures(vec![
                    Failure::ProcessExited { code: Some(137) },
                ])),
                summary: "Three drivers failed.".into(),
                shown: Shown::Nothing,
                change: None,
                coverage: Vec::new(),
            }),
        },
        P::MessageSent(Message {
            id: MessageId::from_u128(1),
            route: Route::CeoToBuilder,
            body: "Which colour?".into(),
            attachments: vec![],
            in_reply_to: None,
            question: None,
        }),
        P::ChatPickSet(Some(x100_core::message::ChatPick {
            model: Some(ModelName("claude-opus-5-5".into())),
            effort: Some(Effort::High),
            fix_subagents: false,
        })),
        P::ChatPickSet(Some(x100_core::message::ChatPick {
            model: Some(ModelName("claude-haiku-4-5".into())),
            effort: None,
            fix_subagents: true,
        })),
        P::ChatPickSet(None),
        P::JobScheduled(Job {
            id: JobId::from_u128(1),
            when: Schedule::Every {
                first: at(0),
                every: Interval::new(Duration::from_secs(86_400)).unwrap(),
            },
            does: ProjectJob::Delegate {
                scheduled_by: agent(0),
                to: agent(1),
                title: "Smoke tests".into(),
                ask: "Run them.".into(),
                effort: Effort::Low,
                parent: Some(TaskId::from_u128(1)),
                parent_tier: None,
            },
        }),
        P::Job {
            job: JobId::from_u128(1),
            event: JobEvent::Cancelled { by: Actor::Builder },
        },
        P::ActionProposed(Action {
            id: ActionId::from_u128(1),
            agent: agent(1),
            request: Request::Tool {
                driver: DriverId::from_u128(2),
                call: ToolCall::Delegate {
                    to: Delegatee::NewWorker {
                        role: "QA".into(),
                        charter: "Test.".into(),
                        effort: None,
                        manager: false,
                        max_concurrency: None,
                    },
                    task: Delegated::New {
                        title: "Test".into(),
                        ask: "Test it.".into(),
                        attachments: vec![],
                        parent: None,
                        spec_links: vec![],
                        spec_ids: vec![],
                        codebases: vec![],
                    },
                    effort: Effort::Medium,
                    priority: Default::default(),
                    models: vec![],
                    size: None,
                    fresh: false,
                },
            },
        }),
        P::Action {
            action: ActionId::from_u128(1),
            event: ActionEvent::Classified(Classification {
                kind: ActionKind::Other,
                risk: Risk::Low,
                by: ClassifiedBy::Classifier(OneOffCallId::from_u128(1)),
                why: "Routine delegation.".into(),
            }),
        },
        P::RoutineEgress(RoutineEgress {
            action: ActionId::from_u128(2),
            agent: agent(1),
            driver: DriverId::from_u128(2),
            host: "registry.npmjs.org".into(),
            method: "GET".into(),
            path: String::new(),
            git: None,
            kind: ActionKind::Other,
            why: "Downloads packages. [egress.registry.read: GET registry.npmjs.org]".into(),
            ended: Ended::Failed {
                error: "connection reset".into(),
            },
        }),
        P::SpecWritten(SpecRevision {
            kind: SpecKind::Brd,
            author: agent(0),
            revision: 1,
            status: SpecStatus::Draft,
            body: "# BRD".into(),
        }),
        P::FileAdded(FileRef {
            id: FileId::from_u128(1),
            name: "sketch.png".into(),
            media_type: "image/png".into(),
            size: 1024,
            hash: ContentHash("sha256:ab".into()),
            added_by: Party::Builder,
            attached_to: Some(MessageId::from_u128(1)),
            evidence: None,
        }),
        P::FileAdded(FileRef {
            id: FileId::from_u128(2),
            name: "todo-page.gif".into(),
            media_type: "image/gif".into(),
            size: 40_000,
            hash: ContentHash("sha256:cd".into()),
            added_by: Party::Agent(agent(1)),
            attached_to: None,
            evidence: Some(Evidence {
                task: TaskId::from_u128(1),
                of: "http://127.0.0.1:40123/".into(),
                steps: vec![
                    Step::Type {
                        into: "#text".into(),
                        text: "Buy milk".into(),
                    },
                    Step::Click("#add".into()),
                    Step::Press("Enter".into()),
                    Step::Wait(300),
                    Step::Visit("/".into()),
                ],
            }),
        }),
        P::Task {
            task: TaskId::from_u128(1),
            event: TaskEvent::Reported(Report {
                outcome: Outcome::Completed,
                summary: "Built.".into(),
                shown: Shown::Recorded(vec![FileId::from_u128(2)]),
                change: None,
                coverage: Vec::new(),
            }),
        },
        P::Task {
            task: TaskId::from_u128(1),
            event: TaskEvent::Reported(Report {
                outcome: Outcome::Completed,
                summary: "Built.".into(),
                shown: Shown::Missing {
                    pages: vec!["index.html".into()],
                    why: "No browser.".into(),
                },
                change: None,
                coverage: Vec::new(),
            }),
        },
        P::FileRemoved {
            file: FileId::from_u128(1),
        },
        P::MemoryWritten {
            agent: agent(1),
            note: NoteName("stack".into()),
            commit: commit(),
        },
        P::NoteRead {
            agent: agent(1),
            note: NoteName("stack".into()),
            commit: commit(),
        },
        P::SkillLoaded {
            agent: agent(1),
            skill: skill(),
            version: SkillVersion(2),
        },
        P::ScratchWritten {
            agent: agent(1),
            entry: ScratchId(1),
            text: "make ship needs the VPN".into(),
            expires: Some(at(9_000)),
        },
        P::ScratchUpdated {
            agent: agent(1),
            entry: ScratchId(1),
            text: "make ship needs no VPN".into(),
            expires: None,
        },
        P::ScratchPruned {
            agent: agent(1),
            entries: vec![ScratchId(1), ScratchId(2)],
        },
        P::ScratchPromoted {
            agent: agent(1),
            entry: ScratchId(3),
            source: Seq(41),
            into: agent(1),
            note: NoteName("quirks".into()),
            commit: commit(),
            pruned: true,
        },
        P::SkillCommitted {
            skill: skill(),
            version: SkillVersion(3),
            commit: commit(),
        },
        P::MemoryCompacted {
            agent: agent(1),
            commit: commit(),
        },
        P::CredentialUsed(CredentialUse {
            credential: CredentialRef::from_u128(1),
            agent: agent(1),
            driver: Some(DriverId::from_u128(2)),
            via: Via::Proxy {
                host: "api.example.com".into(),
            },
            outcome: UseOutcome::Refused(Refusal::HostNotAllowed),
        }),
        P::ObjectiveSet {
            objective: Objective {
                command: "npm run eval".into(),
                dir: "web".into(),
                direction: Direction::Lower,
                eval_limit: Duration::from_secs(600),
                round_budget: Money::from_dollars(5),
                round_time: Some(Duration::from_secs(3600)),
                network: false,
            },
            hidden: "/data/projects/p/objective".into(),
        },
        P::RoundOpened(Round {
            number: RoundNo(1),
            budget: Money::from_dollars(5),
            time: None,
        }),
        P::Round {
            round: RoundNo(1),
            event: RoundEvent::Ended(RoundEnd::Reported {
                task: TaskId::from_u128(1),
            }),
        },
        P::Round {
            round: RoundNo(1),
            event: RoundEvent::Ended(RoundEnd::Budget),
        },
        P::Round {
            round: RoundNo(1),
            event: RoundEvent::Ended(RoundEnd::Time),
        },
        P::Round {
            round: RoundNo(1),
            event: RoundEvent::Scored(Scored {
                commit: Some(commit()),
                outcome: EvalOutcome::Score(Score::new(0.75).unwrap()),
                best: Score::new(0.5),
                spent: Money::from_micros(1_500_000),
                round_spent: Money::from_micros(700_000),
                took: Duration::from_millis(4_200),
                summary: vec!["failed: checkout".into()],
            }),
        },
        P::Round {
            round: RoundNo(1),
            event: RoundEvent::Scored(Scored {
                commit: None,
                outcome: EvalOutcome::Failed(EvalFailure::NoScore { exit: Some(2) }),
                best: None,
                spent: Money::ZERO,
                round_spent: Money::ZERO,
                took: Duration::ZERO,
                summary: vec![],
            }),
        },
        P::Round {
            round: RoundNo(1),
            event: RoundEvent::Scored(Scored {
                commit: None,
                outcome: EvalOutcome::Failed(EvalFailure::CouldNotRun {
                    why: "no git".into(),
                }),
                best: None,
                spent: Money::ZERO,
                round_spent: Money::ZERO,
                took: Duration::ZERO,
                summary: vec![],
            }),
        },
        P::Round {
            round: RoundNo(1),
            event: RoundEvent::Scored(Scored {
                commit: None,
                outcome: EvalOutcome::Failed(EvalFailure::TimedOut),
                best: None,
                spent: Money::ZERO,
                round_spent: Money::ZERO,
                took: Duration::ZERO,
                summary: vec![],
            }),
        },
        P::Round {
            round: RoundNo(1),
            event: RoundEvent::Dropped,
        },
        P::ObjectiveCleared,
        P::ReflectionStarted(x100_core::signal::Reflection {
            task: TaskId::from_u128(1),
            trigger: x100_core::signal::Trigger::Stalled { round: RoundNo(3) },
        }),
        P::Paused,
        P::Resumed,
        P::Stopped(x100_core::control::Stop {
            target: x100_core::control::StopTarget::Task(TaskId::from_u128(1)),
            agents: vec![agent(2), agent(3)],
            tasks: vec![TaskId::from_u128(1), TaskId::from_u128(2)],
        }),
        P::StartedAgain {
            target: x100_core::control::StopTarget::Agent(agent(2)),
        },
        P::SettingChanged(SettingChange::ReshapeTeam(true)),
        P::SettingChanged(SettingChange::MergeReview(Some(
            x100_core::review::MergeReview::All,
        ))),
        P::SettingChanged(SettingChange::MergeReview(None)),
        P::SettingChanged(SettingChange::Check(Some(
            x100_core::review::CheckCommand {
                command: "cargo test --workspace".into(),
                dir: "".into(),
                limit: Duration::from_secs(1800),
                network: true,
                gates: x100_core::review::CheckGates::Main,
            },
        ))),
        P::SettingChanged(SettingChange::Check(None)),
        P::SettingChanged(SettingChange::AfterMerge(Some(
            x100_core::after_merge::AfterMerge {
                on_host: true,
                ..x100_core::after_merge::AfterMerge::new("scripts/install.sh")
            },
        ))),
        P::SettingChanged(SettingChange::AfterMerge(None)),
        P::MergePrepared {
            task: TaskId::from_u128(1),
            commit: commit(),
        },
        P::MergeApproved {
            task: TaskId::from_u128(1),
            approval: x100_core::review::Approval {
                commit: commit(),
                onto: commit(),
                change: x100_core::review::ChangeId(
                    "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08".into(),
                ),
            },
        },
        P::MergeRemade(x100_core::review::Remade {
            task: TaskId::from_u128(1),
            commit: commit(),
            moved: Some(2),
            carries: x100_core::review::Carries::Different,
        }),
        P::Checked(Box::new(x100_core::review::CheckRun {
            task: TaskId::from_u128(1),
            commit: commit(),
            tree: "4b825dc642cb6eb9a060e54bf8d69288fbee4904".into(),
            of: x100_core::review::CheckSpec {
                command: "cargo test --workspace".into(),
                dir: "".into(),
                network: Some(false),
            },
            outcome: x100_core::review::CheckOutcome::Failed { exit: Some(101) },
            output: "test result: FAILED. 1 passed; 1 failed".into(),
            took: Duration::from_secs(912),
            reused: None,
            log: Some(x100_core::id::FileId::from_u128(9)),
        })),
        P::Checked(Box::new(x100_core::review::CheckRun {
            task: TaskId::from_u128(1),
            commit: commit(),
            tree: "4b825dc642cb6eb9a060e54bf8d69288fbee4904".into(),
            of: x100_core::review::CheckSpec {
                command: "cargo test --workspace".into(),
                dir: "".into(),
                network: None,
            },
            outcome: x100_core::review::CheckOutcome::CouldNotRun {
                why: "sh: cargo: not found (exit 127)".into(),
            },
            output: String::new(),
            took: Duration::from_millis(12),
            reused: Some(commit()),
            log: None,
        })),
        P::AfterMergeStarted(x100_core::after_merge::AfterMergeStart {
            commit: commit(),
            command: "scripts/install.sh".into(),
            on_host: true,
            timeout: Duration::from_secs(3600),
            by_hand: false,
        }),
        P::AfterMergeFinished {
            commit: commit(),
            outcome: x100_core::after_merge::AfterMergeOutcome::Failed { exit: Some(2) },
            output: "error: could not compile".into(),
        },
        P::Task {
            task: TaskId::from_u128(1),
            event: TaskEvent::Reopened {
                note: "The builder sent the merge back.".into(),
            },
        },
        P::Commented(Comment {
            id: CommentId::from_u128(3),
            on: Target::Task(TaskId::from_u128(2)),
            by: Party::Builder,
            body: "Name it for what it holds.".into(),
            in_reply_to: None,
            mentions: vec![],
            evidence: vec![],
            stop: false,
            at: Some(Box::new(x100_core::comment::Line {
                file: "src/site.html".into(),
                line: 12,
                commit: commit(),
                removed: Some(commit()),
                text: "<p>Fernleaf</p>".into(),
                around: "  11 <body>\n> 12 <p>Fernleaf</p>\n  13 </body>".into(),
                writer: Some(x100_core::comment::Wrote {
                    agent: agent(3),
                    task: TaskId::from_u128(3),
                }),
            })),
        }),
        P::AccessGranted(x100_core::access::Grant {
            path: "/home/b/photos".into(),
            kind: x100_core::access::PathKind::Folder,
            access: x100_core::access::Access::ReadWrite,
            given: x100_core::access::Given::Mention {
                message: MessageId::from_u128(1),
                written: Some("@~/photos".into()),
            },
        }),
        P::AccessGranted(x100_core::access::Grant {
            path: "/home/b/.cargo/bin".into(),
            kind: x100_core::access::PathKind::Folder,
            access: x100_core::access::Access::Read,
            given: x100_core::access::Given::Request {
                action: ActionId::from_u128(2),
            },
        }),
        P::AccessRevoked {
            path: "/home/b/photos".into(),
        },
        P::SpecDocumentWritten(x100_core::spec::SpecDocument {
            id: x100_core::id::SpecDocId::from_u128(1),
            title: "Product Requirements".into(),
            description: "Core waitlist flow.".into(),
            status: SpecStatus::Draft,
            author: Some(agent(0)),
            revision: 1,
        }),
        P::SpecDocumentRemoved {
            doc: x100_core::id::SpecDocId::from_u128(1),
        },
        P::SpecificationWritten(x100_core::spec::Specification {
            id: x100_core::id::SpecId::from_u128(1),
            doc: x100_core::id::SpecDocId::from_u128(1),
            code: Some("PRD-1".into()),
            title: "Waitlist signup".into(),
            body: "Collect an email address.".into(),
            category: "Onboarding".into(),
            subcategory: Some("Waitlist".into()),
            order: 0,
            status: SpecStatus::Draft,
            author: Some(agent(0)),
            revision: 1,
        }),
        P::SpecificationRemoved {
            spec: x100_core::id::SpecId::from_u128(1),
        },
        P::SpecificationReordered {
            doc: x100_core::id::SpecDocId::from_u128(1),
            order: vec![x100_core::id::SpecId::from_u128(1)],
        },
        P::CodebaseAdded(x100_core::codebase::Codebase {
            id: x100_core::id::CodebaseId::from_u128(1),
            name: "app".into(),
            path: "/home/b/fernleaf".into(),
            default_branch: "main".into(),
            repository: Some("fernleaf/app".into()),
        }),
        P::CodebaseRemoved {
            codebase: x100_core::id::CodebaseId::from_u128(1),
        },
        P::BranchCreated(x100_core::codebase::Branch {
            id: x100_core::id::BranchId::from_u128(1),
            codebase: x100_core::id::CodebaseId::from_u128(1),
            task: TaskId::from_u128(1),
            worker: agent(1),
            name: "x100/tsk_1".into(),
            base: commit(),
            head: commit(),
            status: x100_core::codebase::BranchStatus::Active,
        }),
        P::BranchUpdated {
            branch: x100_core::id::BranchId::from_u128(1),
            head: commit(),
            status: Some(x100_core::codebase::BranchStatus::Merged),
        },
        P::CommitRecorded(x100_core::codebase::CommitRecord {
            hash: commit(),
            codebase: x100_core::id::CodebaseId::from_u128(1),
            branch: Some(x100_core::id::BranchId::from_u128(1)),
            task: Some(TaskId::from_u128(1)),
            worker: agent(1),
            message: "Implement waitlist".into(),
            at: at(10_000),
        }),
        P::EnvironmentAdded(x100_core::environment::Environment {
            id: x100_core::id::EnvironmentId::from_u128(1),
            name: "local".into(),
            kind: x100_core::environment::EnvironmentKind::Local {
                machine: Some(MachineId::from_u128(1)),
                workdir: None,
            },
            purpose: x100_core::environment::EnvironmentPurpose::Compute,
            url: None,
            status: x100_core::environment::EnvironmentStatus::Active,
            http: None,
        }),
        P::EnvironmentUpdated(x100_core::environment::Environment {
            id: x100_core::id::EnvironmentId::from_u128(1),
            name: "production".into(),
            kind: x100_core::environment::EnvironmentKind::Homebox {
                instance: "https://homebox.example".into(),
                project_id: "proj_1".into(),
                project_name: "fernleaf".into(),
                environment: "production".into(),
            },
            purpose: x100_core::environment::EnvironmentPurpose::Production,
            url: Some("https://fernleaf.example".into()),
            status: x100_core::environment::EnvironmentStatus::Active,
            http: None,
        }),
        P::EnvironmentHttpConfigured {
            environment: x100_core::id::EnvironmentId::from_u128(1),
            capability: Some(Box::new(x100_core::environment::http::HttpCapability {
                base_url: "https://fernleaf.example".into(),
                ..Default::default()
            })),
        },
        P::EnvironmentHttpReconciled {
            operation: ActionId::from_u128(1),
        },
        P::EnvironmentRemoved {
            environment: x100_core::id::EnvironmentId::from_u128(1),
        },
        P::EvidenceRecorded(x100_core::evidence::EvidenceItem {
            id: x100_core::id::EvidenceId::from_u128(1),
            task: TaskId::from_u128(1),
            comment: None,
            captured_on: x100_core::id::EnvironmentId::from_u128(1),
            by: Party::Agent(agent(1)),
            kind: x100_core::evidence::EvidenceKind::Metric {
                name: "p99_ms".into(),
                value: "42".into(),
                unit: Some("ms".into()),
            },
            file: None,
            summary: "p99 latency 42ms".into(),
        }),
        P::EvidenceRemoved {
            evidence: x100_core::id::EvidenceId::from_u128(1),
        },
        P::Removed {
            migration: "2026-11-29".into(),
            what: "driver_set".into(),
        },
        P::ActionProposed(Action {
            id: ActionId::from_u128(2),
            agent: AgentId::from_u128(1),
            request: Request::Tool {
                driver: DriverId::from_u128(1),
                call: ToolCall::RequestAccess {
                    path: "~/.cargo/bin".into(),
                    access: x100_core::access::Access::Read,
                    reason: "The build needs cargo.".into(),
                    found: Some(x100_core::access::Found {
                        path: "/home/b/.cargo/bin".into(),
                        kind: x100_core::access::PathKind::Folder,
                        bytes: 4096,
                        files: 3,
                        counted_all: true,
                        repository: false,
                    }),
                },
            },
        }),
        P::Driver {
            driver: DriverId::from_u128(1),
            event: DriverEvent::Retired(RetireReason::SandboxChanged),
        },
        P::Driver {
            driver: DriverId::from_u128(1),
            event: DriverEvent::Stopped(x100_core::driver::StopReason::AccessTakenBack),
        },
        P::TeamChanged(x100_core::team::TeamChanged {
            action: Some(ActionId::from_u128(1)),
            signals: vec![Seq(40)],
            why: "The score stalled for two rounds.".into(),
            steps: vec![
                x100_core::team::TeamStep::Charter {
                    agent: AgentId::from_u128(2),
                    from: "Builds the site.".into(),
                    to: "Builds and measures the site.".into(),
                },
                x100_core::team::TeamStep::Reinstate {
                    agent: AgentId::from_u128(3),
                },
                x100_core::team::TeamStep::Demote {
                    agent: AgentId::from_u128(3),
                    parent: AgentId::from_u128(2),
                    worker_effort: None,
                    effort: EffortRange::new(Effort::Low, Effort::High).unwrap(),
                    budget: Money::from_dollars(5),
                },
            ],
            reverts: Some(Seq(41)),
        }),
        P::Agent {
            agent: AgentId::from_u128(3),
            event: AgentEvent::Reinstated,
        },
        P::Agent {
            agent: AgentId::from_u128(3),
            event: AgentEvent::Demoted {
                parent: AgentId::from_u128(2),
                effort: None,
            },
        },
        P::Agent {
            agent: AgentId::from_u128(2),
            event: AgentEvent::CharterSet {
                charter: "Builds and measures the site.".into(),
            },
        },
        P::Agent {
            agent: AgentId::from_u128(1),
            event: AgentEvent::Delivered {
                item: InboxItemId::from_u128(9),
                what: InboxItem::TeamReverted { change: Seq(41) },
            },
        },
        P::Agent {
            agent: AgentId::from_u128(1),
            event: AgentEvent::WaitOpened(Wait {
                id: WaitId::from_u128(4),
                deadline: at(9),
                deadline_job: JobId::from_u128(5),
            }),
        },
        P::Agent {
            agent: AgentId::from_u128(1),
            event: AgentEvent::Delivered {
                item: InboxItemId::from_u128(10),
                what: InboxItem::NotMerged {
                    task: TaskId::from_u128(3),
                    why: "the project's check command `cargo test` failed (exit 101)".into(),
                },
            },
        },
    ]
}

fn daemon_events() -> Vec<DaemonEvent> {
    use DaemonEvent as D;
    let rates = Rates {
        input: Money::from_dollars(3),
        output: Money::from_dollars(15),
        cache_read: Money::from_micros(300_000),
        cache_write_short: Money::from_micros(3_750_000),
        cache_write_long: Money::from_dollars(6),
    };
    let price = Price {
        rates,
        long_context: Some(LongContext {
            above: 200_000,
            rates,
        }),
    };
    let harness = Harness {
        id: HarnessId::from_u128(1),
        kind: HarnessKind::Custom {
            name: "local".into(),
        },
        support: Support {
            further_turns: true,
            compaction: false,
            context_fill: true,
            permission_hook: false,
            session_resume: false,
            holds_calls: false,
        },
        models: vec![ModelOffer {
            model: ModelName("model-a".into()),
            tier: Tier::Mid,
            context_window: 200_000,
            cache_lifetime: Duration::from_secs(300),
            levels: vec![(Effort::Low, price)],
        }],
        login: Some(Login("/home/b/.claude".into())),
        label: None,
        credential: None,
    };
    let scope = CredentialScope {
        hosts: BTreeSet::from(["api.example.com".to_owned()]),
        commands: BTreeSet::from(["deploy-tool".to_owned()]),
        projects: Projects::Only(BTreeSet::from([ProjectId::from_u128(1)])),
    };
    vec![
        D::MachineAdded(Machine {
            id: MachineId::from_u128(1),
            name: "laptop".into(),
            harnesses: vec![HarnessId::from_u128(1)],
            cap: 8,
            passed_over: Vec::new(),
        }),
        D::MachineCapSet {
            machine: MachineId::from_u128(1),
            cap: 4,
        },
        D::HarnessAdded(harness.clone()),
        D::HarnessUpdated(harness),
        D::MachineHarnessesSet {
            machine: MachineId::from_u128(1),
            harnesses: vec![HarnessId::from_u128(1)],
            passed_over: vec![PassedOver {
                kind: HarnessKind::CodexTerminal,
                why: "no login at /home/b/.codex".into(),
            }],
        },
        D::CoolOffStarted {
            cool_off: CoolOff {
                of: hm(),
                why: ProviderFailure::RateLimited {
                    retry_after: Some(Duration::from_secs(60)),
                },
                until: at(60_000),
            },
            ends: JobId::from_u128(1),
        },
        D::CoolOffEnded(hm()),
        D::HarnessBlocked {
            harness: HarnessId::from_u128(1),
            why: Blocked::KeyRefused,
        },
        D::HarnessBlocked {
            harness: HarnessId::from_u128(1),
            why: Blocked::LoginNeeded,
        },
        D::HarnessBlocked {
            harness: HarnessId::from_u128(1),
            why: Blocked::ProgramMissing,
        },
        D::HarnessStillBlocked {
            harness: HarnessId::from_u128(1),
        },
        D::HarnessUnblocked {
            harness: HarnessId::from_u128(1),
        },
        D::UsageReported {
            account: Account::Login(Login("/home/b/.claude".into())),
            windows: vec![UsageWindow {
                name: "5-hour".into(),
                used: Percent::ALL,
                resets_at: Some(at(3_600_000)),
                models: None,
            }],
            limit: Some("You've hit your 5-hour limit \u{b7} resets 11pm".into()),
            backoff: None,
        },
        // A window that holds back only some of the account's models.
        D::UsageReported {
            account: Account::Login(Login("/home/b/.gemini/antigravity-cli".into())),
            windows: vec![UsageWindow {
                name: "third-party".into(),
                used: Percent::ALL,
                resets_at: Some(at(455_385_000)),
                models: Some(
                    ["claude-opus-5-5", "claude-sonnet-5-5"]
                        .map(|m| ModelName(m.into()))
                        .into(),
                ),
            }],
            limit: Some("\u{26a0} Third-party quota reached. Resets in 126h29m45s.".into()),
            backoff: None,
        },
        // A Gemini key's limit with no reset, held for its second backoff, and a turn that then
        // completed on it.
        D::UsageReported {
            account: Account::Harness(HarnessId::from_u128(2)),
            windows: vec![UsageWindow {
                name: "limit".into(),
                used: Percent::ALL,
                resets_at: Some(at(240_000)),
                models: None,
            }],
            limit: Some("Error 429, Status: RESOURCE_EXHAUSTED".into()),
            backoff: Some(Backoff {
                count: 2,
                lasts: Duration::from_secs(240),
            }),
        },
        D::BackoffReset {
            account: Account::Harness(HarnessId::from_u128(2)),
        },
        D::WindowReset {
            account: Account::Login(Login("/home/b/.claude".into())),
            window: "5-hour".into(),
        },
        D::CredentialAdded(Credential {
            reference: CredentialRef::from_u128(1),
            name: "Stripe".into(),
            scope: scope.clone(),
            vault: None,
        }),
        D::CredentialReplaced {
            credential: CredentialRef::from_u128(1),
        },
        D::CredentialScopeSet {
            credential: CredentialRef::from_u128(1),
            scope,
        },
        D::CredentialRemoved {
            credential: CredentialRef::from_u128(1),
        },
        D::ProjectAdded {
            project: ProjectId::from_u128(1),
        },
        D::ProjectArchived {
            project: ProjectId::from_u128(1),
        },
        D::ProjectUnarchived {
            project: ProjectId::from_u128(1),
        },
        D::ProjectDeleted {
            project: ProjectId::from_u128(1),
        },
        D::SettingChanged(DaemonSetting::StallTimeout(Duration::from_secs(600))),
        D::SettingChanged(DaemonSetting::UpgradeWait(Duration::from_secs(1200))),
        D::Upgrade(Upgrade::Pending {
            build: "0123456789ab".into(),
        }),
        D::Upgrade(Upgrade::Draining { turns: 2 }),
        D::Upgrade(Upgrade::Started {
            from: "0123456789ab".into(),
            to: "ba9876543210".into(),
        }),
        D::SettingChanged(DaemonSetting::TerminalDriversPerLogin(1)),
        D::SettingChanged(DaemonSetting::ProjectsRoot("/home/b/code".into())),
        D::SettingChanged(DaemonSetting::DecisionModel(Some(DecisionModel {
            provider: DecisionProvider::OpenAi,
            credential: CredentialRef::from_u128(2),
        }))),
        D::SettingChanged(DaemonSetting::DecisionModel(None)),
        D::SettingChanged(DaemonSetting::DecisionThreshold(Percent::new(80).unwrap())),
        D::SettingChanged(DaemonSetting::DesktopNotifications(false)),
        D::JobScheduled(Job {
            id: JobId::from_u128(1),
            when: Schedule::Once { at: at(60_000) },
            does: DaemonJob::EndCoolOff(hm()),
        }),
        D::Job {
            job: JobId::from_u128(1),
            event: JobEvent::Fired { at: at(60_000) },
        },
    ]
}

/// Names each variant, exhaustively, so adding a variant without a sample above fails to compile
/// here.
fn project_variant(e: &ProjectEvent) -> &'static str {
    use ProjectEvent as P;
    match e {
        P::Created { .. } => "Created",
        P::CodeDirSet { .. } => "CodeDirSet",
        P::Opened(_) => "Opened",
        P::Renamed(_) => "Renamed",
        P::SettingChanged(_) => "SettingChanged",
        P::PreviewSet { .. } => "PreviewSet",
        P::AgentAdded(_) => "AgentAdded",
        P::Agent { .. } => "Agent",
        P::DriverStarted(_) => "DriverStarted",
        P::Driver { .. } => "Driver",
        P::ProcessStarted(_) => "ProcessStarted",
        P::PortExposed { .. } => "PortExposed",
        P::ProcessStopped { .. } => "ProcessStopped",
        P::Checkpointed { .. } => "Checkpointed",
        P::BuildOutputMeasured { .. } => "BuildOutputMeasured",
        P::BuildOutputRemoved { .. } => "BuildOutputRemoved",
        P::BuildOutputKept { .. } => "BuildOutputKept",
        P::BranchRefreshed { .. } => "BranchRefreshed",
        P::OneOffCalled(_) => "OneOffCalled",
        P::ChiefRated(_) => "ChiefRated",
        P::Charged(_) => "Charged",
        P::BudgetReached(_) => "BudgetReached",
        P::BuilderNotice { .. } => "BuilderNotice",
        P::BuilderTaskEdited { .. } => "BuilderTaskEdited",
        P::TaskOpened { .. } => "TaskOpened",
        P::Task { .. } => "Task",
        P::Commented(_) => "Commented",
        P::MergePrepared { .. } => "MergePrepared",
        P::Checked(_) => "Checked",
        P::AfterMergeStarted(_) => "AfterMergeStarted",
        P::AfterMergeFinished { .. } => "AfterMergeFinished",
        P::MergeApproved { .. } => "MergeApproved",
        P::MergeRemade(_) => "MergeRemade",
        P::MessageSent(_) => "MessageSent",
        P::ChatPickSet(_) => "ChatPickSet",
        P::JobScheduled(_) => "JobScheduled",
        P::Job { .. } => "Job",
        P::ActionProposed(_) => "ActionProposed",
        P::RoutineEgress(_) => "RoutineEgress",
        P::Action { .. } => "Action",
        P::SpecWritten(_) => "SpecWritten",
        P::FileAdded(_) => "FileAdded",
        P::FileRemoved { .. } => "FileRemoved",
        P::MemoryWritten { .. } => "MemoryWritten",
        P::NoteRead { .. } => "NoteRead",
        P::SkillLoaded { .. } => "SkillLoaded",
        P::ScratchWritten { .. } => "ScratchWritten",
        P::ScratchUpdated { .. } => "ScratchUpdated",
        P::ScratchPruned { .. } => "ScratchPruned",
        P::ScratchPromoted { .. } => "ScratchPromoted",
        P::SkillCommitted { .. } => "SkillCommitted",
        P::MemoryCompacted { .. } => "MemoryCompacted",
        P::CredentialUsed(_) => "CredentialUsed",
        P::ObjectiveSet { .. } => "ObjectiveSet",
        P::ObjectiveCleared => "ObjectiveCleared",
        P::RoundOpened(_) => "RoundOpened",
        P::Round { .. } => "Round",
        P::ReflectionStarted(_) => "ReflectionStarted",
        P::Paused => "Paused",
        P::Resumed => "Resumed",
        P::Stopped(_) => "Stopped",
        P::StartedAgain { .. } => "StartedAgain",
        P::TeamChanged(_) => "TeamChanged",
        P::AccessGranted(_) => "AccessGranted",
        P::AccessRevoked { .. } => "AccessRevoked",
        P::SpecDocumentWritten(_) => "SpecDocumentWritten",
        P::SpecDocumentRemoved { .. } => "SpecDocumentRemoved",
        P::SpecificationWritten(_) => "SpecificationWritten",
        P::SpecificationRemoved { .. } => "SpecificationRemoved",
        P::SpecificationReordered { .. } => "SpecificationReordered",
        P::CodebaseAdded(_) => "CodebaseAdded",
        P::CodebaseRemoved { .. } => "CodebaseRemoved",
        P::BranchCreated(_) => "BranchCreated",
        P::BranchUpdated { .. } => "BranchUpdated",
        P::CommitRecorded(_) => "CommitRecorded",
        P::EnvironmentAdded(_) => "EnvironmentAdded",
        P::EnvironmentUpdated(_) => "EnvironmentUpdated",
        P::EnvironmentRemoved { .. } => "EnvironmentRemoved",
        P::EnvironmentHttpConfigured { .. } => "EnvironmentHttpConfigured",
        P::EnvironmentHttpReconciled { .. } => "EnvironmentHttpReconciled",
        P::EvidenceRecorded(_) => "EvidenceRecorded",
        P::EvidenceRemoved { .. } => "EvidenceRemoved",
        P::Removed { .. } => "Removed",
    }
}

fn daemon_variant(e: &DaemonEvent) -> &'static str {
    use DaemonEvent as D;
    match e {
        D::MachineAdded(_) => "MachineAdded",
        D::MachineCapSet { .. } => "MachineCapSet",
        D::MachineHarnessesSet { .. } => "MachineHarnessesSet",
        D::HarnessAdded(_) => "HarnessAdded",
        D::HarnessUpdated(_) => "HarnessUpdated",
        D::CoolOffStarted { .. } => "CoolOffStarted",
        D::CoolOffEnded(_) => "CoolOffEnded",
        D::HarnessBlocked { .. } => "HarnessBlocked",
        D::HarnessUnblocked { .. } => "HarnessUnblocked",
        D::HarnessStillBlocked { .. } => "HarnessStillBlocked",
        D::UsageReported { .. } => "UsageReported",
        D::BackoffReset { .. } => "BackoffReset",
        D::WindowReset { .. } => "WindowReset",
        D::CredentialAdded(_) => "CredentialAdded",
        D::CredentialReplaced { .. } => "CredentialReplaced",
        D::CredentialScopeSet { .. } => "CredentialScopeSet",
        D::CredentialRemoved { .. } => "CredentialRemoved",
        D::ProjectAdded { .. } => "ProjectAdded",
        D::ProjectArchived { .. } => "ProjectArchived",
        D::ProjectUnarchived { .. } => "ProjectUnarchived",
        D::ProjectDeleted { .. } => "ProjectDeleted",
        D::SettingChanged(_) => "SettingChanged",
        D::JobScheduled(_) => "JobScheduled",
        D::Job { .. } => "Job",
        D::Upgrade(_) => "Upgrade",
    }
}

fn round_trip<E>(events: &[E], variant: fn(&E) -> &'static str, expected_variants: usize)
where
    E: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug + Clone,
{
    let names: BTreeSet<_> = events.iter().map(variant).collect();
    assert_eq!(names.len(), expected_variants, "a variant has no sample");
    for (i, event) in events.iter().enumerate() {
        let envelope = Envelope {
            seq: Seq(i as u64 + 1),
            at: at(1_000),
            by: Actor::Daemon,
            event: event.clone(),
        };
        let json = serde_json::to_string(&envelope).unwrap();
        let back: Envelope<E> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, envelope, "{json}");
    }
}

#[test]
fn every_project_event_round_trips() {
    round_trip(&project_events(), project_variant, 83);
}

#[test]
fn only_the_builder_may_add_an_environment_with_http() {
    use x100_core::environment::{
        Environment, EnvironmentKind, EnvironmentPurpose, EnvironmentStatus,
        http::{ConfiguredHttp, HttpCapability},
    };
    use x100_core::fold::ProjectState;
    let f = x100_core::testing::fernleaf();
    let mut state = ProjectState::fold(&f.log).unwrap();
    let env = Environment {
        id: EnvironmentId::from_u128(43),
        name: "Production HTTP".into(),
        kind: EnvironmentKind::Local {
            machine: None,
            workdir: None,
        },
        purpose: EnvironmentPurpose::Production,
        status: EnvironmentStatus::Active,
        url: None,
        http: Some(ConfiguredHttp {
            revision: Seq(1),
            config: HttpCapability {
                base_url: "https://example.test".into(),
                ..Default::default()
            },
        }),
    };
    let event = Envelope {
        seq: Seq(state.seq().unwrap().0 + 1),
        at: f.log.last().unwrap().at,
        by: Actor::Agent(f.ceo),
        event: ProjectEvent::EnvironmentAdded(env.clone()),
    };
    assert!(state.apply(&event).is_err());
    assert!(state.environment(env.id).is_none());
    state
        .apply(&Envelope {
            by: Actor::Builder,
            ..event.clone()
        })
        .unwrap();
    assert_eq!(
        state
            .environment(env.id)
            .unwrap()
            .http
            .as_ref()
            .unwrap()
            .revision,
        event.seq
    );
}

#[test]
fn every_daemon_event_round_trips() {
    round_trip(&daemon_events(), daemon_variant, 25);
}

/// A project's log outlives the build that wrote it: a report recorded before recordings existed
/// has no `shown`, and must still fold.
#[test]
fn a_report_stored_without_recordings_still_reads() {
    let stored = r#"{"outcome":"completed","summary":"Built the page."}"#;
    let report: x100_core::task::Report = serde_json::from_str(stored).expect("an older report");
    assert_eq!(report.shown, x100_core::evidence::Shown::Nothing);
    assert_eq!(report.summary, "Built the page.");
}

/// A harness recorded before catalogues stated tiers reads as mid tier, and a key's use recorded
/// when every use had a driver still reads with its driver.
#[test]
fn a_model_stored_without_a_tier_and_a_use_stored_with_a_driver_still_read() {
    let stored = r#"{"model":"m","context_window":1000,"cache_lifetime":{"secs":300,"nanos":0},
        "levels":[]}"#;
    let offer: ModelOffer = serde_json::from_str(stored).expect("an older model");
    assert_eq!(offer.tier, Tier::Mid);
    let driver = DriverId::from_u128(2);
    let used = CredentialUse {
        credential: CredentialRef::from_u128(1),
        agent: AgentId::from_u128(1),
        driver: Some(driver),
        via: Via::Proxy {
            host: "api.example.com".into(),
        },
        outcome: UseOutcome::Injected,
    };
    let stored = format!(
        r#"{{"credential":"{}","agent":"{}","driver":"{driver}","via":{{"proxy":{{"host":"api.example.com"}}}},"outcome":"injected"}}"#,
        used.credential, used.agent
    );
    let read: CredentialUse = serde_json::from_str(&stored).expect("an older use");
    assert_eq!(read, used);
}

/// A chat pick stored before subagents could be fixed to it reads as not fixing them, and one
/// that does not fix them is stored as it was before; a pick with no model fixes nothing.
#[test]
fn a_chat_pick_without_the_flag_reads_as_subagents_free() {
    use x100_core::message::ChatPick;
    let old: ChatPick = serde_json::from_str(r#"{"model":"claude-opus-5-5","effort":"high"}"#)
        .expect("an older pick reads");
    assert!(!old.fix_subagents);
    assert_eq!(
        serde_json::to_string(&old).unwrap(),
        r#"{"model":"claude-opus-5-5","effort":"high"}"#
    );
    let fixed = ChatPick {
        fix_subagents: true,
        ..old.clone()
    };
    assert_eq!(
        serde_json::to_string(&fixed).unwrap(),
        r#"{"model":"claude-opus-5-5","effort":"high","fix_subagents":true}"#
    );
    assert_eq!(fixed.fixed_model(), old.model.as_ref());
    let effort_only = ChatPick {
        model: None,
        fix_subagents: true,
        ..old
    }
    .normalized()
    .expect("an effort alone is a pick");
    assert!(!effort_only.fix_subagents, "no model, nothing to fix to");
    assert_eq!(effort_only.fixed_model(), None);
}
