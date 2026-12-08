use x100_core::id::DriverId;

pub(crate) struct Sources {
    lease: DriverId,
    seq: u64,
}

impl Sources {
    pub(crate) fn new(lease: DriverId) -> Self {
        Self { lease, seq: 0 }
    }

    pub(crate) fn next(&mut self, scope: &str, tag: &str) -> String {
        self.seq += 1;
        format!("{scope}:{}:{tag}:{}", self.lease, self.seq)
    }

    pub(crate) fn of_lease(&self, scope: &str, tag: &str) -> String {
        format!("{scope}:{}:{tag}", self.lease)
    }
}
