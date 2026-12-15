use x100_core::effort::Effort;
use x100_core::fold::{DaemonState, LeaseRecord, Project};
use x100_core::harness::Harness;
use x100_core::run::RunPurpose;
use x100_router::Installed;

pub(crate) fn check(
    project: &Project,
    daemon: &DaemonState,
    installed: &Installed,
    effort: Effort,
) -> Result<(), String> {
    let fixed = project.chat_pick.as_ref().and_then(|p| p.fixed_model());
    let mut logins = daemon
        .harnesses()
        .filter(|h| {
            project.settings.allowed.contains(&h.id)
                && installed.harnesses.contains(&h.id)
                && h.is_codex_login()
                && daemon.is_blocked(h.id).is_none()
        })
        .peekable();
    let reason = if logins.peek().is_none() {
        "Image generation needs an installed, unblocked Codex login allowed in this project."
            .to_owned()
    } else if let Some(model) = fixed {
        if logins.any(|h| {
            h.models
                .iter()
                .any(|m| m.model == *model && !m.levels.is_empty())
        }) {
            return Ok(());
        }
        format!(
            "Fix subagents requires `{}`, which no allowed Codex login offers.",
            model.0
        )
    } else {
        let mut levels = logins.flat_map(|h| &h.models).flat_map(|m| &m.levels);
        if levels.any(|(e, _)| project.settings.effort.admits(*e, effort)) {
            return Ok(());
        }
        format!("No allowed login meets {effort:?} effort within the project's range.")
    };
    Err(format!("No eligible Codex login for delegation. {reason}"))
}

pub(crate) fn guidance(
    project: &Project,
    daemon: &DaemonState,
    installed: &Installed,
    current: &LeaseRecord,
    assigned: bool,
) -> String {
    if current.run.purpose == RunPurpose::Review {
        return String::new();
    }
    let route = if !assigned {
        match check(project, daemon, installed, project.settings.effort.min()) {
            Ok(()) => {
                "A Codex login is a potential route. Use `delegate` with `image_generation: true`. \
                       Omit `models`. The subagent must check that `image_gen` is present."
                    .to_owned()
            }
            Err(reason) => reason,
        }
    } else if daemon
        .harness(current.grant.harness)
        .is_some_and(Harness::is_codex_login)
    {
        "You are the image subagent on a Codex login. Check for `image_gen` now. If present, \
         use `image_gen` directly. If absent, report a blocker. Do not delegate it again."
            .to_owned()
    } else {
        "Your image task requires a Codex login. Report this missing login as a blocker.".to_owned()
    };
    format!("CODEX IMAGE GENERATION. {route}")
}
