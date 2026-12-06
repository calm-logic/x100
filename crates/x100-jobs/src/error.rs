use x100_core::job::Interval;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("a repeat of {:?} is shorter than the minimum of {:?}", .asked.get(), .minimum.get())]
    RepeatTooShort { asked: Interval, minimum: Interval },
    #[error(transparent)]
    Store(#[from] x100_store::Error),
}
