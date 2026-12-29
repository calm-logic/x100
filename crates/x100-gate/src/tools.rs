use std::time::Duration;

use x100_core::effort::Effort;
use x100_core::fold::ProjectState;
use x100_core::id::AgentId;
use x100_core::job::Schedule;
use x100_core::tool::{Proposal, Recipient, TaskOp, ToolCall};

use crate::command::{self, Reading};
use crate::rule::{self, Matched, Rule};

const FAST: Duration = Duration::from_secs(10 * 60);

pub fn rule(
    state: &ProjectState,
    _agent: AgentId,
    call: &ToolCall,
    workspace: Option<&str>,
) -> Matched {
    use ToolCall as T;
    let row: &'static Rule = match call {
        T::Delegate { effort, .. } => {
            if *effort == Effort::Max {
                &rule::DELEGATE_MAX
            } else {
                &rule::DELEGATE
            }
        }
        T::Schedule { when, .. } => match when {
            Schedule::Once { .. } => &rule::SCHEDULE_ONCE,
            Schedule::Every { every, .. } if every.get() < FAST => &rule::SCHEDULE_FAST,
            Schedule::Every { .. } => &rule::SCHEDULE_REPEATING,
        },
        T::StartProcess { command, port, .. } => {
            return match command::read(command, workspace) {
                Reading::Matched(m) => m,
                Reading::Unknown | Reading::Ordinary => match port {
                    Some(port) => Matched::because(
                        &rule::START_PROCESS_EXPOSED,
                        format!("port {port} inside, opened on 127.0.0.1"),
                    ),
                    None => Matched::of(&rule::START_PROCESS),
                },
            };
        }
        T::ProposeChange(Proposal::Skill { .. }) => &rule::ROUTINE,
        T::ReadFile { .. }
        | T::SearchLog { .. }
        | T::Thread { .. }
        | T::ListSecrets {}
        | T::Task(TaskOp::Search(_))
        | T::Task(TaskOp::Read { .. })
        | T::ReadMergeRequest { .. }
        | T::ListCodebases {}
        | T::ListEnvironments {}
        | T::Environments {}
        | T::OtherAgents {}
        | T::RemoteStatus { .. } => &rule::RECALL,
        T::EnvHttp(_) => &rule::ENV_HTTP_UNBOUND,
        T::RemoteRun(_) => &rule::REMOTE_UNBOUND,
        T::RemoteStop { .. } => &rule::REMOTE_STOP,
        T::ClassifyBatch { .. } => &rule::CLASSIFY_BATCH,
        T::StartThread { .. } => &rule::START_THREAD,
        T::Message {
            to: Recipient::Agent(to),
            ..
        } => match state.agent(*to) {
            Some(_) => &rule::ROUTINE,
            None => &rule::MESSAGE_OUTSIDE,
        },
        T::ListIntegrations {} => &rule::LIST_INTEGRATIONS,
        T::RecordEvidence { .. } => &rule::RECORD_EVIDENCE,
        T::RequestAccess { .. } => &rule::REQUEST_ACCESS,
        T::LinkProject { .. } => &rule::LINK_PROJECT,
        T::UpsertHomebox { .. } => &rule::UPSERT_HOMEBOX,
        T::UpdateProjectSettings {
            remote_repo: Some(true),
            ..
        } => &rule::REMOTE_REPO_ENABLE,
        T::Deploy { .. } => match state.project() {
            Some(p) if p.homebox.is_some() || p.repository.is_some() => &rule::DEPLOY,
            _ => &rule::DEPLOY_PUBLISH,
        },
        T::Review { .. }
        | T::CannotSee { .. }
        | T::Land { .. }
        | T::Report { .. }
        | T::Wait { .. }
        | T::CancelJob { .. }
        | T::Task(TaskOp::Raise { .. })
        | T::Task(TaskOp::Cancel { .. })
        | T::Ask { .. }
        | T::Comment { .. }
        | T::Task(TaskOp::Update { .. })
        | T::Task(TaskOp::Size { .. })
        | T::AddFile { .. }
        | T::SetPreview { .. }
        | T::LoadSkill { .. }
        | T::StopProcess { .. }
        | T::ReadLog { .. }
        | T::UpdateProjectSettings { .. }
        | T::AddCodebase { .. }
        | T::UpsertEnvironment { .. }
        | T::AddEvidence { .. } => &rule::ROUTINE,
    };
    Matched::of(row)
}
