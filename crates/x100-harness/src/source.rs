use x100_core::run::Lease;

pub(crate) struct Sources {
    lease: Lease,
    seq: u64,
}

impl Sources {
    pub(crate) fn new(lease: Lease) -> Self {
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
