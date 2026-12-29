mod common;

use common::*;
use x100_core::action::{ActionKind, AskMeAbout, Decision, Risk};
use x100_core::effort::Effort;
use x100_core::id::JobId;
use x100_core::job::{Interval, Schedule};
use x100_core::process::ProcessName;
use x100_core::task::{Progress, Verdict};
use x100_core::time::Timestamp;
use x100_core::tool::{AgentOutcome, Delegated, JobRequest, Proposal, Recipient, TaskOp, ToolCall};
use x100_gate::{holds, rule};

fn progress() -> Progress {
    Progress {
        note: "n".into(),
        done: None,
    }
}

fn every_tool(f: &x100_core::testing::Fernleaf) -> Vec<(ToolCall, &'static str)> {
    let t = f.landing;
    let new_task = || Delegated::New {
        title: "t".into(),
        ask: "a".into(),
        attachments: vec![],
        parent: None,
        specs: vec![],
        codebases: vec![],
    };
    vec![
        (
            ToolCall::Delegate {
                reuse: None,
                name: None,
                task: new_task(),
                effort: Effort::High,
                priority: Default::default(),
                image_generation: false,
                models: vec![],
                size: None,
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
            ToolCall::CannotSee {
                task: t,
                what: "the page".into(),
            },
            "tool.routine",
        ),
        (
            ToolCall::Land {
                title: "t".into(),
                summary: "s".into(),
                paths: vec![".".into()],
                task: None,
                parent: None,
            },
            "tool.routine",
        ),
        (
            ToolCall::Report {
                post: None,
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
                to: Recipient::Agent(f.backend),
                body: "b".into(),
                attachments: vec![],
                in_reply_to: None,
            },
            "tool.routine",
        ),
        (
            ToolCall::Wait {
                deadline: None,
                task: t,
                progress: progress(),
                observe: None,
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
            ToolCall::Task(TaskOp::Raise {
                title: "t".into(),
                ask: "a".into(),
                part: None,
                attachments: vec![],
                parent: Some(t),
                specs: vec![],
                codebases: vec![],
                size: None,
            }),
            "tool.routine",
        ),
        (
            ToolCall::Ask {
                text: "Which palette?".into(),
                header: "Palette".into(),
                options: vec![],
            },
            "tool.routine",
        ),
        (
            ToolCall::StartThread {
                title: "Launch timing".into(),
                body: "The venue changed its opening date.".into(),
            },
            "tool.start_thread",
        ),
        (
            ToolCall::Comment {
                contains_evidence: false,
                on: x100_core::comment::Target::Task(t),
                text: "Done.".into(),
                attachments: vec![],
                in_reply_to: None,
                mentions: vec![],
            },
            "tool.routine",
        ),
        (
            ToolCall::Task(TaskOp::Update {
                task: t,
                progress: Some(progress()),
                effort: None,
                specs: None,
            }),
            "tool.routine",
        ),
        (
            ToolCall::Task(TaskOp::Size {
                task: t,
                size: x100_core::size::Size::new(3).unwrap(),
                why: "a review round is likely".into(),
            }),
            "tool.routine",
        ),
        (
            ToolCall::ReadFile {
                file: x100_core::id::FileId::from_u128(1),
            },
            "tool.recall",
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
                name: x100_core::testing::deploy_skill(),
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
            ToolCall::SearchLog {
                query: "q".into(),
                limit: None,
            },
            "tool.recall",
        ),
        (
            ToolCall::Thread {
                filter: Default::default(),
            },
            "tool.recall",
        ),
        (
            ToolCall::ReadLog {
                from: x100_core::event::Seq(1),
                to: None,
            },
            "tool.routine",
        ),
        (
            ToolCall::ProposeChange(Proposal::Skill {
                change: x100_core::skill::SkillChange::EditSkill {
                    name: x100_core::testing::deploy_skill(),
                    body: "---\nname: deploy\ndescription: d\n---\n\nRun make ship.\n".into(),
                },
                signals: Vec::new(),
            }),
            "tool.routine",
        ),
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
        (
            ToolCall::Task(TaskOp::Search(Default::default())),
            "tool.recall",
        ),
        (
            ToolCall::Task(TaskOp::Read {
                task: "T-001".into(),
            }),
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
            ToolCall::Task(TaskOp::Cancel {
                task: x100_core::id::TaskId::from_u128(1),
                reason: "Superseded".into(),
            }),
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
        (ToolCall::Environments {}, "tool.recall"),
        (ToolCall::OtherAgents {}, "tool.recall"),
        (
            ToolCall::EnvHttp(Box::new(x100_core::environment::http::HttpInput {
                environment: x100_core::id::EnvironmentId::local(),
                method: x100_core::environment::http::HttpMethod::Get,
                path: "/api".into(),
                query: Default::default(),
                headers: Default::default(),
                body: None,
                operation_id: None,
            })),
            "tool.environment_http_unbound",
        ),
        (
            ToolCall::RemoteRun(Box::new(x100_core::environment::remote::RemoteInput {
                environment: "mac".into(),
                command: "ls".into(),
                directory: None,
                timeout: None,
                name: None,
            })),
            "tool.remote_run_unbound",
        ),
        (ToolCall::RemoteStatus { operation: None }, "tool.recall"),
        (
            ToolCall::RemoteStop {
                operation: x100_core::id::ActionId::from_u128(1),
            },
            "tool.remote_stop",
        ),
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

fn variant_index(call: &ToolCall) -> usize {
    match call {
        ToolCall::Delegate { .. } => 0,
        ToolCall::Review { .. } => 1,
        ToolCall::Report { .. } => 2,
        ToolCall::Message { .. } => 3,
        ToolCall::Wait { .. } => 4,
        ToolCall::Schedule { .. } => 5,
        ToolCall::CancelJob { .. } => 6,
        ToolCall::Task(TaskOp::Raise { .. }) => 7,
        ToolCall::Task(TaskOp::Update { .. }) => 8,
        ToolCall::AddFile { .. } => 9,
        ToolCall::SetPreview { .. } => 10,
        ToolCall::LoadSkill { .. } => 11,
        ToolCall::StartProcess { port: None, .. } => 12,
        ToolCall::StartProcess { port: Some(_), .. } => 13,
        ToolCall::StopProcess { .. } => 14,
        ToolCall::ReadLog { .. } => 15,
        ToolCall::ProposeChange(Proposal::Skill { .. }) => 16,
        ToolCall::ListIntegrations {} => 17,
        ToolCall::LinkProject { .. } => 18,
        ToolCall::Deploy { .. } => 19,
        ToolCall::SearchLog { .. } => 20,
        ToolCall::RecordEvidence { .. } => 21,
        ToolCall::Comment { .. } => 22,
        ToolCall::RequestAccess { .. } => 23,
        ToolCall::ListSecrets {} => 24,
        ToolCall::UpdateProjectSettings { .. } => 25,
        ToolCall::ListCodebases {} => 26,
        ToolCall::AddCodebase { .. } => 27,
        ToolCall::ListEnvironments {} => 28,
        ToolCall::UpsertEnvironment { .. } => 29,
        ToolCall::AddEvidence { .. } => 30,
        ToolCall::UpsertHomebox { .. } => 31,
        ToolCall::ClassifyBatch { .. } => 32,
        ToolCall::ReadFile { .. } => 33,
        ToolCall::Task(TaskOp::Search(_)) => 34,
        ToolCall::Task(TaskOp::Read { .. }) => 35,
        ToolCall::Task(TaskOp::Cancel { .. }) => 36,
        ToolCall::Task(TaskOp::Size { .. }) => 37,
        ToolCall::Thread { .. } => 38,
        ToolCall::ReadMergeRequest { .. } => 39,
        ToolCall::Environments {} => 40,
        ToolCall::EnvHttp(_) => 41,
        ToolCall::CannotSee { .. } => 42,
        ToolCall::Ask { .. } => 43,
        ToolCall::RemoteRun(_) => 44,
        ToolCall::RemoteStatus { .. } => 45,
        ToolCall::RemoteStop { .. } => 46,
        ToolCall::StartThread { .. } => 47,
        ToolCall::Land { .. } => 48,
        ToolCall::OtherAgents {} => 49,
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
        (0..50).collect::<Vec<_>>(),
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
            let unbound = matches!(call, ToolCall::EnvHttp(_) | ToolCall::RemoteRun(_));
            let expected =
                level.holds(c.risk) || matches!(c.kind, ActionKind::PathAccess) || unbound;
            assert_eq!(r.is_held(), expected, "{level:?} {call:?} {c:?}");
            assert_eq!(r.is_held(), holds(level, c) || unbound);
        }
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
fn a_schedule_is_read_by_its_interval() {
    let (state, f) = fern(AskMeAbout::MediumAndUp);
    let at = |s| {
        tool(
            f.lead,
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
}

#[test]
fn delegating_at_max_effort_is_spend() {
    let (state, f) = fern(AskMeAbout::MediumAndUp);
    let delegate = |effort| {
        tool(
            f.lead,
            ToolCall::Delegate {
                reuse: None,
                name: None,
                task: Delegated::New {
                    title: "t".into(),
                    ask: "a".into(),
                    attachments: vec![],
                    parent: None,
                    specs: vec![],
                    codebases: vec![],
                },
                effort,
                priority: Default::default(),
                image_generation: false,
                models: vec![],
                size: None,
            },
        )
    };
    assert!(ruling(&state, &delegate(Effort::Max)).is_held());
    assert!(!ruling(&state, &delegate(Effort::High)).is_held());
    let named = tool(
        f.lead,
        ToolCall::Delegate {
            reuse: None,
            name: Some("r".into()),
            task: Delegated::New {
                title: "t".into(),
                ask: "a".into(),
                attachments: vec![],
                parent: None,
                specs: vec![],
                codebases: vec![],
            },
            effort: Effort::Low,
            priority: Default::default(),
            image_generation: false,
            models: vec![],
            size: None,
        },
    );
    assert_eq!(
        rule_of(&ruling(&state, &named)).as_deref(),
        Some("tool.delegate"),
        "a name does not change the rule"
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
    for level in LEVELS {
        let (state, f) = fern(level);
        let main = ruling(&state, &merge(f.lead, f.brief));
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
        &merge(f.lead, x100_core::id::TaskId::from_u128(999_999)),
    );
    assert_eq!(rule_of(&unknown).as_deref(), Some("merge.main"));
}

#[test]
fn the_review_setting_says_which_merges_wait() {
    use x100_core::party::Party;
    let table: [(Option<bool>, AskMeAbout, bool); 9] = [
        (None, AskMeAbout::Nothing, false),
        (None, AskMeAbout::HighRiskOnly, false),
        (None, AskMeAbout::MediumAndUp, true),
        (None, AskMeAbout::EveryDecision, true),
        (Some(false), AskMeAbout::EveryDecision, false),
        (Some(false), AskMeAbout::MediumAndUp, false),
        (Some(true), AskMeAbout::Nothing, true),
        (Some(true), AskMeAbout::EveryDecision, true),
        (Some(true), AskMeAbout::MediumAndUp, true),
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
        assert_eq!(delegator(f.site), Party::Agent(f.lead), "a lead's task");
        assert_eq!(delegator(f.brief), Party::Builder, "the builder's task");
        let held = |agent, task| ruling(&state, &merge(agent, task)).is_held();
        for (agent, task, whose) in [
            (f.tech, f.landing, "worker"),
            (f.lead, f.site, "lead"),
            (f.lead, f.brief, "project lead"),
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
        let why = &r.classification().why;
        assert!(
            why.contains(&format!("POST {target} to github.com")),
            "{why}"
        );
        assert!(!why.contains("application/"), "{why}");
    }
}

#[test]
fn egress_x100_settled_is_recorded_under_its_own_rows() {
    for (how, id) in [
        (x100_gate::Settled::Provider, "egress.own_provider"),
        (
            x100_gate::Settled::RefusedByProxy,
            "egress.refused_by_proxy",
        ),
        (
            x100_gate::Settled::TelemetryDropped,
            "egress.telemetry_dropped",
        ),
    ] {
        let r = x100_gate::settled(how, "API.Example.com:443", "post", "");
        assert!(!r.is_held());
        assert_eq!(rule_of(&r).as_deref(), Some(id));
        assert!(r.classification().why.contains("POST api.example.com"));
        assert!(rule::ALL.iter().any(|row| row.id == id));
    }
}

#[test]
fn a_new_host_goes_to_the_classifier_and_a_host_the_builder_approved_does_not() {
    let (mut state, f) = fern(AskMeAbout::HighRiskOnly);
    let new = egress(f.backend, "api.acme.example", "POST");
    assert!(asks(&state, &new));
    assert!(asks(&state, &egress(f.backend, "api.acme.example", "GET")));

    let first = egress(f.backend, "api.acme.example", "GET");
    decide(&mut state, &first, Decision::Denied);
    assert!(
        asks(&state, &new),
        "a denied request makes nothing familiar"
    );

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

#[test]
fn print_the_table() {
    for row in rule::ALL {
        println!("{row}\n    {}", row.why);
    }
}
