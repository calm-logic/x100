use std::collections::BTreeSet;
use std::fmt::Debug;
use std::time::Duration;

use serde_json::Value;
use x100_core::action::{AskMeAbout, Decision};
use x100_core::comment::Target;
use x100_core::credential::{CredentialScope, Projects};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::Envelope;
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::git::CommitId;
use x100_core::id::*;
use x100_core::inbox::InboxItem;
use x100_core::integration::{
    GitHubConnection, GitHubWay, HomeboxConnection, HomeboxLink, HomeboxWay,
};
use x100_core::money::{Money, Percent};
use x100_core::party::Party;
use x100_core::project::{SettingChange, Settings};
use x100_core::settings::DaemonSetting;
use x100_core::skill::{SkillName, SkillOrigin, SkillScope, SkillVersion};
use x100_core::terminal::{Chunk, ChunkKind, TermPos};
use x100_core::testing::fernleaf;
use x100_core::thread::{
    ActionBrief, ActionStep, Capture, ItemBody, Pos, Slice, Step, ThreadInfo, ThreadItem,
    ThreadKey, ThreadKind, ThreadState, Visibility,
};
use x100_core::time::Timestamp;
use x100_core::wait::Wait;
use x100_proto::*;

pub struct Sample {
    pub name: &'static str,
    pub params: Value,
    pub result: Value,
}

const T0: u64 = 1_794_387_600_000;

pub fn id<T>(make: fn(Ulid) -> T, n: u64) -> T {
    make(Ulid::from_parts(T0, u128::from(n)))
}

pub fn at(secs: u64) -> Timestamp {
    Timestamp::from_millis(T0 + secs * 1000)
}

fn s<M>(params: M, result: M::Result) -> Sample
where
    M: Method + Clone + PartialEq + Debug,
    M::Result: Clone + PartialEq + Debug,
    Call: From<M>,
{
    let call = Call::from(params.clone());
    assert_eq!(call.method(), M::NAME);
    let request = Message::Request(Request {
        id: Id::Number(7),
        call: call.clone(),
    });
    let line = request.to_line();
    assert!(!line.contains('\n'), "{} is not one line", M::NAME);
    assert_eq!(Message::parse(&line), Ok(request), "{} params", M::NAME);

    let response = Response::ok::<M>(Id::Number(7), &result);
    let line = Message::Response(response.clone()).to_line();
    assert!(!line.contains('\n'));
    let Ok(Message::Response(back)) = Message::parse(&line) else {
        panic!("{} response did not parse", M::NAME);
    };
    assert_eq!(back, response);
    assert_eq!(
        back.into_result::<M>().unwrap(),
        result,
        "{} result",
        M::NAME
    );

    Sample {
        name: M::NAME,
        params: call.params(),
        result: serde_json::to_value(&result).unwrap(),
    }
}

pub fn scope() -> CredentialScope {
    CredentialScope {
        hosts: BTreeSet::from(["api.stripe.com".to_owned()]),
        commands: BTreeSet::from(["stripe".to_owned()]),
        projects: Projects::Only(BTreeSet::from([id(ProjectId::new, 1)])),
    }
}

pub fn file_ref() -> FileRef {
    FileRef {
        id: id(FileId::new, 3),
        name: "sketch.png".into(),
        media_type: "image/png".into(),
        size: 48_213,
        hash: ContentHash(
            "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824".into(),
        ),
        added_by: Party::Builder,
        attached_to: None,
        evidence: None,
    }
}

pub fn settings() -> Settings {
    Settings {
        effort: EffortRange::FULL,
        ask_me_about: AskMeAbout::HighRiskOnly,
        budget: Money::from_dollars(50),

        review: Default::default(),
        sandbox: Default::default(),

        remote_repo: false,
        specs: true,
        spec_dir: "specs".into(),
        max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
        max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
        after_merge: None,
        reflection: Default::default(),
        allowed: BTreeSet::from([id(HarnessId::new, 2)]),
    }
}

pub fn small_project() -> ProjectState {
    ProjectState::fold(&fernleaf().log[..1]).unwrap()
}

pub fn project_events(n: usize) -> Vec<Envelope<x100_core::event::ProjectEvent>> {
    fernleaf().log[..n].to_vec()
}

