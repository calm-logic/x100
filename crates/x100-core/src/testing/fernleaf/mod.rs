mod opening;

use std::time::Duration;

use opening::{Opening, opening};

use super::{LogBuilder, commit, gpt, opus, sonnet};
use crate::action::{ActionEvent, ActionKind, ClassifiedBy, Decision, Request, Risk};
use crate::credential::{CredentialUse, UseOutcome, Via};
use crate::decision::DecisionProvider;
use crate::effort::Effort;
use crate::event::{Envelope, ProjectEvent};
use crate::harness::{ModelName, OneOffCall, OneOffPurpose};
use crate::id::{ActionId, AgentId, CredentialRef, FileId, JobId, MessageId, OneOffCallId, TaskId};
use crate::inbox::InboxItem;
use crate::job::JobEvent;
use crate::ledger::{Charge, ChargeSource, CostBasis};
use crate::money::{Money, Usage};
use crate::party::{Actor, Party};
use crate::project::SettingChange;
use crate::run::{
    Failure, Handoff, HandoffCause, InFlight, Lease, LeaseEvent, LeaseStart, PlannedReason,
    RetireReason, RunEvent, TakeoverCause,
};
use crate::skill::SkillName;
use crate::task::{Opening as TaskOpening, Task};
use crate::time::Timestamp;
use crate::tool::{TaskOp, ToolCall};

pub struct Fernleaf {
    pub log: Vec<Envelope<ProjectEvent>>,
    pub lead: AgentId,
    pub tech: AgentId,
    pub product: AgentId,
    pub marketing: AgentId,
    pub backend: AgentId,
    pub frontend: AgentId,
    pub migrations: AgentId,
    pub research: AgentId,
    pub smoker: AgentId,
    pub brief: TaskId,
    pub site: TaskId,
    pub prd: TaskId,
    pub copy: TaskId,
    pub api: TaskId,
    pub landing: TaskId,
    pub schema: TaskId,
    pub competitors: TaskId,
    pub bug: TaskId,
    pub smoke: TaskId,
    pub question: MessageId,
    pub answer: MessageId,
    pub budget_question: MessageId,
    pub lead_question: MessageId,
    pub deploy: ActionId,
    pub email: ActionId,
    pub smoke_job: JobId,
    pub recheck_job: JobId,
    pub sketch: FileId,
    pub competitors_png: FileId,
    pub screenshot: FileId,
    pub failed_lease: Lease,
    pub takeover_lease: Lease,
    pub backend_lease: Lease,
}

pub const START: Timestamp = Timestamp::from_millis(1_794_387_600_000);

pub(super) const MINUTE: Duration = Duration::from_secs(60);

pub fn deploy_skill() -> SkillName {
    SkillName("deploy".into())
}

