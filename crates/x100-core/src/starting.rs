use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

static STARTING: RwLock<()> = RwLock::new(());

const PIPES_CAN_LEAK: bool = cfg!(target_os = "macos");

#[must_use]
pub struct Starting {
    _brief: Option<RwLockReadGuard<'static, ()>>,
    _lasting: Option<RwLockWriteGuard<'static, ()>>,
}

pub fn brief() -> Starting {
    let guard = PIPES_CAN_LEAK.then(|| STARTING.read().unwrap_or_else(|e| e.into_inner()));
    Starting {
        _brief: guard,
        _lasting: None,
    }
}

pub fn lasting() -> Starting {
    let guard = PIPES_CAN_LEAK.then(|| STARTING.write().unwrap_or_else(|e| e.into_inner()));
    Starting {
        _brief: None,
        _lasting: guard,
    }
}