fn homebox() -> HomeboxConnection {
    HomeboxConnection {
        way: HomeboxWay::Local,
        address: "http://127.0.0.1:7765".into(),
        credential: id(CredentialRef::new, 8),
        primary_domain: Some("box.example.com".into()),
        github_accounts: vec!["ada".into()],
    }
}

fn link() -> HomeboxLink {
    HomeboxLink {
        instance: "http://127.0.0.1:7765".into(),
        repo_full_name: "ada/fernleaf".into(),
        project_id: "12".into(),
        project_name: "fernleaf".into(),
        environment: "production".into(),
    }
}

pub fn samples() -> Vec<Sample> {
    let prj = id(ProjectId::new, 1);
    let agt = id(AgentId::new, 2);
    let drv = x100_core::run::Lease::first(id(x100_core::id::RunId::new, 4));
    let tsk = id(TaskId::new, 5);
    let msg = id(MessageId::new, 6);
    let fil = id(FileId::new, 3);
    let reference = id(CredentialRef::new, 8);
    let low_high = EffortRange::new(Effort::Low, Effort::High).unwrap();
    let job = id(JobId::new, 9);
    let action = id(ActionId::new, 10);
    let wait = Wait {
        id: id(WaitId::new, 11),
        deadline: at(86_400),
        deadline_job: job,
    };

    vec![
        s(
            Hello {
                client: "x100-app".into(),
                protocol: 3,
                build: "3f9a1c2e5d4b".into(),
                replace_if_idle: false,
            },
            Welcome {
                protocol: 3,
                build: "3f9a1c2e5d4b".into(),
                pid: 4242,
                replacing: false,
                busy: None,
            },
        ),
        s(
            Subscribe { resume: None },
            Subscribed {
                subscription: SubscriptionId(1),
                snapshot: Some(Snapshot {
                    daemon: DaemonState::default(),
                    projects: [(prj, small_project())].into(),
                }),
            },
        ),
        s(
            Unsubscribe {
                subscription: SubscriptionId(1),
            },
            Done {},
        ),
        s(
            ReadLog {
                log: LogId::Project(prj),
                page: Page::NewestFirst {
                    before: None,
                    limit: 2,
                },
            },
            LogPage::Project {
                events: project_events(2),
            },
        ),
        s(
            ListThreads {
                project: prj,
                agent: Some(agt),
                task: None,
            },
            ThreadList {
                threads: vec![thread_info(false), thread_info(true)],
            },
        ),
        s(ListRuns { project: prj }, RunList { runs: run_rows() }),
        s(
            SearchThreads {
                project: prj,
                filter: Default::default(),
            },
            ThreadMatches {
                passages: vec![],
                continuation: None,
                runs: vec![],
            },
        ),
        s(
            ReadThread {
                project: prj,
                thread: x100_core::thread::ThreadAddress::Run(ThreadKey::run(agt, drv.run)),
                after: Some(Pos(40)),
                limit: 100,
            },
            ThreadPage {
                info: Some(thread_info(false)),
                slice: Slice {
                    rows: vec![
                        sample_item(
                            agt,
                            drv,
                            Pos(41),
                            at(30),
                            "msg_41",
                            ItemBody::Thinking {
                                text: "Reading the migration first.".into(),
                            },
                        ),
                        sample_item(
                            agt,
                            drv,
                            Pos(42),
                            at(31),
                            "action:57",
                            ItemBody::Action {
                                action: id(ActionId::new, 6),
                                brief: ActionBrief {
                                    kind: "command".into(),
                                    text: "cargo test".into(),
                                },
                                steps: vec![ActionStep {
                                    at: at(31),
                                    step: Step::Held,
                                }],
                            },
                        ),
                    ],
                    cursor: Some(Pos(42)),
                    more: false,
                },
            },
        ),
        s(
            OpenNeeds { project: prj },
            NeedList {
                needs: vec![
                    x100_core::need::Need::open(x100_core::fold::Waiting {
                        kind: x100_core::fold::WaitingKind::Stopped {
                            target: x100_core::control::StopTarget::Agent(agt),
                        },
                        since: at(30),
                    })
                    .item("need:3".into())
                    .into_stored(Pos(57)),
                ],
            },
        ),
        s(
            SubscribeThread {
                project: prj,
                thread: x100_core::thread::ThreadAddress::Run(
                    ThreadKey::run(agt, drv.run).child("toolu_01"),
                ),
                after: None,
            },
            ThreadSubscribed {
                subscription: SubscriptionId(4),
                info: Some(thread_info(true)),
            },
        ),
        s(
            ReadTerminal {
                project: prj,
                run: drv.run,
                generation: Some(drv.generation),
                after: None,
                limit: 100,
            },
            TerminalPage {
                chunks: vec![
                    PositionedChunk {
                        position: TermPos(1),
                        chunk: Chunk {
                            at: at(30),
                            what: ChunkKind::Resize {
                                cols: 120,
                                rows: 40,
                            },
                        },
                    },
                    PositionedChunk {
                        position: TermPos(2),
                        chunk: Chunk {
                            at: at(30),
                            what: ChunkKind::Output {
                                bytes: Bytes(b"\x1b[?1049h\x1b[2J$ ".to_vec()),
                            },
                        },
                    },
                ],
            },
        ),
        s(
            SubscribeTerminal {
                project: prj,
                run: drv.run,
                generation: None,
                after: Some(TermPos(2)),
            },
            TerminalSubscribed {
                subscription: SubscriptionId(3),
            },
        ),
        s(
            ResizeTerminal {
                project: prj,
                run: drv.run,
                cols: 104,
                rows: 48,
            },
            Done {},
        ),
        s(GetDaemon {}, DaemonState::default()),
        s(
            SetDaemonSetting {
                setting: DaemonSetting::StallTimeout(Duration::from_secs(600)),
            },
            Done {},
        ),
        s(
            SetClock {
                at: Timestamp::from_millis(1_794_391_200_000),
            },
            Done {},
        ),
        s(
            SetMachineCap {
                machine: id(MachineId::new, 12),
                cap: 8,
            },
            Done {},
        ),
        s(
            GetRoom {},
            MachineRoom {
                machine: id(MachineId::new, 12),
                room: Some(x100_core::capacity::Room {
                    memory_free: x100_core::capacity::ByteCount::gib(12),
                    memory_total: x100_core::capacity::ByteCount::gib(32),
                    disk_free: x100_core::capacity::ByteCount::gib(310),
                    disk_total: x100_core::capacity::ByteCount::gib(1000),
                }),
                live: 5,
            },
        ),
        s(
            RescanHarnesses {},
            Rescanned {
                harnesses: vec![id(HarnessId::new, 2), id(HarnessId::new, 13)],
            },
        ),
        s(
            ReleaseWindow {
                account: x100_core::capacity::Account::Login(x100_core::harness::Login(
                    "/home/ada/.claude".into(),
                )),
                window: "7-day".into(),
            },
            WindowReleased {
                used: Percent::ALL,
                resets_at: Some(x100_core::time::Timestamp::from_millis(1_796_101_200_000)),
                limit: Some(
                    "Waiting for connection: Login 7-day usage limit 100%, resets Dec 1, 1am"
                        .into(),
                ),
            },
        ),
        s(
            ConnectHarness {
                provider: x100_core::harness::HarnessProvider::ClaudeCode,
                label: Some("Work Max".into()),
                auth: ConnectAuth::Login {
                    dir: "/home/ada/.claude-work".into(),
                },
            },
            HarnessConnected {
                harness: id(HarnessId::new, 13),
            },
        ),
        s(
            DisconnectHarness {
                harness: id(HarnessId::new, 13),
            },
            Done {},
        ),
        s(
            AddCredential {
                name: "Stripe test key".into(),
                value: Secret::new("sk_test_not_a_real_key"),
                scope: scope(),
                vault: x100_core::credential::VaultScope::Global,
            },
            CredentialAdded {
                credential: reference,
            },
        ),
        s(
            ReplaceCredential {
                credential: reference,
                value: Secret::new("sk_test_another_not_real"),
            },
            Done {},
        ),
        s(
            ScopeCredential {
                credential: reference,
                scope: scope(),
            },
            Done {},
        ),
        s(
            RemoveCredential {
                credential: reference,
            },
            Done {},
        ),
        s(
            ConnectDecisionModel {
                provider: x100_core::decision::DecisionProvider::Jev,
                key: Secret::new("ts_not_a_real_key_0000"),
            },
            DecisionModelConnected {
                credential: reference,
            },
        ),
        s(
            DisconnectDecisionModel {
                provider: Some(x100_core::decision::DecisionProvider::Jev),
            },
            Done {},
        ),
        s(
            SetDecisionModelEnabled {
                provider: x100_core::decision::DecisionProvider::Jev,
                enabled: false,
            },
            Done {},
        ),
        s(
            ListIntegrations {},
            IntegrationList {
                gitlab: GitLabStatus::default(),
                homebox: HomeboxStatus {
                    connected: Some(homebox()),
                    local: Some("http://127.0.0.1:7765".into()),
                    default_way: HomeboxWay::Local,
                },
                github: GitHubStatus {
                    connected: Some(GitHubConnection {
                        way: GitHubWay::LocalGh,
                        account: "ada".into(),
                    }),
                    ways: vec![GitHubMethod::LocalGh],
                    default_way: Some(GitHubMethod::LocalGh),
                },
            },
        ),
        s(
            ConnectHomebox::Address {
                address: "https://homebox.example.com".into(),
                key: Secret::new("hbk_not_a_real_key_0000"),
            },
            HomeboxConnected {
                connection: HomeboxConnection {
                    way: HomeboxWay::Address,
                    address: "https://homebox.example.com".into(),
                    ..homebox()
                },
            },
        ),
        s(ConnectGitLab {}, Done {}),
        s(
            ConnectGitHub {
                way: GitHubMethod::DeviceFlow,
            },
            GitHubConnecting::Approve {
                user_code: "WDJB-MJHT".into(),
                verification_uri: "https://github.com/login/device".into(),
            },
        ),
        s(
            DisconnectIntegration {
                integration: Integration::GitHub,
            },
            Done {},
        ),
        s(
            ListHomeboxProjects {},
            HomeboxProjects {
                projects: vec![HomeboxProject {
                    name: "fernleaf".into(),
                    repo_full_name: "ada/fernleaf".into(),
                    managed: true,
                    environments: vec!["production".into(), "dev".into()],
                }],
            },
        ),
        s(
            ListProjects {},
            ProjectList {
                projects: vec![ProjectSummary {
                    project: prj,
                    name: Some("Fernleaf".into()),
                    dir: Some("/home/ada/x100/fernleaf".into()),
                    live: true,
                    agents: 4,
                    archived: false,
                }],
            },
        ),
        s(GetProject { project: prj }, small_project()),
        s(
            CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: Some(settings()),
            },
            ProjectCreated { project: prj },
        ),
        s(
            RenameProject {
                project: prj,
                name: "Fernleaf Shop".into(),
            },
            Done {},
        ),
        s(
            ArchiveProject {
                project: prj,
                archived: true,
            },
            Done {},
        ),
        s(
            DeleteProject {
                project: prj,
                delete_remote_infra: false,
                delete_remote_repo: false,
            },
            Done {},
        ),
        s(
            ChangeProjectSetting {
                project: prj,
                change: SettingChange::Effort(low_high),
            },
            Done {},
        ),
        s(
            SetEnvironmentHttp {
                project: prj,
                environment: EnvironmentId::local(),
                expected_revision: None,
                capability: None,
            },
            Done {},
        ),
        s(
            ReconcileEnvironmentHttp {
                project: prj,
                operation: ActionId::from_u128(1),
            },
            Done {},
        ),
        s(
            LinkHomebox {
                project: prj,
                homebox_project: "fernleaf".into(),
                environment: None,
            },
            HomeboxLinked { link: link() },
        ),
        s(UnlinkHomebox { project: prj }, Done {}),
        s(
            DeployProject {
                project: prj,
                environment: None,
            },
            ProjectDeployed {
                address: Some("https://fernleaf.box.example.com".into()),
                commit: "4b825dc642cb6eb9a060e54bf8d69288fbee4904".into(),
            },
        ),
        s(
            StartPreview { project: prj },
            PreviewStarted {
                url: "http://127.0.0.1:41234".into(),
            },
        ),
        s(StopPreview { project: prj }, Done {}),
        s(
            RunAfterMerge { project: prj },
            AfterMergeRunning {
                commit: x100_core::git::CommitId("4b825dc642cb6eb9a060e54bf8d69288fbee4904".into()),
            },
        ),
        s(Reflect { project: prj }, Reflecting { task: tsk }),
        s(PauseProject { project: prj }, Done {}),
        s(ResumeProject { project: prj }, Done {}),
        s(
            StopWork {
                project: prj,
                target: x100_core::control::StopTarget::Task(tsk),
            },
            Done {},
        ),
        s(
            StartWorkAgain {
                project: prj,
                target: x100_core::control::StopTarget::Agent(agt),
            },
            Done {},
        ),
        s(StopEverything {}, Done {}),
        s(
            SendChat {
                project: prj,
                body: "Use the green from the sketch.".into(),
                attachments: vec![],
                in_reply_to: Some(msg),
                pick: None,
            },
            ChatSent {
                message: msg,
                granted: vec!["/home/b/photos".into()],
            },
        ),
        s(
            RevokeAccess {
                project: prj,
                path: "/home/b/photos".into(),
            },
            Done {},
        ),
        s(
            PostComment {
                project: prj,
                on: Target::Task(tsk),
                body: "Keep the links in one row.".into(),
                in_reply_to: Some(CommentId::from_u128(1)),
                at: Some(x100_core::comment::LineRef {
                    file: "web/footer.html".into(),
                    line: 12,
                    commit: CommitId("9f2c4e1a7b3d5f6091a2b3c4d5e6f708192a3b4c".into()),
                    removed: true,
                }),
                evidence: Vec::new(),
            },
            CommentPosted {
                comment: CommentId::from_u128(2),
                evidence: Vec::new(),
            },
        ),
        s(
            ReadMergeDiff {
                project: prj,
                task: tsk,
                page: 0,
            },
            merge_diff(tsk),
        ),
        s(
            SendBackMerge {
                project: prj,
                task: tsk,
                note: "Keep the footer to one row.".into(),
            },
            Done {},
        ),
        s(
            CheckAgain {
                project: prj,
                task: tsk,
            },
            Done {},
        ),
        s(
            UpdateTasks {
                project: prj,
                items: vec![serde_json::json!({"task":tsk,"ask":"Save edits."})],
            },
            vec![TaskEditResult::Applied(
                x100_core::builder_edit::EditedTask {
                    task: tsk,
                    number: 1,
                    revision: 10,
                },
            )],
        ),
        s(
            ListSpecs { project: prj },
            x100_core::spec::listed(
                "specs",
                Some(x100_core::git::CommitId("9f2c".repeat(10))),
                [(
                    "specs/product.md".to_owned(),
                    "# Product\n\n## PRD-12: Save edits\nEach edit is kept.\n".to_owned(),
                )],
                [
                    (
                        tsk,
                        &x100_core::spec::SpecLink::parse("specs/product.md#prd-12").unwrap(),
                    ),
                    (
                        tsk,
                        &x100_core::spec::SpecLink::parse("specs/product.md#undo").unwrap(),
                    ),
                ],
            ),
        ),
        s(
            ReadSpec {
                project: prj,
                path: "specs/product.md".into(),
            },
            x100_core::spec::SpecText {
                path: "specs/product.md".into(),
                commit: x100_core::git::CommitId("9f2c".repeat(10)),
                text: "# Product\n\n## PRD-12: Save edits\nEach edit is kept.\n".into(),
            },
        ),
        s(
            CreateTasks {
                project: prj,
                items: vec![serde_json::json!({"request_id":"edit-001","title":"Save edits"})],
            },
            vec![TaskEditResult::Applied(
                x100_core::builder_edit::EditedTask {
                    task: tsk,
                    number: 1,
                    revision: 8,
                },
            )],
        ),
        s(
            ChangeTaskSize {
                project: prj,
                task: tsk,
                size: x100_core::size::Size::new(4).unwrap(),
                why: "The check is slow and two areas are touched.".into(),
            },
            Done {},
        ),
        s(
            ReviewReport {
                project: prj,
                task: tsk,
                verdict: ReportVerdict::Cancel {
                    reason: "Superseded by the new brief.".into(),
                },
            },
            Done {},
        ),
        s(
            LookAgain {
                project: prj,
                task: tsk,
                note: "The dev server is up again on port 5173.".into(),
            },
            Done {},
        ),
        s(
            ReadTaskSeries {
                project: prj,
                range: x100_core::task_history::Range::Day,
                bucket_ms: Some(12 * 3_600_000),
                filter: x100_core::task_search::TaskFilter {
                    assignee: vec!["Tech".into()],
                    level: vec![x100_core::task::Level::Story],
                    ..Default::default()
                },
            },
            x100_core::task_history::Series {
                range: x100_core::task_history::Range::Day,
                bucket_ms: 12 * 3_600_000,
                buckets: vec![
                    x100_core::task_history::Bucket {
                        start: Timestamp::from_millis(1_764_460_800_000),
                        end: Timestamp::from_millis(1_764_504_000_000),
                        counts: vec![x100_core::task_history::Count {
                            status: x100_core::task_search::TaskStatus::Open,
                            tasks: 3,
                        }],
                    },
                    x100_core::task_history::Bucket {
                        start: Timestamp::from_millis(1_764_504_000_000),
                        end: Timestamp::from_millis(1_764_547_200_000),
                        counts: vec![
                            x100_core::task_history::Count {
                                status: x100_core::task_search::TaskStatus::Open,
                                tasks: 1,
                            },
                            x100_core::task_history::Count {
                                status: x100_core::task_search::TaskStatus::InProgress,
                                tasks: 1,
                            },
                            x100_core::task_history::Count {
                                status: x100_core::task_search::TaskStatus::Done,
                                tasks: 1,
                            },
                        ],
                    },
                ],
            },
        ),
        s(
            ReadTaskTimes { project: prj },
            TaskTimesList {
                tasks: vec![x100_core::task_history::TaskTimes {
                    task: tsk,
                    opened: Timestamp::from_millis(1_764_460_800_000),
                    started: Some(Timestamp::from_millis(1_764_461_400_000)),
                    reported: Some(Timestamp::from_millis(1_764_468_000_000)),
                    finished: None,
                }],
                now: Timestamp::from_millis(1_764_547_200_000),
            },
        ),
        s(
            TaskThroughput {
                project: prj,
                range: x100_core::task_history::throughput::Range {
                    bucket: x100_core::task_history::throughput::Bucket::Day,
                    from: Some(Timestamp::from_millis(1_796_083_200_000)),
                    to: Some(Timestamp::from_millis(1_796_256_000_000)),
                },
                filter: x100_core::task_search::TaskFilter {
                    under: Some("T-004".into()),
                    ..Default::default()
                },
            },
            {
                use x100_core::task_history::throughput::{Bucket, Row, Throughput, Totals};
                let day = |n: u64| Timestamp::from_millis(1_796_083_200_000 + n * 86_400_000);
                Throughput {
                    bucket: Bucket::Day,
                    from: day(0),
                    to: day(2),
                    rows: vec![
                        Row {
                            start: day(0),
                            opened: 4,
                            done: 1,
                            cancelled: 1,
                            reflections_closed: 1,
                            open_at_end: 1,
                        },
                        Row {
                            start: day(1),
                            opened: 2,
                            done: 2,
                            cancelled: 2,
                            reflections_closed: 0,
                            open_at_end: 0,
                        },
                    ],
                    totals: Totals {
                        opened: 6,
                        done: 3,
                        cancelled: 3,
                        reflections_closed: 1,
                        open_at_start: 0,
                        open_at_end: 0,
                    },
                }
            },
        ),
        s(
            UploadFile {
                project: prj,
                name: "sketch.png".into(),
                media_type: "image/png".into(),
                data: Bytes(b"\x89PNG not really".to_vec()),
            },
            FileUploaded { file: file_ref() },
        ),
        s(
            ReadFile {
                project: prj,
                file: fil,
            },
            FileContent {
                file: file_ref(),
                data: Bytes(b"\x89PNG not really".to_vec()),
            },
        ),
        s(
            RemoveFile {
                project: prj,
                file: fil,
            },
            Done {},
        ),
        s(CancelJob { project: prj, job }, Done {}),
        s(
            DecideAction {
                project: prj,
                action,
                decision: Decision::Approved,
            },
            Done {},
        ),
        s(
            SteerAgent {
                project: prj,
                agent: agt,
                body: "Check the new copy.".into(),
                attachments: vec![],
            },
            Done {},
        ),
        s(
            ReadInbox {
                project: prj,
                agent: agt,
            },
            Inbox {
                items: vec![InboxEntry {
                    id: id(InboxItemId::new, 14),
                    item: InboxItem::Task { task: tsk },
                    being_handled: false,
                }],
            },
        ),
        s(
            ReadWaits {
                project: prj,
                agent: agt,
            },
            Waits { waits: vec![wait] },
        ),
        s(
            InterruptTurn {
                project: prj,
                agent: agt,
            },
            Done {},
        ),
        s(
            ListSkills {
                project: Some(prj),
                scope: None,
            },
            Skills {
                skills: vec![SkillInfo {
                    name: SkillName("deploy".into()),
                    origin: SkillOrigin::Project,
                    version: SkillVersion(3),
                    revision: Some(CommitId("4b825dc642cb6eb9a060e54bf8d69288fbee4904".into())),
                    shadows: Some(SkillOrigin::Library),
                    shadowed: false,
                    description: "How to deploy.".into(),
                    body: "---\nname: deploy\ndescription: How to deploy.\nversion: 3\n---\n"
                        .into(),
                    assets_path: None,
                }],
            },
        ),
        s(
            ReadSkill {
                project: Some(prj),
                scope: None,
                name: SkillName("deploy".into()),
            },
            SkillInfo {
                name: SkillName("deploy".into()),
                origin: SkillOrigin::Project,
                version: SkillVersion(3),
                revision: Some(CommitId("4b825dc642cb6eb9a060e54bf8d69288fbee4904".into())),
                shadows: Some(SkillOrigin::Library),
                shadowed: false,
                description: "How to deploy.".into(),
                body: "---\nname: deploy\ndescription: How to deploy.\nversion: 3\n---\n".into(),
                assets_path: None,
            },
        ),
        s(
            WriteSkill {
                project: Some(prj),
                scope: SkillScope::Project,
                name: SkillName("deploy".into()),
                text: "---\nname: deploy\ndescription: How to deploy.\n---\n".into(),
                base_revision: Some(CommitId("4b825dc642cb6eb9a060e54bf8d69288fbee4904".into())),
            },
            SkillWritten {
                version: SkillVersion(4),
                commit: CommitId("4b825dc642cb6eb9a060e54bf8d69288fbee4904".into()),
            },
        ),
    ]
}