pub fn fernleaf() -> Fernleaf {
    let mut b = LogBuilder::new(START);
    let Opening {
        lead,
        tech,
        product,
        marketing,
        backend,
        frontend,
        research,
        brief,
        site,
        prd,
        copy,
        api,
        landing,
        competitors,
        question,
        answer,
        lead_question,
        smoke_job,
        recheck_job,
        sketch,
        competitors_png,
        dc,
        dt,
    } = opening(&mut b);

    let db = b.grant_lease(
        backend,
        gpt(),
        Effort::Medium,
        LeaseStart::NewTask { task: api },
    );
    let (mut schema, mut migrations) = (api, backend);
    b.turn(db, 150_000, |b| {
        (schema, migrations) = b.delegate(
            db,
            "Migrations",
            "Write the schema migrations",
            "Waitlist table.",
            Effort::Medium,
        );
        b.wait(db, api, "Routes sketched; schema delegated.", 30);
    });
    let dg = b.grant_lease(
        migrations,
        gpt(),
        Effort::Medium,
        LeaseStart::NewTask { task: schema },
    );
    b.turn(dg, 25_000, |b| {
        b.report(dg, schema, "Three tables, two indexes.")
    });
    b.went_idle(migrations);
    let merge = b.review_turn(schema, gpt(), Effort::Medium, 30_000, |b, rv| {
        b.accept(rv, schema)
    });
    b.merge(
        merge,
        schema,
        Some("migrations/0002.sql conflicts with main"),
    );
    b.turn(dg, 20_000, |b| b.report(dg, schema, "Rebased on main."));
    b.went_idle(migrations);
    let merge = b.review_turn(schema, gpt(), Effort::Medium, 30_000, |b, rv| {
        b.accept(rv, schema)
    });
    b.merge(merge, schema, None);
    b.turn(db, 30_000, |b| {
        b.update(db, api, "Endpoints done, auth next.", 60);
    });
    b.lease_event(dg, LeaseEvent::Retired(RetireReason::CannotCompact));

    let df = b.grant_lease(
        frontend,
        opus(),
        Effort::High,
        LeaseStart::NewTask { task: landing },
    );
    let (mut screenshot, mut bug) = (sketch, landing);
    b.turn(df, 260_000, |b| {
        b.load_skill(df, deploy_skill(), 2);
        screenshot = b.add_file(df, "hero-overlap.png", 120_004);
        bug = b.id(TaskId::new);
        let site = b.state().task(landing).and_then(|t| t.task.parent);
        let call = ToolCall::Task(TaskOp::Raise {
            title: "Hero image overlaps the nav on mobile".into(),
            ask: "Seen at 375px.".into(),
            part: Some("Website".into()),
            attachments: vec![screenshot],
            parent: site,
            specs: vec![],
            codebases: vec![],
            size: None,
        });
        let task = Task {
            id: bug,
            title: "Hero image overlaps the nav on mobile".into(),
            ask: "Seen at 375px.".into(),
            part: Some("Website".into()),
            raised_by: Party::Agent(frontend),
            attachments: vec![screenshot],
            parent: site,
            specs: vec![],
            codebases: vec![],
        };
        b.tool(df, call, |b| {
            let opening = TaskOpening::Raised;
            b.push(
                Actor::Agent(frontend),
                ProjectEvent::TaskOpened { task, opening },
            );
        });
        b.process(df, "storybook", Some("npm run storybook"));
        b.process(df, "storybook", None);
        b.process(df, "dev", Some("npm run dev -- --port 4321"));
        let url = "http://localhost:4321".to_owned();
        b.tool(df, ToolCall::SetPreview { url: url.clone() }, |b| {
            b.push(Actor::Agent(frontend), ProjectEvent::PreviewSet { url });
        });
        b.report(df, landing, "Landing page built; preview running.");
    });
    b.went_idle(frontend);

    b.deliver(
        backend,
        InboxItem::Nudge {
            task: api,
            turns: 1,
        },
    );
    let given = b
        .state()
        .agent(backend)
        .expect("on the team")
        .inbox
        .waiting()
        .collect();
    b.lease_event(db, LeaseEvent::TurnStarted { given });
    b.lease_event(db, LeaseEvent::Failed(Failure::StreamBroke));
    b.push(
        Actor::Daemon,
        ProjectEvent::Run {
            run: db.run,
            event: RunEvent::Checkpointed {
                commit: commit("checkpoint"),
            },
        },
    );
    let handoff = Handoff {
        replaces: db,
        cause: HandoffCause::Takeover(TakeoverCause::Failed(Failure::StreamBroke)),
        in_flight: InFlight::Command {
            command: "cargo test".into(),
        },
    };
    let db2 = b.grant_lease(
        backend,
        sonnet(),
        Effort::Medium,
        LeaseStart::Handoff(handoff),
    );
    b.turn(db2, 90_000, |b| {
        b.report(db2, api, "Five routes, auth, tests pass.")
    });
    b.went_idle(backend);

    b.review_turn(landing, opus(), Effort::High, 20_000, |b, rv| {
        b.accept(rv, landing)
    });
    let mut deploy = ActionId::from_u128(0);
    b.turn(dt, 40_000, |b| {
        let request = Request::Command {
            lease: dt,
            command: "wrangler deploy --env production".into(),
        };
        let why = "Deploys to production.";
        deploy = b.held(
            tech,
            request,
            ActionKind::DeployToProduction,
            ClassifiedBy::Rules,
            why,
        );
        b.wait(dt, site, "Landing accepted; deploy held.", 70);
    });
    b.decide(deploy, Decision::Approved);

    b.advance(60 * MINUTE);
    let smoke = b.fire(smoke_job).expect("delegates");
    let smoker = b
        .state()
        .task(smoke)
        .and_then(|t| t.state.assignment())
        .expect("delegated")
        .assignee;
    b.push(
        Actor::Builder,
        ProjectEvent::Job {
            job: smoke_job,
            event: JobEvent::Cancelled { by: Actor::Builder },
        },
    );

    b.turn(dt, 80_000, |b| {
        b.action_event(Actor::Daemon, deploy, ActionEvent::CarriedOut);
        let used = CredentialUse {
            credential: CredentialRef::from_u128(21),
            agent: tech,
            lease: Some(dt),
            via: Via::Wrapper {
                command: "wrangler".into(),
            },
            outcome: UseOutcome::Injected,
        };
        b.push(Actor::Daemon, ProjectEvent::CredentialUsed(used));
        b.wait(dt, site, "Deployed; API in review.", 75);
    });
    b.review_turn(api, opus(), Effort::High, 20_000, |b, rv| {
        b.send_back(
            rv,
            api,
            "Add rate limiting to the public routes.",
            Some(Effort::High),
        )
    });
    b.turn(dt, 10_000, |b| {
        b.wait(dt, site, "Deployed; API back with Backend.", 75)
    });
    let ds = b.grant_lease(
        smoker,
        sonnet(),
        Effort::Low,
        LeaseStart::NewTask { task: smoke },
    );
    b.turn(ds, 20_000, |b| b.report(ds, smoke, "Smoke tests pass."));
    b.went_idle(smoker);

    let reason = PlannedReason::EffortChanged;
    b.lease_event(db2, LeaseEvent::HandoffStarted(reason));
    b.lease_event(db2, LeaseEvent::TurnEnded);
    let handoff = Handoff {
        replaces: db2,
        cause: HandoffCause::Planned(reason),
        in_flight: InFlight::Nothing,
    };
    let db3 = b.grant_lease(backend, opus(), Effort::High, LeaseStart::Handoff(handoff));
    b.turn(db3, 140_000, |b| {
        b.update(db3, api, "Rate limiting on two of three routes.", 80)
    });

    let dm = b.grant_lease(
        marketing,
        sonnet(),
        Effort::Low,
        LeaseStart::NewTask { task: copy },
    );
    let mut email = deploy;
    b.turn(dm, 2_000_000, |b| {
        let request = Request::Egress {
            lease: dm,
            host: "api.mailer.example".into(),
            method: "POST".into(),
            path: String::new(),
            git: None,
        };
        email = b.propose(marketing, request);
        let call = b.id(OneOffCallId::new);
        b.push(
            Actor::Daemon,
            ProjectEvent::OneOffCalled(OneOffCall {
                id: call,
                purpose: OneOffPurpose::Classify { action: email },
                provider: DecisionProvider::Gemini,
                model: ModelName("gemini-decision-1".into()),
            }),
        );
        b.push(
            Actor::Daemon,
            ProjectEvent::Charged(Charge {
                source: ChargeSource::OneOff { call },
                usage: Usage {
                    input: 900,
                    ..Usage::default()
                },
                cost: Money::from_micros(90),
                basis: CostBasis::Listed,
            }),
        );
        let by = ClassifiedBy::Classifier(call);
        let why = "Sends email to people outside the project.";
        b.classify(email, ActionKind::SendOutside, Risk::High, by, why);
        b.action_event(Actor::Daemon, email, ActionEvent::Held);
        b.wait(dm, copy, "Copy drafted; email held.", 80);
    });
    b.decide(email, Decision::Denied);
    b.turn(dm, 3_000_000, |b| {
        b.report(dm, copy, "Launch copy written; no email was sent.")
    });
    b.went_idle(marketing);
    let reading = b.review_lease(copy, sonnet(), Effort::Low);
    b.turn(reading, 10_000, |_| {});
    let reader = b.agent_of(reading);
    b.went_idle(reader);

    let mut budget_question = question;
    let merge = b.review_turn(smoke, sonnet(), Effort::Low, 20_000, |b, rv| {
        b.accept(rv, smoke)
    });
    b.merge(merge, smoke, None);
    b.turn(dc, 60_000, |b| {
        b.lease_event(ds, LeaseEvent::Retired(RetireReason::AssignmentEnded));
        budget_question = b.post_lead(
            dc,
            "The launch copy cost more than planned. Raise the budget?",
            None,
        );
        b.wait(dc, brief, "Copy in review; the budget is tight.", 60);
    });

    b.push(
        Actor::Builder,
        ProjectEvent::FileRemoved {
            file: competitors_png,
        },
    );
    b.push(
        Actor::Builder,
        ProjectEvent::SettingChanged(SettingChange::Budget(Money::from_dollars(60))),
    );
    b.push(
        Actor::Builder,
        ProjectEvent::SettingChanged(SettingChange::AskMeAbout(
            crate::action::AskMeAbout::MediumAndUp,
        )),
    );

    Fernleaf {
        log: b.finish(),
        lead,
        tech,
        product,
        marketing,
        backend,
        frontend,
        migrations,
        research,
        smoker,
        brief,
        site,
        prd,
        copy,
        api,
        landing,
        schema,
        competitors,
        bug,
        smoke,
        question,
        answer,
        budget_question,
        lead_question,
        deploy,
        email,
        smoke_job,
        recheck_job,
        sketch,
        competitors_png,
        screenshot,
        failed_lease: db,
        takeover_lease: db2,
        backend_lease: db3,
    }
}
