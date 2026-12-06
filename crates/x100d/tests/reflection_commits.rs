mod common;
#[path = "reflection_commits/rig.rs"]
mod rig;

use rig::*;
use x100_core::event::ProjectEvent;
use x100_core::memory::{SkillName, SkillRef, SkillScope};
use x100_memory::{Memory, Target};

fn shared(name: &str) -> SkillRef {
    SkillRef {
        scope: SkillScope::Shared,
        name: SkillName(name.into()),
    }
}

/// `propose_change` of an edit of a shared skill, tried on the brief.
fn edit_skill(name: &str, line: &str) -> String {
    format!(
        r#"  {{ call = {{ propose_change = {{ memory = {{ signals = ["{{{{input:- fake-small at High effort}}}}"], change = {{ edit_skill = {{ skill = {{ scope = "shared", name = "{name}" }}, body = "{}" }} }} }} }} }}, save = "{name}" }},"#,
        skill_body(name, line)
    )
}

/// `propose_change` of a compaction of the CEO's memory into `notes`, tried with one probe.
fn compaction(notes: &[(&str, &str)], save: &str) -> String {
    let notes: Vec<String> = notes
        .iter()
        .map(|(n, b)| format!(r#"["{n}", "{b}"]"#))
        .collect();
    format!(
        r#"  {{ call = {{ propose_change = {{ memory = {{ signals = ["{{{{input:- fake-small at High effort}}}}"], change = {{ compact_memory = {{ agent = "{{{{pack:Your id}}}}", notes = [{}] }} }} }} }} }}, save = "{save}" }},"#,
        notes.join(", ")
    )
}

const CORRECTION: &str = r#"  { call = { propose_change = { correction = { signals = ["{{input:- fake-small at High effort}}"], agent = "{{pack:Your id}}", note = "deploys", body = "Deploys go through `make ship`, never by hand.", sources = [1] } } }, save = "corrected" },"#;

#[tokio::test(flavor = "multi_thread")]
async fn reflection_commits_corrections_skill_edits_and_compaction() {
    let reflection = [
        CORRECTION.to_owned(),
        edit_skill("executive-summary", "Lead with the answer, in one line."),
        compaction(
            &[
                ("deploys", "Deploys go through `make ship`, never by hand."),
                ("facts", "Host box-7. Lunch at noon."),
            ],
            "compacted",
        ),
    ]
    .join("\n");
    let r = Rig::start("off", &script(&reflection), &[]).await;
    let memory = Memory::new(&r.dir);
    let skills_before = git(
        &r.dir.join(".x100/skills"),
        &["rev-list", "--count", "main"],
    );
    r.reflect().await;

    let events = r.events().await;
    // The correction: the note says what the log says, one commit on the CEO's main branch.
    let corrected = events
        .iter()
        .rev()
        .find_map(|e| match &e.event {
            ProjectEvent::MemoryWritten {
                agent,
                note,
                commit,
            } if *agent == r.ceo && note.0 == "deploys.md" => Some(commit.clone()),
            _ => None,
        })
        .expect("the correction is an event");
    let agent_repo = r.dir.join(".x100/agents").join(r.ceo.to_string());
    assert_eq!(
        git(&agent_repo, &["cat-file", "-t", &corrected.0]),
        "commit"
    );

    // The skill edit is on main as one commit, its version raised.
    let summary = shared(x100_memory::EXECUTIVE_SUMMARY);
    let (skill_commit, version) = events
        .iter()
        .rev()
        .find_map(|e| match &e.event {
            ProjectEvent::SkillCommitted {
                skill,
                version,
                commit,
            } if *skill == summary => Some((commit.clone(), *version)),
            _ => None,
        })
        .expect("the skill change is an event");
    assert_eq!(version.0, 2, "the built-in was version 1");
    let skills_repo = r.dir.join(".x100/skills");
    assert_eq!(git(&skills_repo, &["rev-parse", "main"]), skill_commit.0);
    assert_eq!(
        git(&skills_repo, &["rev-list", "--count", "main"])
            .parse::<u32>()
            .unwrap(),
        skills_before.parse::<u32>().unwrap() + 1
    );
    let text = memory.skill(&summary, &Target::Main).unwrap().text;
    assert!(
        text.contains("Lead with the answer, in one line."),
        "{text}"
    );

    // The compaction is one commit too, and the memory holds exactly what it named.
    let compact_commit = events
        .iter()
        .find_map(|e| match &e.event {
            ProjectEvent::MemoryCompacted { agent, commit } if *agent == r.ceo => {
                Some(commit.clone())
            }
            _ => None,
        })
        .expect("the compaction is an event");
    assert_eq!(git(&agent_repo, &["rev-parse", "main"]), compact_commit.0);
    let mut names: Vec<String> = memory
        .notes(r.ceo)
        .unwrap()
        .into_iter()
        .map(|n| n.name.0)
        .collect();
    names.sort();
    assert_eq!(names, ["deploys.md", "facts.md"]);
    assert!(
        memory
            .branches(SkillScope::Agent(r.ceo))
            .unwrap()
            .is_empty()
    );
}
