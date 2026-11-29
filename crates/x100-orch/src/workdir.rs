//! What the desk does outside the log besides git's work: a new project's directory when it is
//! set up, each spec as a file for people to read, and a process started or stopped in an
//! agent's sandbox.

use std::sync::Arc;

use x100_core::event::ProjectEvent;
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::process::{ProcessEnd, ProcessName};
use x100_core::spec::SpecKind;
use x100_sandbox::{Exit, ProcessId};
use x100_store::Git;

use x100_vault::Requester;

use crate::ctx::ProjectCtx;
use crate::sandbox::Sandboxes;
use crate::store::blocking;
use crate::tools::{NewCodeDir, ProcessPlan};

/// Makes a project's code directory under the projects root, named by its slug, or by the slug and
/// a number when that is taken by a project or anything else, and starts its repository there.
/// The directory is claimed by creating it, so two projects set up at once cannot get the same one.
pub(crate) fn make_code_dir(new: &NewCodeDir) -> Result<ProjectEvent, String> {
    let cannot = |e: &dyn std::fmt::Display| format!("the project's code directory: {e}");
    std::fs::create_dir_all(&new.root).map_err(|e| cannot(&e))?;
    let mut n = 1;
    let dir = loop {
        let name = match n {
            1 => new.slug.clone(),
            _ => format!("{}-{n}", new.slug),
        };
        let dir = new.root.join(name);
        match std::fs::create_dir(&dir) {
            Ok(()) => break dir,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(cannot(&e)),
        }
    };
    if let Err(e) = Git::new(dir.clone()).prepare() {
        // Nothing but x100 has used it, since it was made just now.
        let _ = std::fs::remove_dir_all(&dir);
        return Err(cannot(&e));
    }
    Ok(ProjectEvent::CodeDirSet { dir })
}

/// Specs are kept as Markdown in the code directory's `.x100/specs/`, written from the log for
/// people to read. The log is the record, so a file that cannot be written loses nothing.
pub(crate) fn write_spec_file(git: &Git, kind: SpecKind, body: &str) {
    let name = match kind {
        SpecKind::Brd => "BRD.md",
        SpecKind::Prd => "PRD.md",
        SpecKind::Add => "ADD.md",
    };
    let dir = git.project_dir().join(".x100").join("specs");
    if let Err(e) =
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(name), body))
    {
        eprintln!("x100: could not write {name}: {e}");
    }
}

/// What starting or stopping a process adds to the call: its reply, and the events that follow
/// the plan's own.
pub(crate) struct Carried {
    pub reply: Option<String>,
    pub events: Vec<ProjectEvent>,
}

/// Starts or stops a process in the agent's sandbox. Blocks: it runs on a blocking thread with the
/// runtime's handle at hand. A start answers with where the process's output goes, and for a port
/// opened on the builder's machine, its address, which becomes the project's preview.
pub(crate) fn carry_out_process(
    ctx: &Arc<ProjectCtx>,
    sandboxes: Option<&Arc<Sandboxes>>,
    requester: Requester,
    task: Option<x100_core::id::TaskId>,
    process: &ProcessPlan,
    settings: &x100_core::settings::DaemonSettings,
) -> Result<Carried, String> {
    let sandboxes = sandboxes.ok_or("this daemon runs no sandboxes")?;
    let runtime = tokio::runtime::Handle::current();
    let agent = requester.agent;
    match process {
        ProcessPlan::Start {
            name,
            command,
            port,
        } => {
            let started = runtime.block_on(sandboxes.start_process(
                requester,
                task,
                name,
                command,
                *port,
                ctx.sandbox_setup().vars().collect(),
                settings,
            ))?;
            runtime.spawn(record_exit(
                Arc::clone(ctx),
                Arc::clone(sandboxes),
                agent,
                task,
                name.clone(),
                started.id,
                started.exit,
            ));
            let mut reply = serde_json::json!({
                "process": name,
                "running": true,
                "output": started.log.display().to_string(),
            });
            let mut events = Vec::new();
            if let Some(exposed) = started.exposed {
                let url = exposed.url();
                reply["address"] = url.clone().into();
                reply["note"] = format!(
                    "The builder reaches port {} of your sandbox at {url}, which is now the \
                     project's preview, until this process ends. Give them that address: \
                     localhost in your sandbox is not reachable from their machine.",
                    exposed.port
                )
                .into();
                events.push(ProjectEvent::PortExposed {
                    agent,
                    name: name.clone(),
                    exposed,
                });
                events.push(ProjectEvent::PreviewSet { url });
            }
            Ok(Carried {
                reply: Some(reply.to_string()),
                events,
            })
        }
        ProcessPlan::Stop { name } => {
            runtime.block_on(sandboxes.stop_process(agent, task, name))?;
            Ok(Carried {
                reply: None,
                events: Vec::new(),
            })
        }
    }
}

/// Records a process that ended by itself, which also closed its port. One that was stopped, or
/// went with its sandbox, is recorded by what ended it. The writer's lock orders this after the
/// start's own events, which the call appends while it holds the lock.
async fn record_exit(
    ctx: Arc<ProjectCtx>,
    sandboxes: Arc<Sandboxes>,
    agent: AgentId,
    task: Option<x100_core::id::TaskId>,
    name: ProcessName,
    id: ProcessId,
    exit: Exit,
) {
    let code = exit.wait().await;
    if !sandboxes.exited(agent, task, &name, id).await {
        return;
    }
    let recorded = blocking(move || {
        ctx.commit(|state, _| {
            // A start whose call failed after the process began was never recorded.
            let started = state
                .agent(agent)
                .is_some_and(|a| a.processes.contains_key(&name));
            let end = ProcessEnd::Exited { code };
            let events = match started {
                true => vec![(
                    Actor::Daemon,
                    ProjectEvent::ProcessStopped { agent, name, end },
                )],
                false => Vec::new(),
            };
            (events, ())
        })
    })
    .await;
    if let Err(e) = recorded {
        eprintln!("x100: a process's end is not in the log: {e}");
    }
}
