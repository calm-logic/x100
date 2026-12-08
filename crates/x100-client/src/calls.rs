use x100_core::action::Decision;
use x100_core::appearance::Appearance;
use x100_core::comment::Target;
use x100_core::credential::CredentialScope;
use x100_core::decision::DecisionProvider;
use x100_core::effort::EffortRange;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::EvidenceDraft;
use x100_core::id::{
    ActionId, AgentId, CommentId, CredentialRef, EvidenceId, FileId, ProjectId, RunId, TaskId,
};
use x100_core::money::Money;
use x100_core::project::SettingChange;
use x100_proto::{
    AddCredential, ArchiveProject, ChangeProjectSetting, ConnectDecisionModel, DecideAction,
    DeleteProject, DisconnectDecisionModel, ListSkills, LogId, LogPage, Page, PostComment, ReadLog,
    ReadSkill, Reflect, RemoveCredential, RemoveFile, RenameProject, ReplaceCredential,
    ResizeTerminal, RevertTeamChange, ScopeCredential, Secret, SetAppearance,
    SetDecisionModelEnabled, SetEffortRange, SetObjective, SetTeamLeadBudget, SkillInfo,
    SkillWritten, Skills, WriteSkill,
};

use crate::{Client, ClientError};

impl Client {
    pub async fn connect_harness(
        &self,
        provider: x100_core::harness::HarnessProvider,
        label: Option<String>,
        auth: x100_proto::ConnectAuth,
    ) -> Result<x100_core::id::HarnessId, ClientError> {
        let connected = self
            .request(x100_proto::ConnectHarness {
                provider,
                label,
                auth,
            })
            .await?;
        Ok(connected.harness)
    }

    pub async fn disconnect_harness(
        &self,
        harness: x100_core::id::HarnessId,
    ) -> Result<(), ClientError> {
        self.request(x100_proto::DisconnectHarness { harness })
            .await?;
        Ok(())
    }

    pub async fn rename_project(
        &self,
        project: ProjectId,
        name: impl Into<String>,
    ) -> Result<(), ClientError> {
        self.request(RenameProject {
            project,
            name: name.into(),
        })
        .await
        .map(drop)
    }

    pub async fn archive_project(
        &self,
        project: ProjectId,
        archived: bool,
    ) -> Result<(), ClientError> {
        self.request(ArchiveProject { project, archived })
            .await
            .map(drop)
    }

    pub async fn delete_project(
        &self,
        project: ProjectId,
        delete_remote_infra: bool,
        delete_remote_repo: bool,
    ) -> Result<(), ClientError> {
        self.request(DeleteProject {
            project,
            delete_remote_infra,
            delete_remote_repo,
        })
        .await
        .map(drop)
    }

    pub async fn set_objective(
        &self,
        project: ProjectId,
        objective: Option<x100_core::objective::Objective>,
    ) -> Result<(), ClientError> {
        self.request(SetObjective { project, objective })
            .await
            .map(drop)
    }

    pub async fn resize_terminal(
        &self,
        project: ProjectId,
        run: RunId,
        cols: u16,
        rows: u16,
    ) -> Result<(), ClientError> {
        self.request(ResizeTerminal {
            project,
            run,
            cols,
            rows,
        })
        .await
        .map(drop)
    }

    pub async fn read_events(
        &self,
        project: ProjectId,
        page: Page,
    ) -> Result<Vec<Envelope<ProjectEvent>>, ClientError> {
        match self
            .request(ReadLog {
                log: LogId::Project(project),
                page,
            })
            .await?
        {
            LogPage::Project { events } => Ok(events),
            LogPage::Daemon { .. } => Err(ClientError::Protocol(
                "a project's log came back as the daemon's".into(),
            )),
        }
    }

    pub async fn read_events_before(
        &self,
        project: ProjectId,
        before: Option<Seq>,
        limit: u32,
    ) -> Result<Vec<Envelope<ProjectEvent>>, ClientError> {
        self.read_events(project, Page::NewestFirst { before, limit })
            .await
    }

    pub async fn read_recent_events(
        &self,
        project: ProjectId,
        cap: usize,
    ) -> Result<(Vec<Envelope<ProjectEvent>>, bool), ClientError> {
        const PAGE: usize = 500;
        let mut events: Vec<Envelope<ProjectEvent>> = Vec::new();
        let mut before = None;
        loop {
            let want = PAGE.min(cap - events.len());
            let page = self
                .read_events_before(project, before, want as u32)
                .await?;
            let full = page.len() == want;
            before = page.last().map(|e| e.seq);
            events.extend(page);
            if !full {
                return Ok((events, false));
            }
            if events.len() >= cap {
                let older = match before {
                    Some(b) => !self
                        .read_events_before(project, Some(b), 1)
                        .await?
                        .is_empty(),
                    None => false,
                };
                return Ok((events, older));
            }
        }
    }

