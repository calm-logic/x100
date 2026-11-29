//! Reflection's tools, `read_log` and `propose_change`, as the folded state alone decides them:
//! the setting chooses between committing at once and a trial, a correction cites the log, and a
//! team change is the one event the builder's approval, or the chief under the project's setting,
//! appends.

use x100_core::agent::AgentState;
use x100_core::effort::EffortRange;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::memory::NoteName;
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::team::{LeadSpec, TeamChange, TeamStep};
use x100_core::testing::deploy_skill;
use x100_core::tool::{Proposal, ToolCall};
use x100_core::trial::{EvalItem, EvalSet, TrialChange};

use super::{Scene, scene};
use crate::tools::MemoryPlan;

pub(super) fn edit() -> ToolCall {
    ToolCall::ProposeChange(Proposal::Trial {
        change: TrialChange::EditSkill {
            skill: deploy_skill(),
            body: "---\nname: deploy\ndescription: d\n---\n\nBetter.\n".into(),
        },
        eval: EvalSet {
            items: vec![EvalItem::Probe {
                question: "q".into(),
                answer: "a".into(),
            }],
            runs_per_arm: 3,
        },
        signals: Vec::new(),
    })
}

fn trials_on(s: &mut Scene) {
    let seq = s.state.seq().unwrap().0 + 1;
    let e = Envelope {
        seq: Seq(seq),
        at: s.f.log.last().unwrap().at,
        by: Actor::Builder,
        event: ProjectEvent::SettingChanged(SettingChange::TrialBeforeCommit(true)),
    };
    s.state.apply(&e).unwrap();
}

#[test]
fn only_the_ceo_reflects_and_reads_within_the_log() {
    let s = scene();
    let last = s.state.seq().unwrap().0;
    let read = |from: u64, to: Option<u64>| ToolCall::ReadLog {
        from: Seq(from),
        to: to.map(Seq),
    };
    assert!(
        s.refused(s.f.tech, &read(1, None))
            .contains("only the chief")
    );
    assert!(s.refused(s.f.tech, &edit()).contains("only the chief"));
    let plan = s.call(s.f.ceo, &read(5, Some(last + 50))).unwrap();
    assert_eq!(
        plan.memory,
        Some(MemoryPlan::ReadLog {
            from: Seq(5),
            to: last
        })
    );
    assert!(
        s.refused(s.f.ceo, &read(0, None))
            .contains("runs from event 1")
    );
    assert!(
        s.refused(s.f.ceo, &read(last + 1, None))
            .contains("runs from event 1")
    );
    assert!(s.refused(s.f.ceo, &read(9, Some(4))).contains("before"));
}

#[test]
fn the_setting_decides_between_committing_at_once_and_a_trial() {
    let mut s = scene();
    let off = s.call(s.f.ceo, &edit()).unwrap();
    assert!(off.trial.is_none());
    assert!(matches!(off.memory, Some(MemoryPlan::Commit { .. })));
    trials_on(&mut s);
    let on = s.call(s.f.ceo, &edit()).unwrap();
    assert!(on.memory.is_none() && on.trial.is_some());
    // Whatever the setting, a compaction must keep some note.
    let empty = ToolCall::ProposeChange(Proposal::Trial {
        change: TrialChange::CompactMemory {
            agent: s.f.tech,
            notes: vec![],
        },
        eval: EvalSet {
            items: vec![],
            runs_per_arm: 3,
        },
        signals: Vec::new(),
    });
    assert!(s.refused(s.f.ceo, &empty).contains("cannot keep none"));
}

#[test]
fn a_correction_cites_events_in_the_log_and_is_never_a_trial() {
    let mut s = scene();
    trials_on(&mut s);
    let correct = |sources: Vec<Seq>| {
        ToolCall::ProposeChange(Proposal::Correction {
            agent: s.f.tech,
            note: NoteName("Deploys".into()),
            body: "Deploys go through make ship.".into(),
            sources,
            signals: Vec::new(),
        })
    };
    let plan = s.call(s.f.ceo, &correct(vec![Seq(3)])).unwrap();
    assert!(plan.trial.is_none(), "corrections are never put on trial");
    assert_eq!(
        plan.memory,
        Some(MemoryPlan::Correct {
            agent: s.f.tech,
            note: NoteName("deploys.md".into()),
            body: "Deploys go through make ship.".into(),
            sources: vec![Seq(3)],
        })
    );
    assert!(
        s.refused(s.f.ceo, &correct(vec![]))
            .contains("cites the events")
    );
    let beyond = Seq(s.state.seq().unwrap().0 + 1);
    assert!(
        s.refused(s.f.ceo, &correct(vec![beyond]))
            .contains("not in the log")
    );
}

