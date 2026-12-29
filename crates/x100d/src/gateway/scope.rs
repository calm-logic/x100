use x100_core::access::mentions;
use x100_core::action::{Action, Request};
use x100_core::tool::ToolCall;
use x100_proto::{Call, LogId, ProjectSource};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    PreAuth,
    Read,
    Write,
    Computer,
    Denied(&'static str),
}

const NOT_FROM_A_PHONE: Scope = Scope::Denied("not allowed from a paired phone");

pub(crate) const NOT_FROM_A_COMPUTER: &str = "not allowed from a linked computer";

const SHARES_A_PATH: Scope = Scope::Denied(
    "a message from a paired phone cannot share a path with @: send it from the desktop app or the terminal interface",
);

const NAMES_A_FOLDER: Scope = Scope::Denied(
    "a paired phone cannot make a project of a folder on this machine: do that in the desktop app or the terminal interface",
);

pub(crate) const APPROVES_A_PATH: &str = "a paired phone cannot approve a request for a path: approve it in the desktop app or the terminal interface";

fn write_if(allowed: bool) -> Scope {
    if allowed {
        Scope::Write
    } else {
        NOT_FROM_A_PHONE
    }
}

pub(crate) fn asks_for_a_path(action: &Action) -> bool {
    matches!(
        action.request,
        Request::Tool {
            call: ToolCall::RequestAccess { .. },
            ..
        }
    )
}