    pub async fn read_events_after(
        &self,
        project: ProjectId,
        after: Option<Seq>,
        limit: u32,
    ) -> Result<Vec<Envelope<ProjectEvent>>, ClientError> {
        self.read_events(project, Page::OldestFirst { after, limit })
            .await
    }

    pub async fn machine_room(&self) -> Result<x100_proto::MachineRoom, ClientError> {
        self.request(x100_proto::GetRoom {}).await
    }

    pub async fn comment(
        &self,
        project: ProjectId,
        on: Target,
        body: impl Into<String>,
        in_reply_to: Option<CommentId>,
    ) -> Result<CommentId, ClientError> {
        self.comment_with_evidence(project, on, body, in_reply_to, Vec::new())
            .await
            .map(|(id, _)| id)
    }

    pub async fn comment_with_evidence(
        &self,
        project: ProjectId,
        on: Target,
        body: impl Into<String>,
        in_reply_to: Option<CommentId>,
        evidence: Vec<EvidenceDraft>,
    ) -> Result<(CommentId, Vec<EvidenceId>), ClientError> {
        let posted = self
            .request(PostComment {
                project,
                on,
                body: body.into(),
                in_reply_to,
                at: None,
                evidence,
            })
            .await?;
        Ok((posted.comment, posted.evidence))
    }

    pub async fn comment_on_line(
        &self,
        project: ProjectId,
        task: TaskId,
        at: x100_core::comment::LineRef,
        body: impl Into<String>,
    ) -> Result<CommentId, ClientError> {
        let posted = self
            .request(PostComment {
                project,
                on: Target::Task(task),
                body: body.into(),
                in_reply_to: None,
                at: Some(at),
                evidence: Vec::new(),
            })
            .await?;
        Ok(posted.comment)
    }

    pub async fn merge_diff(
        &self,
        project: ProjectId,
        task: TaskId,
        page: usize,
    ) -> Result<x100_core::review::MergeDiff, ClientError> {
        self.request(x100_proto::ReadMergeDiff {
            project,
            task,
            page,
        })
        .await
    }

    pub async fn send_back(
        &self,
        project: ProjectId,
        task: TaskId,
        note: impl Into<String>,
    ) -> Result<(), ClientError> {
        self.request(x100_proto::SendBackMerge {
            project,
            task,
            note: note.into(),
        })
        .await?;
        Ok(())
    }

    pub async fn review_report(
        &self,
        project: ProjectId,
        task: TaskId,
        verdict: x100_proto::ReportVerdict,
    ) -> Result<(), ClientError> {
        self.request(x100_proto::ReviewReport {
            project,
            task,
            verdict,
        })
        .await?;
        Ok(())
    }

    pub async fn set_task_size(
        &self,
        project: ProjectId,
        task: TaskId,
        size: x100_core::size::Size,
        why: impl Into<String>,
    ) -> Result<(), ClientError> {
        self.request(x100_proto::ChangeTaskSize {
            project,
            task,
            size,
            why: why.into(),
        })
        .await?;
        Ok(())
    }

    pub async fn task_series(
        &self,
        project: ProjectId,
        range: x100_core::task_history::Range,
        filter: x100_core::task_search::TaskFilter,
    ) -> Result<x100_core::task_history::Series, ClientError> {
        self.request(x100_proto::ReadTaskSeries {
            project,
            range,
            bucket_ms: None,
            filter,
        })
        .await
    }

    pub async fn task_times(
        &self,
        project: ProjectId,
    ) -> Result<x100_proto::TaskTimesList, ClientError> {
        self.request(x100_proto::ReadTaskTimes { project }).await
    }

    pub async fn check_again(&self, project: ProjectId, task: TaskId) -> Result<(), ClientError> {
        self.request(x100_proto::CheckAgain { project, task })
            .await?;
        Ok(())
    }

    pub async fn remove_file(&self, project: ProjectId, file: FileId) -> Result<(), ClientError> {
        self.request(RemoveFile { project, file }).await?;
        Ok(())
    }

    pub async fn change_setting(
        &self,
        project: ProjectId,
        change: SettingChange,
    ) -> Result<(), ClientError> {
        self.request(ChangeProjectSetting { project, change })
            .await?;
        Ok(())
    }

    pub async fn revoke_access(
        &self,
        project: ProjectId,
        path: std::path::PathBuf,
    ) -> Result<(), ClientError> {
        self.request(x100_proto::RevokeAccess { project, path })
            .await?;
        Ok(())
    }

