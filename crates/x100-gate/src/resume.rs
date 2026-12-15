use x100_core::action::{Decision, Request};
use x100_core::id::ActionId;
use x100_core::inbox::InboxItem;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtOnce {
    ToolReplyHeld,
    HookDenialSaysHeld,
    RefuseSaysHeld,
    MergeWaits,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    RunToolCall,
    AllowCommandOnce,
    AllowEgressOnce,
    MergeBranch,
    Drop,
    SendTaskBack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resume {
    pub at_once: AtOnce,
    pub on_approve: Effect,
    pub on_deny: Effect,
}

pub fn resume(request: &Request) -> Resume {
    match request {
        Request::Tool { .. } | Request::EnvironmentHttp(_) | Request::Remote(_) => Resume {
            at_once: AtOnce::ToolReplyHeld,
            on_approve: Effect::RunToolCall,
            on_deny: Effect::Drop,
        },
        Request::Command { .. } => Resume {
            at_once: AtOnce::HookDenialSaysHeld,
            on_approve: Effect::AllowCommandOnce,
            on_deny: Effect::Drop,
        },
        Request::Egress { .. } => Resume {
            at_once: AtOnce::RefuseSaysHeld,
            on_approve: Effect::AllowEgressOnce,
            on_deny: Effect::Drop,
        },
        Request::Merge { .. } => Resume {
            at_once: AtOnce::MergeWaits,
            on_approve: Effect::MergeBranch,
            on_deny: Effect::SendTaskBack,
        },
    }
}

impl Resume {
    pub fn effect(&self, decision: Decision) -> Effect {
        match decision {
            Decision::Approved => self.on_approve,
            Decision::Denied => self.on_deny,
        }
    }
}

pub fn tell_agent(action: ActionId, decision: Decision, result: Option<String>) -> InboxItem {
    InboxItem::Decision {
        action,
        decision,
        result,
    }
}