fn merge_diff(task: TaskId) -> x100_core::review::MergeDiff {
    use x100_core::review::{
        Changed, DiffLine, FileBody, FileDiff, FileStatus, Hunk, LineKind, MergeDiff,
    };
    MergeDiff {
        task,
        base: CommitId("1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d".into()),
        commit: CommitId("9f2c4e1a7b3d5f6091a2b3c4d5e6f708192a3b4c".into()),
        changed: vec![Changed {
            path: "web/footer.html".into(),
            old_path: None,
            status: FileStatus::Modified,
            added: Some(1),
            removed: Some(1),
            page: 0,
        }],
        files: vec![FileDiff {
            path: "web/footer.html".into(),
            old_path: None,
            status: FileStatus::Modified,
            body: FileBody::Hunks(vec![Hunk {
                old_start: 12,
                new_start: 12,
                header: String::new(),
                lines: vec![
                    DiffLine {
                        kind: LineKind::Removed,
                        old: Some(12),
                        new: None,
                        text: "<a>Home</a>".into(),
                    },
                    DiffLine {
                        kind: LineKind::Added,
                        old: None,
                        new: Some(12),
                        text: "<a>Home</a> <a>About</a>".into(),
                    },
                ],
            }]),
        }],
        page: 0,
        pages: 1,
    }
}

