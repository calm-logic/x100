//! One mixed audit log used by all three presentation tests.
use x100_core::action::{
    Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::ProjectState;
use x100_core::id::{ActionId, DriverId};
use x100_core::party::Actor;
use x100_core::testing::fernleaf;
use x100_core::time::Timestamp;
use x100_core::tool::ToolCall;

pub fn fixture() -> (Vec<Envelope<ProjectEvent>>, ProjectState, usize) {
    let f = fernleaf();
    let mut events = f.log;
    let start = events.len();
    let mut push = |by, event| {
        let seq = Seq(events.len() as u64 + 1);
        events.push(Envelope {
            seq,
            by,
            at: Timestamp::from_millis(1_900_000_000_000 + seq.0),
            event,
        });
    };
    // Two identical reads, another actor, another action, then all important outcomes.
    for (i, agent, call, risk, ending) in [
        (
            1,
            f.ceo,
            ToolCall::ReadLog {
                from: Seq(1),
                to: None,
            },
            Risk::Low,
            0,
        ),
        (
            2,
            f.ceo,
            ToolCall::ReadLog {
                from: Seq(1),
                to: None,
            },
            Risk::Low,
            0,
        ),
        (
            3,
            f.tech,
            ToolCall::ReadLog {
                from: Seq(1),
                to: None,
            },
            Risk::Low,
            0,
        ),
        (4, f.ceo, ToolCall::ListSecrets {}, Risk::Low, 0),
        (
            5,
            f.ceo,
            ToolCall::ReadLog {
                from: Seq(1),
                to: None,
            },
            Risk::Medium,
            0,
        ),
        (
            6,
            f.ceo,
            ToolCall::ReadLog {
                from: Seq(1),
                to: None,
            },
            Risk::High,
            0,
        ),
        (
            7,
            f.ceo,
            ToolCall::ReadLog {
                from: Seq(1),
                to: None,
            },
            Risk::Low,
            1,
        ),
        (
            8,
            f.ceo,
            ToolCall::ReadLog {
                from: Seq(1),
                to: None,
            },
            Risk::Low,
            2,
        ),
    ] {
        let id = ActionId::from_u128(50_000 + i);
        push(
            Actor::Agent(agent),
            ProjectEvent::ActionProposed(Action {
                id,
                agent,
                request: Request::Tool {
                    driver: DriverId::from_u128(900),
                    call,
                },
            }),
        );
        let step = |event| ProjectEvent::Action { action: id, event };
        push(
            Actor::Daemon,
            step(ActionEvent::Classified(Classification {
                kind: ActionKind::Other,
                risk,
                by: ClassifiedBy::Rules,
                why: "Parity fixture".into(),
            })),
        );
        if ending == 1 {
            push(Actor::Daemon, step(ActionEvent::Held));
            push(Actor::Builder, step(ActionEvent::Denied));
        } else {
            push(Actor::Daemon, step(ActionEvent::Allowed));
            push(
                Actor::Daemon,
                step(if ending == 2 {
                    ActionEvent::Failed {
                        error: "parity failure".into(),
                    }
                } else {
                    ActionEvent::CarriedOut
                }),
            );
        }
    }
    let state = ProjectState::fold(&events).expect("mixed outcomes fold");
    (events, state, start)
}
