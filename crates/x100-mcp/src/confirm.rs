//! The codes that let a switch which asks first be turned on: never in the call that asks for it.
//!
//! The first call that would turn such a switch on is refused, with the question the app asks and
//! a code made then, at random. Only a later call that gives that code back turns it on, so no
//! single call can, however it is written: the code is not known until the refusal says it. A
//! code is for one setting and one value, works once, and lasts [`LIFETIME`]. Codes live in this
//! server's memory alone and end with it.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use x100_core::settings::DaemonSetting;

/// How long a code may be given back.
pub const LIFETIME: Duration = Duration::from_secs(5 * 60);

/// The codes given and not yet used, each with the change it is for.
#[derive(Default)]
pub struct Confirmations {
    open: Mutex<HashMap<String, (DaemonSetting, Instant)>>,
}

impl Confirmations {
    /// A new code for `change`, or why none could be made.
    pub fn ask(&self, change: &DaemonSetting) -> Result<String, String> {
        let mut bytes = [0u8; 12];
        getrandom::fill(&mut bytes).map_err(|e| format!("no code could be made: {e}"))?;
        let code: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        open.retain(|_, (_, made)| now.duration_since(*made) < LIFETIME);
        open.insert(code.clone(), (change.clone(), now));
        Ok(code)
    }

    /// Takes `code` if it was given for `change` and has not expired. A code given for another
    /// change stays open for it.
    pub fn take(&self, code: &str, change: &DaemonSetting) -> bool {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        match open.get(code.trim()) {
            Some((for_change, made)) if for_change == change => {
                let fresh = made.elapsed() < LIFETIME;
                open.remove(code.trim());
                fresh
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_works_once_and_only_for_its_change() {
        let c = Confirmations::default();
        let on = DaemonSetting::RunWithoutSandbox(true);
        let other = DaemonSetting::DesktopNotifications(true);
        assert!(!c.take("", &on), "no code, no change");
        let code = c.ask(&on).unwrap();
        assert_eq!(code.len(), 24);
        assert!(!c.take(&code, &other), "a code is for its own change");
        assert!(c.take(&code, &on));
        assert!(!c.take(&code, &on), "a code works once");
        assert_ne!(c.ask(&on).unwrap(), c.ask(&on).unwrap());
    }
}
