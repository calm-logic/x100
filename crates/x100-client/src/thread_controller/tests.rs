use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use tokio::sync::mpsc;
use x100_core::thread::ThreadState;

use super::*;
use crate::Follow;
use crate::fixtures::{info, run_item};

struct Stops(Rc<RefCell<Vec<ThreadKey>>>, ThreadKey);

impl Drop for Stops {
    fn drop(&mut self) {
        self.0.borrow_mut().push(self.1.clone());
    }
}

#[derive(Default)]
struct Io {
    lists: usize,
    follows: Vec<ThreadKey>,
    reads: Vec<ThreadKey>,
    leads: usize,
    stopped: Rc<RefCell<Vec<ThreadKey>>>,
}

impl Adapter for Io {
    type Handle = Option<Stops>;

    fn list(&mut self, _: AgentId) {
        self.lists += 1;
    }

    fn follow(&mut self, key: ThreadKey) -> Option<Stops> {
        self.follows.push(key.clone());
        Some(Stops(self.stopped.clone(), key))
    }

    fn follow_lead(&mut self) -> Option<Stops> {
        self.leads += 1;
        None
    }

    fn read_older(&mut self, key: ThreadKey) -> Option<Stops> {
        self.reads.push(key);
        None
    }
}

type Controller = ThreadController<Option<Stops>>;

fn key(run: u128) -> ThreadKey {
    info(run, ThreadState::Ended, 0).key
}

fn text(position: u64, text: &str) -> ThreadItem {
    run_item(
        position,
        1_000 + position,
        format!("i-{position}"),
        ItemBody::Text { text: text.into() },
    )
}

fn view(rows: &[&str]) -> View {
    let mut v = View::default();
    for (i, row) in rows.iter().enumerate() {
        v.push(text(i as u64 + 1, row));
    }
    v
}

fn listed(threads: Vec<ThreadInfo>, io: &mut Io) -> Controller {
    let mut c = Controller::new(AgentId::from_u128(1));
    c.relist(io);
    assert!(c.listed(Some(threads), io));
    let runs = tv::runs(c.infos());
    c.sync(&runs, io);
    c
}

fn sync(c: &mut Controller, io: &mut Io) -> Synced {
    let runs = tv::runs(c.infos());
    c.sync(&runs, io)
}

fn read_older(c: &mut Controller, io: &mut Io) {
    let runs = tv::runs(c.infos());
    c.read_older(&runs, io);
}

fn stopped(io: &Io) -> Vec<ThreadKey> {
    io.stopped.borrow().clone()
}

#[test]
fn returning_from_a_child_shows_the_run_again_with_its_own_folds() {
    let mut io = Io::default();
    let mut c = listed(
        vec![
            info(1, ThreadState::Ended, 10),
            info(2, ThreadState::Running, 20),
        ],
        &mut io,
    );
    let run = key(2);
    assert_eq!(c.loaded_key(), Some(&run));
    assert!(c.rows(&run, [text(1, "Looking")], &mut io));
    assert!(c.toggle("run-fold"));

    let runs = tv::runs(c.infos());
    assert!(c.open_child(&format!("{run}:subagent:toolu_a"), "toolu_a", &runs));
    let child = run.child("toolu_a");
    assert_eq!(c.path(), std::slice::from_ref(&child));
    assert_eq!(c.pinned_run(), Some(&run));
    assert_eq!(c.trail(&runs), [run.clone(), child.clone()]);
    assert!(sync(&mut c, &mut io).switched);
    assert_eq!(c.loaded_key(), Some(&child));
    assert_eq!(stopped(&io), std::slice::from_ref(&run));
    assert_eq!(c.prior_view(&run).map(|v| v.blocks.len()), Some(1));
    assert!(!c.is_open("run-fold"));
    assert!(c.toggle("child-fold"));
    assert!(!c.open_child("subagent:toolu_b", "toolu_b", &runs));

    assert!(c.back());
    assert!(c.path().is_empty());
    assert_eq!(c.pinned_run(), None);
    assert!(sync(&mut c, &mut io).switched);
    assert_eq!(c.loaded_key(), Some(&run));
    assert_eq!(io.follows, [run.clone(), child.clone(), run.clone()]);
    assert_eq!(stopped(&io), [run.clone(), child]);
    assert!(c.is_open("run-fold"));
    assert!(!c.is_open("child-fold"));
    assert!(!c.back());
}

