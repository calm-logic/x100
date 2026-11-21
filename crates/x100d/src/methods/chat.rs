use x100_orch::Raise;
use x100_proto::{
    ChatSent, CheckAgain, CommentPosted, Done, PostComment, RaiseTask, ReadMergeDiff, RpcError,
    SendBackMerge, SendChat, TaskRaised,
};

use super::refused;
use crate::hub::Hub;

pub async fn send(hub: &Hub, p: SendChat) -> Result<ChatSent, RpcError> {
    let sent = hub
        .orch
        .send_chat(p.project, p.body, p.attachments, p.in_reply_to)
        .await
        .map_err(refused)?;
    Ok(ChatSent {
        message: sent.message,
        granted: sent.granted,
    })
}

pub async fn raise(hub: &Hub, p: RaiseTask) -> Result<TaskRaised, RpcError> {
    let raise = Raise {
        title: p.title,
        ask: p.ask,
        part: p.part,
        attachments: p.attachments,
        parent: p.parent,
        serves: p.serves,
    };
    let task = hub
        .orch
        .raise_task(p.project, raise)
        .await
        .map_err(refused)?;
    Ok(TaskRaised { task })
}

pub async fn comment(hub: &Hub, p: PostComment) -> Result<CommentPosted, RpcError> {
    let comment = hub
        .orch
        .comment(p.project, p.on, p.body, p.in_reply_to, p.at)
        .await
        .map_err(refused)?;
    Ok(CommentPosted { comment })
}

pub async fn merge_diff(
    hub: &Hub,
    p: ReadMergeDiff,
) -> Result<x100_core::review::MergeDiff, RpcError> {
    hub.orch
        .merge_diff(p.project, p.task, p.page)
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
