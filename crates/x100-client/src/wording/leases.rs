use x100_core::capacity::Account;
use x100_core::harness::{OneOffCall, OneOffPurpose, ProviderFailure};
use x100_core::ledger::BudgetReached;
use x100_core::money::Percent;
use x100_core::rating::{ChiefRating, Rated, Rates};
use x100_core::run::{
    BringUnder, Failure, Handoff, HandoffCause, InFlight, Incompatible, Lease, LeaseEvent,
    LeaseGrant, NextTask, OverShare, PlannedReason, RetireReason, StopReason, TakeoverCause, Unfit,
};

use super::{Names, duration, snippet};
use crate::words;

pub fn incompatible(n: &Names, why: &Incompatible) -> String {
    match why {
        Incompatible::NoEffortInRange => {
            "no allowed connection offers an effort in its range".into()
        }
        Incompatible::NothingAllowed => "no harness and model is allowed".into(),
        Incompatible::PickNotOffered(model) => format!(
            "no allowed harness offers {}, the model of the chat pick it runs on",
            model.0
        ),
        Incompatible::HarnessBlocked(h) => format!(
            "{} is blocked until a try of it works",
            words::harness(n.daemon, *h)
        ),
        Incompatible::CoolingOff(what) => format!(
            "{} \u{b7} {} is cooling off",
            words::harness(n.daemon, what.harness),
            what.model.0
        ),
        Incompatible::MachineFull { .. } => "the machine is full".into(),
        Incompatible::LoginFull { login } => format!("the login at {} is full", login.0),
        Incompatible::LoginKeptForManagers { login } => format!(
            "the login at {} keeps its last slots for the project lead and team leads",
            login.0
        ),
        Incompatible::Budget(b) => match b {
            BudgetReached::Project => "the project is at its budget".into(),
            BudgetReached::TeamLead(team_lead) => {
                format!("{} is at its budget", n.agent(*team_lead))
            }
        },
        Incompatible::Allowance {
            account,
            window,
            used,
            stops_at,
            resets_at,
        } => {
            let whose = words::account(n.daemon, account);
            let resets = resets_at.map_or_else(
                || ", and its reset time is not known".into(),
                |at| format!(", until it resets at {}", words::moment(at)),
            );
            if *used >= Percent::ALL {
                format!("the {whose} has used up its {window} window{resets}")
            } else {
                format!(
                    "the {whose} has used {}% of its {window} window and this work starts only \
                     below {}%{resets}",
                    used.value(),
                    stops_at.value()
                )
            }
        }
        Incompatible::MemoryLow { free, floor } => {
            format!("the machine has {free} of memory free, under its floor of {floor}")
        }
        Incompatible::DiskLow { free, floor } => {
            format!("the disk has {free} free, under its floor of {floor}")
        }
        Incompatible::BuildRoom {
            free,
            needed,
            builds,
        } => format!(
            "the disk has {free} free, under the {needed} that the floor and room for {builds} \
             builds of this project need"
        ),
        Incompatible::RoundOver(round) => format!("round {round} is over until it is scored"),
    }
}

pub(super) fn handoff(n: &Names, h: &Handoff) -> String {
    let from = n.lease(h.replaces);
    let cause = match &h.cause {
        HandoffCause::Takeover(TakeoverCause::Failed(f)) => format!("it failed: {}", failure(f)),
        HandoffCause::Takeover(TakeoverCause::Stopped(s)) => stop_reason(*s).to_owned(),
        HandoffCause::Planned(p) => planned(*p).to_owned(),
    };
    let left = match &h.in_flight {
        InFlight::Nothing => String::new(),
        InFlight::ToolCall { .. } => ", carrying on from a tool call in flight".into(),
        InFlight::Command { command } => format!(", carrying on from the command {command}"),
    };
    format!("taking over from {from} because {cause}{left}")
}

pub(crate) fn failure(f: &Failure) -> String {
    match f {
        Failure::ProcessExited { code: Some(c) } => format!("the process exited with code {c}"),
        Failure::ProcessExited { code: None } => "the process was ended by a signal".into(),
        Failure::StreamBroke => "its stream broke".into(),
        Failure::Error { detail, .. } | Failure::Unusable { detail, .. } => snippet(detail),
        Failure::Stalled { silent_for } => format!("it was silent for {}", duration(*silent_for)),
        Failure::LastTurnFailed => "its last turn failed".into(),
        Failure::DaemonRestarted => "the daemon restarted".into(),
        Failure::PromptTooLong { detail } => format!(
            "its prompt was too long for the model's context window ({})",
            snippet(detail)
        ),
    }
}

