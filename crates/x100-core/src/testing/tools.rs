//! Helpers for the daemon tools a scenario calls that need no flow of their own.

use crate::event::ProjectEvent;
use crate::file::{ContentHash, FileRef};
use crate::id::{DriverId, FileId, JobId};
use crate::job::{Job, ProjectJob, Schedule};
use crate::party::{Actor, Party};
use crate::process::{Process, ProcessEnd, ProcessName};
use crate::skill::{SkillName, SkillOrigin, SkillVersion};
use crate::spec::{SpecKind, SpecRevision, SpecStatus};
use crate::testing::LogBuilder;
use crate::tool::{JobRequest, ToolCall};
impl LogBuilder {
    pub fn write_spec(&mut self, driver: DriverId, kind: SpecKind, status: SpecStatus, body: &str) {
        let author = self.agent_of(driver);
        let revision = self.state().spec(kind).map_or(1, |s| s.spec.revision + 1);
        let call = ToolCall::WriteSpec {
            spec: kind,
            status,
            body: body.into(),
        };
        self.tool(driver, call, |b| {
            let spec = SpecRevision {
                kind,
                author,
                revision,
                status,
                body: body.into(),
            };
            b.push(Actor::Agent(author), ProjectEvent::SpecWritten(spec));
        });
    }

    pub fn add_file(&mut self, driver: DriverId, name: &str, size: u64) -> FileId {
        let agent = self.agent_of(driver);
        let hash = ContentHash(format!("sha256:{name}"));
        let id = self.id(FileId::new);
        let call = ToolCall::AddFile {
            name: name.into(),
            media_type: "image/png".into(),
            size,
            hash: hash.clone(),
        };
        self.tool(driver, call, |b| {
            let file = FileRef {
                id,
                name: name.into(),
                media_type: "image/png".into(),
                size,
                hash,
                added_by: Party::Agent(agent),
                attached_to: None,
                evidence: None,
            };
            b.push(Actor::Agent(agent), ProjectEvent::FileAdded(file));
        });
        id
    }

    pub fn schedule(&mut self, driver: DriverId, when: Schedule, does: JobRequest) -> JobId {
        let by = self.agent_of(driver);
        let id = self.id(JobId::new);
        let job = Job {
            id,
            when,
            does: match does.clone() {
                JobRequest::Wake { agent, note } => ProjectJob::Wake {
                    scheduled_by: by,
                    agent,
                    note,
                },
                JobRequest::Delegate {
                    to,
                    title,
                    ask,
                    effort,
                } => ProjectJob::Delegate {
                    scheduled_by: by,
                    to,
                    title,
                    ask,
                    effort,
                    parent: self.state().current_task(by).map(|t| t.task.id),
                    parent_tier: None,
                },
            },
        };
        self.tool(driver, ToolCall::Schedule { when, does }, |b| {
            b.push(Actor::Agent(by), ProjectEvent::JobScheduled(job));
        });
        id
    }

    pub fn process(&mut self, driver: DriverId, name: &str, command: Option<&str>) {
        let agent = self.agent_of(driver);
        let name = ProcessName(name.into());
        let (call, event) = match command {
            Some(command) => (
                ToolCall::StartProcess {
                    name: name.clone(),
                    command: command.into(),
                    port: None,
                },
                ProjectEvent::ProcessStarted(Process {
                    agent,
                    name,
                    command: command.into(),
                }),
            ),
            None => (
                ToolCall::StopProcess { name: name.clone() },
                ProjectEvent::ProcessStopped {
                    agent,
                    name,
                    end: ProcessEnd::Stopped,
                },
            ),
        };
        self.tool(driver, call, |b| b.push(Actor::Daemon, event));
    }

    pub fn load_skill(&mut self, driver: DriverId, skill: SkillName, version: u32) {
        let agent = self.agent_of(driver);
        self.tool(
            driver,
            ToolCall::LoadSkill {
                name: skill.clone(),
            },
            |b| {
                let event = ProjectEvent::SkillLoaded {
                    agent,
                    skill: skill.clone(),
                    origin: SkillOrigin::Library,
                    version: SkillVersion(version),
                    revision: Some(crate::testing::commit(&skill.0)),
                };
                b.push(Actor::Daemon, event);
            },
        );
    }
}
