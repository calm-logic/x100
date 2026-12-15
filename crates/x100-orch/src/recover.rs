use x100_core::event::ProjectEvent;
use x100_core::party::Actor;
use x100_core::process::ProcessEnd;
use x100_core::time::Clock;
use x100_store::ProjectStore;

pub fn recover(store: &ProjectStore, clock: &dyn Clock) -> x100_store::Result<()> {
    let unfinished = store
        .log
        .with_state(|s| crate::desk::environment::recover(s, clock));
    store.log.append_all(unfinished)?;
    let never_started = store
        .log
        .with_state(|s| crate::desk::remote::recover(s, clock));
    store.log.append_all(never_started)?;
    let running: Vec<_> = store.log.with_state(|s| {
        s.agents()
            .flat_map(|a| a.processes.keys().map(move |name| (a.id, name.clone())))
            .collect()
    });
    for (agent, name) in running {
        let end = ProcessEnd::SandboxDestroyed;
        store.log.append(
            Actor::Daemon,
            ProjectEvent::ProcessStopped { agent, name, end },
        )?;
    }
    let _ = std::fs::remove_dir_all(store.dir.join(crate::check::WORK));
    let scratch = store.dir.join(crate::merging::SCRATCH);
    let code = store
        .log
        .with_state(|s| s.project().and_then(|p| p.code_dir.clone()));
    if let (Some(code), Ok(made)) = (code, std::fs::read_dir(&scratch)) {
        let git = x100_store::Git::new(code);
        for entry in made.flatten() {
            git.drop_scratch(&entry.path());
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    Ok(())
}
