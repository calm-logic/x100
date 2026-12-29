use x100_proto::{
    ChangeTaskSize, ChatSent, CheckAgain, CommentPosted, Done, PostComment, ReadMergeDiff,
    RpcError, SendBackMerge, SendChat,
};
use x100_store::git::CredentialFiles;

use super::refused;
use crate::hub::Hub;

pub async fn send(hub: &Hub, p: SendChat) -> Result<ChatSent, RpcError> {
    let sent = hub
        .orch
        .send_chat_in(
            p.project,
            p.body,
            p.attachments,
            p.in_reply_to,
            p.pick,
            p.target,
        )
        .await
        .map_err(refused)?;
    Ok(ChatSent {
        message: sent.message,
        granted: sent.granted,
    })
}

pub async fn comment(hub: &Hub, p: PostComment) -> Result<CommentPosted, RpcError> {
    let (comment, evidence) = hub
        .orch
        .comment_with_evidence(p.project, p.on, p.body, p.in_reply_to, p.at, p.evidence)
        .await
        .map_err(refused)?;
    Ok(CommentPosted { comment, evidence })
}

pub async fn merge_diff(
    hub: &Hub,
    p: ReadMergeDiff,
    credentials: CredentialFiles,
) -> Result<x100_core::review::MergeDiff, RpcError> {
    hub.orch
        .merge_diff(p.project, p.task, p.page, credentials)
        .await
        .map_err(refused)
}

pub async fn send_back(hub: &Hub, p: SendBackMerge) -> Result<Done, RpcError> {
    hub.orch
        .send_back(p.project, p.task, p.note)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn check_again(hub: &Hub, p: CheckAgain) -> Result<Done, RpcError> {
    hub.orch
        .check_again(p.project, p.task)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn review_report(hub: &Hub, p: x100_proto::ReviewReport) -> Result<Done, RpcError> {
    let verdict = match p.verdict {
        x100_proto::ReportVerdict::Approve => x100_orch::BuilderVerdict::Approve,
        x100_proto::ReportVerdict::Cancel { reason } => {
            x100_orch::BuilderVerdict::Cancel { reason }
        }
    };
    hub.orch
        .review(p.project, p.task, verdict)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn look_again(hub: &Hub, p: x100_proto::LookAgain) -> Result<Done, RpcError> {
    hub.orch
        .look_again(p.project, p.task, p.note)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn set_task_size(hub: &Hub, p: ChangeTaskSize) -> Result<Done, RpcError> {
    hub.orch
        .set_task_size(p.project, p.task, p.size, p.why)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn create_tasks(
    hub: &Hub,
    p: x100_proto::CreateTasks,
) -> Result<Vec<x100_proto::TaskEditResult>, RpcError> {
    super::project(hub, p.project)?;
    let mut results = Vec::new();
    for item in p.items {
        let result = match serde_json::from_value(item) {
            Ok(issue) => hub
                .orch
                .create_issue(p.project, issue)
                .await
                .map_err(refused),
            Err(error) => Err(RpcError::new(
                x100_proto::ErrorCode::Rejected,
                error.to_string(),
            )),
        };
        results.push(match result {
            Ok(task) => x100_proto::TaskEditResult::Applied(task),
            Err(error) => x100_proto::TaskEditResult::Refused {
                code: error.code.name().into(),
                reason: error.message,
            },
        });
    }
    Ok(results)
}
pub async fn update_tasks(
    hub: &Hub,
    p: x100_proto::UpdateTasks,
) -> Result<Vec<x100_proto::TaskEditResult>, RpcError> {
    super::project(hub, p.project)?;
    let mut results = Vec::new();
    for item in p.items {
        let result = match serde_json::from_value(item) {
            Ok(issue) => hub
                .orch
                .update_issue(p.project, issue)
                .await
                .map_err(refused),
            Err(error) => Err(RpcError::new(
                x100_proto::ErrorCode::Rejected,
                error.to_string(),
            )),
        };
        results.push(match result {
            Ok(task) => x100_proto::TaskEditResult::Applied(task),
            Err(error) => x100_proto::TaskEditResult::Refused {
                code: error.code.name().into(),
                reason: error.message,
            },
        });
    }
    Ok(results)
}
