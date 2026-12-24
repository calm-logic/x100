use x100_proto::{Call, LogId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    PreAuth,
    Read,
    Write,
    Denied,
}

fn write_if(allowed: bool) -> Scope {
    if allowed { Scope::Write } else { Scope::Denied }
}

pub(crate) fn scope(call: &Call) -> Scope {
    match call {
        Call::Hello(_)
        | Call::RedeemPairing(_)
        | Call::ChallengeRequest(_)
        | Call::ProveChallenge(_) => Scope::PreAuth,

        Call::ReadLog(p) => match p.log {
            LogId::Project(_) => Scope::Read,
            LogId::Daemon => Scope::Denied,
        },

        Call::Subscribe(_)
        | Call::Unsubscribe(_)
        | Call::ListThreads(_)
        | Call::ReadToolUsage(_)
        | Call::ListRuns(_)
        | Call::SearchThreads(_)
        | Call::ReadThread(_)
        | Call::OpenNeeds(_)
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
        | Call::ReadInbox(_)
        | Call::ReadWaits(_) => Scope::Read,

        Call::SendChat(p) => write_if(p.attachments.is_empty()),
        Call::PostComment(p) => write_if(p.evidence.is_empty()),

        Call::DecideAction(_)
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
        | Call::CreateProject(_)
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
        | Call::ReadMergeDiff(_)
        | Call::CreateTasks(_)
        | Call::ChangeTaskSize(_)
        | Call::ReviewReport(_)
        | Call::LookAgain(_)
        | Call::UploadFile(_)
        | Call::ReadFile(_)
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
        | Call::RevokeDevice(_) => Scope::Denied,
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
            Scope::Denied
        );
    }

    #[test]
    fn a_phone_sends_text_and_no_files() {
        let send = |attachments: Vec<FileId>| {
            of(
                "chat.send",
                json!({
                    "project": ProjectId::from_u128(1),
                    "body": "hi",
                    "attachments": attachments,
                    "in_reply_to": null,
                }),
            )
        };
        assert_eq!(send(vec![]), Scope::Write);
        assert_eq!(send(vec![FileId::from_u128(1)]), Scope::Denied);
    }

    #[test]
    fn what_holds_secrets_or_runs_the_machine_is_denied() {
        for (method, params) in [
            ("daemon.get", json!({})),
            ("gateway.pair", json!({})),
            ("devices.list", json!({})),
            ("integrations.list", json!({})),
            ("machines.list", json!({})),
        ] {
            assert_eq!(of(method, params), Scope::Denied, "{method}");
        }
        assert_eq!(of("projects.list", json!({})), Scope::Read);
    }
}
