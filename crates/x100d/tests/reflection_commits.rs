mod common;
#[path = "reflection_commits/rig.rs"]
mod rig;

use rig::*;
use x100_core::event::ProjectEvent;
use x100_core::skill::{SkillName, SkillOrigin, SkillScope};
use x100_skills::Skills;

fn edit_skill(name: &str, line: &str) -> String {
    format!(
        r#"  {{ call = {{ propose_change = {{ skill = {{ change = {{ edit_skill = {{ name = "{name}", body = "{}" }} }} }} }} }}, save = "{name}" }},"#,
        skill_body(name, line)
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn reflection_commits_project_skill_edits_without_modifying_library() {
    let reflection = edit_skill("executive-summary", "Lead with the answer, in one line.");
    let r = Rig::start("off", &script(&reflection), &[]).await;
    let library_repo = r._env.data.join("skills");
    let lib_head_before = git(&library_repo, &["rev-parse", "main"]);
    r.reflect().await;

    let events = r.events().await;
    let summary = SkillName(x100_skills::EXECUTIVE_SUMMARY.into());
    let (skill_commit, version) = events
        .iter()
        .rev()
        .find_map(|e| match &e.event {
            ProjectEvent::SkillCommitted {
                scope: SkillScope::Project,
                skill,
                version,
                commit,
            } if *skill == summary => Some((commit.clone(), *version)),
            _ => None,
        })
        .expect("the project skill change is an event");
    assert_eq!(version.0, 2);

    let project_skills_repo = r
        ._env
        .data
        .join("projects")
        .join(r.project.to_string())
        .join("skills");
    assert_eq!(
        git(&project_skills_repo, &["rev-parse", "main"]),
        skill_commit.0
    );
    assert_eq!(
        git(&library_repo, &["rev-parse", "main"]),
        lib_head_before,
        "reflection writes project scope and leaves the library unchanged"
    );

    let skills = Skills::for_project(
        &r._env.data,
        &r._env.data.join("projects").join(r.project.to_string()),
    );
    let resolved = skills.resolve(&summary).unwrap();
    assert_eq!(resolved.origin, SkillOrigin::Project);
    assert_eq!(resolved.shadows, Some(SkillOrigin::Library));
    assert!(
        resolved
            .text
            .contains("Lead with the answer, in one line."),
        "{}",
        resolved.text
    );
}
