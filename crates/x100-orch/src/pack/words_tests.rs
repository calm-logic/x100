use std::path::{Path, PathBuf};

use x100_core::after_merge::AfterMergeOutcome;
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, InboxItemId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::run::{Failure, PlannedReason};
use x100_core::testing::{Fernleaf, fernleaf};

use super::{guide, items, why};
use crate::tools::Tool;

const SOURCES: [(&str, &[&str]); 3] = [
    (
        "x100-orch",
        &["connection", "control.rs", "lib.rs", "route.rs", "turns.rs"],
    ),
    ("x100-gate", &["triage.rs"]),
    ("x100-core", &["fold/mod.rs", "inbox.rs", "verify"]),
];

fn says_a_turn_or_the_old_tool(text: &str) -> bool {
    let words = text.split(|c: char| !c.is_alphanumeric() && c != '_');
    words
        .map(str::to_lowercase)
        .any(|w| w == "turn" || w == "turns")
        || text.contains("`post`")
        || text.contains("__post")
}

fn files(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, extension, out);
        } else if path.extension().is_some_and(|e| e == extension) {
            out.push(path);
        }
    }
}

fn sentences(source: &str) -> Vec<String> {
    let shipped = source.split("#[cfg(test)]\nmod ").next().unwrap();
    let plain = shipped
        .replace("\\\\", "")
        .replace("\\\"", "'")
        .replace("'\"'", "");
    plain
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|s| s.trim().contains(' '))
        .map(str::to_owned)
        .collect()
}

fn inbox(f: &Fernleaf) -> Vec<InboxItem> {
    let failure = || Failure::StreamBroke;
    let nudge = |turns| InboxItem::Nudge { task: f.api, turns };
    let cut_off = |redoing| InboxItem::TurnFailed {
        task: Some(f.api),
        failure: failure(),
        redoing,
    };
    vec![
        InboxItem::Task { task: f.api },
        InboxItem::Report { task: f.api },
        InboxItem::Raised { task: f.api },
        InboxItem::Stopped { task: f.api },
        InboxItem::LookAgain {
            task: f.api,
            note: "It is there now.".into(),
        },
        InboxItem::NotMerged {
            task: f.api,
            why: "It conflicts.".into(),
        },
        InboxItem::CouldNotStart {
            agent: f.backend,
            task: f.api,
            failure: failure(),
        },
        InboxItem::AfterMergeFailed {
            commit: CommitId("c".repeat(40)),
            outcome: AfterMergeOutcome::Failed { exit: Some(1) },
            output: "It stopped.".into(),
        },
        InboxItem::Unanswered {
            messages: vec![],
            turns: 2,
        },
        nudge(1),
        nudge(3),
        cut_off(vec![]),
        cut_off(vec![InboxItemId::from_u128(1)]),
        InboxItem::TurnFailed {
            task: None,
            failure: Failure::DaemonRestarted,
            redoing: vec![],
        },
    ]
}

fn of_the_source(package: &Path, not_for_agents: &[&str]) -> Vec<(String, String)> {
    let src = package.join("src");
    let mut sources = Vec::new();
    files(&src, "rs", &mut sources);
    assert!(!sources.is_empty(), "{} has no source", src.display());
    let mut texts = Vec::new();
    for path in sources {
        let name = path
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if name.contains("test") || not_for_agents.iter().any(|n| name.starts_with(n)) {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        texts.extend(sentences(&source).into_iter().map(|s| (name.clone(), s)));
    }
    texts
}

fn read_by_agents() -> Vec<(String, String)> {
    let mut texts = Vec::new();
    for specs in [true, false] {
        for agents in x100_core::review::AgentsReview::ALL {
            for (role, guide) in [
                ("project lead", guide::guide(true, specs, agents)),
                ("agent", guide::guide(false, specs, agents)),
                ("final reviewer", guide::final_review(true, false, agents)),
            ] {
                texts.push((format!("the {role}'s guide"), guide));
            }
        }
        texts.push(("the reviewer's guide".into(), guide::review_guide(specs)));
    }
    for tool in Tool::ALL {
        let schema = crate::tools::schema::schema(tool).to_string();
        texts.push((
            tool.name().into(),
            format!("{} {schema}", tool.description()),
        ));
    }
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let packs: [AgentId; 3] = [f.lead, f.tech, f.backend];
    for agent in packs {
        for item in inbox(&f) {
            let told = items::describe(&state, agent, &item);
            texts.push((format!("{item:?}"), told));
        }
    }
    let task = Some(TaskId::from_u128(1));
    for reason in [PlannedReason::ContextFull, PlannedReason::EffortChanged] {
        texts.push(("a handoff".into(), why::last_turn(reason, task)));
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for (package, not_for_agents) in SOURCES {
        texts.extend(of_the_source(
            &root.join("..").join(package),
            not_for_agents,
        ));
    }
    let mut skills = Vec::new();
    files(&root.join("../x100-skills/skills"), "md", &mut skills);
    assert!(!skills.is_empty());
    for path in skills {
        let text = std::fs::read_to_string(&path).unwrap();
        texts.push((path.display().to_string(), text));
    }
    texts
}

#[test]
fn nothing_an_agent_reads_mentions_turns_or_a_post_tool() {
    let texts = read_by_agents();
    assert!(texts.len() > 1_000, "{}", texts.len());
    let bad: Vec<_> = texts
        .iter()
        .filter(|(_, text)| says_a_turn_or_the_old_tool(text))
        .collect();
    assert!(bad.is_empty(), "{} texts: {bad:#?}", bad.len());
}

#[test]
fn the_check_tells_a_turn_from_a_return() {
    assert!(says_a_turn_or_the_old_tool("Then end the turn."));
    assert!(says_a_turn_or_the_old_tool("Say so with `post`."));
    assert!(!says_a_turn_or_the_old_tool(
        "Returns the id; returned work."
    ));
}
