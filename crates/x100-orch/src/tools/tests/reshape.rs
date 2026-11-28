//! R3: a team change is one event that records what each step replaced, every kind is reverted
//! from the log alone to the team it found, a revert the team has moved on from is refused with
//! why, only the builder reverts or turns the setting on, and the lab's rule for skills and
//! memories is the same whatever the setting.

use std::collections::BTreeMap;

use x100_core::agent::{AgentEvent, Position};
use x100_core::effort::EffortRange;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{ChangedBy, Corrupt, ProjectState};
use x100_core::id::{AgentId, InboxItemId, JobId};
use x100_core::inbox::InboxItem;
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::team::{LeadSpec, TeamChange, TeamChanged, TeamStep};
use x100_core::tool::{Proposal, ToolCall};

use super::{Scene, scene};
use crate::tools::MemoryPlan;

/// The team as the builder sees it: every agent on it and not retired, with its role, charter
/// and place.
type Live = BTreeMap<AgentId, (String, String, Position)>;

fn live(state: &ProjectState) -> Live {
    let team = &state.project().unwrap().team;
    state
        .agents()
        .filter(|a| !team.is_retired(a.id))
        .map(|a| {
            let place = team.position(a.id).unwrap().clone();
            (a.id, (a.role.clone(), a.charter.clone(), place))
        })
        .collect()
}

fn propose(changes: Vec<TeamChange>) -> ToolCall {
    ToolCall::ProposeChange(Proposal::Team {
        changes,
        telemetry: "Product's research sat idle for the last three rounds (#40, #52).".into(),
        team_toml: String::new(),
        signals: vec![super::signal()],
    })
}

fn push(state: &mut ProjectState, by: Actor, event: ProjectEvent) -> Result<Seq, Corrupt> {
    let seq = Seq(state.seq().unwrap().0 + 1);
    let at = state.project().unwrap().created;
    state
        .apply(&Envelope { seq, at, by, event })
        .map(|_| seq)
        .map_err(|e| e.cause)
}

/// The chief's change as the desk appends it, and the seq of its event.
fn change(s: &mut Scene, changes: Vec<TeamChange>) -> Seq {
    s.state = s.folds(s.f.ceo, &propose(changes));
    s.state.team_history().last().unwrap().seq
}

/// The builder's revert, as `team.revert` appends it.
fn revert(state: &mut ProjectState, seq: Seq) -> Result<Seq, String> {
    let undo = state.revert(seq).map_err(|e| e.0)?;
    Ok(push(state, Actor::Builder, ProjectEvent::TeamChanged(undo)).expect("a revert folds"))
}

fn ops() -> LeadSpec {
    LeadSpec {
        role: "Ops".into(),
        charter: "Keeps it running.".into(),
        effort: EffortRange::FULL,
        budget: Money::from_dollars(1),
        driver: None,
    }
}

#[test]
fn every_kind_of_change_is_reverted_to_the_team_it_found() {
    let base = scene();
    let (product, marketing, frontend, research) = (
        base.f.product,
        base.f.marketing,
        base.f.frontend,
        base.f.research,
    );
    let kinds = [
        ("add a lead", vec![TeamChange::AddLead(ops())]),
        (
            "fold one into another",
            vec![TeamChange::Fold {
                lead: product,
                into: marketing,
            }],
        ),
        (
            "promote a worker",
            vec![TeamChange::Promote {
                worker: frontend,
                effort: EffortRange::FULL,
                budget: Money::from_dollars(2),
            }],
        ),
        ("retire one", vec![TeamChange::Retire { agent: marketing }]),
        (
            "rewrite a charter",
            vec![TeamChange::Charter {
                agent: research,
                charter: "Reads the competition every round.".into(),
            }],
        ),
    ];
    for (kind, changes) in kinds {
        let mut s = scene();
        let before = live(&s.state);
        let seq = change(&mut s, changes);
        let applied = live(&s.state);
        assert_ne!(applied, before, "{kind}: the change changed the team");
        let undone = revert(&mut s.state, seq).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(
            live(&s.state),
            before,
            "{kind}: the revert restores it whole"
        );
        let history = s.state.team_history();
        let (done, back) = (&history[history.len() - 2], &history[history.len() - 1]);
        assert_eq!(done.reverted_by, Some(undone), "{kind}");
        assert_eq!(back.by, ChangedBy::Reverted, "{kind}");
        assert_eq!(back.change.reverts, Some(seq), "{kind}");
        let again = s.state.revert(seq).unwrap_err().0;
        assert!(again.contains("reverted already"), "{kind}: {again}");
    }
}