#[test]
fn a_child_of_a_run_beside_the_shown_one_pins_its_own_run() {
    for pinned in [None, Some(key(2))] {
        let mut io = Io::default();
        let mut c = listed(
            vec![
                info(1, ThreadState::Ended, 10),
                info(2, ThreadState::Ended, 20),
            ],
            &mut io,
        );
        if let Some(run) = pinned.clone() {
            c.select_run(run);
            sync(&mut c, &mut io);
        }
        assert_eq!(c.loaded_key(), Some(&key(2)));
        let runs = tv::runs(c.infos());
        let row = format!("{}:subagent:x", key(1));
        assert!(c.open_child(&row, "x", &runs), "{pinned:?}");
        let child = key(1).child("x");
        assert_eq!(c.pinned_run(), Some(&key(1)), "{pinned:?}");
        assert_eq!(c.trail(&runs), [key(1), child.clone()], "{pinned:?}");
        sync(&mut c, &mut io);
        assert_eq!(c.loaded_key(), Some(&child), "{pinned:?}");
    }
}

#[test]
fn a_row_without_its_runs_prefix_opens_the_call_it_names() {
    let mut io = Io::default();
    let mut c = listed(
        vec![
            info(1, ThreadState::Ended, 10),
            info(2, ThreadState::Ended, 20),
        ],
        &mut io,
    );
    let runs = tv::runs(c.infos());
    assert!(c.open_child("lead:subagent:toolu_c", "toolu_c", &runs));
    let child = key(2).child("toolu_c");
    assert_eq!(c.path(), std::slice::from_ref(&child));
    assert_eq!(c.pinned_run(), Some(&key(2)));
    sync(&mut c, &mut io);
    assert_eq!(c.loaded_key(), Some(&child));
}

#[test]
fn switching_pinned_runs_follows_the_picked_run_and_reads_the_others() {
    let mut io = Io::default();
    let mut c = listed(
        vec![
            info(1, ThreadState::Ended, 10),
            info(2, ThreadState::Ended, 20),
            info(3, ThreadState::Ended, 30),
        ],
        &mut io,
    );
    assert_eq!(c.loaded_key(), Some(&key(3)));

    c.select_run(key(1));
    assert_eq!(c.revealing(), Some(&key(1)));
    assert!(sync(&mut c, &mut io).switched);
    assert_eq!(c.loaded_key(), Some(&key(1)));
    assert_eq!(stopped(&io), [key(3)]);
    read_older(&mut c, &mut io);
    assert_eq!(io.reads, [key(3)]);
    c.older_arrived(key(3), Ok(view(&["Done"])));

    c.select_run(key(2));
    assert_eq!(c.pinned_run(), Some(&key(2)));
    assert_eq!(c.revealing(), Some(&key(2)));
    assert!(sync(&mut c, &mut io).switched);
    assert_eq!(c.loaded_key(), Some(&key(2)));
    assert_eq!(stopped(&io), [key(3), key(1)]);
    read_older(&mut c, &mut io);
    assert_eq!(io.reads, [key(3), key(1)]);

    c.revealed();
    assert_eq!(c.revealing(), None);
    assert!(c.follow_newest());
    assert!(!c.follow_newest());
    assert!(sync(&mut c, &mut io).switched);
    assert_eq!(c.loaded_key(), Some(&key(3)));
    assert_eq!(io.follows, [key(3), key(1), key(2), key(3)]);
}

#[test]
fn a_pinned_run_the_listing_no_longer_has_is_let_go() {
    let mut io = Io::default();
    let mut c = listed(
        vec![
            info(1, ThreadState::Ended, 10),
            info(2, ThreadState::Ended, 20),
        ],
        &mut io,
    );
    c.select_run(key(1));
    sync(&mut c, &mut io);
    c.relist(&mut io);
    assert!(c.listed(Some(vec![info(2, ThreadState::Ended, 20)]), &mut io));
    assert!(sync(&mut c, &mut io).switched);
    assert_eq!(c.pinned_run(), None);
    assert_eq!(c.loaded_key(), Some(&key(2)));
}