#[test]
fn a_team_change_is_the_one_event_its_approval_appends() {
    let s = scene();
    let team = |changes: Vec<TeamChange>, telemetry: &str| {
        ToolCall::ProposeChange(Proposal::Team {
            changes,
            telemetry: telemetry.into(),
            team_toml: String::new(),
            signals: vec![super::signal()],
        })
    };
    let lead = TeamChange::AddLead(LeadSpec {
        role: "Ops".into(),
        charter: "Keeps it running.".into(),
        effort: EffortRange::FULL,
        budget: Money::from_dollars(1),
    });
    let telemetry = "Deploys failed 4 of 6 times in the log (#120, #188); nobody owns them.";
    let after = s.folds(s.f.ceo, &team(vec![lead.clone()], telemetry));
    assert!(
        after.agents().any(|a| a.role == "Ops"),
        "the new lead joins once the events are appended"
    );
    assert!(
        s.refused(s.f.ceo, &team(vec![lead], "  "))
            .contains("telemetry")
    );
    assert!(
        s.refused(s.f.ceo, &team(vec![], telemetry))
            .contains("at least one")
    );
    // An agent at work is not retired from under its task.
    let busy = s
        .state
        .agents()
        .find(|a| a.id != s.f.ceo && !a.open_tasks.is_empty())
        .unwrap()
        .id;
    let retire = team(vec![TeamChange::Retire { agent: busy }], telemetry);
    assert!(s.refused(s.f.ceo, &retire).contains("at work"));
    let ceo = team(vec![TeamChange::Retire { agent: s.f.ceo }], telemetry);
    assert!(!s.refused(s.f.ceo, &ceo).is_empty());
    // An idle agent is retired.
    let idle = s
        .state
        .agents()
        .find(|a| {
            a.state == AgentState::Idle
                && a.open_tasks.is_empty()
                && a.id != s.f.ceo
                && s.state.children(a.id).is_empty()
        })
        .expect("Fernleaf has an idle agent with nobody under it");
    let plan = s
        .call(
            s.f.ceo,
            &team(vec![TeamChange::Retire { agent: idle.id }], telemetry),
        )
        .unwrap();
    assert!(plan.events.iter().any(|(_, e)| matches!(
        e,
        ProjectEvent::TeamChanged(c) if c.steps == [TeamStep::Retire { agent: idle.id }]
    )));
    // A lead's workers fold into another lead, never into the chief, which runs no workers.
    let idle_lead = s
        .state
        .agents()
        .find(|a| {
            a.state == AgentState::Idle
                && a.open_tasks.is_empty()
                && matches!(
                    s.state.project().unwrap().team.position(a.id),
                    Some(x100_core::agent::Position::Lead { .. })
                )
        })
        .expect("Fernleaf has an idle lead")
        .id;
    let into_chief = team(
        vec![TeamChange::Fold {
            lead: idle_lead,
            into: s.f.ceo,
        }],
        telemetry,
    );
    let refused = s.refused(s.f.ceo, &into_chief);
    assert!(refused.contains("is not a lead"), "{refused}");
    let into_tech = team(
        vec![TeamChange::Fold {
            lead: idle_lead,
            into: s.f.tech,
        }],
        telemetry,
    );
    s.folds(s.f.ceo, &into_tech);
}

fn cited(signals: Vec<Seq>) -> ToolCall {
    let ToolCall::ProposeChange(Proposal::Trial { change, eval, .. }) = edit() else {
        unreachable!("edit is a trial")
    };
    ToolCall::ProposeChange(Proposal::Trial {
        change,
        eval,
        signals,
    })
}

