//! A recording the gate let through or the builder approved, made outside the project's lock: it
//! takes seconds, and the rest of the team's calls go on meanwhile. The action is in the log, open,
//! while it runs. When it is done the file is stored and appended with the action's end, and the
//! caller reads the result; for a held call the builder approved, it reaches the agent's inbox.

use std::sync::Arc;

use serde_json::json;
use x100_core::action::{Action, Decision};
use x100_core::event::ProjectEvent;
use x100_core::evidence::{EvidenceItem, EvidenceKind};
use x100_core::file::FileRef;
use x100_core::id::{EnvironmentId, EvidenceId, FileId};
use x100_core::party::{Actor, Party};
use x100_recorder::Record;

use crate::ctx::ProjectCtx;
use crate::gate;
use crate::ids::new_id;
use crate::settle::deliver;
use crate::store::blocking;
use crate::tools::RecordJob;

/// A recording whose action is in the log and not yet ended.
pub(crate) struct Pending {
    pub action: Action,
    pub job: RecordJob,
    /// The builder approved it, so the agent is told through its inbox.
    pub tell: bool,
}

/// What the caller reads when the builder's approval starts a recording.
pub(crate) const UNDER_WAY: &str = "The recording is under way. Its file, or why it could not be \
     made, comes to your inbox.";

/// Makes the recording and records it. `Ok` is the reply: the file and its name.
pub(crate) async fn finish(
    ctx: Arc<ProjectCtx>,
    recorder: Option<Arc<dyn Record>>,
    pending: Box<Pending>,
) -> Result<String, String> {
    let Pending { action, job, tell } = *pending;
    let made = match recorder {
        Some(r) => {
            r.record(job.start.clone(), job.evidence.steps.clone())
                .await
        }
        None => Err("this daemon cannot record evidence".into()),
    };
    blocking(move || {
        let stored = made.and_then(|recording| {
            ctx.store
                .files
                .put(&recording.gif)
                .map(|hash| (recording, hash))
                .map_err(|e| format!("the recording could not be stored: {e}"))
        });
        let w = ctx.writer();
        let agent = action.agent;
        let mut events = Vec::new();
        let result = match stored {
            Ok((recording, hash)) => {
                let file = FileRef {
                    id: new_id(w.clock(), FileId::new),
                    name: job.name.clone(),
                    media_type: "image/gif".into(),
                    size: recording.gif.len() as u64,
                    hash,
                    added_by: Party::Agent(agent),
                    attached_to: None,
                };
                let evidence = new_id(w.clock(), EvidenceId::new);
                let reply = json!({
                    "evidence": evidence,
                    "file": file.id,
                    "name": file.name,
                    "frames": recording.frames,
                    "note": "The recording is in the project's files, linked to the task. \
                             Report the task when its work is done.",
                })
                .to_string();
                let item = EvidenceItem {
                    id: evidence,
                    task: job.evidence.task,
                    comment: None,
                    captured_on: EnvironmentId::local(),
                    by: Party::Agent(agent),
                    kind: EvidenceKind::BrowserRecording {
                        of: job.evidence.of.clone(),
                        steps: job.evidence.steps.clone(),
                    },
                    file: Some(file.id),
                    summary: job.evidence.summary(recording.frames),
                };
                events.push((
                    Actor::Agent(agent),
                    ProjectEvent::RecordingAdded {
                        file,
                        evidence: item,
                    },
                ));
                events.push(gate::finished(action.id, None));
                Ok(reply)
            }
            Err(why) => {
                events.push(gate::finished(action.id, Some(why.clone())));
                Err(why)
            }
        };
        if tell {
            let words = match &result {
                Ok(reply) => reply.clone(),
                Err(why) => format!("It could not be carried out: {why}"),
            };
            let item = x100_gate::tell_agent(action.id, Decision::Approved, Some(words));
            events.push(deliver(w.clock(), agent, item));
        }
        w.append(events)
            .map_err(|e| format!("the log refused the recording: {e}"))?;
        result
    })
    .await
}
