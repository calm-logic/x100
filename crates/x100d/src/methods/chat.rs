use x100_orch::Raise;
use x100_proto::{ChatSent, CommentPosted, PostComment, RaiseTask, RpcError, SendChat, TaskRaised};

use super::refused;
use crate::hub::Hub;

pub async fn send(hub: &Hub, p: SendChat) -> Result<ChatSent, RpcError> {
    let message = hub
        .orch
        .send_chat(p.project, p.body, p.attachments, p.in_reply_to)
        .await
        .map_err(refused)?;
    Ok(ChatSent { message })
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
        .comment(p.project, p.on, p.body, p.in_reply_to)
        .await
        .map_err(refused)?;
    Ok(CommentPosted { comment })
}
