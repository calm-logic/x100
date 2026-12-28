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

pub(crate) struct Pending {
    pub action: Action,
    pub job: RecordJob,
    pub tell: bool,
}

pub(crate) const UNDER_WAY: &str = "The recording is under way. Its file, or why it could not be \
     made, comes to your inbox.";

const AUTHOR_NEXT: &str = "The recording is in the project's files, linked to the task. Report \
     the task when its work is done, and name `evidence` in the `coverage` it shows.";

const REVIEWER_NEXT: &str = "The recording is in the project's files, linked to the task you \
     review. To show a fault with it, put its `file` in the `attachments` of your `comment`.";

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
        let w = ctx.writer();
        let stored = made.and_then(|recording| {
            w.keep_bytes(&recording.gif)
                .map(|hash| (recording, hash))
                .map_err(|e| format!("the recording could not be stored: {e}"))
        });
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
                    evidence: Some(job.evidence.clone()),
                };
                let note = if w.read(|s| s.review_run_of(agent).is_some()) {
                    REVIEWER_NEXT
                } else {
                    AUTHOR_NEXT
                };
                let evidence = new_id(w.clock(), EvidenceId::new);
                let reply = json!({
                    "evidence": evidence,
                    "file": file.id,
                    "name": file.name,
                    "frames": recording.frames,
                    "note": note,
                })
                .to_string();
                let file_id = file.id;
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
                    file: Some(file_id),
                    summary: format!("Recorded {} ({} frames)", job.evidence.of, recording.frames),
                };
                events.push((Actor::Agent(agent), ProjectEvent::FileAdded(file)));
                events.push((Actor::Agent(agent), ProjectEvent::EvidenceRecorded(item)));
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
