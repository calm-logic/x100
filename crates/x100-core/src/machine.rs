#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MachineKind {
    Agent,
    Driver,
    Lease,
    Job,
    Action,
    Task,
    Round,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[error("{machine:?} in state {state} does not accept {event}")]
pub struct Rejected {
    pub machine: MachineKind,
    pub state: &'static str,
    pub event: &'static str,
}