pub(crate) fn planned(p: PlannedReason) -> &'static str {
    match p {
        PlannedReason::ContextFull => "its context was past the share x100 keeps it under",
        PlannedReason::EffortChanged => "the effort the task needs changed",
        PlannedReason::Disallowed => "the builder stopped allowing it",
        PlannedReason::RangeNarrowed => "the effort range was narrowed",
        PlannedReason::Picked => "the builder picked another model in the chat",
    }
}

pub(crate) fn unfit(u: Unfit) -> &'static str {
    match u {
        Unfit::Disallowed => "the builder stopped allowing it",
        Unfit::CoolingOff => "its model is cooling off",
        Unfit::HarnessBlocked => "its harness is blocked until a try of it works",
        Unfit::Allowance => "its login has used what this work may use of a usage window",
        Unfit::RangeNarrowed => "the effort range was narrowed",
        Unfit::EffortChanged => "the task needs more effort than it runs at",
        Unfit::PreferredModel => "a model higher in the task's routing order fits",
        Unfit::OffTheList => "its task is to run on a list of models it is not on",
        Unfit::NotPicked => "the builder picked another model in the chat",
    }
}

pub(crate) fn retired(r: RetireReason) -> &'static str {
    match r {
        RetireReason::ContextFull => "its context was past the share x100 keeps it under",
        RetireReason::TooManyTasks => "it had done many tasks",
        RetireReason::WarmTooLong => "it was warm too long",
        RetireReason::TooOld => "it was too old",
        RetireReason::CannotCompact => "it could not compact",
        RetireReason::AgentRetired => "the agent was retired",
        RetireReason::Unfit(why) => unfit(why),
        RetireReason::SandboxChanged => {
            "what the project's sandboxes show changed, and a new sandbox shows it"
        }
        RetireReason::SlotNeeded => "another agent needed its connection slot while it sat warm",
        RetireReason::NextTask(next) => next_task(next),
    }
}

fn next_task(n: NextTask) -> &'static str {
    match n {
        NextTask::Carried => {
            "its agent moved on to its next task, and its conversation goes on in the connection there"
        }
        NextTask::Fresh => "its agent moved on to a task delegated to start fresh",
        NextTask::NoSession => {
            "its agent moved on to its next task, and its conversation could not go with it"
        }
        NextTask::Kept => {
            "its agent needed its connection slot for another of its tasks; its conversation can \
             resume on its own task"
        }
    }
}

pub(crate) fn stop_reason(s: StopReason) -> &'static str {
    match s {
        StopReason::DaemonRestarted => "the daemon restarted",
        StopReason::StoppedByBuilder => "the builder stopped its work",
        StopReason::AccessTakenBack => "the builder took back a path its sandbox showed",
    }
}

fn over_share(who: &str, o: &OverShare) -> String {
    let then = match o.then {
        BringUnder::Compact => "compacting it before its next turn",
        BringUnder::CannotCompact => {
            "its harness cannot compact, so a new connection takes its next turn"
        }
        BringUnder::StillOver => {
            "compacting left it past that, so a new connection takes its next turn"
        }
    };
    format!(
        "{who}'s context was {} full, past the {}% x100 keeps it under: {then}",
        words::context(Some(o.fill)),
        o.share.value()
    )
}

pub(super) fn lease_event(n: &Names, lease: Lease, event: &LeaseEvent) -> String {
    let who = n.lease_agent(lease);
    match event {
        LeaseEvent::TurnStarted { .. } => format!("{who} started a turn"),
        LeaseEvent::TurnEnded => format!("{who} finished a turn"),
        LeaseEvent::Launched { .. } => format!("{who}'s connection launched"),
        LeaseEvent::PromptAccepted => format!("{who}'s connection took its first prompt"),
        LeaseEvent::SteerRead { items } => match items.len() {
            1 => format!("{who} read a steer"),
            n => format!("{who} read {n} steers"),
        },
        LeaseEvent::Rewound => format!(
            "{who}'s connection never took its prompt before the daemon restarted, so its start \
             is made again"
        ),
        LeaseEvent::ItemsGiven { given, via } => {
            let how = match via {
                x100_core::run::Via::Wait => "as the answer to its wait",
                x100_core::run::Via::Steer => "as a steer",
            };
            match given.len() {
                1 => format!("{who} took what arrived {how}, without ending its turn"),
                n => format!("{who} took {n} things that arrived {how}, without ending its turn"),
            }
        }
        LeaseEvent::TurnInterrupted => format!("{who}'s turn was stopped on request"),
        LeaseEvent::ContextReported(fill) => {
            format!("{who}'s context is {} full", words::context(Some(*fill)))
        }
        LeaseEvent::OverShare(over) => over_share(&who, over),
        LeaseEvent::CompactionStarted => format!("Started compacting {who}'s context"),
        LeaseEvent::Compacted => format!("Compacted {who}'s context"),
        LeaseEvent::HandoffStarted(reason) => format!(
            "Handing {who}'s work to a new connection because {}",
            planned(*reason)
        ),
        LeaseEvent::Retired(reason) => format!("Retired {who}'s connection: {}", retired(*reason)),
        LeaseEvent::Stopped(reason) => {
            format!("Stopped {who}'s connection: {}", stop_reason(*reason))
        }
        LeaseEvent::Failed(Failure::Error {
            provider:
                Some(ProviderFailure::UsageLimit {
                    said,
                    resets_at,
                    backoff,
                }),
            ..
        }) => {
            let account = n
                .project
                .lease(lease)
                .and_then(|d| n.daemon.harness(d.grant.harness))
                .map_or_else(
                    || "its account".into(),
                    |h| format!("the {}", words::account(n.daemon, &Account::of(h))),
                );
            let until = resets_at.map_or_else(
                || "until it resets, at a time it did not give".into(),
                |at| format!("until {}", words::moment(at)),
            );
            let held = backoff.map_or_else(String::new, |b| {
                format!(
                    ", a cool-off of {}, number {} in a row with no reset given",
                    words::duration(b.lasts),
                    b.count
                )
            });
            format!(
                "{who}'s connection stopped because {account} is out of usage, and it is skipped \
                 {until}{held}: {}",
                snippet(said)
            )
        }
        LeaseEvent::Failed(f) => format!("{who}'s connection failed: {}", failure(f)),
    }
}

