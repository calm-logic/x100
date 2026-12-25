use std::collections::HashMap;

use x100_client::loglines::{LogLines, Row, learn_file_names};
use x100_client::wording::Names;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::FileId;

pub const PAGE: u32 = 200;
pub const CATCH_UP: u32 = 500;

pub fn raw_rows(
    events: &[Envelope<ProjectEvent>],
    p: &ProjectState,
    d: &DaemonState,
    files: &mut HashMap<FileId, String>,
) -> Vec<Row> {
    learn_file_names(events, files);
    let names = Names {
        project: p,
        daemon: d,
        files,
    };
    let mut lines = LogLines::default();
    lines.add_newer(events, &names);
    lines.raw_iter().rev().cloned().collect()
}

pub fn rows(
    events: &[Envelope<ProjectEvent>],
    p: &ProjectState,
    d: &DaemonState,
    files: &mut HashMap<FileId, String>,
) -> Vec<Row> {
    learn_file_names(events, files);
    let names = Names {
        project: p,
        daemon: d,
        files,
    };
    let mut lines = LogLines::default();
    lines.add_newer(events, &names);
    lines
        .view(x100_client::loglines::View::Compact)
        .into_iter()
        .rev()
        .cloned()
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    First,
    After(Seq),
    Before(Seq),
}

#[derive(Debug, Default)]
pub struct LogFeed {
    pub lines: LogLines,
    pub audit: bool,
    pub housekeeping: bool,
    newest: Option<Seq>,
    oldest: Option<Seq>,
    older: bool,
    loading: bool,
    files: HashMap<FileId, String>,
}

impl LogFeed {
    pub fn next_read(&mut self, held: Option<Seq>, wants_older: bool) -> Option<Read> {
        if self.loading {
            return None;
        }
        let read = match (self.newest, self.oldest) {
            (None, _) if held.is_some() => Read::First,
            (Some(n), _) if held > Some(n) => Read::After(n),
            (_, Some(o))
                if self.older
                    && (wants_older
                        || self
                            .lines
                            .view(if self.audit {
                                x100_client::loglines::View::Audit
                            } else if self.housekeeping {
                                x100_client::loglines::View::Housekeeping
                            } else {
                                x100_client::loglines::View::Compact
                            })
                            .is_empty()) =>
            {
                Read::Before(o)
            }
            _ => return None,
        };
        self.loading = true;
        Some(read)
    }

    pub fn failed(&mut self) {
        self.loading = false;
    }

    pub fn reset(&mut self) {
        *self = LogFeed::default();
    }

    pub fn ingest(
        &mut self,
        read: Read,
        mut events: Vec<Envelope<ProjectEvent>>,
        p: &ProjectState,
        d: &DaemonState,
    ) {
        self.loading = false;
        let forward = matches!(read, Read::After(_));
        if !forward {
            events.reverse();
            let limit = PAGE as usize;
            self.older = events.len() == limit && events.first().is_some_and(|e| e.seq > Seq(1));
        }
        let (Some(first), Some(last)) =
            (events.first().map(|e| e.seq), events.last().map(|e| e.seq))
        else {
            return;
        };
        learn_file_names(&events, &mut self.files);
        let names = Names {
            project: p,
            daemon: d,
            files: &self.files,
        };
        if forward {
            self.newest = Some(last);
            self.oldest.get_or_insert(first);
            self.lines.add_newer(&events, &names);
        } else {
            self.oldest = Some(first);
            self.newest.get_or_insert(last);
            self.lines.add_older(&events, &names);
        }
    }
}

#[cfg(test)]
mod tests {
    use x100_core::action::{
        Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Ended, Request, Risk,
        RoutineEgress,
    };
    use x100_core::id::{ActionId, RunId};
    use x100_core::party::Actor;
    use x100_core::run::Lease;
    use x100_core::testing::fernleaf;
    use x100_core::time::Timestamp;

    use super::*;

