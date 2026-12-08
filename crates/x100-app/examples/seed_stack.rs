use std::sync::Arc;

use x100_client::{Client, Options};
use x100_core::action::{
    Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::event::ProjectEvent;
use x100_core::id::{ActionId, AgentId, ProjectId, TaskId};
use x100_core::run::Lease;

use x100_core::party::Actor;
use x100_core::time::{FakeClock, Timestamp};
use x100_proto::GetProject;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args[1] == "ids" {
        return write_ids(&args);
    }
    seed(&args);
}

fn write_ids(args: &[String]) {
    let project: ProjectId = args[3].parse().expect("a project id");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let client = rt
        .block_on(Client::connect(Options::new(
            std::path::PathBuf::from(&args[2]),
            "seed",
        )))
        .expect("the daemon answers");
    rt.block_on(client.request(GetProject { project })).unwrap();
    let p = client.project(project).expect("the project");
    let task = p.tasks().next().expect("a task").task.id;
    let ids = (
        p.project().unwrap().ceo,
        p.leases().next().unwrap().lease,
        task,
    );
    std::fs::write(&args[4], serde_json::to_string(&ids).unwrap()).unwrap();
}

fn seed(args: &[String]) {
    let (ceo, lease, task): (AgentId, Lease, TaskId) =
        serde_json::from_str(&std::fs::read_to_string(&args[2]).unwrap()).unwrap();
    let project: ProjectId = args[4].parse().expect("a project id");
    let data = std::path::PathBuf::from(&args[3]);
    let at = Timestamp::from_millis(args[5].parse().unwrap());
    let lines: usize = args[6].parse().unwrap_or(0);
    let merge = args[6] == "merge";
    let id = ActionId::from_u128(args[7].parse().unwrap());
    let command = if lines == 0 {
        "git push --force origin main".to_string()
    } else {
        (1..=lines)
            .map(|n| format!("rsync -a --delete build/part-{n:02}/ releases/current/part-{n:02}/"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let classification = Classification {
        kind: ActionKind::SendOutside,
        risk: Risk::High,
        by: ClassifiedBy::Rules,
        why: "It sends the work out of this machine.".into(),
    };
    let held = |event| (Actor::Daemon, ProjectEvent::Action { action: id, event });
    let events = vec![
        (
            Actor::Agent(ceo),
            ProjectEvent::ActionProposed(Action {
                id,
                agent: ceo,
                request: if merge {
                    Request::Merge { task }
                } else {
                    Request::Command { lease, command }
                },
            }),
        ),
        held(ActionEvent::Classified(classification)),
        held(ActionEvent::Held),
    ];
    let dir = x100_store::project_dir(&data, project);
    let clock = Arc::new(FakeClock::new(at));
    let store = x100_store::ProjectStore::open(&dir, clock).expect("the project store");
    store.log.append_all(events).expect("stored");
}
