//! A project's agents' build output (ADD-29): measured after each turn, and removed from idle
//! agents when the disk runs low. The directories and the rules are in [`crate::buildout`].

use std::collections::HashSet;
use std::sync::Arc;

use x100_core::event::ProjectEvent;
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::sandbox::BuildOutput;

use super::{LiveState, Loop};
use crate::buildout::{self, Refused};
use crate::store::blocking;

impl Loop {
    /// After one of `agent`'s turns: measures its build output, off the project's writer lock,
    /// and records the figure when it changed. One measure per agent runs at a time.
    pub(super) fn measure_builds(&mut self, agent: AgentId) {
        if !self.measuring.insert(agent) {
            return;
        }
        let (shared, ctx) = (Arc::clone(&self.shared), Arc::clone(&self.ctx));
        self.measures.spawn(async move {
            let places = shared.sandboxes.build_places(agent).await;
            let c = Arc::clone(&ctx);
            let found = blocking(move || {
                let mut roots = places.roots;
                if let Some(git) = c.git() {
                    roots.extend(buildout::worktrees(git.project_dir(), agent));
                }
                buildout::measure(&roots)
            })
            .await;
            let at = ctx.clock.now();
            let _ = blocking(move || {
                ctx.commit(|s, _| {
                    let before = s.agent(agent).and_then(|a| a.build_output.as_ref());
                    let same = match before {
                        Some(b) => b.dirs == found.dirs && b.partial == found.partial,
                        None => found.dirs.is_empty(),
                    };
                    if same {
                        return (Vec::new(), ());
                    }
                    let output = BuildOutput {
                        at,
                        dirs: found.dirs,
                        partial: found.partial,
                    };
                    (
                        vec![(
                            Actor::Daemon,
                            ProjectEvent::BuildOutputMeasured { agent, output },
                        )],
                        (),
                    )
                })
            })
            .await;
            agent
        });
    }

    /// The disk is under the daemon's floor and its margin: removes cargo target directories of
    /// this project's agents that are idle or between tasks, largest first, until it is above
    /// again. Never an agent with a live driver mid-turn, one running a process or holding a
    /// build's lock; never anything but a directory cargo marked, inside the agent's own
    /// worktrees, sandbox home and sandbox `/tmp`. Each removal is in the Log.
    pub(super) fn clean_builds(&mut self) {
        if !self.cleaners.is_empty() {
            return;
        }
        let settings = (self.shared.settings)();
        let Some(room) = (self.shared.room)() else {
            return;
        };
        if !buildout::short_of_disk(&settings, room.disk_free) {
            return;
        }
        // An agent with a driver that is not warm is mid-turn, starting or stopping.
        let busy: HashSet<AgentId> = self
            .live
            .iter()
            .filter(|(_, l)| l.state != LiveState::Warm)
            .map(|(slot, _)| slot.0)
            .collect();
        let (shared, ctx) = (Arc::clone(&self.shared), Arc::clone(&self.ctx));
        self.cleaners.spawn(async move {
            // One cleanup at a time on the machine, whichever project's agents it is for.
            let _one = shared.cleaning.lock().await;
            let c = Arc::clone(&ctx);
            let candidates =
                blocking(move || c.store.log.with_state(|s| buildout::idle_targets(s, &busy)))
                    .await;
            for (agent, dir) in candidates {
                // What an earlier removal freed, or another program, may be enough already.
                if (shared.room)().is_none_or(|r| !buildout::short_of_disk(&settings, r.disk_free))
                {
                    break;
                }
                let places = shared.sandboxes.build_places(agent).await;
                let (c, path) = (Arc::clone(&ctx), dir.path.clone());
                let removed = blocking(move || {
                    let mut roots = places.roots;
                    if let Some(git) = c.git() {
                        roots.extend(buildout::worktrees(git.project_dir(), agent));
                    }
                    buildout::remove(&roots, &places.locks, &path)
                })
                .await;
                match removed {
                    Ok(bytes) => {
                        let (c, path) = (Arc::clone(&ctx), dir.path);
                        let _ = blocking(move || {
                            c.commit(|_, _| {
                                (
                                    vec![(
                                        Actor::Daemon,
                                        ProjectEvent::BuildOutputRemoved { agent, path, bytes },
                                    )],
                                    (),
                                )
                            })
                        })
                        .await;
                    }
                    // A build is running, or it is not what it was when measured: left alone.
                    Err(Refused::Building | Refused::NotATarget | Refused::Outside) => {}
                    Err(Refused::Failed(why)) => {
                        eprintln!("x100: could not remove {agent}'s build output: {why}");
                    }
                }
            }
        });
    }
}
