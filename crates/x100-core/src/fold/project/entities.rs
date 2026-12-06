//! Fold handlers and queries for first-class entities: specification documents and
//! specifications, codebases, per-task branches and commits, environments (local and Homebox),
//! and first-class evidence items.

use std::path::Path;

use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::codebase::{Branch, BranchStatus, Codebase, CommitRecord};
use crate::comment::{Said, ThreadEntry};
use crate::environment::{Environment, EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use crate::evidence::{EvidenceItem, EvidenceKind};
use crate::file::FileRef;
use crate::fold::records::{EvidenceEntry, SpecDocRecord, SpecItemRecord};
use crate::fold::{Corrupt, Fail, Record, unknown};
use crate::git::CommitId;
use crate::id::{BranchId, CodebaseId, EnvironmentId, EvidenceId, SpecDocId, SpecId, TaskId};
use crate::integration::HomeboxLink;
use crate::spec::{SpecDocument, SpecKind, SpecRevision, Specification};

impl ProjectState {
    // --- SpecDocument & Specification ---

    pub(super) fn spec_document_written(
        &mut self,
        s: Stamp,
        doc: &SpecDocument,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if let Some(author) = doc.author {
            self.agent_mut(author)?;
        } else if s.by != crate::party::Actor::Builder {
            return Err((
                Some(Record::SpecDoc(doc.id)),
                crate::fold::Corrupt::InvalidBuilderEdit(
                    "only the builder writes a builder document".into(),
                ),
            ));
        }
        self.spec_docs.insert(
            doc.id,
            SpecDocRecord {
                doc: doc.clone(),
                at: s.at,
            },
        );
        ch.part(ProjectPart::Specs).record(Record::SpecDoc(doc.id));
        Ok(())
    }

    pub(super) fn spec_document_removed(
        &mut self,
        doc: SpecDocId,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        self.spec_docs
            .remove(&doc)
            .ok_or(unknown(Record::SpecDoc(doc)))?;
        self.spec_items.retain(|_, r| r.spec.doc != doc);
        ch.part(ProjectPart::Specs).record(Record::SpecDoc(doc));
        Ok(())
    }

    pub(super) fn specification_written(
        &mut self,
        s: Stamp,
        spec: &Specification,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if let Some(author) = spec.author {
            self.agent_mut(author)?;
        } else if s.by != crate::party::Actor::Builder {
            return Err((
                Some(Record::SpecEntity(spec.id)),
                crate::fold::Corrupt::InvalidBuilderEdit(
                    "only the builder writes a builder revision".into(),
                ),
            ));
        }
        if !self.spec_docs.contains_key(&spec.doc) {
            return Err(unknown(Record::SpecDoc(spec.doc)));
        }
        let thread = self
            .spec_items
            .get(&spec.id)
            .map(|r| r.thread.clone())
            .unwrap_or_default();
        self.removed_specs.retain(|id, (doc, code)| {
            *id != spec.id && !(*doc == spec.doc && code.is_some() && *code == spec.code)
        });
        self.spec_items.insert(
            spec.id,
            SpecItemRecord {
                spec: spec.clone(),
                at: s.at,
                body_curated: true,
                thread,
            },
        );
        ch.part(ProjectPart::Specs)
            .record(Record::SpecDoc(spec.doc))
            .record(Record::SpecEntity(spec.id));
        Ok(())
    }

    pub(super) fn specification_removed(&mut self, spec: SpecId, ch: &mut Ch) -> Result<(), Fail> {
        let removed = self
            .spec_items
            .remove(&spec)
            .ok_or(unknown(Record::SpecEntity(spec)))?;
        self.removed_specs
            .insert(spec, (removed.spec.doc, removed.spec.code.clone()));
        ch.part(ProjectPart::Specs)
            .record(Record::SpecDoc(removed.spec.doc))
            .record(Record::SpecEntity(spec));
        Ok(())
    }

    pub(super) fn specification_reordered(
        &mut self,
        doc: SpecDocId,
        order: &[SpecId],
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if !self.spec_docs.contains_key(&doc) {
            return Err(unknown(Record::SpecDoc(doc)));
        }
        for (idx, id) in order.iter().enumerate() {
            let rec = self
                .spec_items
                .get_mut(id)
                .ok_or(unknown(Record::SpecEntity(*id)))?;
            if rec.spec.doc != doc {
                return Err(unknown(Record::SpecEntity(*id)));
            }
            rec.spec.order = idx as u32;
        }
        ch.part(ProjectPart::Specs).record(Record::SpecDoc(doc));
        Ok(())
    }

    /// Markdown owns generated bodies, order and headings. An individual spec write owns its
    /// full body, so a document's short summary cannot erase curated acceptance criteria.
    pub(super) fn sync_legacy_spec(&mut self, s: Stamp, rev: &SpecRevision) {
        let doc_id = SpecDocId::legacy(rev.kind);
        let (title, description) = match rev.kind {
            SpecKind::Brd => (
                "Business Requirements (BRD)".to_owned(),
                "Business purpose, goals, scope, and constraints.".to_owned(),
            ),
            SpecKind::Prd => (
                "Product Requirements (PRD)".to_owned(),
                "User-facing features, workflows, and functional requirements.".to_owned(),
            ),
            SpecKind::Add => (
                "Architecture Design (ADD)".to_owned(),
                "System architecture, components, data model, and technical decisions.".to_owned(),
            ),
        };
        if let Some(rec) = self.spec_docs.get_mut(&doc_id) {
            rec.doc.status = rev.status;
            rec.doc.author = Some(rev.author);
            rec.doc.revision += 1;
            rec.at = s.at;
        } else {
            self.spec_docs.insert(
                doc_id,
                SpecDocRecord {
                    doc: SpecDocument {
                        id: doc_id,
                        title,
                        description,
                        status: rev.status,
                        author: Some(rev.author),
                        revision: rev.revision,
                    },
                    at: s.at,
                },
            );
        }
        let mut kept = std::collections::BTreeSet::new();
        for (idx, item) in rev.items().into_iter().enumerate() {
            let key = item.key();
            let markdown_id = Specification::legacy_id(doc_id, &key);
            if self.removed_specs.contains_key(&markdown_id)
                || self.removed_specs.values().any(|(doc, code)| {
                    *doc == doc_id && code.is_some() && code.as_deref() == item.code
                })
            {
                continue;
            }
            let id = self
                .spec_items
                .values()
                .find(|rec| {
                    rec.spec.doc == doc_id
                        && item.code.is_some()
                        && rec.spec.code.as_deref() == item.code
                })
                .map_or(markdown_id, |rec| rec.spec.id);
            kept.insert(id);
            if let Some(rec) = self.spec_items.get_mut(&id) {
                if !rec.body_curated {
                    rec.spec.body = item.text.to_owned();
                    // A generated title follows the Markdown it came from; a curated one stays.
                    let generated = crate::spec::title_of(item.text);
                    rec.spec.title = if generated.is_empty() {
                        item.code.unwrap_or(item.text).to_owned()
                    } else {
                        generated.to_owned()
                    };
                }
                if let Some(section) = item.section {
                    rec.spec.category = section.to_owned();
                }
                rec.spec.order = idx as u32;
                rec.spec.author = Some(rev.author);
                rec.spec.revision += 1;
                rec.at = s.at;
                continue;
            }
            let category = item.section.unwrap_or("General").to_owned();
            // A generated item is titled by its own words; only a line that is nothing but a code
            // is titled by the code.
            let titled = crate::spec::title_of(item.text);
            let title = if titled.is_empty() {
                item.code.unwrap_or(item.text).to_owned()
            } else {
                titled.to_owned()
            };
            self.spec_items.insert(
                id,
                SpecItemRecord {
                    spec: Specification {
                        id,
                        doc: doc_id,
                        code: item.code.map(str::to_owned),
                        title,
                        body: item.text.to_owned(),
                        category,
                        subcategory: None,
                        order: idx as u32,
                        status: rev.status,
                        author: Some(rev.author),
                        revision: rev.revision,
                    },
                    at: s.at,
                    body_curated: false,
                    thread: Vec::new(),
                },
            );
        }
        // A generated item the revision leaves out is stale: the document no longer says it. An
        // item someone wrote individually, that has a thread, or that a task links to stays, so no
        // one's words, ids or links are lost; the chief removes such an item with `delete_spec`.
        let stale: Vec<SpecId> = self
            .spec_items
            .values()
            .filter(|rec| {
                rec.spec.doc == doc_id
                    && !rec.body_curated
                    && rec.thread.is_empty()
                    && !kept.contains(&rec.spec.id)
                    && !self.tasks().any(|t| t.spec_ids().contains(&rec.spec.id))
                    // A task's line-item link names the record it resolves to, as an id does; a
                    // whole-document or section link names no line, so it keeps nothing.
                    && !self.tasks().any(|t| {
                        t.spec_links().iter().any(|part| {
                            part.item.as_deref().is_some_and(|line| {
                                self.spec_item_of(part.spec, line) == Some(rec.spec.id)
                            })
                        })
                    })
            })
            .map(|rec| rec.spec.id)
            .collect();
        for id in stale {
            self.spec_items.remove(&id);
        }
    }

    // --- Codebases, Branches, Commits ---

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

    // --- Environments ---

    pub(super) fn environment_added(
        &mut self,
        s: Stamp,
        env: &Environment,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if self.environments.contains_key(&env.id) {
            return Err((Some(Record::Environment(env.id)), Corrupt::Duplicate));
        }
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

    pub(super) fn environment_updated(
        &mut self,
        env: &Environment,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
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
            && self.task(task).is_some_and(|t| {
                matches!(&t.state, crate::task::TaskState::InProgress(a) if a.assignee == actor)
            })
    }

    pub fn check_environment_http(
        &self,
        op: &crate::environment::http::HttpOperation,
        now: crate::time::Timestamp,
    ) -> Result<(), &'static str> {
        if now >= op.expires {
            return Err("the environment operation expired");
        }
        let run = self
            .driver(op.run)
            .ok_or("the operation's run grant ended")?;
        if !run.state.is_live()
            || run.driver.agent != op.actor
            || run.started != op.generation
            || run.driver.machine != op.executor
            || run.task != Some(op.task)
            || !self.acting_drivers(op.actor).contains(&op.run)
            || !self.task_allows_environment_http(op.actor, op.task)
        {
            return Err("the operation's task or run grant ended");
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
        id: EnvironmentId,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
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

    // --- First-class Evidence ---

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
            self.trail.http_evidence(s.seq, s.at, evidence);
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

    // --- Public Read Queries ---

    pub fn spec_docs(&self) -> impl Iterator<Item = &SpecDocRecord> {
        self.spec_docs.values()
    }

    pub fn spec_doc(&self, id: SpecDocId) -> Option<&SpecDocRecord> {
        self.spec_docs.get(&id)
    }

    pub fn spec_entities(&self) -> impl Iterator<Item = &SpecItemRecord> {
        self.spec_items.values()
    }

    /// The first-class item a legacy item's thread key names: its code, or the key the legacy
    /// document gives an item without one. The same resolution the Markdown write uses.
    pub fn spec_item_of(&self, kind: SpecKind, key: &str) -> Option<SpecId> {
        let doc = SpecDocId::legacy(kind);
        self.spec_items
            .values()
            .find(|r| r.spec.doc == doc && r.spec.code.as_deref() == Some(key))
            .map(|r| r.spec.id)
            .or_else(|| {
                let id = Specification::legacy_id(doc, key);
                self.spec_items.contains_key(&id).then_some(id)
            })
    }

    pub fn spec_entity(&self, id: SpecId) -> Option<&SpecItemRecord> {
        self.spec_items.get(&id)
    }

    /// Specifications belonging to `doc`, sorted by `(order, category, subcategory, id)`.
    pub fn specs_in_doc(&self, doc: SpecDocId) -> Vec<&SpecItemRecord> {
        let mut items: Vec<_> = self
            .spec_items
            .values()
            .filter(|r| r.spec.doc == doc)
            .collect();
        items.sort_by(|a, b| {
            (
                a.spec.order,
                a.spec.category.as_str(),
                a.spec.subcategory.as_deref(),
                a.spec.id,
            )
                .cmp(&(
                    b.spec.order,
                    b.spec.category.as_str(),
                    b.spec.subcategory.as_deref(),
                    b.spec.id,
                ))
        });
        items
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

    pub fn task_branches(&self, task: TaskId) -> impl Iterator<Item = &Branch> {
        self.branches.values().filter(move |b| b.task == task)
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
