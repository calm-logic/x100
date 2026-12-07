use x100_core::id::DriverId;

pub(crate) struct Sources {
    driver: DriverId,
    seq: u64,
}

impl Sources {
    pub(crate) fn new(driver: DriverId) -> Self {
        Self { driver, seq: 0 }
    }

    pub(crate) fn next(&mut self, scope: &str, tag: &str) -> String {
        self.seq += 1;
        format!("{scope}:{}:{tag}:{}", self.driver, self.seq)
    }

    pub(crate) fn of_driver(&self, scope: &str, tag: &str) -> String {
        format!("{scope}:{}:{tag}", self.driver)
    }
}
