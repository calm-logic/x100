//! What the Log shows for runs of egress, read through `LogLines` the way every surface reads it.

use std::collections::HashMap;

use x100_core::action::{
    Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Ended, Request, Risk,
    RoutineEgress,
};
use x100_core::comment::{Comment, Target};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{ActionId, AgentId, CommentId, DriverId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::skill::{SkillName, SkillOrigin, SkillVersion};
use x100_core::testing::{commit, fernleaf};
use x100_core::time::Timestamp;
use x100_core::tool::ToolCall;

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
    task: TaskId,
    elapsed_ms: u64,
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
            task: f.site,
            elapsed_ms: 0,
        }
    }

    fn push(&mut self, by: Actor, event: ProjectEvent) {
        let seq = Seq(self.events.len() as u64 + 1);
        let e = Envelope {
            seq,
            at: Timestamp::from_millis(1_900_000_000_000 + seq.0 * 500 + self.elapsed_ms),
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
            path: String::new(),
            git: None,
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
        self.rate_as(id, Risk::Low);
    }

    fn rate_as(&mut self, id: ActionId, risk: Risk) {
        let c = Classification {
            kind: ActionKind::Other,
            risk,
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

    fn propose_tool(&mut self, agent: AgentId, call: ToolCall) -> ActionId {
        self.serial += 1;
        let id = ActionId::from_u128(10_000 + self.serial);
        self.push(
            Actor::Agent(agent),
            ProjectEvent::ActionProposed(Action {
                id,
                agent,
                request: Request::Tool {
                    driver: DRIVER,
                    call,
                },
            }),
        );
        id
    }

    fn low_tool(&mut self, agent: AgentId, call: ToolCall) -> ActionId {
        let id = self.propose_tool(agent, call);
        self.rate(id);
        self.step(id, Actor::Daemon, ActionEvent::Allowed);
        self.step(id, Actor::Daemon, ActionEvent::CarriedOut);
        id
    }

    /// A request out the rules let through at low risk, as one event once it ended.
    fn routine(&mut self, agent: AgentId, method: &str, host: &str, error: Option<&str>) {
        self.routine_path(agent, method, host, "", error);
    }

    fn routine_path(
        &mut self,
        agent: AgentId,
        method: &str,
        host: &str,
        path: &str,
        error: Option<&str>,
    ) {
        self.serial += 1;
        let r = RoutineEgress {
            action: ActionId::from_u128(10_000 + self.serial),
            agent,
            driver: DRIVER,
            host: host.into(),
            method: method.into(),
            path: path.into(),
            git: None,
            kind: ActionKind::Other,
            why: if path.is_empty() {
                "Downloads packages.".into()
            } else if matches!(method, "GET" | "HEAD") {
                format!("Registry read. [egress.registry_read: {method} {path} to {host}]")
            } else {
                format!("Registry write. [egress.registry_write: {method} {path} to {host}]")
            },
            ended: Ended::of(error.map(str::to_owned)),
        };
        self.push(Actor::Agent(agent), ProjectEvent::RoutineEgress(r));
    }

    fn loads_a_skill(&mut self, agent: AgentId) {
        self.push(
            Actor::Agent(agent),
            ProjectEvent::SkillLoaded {
                agent,
                skill: SkillName("design".into()),
                origin: SkillOrigin::Library,
                version: SkillVersion(1),
                revision: Some(commit("skills")),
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
    // The write keeps its own row while the chief keeps reading from the same host.
    log.egress(ceo, "POST", NPM);
    log.egress(ceo, "GET", NPM);
    log.egress(ceo, "GET", NPM);
    // So does anything else the chief does.
    log.loads_a_skill(ceo);
    log.egress(ceo, "GET", NPM);

    let mut want = vec![
        "Lead: Sent 7 read requests to registry.npmjs.org (low risk, by rule). Downloads packages."
            .to_owned(),
    ];
    want.push(
        "Tech: Sent a GET request to crates.io (low risk, by rule). Downloads packages.".into(),
    );
    want.push(
        "Lead: Sent a POST request to registry.npmjs.org (low risk, by rule). Downloads packages."
            .into(),
    );
    want.push("Lead: Lead loaded the skill design (version 1)".into());
    want.push(
        "Lead: Sent a GET request to registry.npmjs.org (low risk, by rule). Downloads packages."
            .into(),
    );
    assert_eq!(log.shown(), want);
}

#[test]
fn successful_low_risk_actions_are_one_line_and_repeat_counts_keep_actors_distinct() {
    let mut log = Log::new();
    let (ceo, tech) = (log.ceo, log.tech);
    log.low_tool(ceo, ToolCall::ListIntegrations {});
    log.low_tool(ceo, ToolCall::ListIntegrations {});
    log.low_tool(tech, ToolCall::ListIntegrations {});

    let shown = log.shown();
    assert_eq!(
        shown,
        [
            "Lead: Completed twice: list the integrations (low risk, by rule). Downloads packages.",
            "Tech: Completed: list the integrations (low risk, by rule). Downloads packages.",
        ]
    );
    assert!(shown.iter().all(|line| !line.contains("wants to")));
    assert!(shown.iter().all(|line| !line.contains("Rated as")));
    assert!(shown.iter().all(|line| !line.contains("Let through")));
    assert!(shown.iter().all(|line| !line.contains("Carried out")));
}

#[test]
fn successful_low_risk_actions_fold_across_pages_but_raw_rows_remain_available() {
    let mut log = Log::new();
    for _ in 0..3 {
        log.low_tool(log.ceo, ToolCall::ListIntegrations {});
    }
    let split = log.from + 7;
    let (older, newer) = (&log.events[log.from..split], &log.events[split..]);
    let mut lines = LogLines::default();
    add(&mut lines, &log.state, newer, true);
    add(&mut lines, &log.state, older, false);

    assert_eq!(
        text(&lines),
        ["Lead: Completed 3 times: list the integrations (low risk, by rule). Downloads packages."]
    );
    assert_eq!(lines.raw_iter().count(), newer.len() + older.len());

    let mut appended = LogLines::default();
    add(
        &mut appended,
        &log.state,
        &log.events[log.from..log.from + 4],
        true,
    );
    add(&mut appended, &log.state, &log.events[log.from + 4..], true);
    assert_eq!(
        text(&appended),
        ["Lead: Completed 3 times: list the integrations (low risk, by rule). Downloads packages."]
    );
}

#[test]
fn medium_actions_keep_their_rating_and_lifecycle_rows() {
    let mut log = Log::new();
    let id = log.propose(log.ceo, "POST", NPM);
    log.rate_as(id, Risk::Medium);
    log.step(id, Actor::Daemon, ActionEvent::Allowed);
    log.step(id, Actor::Daemon, ActionEvent::CarriedOut);

    let what = "send a POST request to registry.npmjs.org";
    assert_eq!(
        log.shown(),
        [
            format!("Lead: Lead wants to {what}"),
            format!(
                "x100: Rated as something else (medium risk), by rule: {what}. Downloads packages."
            ),
            format!("x100: Let through: {what}"),
            format!("x100: Carried out: {what}"),
        ]
    );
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
    let twice =
        "Lead: Sent 2 read requests to registry.npmjs.org (low risk, by rule). Downloads packages.";
    let rated =
        format!("x100: Rated as something else (low risk), by rule: {what}. Downloads packages.");
    let mut want = vec![twice.to_owned()];
    want.extend([
        format!("Lead: Lead wants to {what}"),
        rated.clone(),
        format!("x100: Held for the builder: {what}"),
        format!("You: The builder denied: {what}"),
        twice.to_owned(),
        format!("Lead: Lead wants to {what}"),
        rated.clone(),
        format!("x100: Held for the builder: {what}"),
        format!("You: The builder approved: {what}"),
        format!("x100: Carried out: {what}"),
    ]);
    want.push(
        "Lead: Sent a GET request to registry.npmjs.org (low risk, by rule). Downloads packages."
            .into(),
    );
    want.extend([
        format!("Lead: Lead wants to {what}"),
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
    let mut want = vec![
        "Lead: Sent 2 read requests to registry.npmjs.org (low risk, by rule). Downloads packages."
            .to_owned(),
    ];
    want.extend(four("Lead", "GET", NPM).into_iter().take(3));
    assert_eq!(text(&lines), want, "while the third is under way");

    log.step(late, Actor::Daemon, ActionEvent::CarriedOut);
    add(&mut lines, &log.state, &log.events[so_far..], true);
    assert_eq!(
        text(&lines),
        [
            "Lead: Sent 3 read requests to registry.npmjs.org (low risk, by rule). Downloads packages."
        ],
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
        [
            "Lead: Sent 6 read requests to registry.npmjs.org (low risk, by rule). Downloads packages."
        ]
    );
    let first = lines.front().expect("a line");
    assert_eq!(first.seq, older[0].seq);
    assert_eq!(first.by, Some(ceo));
    assert_eq!(shown_from(&log.state, older, newer), text(&lines));
}

#[test]
fn a_run_recorded_one_event_a_request_folds_as_the_step_by_step_one_did() {
    // The same requests, recorded each way, and the way an older log carried on by a newer daemon
    // mixes them.
    let mut old = Log::new();
    let mut new = Log::new();
    let mut mixed = Log::new();
    let (ceo, tech) = (old.ceo, old.tech);
    for n in 0..5 {
        old.egress(ceo, "GET", NPM);
        new.routine(ceo, "GET", NPM, None);
        if n % 2 == 0 {
            mixed.egress(ceo, "GET", NPM);
        } else {
            mixed.routine(ceo, "GET", NPM, None);
        }
    }
    old.egress(tech, "GET", "crates.io");
    new.routine(tech, "GET", "crates.io", None);
    mixed.routine(tech, "GET", "crates.io", None);
    old.egress(ceo, "POST", NPM);
    new.egress(ceo, "POST", NPM);
    mixed.egress(ceo, "POST", NPM);
    for _ in 0..2 {
        old.egress(ceo, "GET", NPM);
        new.routine(ceo, "GET", NPM, None);
    }
    mixed.routine(ceo, "GET", NPM, None);
    mixed.egress(ceo, "GET", NPM);

    let run = |count| {
        format!(
            "Lead: Sent {count} read requests to registry.npmjs.org (low risk, by rule). Downloads packages."
        )
    };
    let mut want = vec![run(7)];
    want.push(
        "Tech: Sent a GET request to crates.io (low risk, by rule). Downloads packages.".into(),
    );
    want.push(
        "Lead: Sent a POST request to registry.npmjs.org (low risk, by rule). Downloads packages."
            .into(),
    );
    assert_eq!(old.shown(), want, "step by step");

    let mut want = vec![
        run(7),
        "Tech: Sent a GET request to crates.io (low risk, by rule). Downloads packages.".into(),
    ];
    want.push(
        "Lead: Sent a POST request to registry.npmjs.org (low risk, by rule). Downloads packages."
            .into(),
    );
    assert_eq!(new.shown(), want, "one event a request");
    assert_eq!(mixed.shown(), want, "both forms in one log");
}

#[test]
fn a_routine_request_that_failed_shows_on_its_own_line_and_ends_the_run() {
    let mut log = Log::new();
    let ceo = log.ceo;
    log.routine(ceo, "GET", NPM, None);
    log.routine(ceo, "GET", NPM, None);
    log.routine(ceo, "GET", NPM, Some("connection reset"));
    log.routine(ceo, "GET", NPM, None);
    log.egress(ceo, "GET", NPM);

    assert_eq!(
        log.shown(),
        [
            "Lead: Sent 2 read requests to registry.npmjs.org (low risk, by rule). Downloads packages.".to_owned(),
            "Lead: Sent a GET request to registry.npmjs.org, let through at low risk by rule, and \
             it failed: connection reset. Downloads packages."
                .to_owned(),
            "Lead: Sent 2 read requests to registry.npmjs.org (low risk, by rule). Downloads packages.".to_owned(),
        ]
    );
}

#[test]
fn reads_of_different_paths_share_a_host_count_and_writes_keep_each_method_and_path() {
    let mut log = Log::new();
    let (ceo, tech) = (log.ceo, log.tech);
    for (agent, method, host, path) in [
        (ceo, "GET", NPM, "/alpha"),
        (ceo, "POST", NPM, "/beta"),
        (tech, "GET", NPM, "/alpha"),
        (ceo, "HEAD", NPM, "/beta"),
        (ceo, "POST", NPM, "/beta"),
        (ceo, "GET", "crates.io", "/metadata"),
        (ceo, "GET", NPM, "/beta"),
        (ceo, "POST", NPM, "/alpha"),
    ] {
        log.routine_path(agent, method, host, path, None);
    }
    log.elapsed_ms += 3_600_000;
    log.routine_path(ceo, "GET", NPM, "/beta", None);
    assert_eq!(
        log.shown(),
        [
            "Lead: Sent 3 read requests to registry.npmjs.org (low risk, by rule [egress.registry_read]). Registry read.",
            "Lead: Sent POST /beta to registry.npmjs.org (low risk, by rule [egress.registry_write]). Registry write.",
            "Tech: Sent GET /alpha to registry.npmjs.org (low risk, by rule [egress.registry_read]). Registry read.",
            "Lead: Sent POST /beta to registry.npmjs.org (low risk, by rule [egress.registry_write]). Registry write.",
            "Lead: Sent GET /metadata to crates.io (low risk, by rule [egress.registry_read]). Registry read.",
            "Lead: Sent POST /alpha to registry.npmjs.org (low risk, by rule [egress.registry_write]). Registry write.",
            "Lead: Sent GET /beta to registry.npmjs.org (low risk, by rule [egress.registry_read]). Registry read.",
        ]
    );
}

#[test]
fn different_search_filters_are_distinct_but_log_pages_share_one_count() {
    let mut log = Log::new();
    for query in ["launch", "waitlist"] {
        log.low_tool(
            log.ceo,
            ToolCall::SearchTasks {
                filter: x100_core::task_search::TaskFilter {
                    query: Some(query.into()),
                    ..Default::default()
                },
            },
        );
    }
    for from in [1, 10] {
        log.low_tool(
            log.ceo,
            ToolCall::ReadLog {
                from: Seq(from),
                to: None,
            },
        );
    }
    assert_eq!(
        log.shown(),
        ["search the tasks", "search the tasks", "read the log",]
            .into_iter()
            .enumerate()
            .map(|(i, what)| {
                let count = if i == 2 { " twice" } else { "" };
                format!("Lead: Completed{count}: {what} (low risk, by rule). Downloads packages.")
            })
            .collect::<Vec<_>>()
    );
}

#[test]
fn the_same_read_under_two_rules_keeps_both_ratings() {
    let mut log = Log::new();
    for why in [
        "Recorded by the proxy. [egress.provider]",
        "Registry read. [egress.registry_read]",
    ] {
        let id = log.propose(log.ceo, "GET", NPM);
        log.step(
            id,
            Actor::Daemon,
            ActionEvent::Classified(Classification {
                kind: ActionKind::Other,
                risk: Risk::Low,
                by: ClassifiedBy::Rules,
                why: why.into(),
            }),
        );
        log.step(id, Actor::Daemon, ActionEvent::Allowed);
        log.step(id, Actor::Daemon, ActionEvent::CarriedOut);
    }
    let shown = log.shown();
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert!(shown[0].contains("low risk, by rule [egress.provider]). Recorded by the proxy."));
    assert!(shown[1].contains("low risk, by rule [egress.registry_read]). Registry read."));
}

#[test]
fn a_task_comments_own_row_is_the_rated_outcome_even_across_pages() {
    let mut log = Log::new();
    let task = log.task;
    let body = "Ready for another look.";
    let id = log.propose_tool(
        log.ceo,
        ToolCall::Comment {
            on: Target::Task(task),
            body: format!(" {body}  "),
            in_reply_to: None,
            mentions: vec![],
            evidence: vec![],
            request_review: false,
            no_evidence: None,
            stop: false,
        },
    );
    log.step(
        id,
        Actor::Daemon,
        ActionEvent::Classified(Classification {
            kind: ActionKind::Other,
            risk: Risk::Low,
            by: ClassifiedBy::Rules,
            why: "Routine project work. [tool.routine]".into(),
        }),
    );
    log.step(id, Actor::Daemon, ActionEvent::Allowed);
    let comment_index = log.events.len();
    for by in [Party::Builder, Party::Agent(log.ceo)] {
        log.push(
            by.into(),
            ProjectEvent::Commented(Comment {
                id: CommentId::from_u128(log.events.len() as u128 + 100_000),
                on: Target::Task(task),
                by,
                body: body.into(),
                in_reply_to: None,
                at: None,
                mentions: vec![],
                evidence: vec![],
                stop: false,
            }),
        );
    }
    log.step(id, Actor::Daemon, ActionEvent::CarriedOut);

    let mut lines = LogLines::default();
    add(&mut lines, &log.state, &log.events[comment_index..], true);
    add(
        &mut lines,
        &log.state,
        &log.events[log.from..comment_index],
        false,
    );
    let text = text(&lines);
    let number = x100_core::task_search::number_of(&log.state, task).unwrap();
    let title = &log.state.task(task).unwrap().task.title;
    assert_eq!(
        text,
        [
            format!("You: Commented on “{title}”: {body}"),
            format!(
                "Lead: Commented on T-{number:03} “{title}” (low risk, by rule [tool.routine]): {body} · Routine project work."
            ),
        ]
    );
    assert_eq!(
        lines.front().unwrap().seq,
        log.events[comment_index + 1].seq
    );
    assert_eq!(lines.raw_iter().count(), 6);
    let stable = lines.front().unwrap().seq;
    let through = log.events.last().unwrap().seq;
    assert_eq!(lines.front().unwrap().through, through);
    for view in [View::Compact, View::Housekeeping, View::Audit] {
        let expected: Vec<_> = match view {
            View::Compact => lines.iter().filter(|r| !r.housekeeping).collect(),
            View::Housekeeping => lines.iter().collect(),
            View::Audit => lines.raw_iter().collect(),
        };
        assert_eq!(lines.view_len(view), expected.len());
        for (i, row) in expected.iter().enumerate() {
            assert_eq!(lines.view_get(view, i), Some(*row));
        }
        assert_eq!(lines.view_get(view, expected.len()), None);
    }
    // Newer housekeeping must rebuild indexes without moving a comment's stable cursor.
    log.push(
        Actor::Daemon,
        ProjectEvent::BranchRefreshed {
            agent: log.ceo,
            from: Party::Builder,
            commit: commit("refreshed"),
        },
    );
    add(
        &mut lines,
        &log.state,
        &log.events[log.events.len() - 1..],
        true,
    );
    let row = lines.view_get(View::Compact, 0).unwrap();
    assert_eq!((row.seq, row.through), (stable, through));
    assert!(lines.view_get(View::Housekeeping, 0).unwrap().housekeeping);
    assert_eq!(lines.view_len(View::Audit), 7);
    let empty = LogLines::default();
    for view in [View::Compact, View::Housekeeping, View::Audit] {
        assert_eq!(empty.view_len(view), 0);
        assert!(empty.view_get(view, 0).is_none());
    }
}

#[test]
fn housekeeping_selectors_hide_only_the_named_typed_records() {
    use x100_core::driver::{ContextFill, DriverEvent};
    use x100_core::id::{JobId, OneOffCallId};
    use x100_core::job::{Job, JobEvent, ProjectJob, ProjectRoutine, Schedule};
    use x100_core::ledger::{Charge, ChargeSource, CostBasis, Payer};
    use x100_core::money::{Money, Usage};
    let mut log = Log::new();
    let warm = JobId::from_u128(90_001);
    let user = JobId::from_u128(90_002);
    for (id, does) in [
        (
            warm,
            ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { driver: DRIVER }),
        ),
        (
            user,
            ProjectJob::Wake {
                scheduled_by: log.ceo,
                agent: log.ceo,
                note: "EndWarmPeriod Checkpointed".into(),
            },
        ),
    ] {
        log.push(
            Actor::Daemon,
            ProjectEvent::JobScheduled(Job {
                id,
                when: Schedule::Once {
                    at: Timestamp::from_millis(2_000_000_000_000),
                },
                does,
            }),
        );
        log.push(
            Actor::Daemon,
            ProjectEvent::Job {
                job: id,
                event: JobEvent::Cancelled { by: Actor::Daemon },
            },
        );
    }
    // These records need no live driver to be worded. Classify against the typed job state above.
    let mut events = log.events[log.from..].to_vec();
    for event in [
        ProjectEvent::Checkpointed {
            agent: log.ceo,
            commit: commit("1234"),
        },
        ProjectEvent::BranchRefreshed {
            agent: log.ceo,
            from: Party::Builder,
            commit: commit("1234"),
        },
        ProjectEvent::Driver {
            driver: DRIVER,
            event: DriverEvent::ContextReported(ContextFill {
                used: 1,
                window: 100,
            }),
        },
        ProjectEvent::Charged(Charge {
            payer: Payer::Project,
            source: ChargeSource::Turn {
                driver: DRIVER,
                agent: log.ceo,
            },
            usage: Usage::default(),
            cost: Money::ZERO,
            basis: CostBasis::Reported,
        }),
        ProjectEvent::Charged(Charge {
            payer: Payer::Project,
            source: ChargeSource::OneOff {
                call: OneOffCallId::from_u128(90_003),
            },
            usage: Usage::default(),
            cost: Money::ZERO,
            basis: CostBasis::Reported,
        }),
    ] {
        events.push(Envelope {
            seq: Seq(events.last().unwrap().seq.0 + 1),
            at: Timestamp::from_millis(1_900_000_000_000),
            by: Actor::Daemon,
            event,
        });
    }
    let mut lines = LogLines::default();
    add(&mut lines, &log.state, &events, true);
    let compact = lines.view(View::Compact);
    assert_eq!(
        compact.len(),
        3,
        "user scheduling, cancellation and decision charge remain"
    );
    assert_eq!(lines.view(View::Housekeeping).len(), 9);
    assert_eq!(lines.view(View::Audit).len(), 9);
    assert!(
        compact
            .iter()
            .any(|r| r.text.contains("EndWarmPeriod Checkpointed")),
        "{compact:?}"
    );
}