pub(crate) fn scope(call: &Call) -> Scope {
    match call {
        Call::Hello(_)
        | Call::RedeemPairing(_)
        | Call::ChallengeRequest(_)
        | Call::JoinComputer(_)
        | Call::ProveChallenge(_) => Scope::PreAuth,

        Call::ReadComputer(_) | Call::DeliverMessage(_) | Call::LeaveComputer(_) => Scope::Computer,

        Call::ReadLog(p) => match p.log {
            LogId::Project(_) => Scope::Read,
            LogId::Daemon => NOT_FROM_A_PHONE,
        },

        Call::Subscribe(_)
        | Call::Unsubscribe(_)
        | Call::ListThreads(_)
        | Call::ReadToolUsage(_)
        | Call::ListRuns(_)
        | Call::SearchThreads(_)
        | Call::ReadThread(_)
        | Call::OpenNeeds(_)
        | Call::ListWaiting(_)
        | Call::ListTasks(_)
        | Call::ReadChatOverview(_)
        | Call::ReadMergeDiff(_)
        | Call::SubscribeThread(_)
        | Call::ListProjects(_)
        | Call::GetProject(_)
        | Call::ListSpecs(_)
        | Call::ReadSpec(_)
        | Call::ReadTaskSeries(_)
        | Call::ReadTaskTimes(_)
        | Call::TaskThroughput(_)
        | Call::ReadHistory(_)
        | Call::FindCommits(_)
        | Call::ReadCommit(_)
        | Call::ReadFile(_)
        | Call::ReadInbox(_)
        | Call::ListComputers(_)
        | Call::ReadWaits(_) => Scope::Read,

        Call::SendChat(p) if !mentions(&p.body).is_empty() => SHARES_A_PATH,
        Call::PostComment(p) => write_if(p.evidence.is_empty()),
        Call::CreateProject(p) if matches!(p.source, ProjectSource::Local { .. }) => NAMES_A_FOLDER,
        Call::CreateProject(p) => write_if(p.settings.is_none()),

        Call::SendChat(_)
        | Call::UploadImagePart(_)
        | Call::DecideAction(_)
        | Call::SendBackMerge(_)
        | Call::CheckAgain(_)
        | Call::InterruptTurn(_)
        | Call::PauseProject(_)
        | Call::ResumeProject(_)
        | Call::StopWork(_)
        | Call::CancelJob(_)
        | Call::UpdateTasks(_) => Scope::Write,

        Call::SubscribeTerminal(_)
        | Call::ReadTerminal(_)
        | Call::ResizeTerminal(_)
        | Call::GetDaemon(_)
        | Call::SetDaemonSetting(_)
        | Call::SetClock(_)
        | Call::StopEverything(_)
        | Call::ListMachines(_)
        | Call::ScanMachine(_)
        | Call::AddMachine(_)
        | Call::ConfirmMachine(_)
        | Call::ProbeMachine(_)
        | Call::SetMachineRiskFloor(_)
        | Call::RemoveMachine(_)
        | Call::SetMachineCap(_)
        | Call::GetRoom(_)
        | Call::RescanHarnesses(_)
        | Call::ReleaseWindow(_)
        | Call::ConnectHarness(_)
        | Call::DisconnectHarness(_)
        | Call::AddCredential(_)
        | Call::ReplaceCredential(_)
        | Call::ScopeCredential(_)
        | Call::RemoveCredential(_)
        | Call::ConnectDecisionModel(_)
        | Call::DisconnectDecisionModel(_)
        | Call::SetDecisionModelEnabled(_)
        | Call::ListIntegrations(_)
        | Call::ConnectHomebox(_)
        | Call::ConnectGitLab(_)
        | Call::ConnectGitHub(_)
        | Call::DisconnectIntegration(_)
        | Call::ListHomeboxProjects(_)
        | Call::RenameProject(_)
        | Call::EditConversation(_)
        | Call::ArchiveProject(_)
        | Call::DeleteProject(_)
        | Call::ChangeProjectSetting(_)
        | Call::SetEnvironmentHttp(_)
        | Call::GrantMachine(_)
        | Call::WithdrawMachine(_)
        | Call::ReconcileEnvironmentHttp(_)
        | Call::LinkHomebox(_)
        | Call::UnlinkHomebox(_)
        | Call::DeployProject(_)
        | Call::StartPreview(_)
        | Call::StopPreview(_)
        | Call::RunAfterMerge(_)
        | Call::Reflect(_)
        | Call::StartWorkAgain(_)
        | Call::RevokeAccess(_)
        | Call::CreateTasks(_)
        | Call::ChangeTaskSize(_)
        | Call::ReviewReport(_)
        | Call::LookAgain(_)
        | Call::UploadFile(_)
        | Call::ReadPath(_)
        | Call::FindPaths(_)
        | Call::ListFolder(_)
        | Call::RemoveFile(_)
        | Call::SteerAgent(_)
        | Call::ListSkills(_)
        | Call::ReadSkill(_)
        | Call::WriteSkill(_)
        | Call::GetGateway(_)
        | Call::SetGateway(_)
        | Call::PairGateway(_)
        | Call::ListDevices(_)
        | Call::RevokeDevice(_)
        | Call::InviteComputer(_)
        | Call::LinkComputer(_)
        | Call::UnlinkComputer(_) => NOT_FROM_A_PHONE,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use x100_core::id::{FileId, ProjectId};

    use super::*;

    fn of(method: &str, params: serde_json::Value) -> Scope {
        scope(&Call::parse(method, params).unwrap())
    }

    #[test]
    fn a_phone_reads_a_projects_log_and_not_the_daemons() {
        let page = json!({"order": "newest_first", "before": null, "limit": 5});
        let project = ProjectId::from_u128(1).to_string();
        assert_eq!(
            of(
                "events.read",
                json!({"log": {"project": project}, "page": page})
            ),
            Scope::Read
        );
        assert_eq!(
            of("events.read", json!({"log": "daemon", "page": page})),
            NOT_FROM_A_PHONE
        );
    }

    #[test]
    fn a_phone_sends_text_and_files_and_no_paths() {
        let send = |body: &str, attachments: Vec<FileId>| {
            of(
                "chat.send",
                json!({
                    "project": ProjectId::from_u128(1),
                    "body": body,
                    "attachments": attachments,
                    "in_reply_to": null,
                }),
            )
        };
        assert_eq!(send("hi", vec![]), Scope::Write);
        assert_eq!(send("hi", vec![FileId::from_u128(1)]), Scope::Write);
        for body in ["look at @/srv/data", "@~/notes, please", "(@\"/a b/c\")"] {
            assert_eq!(send(body, vec![]), SHARES_A_PATH, "{body}");
            assert_eq!(
                send(body, vec![FileId::from_u128(1)]),
                SHARES_A_PATH,
                "{body}"
            );
        }
        assert_eq!(
            send("mail ann@example.com about /srv/data", vec![]),
            Scope::Write
        );
    }

    #[test]
    fn a_phone_creates_a_project_by_name_or_repository_and_not_of_a_folder() {
        let create = |source: serde_json::Value, settings: serde_json::Value| {
            of(
                "projects.create",
                json!({"source": source, "settings": settings}),
            )
        };
        let named = json!({"kind": "new", "name": "Fernleaf"});
        let cloned = json!({
            "kind": "repository", "provider": "github", "owner": "calm-logic", "repo": "x100",
        });
        assert_eq!(create(named.clone(), json!(null)), Scope::Write);
        assert_eq!(create(cloned, json!(null)), Scope::Write);
        assert_eq!(
            create(json!({"kind": "local", "path": "/srv/site"}), json!(null)),
            NAMES_A_FOLDER
        );
        let settings = json!(crate::defaults::settings(&Default::default(), false));
        assert_eq!(create(named, settings), NOT_FROM_A_PHONE);
    }

    #[test]
    fn what_holds_secrets_or_runs_the_machine_is_denied() {
        for (method, params) in [
            ("daemon.get", json!({})),
            ("gateway.pair", json!({})),
            ("devices.list", json!({})),
            ("computers.invite", json!({})),
            ("computers.link", json!({"code": "x"})),
            ("integrations.list", json!({})),
            ("machines.list", json!({})),
        ] {
            assert_eq!(of(method, params), NOT_FROM_A_PHONE, "{method}");
        }
        assert_eq!(of("projects.list", json!({})), Scope::Read);
    }
}
