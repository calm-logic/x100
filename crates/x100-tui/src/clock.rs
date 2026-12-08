use x100_core::time::{Clock, Timestamp};

pub struct WallClock;

impl Clock for WallClock {
    fn now(&self) -> Timestamp {
        crate::views::thread::now()
    }
}
