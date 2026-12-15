use x100_core::id::{AgentId, RunId};
use x100_core::thread::{
    Capture, ItemBody, Pos, ThreadInfo, ThreadItem, ThreadKey, ThreadKind, ThreadState, Visibility,
};
use x100_core::time::Timestamp;

pub(crate) fn info(run: u128, state: ThreadState, started: u64) -> ThreadInfo {
    ThreadInfo {
        key: ThreadKey::run(AgentId::from_u128(1), RunId::from_u128(run)),
        run: None,
        task: None,
        harness: None,
        model: None,
        effort: None,
        started: Some(Timestamp::from_millis(started)),
        ended: None,
        state,
        how: None,
        entries: 0,
        capture: Capture::Whole,
        kind: None,
        description: None,
        terminal: false,
    }
}

pub(crate) fn run_item(position: u64, at: u64, item_id: String, body: ItemBody) -> ThreadItem {
    ThreadItem {
        thread: "run:test".into(),
        position: Pos(position),
        after: x100_core::event::Seq(position),
        thread_kind: ThreadKind::Run,
        run_id: None,
        task_id: None,
        agent_id: None,
        lease: None,
        parent_call: None,
        turn: Some(1),
        author: "agent".into(),
        at: Timestamp::from_millis(at),
        visibility: Visibility::RunPrivate,
        item_id,
        streaming: false,
        read_state: None,
        body,
    }
}
