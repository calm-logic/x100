use std::collections::HashSet;
use std::sync::Arc;

use x100_core::agent::AgentState;
use x100_core::event::ProjectEvent;
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::sandbox::BuildOutput;

use super::{LiveState, Loop};
use crate::buildout::{self, Refused};
use crate::store::blocking;

impl Loop {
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
                    roots.extend(git.worktrees_of(agent));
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

    pub(super) fn begin_turn(&mut self, agent: AgentId) -> bool {
        let ok = self.gate.begin_turn(agent);
        if !ok {
            self.waiting_for_removal.insert(agent);
        }
        ok
    }

    pub(super) fn publish_busy(&self) {
        self.gate.publish(
            self.pool
                .live
                .iter()
                .filter(|(_, l)| l.state != LiveState::Warm)
                .map(|(slot, _)| slot.0)
                .collect(),
        );
    }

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
        let busy: HashSet<AgentId> = self
            .pool
            .live
            .iter()
            .filter(|(_, l)| l.state != LiveState::Warm)
            .map(|(slot, _)| slot.0)
            .collect();
        let (shared, ctx) = (Arc::clone(&self.shared), Arc::clone(&self.ctx));
        let (gate, kept) = (Arc::clone(&self.gate), Arc::clone(&self.kept));
        self.cleaners.spawn(async move {
            let _one = shared.cleaning.lock().await;
            let c = Arc::clone(&ctx);
            let candidates =
                blocking(move || c.store.log.with_state(|s| buildout::idle_targets(s, &busy)))
                    .await;
            let mut not_idle = HashSet::new();
            for (agent, dir) in candidates {
                if not_idle.contains(&agent) {
                    continue;
                }
                if (shared.room)().is_none_or(|r| !buildout::short_of_disk(&settings, r.disk_free))
                {
                    break;
                }
                let places = shared.sandboxes.build_places(agent).await;
                let (c, path, g) = (Arc::clone(&ctx), dir.path.clone(), Arc::clone(&gate));
                let removed = blocking(move || {
                    let mut roots = places.roots;
                    let mut worktrees = Vec::new();
                    if let Some(git) = c.git() {
                        worktrees = git.worktrees_of(agent);
                        roots.extend(worktrees.iter().cloned());
                    }
                    let own = buildout::Own {
                        roots: &roots,
                        worktrees: &worktrees,
                        locks: &places.locks,
                    };
                    buildout::remove(&own, &path, || {
                        let claim = g.claim(agent)?;
                        c.store
                            .log
                            .with_state(|s| {
                                s.agent(agent).is_some_and(|a| {
                                    a.state != AgentState::Working && a.processes.is_empty()
                                })
                            })
                            .then_some(claim)
                    })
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
                    Err(Refused::Failed(why)) => {
                        eprintln!("x100: could not remove {agent}'s build output: {why}");
                    }
                    Err(Refused::Building) => {}
                    Err(refused) => {
                        if matches!(refused, Refused::NotIdle) {
                            not_idle.insert(agent);
                        }
                        let Some(why) = refused.reason() else {
                            continue;
                        };
                        let first =
                            kept.lock()
                                .expect("kept lock")
                                .insert((agent, dir.path.clone(), why));
                        if first {
                            let (c, path) = (Arc::clone(&ctx), dir.path);
                            let _ = blocking(move || {
                                c.commit(|_, _| {
                                    (
                                        vec![(
                                            Actor::Daemon,
                                            ProjectEvent::BuildOutputKept {
                                                agent,
                                                path,
                                                why: why.to_owned(),
                                            },
                                        )],
                                        (),
                                    )
                                })
                            })
                            .await;
                        }
                    }
                }
            }
        });
    }
}
