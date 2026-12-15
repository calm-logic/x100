use x100_core::event::{DaemonEvent, Envelope, Seq};
use x100_core::fold::{DaemonState, Key, ProjectState};
use x100_core::harness::{Blocked, Login};
use x100_core::party::Actor;
use x100_core::testing::{CLAUDE, CODEX, START, daemon_log, fernleaf};
use x100_router::{block, unblock};

struct Log(Vec<Envelope<DaemonEvent>>);

impl Log {
    fn on_one_login() -> Log {
        let mut log = Log(daemon_log(START));
        let d = log.state();
        let shared = [CLAUDE, CODEX].map(|h| {
            let mut harness = d.harness(h).expect("registered").clone();
            harness.login = Some(Login("/home/builder/.shared".into()));
            (Actor::Daemon, DaemonEvent::HarnessUpdated(harness))
        });
        log.push(shared.into());
        log
    }

    fn push(&mut self, events: Vec<(Actor, DaemonEvent)>) {
        for (by, event) in events {
            let seq = Seq(self.0.len() as u64 + 1);
            let at = self.0.last().map_or(START, |e| e.at);
            self.0.push(Envelope { seq, at, by, event });
        }
    }

    fn state(&self) -> DaemonState {
        DaemonState::fold(&self.0).expect("the daemon's log folds")
    }

    fn blocked(&self) -> Vec<(x100_core::id::HarnessId, Blocked)> {
        self.state().blocked().map(|(h, b)| (h, b.why)).collect()
    }
}

fn items(d: &DaemonState) -> Vec<Key> {
    let project = ProjectState::fold(&fernleaf().log).expect("the scenario folds");
    d.waiting([&project]).iter().map(|w| w.key()).collect()
}

#[test]
fn a_refusal_of_the_login_blocks_every_harness_on_it_and_a_turn_on_either_clears_both() {
    let paid = Blocked::PaymentRefused;
    for cleared_by in [CLAUDE, CODEX] {
        let mut log = Log::on_one_login();
        log.push(block(&log.state(), CLAUDE, paid));
        assert_eq!(log.blocked(), [(CLAUDE, paid), (CODEX, paid)]);
        assert_eq!(items(&log.state()).len(), 1, "one item for the login");
        assert!(block(&log.state(), CODEX, paid).is_empty(), "nothing new");
        log.push(unblock(&log.state(), cleared_by));
        assert_eq!(log.blocked(), [], "cleared by a turn on {cleared_by}");
    }
}

#[test]
fn a_turn_on_a_harness_not_blocked_clears_its_logins_block_and_a_missing_program_stays_its_own() {
    let mut log = Log::on_one_login();
    log.push(vec![(
        Actor::Daemon,
        DaemonEvent::HarnessBlocked {
            harness: CLAUDE,
            why: Blocked::KeyRefused,
        },
    )]);
    log.push(unblock(&log.state(), CODEX));
    assert_eq!(log.blocked(), [], "the login works again");

    log.push(block(&log.state(), CLAUDE, Blocked::ProgramMissing));
    assert_eq!(log.blocked(), [(CLAUDE, Blocked::ProgramMissing)]);
    assert_eq!(items(&log.state()).len(), 1);
    log.push(block(&log.state(), CODEX, Blocked::PaymentRefused));
    assert_eq!(
        log.blocked(),
        [
            (CLAUDE, Blocked::ProgramMissing),
            (CODEX, Blocked::PaymentRefused)
        ],
        "the login's refusal leaves the missing program as it is"
    );
    assert_eq!(items(&log.state()).len(), 2, "each its own item");
    log.push(unblock(&log.state(), CODEX));
    assert_eq!(
        log.blocked(),
        [(CLAUDE, Blocked::ProgramMissing)],
        "only the builder mends a missing program"
    );
}

#[test]
fn retrying_an_edited_connection_rejoins_the_same_login_alert_until_the_reason_changes() {
    let mut log = Log::on_one_login();
    let payment = Blocked::PaymentRefused;
    log.push(block(&log.state(), CLAUDE, payment));
    let occurrence = |d: &DaemonState, harness| {
        let waiting = d.waiting_on(&[harness].into());
        assert_eq!(waiting.len(), 1);
        waiting[0].kind.harness_occurrence().unwrap()
    };
    let original = occurrence(&log.state(), CLAUDE);
    assert_eq!(occurrence(&log.state(), CODEX), original);

    let mut edited = log.state().harness(CLAUDE).unwrap().clone();
    edited.label = Some("Edited".into());
    log.push(vec![(Actor::Daemon, DaemonEvent::HarnessUpdated(edited))]);
    assert!(log.state().is_blocked(CLAUDE).is_none());
    assert_eq!(occurrence(&log.state(), CODEX), original);
    log.push(block(&log.state(), CODEX, payment));
    assert_eq!(occurrence(&log.state(), CLAUDE), original);
    assert_eq!(occurrence(&log.state(), CODEX), original);

    log.push(block(&log.state(), CODEX, Blocked::LoginNeeded));
    let changed = occurrence(&log.state(), CLAUDE);
    assert!(changed > original);
    assert_eq!(occurrence(&log.state(), CODEX), changed);
    log.push(block(&log.state(), CLAUDE, payment));
    let returned = occurrence(&log.state(), CODEX);
    assert!(returned > changed);
    assert_eq!(occurrence(&log.state(), CLAUDE), returned);

    log.push(unblock(&log.state(), CODEX));
    log.push(block(&log.state(), CLAUDE, payment));
    assert!(occurrence(&log.state(), CLAUDE) > returned);
}