#[test]
fn each_step_records_what_it_replaced() {
    let mut s = scene();
    let (product, marketing, research) = (s.f.product, s.f.marketing, s.f.research);
    let seq = change(
        &mut s,
        vec![TeamChange::Fold {
            lead: product,
            into: marketing,
        }],
    );
    let record = s.state.team_change(seq).unwrap();
    // The scene's action is never decided by the builder, so the change reads as the chief's.
    assert_eq!(record.by, ChangedBy::Chief);
    assert_eq!(
        record.change.steps,
        [
            TeamStep::Move {
                agent: research,
                from: product,
                to: marketing,
            },
            TeamStep::Retire { agent: product },
        ]
    );
    assert!(record.change.why.contains("sat idle"));
}

#[test]
fn a_charter_rewritten_twice_is_reverted_latest_first() {
    let mut s = scene();
    let research = s.f.research;
    let first = s.state.agent(research).unwrap().charter.clone();
    let rewrite = |to: &str| {
        vec![TeamChange::Charter {
            agent: research,
            charter: to.into(),
        }]
    };
    let one = change(&mut s, rewrite("Reads the competition."));
    let two = change(&mut s, rewrite("Reads the competition and the reviews."));
    let refused = s.state.revert(one).unwrap_err().0;
    assert!(refused.contains("rewritten since"), "{refused}");
    revert(&mut s.state, two).unwrap();
    assert_eq!(
        s.state.agent(research).unwrap().charter,
        "Reads the competition."
    );
    revert(&mut s.state, one).unwrap();
    assert_eq!(s.state.agent(research).unwrap().charter, first);
}

#[test]
fn a_lead_added_goes_with_the_idle_workers_it_took_on_but_not_while_at_work() {
    let mut s = scene();
    let before = live(&s.state);
    let seq = change(&mut s, vec![TeamChange::AddLead(ops())]);
    let lead = s.state.agents().find(|a| a.role == "Ops").unwrap().id;
    let worker = AgentId::from_u128(0x0b5);
    let hired = x100_core::agent::Agent {
        id: worker,
        role: "Pager".into(),
        charter: "Answers the pager.".into(),
        position: Position::Worker {
            parent: lead,
            effort: None,
            manager: false,
            budget: None,
        },
        appearance: Default::default(),
        driver: None,
        max_concurrency: 1,
    };
    push(
        &mut s.state,
        Actor::Agent(lead),
        ProjectEvent::AgentAdded(hired),
    )
    .unwrap();
    assert_eq!(
        s.state.team_history().len(),
        2,
        "a worker joining is no team change"
    );
    let mut busy = s.state.clone();
    let given = ProjectEvent::Agent {
        agent: worker,
        event: AgentEvent::Delivered {
            item: InboxItemId::from_u128(0x1ee),
            what: InboxItem::Job {
                job: JobId::from_u128(0x10b),
                note: "Check the pager.".into(),
            },
        },
    };
    push(&mut busy, Actor::Daemon, given).unwrap();
    let refused = busy.revert(seq).unwrap_err().0;
    assert!(refused.contains("Pager is at work"), "{refused}");
    revert(&mut s.state, seq).unwrap();
    assert_eq!(live(&s.state), before);
    let team = &s.state.project().unwrap().team;
    assert!(team.is_retired(lead) && team.is_retired(worker));
}

#[test]
fn a_fold_whose_worker_has_moved_since_is_not_reverted() {
    let mut s = scene();
    let (product, marketing, tech) = (s.f.product, s.f.marketing, s.f.tech);
    let first = change(
        &mut s,
        vec![TeamChange::Fold {
            lead: product,
            into: marketing,
        }],
    );
    change(
        &mut s,
        vec![TeamChange::Fold {
            lead: marketing,
            into: tech,
        }],
    );
    let refused = s.state.revert(first).unwrap_err().0;
    assert!(refused.contains("has moved since"), "{refused}");
}

