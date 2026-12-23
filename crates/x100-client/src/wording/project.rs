use x100_core::job::{ProjectJob, ProjectRoutine};
use x100_core::project::SettingChange;

use super::{Names, quote, snippet};
use crate::words;

pub(super) fn setting(n: &Names, change: &SettingChange) -> String {
    match change {
        SettingChange::AskMeAbout(level) => {
            format!("Changed Ask me about to {}", words::ask_me_about(*level))
        }
        SettingChange::Budget(_) => "Changed the project's usage limit".into(),
        SettingChange::Effort(r) => format!(
            "Set the project's effort range to {} to {}",
            words::effort(r.min()),
            words::effort(r.max())
        ),
        SettingChange::Allow { harness, allowed } => format!(
            "{} {}",
            if *allowed {
                "Allowed"
            } else {
                "Stopped allowing"
            },
            words::harness(n.daemon, *harness)
        ),
        SettingChange::Homebox(Some(link)) => format!(
            "Linked the project to the Homebox project {} ({}), {}",
            link.project_name, link.repo_full_name, link.environment
        ),
        SettingChange::Homebox(None) => "Unlinked the project from Homebox".into(),
        SettingChange::Repository(full) => {
            format!("Published the project to the GitHub repository {full}")
        }
        SettingChange::RemoteRepo(true) => {
            "Turned on remote repository sync (auto-pull and auto-push on main)".into()
        }
        SettingChange::RemoteRepo(false) => {
            "Turned off remote repository sync (auto-pull and auto-push paused)".into()
        }
        SettingChange::ReflectAfterAccepted(on) => format!(
            "Turned {} reflection after the project lead's report on your task is accepted",
            if *on { "on" } else { "off" }
        ),
        SettingChange::ReflectEvery(every) => {
            format!(
                "Set the reflection schedule to {}",
                words::reflect_every(*every)
            )
        }
        SettingChange::AgentsReview(review) => {
            format!("Set what agents review: {}", words::agents_review(*review))
        }
        SettingChange::MergeReview(review) => format!(
            "Set review before landing: {}",
            words::merge_review(*review)
        ),
        SettingChange::Check(Some(check)) => format!(
            "Set the check command that must pass before a merge into main: `{}`",
            check.command
        ),
        SettingChange::Check(None) => "Cleared the check command".into(),
        SettingChange::AfterMerge(Some(a)) => format!(
            "Set the command run after a merge into main: {}",
            words::after_merge(a)
        ),
        SettingChange::AfterMerge(None) => "Cleared the after-merge command".into(),
        SettingChange::Pipeline(stages) => pipeline(stages),
        SettingChange::Sandbox(setup) => sandbox_setup(setup),
        SettingChange::Specs(true) => "Turned specs on".into(),
        SettingChange::Specs(false) => {
            "Turned specs off: tasks need no spec link and the Specs tab is hidden".into()
        }
        SettingChange::SpecDir(dir) => format!("Set the spec folder to `{dir}/`"),
        SettingChange::MaxDelegationDepth(depth) => {
            format!("Allowed delegations at most {depth} below the project lead")
        }
        SettingChange::MaxOpenChildren(open) => {
            format!("Allowed each run at most {open} children open at once")
        }
        SettingChange::CodeMode(true) => {
            "Turned Code Mode (experimental) on for new Claude connections".into()
        }
        SettingChange::CodeMode(false) => {
            "Turned Code Mode (experimental) off for new Claude connections".into()
        }
    }
}

pub(super) fn opened(o: &x100_core::project::Opened) -> String {
    use x100_core::project::Added;
    let short: String = o.head.0.chars().take(7).collect();
    let remotes = match o.remotes.as_slice() {
        [] => "no remote".to_owned(),
        [one] => format!("the remote {one}, which x100 never pushes to"),
        many => format!(
            "the remotes {}, which x100 never pushes to",
            many.join(", ")
        ),
    };
    let added: Vec<String> = o
        .added
        .iter()
        .map(|a| match a {
            Added::Repository => "a git repository, since the folder had none".to_owned(),
            Added::FirstCommit(c) => format!(
                "a first commit {} of the files there",
                c.0.chars().take(7).collect::<String>()
            ),
            Added::Excluded => "the line .x100/ to .git/info/exclude".to_owned(),
        })
        .collect();
    format!(
        "Opened the repository on {} at {short}, with {} {} and {remotes}. x100 added {}; its \
         agents work on branches named x100/ in worktrees under .x100/",
        o.branch,
        o.branches,
        if o.branches == 1 {
            "branch"
        } else {
            "branches"
        },
        if added.is_empty() {
            "nothing".to_owned()
        } else {
            added.join(" and ")
        },
    )
}

fn sandbox_setup(s: &x100_core::sandbox::SandboxSetup) -> String {
    let shown = if s.show.is_empty() {
        "nothing more".to_owned()
    } else {
        s.show
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let vars = if s.env.is_empty() {
        "no variables".to_owned()
    } else {
        s.env
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let room = match s.build_room {
        Some(r) => format!("{r} of disk for each build"),
        None => "no disk kept for builds".to_owned(),
    };
    format!("Set what the project's sandboxes see: {shown} read-only; {vars}; {room}")
}

pub fn job(n: &Names, does: &ProjectJob) -> String {
    match does {
        ProjectJob::Wake { agent, note, .. } => {
            format!("a wake-up for {}: {}", n.agent(*agent), snippet(note))
        }
        ProjectJob::Delegate { name, title, .. } => {
            format!("the task {} for a new agent, {name}", quote(title))
        }
        ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { lease }) => {
            format!("the end of {}'s warm period", n.lease_agent(*lease))
        }
        ProjectJob::Routine(ProjectRoutine::WaitDeadline { agent, .. }) => {
            format!("the deadline of {}'s wait", n.agent(*agent))
        }
        ProjectJob::Routine(ProjectRoutine::RoomWaitDeadline { agent }) => {
            format!(
                "the deadline of {}'s wait for a connection",
                n.agent(*agent)
            )
        }
        ProjectJob::Routine(ProjectRoutine::Reflect) => "the scheduled reflection".into(),
        ProjectJob::Routine(ProjectRoutine::Watchdog) => {
            "the watchdog's next look for stuck work".into()
        }
        ProjectJob::Routine(ProjectRoutine::AfterMerge) => {
            "the after-merge command's look at whether main is quiet".into()
        }
        ProjectJob::Routine(ProjectRoutine::RetryHeld { agent }) => {
            format!(
                "another try for {}, whose connections kept failing",
                n.agent(*agent)
            )
        }
    }
}

fn pipeline(stages: &[x100_core::pipeline::Stage]) -> String {
    match stages {
        [] => "Cleared the release pipeline".into(),
        [_] => "Set the release pipeline to 1 stage".into(),
        _ => format!("Set the release pipeline to {} stages", stages.len()),
    }
}
