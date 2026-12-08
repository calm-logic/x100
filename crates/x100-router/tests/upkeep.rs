mod common;

use std::time::Duration;

use common::*;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::DaemonEvent;
use x100_core::harness::Machine;
use x100_core::id::HarnessId;
use x100_core::id::JobId;
use x100_core::inbox::InboxItem;
use x100_core::money::Money;
use x100_core::run::{PlannedReason, RetireReason, Unfit};
use x100_core::settings::DaemonSetting;
use x100_core::testing::START;
use x100_core::time::Timestamp;
use x100_router::{LONG_CACHE_LIFETIME, Upkeep, hand_off, upkeep, warm_until, warm_until_with};

struct Case {
    mid_task: bool,
    context_used: u64,
    carried: usize,
    age: Duration,
    accepted: bool,
    compaction: bool,
    allowed: bool,
}

fn base() -> Case {
    Case {
        mid_task: false,
        context_used: 10_000,
        carried: 1,
        age: Duration::from_secs(60),
        accepted: false,
        compaction: true,
        allowed: true,
    }
}

fn run(c: &Case) -> Upkeep {
    let allowed = if c.allowed { vec![CHEAP] } else { vec![DEAR] };
    let mut p = Project::new(
        &allowed,
        EffortRange::FULL,
        Money::from_dollars(10),
        Money::from_dollars(50),
    );
    if c.mid_task {
        p.task(Effort::Low);
    } else {
        p.deliver(
            p.team_lead,
            InboxItem::Job {
                job: JobId::from_u128(9),
                note: "n".into(),
            },
        );
    }
    let mut warm = p.warm(small(), Effort::Low, c.context_used);
    warm.carried = (0..c.carried as u128)
        .map(x100_core::id::TaskId::from_u128)
        .collect();
    warm.accepted = c.accepted;
    let mut events = vec![DaemonEvent::MachineAdded(Machine {
        id: MACHINE,
        name: "local".into(),
        harnesses: vec![CHEAP, DEAR],
        cap: 8,
        passed_over: Vec::new(),
    })];
    events.extend(
        harnesses(c.compaction)
            .into_iter()
            .map(DaemonEvent::HarnessAdded),
    );
    events.push(DaemonEvent::SettingChanged(
        DaemonSetting::RetireAfterTasks(3),
    ));
    let daemon = fold_daemon(events);
    let installed = installed();
    let occupancy = occupied(1, None);
    let now = p.state().lease(warm.lease).unwrap().started + c.age;
    upkeep(
        &world(&daemon, p.state(), &installed, &occupancy, now),
        &warm,
    )
}