#[test]
fn the_first_team_from_an_older_log_is_in_the_history_and_is_not_reverted() {
    let s = scene();
    let history = s.state.team_history();
    assert_eq!(history.len(), 1, "{history:?}");
    let formed = &history[0];
    assert_eq!(formed.by, ChangedBy::Formed);
    let roles: Vec<&str> = formed
        .change
        .steps
        .iter()
        .map(|st| match st {
            TeamStep::Join(a) => a.role.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(roles, ["Tech", "Product", "Marketing"]);
    assert!(
        s.state
            .revert(formed.seq)
            .unwrap_err()
            .0
            .contains("first team")
    );
}

#[test]
fn only_the_builder_turns_the_setting_on_or_reverts() {
    let mut s = scene();
    let on = ProjectEvent::SettingChanged(SettingChange::ReshapeTeam(true));
    let by_chief = push(&mut s.state.clone(), Actor::Agent(s.f.ceo), on.clone());
    assert_eq!(by_chief, Err(Corrupt::BuildersOnly));
    push(&mut s.state, Actor::Builder, on).unwrap();
    assert!(s.state.project().unwrap().settings.reflection.reshape_team);
    let seq = change(&mut s, vec![TeamChange::AddLead(ops())]);
    let undo = s.state.revert(seq).unwrap();
    let by_chief = push(
        &mut s.state.clone(),
        Actor::Agent(s.f.ceo),
        ProjectEvent::TeamChanged(undo.clone()),
    );
    assert_eq!(by_chief, Err(Corrupt::BuildersOnly));
    push(
        &mut s.state,
        Actor::Builder,
        ProjectEvent::TeamChanged(undo),
    )
    .unwrap();
}

/// The action that carries a change, recorded and allowed as the desk would, and the change.
fn carried(s: &mut Scene, steps: Vec<TeamStep>) -> (x100_core::id::ActionId, TeamChanged) {
    let id = x100_core::id::ActionId::from_u128(0xbad);
    let ceo = Actor::Agent(s.f.ceo);
    let action = x100_core::action::Action {
        id,
        agent: s.f.ceo,
        request: x100_core::action::Request::Tool {
            driver: x100_core::id::DriverId::from_u128(1),
            call: propose(vec![]),
        },
    };
    let classified =
        x100_core::action::ActionEvent::Classified(x100_core::action::Classification {
            kind: x100_core::action::ActionKind::TeamChange,
            risk: x100_core::action::Risk::Low,
            by: x100_core::action::ClassifiedBy::Rules,
            why: "the chief's own [tool.team_change.chief]".into(),
        });
    push(&mut s.state, ceo, ProjectEvent::ActionProposed(action)).unwrap();
    for event in [classified, x100_core::action::ActionEvent::Allowed] {
        let ruled = ProjectEvent::Action { action: id, event };
        push(&mut s.state, Actor::Daemon, ruled).unwrap();
    }
    let change = TeamChanged {
        action: Some(id),
        signals: vec![s.state.signals()[0].seq],
        why: "w".into(),
        steps,
        reverts: None,
    };
    (id, change)
}

#[test]
fn a_step_that_misstates_what_it_replaced_does_not_fold() {
    let mut s = scene();
    let (research, product, marketing) = (s.f.research, s.f.product, s.f.marketing);
    let wrong = vec![TeamStep::Move {
        agent: research,
        from: marketing,
        to: product,
    }];
    let (_, change) = carried(&mut s, wrong);
    let folded = push(
        &mut s.state,
        Actor::Agent(s.f.ceo),
        ProjectEvent::TeamChanged(change),
    );
    assert_eq!(folded, Err(Corrupt::NotAsStated));
}

/// The fold stands behind the gate: the chief's own change that cites no signal, or an event that
/// made none beside one that did, does not fold, so a later build's planner bug cannot append one.
/// The same change citing a signal folds as the chief's.
#[test]
fn a_chiefs_own_change_that_cites_no_signal_does_not_fold() {
    let not_a_signal = Seq(1);
    let past = Seq(9_999_999);
    let first = scene().state.signals()[0].seq;
    assert!(
        scene()
            .state
            .signals()
            .iter()
            .all(|g| g.seq != not_a_signal)
    );
    for cited in [
        vec![],
        vec![not_a_signal],
        vec![first, not_a_signal],
        vec![past],
    ] {
        let mut s = scene();
        let marketing = s.f.marketing;
        let (_, mut change) = carried(&mut s, vec![TeamStep::Retire { agent: marketing }]);
        change.signals = cited.clone();
        let ceo = Actor::Agent(s.f.ceo);
        let folded = push(&mut s.state, ceo, ProjectEvent::TeamChanged(change));
        assert_eq!(folded, Err(Corrupt::NotSignals), "{cited:?}");
    }
    let mut s = scene();
    let marketing = s.f.marketing;
    let (_, change) = carried(&mut s, vec![TeamStep::Retire { agent: marketing }]);
    let ceo = Actor::Agent(s.f.ceo);
    push(&mut s.state, ceo, ProjectEvent::TeamChanged(change)).unwrap();
    assert_eq!(s.state.team_history().last().unwrap().by, ChangedBy::Chief);
}

/// One proposal changes the team once at most: once its action has ended, a second application
/// of it, as a restart that replayed the call would make, does not fold.
#[test]
fn a_proposal_changes_the_team_once_at_most() {
    let mut s = scene();
    let marketing = s.f.marketing;
    let (id, change) = carried(&mut s, vec![TeamStep::Retire { agent: marketing }]);
    let ceo = Actor::Agent(s.f.ceo);
    push(&mut s.state, ceo, ProjectEvent::TeamChanged(change.clone())).unwrap();
    let done = ProjectEvent::Action {
        action: id,
        event: x100_core::action::ActionEvent::CarriedOut,
    };
    push(&mut s.state, Actor::Daemon, done).unwrap();
    let again = push(&mut s.state, ceo, ProjectEvent::TeamChanged(change));
    assert_eq!(again, Err(Corrupt::Duplicate));
}

#[test]
fn the_setting_leaves_the_labs_rule_for_skills_and_memories_as_it_is() {
    let mut s = scene();
    for on in [
        SettingChange::ReshapeTeam(true),
        SettingChange::TrialBeforeCommit(true),
    ] {
        push(
            &mut s.state,
            Actor::Builder,
            ProjectEvent::SettingChanged(on),
        )
        .unwrap();
    }
    let trial = super::reflect::edit();
    let on = s.call(s.f.ceo, &trial).unwrap();
    assert!(
        on.trial.is_some() && on.memory.is_none(),
        "still tried first"
    );
    push(
        &mut s.state,
        Actor::Builder,
        ProjectEvent::SettingChanged(SettingChange::TrialBeforeCommit(false)),
    )
    .unwrap();
    let off = s.call(s.f.ceo, &trial).unwrap();
    assert!(off.trial.is_none());
    assert!(matches!(off.memory, Some(MemoryPlan::Commit { .. })));
}

#[test]
fn a_change_the_limits_refuse_is_refused_whatever_the_setting() {
    let mut s = scene();
    push(
        &mut s.state,
        Actor::Builder,
        ProjectEvent::SettingChanged(SettingChange::ReshapeTeam(true)),
    )
    .unwrap();
    let tech = s.f.tech;
    let marketing = s.f.marketing;
    let over = TeamChange::AddLead(LeadSpec {
        budget: Money::from_dollars(40),
        ..ops()
    });
    for (changes, why) in [
        (vec![over], "budget"),
        (vec![TeamChange::Retire { agent: tech }], "at work"),
        (
            vec![TeamChange::Fold {
                lead: marketing,
                into: s.f.ceo,
            }],
            "is not a lead",
        ),
        (
            vec![TeamChange::Charter {
                agent: s.f.ceo,
                charter: "Do the work yourself.".into(),
            }],
            "the builder's",
        ),
    ] {
        let refused = s.refused(s.f.ceo, &propose(changes));
        assert!(refused.contains(why), "{why}: {refused}");
    }
}

/// A charter a team change writes, for a new lead or an agent already on the team, is at most
/// [`CHARTER_CHARS`] characters, whoever applies the change.
#[test]
fn a_charter_longer_than_the_limit_is_refused() {
    use crate::tools::reflect::CHARTER_CHARS;
    let s = scene();
    let research = s.f.research;
    let changes = |charter: String| {
        [
            TeamChange::AddLead(LeadSpec {
                charter: charter.clone(),
                ..ops()
            }),
            TeamChange::Charter {
                agent: research,
                charter,
            },
        ]
    };
    for change in changes("é".repeat(CHARTER_CHARS + 1)) {
        let refused = s.refused(s.f.ceo, &propose(vec![change]));
        assert!(
            refused.contains(&format!("at most {CHARTER_CHARS} characters")),
            "{refused}"
        );
    }
    for change in changes("é".repeat(CHARTER_CHARS)) {
        s.call(s.f.ceo, &propose(vec![change]))
            .expect("the longest charter");
    }
}

/// A change reverted, its revert reverted and that reverted too is refused with the revert to
/// make now: the last of the chain, not the first revert, which is itself undone.
#[test]
fn a_chain_of_reverts_names_the_one_to_revert_now() {
    let mut s = scene();
    let before = live(&s.state);
    let first = change(&mut s, vec![TeamChange::AddLead(ops())]);
    let with_ops = live(&s.state);
    let undone = revert(&mut s.state, first).unwrap();
    let once = s.state.revert(first).unwrap_err().0;
    assert!(
        once.contains(&format!(
            "reverted already, at event {}, which is the one to revert now",
            undone.0
        )),
        "{once}"
    );
    let redone = revert(&mut s.state, undone).unwrap();
    assert_eq!(live(&s.state), with_ops);
    let last = revert(&mut s.state, redone).unwrap();
    assert_eq!(live(&s.state), before);
    assert_eq!(s.state.last_revert(first), last);
    let chained = s.state.revert(first).unwrap_err().0;
    assert!(
        chained.contains(&format!("at event {}", undone.0))
            && chained.contains(&format!("event {} is the last of the chain", last.0)),
        "{chained}"
    );
    revert(&mut s.state, last).expect("the last of the chain is the one to revert");
    assert_eq!(live(&s.state), with_ops);
}

/// The builder's stop of `agent` by name, as `projects.stop` records it for an agent on no task.
fn stop(state: &mut ProjectState, agent: AgentId) {
    let stop = x100_core::control::Stop {
        target: x100_core::control::StopTarget::Agent(agent),
        agents: vec![agent],
        tasks: vec![],
    };
    push(state, Actor::Builder, ProjectEvent::Stopped(stop)).unwrap();
}

/// R8's stop keeps an agent's work for the builder's start again, so a team change treats an
/// agent a stop holds as at work, even one on no task: retiring or folding a stopped lead, or
/// folding the lead of a stopped worker, is refused by the plan, which the chief's own change and
/// an approved one share; a revert that would demote a stopped lead is refused. A revert that
/// moves a stopped worker back under the lead it left goes through, and the stop still holds it.
#[test]
fn an_agent_a_stop_holds_is_not_retired_folded_or_demoted() {
    let base = scene();
    let (product, marketing, frontend, research) = (
        base.f.product,
        base.f.marketing,
        base.f.frontend,
        base.f.research,
    );
    let stopped = |a: AgentId| format!("({a}) is stopped by the builder");

    let mut s = scene();
    stop(&mut s.state, marketing);
    for change in [
        TeamChange::Retire { agent: marketing },
        TeamChange::Fold {
            lead: marketing,
            into: product,
        },
    ] {
        let why = s.refused(s.f.ceo, &propose(vec![change]));
        assert!(why.contains(&stopped(marketing)), "{why}");
    }

    let mut s = scene();
    assert_eq!(
        s.state.project().unwrap().team.parent(research),
        Some(product)
    );
    stop(&mut s.state, research);
    let fold = TeamChange::Fold {
        lead: product,
        into: marketing,
    };
    let why = s.refused(s.f.ceo, &propose(vec![fold.clone()]));
    assert!(why.contains(&stopped(research)), "{why}");

    let mut s = scene();
    let promoted = change(
        &mut s,
        vec![TeamChange::Promote {
            worker: frontend,
            effort: EffortRange::FULL,
            budget: Money::from_dollars(2),
        }],
    );
    stop(&mut s.state, frontend);
    let why = s.state.revert(promoted).unwrap_err().0;
    assert!(why.contains("is stopped by the builder"), "{why}");

    let mut s = scene();
    let folded = change(&mut s, vec![fold]);
    stop(&mut s.state, research);
    revert(&mut s.state, folded).expect("a stopped worker is moved back");
    let team = &s.state.project().unwrap().team;
    assert_eq!(team.parent(research), Some(product));
    assert!(!team.is_retired(product));
    assert!(
        s.state.stop_holding(research).is_some(),
        "the stop still holds it"
    );
}