#[test]
fn a_proposal_cites_signals_and_one_made_in_a_reflection_given_signals_must() {
    let mut s = scene();
    let sent_back = s
        .state
        .signals()
        .iter()
        .find(|g| g.kind == x100_core::signal::SignalKind::SentBack)
        .expect("Fernleaf sends work back")
        .seq;
    assert!(
        s.refused(s.f.ceo, &cited(vec![Seq(1)]))
            .contains("made no signal")
    );
    assert!(s.call(s.f.ceo, &edit()).is_ok(), "outside a reflection");
    let task = x100_core::id::TaskId::from_u128(77);
    let at = s.f.log.last().unwrap().at;
    let opened = ProjectEvent::TaskOpened {
        task: x100_core::task::Task {
            id: task,
            title: "Reflect".into(),
            ask: "Reflect.".into(),
            part: None,
            raised_by: x100_core::party::Party::Builder,
            attachments: vec![],
            parent: None,
            serves: None,
            also_serves: vec![],
            spec_ids: vec![],
            codebases: vec![],
            level: x100_core::task::Level::Task,
            produces: vec![],
        },
        opening: x100_core::task::Opening::Delegated(x100_core::task::Assignment {
            delegator: x100_core::party::Party::Builder,
            assignee: s.f.ceo,
            effort: x100_core::effort::Effort::Medium,
            models: vec![],
            handed_from: None,
        }),
    };
    let started = ProjectEvent::ReflectionStarted(x100_core::signal::Reflection {
        task,
        trigger: x100_core::signal::Trigger::Schedule,
    });
    for event in [opened, started] {
        let seq = Seq(s.state.seq().unwrap().0 + 1);
        let e = Envelope {
            seq,
            at,
            by: Actor::Daemon,
            event,
        };
        s.state.apply(&e).unwrap();
    }
    assert!(s.state.open_reflection().unwrap().signals > 0);
    assert!(s.refused(s.f.ceo, &edit()).contains("name in `signals`"));
    assert!(s.call(s.f.ceo, &cited(vec![sent_back])).is_ok());
}

/// A reflection opens at the top of the tree naming no spec, as only the daemon opens one, and no
/// work goes under it: it merges nothing, so work under it would be lost, and it would put work on
/// the product beside the specs.
#[test]
fn no_work_is_delegated_under_a_reflection() {
    let mut s = scene();
    let task = x100_core::id::TaskId::from_u128(78);
    let at = s.f.log.last().unwrap().at;
    let opened = ProjectEvent::TaskOpened {
        task: x100_core::task::Task {
            id: task,
            title: "Reflect".into(),
            ask: "Reflect.".into(),
            part: None,
            raised_by: x100_core::party::Party::Builder,
            attachments: vec![],
            parent: None,
            serves: None,
            also_serves: vec![],
            spec_ids: vec![],
            codebases: vec![],
            level: x100_core::task::Level::Task,
            produces: vec![],
        },
        opening: x100_core::task::Opening::Delegated(x100_core::task::Assignment {
            delegator: x100_core::party::Party::Builder,
            assignee: s.f.ceo,
            effort: x100_core::effort::Effort::Medium,
            models: vec![],
            handed_from: None,
        }),
    };
    let started = ProjectEvent::ReflectionStarted(x100_core::signal::Reflection {
        task,
        trigger: x100_core::signal::Trigger::Schedule,
    });
    let apply = |s: &mut Scene, event| {
        let seq = Seq(s.state.seq().unwrap().0 + 1);
        let e = Envelope {
            seq,
            at,
            by: Actor::Daemon,
            event,
        };
        s.state.apply(&e).unwrap();
    };
    apply(&mut s, opened);
    apply(&mut s, started);
    let work = s.state.agent(s.f.ceo).unwrap().open_tasks.clone();
    assert_eq!(
        work.len(),
        2,
        "the chief holds the builder's work and the reflection"
    );
    let other = *work.iter().find(|t| **t != task).unwrap();
    let tech = s.f.tech;
    let give = |parent| ToolCall::Delegate {
        to: x100_core::tool::Delegatee::Child(tech),
        task: x100_core::tool::Delegated::New {
            title: "Add a footer".into(),
            ask: "Add it.".into(),
            attachments: vec![],
            parent,
            spec_links: vec![],
            spec_ids: vec![],
            codebases: vec![],
            level: Some(x100_core::task::Level::Task),
            produces: vec![x100_core::task::Output::Code],
        },
        effort: x100_core::effort::Effort::Low,
        priority: Default::default(),
        models: vec![],
    };
    let refused = |s: &Scene, parent| {
        let said = s.refused(s.f.ceo, &give(parent));
        assert!(said.contains("merges nothing"), "{parent:?}: {said}");
        assert!(said.contains("`start_task`"), "{parent:?}: {said}");
    };
    refused(&s, Some(task));
    let after = s.folds(s.f.ceo, &give(None));
    let footer = after
        .tasks()
        .find(|t| t.task.title == "Add a footer")
        .unwrap();
    assert_eq!(
        footer.task.parent,
        Some(other),
        "under the work, not the reflection"
    );

    let done = x100_core::task::Report {
        outcome: x100_core::task::Outcome::Completed,
        summary: "Done.".into(),
        shown: x100_core::evidence::Shown::Nothing,
    };
    apply(
        &mut s,
        ProjectEvent::Task {
            task: other,
            event: x100_core::task::TaskEvent::Reported(done),
        },
    );
    assert_eq!(s.state.agent(s.f.ceo).unwrap().open_tasks, [task]);
    refused(&s, None);
}