    fn fetched(one_event: bool) -> (Vec<Envelope<ProjectEvent>>, ProjectState) {
        let f = fernleaf();
        let mut log = f.log;
        let mut state = ProjectState::fold(&log).expect("the scenario folds");
        for n in 0..3 {
            let id = ActionId::from_u128(20_000 + n);
            let (lease, host, method) = (
                Lease::first(RunId::from_u128(900)),
                "registry.npmjs.org",
                "GET",
            );
            let why = "Downloads packages.";
            let events = if one_event {
                let r = RoutineEgress {
                    action: id,
                    agent: f.lead,
                    lease,
                    host: host.into(),
                    method: method.into(),
                    path: String::new(),
                    git: None,
                    kind: ActionKind::Other,
                    why: why.into(),
                    ended: Ended::CarriedOut,
                };
                vec![(Actor::Agent(f.lead), ProjectEvent::RoutineEgress(r))]
            } else {
                let request = Request::Egress {
                    lease,
                    host: host.into(),
                    method: method.into(),
                    path: String::new(),
                    git: None,
                    private: Vec::new(),
                };
                let rated = Classification {
                    kind: ActionKind::Other,
                    risk: Risk::Low,
                    by: ClassifiedBy::Rules,
                    why: why.into(),
                };
                let on = |event| ProjectEvent::Action { action: id, event };
                vec![
                    (
                        Actor::Agent(f.lead),
                        ProjectEvent::ActionProposed(Action {
                            id,
                            agent: f.lead,
                            request,
                        }),
                    ),
                    (Actor::Daemon, on(ActionEvent::Classified(rated))),
                    (Actor::Daemon, on(ActionEvent::Allowed)),
                    (Actor::Daemon, on(ActionEvent::CarriedOut)),
                ]
            };
            for (by, event) in events {
                let seq = Seq(log.len() as u64 + 1);
                let at = Timestamp::from_millis(1_900_000_000_000 + seq.0 * 1_000);
                let e = Envelope { seq, at, by, event };
                state.apply(&e).expect("the event folds");
                log.push(e);
            }
        }
        (log, state)
    }

    const RUN: &str = "Sent 3 read requests to registry.npmjs.org (low risk, by rule).";

    const ROUTINE_ACTIONS: usize = 55;
    const HIDDEN_PER_ACTION: usize = 3;

    #[test]
    fn the_log_tab_and_the_log_command_show_a_run_of_egress_as_one_line() {
        for (one_event, added) in [(false, 12), (true, 3)] {
            let (log, p) = fetched(one_event);
            let d = DaemonState::default();

            let printed = rows(&log, &p, &d, &mut HashMap::new());
            assert_eq!(
                printed.len(),
                log.len() - added + 1
                    - HIDDEN_PER_ACTION * ROUTINE_ACTIONS
                    - raw_rows(&log, &p, &d, &mut HashMap::new())
                        .iter()
                        .filter(|r| r.housekeeping)
                        .count(),
                "{added} events, one line"
            );
            let outcomes = printed
                .iter()
                .filter(|r| r.text.starts_with("Completed"))
                .count();
            assert_eq!(
                outcomes, ROUTINE_ACTIONS,
                "one outcome line per routine action"
            );
            let last = printed.last().expect("a line");
            assert_eq!(last.who, "Lead");
            assert!(last.text.starts_with(RUN), "{last:?}");

            let mut feed = LogFeed::default();
            let page: Vec<_> = log.iter().rev().take(PAGE as usize).cloned().collect();
            feed.ingest(Read::First, page, &p, &d);
            let shown = crate::views::log::page(&feed, 200).plain();
            assert_eq!(shown.matches(RUN).count(), 1, "{shown}");
            assert!(!shown.contains("Carried out: send a GET"), "{shown}");
            assert!(
                !shown.contains("let through at low risk by rule"),
                "{shown}"
            );
            let newest = shown.lines().nth(2).expect("first outcome after selectors");
            assert!(newest.contains("Lead") && newest.contains(RUN), "{newest}");
        }
    }
}

#[cfg(test)]
mod hidden_page_tests {
    use super::*;
    #[test]
    fn a_hidden_page_reads_older_outcomes_but_audit_keeps_the_page() {
        let f = x100_core::testing::fernleaf();
        let p = ProjectState::fold(&f.log).unwrap();
        let mut feed = LogFeed::default();
        let events = (1000..1200)
            .rev()
            .map(|seq| Envelope {
                seq: Seq(seq),
                at: x100_core::time::Timestamp::from_millis(seq),
                by: x100_core::party::Actor::Daemon,
                event: ProjectEvent::Run {
                    run: f.backend_lease.run,
                    event: x100_core::run::RunEvent::Checkpointed {
                        commit: x100_core::testing::commit("checkpoint"),
                    },
                },
            })
            .collect();
        feed.ingest(Read::First, events, &p, &DaemonState::default());
        assert_eq!(
            feed.next_read(Some(Seq(1199)), false),
            Some(Read::Before(Seq(1000)))
        );
        feed.failed();
        feed.audit = true;
        assert_eq!(
            feed.lines.view(x100_client::loglines::View::Audit).len(),
            PAGE as usize
        );
        assert_eq!(feed.next_read(Some(Seq(1199)), false), None);
    }
}
