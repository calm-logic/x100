use std::path::Path;

use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::codebase::{Branch, BranchStatus, Codebase, CommitRecord};
use crate::comment::{Said, ThreadEntry};
use crate::environment::{Environment, EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use crate::evidence::{EvidenceItem, EvidenceKind};
use crate::file::FileRef;
use crate::fold::records::EvidenceEntry;
use crate::fold::{Corrupt, Fail, Record, unknown};
use crate::git::CommitId;
use crate::id::{BranchId, CodebaseId, EnvironmentId, EvidenceId, RunId, TaskId};
use crate::integration::HomeboxLink;

impl ProjectState {
    pub(super) fn codebase_added(&mut self, c: &Codebase, ch: &mut Ch) -> Result<(), Fail> {
        if self.codebases.contains_key(&c.id) {
            return Err((Some(Record::Codebase(c.id)), Corrupt::Duplicate));
        }
        self.codebases.insert(c.id, c.clone());
        ch.part(ProjectPart::Settings)
            .part(ProjectPart::Files)
            .record(Record::Codebase(c.id));
        Ok(())
    }

    pub(super) fn codebase_removed(&mut self, id: CodebaseId, ch: &mut Ch) -> Result<(), Fail> {
        self.codebases
            .remove(&id)
            .ok_or(unknown(Record::Codebase(id)))?;
        ch.part(ProjectPart::Settings)
            .part(ProjectPart::Files)
            .record(Record::Codebase(id));
        Ok(())
    }

    pub(super) fn sync_primary_codebase(&mut self, dir: &Path) {
        let id = CodebaseId::primary();
        let name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("primary")
            .to_owned();
        let repo = self.project.as_ref().and_then(|p| p.repository.clone());
        self.codebases.entry(id).or_insert_with(|| Codebase {
            id,
            name,
            path: dir.to_path_buf(),
            default_branch: "main".to_owned(),
            repository: repo,
        });
    }

    pub(super) fn branch_created(&mut self, b: &Branch, ch: &mut Ch) -> Result<(), Fail> {
        if self.branches.contains_key(&b.id) {
            return Err((Some(Record::Branch(b.id)), Corrupt::Duplicate));
        }
        self.branches.insert(b.id, b.clone());
        ch.part(ProjectPart::Tasks).record(Record::Branch(b.id));
        Ok(())
    }

    pub(super) fn branch_updated(
        &mut self,
        branch: BranchId,
        head: &CommitId,
        status: Option<BranchStatus>,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let rec = self
            .branches
            .get_mut(&branch)
            .ok_or(unknown(Record::Branch(branch)))?;
        rec.head = head.clone();
        if let Some(st) = status {
            rec.status = st;
        }
        ch.part(ProjectPart::Tasks).record(Record::Branch(branch));
        Ok(())
    }

    pub(super) fn commit_recorded(&mut self, c: &CommitRecord, ch: &mut Ch) -> Result<(), Fail> {
        self.commits.push(c.clone());
        if let Some(bid) = c.branch
            && let Some(b) = self.branches.get_mut(&bid)
        {
            b.head = c.hash.clone();
            ch.record(Record::Branch(bid));
        }
        ch.part(ProjectPart::Tasks);
        Ok(())
    }

    pub(super) fn environment_added(
        &mut self,
        s: Stamp,
        env: &Environment,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if self.environments.contains_key(&env.id) {
            return Err((Some(Record::Environment(env.id)), Corrupt::Duplicate));
        }
        self.may_set_machine_environment(s, env)?;
        let mut env = env.clone();
        if let Some(http) = &mut env.http {
            if s.by != crate::party::Actor::Builder {
                return Err((
                    Some(Record::Environment(env.id)),
                    Corrupt::EnvironmentHttpAuthority(
                        "only the builder configures environment HTTP",
                    ),
                ));
            }
            http.revision = s.seq;
        }
        let id = env.id;
        self.environments.insert(id, env);
        ch.part(ProjectPart::Settings)
            .part(ProjectPart::Preview)
            .record(Record::Environment(id));
        Ok(())
    }

    fn may_set_machine_environment(&self, s: Stamp, env: &Environment) -> Result<(), Fail> {
        let record = Some(Record::Environment(env.id));
        let was = self.environment(env.id).and_then(Environment::machine);
        if env.machine().is_none() && was.is_none() {
            return Ok(());
        }
        if s.by != crate::party::Actor::Builder {
            return Err((record, Corrupt::MachineGrant));
        }
        if env.http.is_some() || self.environment(env.id).is_some_and(|e| e.http.is_some()) {
            return Err((record, Corrupt::NoRemoteHttp));
        }
        if !crate::machine::is_machine_name(&env.name) {
            return Err((record, Corrupt::MachineName(env.name.clone())));
        }
        let taken = |other: &&Environment| {
            other.id != env.id
                && other.machine().is_some()
                && other.name.eq_ignore_ascii_case(&env.name)
        };
        match self.environments.values().find(taken) {
            Some(other) => Err((record, Corrupt::EnvironmentNameTaken(other.name.clone()))),
            None => Ok(()),
        }
    }

    pub(super) fn environment_updated(
        &mut self,
        s: Stamp,
        env: &Environment,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        self.may_set_machine_environment(s, env)?;
        let mut next = env.clone();
        next.http = self.environment(env.id).and_then(|old| old.http.clone());
        self.environments.insert(env.id, next);
        ch.part(ProjectPart::Settings)
            .part(ProjectPart::Preview)
            .record(Record::Environment(env.id));
        Ok(())
    }

    pub(super) fn configure_http(
        &mut self,
        s: Stamp,
        id: EnvironmentId,
        capability: Option<&crate::environment::http::HttpCapability>,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if s.by != crate::party::Actor::Builder {
            return Err((
                Some(Record::Environment(id)),
                Corrupt::EnvironmentHttpAuthority("only the builder configures environment HTTP"),
            ));
        }
        let env = self
            .environments
            .get_mut(&id)
            .ok_or(unknown(Record::Environment(id)))?;
        if env.machine().is_some() {
            return Err((Some(Record::Environment(id)), Corrupt::NoRemoteHttp));
        }
        env.http = capability.map(|config| crate::environment::http::ConfiguredHttp {
            revision: s.seq,
            config: config.clone(),
        });
        ch.part(ProjectPart::Settings)
            .record(Record::Environment(id));
        Ok(())
    }

    pub(super) fn reconcile_http(
        &mut self,
        s: Stamp,
        operation: crate::id::ActionId,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if s.by != crate::party::Actor::Builder {
            return Err((
                Some(Record::Action(operation)),
                Corrupt::EnvironmentHttpAuthority("only the builder reconciles environment HTTP"),
            ));
        }
        let ev = self
            .http_evidence(operation)
            .ok_or(unknown(Record::Action(operation)))?;
        if ev.status != crate::environment::http::HttpStatus::Unknown {
            return Err(unknown(Record::Action(operation)));
        }
        self.reconciled_http.insert(operation);
        ch.part(ProjectPart::Tasks)
            .record(Record::Action(operation));
        Ok(())
    }

    pub fn http_evidence(
        &self,
        operation: crate::id::ActionId,
    ) -> Option<&crate::environment::http::HttpEvidence> {
        match &self
            .evidence(crate::environment::http::HttpEvidence::id(operation))?
            .item
            .kind
        {
            EvidenceKind::EnvironmentHttp(evidence) => Some(evidence),
            _ => None,
        }
    }

    pub fn http_reconciled(&self, operation: crate::id::ActionId) -> bool {
        self.reconciled_http.contains(&operation)
    }

    pub fn task_allows_environment_http(&self, actor: crate::id::AgentId, task: TaskId) -> bool {
        !self.is_paused()
            && self.stop_covering(task).is_none()
            && self.stop_holding(actor).is_none()
            && self.works_on(actor, task)
    }

    pub fn works_on(&self, actor: crate::id::AgentId, task: TaskId) -> bool {
        self.task(task).is_some_and(
            |t| matches!(&t.state, crate::task::TaskState::InProgress(a) if a.assignee == actor),
        )
    }

    pub fn check_environment_http(
        &self,
        op: &crate::environment::http::HttpOperation,
        now: crate::time::Timestamp,
    ) -> Result<(), &'static str> {
        if now >= op.expires {
            return Err("the environment operation expired");
        }
        let held = self.lease(op.lease).ok_or("the operation's lease ended")?;
        if self.live_lease_of(op.lease.run) != Some(op.lease)
            || held.run.agent != op.actor
            || held.grant.machine != op.executor
            || held.task != Some(op.task)
            || !self.acting_leases(op.actor).contains(&op.lease)
            || !self.task_allows_environment_http(op.actor, op.task)
        {
            return Err("the operation's task or lease ended");
        }
        let env = self
            .environment(op.environment)
            .ok_or("the environment was removed")?;
        if !env.http_available_on(op.executor)
            || env
                .http
                .as_ref()
                .is_none_or(|http| Some(http.revision) != op.revision)
            || Some(env.purpose) != op.purpose
        {
            return Err("the environment capability changed");
        }
        Ok(())
    }

    pub(super) fn environment_removed(
        &mut self,
        s: Stamp,
        id: EnvironmentId,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let granted = self
            .environment(id)
            .and_then(Environment::machine)
            .is_some();
        if granted && s.by != crate::party::Actor::Builder {
            return Err((Some(Record::Environment(id)), Corrupt::MachineGrant));
        }
        self.environments
            .remove(&id)
            .ok_or(unknown(Record::Environment(id)))?;
        ch.part(ProjectPart::Settings)
            .part(ProjectPart::Preview)
            .record(Record::Environment(id));
        Ok(())
    }

    pub(super) fn ensure_local_environment(&mut self) {
        let id = EnvironmentId::local();
        self.environments.entry(id).or_insert_with(|| Environment {
            id,
            name: "Local".to_owned(),
            kind: EnvironmentKind::Local {
                machine: None,
                workdir: None,
            },
            purpose: EnvironmentPurpose::Compute,
            url: None,
            status: EnvironmentStatus::Active,
            http: None,
        });
    }

    pub(super) fn sync_local_preview(&mut self, url: &str) {
        self.ensure_local_environment();
        if let Some(env) = self.environments.get_mut(&EnvironmentId::local()) {
            env.url = Some(url.to_owned());
        }
    }

    pub(super) fn sync_homebox_environment(&mut self, link: Option<&HomeboxLink>) {
        if let Some(l) = link {
            let id = EnvironmentId::homebox(&l.project_id, &l.environment);
            let purpose = match l.environment.to_ascii_lowercase().as_str() {
                "prod" | "production" => EnvironmentPurpose::Production,
                "staging" | "stage" => EnvironmentPurpose::Staging,
                "preview" => EnvironmentPurpose::Preview,
                _ => EnvironmentPurpose::Development,
            };
            let existing = self.environments.get(&id);
            let url = existing.and_then(|e| e.url.clone());
            let status = existing
                .map(|e| e.status.clone())
                .unwrap_or(EnvironmentStatus::Active);
            self.environments.insert(
                id,
                Environment {
                    id,
                    name: format!("Homebox ({})", l.environment),
                    kind: EnvironmentKind::Homebox {
                        instance: l.instance.clone(),
                        project_id: l.project_id.clone(),
                        project_name: l.project_name.clone(),
                        environment: l.environment.clone(),
                    },
                    purpose,
                    url,
                    status,
                    http: existing.and_then(|e| e.http.clone()),
                },
            );
        }
    }

    pub(super) fn evidence_item_recorded(
        &mut self,
        s: Stamp,
        item: &EvidenceItem,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if let EvidenceKind::EnvironmentHttp(evidence) = &item.kind {
            let id = evidence.operation_id;
            if s.by != crate::party::Actor::Daemon || item.id != crate::environment::http::HttpEvidence::id(id)
                || !self.action(id).is_some_and(|record| matches!(&record.action.request,
                    crate::action::Request::EnvironmentHttp(op) if op.task == item.task && op.environment == item.captured_on))
            {
                return Err(unknown(Record::Evidence(item.id)));
            }
        }
        if self.evidences.contains_key(&item.id) {
            return Err((Some(Record::Evidence(item.id)), Corrupt::Duplicate));
        }
        self.evidences.insert(
            item.id,
            EvidenceEntry {
                item: item.clone(),
                at: s.at,
            },
        );
        if let Some(rec) = self.tasks.get_mut(&item.task) {
            if item.comment.is_none() {
                rec.thread.push(ThreadEntry {
                    seq: s.seq,
                    at: s.at,
                    said: Said::EvidenceItem {
                        evidence: item.id,
                        by: item.by,
                    },
                });
            }
            ch.part(ProjectPart::Tasks).record(Record::Task(item.task));
        }
        ch.part(ProjectPart::Files)
            .record(Record::Evidence(item.id));
        Ok(())
    }

    pub(super) fn evidence_item_removed(
        &mut self,
        evidence: EvidenceId,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if self
            .evidence(evidence)
            .is_some_and(|entry| matches!(entry.item.kind, EvidenceKind::EnvironmentHttp(_)))
        {
            return Err(unknown(Record::Evidence(evidence)));
        }
        let removed = self
            .evidences
            .remove(&evidence)
            .ok_or(unknown(Record::Evidence(evidence)))?;
        if let Some(rec) = self.tasks.get_mut(&removed.item.task) {
            rec.thread.retain(
                |e| !matches!(e.said, Said::EvidenceItem { evidence: id, .. } if id == evidence),
            );
            ch.part(ProjectPart::Tasks)
                .record(Record::Task(removed.item.task));
        }
        ch.part(ProjectPart::Files)
            .record(Record::Evidence(evidence));
        Ok(())
    }

    pub(super) fn sync_legacy_file_evidence(&mut self, s: Stamp, f: &FileRef) {
        if let Some(ev) = &f.evidence {
            let id = EvidenceId::from_file(f.id);
            self.evidences.entry(id).or_insert_with(|| EvidenceEntry {
                item: EvidenceItem {
                    id,
                    task: ev.task,
                    comment: None,
                    captured_on: EnvironmentId::local(),
                    by: f.added_by,
                    kind: EvidenceKind::BrowserRecording {
                        of: ev.of.clone(),
                        steps: ev.steps.clone(),
                    },
                    file: Some(f.id),
                    summary: format!("Recording {} of {}", f.name, ev.of),
                },
                at: s.at,
            });
        }
    }

    pub fn codebases(&self) -> impl Iterator<Item = &Codebase> {
        self.codebases.values()
    }

    pub fn codebase(&self, id: CodebaseId) -> Option<&Codebase> {
        self.codebases.get(&id)
    }

    pub fn branches(&self) -> impl Iterator<Item = &Branch> {
        self.branches.values()
    }

    pub fn branch(&self, id: BranchId) -> Option<&Branch> {
        self.branches.get(&id)
    }

    pub fn runs_branches(&self, run: RunId) -> impl Iterator<Item = &Branch> {
        self.branches.values().filter(move |b| b.run == run)
    }

    pub fn task_branches(&self, task: TaskId) -> impl Iterator<Item = &Branch> {
        self.branches.values().filter(move |b| b.task == Some(task))
    }

    pub fn commits(&self) -> &[CommitRecord] {
        &self.commits
    }

    pub fn environments(&self) -> impl Iterator<Item = &Environment> {
        self.environments.values()
    }

    pub fn environment(&self, id: EnvironmentId) -> Option<&Environment> {
        self.environments.get(&id)
    }

    pub fn evidences(&self) -> impl Iterator<Item = &EvidenceEntry> {
        self.evidences.values()
    }

    pub fn evidence(&self, id: EvidenceId) -> Option<&EvidenceEntry> {
        self.evidences.get(&id)
    }

    pub fn task_evidences(&self, task: TaskId) -> impl Iterator<Item = &EvidenceEntry> {
        self.evidences.values().filter(move |e| e.item.task == task)
    }
}
