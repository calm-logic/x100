//! The typed calls the interfaces' tabs make beyond the connection itself. Each is one request with
//! the protocol's own params; none holds state or logic.

use x100_core::action::Decision;
use x100_core::appearance::Appearance;
use x100_core::comment::Target;
use x100_core::credential::CredentialScope;
use x100_core::decision::DecisionProvider;
use x100_core::effort::EffortRange;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::EvidenceDraft;
use x100_core::id::{
    ActionId, AgentId, CommentId, CredentialRef, DriverId, EvidenceId, FileId, ProjectId, TaskId,
};
use x100_core::money::Money;
use x100_core::project::SettingChange;
use x100_proto::{
    AddCredential, ArchiveProject, ChangeProjectSetting, ConnectDecisionModel, DecideAction,
    DeleteProject, DisconnectDecisionModel, ListMemories, ListSkills, ListTrials, LogId, LogPage,
    Memories, Page, PostComment, ReadLog, Reflect, RemoveCredential, RemoveFile, RenameProject,
    ReplaceCredential, ResizeTerminal, RevertTeamChange, ScopeCredential, Secret, SetAppearance,
    SetDecisionModelEnabled, SetEffortRange, SetLeadBudget, SetObjective, SkillWritten, Skills,
    Trials, WriteSkill,
};

use crate::{Client, ClientError};

impl Client {
    /// Connects a provider account (Claude Code, Codex or Antigravity) with a local login
    /// directory or API key.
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

    /// Disconnects a builder-connected harness account and removes its vault key if it used one.
    pub async fn disconnect_harness(
        &self,
        harness: x100_core::id::HarnessId,
    ) -> Result<(), ClientError> {
        self.request(x100_proto::DisconnectHarness { harness })
            .await?;
        Ok(())
    }

    /// Renames a project its CEO has set up.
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

    /// Archives or unarchives a project in the sidebar.
    pub async fn archive_project(
        &self,
        project: ProjectId,
        archived: bool,
    ) -> Result<(), ClientError> {
        self.request(ArchiveProject { project, archived })
            .await
            .map(drop)
    }

    /// Permanently deletes a project and its local x100 data. Remote infrastructure and the remote
    /// GitHub repository are preserved unless explicitly requested.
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

    /// Sets the project's objective, changes it, or clears it with `None`.
    pub async fn set_objective(
        &self,
        project: ProjectId,
        objective: Option<x100_core::objective::Objective>,
    ) -> Result<(), ClientError> {
        self.request(SetObjective { project, objective })
            .await
            .map(drop)
    }

    /// Tells a live terminal driver how many cells the viewer's pane holds, so its program redraws
    /// at that size.
    pub async fn resize_terminal(
        &self,
        project: ProjectId,
        driver: DriverId,
        cols: u16,
        rows: u16,
    ) -> Result<(), ClientError> {
        self.request(ResizeTerminal {
            project,
            driver,
            cols,
            rows,
        })
        .await
        .map(drop)
    }

    /// A page of a project's log, in the order `page` asks for.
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

    /// Up to `limit` events below `before`, newest first: the Log tab's pages.
    pub async fn read_events_before(
        &self,
        project: ProjectId,
        before: Option<Seq>,
        limit: u32,
    ) -> Result<Vec<Envelope<ProjectEvent>>, ClientError> {
        self.read_events(project, Page::NewestFirst { before, limit })
            .await
    }

    /// The newest events of a project's log, up to `cap`, newest first, and whether older ones
    /// were left unread. Read in pages, so a long log costs `cap` events and no more.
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
                // A full last page may still be the log's first.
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

    /// Up to `limit` events above `after`, oldest first: what a log follows with.
    pub async fn read_events_after(
        &self,
        project: ProjectId,
        after: Option<Seq>,
        limit: u32,
    ) -> Result<Vec<Envelope<ProjectEvent>>, ClientError> {
        self.read_events(project, Page::OldestFirst { after, limit })
            .await
    }

    /// The machine's free memory and disk now, and its live drivers.
    pub async fn machine_room(&self) -> Result<x100_proto::MachineRoom, ClientError> {
        self.request(x100_proto::GetRoom {}).await
    }

    /// Comments on a spec item, a task or a file (evidence files share their task's thread), or
    /// answers a comment in its thread. Its owner is woken.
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

    /// Comments on a task with one or more evidence items created and linked atomically.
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

    /// Comments on a line of a task's merge, as its diff showed it. The agent that wrote the line
    /// is woken.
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