pub(super) fn one_off(n: &Names, c: &OneOffCall) -> String {
    let by = format!(
        "{} \u{b7} {}",
        words::decision_provider(c.provider),
        c.model.0
    );
    match c.purpose {
        OneOffPurpose::Classify { action } => {
            format!("Asked {by} to classify {}", n.action(action))
        }
        OneOffPurpose::Rate { .. } => format!("Asked {by} how hard the builder's first message is"),
        OneOffPurpose::RateTask { task } => {
            format!("Asked {by} how hard the builder's task {} is", n.task(task))
        }
        OneOffPurpose::RouteTurn { agent } => {
            format!(
                "Asked {by} to route the effort tier for {}'s next turn",
                n.agent(agent)
            )
        }
        OneOffPurpose::TriageComment { agent } => {
            format!(
                "Asked {by} whether {}'s comment needs to wake recipients",
                n.agent(agent)
            )
        }
        OneOffPurpose::TriageFailure { task } => {
            format!(
                "Asked {by} whether {}'s check failure was a transient flake",
                n.task(task)
            )
        }
        OneOffPurpose::ClassifyBatch { agent } => {
            format!("Ran a batch classification on {by} for {}", n.agent(agent))
        }
    }
}

pub(super) fn rating(n: &Names, r: &ChiefRating) -> String {
    let what = match r.of {
        Rates::Message(_) => "the builder's first message".to_owned(),
        Rates::Task(t) => format!("the builder's task {}", n.task(t)),
    };
    let asks = match r.effort {
        Some(e) => format!(
            "{} at {} effort",
            words::tier(r.tier),
            words::effort(e).to_lowercase()
        ),
        None => format!("{} at the effort of its range", words::tier(r.tier)),
    };
    match &r.rated {
        Rated::Answered {
            difficulty,
            confidence,
            ..
        } => format!(
            "Rated {what} {}, {}% sure: the project lead gets {asks}",
            words::difficulty(*difficulty),
            confidence.value()
        ),
        Rated::NotConnected => {
            format!(
                "Did not rate {what}, as no decision model is connected: the project lead gets {asks}"
            )
        }
        Rated::NoAnswer { why, .. } => format!(
            "Could not rate {what} ({}): the project lead gets {asks}",
            snippet(why)
        ),
    }
}

pub(super) fn rated_choice(n: &Names, lease: Lease, grant: &LeaseGrant) -> Option<String> {
    let r = n.project.chief_rating()?;
    if n.project.first_rated_lease() != Some(lease) {
        return None;
    }
    let tier = n
        .daemon
        .harness(grant.harness)
        .and_then(|h| h.models.iter().find(|m| m.model == grant.model))
        .map(|m| m.tier)?;
    let rated = match r.difficulty() {
        Some(d) => format!(" for {} rated {}", rated_what(r), words::difficulty(d)),
        None => match r.of {
            Rates::Message(_) => ", as the first message was not rated".to_owned(),
            Rates::Task(_) => ", as the new task was not rated".to_owned(),
        },
    };
    let short = if tier < r.tier {
        format!(", as the builder allows nothing on {}", words::tier(r.tier))
    } else {
        String::new()
    };
    Some(format!("{}{rated}{short}", words::tier(tier)))
}

fn rated_what(r: &ChiefRating) -> &'static str {
    match r.of {
        Rates::Message(_) => "a first message",
        Rates::Task(_) => "a new task",
    }
}
