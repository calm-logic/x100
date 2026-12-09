use x100_core::agent::{Agent, AgentEvent};
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, ProjectState, RunPhase};
use x100_core::id::{AgentId, RunId};
use x100_core::party::Actor;
use x100_core::run::{LeaseStart, Run, RunEvent, RunPurpose};
use x100_core::testing::{Fernleaf, LogBuilder, fernleaf, sonnet};

struct Chain {
    f: Fernleaf,
    b: LogBuilder,
    docs: AgentId,
    proof: AgentId,
}

fn chain() -> Chain {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log.clone());
    let db = f.backend_lease;
    let mut docs = None;
    b.turn(db, 1_000, |b| {
        docs = Some(b.delegate(db, "Docs", "Write the API docs", "Docs.", Effort::Low));
    });
    let (docs_task, docs) = docs.unwrap();
    let dd = b.grant_lease(
        docs,
        sonnet(),
        Effort::Low,
        LeaseStart::NewTask { task: docs_task },
    );
    let mut proof = None;
    b.turn(dd, 1_000, |b| {
        proof = Some(b.delegate(dd, "Proof", "Proofread the docs", "Read.", Effort::Low));
    });
    let (_, proof) = proof.unwrap();
    Chain { f, b, docs, proof }
}

#[test]
fn each_delegation_mints_a_named_agent_whose_run_is_a_child_of_the_delegators() {
    let Chain { f, b, docs, proof } = chain();
    let s = b.state();
    assert_eq!(s.agent(docs).unwrap().name, "Docs");
    assert_eq!(s.agent(proof).unwrap().name, "Proof");
    assert_eq!(s.parent_of(proof), Some(docs));
    assert_eq!(s.parent_of(docs), Some(f.backend));
    assert_eq!(s.parent_of(f.lead), None);
    assert_eq!(s.children(docs), vec![proof]);
    assert!(s.descends_from(proof, f.lead));
    assert!(s.descends_from(proof, f.tech));
    assert!(!s.descends_from(proof, f.product));
    assert_eq!(s.trail(proof), vec![f.lead, f.tech, f.backend, docs, proof]);

    let rows = s.run_rows();
    let of = |agent| rows.iter().rfind(|r| r.run.agent == agent).unwrap();
    assert_eq!(of(proof).name, "Proof");
    assert_eq!(of(proof).title, "Proofread the docs");
    assert_eq!(of(proof).run.parent, Some(of(docs).run.id));
    assert_eq!(of(proof).phase, RunPhase::Opened);
    assert_eq!(of(docs).phase, RunPhase::Warm);
    assert!(s.has_delegated(of(docs).run.id));
    assert!(!s.has_delegated(of(proof).run.id));
}

#[test]
fn an_agent_with_no_run_answers_to_the_lead_and_a_retired_one_leaves_the_children() {
    let Chain {
        f,
        mut b,
        docs,
        proof,
    } = chain();
    let loose = b.id(AgentId::new);
    b.push(
        Actor::Agent(f.lead),
        ProjectEvent::AgentAdded(Agent {
            id: loose,
            name: "Loose".into(),
        }),
    );
    assert_eq!(b.state().parent_of(loose), Some(f.lead));
    for event in [AgentEvent::WentIdle, AgentEvent::Retired] {
        b.push(
            Actor::Daemon,
            ProjectEvent::Agent {
                agent: proof,
                event,
            },
        );
    }
    let s = b.state();
    assert!(s.children(docs).is_empty());
    assert_eq!(s.parent_of(proof), Some(docs), "its mentions still go up");
}

#[test]
fn a_busy_agent_is_given_no_second_lease() {
    let Chain { b, docs, .. } = chain();
    let live = b
        .state()
        .live_leases()
        .find(|l| l.run.agent == docs)
        .map(|l| l.lease)
        .expect("docs holds a lease");
    let mut probe = LogBuilder::after(b.finish());
    let run = Run {
        continues: None,
        id: RunId::from_u128(4242),
        agent: docs,
        purpose: RunPurpose::Work,
        task: None,
        parent: None,
    };
    probe.push(Actor::Daemon, ProjectEvent::RunOpened(run.clone()));
    let grant = x100_core::testing::grant(sonnet(), Effort::Low, LeaseStart::Wake);
    let second = Envelope {
        seq: Seq(probe.state().seq().unwrap().0 + 1),
        at: probe.now(),
        by: Actor::Daemon,
        event: ProjectEvent::Run {
            run: run.id,
            event: RunEvent::LeaseGranted {
                generation: 1,
                grant,
            },
        },
    };
    let err = probe.state().clone().apply(&second).unwrap_err();
    assert_eq!(*err.cause, Corrupt::AgentFull(live));
}

#[test]
fn an_agent_whose_open_run_delegated_stays_a_delegator_when_it_opens_a_later_run() {
    let Chain { f, mut b, docs, .. } = chain();
    let task_run = b.state().latest_run(docs).unwrap().run.id;
    assert!(b.state().delegates(docs));
    let parent = b.state().parent_run_of(docs);
    b.push(
        Actor::Daemon,
        ProjectEvent::RunOpened(Run {
            continues: None,
            id: RunId::from_u128(4343),
            agent: docs,
            purpose: RunPurpose::Work,
            task: None,
            parent,
        }),
    );
    let s = b.state();
    assert_eq!(s.latest_run(docs).unwrap().run.id, RunId::from_u128(4343));
    assert!(s.runs().any(|r| r.run.id == task_run && r.is_open()));
    assert!(s.delegates(docs), "its open task run still waits on Proof");
    assert_eq!(s.parent_of(docs), Some(f.backend));

    let back: ProjectState = serde_json::from_str(&serde_json::to_string(s).unwrap()).unwrap();
    assert_eq!(&back, s, "a loaded snapshot rebuilds the lineage");
}
