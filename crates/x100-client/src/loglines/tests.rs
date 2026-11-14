//! What the Log shows for runs of egress, read through `LogLines` the way every surface reads it.

use std::collections::HashMap;

use x100_core::action::{
    Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{ActionId, AgentId, DriverId};
use x100_core::memory::NoteName;
use x100_core::party::Actor;
use x100_core::testing::{commit, fernleaf};
use x100_core::time::Timestamp;

use super::*;

const DRIVER: DriverId = DriverId::from_u128(900);

/// The Fernleaf run, carried on with the events a test adds.
struct Log {
    state: ProjectState,
    events: Vec<Envelope<ProjectEvent>>,
    /// Where the Fernleaf run ends and the test's events begin.
    from: usize,
    serial: u128,
    ceo: AgentId,
    tech: AgentId,
}

impl Log {
    fn new() -> Log {
        let f = fernleaf();
        let state = ProjectState::fold(&f.log).expect("the scenario folds");
        Log {
            state,
            from: f.log.len(),
            events: f.log,
            serial: 0,
            ceo: f.ceo,
            tech: f.tech,
        }
    }

    fn push(&mut self, by: Actor, event: ProjectEvent) {
        let seq = Seq(self.events.len() as u64 + 1);
        let e = Envelope {
            seq,
            at: Timestamp::from_millis(1_900_000_000_000 + seq.0 * 1_000),
            by,
            event,
        };
        self.state.apply(&e).expect("the event folds");
        self.events.push(e);
    }

    fn propose(&mut self, agent: AgentId, method: &str, host: &str) -> ActionId {
        self.serial += 1;
        let id = ActionId::from_u128(10_000 + self.serial);
        let request = Request::Egress {
            driver: DRIVER,
            host: host.into(),
            method: method.into(),
        };
        self.push(
            Actor::Agent(agent),
            ProjectEvent::ActionProposed(Action { id, agent, request }),
        );
        id
    }

    fn step(&mut self, id: ActionId, by: Actor, event: ActionEvent) {
        self.push(by, ProjectEvent::Action { action: id, event });
    }

    fn rate(&mut self, id: ActionId) {
        let c = Classification {
            kind: ActionKind::Other,
            risk: Risk::Low,
            by: ClassifiedBy::Rules,
            why: "Downloads packages.".into(),
        };
        self.step(id, Actor::Daemon, ActionEvent::Classified(c));
    }

    /// A request out of the sandbox, rated, let through and carried out, its four events together.
    fn egress(&mut self, agent: AgentId, method: &str, host: &str) -> ActionId {
        let id = self.propose(agent, method, host);
        self.rate(id);
        self.step(id, Actor::Daemon, ActionEvent::Allowed);
        self.step(id, Actor::Daemon, ActionEvent::CarriedOut);
        id
    }

    fn reads_a_note(&mut self, agent: AgentId) {
        self.push(
            Actor::Agent(agent),
            ProjectEvent::NoteRead {
                agent,
                note: NoteName("stack".into()),
                commit: commit("notes"),
            },
        );
    }

    /// The test's events, as the Log shows them read in one go: `who: text`, oldest first.
    fn shown(&self) -> Vec<String> {
        shown_from(&self.state, &self.events[self.from..], &[])
    }
}

/// Lines for `newer` added after `older`, read with the state `p`, oldest first.
fn shown_from(
    p: &ProjectState,
    older: &[Envelope<ProjectEvent>],
    newer: &[Envelope<ProjectEvent>],
) -> Vec<String> {
    let mut lines = LogLines::default();
    add(&mut lines, p, older, true);
    add(&mut lines, p, newer, true);
    text(&lines)
}

fn add(lines: &mut LogLines, p: &ProjectState, events: &[Envelope<ProjectEvent>], newer: bool) {
    let daemon = DaemonState::default();
    let files = HashMap::new();
    let names = Names {
        project: p,
        daemon: &daemon,
        files: &files,
    };
    if newer {
        lines.add_newer(events, &names);
    } else {
        lines.add_older(events, &names);
    }
}

fn text(lines: &LogLines) -> Vec<String> {
    lines
        .iter()
        .rev()
        .map(|r| format!("{}: {}", r.who, r.text))
        .collect()
}

const NPM: &str = "registry.npmjs.org";

fn four(who: &str, method: &str, host: &str) -> Vec<String> {
    let what = format!("send a {method} request to {host}");
    vec![
        format!("{who}: {who} wants to {what}"),
        format!("x100: Rated as something else (low risk), by rule: {what}. Downloads packages."),
        format!("x100: Let through: {what}"),
        format!("x100: Carried out: {what}"),
    ]
}

#[test]
fn a_run_of_routine_egress_shows_as_one_line_with_a_count() {
    let mut log = Log::new();
    let (ceo, tech) = (log.ceo, log.tech);
    // Requests overlap, as a package manager's do, and another agent's lines fall between.
    let a = log.propose(ceo, "GET", NPM);
    let b = log.propose(ceo, "GET", NPM);
    log.rate(a);
    log.rate(b);
    log.step(a, Actor::Daemon, ActionEvent::Allowed);
    log.step(b, Actor::Daemon, ActionEvent::Allowed);
    log.egress(tech, "GET", "crates.io");
    log.step(b, Actor::Daemon, ActionEvent::CarriedOut);
    log.step(a, Actor::Daemon, ActionEvent::CarriedOut);
    for _ in 0..3 {
        log.egress(ceo, "GET", NPM);
    }
    // Another request of the CEO's ends the run.
    log.egress(ceo, "POST", NPM);
    log.egress(ceo, "GET", NPM);
    log.egress(ceo, "GET", NPM);
    // So does anything else the CEO does.
    log.reads_a_note(ceo);
    log.egress(ceo, "GET", NPM);

    let mut want =
        vec!["CEO: Sent a GET request to registry.npmjs.org 5 times, each let through".to_owned()];
    want.extend(four("Tech", "GET", "crates.io"));
    want.extend(four("CEO", "POST", NPM));
    want.push("CEO: Sent a GET request to registry.npmjs.org twice, each let through".into());
    want.push("CEO: CEO read the memory note stack".into());
    want.extend(four("CEO", "GET", NPM));
    assert_eq!(log.shown(), want);
}

#[test]
fn held_denied_and_failed_egress_never_folds_and_ends_the_run() {
    let mut log = Log::new();
    let ceo = log.ceo;
    log.egress(ceo, "GET", NPM);
    log.egress(ceo, "GET", NPM);
    let held = log.propose(ceo, "GET", NPM);
    log.rate(held);
    log.step(held, Actor::Daemon, ActionEvent::Held);
    log.step(held, Actor::Builder, ActionEvent::Denied);
    log.egress(ceo, "GET", NPM);
    log.egress(ceo, "GET", NPM);
    let approved = log.propose(ceo, "GET", NPM);
    log.rate(approved);
    log.step(approved, Actor::Daemon, ActionEvent::Held);
    log.step(approved, Actor::Builder, ActionEvent::Approved);
    log.step(approved, Actor::Daemon, ActionEvent::CarriedOut);
    log.egress(ceo, "GET", NPM);
    let failed = log.propose(ceo, "GET", NPM);
    log.rate(failed);
    log.step(failed, Actor::Daemon, ActionEvent::Allowed);
    log.step(
        failed,
        Actor::Daemon,
        ActionEvent::Failed {
            error: "connection reset".into(),
        },
    );

    let what = "send a GET request to registry.npmjs.org";
    let twice = "CEO: Sent a GET request to registry.npmjs.org twice, each let through";
    let rated =
        format!("x100: Rated as something else (low risk), by rule: {what}. Downloads packages.");
    let mut want = vec![twice.to_owned()];
    want.extend([
        format!("CEO: CEO wants to {what}"),
        rated.clone(),
        format!("x100: Held for the builder: {what}"),
        format!("You: The builder denied: {what}"),
        twice.to_owned(),
        format!("CEO: CEO wants to {what}"),
        rated.clone(),
        format!("x100: Held for the builder: {what}"),
        format!("You: The builder approved: {what}"),
        format!("x100: Carried out: {what}"),
    ]);
    want.extend(four("CEO", "GET", NPM));
    want.extend([
        format!("CEO: CEO wants to {what}"),
        rated,
        format!("x100: Let through: {what}"),
        format!("x100: Failed: {what}. connection reset"),
    ]);
    assert_eq!(log.shown(), want);
}

#[test]
fn a_request_still_under_way_shows_its_lines_then_joins_the_run_once_carried_out() {
    let mut log = Log::new();
    let ceo = log.ceo;
    log.egress(ceo, "GET", NPM);
    log.egress(ceo, "GET", NPM);
    let late = log.propose(ceo, "GET", NPM);
    log.rate(late);
    log.step(late, Actor::Daemon, ActionEvent::Allowed);
    let so_far = log.events.len();
    let then = log.state.clone();

    let mut lines = LogLines::default();
    add(&mut lines, &then, &log.events[log.from..so_far], true);
    let mut want =
        vec!["CEO: Sent a GET request to registry.npmjs.org twice, each let through".to_owned()];
    want.extend(four("CEO", "GET", NPM).into_iter().take(3));
    assert_eq!(text(&lines), want, "while the third is under way");

    log.step(late, Actor::Daemon, ActionEvent::CarriedOut);
    add(&mut lines, &log.state, &log.events[so_far..], true);
    assert_eq!(
        text(&lines),
        ["CEO: Sent a GET request to registry.npmjs.org 3 times, each let through"],
        "once it is carried out"
    );
}

#[test]
fn a_run_read_in_two_pages_shows_as_one_line_where_it_began() {
    let mut log = Log::new();
    let ceo = log.ceo;
    for _ in 0..6 {
        log.egress(ceo, "GET", NPM);
    }
    let mid = log.from + 10;
    let (older, newer) = (&log.events[log.from..mid], &log.events[mid..]);
    // The Log tab reads the newest page first, then an older one as it is scrolled.
    let mut lines = LogLines::default();
    add(&mut lines, &log.state, newer, true);
    add(&mut lines, &log.state, older, false);
    assert_eq!(
        text(&lines),
        ["CEO: Sent a GET request to registry.npmjs.org 6 times, each let through"]
    );
    let first = lines.front().expect("a line");
    assert_eq!(first.seq, older[0].seq);
    assert_eq!(first.by, Some(ceo));
    assert_eq!(shown_from(&log.state, older, newer), text(&lines));
}
