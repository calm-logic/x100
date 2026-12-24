use std::collections::HashMap;
use std::net::IpAddr;
use std::time::Duration;

use x100_core::time::Timestamp;

const FAILURES: usize = 5;

const WINDOW: Duration = Duration::from_secs(60);

const FIRST_BLOCK: Duration = Duration::from_secs(60);

const LONGEST_BLOCK: Duration = Duration::from_secs(15 * 60);

#[derive(Default)]
pub(crate) struct Throttle {
    hosts: HashMap<IpAddr, Record>,
}

#[derive(Default)]
struct Record {
    failures: Vec<Timestamp>,
    blocked_until: Option<Timestamp>,
    block: Option<Duration>,
}

impl Record {
    fn forgotten(&self, now: Timestamp) -> bool {
        let quiet = self.failures.iter().all(|at| *at + WINDOW <= now);
        let free = self
            .blocked_until
            .is_none_or(|until| until + LONGEST_BLOCK <= now);
        quiet && free
    }
}

impl Throttle {
    pub(crate) fn blocked(&self, host: IpAddr, now: Timestamp) -> bool {
        self.hosts
            .get(&host)
            .and_then(|r| r.blocked_until)
            .is_some_and(|until| now < until)
    }

    pub(crate) fn failed(&mut self, host: IpAddr, now: Timestamp) {
        if host.is_loopback() {
            return;
        }
        self.hosts.retain(|_, r| !r.forgotten(now));
        let record = self.hosts.entry(host).or_default();
        record.failures.retain(|at| *at + WINDOW > now);
        record.failures.push(now);
        if record.failures.len() < FAILURES {
            return;
        }
        let block = record
            .block
            .map_or(FIRST_BLOCK, |last| (last * 2).min(LONGEST_BLOCK));
        record.block = Some(block);
        record.blocked_until = Some(now + block);
        record.failures.clear();
    }

    pub(crate) fn succeeded(&mut self, host: IpAddr) {
        self.hosts.remove(&host);
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    const HOST: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));

    fn at(secs: u64) -> Timestamp {
        Timestamp::from_millis(secs * 1000)
    }

    fn fail(t: &mut Throttle, from: u64) {
        for second in from..from + 5 {
            t.failed(HOST, at(second));
        }
    }

    #[test]
    fn five_failures_in_a_minute_block_and_each_block_after_is_twice_as_long() {
        let mut t = Throttle::default();
        for second in 0..4 {
            t.failed(HOST, at(second));
        }
        assert!(!t.blocked(HOST, at(4)));
        t.failed(HOST, at(4));
        assert!(t.blocked(HOST, at(63)));
        assert!(!t.blocked(HOST, at(64)));
        assert!(!t.blocked(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)), at(5)));
        fail(&mut t, 64);
        assert!(t.blocked(HOST, at(68 + 119)));
        assert!(!t.blocked(HOST, at(68 + 120)));
    }

    #[test]
    fn a_forwarder_on_this_machine_is_never_blocked() {
        let forwarder = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let mut t = Throttle::default();
        for second in 0..50 {
            t.failed(forwarder, at(second));
            assert!(!t.blocked(forwarder, at(second)));
        }
    }

    #[test]
    fn a_block_is_never_longer_than_fifteen_minutes() {
        let mut t = Throttle::default();
        let mut now = 0;
        for _ in 0..8 {
            fail(&mut t, now);
            now += 4 + 15 * 60;
        }
        fail(&mut t, now);
        assert!(t.blocked(HOST, at(now + 4 + 899)));
        assert!(!t.blocked(HOST, at(now + 4 + 900)));
    }

    #[test]
    fn slow_failures_and_a_success_block_nothing() {
        let mut t = Throttle::default();
        for n in 0..20 {
            t.failed(HOST, at(n * 30));
            assert!(!t.blocked(HOST, at(n * 30)));
        }
        fail(&mut t, 1000);
        t.succeeded(HOST);
        assert!(!t.blocked(HOST, at(1005)));
    }
}