    pub async fn set_team_lead_budget(
        &self,
        project: ProjectId,
        team_lead: AgentId,
        budget: Money,
    ) -> Result<(), ClientError> {
        self.request(SetTeamLeadBudget {
            project,
            team_lead,
            budget,
        })
        .await?;
        Ok(())
    }

    pub async fn set_effort_range(
        &self,
        project: ProjectId,
        agent: AgentId,
        range: EffortRange,
    ) -> Result<(), ClientError> {
        self.request(SetEffortRange {
            project,
            agent,
            range,
        })
        .await?;
        Ok(())
    }

    pub async fn set_appearance(
        &self,
        project: ProjectId,
        agent: AgentId,
        appearance: Appearance,
    ) -> Result<(), ClientError> {
        self.request(SetAppearance {
            project,
            agent,
            appearance,
        })
        .await?;
        Ok(())
    }

    pub async fn revert_team_change(
        &self,
        project: ProjectId,
        change: x100_core::event::Seq,
    ) -> Result<(), ClientError> {
        self.request(RevertTeamChange { project, change }).await?;
        Ok(())
    }

    pub async fn decide_action(
        &self,
        project: ProjectId,
        action: ActionId,
        decision: Decision,
    ) -> Result<(), ClientError> {
        self.request(DecideAction {
            project,
            action,
            decision,
        })
        .await?;
        Ok(())
    }

    pub async fn add_credential(
        &self,
        name: impl Into<String>,
        value: impl Into<String>,
        scope: CredentialScope,
        vault: x100_core::credential::VaultScope,
    ) -> Result<CredentialRef, ClientError> {
        let added = self
            .request(AddCredential {
                name: name.into(),
                value: Secret::new(value),
                scope,
                vault,
            })
            .await?;
        Ok(added.credential)
    }

    pub async fn replace_credential(
        &self,
        credential: CredentialRef,
        value: impl Into<String>,
    ) -> Result<(), ClientError> {
        self.request(ReplaceCredential {
            credential,
            value: Secret::new(value),
        })
        .await?;
        Ok(())
    }

    pub async fn scope_credential(
        &self,
        credential: CredentialRef,
        scope: CredentialScope,
    ) -> Result<(), ClientError> {
        self.request(ScopeCredential { credential, scope }).await?;
        Ok(())
    }

    pub async fn remove_credential(&self, credential: CredentialRef) -> Result<(), ClientError> {
        self.request(RemoveCredential { credential }).await?;
        Ok(())
    }

    pub async fn connect_decision_model(
        &self,
        provider: DecisionProvider,
        key: impl Into<String>,
    ) -> Result<CredentialRef, ClientError> {
        let connected = self
            .request(ConnectDecisionModel {
                provider,
                key: Secret::new(key),
            })
            .await?;
        Ok(connected.credential)
    }

    pub async fn disconnect_decision_model(&self) -> Result<(), ClientError> {
        self.request(DisconnectDecisionModel { provider: None })
            .await?;
        Ok(())
    }

    pub async fn disconnect_decision_provider(
        &self,
        provider: DecisionProvider,
    ) -> Result<(), ClientError> {
        self.request(DisconnectDecisionModel {
            provider: Some(provider),
        })
        .await?;
        Ok(())
    }

    pub async fn set_decision_model_enabled(
        &self,
        provider: DecisionProvider,
        enabled: bool,
    ) -> Result<(), ClientError> {
        self.request(SetDecisionModelEnabled { provider, enabled })
            .await?;
        Ok(())
    }

    pub async fn list_skills(
        &self,
        project: Option<ProjectId>,
        scope: Option<x100_core::skill::SkillScope>,
    ) -> Result<Skills, ClientError> {
        self.request(ListSkills { project, scope }).await
    }

    pub async fn read_skill(
        &self,
        project: Option<ProjectId>,
        scope: Option<x100_core::skill::SkillScope>,
        name: x100_core::skill::SkillName,
    ) -> Result<SkillInfo, ClientError> {
        self.request(ReadSkill {
            project,
            scope,
            name,
        })
        .await
    }

    pub async fn write_skill(
        &self,
        project: Option<ProjectId>,
        scope: x100_core::skill::SkillScope,
        name: x100_core::skill::SkillName,
        text: String,
        base_revision: Option<x100_core::git::CommitId>,
    ) -> Result<SkillWritten, ClientError> {
        self.request(WriteSkill {
            project,
            scope,
            name,
            text,
            base_revision,
        })
        .await
    }

    pub async fn reflect(&self, project: ProjectId) -> Result<TaskId, ClientError> {
        Ok(self.request(Reflect { project }).await?.task)
    }
}