    /// One page of a task's merge made ready, from 0.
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

    /// Sends a task's merge back with a note; the comments on its lines go with it.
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

    /// Approves or cancels a report that waits on the builder's review.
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

    /// Sets or changes a task's size, with the reason its timeline shows.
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

    /// Tasks over time for the chart: `range` back from now, buckets following the range, the
    /// tasks `filter` passes.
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

    /// When each task was opened, started, reported and finished, for the timeline, and the
    /// daemon's time.
    pub async fn task_times(
        &self,
        project: ProjectId,
    ) -> Result<x100_proto::TaskTimesList, ClientError> {
        self.request(x100_proto::ReadTaskTimes { project }).await
    }

    /// Runs a check that could not run once more.
    pub async fn check_again(&self, project: ProjectId, task: TaskId) -> Result<(), ClientError> {
        self.request(x100_proto::CheckAgain { project, task })
            .await?;
        Ok(())
    }

    pub async fn remove_file(&self, project: ProjectId, file: FileId) -> Result<(), ClientError> {
        self.request(RemoveFile { project, file }).await?;
        Ok(())
    }

    /// Changes Ask me about, the total budget, the lab's share, or a harness and model allowed.
    pub async fn change_setting(
        &self,
        project: ProjectId,
        change: SettingChange,
    ) -> Result<(), ClientError> {
        self.request(ChangeProjectSetting { project, change })
            .await?;
        Ok(())
    }

    /// Takes back a path given to the project's agents.
    pub async fn revoke_access(
        &self,
        project: ProjectId,
        path: std::path::PathBuf,
    ) -> Result<(), ClientError> {
        self.request(x100_proto::RevokeAccess { project, path })
            .await?;
        Ok(())
    }

    pub async fn set_lead_budget(
        &self,
        project: ProjectId,
        lead: AgentId,
        budget: Money,
    ) -> Result<(), ClientError> {
        self.request(SetLeadBudget {
            project,
            lead,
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

    /// Changes how an agent looks.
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

    /// Reverts the change to the team made at event `change`.
    pub async fn revert_team_change(
        &self,
        project: ProjectId,
        change: x100_core::event::Seq,
    ) -> Result<(), ClientError> {
        self.request(RevertTeamChange { project, change }).await?;
        Ok(())
    }

    /// Approves or denies a held action.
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

    /// Adds a credential. The value goes to the daemon's vault and is not held here.
    pub async fn add_credential(
        &self,
        name: impl Into<String>,
        value: impl Into<String>,
        scope: CredentialScope,
    ) -> Result<CredentialRef, ClientError> {
        self.add_credential_in_vault(name, value, scope, None).await
    }

    /// Adds a credential scoped explicitly to the global vault or a specific project vault.
    pub async fn add_credential_in_vault(
        &self,
        name: impl Into<String>,
        value: impl Into<String>,
        scope: CredentialScope,
        vault: Option<x100_core::credential::VaultScope>,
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

    /// Connects a decision model to classify. The key goes to the daemon's vault and is not held
    /// here.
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

    pub async fn list_memories(
        &self,
        project: ProjectId,
        agent: AgentId,
    ) -> Result<Memories, ClientError> {
        self.request(ListMemories { project, agent }).await
    }

    /// The skills of one scope, or all of them for `None`.
    pub async fn list_skills(
        &self,
        project: ProjectId,
        scope: Option<x100_core::memory::SkillScope>,
    ) -> Result<Skills, ClientError> {
        self.request(ListSkills { project, scope }).await
    }

    /// Writes a skill, new or changed, to the main branch as the builder.
    pub async fn write_skill(
        &self,
        project: ProjectId,
        skill: x100_core::memory::SkillRef,
        text: String,
    ) -> Result<SkillWritten, ClientError> {
        self.request(WriteSkill {
            project,
            skill,
            text,
        })
        .await
    }

    pub async fn list_trials(&self, project: ProjectId) -> Result<Trials, ClientError> {
        self.request(ListTrials { project }).await
    }

    /// Reflect now: the CEO is given a reflection task, which is returned.
    pub async fn reflect(&self, project: ProjectId) -> Result<TaskId, ClientError> {
        Ok(self.request(Reflect { project }).await?.task)
    }

    /// Turns the project's "trial before commit" setting on or off.
    pub async fn set_trial_before_commit(
        &self,
        project: ProjectId,
        on: bool,
    ) -> Result<(), ClientError> {
        self.change_setting(project, SettingChange::TrialBeforeCommit(on))
            .await
    }
}