#[test]
fn warm_connections_are_kept_or_ended_by_the_table() {
    let retire = Upkeep::End;
    let four_hours = Duration::from_secs(4 * 3600);
    let cases: Vec<(&str, Case, Upkeep)> = vec![
        ("an ordinary warm connection is kept", base(), Upkeep::Keep),
        (
            "past retire_at_context between tasks it is kept: its next turn decides compacting",
            Case {
                context_used: 110_000,
                ..base()
            },
            Upkeep::Keep,
        ),
        (
            "past retire_at_context mid-task it is kept: its next turn decides compacting",
            Case {
                context_used: 150_000,
                mid_task: true,
                ..base()
            },
            Upkeep::Keep,
        ),
        (
            "after carrying the set number of tasks it is retired",
            Case {
                carried: 3,
                ..base()
            },
            retire(RetireReason::TooManyTasks),
        ),
        (
            "once older than the set age it is retired",
            Case {
                age: four_hours,
                ..base()
            },
            retire(RetireReason::TooOld),
        ),
        (
            "after an accepted task it waits for its next turn to compact",
            Case {
                accepted: true,
                compaction: false,
                ..base()
            },
            Upkeep::Keep,
        ),
        (
            "a harness the builder turned off finishes its turn and goes",
            Case {
                allowed: false,
                mid_task: true,
                ..base()
            },
            Upkeep::End(RetireReason::Unfit(Unfit::Disallowed)),
        ),
    ];
    let mut failed = Vec::new();
    for (name, case, expect) in cases {
        let got = run(&case);
        if got != expect {
            failed.push(format!("{name}: expected {expect:?}, got {got:?}"));
        }
    }
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

#[test]
fn the_warm_period_is_the_models_cache_lifetime() {
    let mut p = Project::new(
        &[CHEAP],
        EffortRange::FULL,
        Money::from_dollars(10),
        Money::from_dollars(50),
    );
    p.task(Effort::Low);
    let warm = p.warm(small(), Effort::Low, 10);
    let daemon = daemon(8, &[]);
    let now = Timestamp::from_millis(START.as_millis() + 1_000);
    let rec = p.state().lease(warm.lease).unwrap();
    assert_eq!(
        warm_until(&daemon, &rec.grant, now),
        now + Duration::from_secs(300)
    );
    assert_eq!(
        warm_until_with(&daemon, &rec.grant, now, None),
        now + Duration::from_secs(300)
    );
    assert_eq!(
        warm_until_with(&daemon, &rec.grant, now, Some(LONG_CACHE_LIFETIME)),
        now + LONG_CACHE_LIFETIME,
        "an observed 1h cache write extends the warm lifetime beyond the 5m default"
    );
    assert_eq!(
        warm_until_with(&daemon, &rec.grant, now, Some(Duration::from_secs(60))),
        now + Duration::from_secs(300),
        "a shorter observed lifetime never shrinks the model's published cache lifetime"
    );
}

fn hand_off_of(
    allowed: &[HarnessId],
    task_needs: Effort,
    narrow_to: Option<EffortRange>,
    context_used: u64,
) -> Option<PlannedReason> {
    let mut p = Project::new(
        allowed,
        EffortRange::FULL,
        Money::from_dollars(10),
        Money::from_dollars(50),
    );
    p.task(Effort::Low);
    let warm = p.warm(small(), Effort::Low, context_used);
    p.task(task_needs);
    if let Some(range) = narrow_to {
        p.set_effort(p.team_lead, range);
    }
    let daemon = daemon(8, &[]);
    let installed = installed();
    let occupancy = occupied(1, None);
    let now = p.state().lease(warm.lease).unwrap().started;
    hand_off(
        &world(&daemon, p.state(), &installed, &occupancy, now),
        warm.lease,
    )
}

#[test]
fn a_connection_mid_task_hands_off_for_each_planned_reason() {
    let both = [CHEAP];
    let range = |a, b| Some(EffortRange::new(a, b).unwrap());
    let cases: Vec<(&str, Option<PlannedReason>, Option<PlannedReason>)> = vec![
        (
            "an ordinary connection goes on",
            hand_off_of(&both, Effort::Low, None, 10_000),
            None,
        ),
        (
            "past retire_at_context it goes on: a last turn would run past the share, so its next \
             turn compacts it or gives the work to a new connection",
            hand_off_of(&both, Effort::Low, None, 150_000),
            None,
        ),
        (
            "its task needs more effort than it runs at",
            hand_off_of(&both, Effort::Medium, None, 10_000),
            Some(PlannedReason::EffortChanged),
        ),
        (
            "its agent's range no longer holds it",
            hand_off_of(
                &both,
                Effort::Low,
                range(Effort::Medium, Effort::Max),
                10_000,
            ),
            Some(PlannedReason::RangeNarrowed),
        ),
        (
            "the builder disallowed its harness",
            hand_off_of(&[DEAR], Effort::Low, None, 10_000),
            Some(PlannedReason::Disallowed),
        ),
    ];
    let failed: Vec<String> = cases
        .into_iter()
        .filter(|(_, got, expect)| got != expect)
        .map(|(name, got, expect)| format!("{name}: expected {expect:?}, got {got:?}"))
        .collect();
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}