#[test]
fn backoff_doubles_from_half_a_second_to_thirty() {
    let waits: Vec<Duration> = [1, 2, 3, 6, 7, 40].into_iter().map(backoff).collect();
    assert_eq!(
        waits,
        [500, 1_000, 2_000, 16_000, 30_000, 30_000].map(Duration::from_millis)
    );
}

fn stream(rows: &[(u64, &str)]) -> ThreadStream {
    let (items, rx) = mpsc::unbounded_channel();
    for (pos, said) in rows {
        items
            .send((Some(Pos(*pos)), text(*pos, said)))
            .expect("the stream is open");
    }
    let (cmds, _) = mpsc::unbounded_channel();
    Follow::new(1, rx, cmds)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_follow_is_retried_with_backoff_from_where_it_was() {
    let mut answers: VecDeque<Result<ThreadStream, ClientError>> = VecDeque::from([
        Err(ClientError::Timeout),
        Err(ClientError::Disconnected),
        Ok(stream(&[(5, "one"), (6, "two")])),
        Err(ClientError::Timeout),
    ]);
    let opened = RefCell::new(Vec::new());
    let slept = RefCell::new(Vec::new());
    let mut delivered = Vec::new();
    follow_with(
        |after| {
            opened.borrow_mut().push(after);
            std::future::ready(answers.pop_front().expect("an answer"))
        },
        |wait| {
            slept.borrow_mut().push(wait);
            std::future::ready(())
        },
        |d| {
            delivered.push(d);
            delivered.len() < 6
        },
    )
    .await;
    assert_eq!(
        delivered,
        [
            Delivery::Lost("timed out".into()),
            Delivery::Lost("the connection to the daemon is down".into()),
            Delivery::Open,
            Delivery::Rows(vec![text(5, "one"), text(6, "two")]),
            Delivery::Lost("its subscription ended".into()),
            Delivery::Lost("timed out".into()),
        ]
    );
    assert_eq!(opened.into_inner(), [None, None, None, Some(Pos(6))]);
    assert_eq!(
        slept.into_inner(),
        [500, 1_000, 500].map(Duration::from_millis)
    );
}

#[test]
fn a_follow_notice_belongs_to_the_thread_it_came_from() {
    let mut io = Io::default();
    let mut c = listed(
        vec![
            info(1, ThreadState::Running, 10),
            info(2, ThreadState::Running, 20),
        ],
        &mut io,
    );
    assert_eq!(c.loaded_key(), Some(&key(2)));
    assert_eq!(io.follows, [key(2), key(1)]);
    assert!(c.following(&key(2), Some("refused".into())));
    assert!(!c.following(&key(2), Some("refused".into())));
    assert_eq!(c.follow_notice(), Some("refused"));
    assert!(c.following(&key(1), Some("down".into())));
    assert_eq!(c.follow_notice(), Some("refused"));
    assert!(c.following(&key(2), None));
    assert_eq!(c.follow_notice(), None);
    assert!(!c.following(&key(9), Some("gone".into())));
}

#[test]
fn an_older_page_arriving_after_a_switch_is_kept_for_its_own_run() {
    let mut io = Io::default();
    let mut c = listed(
        vec![
            info(1, ThreadState::Ended, 10),
            info(2, ThreadState::Ended, 20),
            info(3, ThreadState::Ended, 30),
        ],
        &mut io,
    );
    read_older(&mut c, &mut io);
    assert_eq!(io.reads, [key(2)]);
    read_older(&mut c, &mut io);
    assert_eq!(io.reads, [key(2)]);

    c.select_run(key(1));
    sync(&mut c, &mut io);
    c.older_arrived(key(2), Ok(view(&["Earlier"])));
    assert_eq!(c.loaded_key(), Some(&key(1)));
    assert_eq!(c.view_of(&key(2)).map(|v| v.blocks.len()), Some(1));
    assert_eq!(c.history_error(), None);

    read_older(&mut c, &mut io);
    assert_eq!(io.reads, [key(2), key(3)]);
    c.older_arrived(key(3), Err("refused".into()));
    assert_eq!(c.history_error(), Some("refused"));
    assert_eq!(c.view_of(&key(3)), None);
    assert_eq!(c.loaded_key(), Some(&key(1)));
    c.clear_history_error();
    assert_eq!(c.history_error(), None);
}

#[test]
fn a_relist_asked_for_while_listing_goes_out_once_the_answer_is_in() {
    let mut io = Io::default();
    let mut c = Controller::new(AgentId::from_u128(1));
    c.relist(&mut io);
    c.relist(&mut io);
    assert_eq!(io.lists, 1);
    assert!(!c.listed(None, &mut io));
    assert_eq!(io.lists, 2);
    assert!(c.listed(Some(vec![]), &mut io));
    assert_eq!(io.lists, 2);
}

#[test]
fn a_turn_or_subagent_row_asks_for_the_listing_again() {
    let mut io = Io::default();
    let mut c = listed(vec![info(1, ThreadState::Running, 10)], &mut io);
    assert_eq!(io.lists, 1);
    assert!(c.rows(&key(1), [text(1, "Plain")], &mut io));
    assert_eq!(io.lists, 1);
    let started = run_item(2, 1_002, "i-2".into(), ItemBody::TurnStarted);
    assert!(c.rows(&key(1), [started], &mut io));
    assert_eq!(io.lists, 2);
    let shown = c.view().map(|v| v.blocks.len());
    assert!(!c.rows(&key(9), [text(3, "Elsewhere")], &mut io));
    assert_eq!(c.view().map(|v| v.blocks.len()), shown);
    assert_eq!(io.lists, 2);
}

#[test]
fn a_run_that_ends_while_followed_beside_the_shown_one_is_kept() {
    let mut io = Io::default();
    let mut c = listed(
        vec![
            info(1, ThreadState::Running, 10),
            info(2, ThreadState::Running, 20),
        ],
        &mut io,
    );
    assert!(c.rows(&key(1), [text(1, "Side")], &mut io));
    c.relist(&mut io);
    c.listed(
        Some(vec![
            info(1, ThreadState::Ended, 10),
            info(2, ThreadState::Running, 20),
        ]),
        &mut io,
    );
    let synced = sync(&mut c, &mut io);
    assert_eq!(
        synced,
        Synced {
            switched: false,
            ended: true
        }
    );
    assert_eq!(stopped(&io), [key(1)]);
    assert_eq!(c.prior_view(&key(1)).map(|v| v.blocks.len()), Some(1));
}

#[test]
fn the_lead_is_followed_once() {
    let mut io = Io::default();
    let mut c = Controller::new(AgentId::from_u128(1));
    c.follow_lead(&mut io);
    c.follow_lead(&mut io);
    assert_eq!(io.leads, 1);
    c.lead_rows([text(1, "Hello")]);
    assert_eq!(c.lead_view().blocks.len(), 1);
}

#[test]
fn a_controller_for_one_run_shows_only_that_run_and_keeps_it() {
    let mut io = Io::default();
    let mut c = Controller::for_run(key(1));
    c.relist(&mut io);
    let mut child = info(1, ThreadState::Ended, 12);
    child.key = key(1).child("toolu_a");
    assert!(c.listed(
        Some(vec![
            info(1, ThreadState::Ended, 10),
            child,
            info(2, ThreadState::Running, 20),
        ]),
        &mut io,
    ));
    assert_eq!(
        c.infos().iter().map(|i| i.key.clone()).collect::<Vec<_>>(),
        [key(1), key(1).child("toolu_a")]
    );
    assert!(sync(&mut c, &mut io).switched);
    assert_eq!(c.loaded_key(), Some(&key(1)));
    assert_eq!(io.follows, [key(1)]);
    assert!(!c.follow_newest());
    c.go_to(0);
    assert_eq!(c.pinned_run(), Some(&key(1)));

    let mut io = Io::default();
    let mut c = Controller::for_run(key(1).child("toolu_a"));
    c.relist(&mut io);
    let mut child = info(1, ThreadState::Ended, 12);
    child.key = key(1).child("toolu_a");
    assert!(c.listed(Some(vec![info(1, ThreadState::Ended, 10), child]), &mut io));
    sync(&mut c, &mut io);
    assert_eq!(c.loaded_key(), Some(&key(1).child("toolu_a")));
    assert_eq!(
        c.trail(&tv::runs(c.infos())),
        [key(1), key(1).child("toolu_a")]
    );
}
