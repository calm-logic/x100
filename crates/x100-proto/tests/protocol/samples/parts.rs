use super::*;

pub(super) fn merge_diff(task: TaskId) -> x100_core::review::MergeDiff {
    use x100_core::review::{
        Changed, DiffLine, FileBody, FileDiff, FileStatus, Hunk, LineKind, MergeDiff,
    };
    MergeDiff {
        task,
        base: CommitId("1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d".into()),
        commit: CommitId("9f2c4e1a7b3d5f6091a2b3c4d5e6f708192a3b4c".into()),
        changed: vec![Changed {
            path: "web/footer.html".into(),
            old_path: None,
            status: FileStatus::Modified,
            added: Some(1),
            removed: Some(1),
            page: 0,
        }],
        files: vec![FileDiff {
            path: "web/footer.html".into(),
            old_path: None,
            status: FileStatus::Modified,
            body: FileBody::Hunks(vec![Hunk {
                old_start: 12,
                new_start: 12,
                header: String::new(),
                lines: vec![
                    DiffLine {
                        kind: LineKind::Removed,
                        old: Some(12),
                        new: None,
                        text: "<a>Home</a>".into(),
                    },
                    DiffLine {
                        kind: LineKind::Added,
                        old: None,
                        new: Some(12),
                        text: "<a>Home</a> <a>About</a>".into(),
                    },
                ],
            }]),
        }],
        page: 0,
        pages: 1,
    }
}

pub(super) fn run_rows() -> Vec<x100_core::fold::RunRow> {
    use x100_core::fold::{NotReusable, RunPhase, RunRow};
    use x100_core::run::{LeaseGrant, LeaseStart, Run, RunPurpose, View};
    let (lead, tech, docs) = (
        id(AgentId::new, 1),
        id(AgentId::new, 2),
        id(AgentId::new, 6),
    );
    let (lead_run, tech_run) = (id(RunId::new, 3), id(RunId::new, 4));
    let (docs_run, docs_again) = (id(RunId::new, 7), id(RunId::new, 8));
    let task = id(TaskId::new, 5);
    let (first, second) = (id(TaskId::new, 9), id(TaskId::new, 10));
    vec![
        RunRow {
            reuse_refused: None,
            run: Run {
                continues: None,
                id: lead_run,
                agent: lead,
                purpose: RunPurpose::Lead,
                task: None,
                parent: None,
            },
            name: "Lead".into(),
            title: "Fernleaf".into(),
            phase: RunPhase::Waiting,
            lease: None,
            opened: at(10),
            active: at(30),
            ended: None,
            spent: Money::from_dollars(2),
        },
        RunRow {
            reuse_refused: Some(NotReusable::Open { run: tech_run }),
            run: Run {
                continues: None,
                id: tech_run,
                agent: tech,
                purpose: RunPurpose::Work,
                task: Some(task),
                parent: Some(lead_run),
            },
            name: "Tech".into(),
            title: "Build the site".into(),
            phase: RunPhase::Working,
            lease: Some(LeaseGrant {
                harness: id(HarnessId::new, 3),
                model: x100_core::harness::ModelName("claude-sonnet-5-5".into()),
                effort: Effort::Medium,
                machine: id(MachineId::new, 12),
                view: View::Headless,
                why: LeaseStart::NewTask { task },
                chosen: Default::default(),
            }),
            opened: at(20),
            active: at(40),
            ended: None,
            spent: Money::from_dollars(1),
        },
        RunRow {
            reuse_refused: Some(NotReusable::Open { run: docs_again }),
            run: Run {
                continues: None,
                id: docs_run,
                agent: docs,
                purpose: RunPurpose::Work,
                task: Some(first),
                parent: Some(tech_run),
            },
            name: "Docs".into(),
            title: "Write the API docs".into(),
            phase: RunPhase::Ended,
            lease: None,
            opened: at(50),
            active: at(60),
            ended: Some(at(60)),
            spent: Money::from_dollars(1),
        },
        RunRow {
            reuse_refused: Some(NotReusable::Open { run: docs_again }),
            run: Run {
                continues: Some(docs_run),
                id: docs_again,
                agent: docs,
                purpose: RunPurpose::Work,
                task: Some(second),
                parent: Some(tech_run),
            },
            name: "Docs".into(),
            title: "Document the new route".into(),
            phase: RunPhase::Working,
            lease: Some(LeaseGrant {
                harness: id(HarnessId::new, 3),
                model: x100_core::harness::ModelName("claude-sonnet-5-5".into()),
                effort: Effort::Low,
                machine: id(MachineId::new, 12),
                view: View::Headless,
                why: LeaseStart::Continued {
                    from: docs_run,
                    why: x100_core::run::NotResumed::NoSession,
                },
                chosen: Default::default(),
            }),
            opened: at(70),
            active: at(80),
            ended: None,
            spent: Money::from_dollars(1),
        },
    ]
}

pub(super) fn thread_info(child: bool) -> ThreadInfo {
    let (agt, drv) = (
        id(AgentId::new, 2),
        x100_core::run::Lease::first(id(x100_core::id::RunId::new, 4)),
    );
    let key = ThreadKey::run(agt, drv.run);
    let run = drv.run;
    ThreadInfo {
        key: if child { key.child("toolu_01") } else { key },
        run: Some(if child {
            RunId::subagent(run, "toolu_01")
        } else {
            run
        }),
        task: Some(id(TaskId::new, 5)),
        harness: Some(id(HarnessId::new, 3)),
        model: Some("claude-sonnet-5-5".into()),
        effort: Some(Effort::Medium),
        started: Some(at(20)),
        ended: child.then(|| at(40)),
        state: if child {
            ThreadState::Ended
        } else {
            ThreadState::Running
        },
        how: child.then(|| "completed".to_owned()),
        entries: if child { 9 } else { 41 },
        capture: Capture::Whole,
        kind: child.then(|| "Explore".to_owned()),
        description: child.then(|| "Find where the log is read".to_owned()),
        terminal: !child,
    }
}
