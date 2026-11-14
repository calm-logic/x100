//! A process's port opened on the builder's machine: the fold keeps where it is while the process
//! runs, and the process's end, whatever ended it, takes the project's preview with it when the
//! preview is that address.

use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, ProjectPart, ProjectState};
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::process::{Exposed, Process, ProcessEnd, ProcessName};
use x100_core::testing::fernleaf;
use x100_core::time::Timestamp;

struct Log {
    state: ProjectState,
    next: u64,
    agent: AgentId,
}

impl Log {
    fn new() -> Log {
        let f = fernleaf();
        Log {
            state: ProjectState::fold(&f.log).expect("the scenario folds"),
            next: f.log.len() as u64 + 1,
            agent: f.frontend,
        }
    }

    fn push(&mut self, event: ProjectEvent) -> Result<Vec<ProjectPart>, Corrupt> {
        let e = Envelope {
            seq: Seq(self.next),
            at: Timestamp::from_millis(1_900_000_000_000 + self.next * 1_000),
            by: Actor::Daemon,
            event,
        };
        let changed = self.state.apply(&e).map_err(|e| e.cause)?;
        self.next += 1;
        Ok(changed.parts.into_iter().collect())
    }

    fn start(&mut self, name: &str) {
        self.push(ProjectEvent::ProcessStarted(Process {
            agent: self.agent,
            name: ProcessName(name.into()),
            command: "npm run dev".into(),
        }))
        .unwrap();
    }

    fn expose(&mut self, name: &str, host_port: u16) -> Exposed {
        let exposed = Exposed {
            port: 5173,
            address: ([127, 0, 0, 1], host_port).into(),
        };
        self.push(ProjectEvent::PortExposed {
            agent: self.agent,
            name: ProcessName(name.into()),
            exposed,
        })
        .unwrap();
        exposed
    }

    fn preview(&mut self, url: &str) {
        self.push(ProjectEvent::PreviewSet { url: url.into() })
            .unwrap();
    }

    fn stop(&mut self, name: &str, end: ProcessEnd) -> Vec<ProjectPart> {
        self.push(ProjectEvent::ProcessStopped {
            agent: self.agent,
            name: ProcessName(name.into()),
            end,
        })
        .unwrap()
    }

    fn shown(&self) -> Option<&str> {
        self.state.project().unwrap().preview.as_deref()
    }
}

#[test]
fn the_preview_at_an_exposed_port_goes_when_its_process_ends_however_it_ends() {
    for end in [
        ProcessEnd::Stopped,
        ProcessEnd::Exited { code: Some(0) },
        ProcessEnd::SandboxDestroyed,
    ] {
        let mut log = Log::new();
        log.start("web");
        let exposed = log.expose("web", 41234);
        log.preview(&exposed.url());
        let running = &log.state.agent(log.agent).unwrap().processes;
        assert_eq!(running[&ProcessName("web".into())].exposed, Some(exposed));
        assert_eq!(log.shown(), Some("http://127.0.0.1:41234"));
        let changed = log.stop("web", end);
        assert_eq!(log.shown(), None, "{end:?}");
        assert!(changed.contains(&ProjectPart::Preview));
    }
}

#[test]
fn a_preview_elsewhere_stays_when_an_exposed_process_ends() {
    let mut log = Log::new();
    log.start("api");
    log.expose("api", 41000);
    log.start("web");
    let web = log.expose("web", 41001);
    // A page under the address counts as the address; another port does not.
    log.preview(&format!("{}/app/", web.url()));
    let changed = log.stop("api", ProcessEnd::Stopped);
    assert_eq!(log.shown(), Some("http://127.0.0.1:41001/app/"));
    assert!(!changed.contains(&ProjectPart::Preview));
    log.preview("http://127.0.0.1:410011");
    log.stop("web", ProcessEnd::Stopped);
    assert_eq!(log.shown(), Some("http://127.0.0.1:410011"));
}

#[test]
fn a_port_is_exposed_once_and_only_for_a_running_process() {
    let mut log = Log::new();
    let exposed = Exposed {
        port: 5173,
        address: ([127, 0, 0, 1], 41234).into(),
    };
    let expose = |agent| ProjectEvent::PortExposed {
        agent,
        name: ProcessName("web".into()),
        exposed,
    };
    assert!(matches!(log.push(expose(log.agent)), Err(Corrupt::Unknown)));
    log.start("web");
    log.push(expose(log.agent)).unwrap();
    assert!(matches!(
        log.push(expose(log.agent)),
        Err(Corrupt::Duplicate)
    ));
}
