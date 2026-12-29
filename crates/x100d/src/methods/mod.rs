mod agents;
mod chat;
pub(crate) mod computers;
mod control;
mod credentials;
pub(crate) mod daemon;
mod decision;
mod files;
mod folders;
pub(crate) mod gateway;
mod harnesses;
mod history;
mod integrations;
mod machines;
mod paths;
mod projects;
mod shelf;
mod steer;
mod waiting;

pub(crate) use daemon::terminal_of;
pub(crate) use harnesses::without as harness_without;
pub(crate) use integrations::without as integration_without;

use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use x100_core::id::ProjectId;
use x100_orch::Refused;
use x100_proto::{Call, ErrorCode, ImagePartTaken, ReadFile, ReadMergeDiff, RpcError};
use x100_store::ProjectStore;
use x100_store::git::CredentialFiles;

use crate::gateway::image::Image;
use crate::hub::Hub;

pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f)
        .await
        .expect("a blocking task panicked")
}

pub fn store_error(e: &x100_store::Error) -> RpcError {
    match e {
        x100_store::Error::Rejected(f) => RpcError::new(ErrorCode::Rejected, f.to_string()),
        other => RpcError::new(ErrorCode::Internal, other.to_string()),
    }
}

pub(crate) fn refused(e: Refused) -> RpcError {
    match e {
        Refused::NotFound(m) => RpcError::new(ErrorCode::NotFound, m),
        Refused::WrongState(m) => RpcError::new(ErrorCode::WrongState, m),
        Refused::Rejected(m) => RpcError::new(ErrorCode::Rejected, m),
        Refused::Store(e) => store_error(&e),
    }
}

pub(crate) fn project(hub: &Hub, id: ProjectId) -> Result<ProjectStore, RpcError> {
    hub.project(id)
        .ok_or_else(|| RpcError::new(ErrorCode::NotFound, format!("no project {id}")))
}

pub(crate) fn out<T: Serialize>(result: Result<T, RpcError>) -> Result<Value, RpcError> {
    result.map(|v| serde_json::to_value(v).expect("results serialise"))
}

pub(crate) async fn merge_diff_for_a_phone(hub: &Hub, p: ReadMergeDiff) -> Result<Value, RpcError> {
    out(chat::merge_diff(hub, p, CredentialFiles::Withheld).await)
}

pub(crate) async fn image_for_a_phone(hub: &Hub, p: ReadFile) -> Result<Value, RpcError> {
    out(files::read_image(hub, p).await)
}

pub(crate) async fn image_from_a_phone(
    hub: &Hub,
    taken: Result<Option<Image>, RpcError>,
) -> Result<Value, RpcError> {
    let file = match taken? {
        Some(image) => Some(files::upload_image(hub, image).await?.file),
        None => None,
    };
    out(Ok(ImagePartTaken { file }))
}

