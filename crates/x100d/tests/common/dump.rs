use x100_client::Client;
use x100_core::id::ProjectId;

pub fn dump(client: &Client, project: ProjectId) -> String {
    let Some(p) = client.project(project) else {
        return format!("the client holds no project {project}");
    };
    let actions: Vec<_> = p
        .actions()
        .map(|a| {
            let what = format!("{:?}", a.action.request);
            let what: String = what.chars().take(120).collect();
            (
                a.action.agent,
                what,
                format!("{:?}", a.state),
                a.error.clone(),
            )
        })
        .collect();
    let tasks: Vec<_> = p
        .tasks()
        .map(|t| (t.task.title.clone(), t.state.name()))
        .collect();
    let agents: Vec<_> = p
        .agents()
        .map(|a| (a.role.clone(), format!("{:?}", a.state)))
        .collect();
    let rounds: Vec<_> = p.rounds().map(|r| format!("{:?}", r.state)).collect();
    let leases: Vec<_> = p
        .agents()
        .flat_map(|a| a.leases.iter().filter_map(|d| p.lease(*d)))
        .map(|d| format!("{} {:?} {:?}", d.lease.agent, d.lease.why, d.state))
        .collect();
    let chat: Vec<_> = p
        .messages()
        .map(|m| format!("{:?}: {}", m.message.route, m.message.body))
        .collect();
    format!("{actions:#?}\n{tasks:?}\n{agents:?}\n{rounds:?}\n{leases:#?}\n{chat:#?}")
}
