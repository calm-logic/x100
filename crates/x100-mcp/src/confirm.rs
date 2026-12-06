use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use x100_core::id::ProjectId;
use x100_core::project::SettingChange;
use x100_core::settings::DaemonSetting;

pub(crate) const LIFETIME: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Daemon(DaemonSetting),
    Project(ProjectId, SettingChange),
}

#[derive(Default)]
pub struct Confirmations {
    open: Mutex<HashMap<String, (Change, Instant)>>,
}

impl Confirmations {
    pub fn ask(&self, change: &Change) -> Result<String, String> {
        let mut bytes = [0u8; 12];
        getrandom::fill(&mut bytes).map_err(|e| format!("no code could be made: {e}"))?;
        let code: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        open.retain(|_, (_, made)| now.duration_since(*made) < LIFETIME);
        open.insert(code.clone(), (change.clone(), now));
        Ok(code)
    }

    pub fn take(&self, code: &str, change: &Change) -> bool {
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
        let on = Change::Daemon(DaemonSetting::RunWithoutSandbox(true));
        let other = Change::Daemon(DaemonSetting::DesktopNotifications(true));
        assert!(!c.take("", &on), "no code, no change");
        let code = c.ask(&on).unwrap();
        assert_eq!(code.len(), 24);
        assert!(!c.take(&code, &other), "a code is for its own change");
        assert!(c.take(&code, &on));
        assert!(!c.take(&code, &on), "a code works once");
        assert_ne!(c.ask(&on).unwrap(), c.ask(&on).unwrap());
    }

    #[test]
    fn a_project_code_is_for_its_project_and_command() {
        use x100_core::after_merge::AfterMerge;
        let c = Confirmations::default();
        let host = |cmd: &str| {
            SettingChange::AfterMerge(Some(AfterMerge {
                on_host: true,
                ..AfterMerge::new(cmd)
            }))
        };
        let (one, two) = (ProjectId::from_u128(1), ProjectId::from_u128(2));
        let code = c.ask(&Change::Project(one, host("make install"))).unwrap();
        assert!(!c.take(&code, &Change::Project(two, host("make install"))));
        assert!(!c.take(&code, &Change::Project(one, host("rm -rf ~"))));
        assert!(c.take(&code, &Change::Project(one, host("make install"))));
    }
}