pub async fn call(hub: &Arc<Hub>, call: Call) -> Result<Value, RpcError> {
    match call {
        Call::ReadLog(p) => out(daemon::read_log(hub, p).await),
        Call::TaskThroughput(p) => out(daemon::task_throughput(hub, p).await),
        Call::ListThreads(p) => out(daemon::list_threads(hub, p).await),
        Call::ReadToolUsage(p) => out(daemon::tool_usage(hub, p).await),
        Call::ListRuns(p) => out(daemon::list_runs(hub, p).await),
        Call::SearchThreads(p) => out(daemon::search_threads(hub, p).await),
        Call::ReadThread(p) => out(daemon::read_thread(hub, p).await),
        Call::OpenNeeds(p) => out(daemon::open_needs(hub, p).await),
        Call::ListWaiting(_) => out(Ok(waiting::list(hub))),
        Call::ListTasks(p) => out(projects::tasks(hub, p).await),
        Call::ReadChatOverview(p) => out(projects::chat_overview(hub, p).await),
        Call::ReadTerminal(p) => out(daemon::read_terminal(hub, p).await),
        Call::GetDaemon(_) => out(Ok(hub.log.state())),
        Call::SetDaemonSetting(p) => out(daemon::set_setting(hub, p).await),
        Call::SetClock(p) => out(daemon::set_clock(hub, p).await),
        Call::ListProjects(_) => out(Ok(projects::list(hub))),
        Call::GetProject(p) => out(projects::get(hub, p)),
        Call::CreateProject(p) => out(projects::create(hub, p).await),
        Call::ChangeProjectSetting(p) => out(projects::change_setting(hub, p).await),
        Call::SetEnvironmentHttp(p) => out(hub
            .orch
            .set_environment_http(p.project, p.environment, p.expected_revision, p.capability)
            .await
            .map(|()| x100_proto::Done {})
            .map_err(refused)),
        Call::ReconcileEnvironmentHttp(p) => out(hub
            .orch
            .reconcile_environment_http(p.project, p.operation)
            .await
            .map(|()| x100_proto::Done {})
            .map_err(refused)),
        Call::EditConversation(p) => out(projects::edit_conversation(hub, p).await),
        Call::RenameProject(p) => out(projects::rename(hub, p).await),
        Call::ArchiveProject(p) => out(projects::archive(hub, p).await),
        Call::DeleteProject(p) => out(projects::delete(hub, p).await),
        Call::RevokeAccess(p) => out(projects::revoke_access(hub, p).await),
        Call::PauseProject(p) => out(control::pause(hub, p).await),
        Call::ResumeProject(p) => out(control::resume(hub, p).await),
        Call::StopWork(p) => out(control::stop(hub, p).await),
        Call::StartWorkAgain(p) => out(control::start_again(hub, p).await),
        Call::StopEverything(p) => out(control::stop_everything(hub, p).await),
        Call::SendChat(p) => out(chat::send(hub, p).await),
        Call::PostComment(p) => out(chat::comment(hub, p).await),
        Call::ReadMergeDiff(p) => out(chat::merge_diff(hub, p, CredentialFiles::Shown).await),
        Call::SendBackMerge(p) => out(chat::send_back(hub, p).await),
        Call::CheckAgain(p) => out(chat::check_again(hub, p).await),
        Call::UpdateTasks(p) => out(chat::update_tasks(hub, p).await),
        Call::ListSpecs(p) => out(hub.orch.list_specs(p.project).await.map_err(refused)),
        Call::ReadSpec(p) => out(hub.orch.spec_file(p.project, p.path).await.map_err(refused)),
        Call::CreateTasks(p) => out(chat::create_tasks(hub, p).await),
        Call::ChangeTaskSize(p) => out(chat::set_task_size(hub, p).await),
        Call::ReviewReport(p) => out(chat::review_report(hub, p).await),
        Call::LookAgain(p) => out(chat::look_again(hub, p).await),
        Call::ReadTaskSeries(p) => out(daemon::task_series(hub, p).await),
        Call::ReadTaskTimes(p) => out(daemon::task_times(hub, p).await),
        Call::UploadFile(p) => out(files::upload(hub, p).await),
        Call::ReadFile(p) => out(files::read(hub, p).await),
        Call::ReadPath(p) => out(paths::read(hub, p).await),
        Call::FindPaths(p) => out(paths::find(hub, p).await),
        Call::ListFolder(p) => out(folders::list(hub, p).await),
        Call::ReadHistory(p) => out(history::read(hub, p).await),
        Call::FindCommits(p) => out(history::find(hub, p).await),
        Call::ReadCommit(p) => out(history::commit(hub, p).await),
        Call::RemoveFile(p) => out(files::remove(hub, p).await),
        Call::CancelJob(p) => out(agents::cancel_job(hub, p).await),
        Call::DecideAction(p) => out(agents::decide(hub, p).await),
        Call::SteerAgent(p) => out(steer::send(hub, p).await),
        Call::ReadInbox(p) => out(agents::inbox(hub, p)),
        Call::ReadWaits(p) => out(agents::waits(hub, p)),
        Call::InterruptTurn(p) => out(agents::interrupt_turn(hub, p).await),
        Call::ResizeTerminal(p) => out(agents::resize_terminal(hub, p).await),
        Call::ListMachines(p) => out(Ok(machines::list(hub, p))),
        Call::ScanMachine(p) => out(machines::scan(hub, p).await),
        Call::AddMachine(p) => out(machines::add(hub, p).await),
        Call::ConfirmMachine(p) => out(machines::confirm(hub, p).await),
        Call::ProbeMachine(p) => out(machines::probe(hub, p).await),
        Call::SetMachineRiskFloor(p) => out(machines::set_risk_floor(hub, p).await),
        Call::RemoveMachine(p) => out(machines::remove(hub, p).await),
        Call::GrantMachine(p) => out(machines::grant(hub, p).await),
        Call::WithdrawMachine(p) => out(machines::withdraw(hub, p).await),
        Call::SetMachineCap(p) => out(daemon::set_cap(hub, p).await),
        Call::GetRoom(p) => out(Ok(daemon::room(hub, p))),
        Call::RescanHarnesses(p) => out(daemon::rescan(hub, p).await),
        Call::ReleaseWindow(p) => out(daemon::release_window(hub, p).await),
        Call::ConnectHarness(p) => out(harnesses::connect(hub, p).await),
        Call::DisconnectHarness(p) => out(harnesses::disconnect(hub, p).await),
        Call::AddCredential(p) => out(credentials::add(hub, p).await),
        Call::ReplaceCredential(p) => out(credentials::replace(hub, p).await),
        Call::ScopeCredential(p) => out(credentials::set_scope(hub, p).await),
        Call::RemoveCredential(p) => out(credentials::remove(hub, p).await),
        Call::ConnectDecisionModel(p) => out(decision::connect(hub, p).await),
        Call::DisconnectDecisionModel(p) => out(decision::disconnect(hub, p).await),
        Call::SetDecisionModelEnabled(p) => out(decision::set_enabled(hub, p).await),
        Call::ListIntegrations(_) => out(Ok(integrations::list(hub).await)),
        Call::ConnectHomebox(p) => out(integrations::connect_homebox(hub, p).await),
        Call::ConnectGitLab(_) => out(integrations::connect_gitlab(hub).await),
        Call::ConnectGitHub(p) => out(integrations::connect_github(hub, p).await),
        Call::DisconnectIntegration(p) => out(integrations::disconnect(hub, p).await),
        Call::ListHomeboxProjects(_) => out(integrations::homebox_projects(hub).await),
        Call::LinkHomebox(p) => out(integrations::link(hub, p).await),
        Call::UnlinkHomebox(p) => out(integrations::unlink(hub, p).await),
        Call::DeployProject(p) => out(integrations::deploy(hub, p).await),
        Call::StartPreview(p) => out(projects::start_preview(hub, p).await),
        Call::RunAfterMerge(p) => out(projects::run_after_merge(hub, p).await),
        Call::StopPreview(p) => out(projects::stop_preview(hub, p).await),
        Call::ListSkills(p) => out(shelf::skills(hub, p).await),
        Call::ReadSkill(p) => out(shelf::read_skill(hub, p).await),
        Call::WriteSkill(p) => out(shelf::write_skill(hub, p).await),
        Call::Reflect(p) => out(shelf::reflect(hub, p).await),
        Call::GetGateway(_) => out(Ok(gateway::status(hub))),
        Call::SetGateway(p) => out(gateway::set(hub, p).await),
        Call::PairGateway(p) => out(gateway::pair(hub, p)),
        Call::ListDevices(p) => out(Ok(gateway::devices(hub, p))),
        Call::RevokeDevice(p) => out(gateway::revoke(hub, p).await),
        Call::ListComputers(_) => out(Ok(computers::list(hub))),
        Call::InviteComputer(p) => out(computers::invite(hub, p)),
        Call::LinkComputer(p) => out(computers::link(hub, p).await),
        Call::UnlinkComputer(p) => out(computers::unlink(hub, p).await),
        Call::Hello(_)
        | Call::UploadImagePart(_)
        | Call::RedeemPairing(_)
        | Call::ChallengeRequest(_)
        | Call::ProveChallenge(_)
        | Call::JoinComputer(_)
        | Call::ReadComputer(_)
        | Call::DeliverMessage(_)
        | Call::LeaveComputer(_)
        | Call::Subscribe(_)
        | Call::Unsubscribe(_)
        | Call::SubscribeThread(_)
        | Call::SubscribeTerminal(_) => {
            unreachable!("the connection answers these")
        }
    }
}
