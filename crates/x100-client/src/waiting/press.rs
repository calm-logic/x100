use x100_core::action::Decision;
use x100_core::control::StopTarget;
use x100_core::fold::{Act, Stuck, Waiting, WaitingKind};
use x100_core::id::{AgentId, ProjectId, TaskId};
use x100_core::money::Money;
use x100_core::project::SettingChange;
use x100_proto::{ReportVerdict, ResumeProject, RunAfterMerge, StartWorkAgain};

use crate::{Client, ClientError};

const LEAST_RAISE: Money = Money::from_dollars(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    Review(TaskId),
    Chat,
    Agent(Option<AgentId>),
}

pub fn go(w: &Waiting, act: Act) -> Option<Go> {
    match (act, &w.kind) {
        (Act::Review, WaitingKind::Merge { task, .. } | WaitingKind::Check { task, .. }) => {
            Some(Go::Review(*task))
        }
        (Act::Answer, _) => Some(Go::Chat),
        (Act::LookAtAgent, _) => Some(Go::Agent(w.agent())),
        _ => None,
    }
}

pub async fn press(
    client: &Client,
    project: ProjectId,
    w: &Waiting,
    act: Act,
) -> Result<String, ClientError> {
    if let (Act::Approve | Act::Cancel, Some(task)) = (act, w.builders_review()) {
        let verdict = match act {
            Act::Approve => ReportVerdict::Approve,
            _ => ReportVerdict::Cancel {
                reason: "Cancelled by the builder.".into(),
            },
        };
        client.review_report(project, task, verdict).await?;
        return Ok(words(act).into());
    }
    match (act, &w.kind) {
        (Act::SendBack, WaitingKind::Merge { task, .. } | WaitingKind::Check { task, .. }) => {
            client.send_back(project, *task, "").await?;
            Ok("Sent back to its assignee".into())
        }
        (Act::CheckAgain, WaitingKind::Check { task, .. }) => {
            client.check_again(project, *task).await?;
            Ok("The check runs again".into())
        }
        (
            Act::Approve | Act::Deny,
            WaitingKind::Held { action, .. } | WaitingKind::Merge { action, .. },
        ) => {
            let decision = match act {
                Act::Approve => Decision::Approved,
                _ => Decision::Denied,
            };
            client.decide_action(project, *action, decision).await?;
            Ok(words(act).into())
        }
        (
            Act::LookAgain,
            WaitingKind::Stuck {
                why: Stuck::CannotSee { task, .. },
                ..
            },
        ) => {
            client.look_again(project, *task, "").await?;
            Ok("Its Review run looks again".into())
        }
        (Act::StartAgain, WaitingKind::Stopped { target }) => {
            let target: StopTarget = *target;
            client.request(StartWorkAgain { project, target }).await?;
            Ok("Started again".into())
        }
        (Act::RunAfterMerge, _) => {
            let running = client.request(RunAfterMerge { project }).await?;
            Ok(format!(
                "The after-merge command runs on main at {}",
                &running.commit.0[..running.commit.0.len().min(10)]
            ))
        }
        (Act::RaiseBudget, WaitingKind::Budget { spent, limit }) => {
            client
                .change_setting(
                    project,
                    SettingChange::Budget(*spent + (*limit).max(LEAST_RAISE)),
                )
                .await?;
            Ok("Usage limit raised".into())
        }
        (Act::Resume, _) => {
            client.request(ResumeProject { project }).await?;
            Ok("Resumed".into())
        }
        _ => Ok(String::new()),
    }
}

fn words(act: Act) -> &'static str {
    match act {
        Act::Approve => "Approved",
        Act::Deny => "Denied",
        Act::Cancel => "Cancelled",
        _ => super::act(act),
    }
}
