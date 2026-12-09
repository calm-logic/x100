use x100_core::id::Ulid;
use x100_core::time::Clock;

pub fn new_id<T>(clock: &dyn Clock, make: fn(Ulid) -> T) -> T {
    make(Ulid::from_parts(
        clock.now().as_millis(),
        ulid::Ulid::generate().random(),
    ))
}
