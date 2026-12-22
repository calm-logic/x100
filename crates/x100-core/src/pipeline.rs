use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::after_merge::AfterMerge;

pub const AFTER_MERGE_STAGE: &str = "after-merge";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageEnvironment {
    Development,
    Staging,
    Production,
}

impl StageEnvironment {
    pub const ALL: [StageEnvironment; 3] = [
        StageEnvironment::Development,
        StageEnvironment::Staging,
        StageEnvironment::Production,
    ];

    pub fn name(self) -> &'static str {
        match self {
            StageEnvironment::Development => "development",
            StageEnvironment::Staging => "staging",
            StageEnvironment::Production => "production",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Stage {
    pub name: String,
    pub command: String,
    pub environment: StageEnvironment,
    #[serde(default)]
    pub needs_yes: bool,
}

impl Stage {
    pub fn after_merge(after: &AfterMerge) -> Self {
        Self {
            name: AFTER_MERGE_STAGE.into(),
            command: after.command.clone(),
            environment: StageEnvironment::Development,
            needs_yes: false,
        }
    }

    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("a pipeline stage needs a name".into());
        }
        if self.name.trim() != self.name || self.name.contains(char::is_control) {
            return Err(format!(
                "the stage name {:?} cannot start or end with a space or hold a control character",
                self.name
            ));
        }
        if self.name == AFTER_MERGE_STAGE {
            return Err("after-merge names the after-merge command, not a stage".into());
        }
        if self.command.trim().is_empty() {
            return Err(format!("stage {} needs a command", self.name));
        }
        if self.command.contains('\0') {
            return Err(format!(
                "the command of stage {} cannot hold a NUL character",
                self.name
            ));
        }
        Ok(())
    }
}

pub fn check_pipeline(stages: &[Stage]) -> Result<(), String> {
    let mut names = BTreeSet::new();
    for stage in stages {
        stage.check()?;
        if !names.insert(stage.name.as_str()) {
            return Err(format!("two stages are named {}", stage.name));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(name: &str, command: &str) -> Stage {
        Stage {
            name: name.into(),
            command: command.into(),
            environment: StageEnvironment::Staging,
            needs_yes: false,
        }
    }

    #[test]
    fn a_pipeline_is_checked_before_it_is_taken() {
        assert!(check_pipeline(&[stage("deploy", "make deploy")]).is_ok());
        assert!(check_pipeline(&[]).is_ok());
        assert!(check_pipeline(&[stage(" ", "make")]).is_err());
        assert!(check_pipeline(&[stage("deploy", "  ")]).is_err());
        assert!(check_pipeline(&[stage("deploy", "a\0b")]).is_err());
        assert!(check_pipeline(&[stage(AFTER_MERGE_STAGE, "make")]).is_err());
        assert!(check_pipeline(&[stage("deploy", "a"), stage("deploy", "b")]).is_err());
        assert!(check_pipeline(&[stage("deploy", "a"), stage("ship", "b")]).is_ok());
    }

    #[test]
    fn a_stage_name_that_reads_like_another_is_refused() {
        for name in [
            "after-merge ",
            " deploy",
            "deploy ",
            "deploy\u{a0}",
            "de\nploy",
            "de\tploy",
            "de\0ploy",
        ] {
            assert!(check_pipeline(&[stage(name, "make")]).is_err(), "{name:?}");
        }
        assert!(check_pipeline(&[stage("deploy to staging", "make")]).is_ok());
    }

    #[test]
    fn a_stage_is_read_from_its_environment_purpose_and_keeps_yes_optional() {
        let s: Stage = serde_json::from_str(
            r#"{"name": "ship", "command": "make ship", "environment": "production"}"#,
        )
        .unwrap();
        assert_eq!(s.environment, StageEnvironment::Production);
        assert!(!s.needs_yes);
    }

    #[test]
    fn an_after_merge_command_asks_no_yes_before_a_run_even_on_the_host() {
        for on_host in [false, true] {
            let after = AfterMerge {
                on_host,
                ..AfterMerge::new("make install")
            };
            assert!(!Stage::after_merge(&after).needs_yes);
        }
    }

    #[test]
    fn an_environment_is_named_by_its_purpose() {
        for env in StageEnvironment::ALL {
            assert_eq!(StageEnvironment::named(env.name()), Some(env));
        }
        assert_eq!(StageEnvironment::named("preview"), None);
    }
}