pub fn sample_item(
    agt: AgentId,
    drv: x100_core::run::Lease,
    position: Pos,
    at: Timestamp,
    item_id: &str,
    body: ItemBody,
) -> ThreadItem {
    let key = ThreadKey::run(agt, drv.run);
    ThreadItem {
        thread: key.to_string(),
        position,
        thread_kind: ThreadKind::Run,
        run_id: Some(drv.run),
        task_id: None,
        agent_id: Some(agt),
        lease: Some(drv),
        parent_call: None,
        turn: None,
        author: agt.to_string(),
        at,
        visibility: Visibility::RunPrivate,
        item_id: item_id.into(),
        streaming: false,
        read_state: None,
        body,
    }
}

fn run_rows() -> Vec<x100_core::fold::RunRow> {
    use x100_core::fold::{NotReusable, RunPhase, RunRow};
    use x100_core::run::{LeaseGrant, LeaseStart, Run, RunPurpose, View};
    let (lead, tech, docs) = (
        id(AgentId::new, 1),
        id(AgentId::new, 2),
        id(AgentId::new, 6),
    );
    let (lead_run, tech_run) = (id(RunId::new, 3), id(RunId::new, 4));
    let (docs_run, docs_again) = (id(RunId::new, 7), id(RunId::new, 8));
    let task = id(TaskId::new, 5);
    let (first, second) = (id(TaskId::new, 9), id(TaskId::new, 10));
    vec![
        RunRow {
            reuse_refused: None,
            run: Run {
                continues: None,
                id: lead_run,
                agent: lead,
                purpose: RunPurpose::Lead,
                task: None,
                parent: None,
            },
            name: "Lead".into(),
            title: "Fernleaf".into(),
            phase: RunPhase::Waiting,
            lease: None,
            opened: at(10),
            active: at(30),
            ended: None,
            spent: Money::from_dollars(2),
        },
        RunRow {
            reuse_refused: Some(NotReusable::Open { run: tech_run }),
            run: Run {
                continues: None,
                id: tech_run,
                agent: tech,
                purpose: RunPurpose::Work,
                task: Some(task),
                parent: Some(lead_run),
            },
            name: "Tech".into(),
            title: "Build the site".into(),
            phase: RunPhase::Working,
            lease: Some(LeaseGrant {
                harness: id(HarnessId::new, 3),
                model: x100_core::harness::ModelName("claude-sonnet-5-5".into()),
                effort: Effort::Medium,
                machine: id(MachineId::new, 12),
                view: View::Headless,
                why: LeaseStart::NewTask { task },
                chosen: Default::default(),
            }),
            opened: at(20),
            active: at(40),
            ended: None,
            spent: Money::from_dollars(1),
        },
        RunRow {
            reuse_refused: Some(NotReusable::Open { run: docs_again }),
            run: Run {
                continues: None,
                id: docs_run,
                agent: docs,
                purpose: RunPurpose::Work,
                task: Some(first),
                parent: Some(tech_run),
            },
            name: "Docs".into(),
            title: "Write the API docs".into(),
            phase: RunPhase::Ended,
            lease: None,
            opened: at(50),
            active: at(60),
            ended: Some(at(60)),
            spent: Money::from_dollars(1),
        },
        RunRow {
            reuse_refused: Some(NotReusable::Open { run: docs_again }),
            run: Run {
                continues: Some(docs_run),
                id: docs_again,
                agent: docs,
                purpose: RunPurpose::Work,
                task: Some(second),
                parent: Some(tech_run),
            },
            name: "Docs".into(),
            title: "Document the new route".into(),
            phase: RunPhase::Working,
            lease: Some(LeaseGrant {
                harness: id(HarnessId::new, 3),
                model: x100_core::harness::ModelName("claude-sonnet-5-5".into()),
                effort: Effort::Low,
                machine: id(MachineId::new, 12),
                view: View::Headless,
                why: LeaseStart::Continued {
                    from: docs_run,
                    why: x100_core::run::NotResumed::NoSession,
                },
                chosen: Default::default(),
            }),
            opened: at(70),
            active: at(80),
            ended: None,
            spent: Money::from_dollars(1),
        },
    ]
}

fn thread_info(child: bool) -> ThreadInfo {
    let (agt, drv) = (
        id(AgentId::new, 2),
        x100_core::run::Lease::first(id(x100_core::id::RunId::new, 4)),
    );
    let key = ThreadKey::run(agt, drv.run);
    let run = drv.run;
    ThreadInfo {
        key: if child { key.child("toolu_01") } else { key },
        run: Some(if child {
            RunId::subagent(run, "toolu_01")
        } else {
            run
        }),
        task: Some(id(TaskId::new, 5)),
        harness: Some(id(HarnessId::new, 3)),
        model: Some("claude-sonnet-5-5".into()),
        effort: Some(Effort::Medium),
        started: Some(at(20)),
        ended: child.then(|| at(40)),
        state: if child {
            ThreadState::Ended
        } else {
            ThreadState::Running
        },
        how: child.then(|| "completed".to_owned()),
        entries: if child { 9 } else { 41 },
        capture: Capture::Whole,
        kind: child.then(|| "Explore".to_owned()),
        description: child.then(|| "Find where the log is read".to_owned()),
        terminal: !child,
    }
}
