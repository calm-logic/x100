//! An agent's build output (ADD-29): the daemon's measure after a turn is a fact in the agent's
//! record, a removal takes the directory out of it, and past the daemon's cap the figure says
//! what to clean.

use x100_core::capacity::ByteCount;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, ProjectPart, ProjectState};
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::sandbox::{BuildDir, BuildOutput};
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

    fn measured(&mut self, dirs: &[(&str, u64)]) -> Vec<ProjectPart> {
        let output = BuildOutput {
            at: Timestamp::from_millis(1_900_000_000_000),
            dirs: dirs
                .iter()
                .map(|(path, gib)| BuildDir {
                    path: (*path).into(),
                    bytes: ByteCount::gib(*gib),
                })
                .collect(),
            partial: false,
        };
        self.push(ProjectEvent::BuildOutputMeasured {
            agent: self.agent,
            output,
        })
        .unwrap()
    }

    fn output(&self) -> Option<BuildOutput> {
        self.state.agent(self.agent).unwrap().build_output.clone()
    }
}

#[test]
fn a_measure_is_a_fact_in_the_agents_record_and_the_team_view_shows_it() {
    let mut log = Log::new();
    assert_eq!(
        log.output(),
        None,
        "nothing is known before the first measure"
    );
    let parts = log.measured(&[("/work/target", 12), ("/home/tmp/t/target", 3)]);
    assert!(parts.contains(&ProjectPart::Team), "{parts:?}");
    let out = log.output().unwrap();
    assert_eq!(out.total(), ByteCount::gib(15));
    // The next measure replaces it.
    log.measured(&[("/work/target", 1)]);
    assert_eq!(log.output().unwrap().total(), ByteCount::gib(1));
}

#[test]
fn a_removal_takes_that_directory_out_of_the_figure() {
    let mut log = Log::new();
    log.measured(&[("/work/target", 12), ("/home/tmp/t/target", 3)]);
    log.push(ProjectEvent::BuildOutputRemoved {
        agent: log.agent,
        path: "/work/target".into(),
        bytes: ByteCount::gib(12),
    })
    .unwrap();
    let out = log.output().unwrap();
    assert_eq!(out.dirs.len(), 1);
    assert_eq!(out.total(), ByteCount::gib(3));
}

#[test]
fn a_measure_of_an_agent_not_in_the_project_is_refused() {
    let mut log = Log::new();
    let stranger = AgentId::from_u128(0xdead);
    let err = log
        .push(ProjectEvent::BuildOutputMeasured {
            agent: stranger,
            output: BuildOutput {
                at: Timestamp::from_millis(1),
                dirs: Vec::new(),
                partial: false,
            },
        })
        .unwrap_err();
    assert!(matches!(err, Corrupt::Unknown), "{err:?}");
}

#[test]
fn past_the_cap_the_note_names_each_directory_and_says_to_clean() {
    let mut log = Log::new();
    log.measured(&[("/work/target", 41), ("/home/tmp/t/target", 3)]);
    let out = log.output().unwrap();
    let note = out.over(ByteCount::gib(30)).expect("44 GB is over 30 GB");
    for must in [
        "44.0 GB",
        "30.0 GB",
        "/work/target (41.0 GB)",
        "/home/tmp/t/target (3.0 GB)",
        "cargo clean",
    ] {
        assert!(note.contains(must), "{must} is not in: {note}");
    }
    assert_eq!(
        out.over(ByteCount::gib(44)),
        None,
        "at the cap is not over it"
    );
    assert_eq!(out.over(ByteCount::gib(50)), None);
    assert_eq!(out.over(ByteCount(0)), None, "a cap of 0 limits nothing");
}

#[test]
fn a_walk_that_stopped_at_its_bound_says_the_figure_is_a_least_value() {
    let out = BuildOutput {
        at: Timestamp::from_millis(1),
        dirs: vec![BuildDir {
            path: "/work/target".into(),
            bytes: ByteCount::gib(40),
        }],
        partial: true,
    };
    assert!(out.over(ByteCount::gib(30)).unwrap().contains("at least"));
}
