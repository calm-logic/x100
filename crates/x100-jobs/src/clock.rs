use std::time::{SystemTime, UNIX_EPOCH};

use x100_core::time::{Clock, Timestamp};

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        let since_epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Timestamp::from_millis(u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_the_current_time_in_milliseconds() {
        assert!(SystemClock.now().as_millis() > 1_735_689_600_000);
        assert!(SystemClock.now() <= SystemClock.now() + std::time::Duration::from_secs(1));
    }
}
