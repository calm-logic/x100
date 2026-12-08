use x100_core::time::{Clock, Timestamp};

pub struct WallClock;

impl Clock for WallClock {
    fn now(&self) -> Timestamp {
        x100_client::words::now()
    }
}
