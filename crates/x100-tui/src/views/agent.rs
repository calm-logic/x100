use x100_client::words;
use x100_core::git::CommitId;
use x100_core::id::AgentId;
use x100_core::skill::{SkillOrigin, SkillScope};
use x100_proto::Skills;

use super::Ctx;
use crate::page::{BOLD, DIM, GOOD, Page, Target, WARN, span, spans};

fn short_rev(rev: &CommitId) -> &str {
    let end = rev.0.len().min(7);
    &rev.0[..end]
}

fn origin_name(origin: SkillOrigin) -> &'static str {
    match origin {
        SkillOrigin::Project => "project",
        SkillOrigin::Library => "library",
        SkillOrigin::Shipped => "shipped",
    }
}

pub fn skills(c: &Ctx, loaded: &Option<Result<Skills, String>>) -> Page {
    let mut page = Page::new();
    match loaded {
        None => {
            page.styled("Reading skills…", DIM);
        }
        Some(Err(e)) => {
            page.text(format!("Skills could not be read: {e}"));
        }
        Some(Ok(s)) if s.skills.is_empty() => {
            page.text("No skills yet. n writes one.");
        }
        Some(Ok(s)) => {
            page.styled("n writes a new skill. e rewrites the selected one.", DIM);
            page.blank();
            let project: Vec<_> = s
                .skills
                .iter()
                .filter(|k| k.origin == SkillOrigin::Project)
                .collect();
            let library: Vec<_> = s
                .skills
                .iter()
                .filter(|k| k.origin != SkillOrigin::Project)
                .collect();
            for (heading, items, scope) in [
                ("Project skills", project, SkillScope::Project),
                ("Library skills", library, SkillScope::Library),
            ] {
                if items.is_empty() {
                    continue;
                }
                page.heading(heading);
                for k in items {
                    let mut meta = vec![format!("version {}", k.version.0)];
                    if let Some(shadowed) = k.shadows {
                        meta.push(format!("shadows {}", origin_name(shadowed)));
                    }
                    if let Some(rev) = &k.revision {
                        meta.push(short_rev(rev).to_owned());
                    }
                    page.row(
                        spans(vec![span(
                            format!("  {} · {}", k.name.0, meta.join(" · ")),
                            BOLD,
                        )]),
                        Target::Skill(scope, k.name.clone()),
                    );
                    page.paragraph(&k.description, "    ", c.width);
                }
                page.blank();
            }
        }
    }
    page
}

pub fn events(c: &Ctx, agent: AgentId) -> Page {
    let mut page = Page::new();
    let mine: Vec<_> =
        c.p.signals()
            .iter()
            .rev()
            .filter(|s| s.agent == Some(agent))
            .collect();
    if mine.is_empty() {
        page.text("No events about its work yet.");
        return page;
    }
    let good = mine.iter().filter(|s| s.kind.good()).count();
    page.styled(
        format!(
            "{} went badly and {good} went well. Reflection reads these.",
            mine.len() - good
        ),
        DIM,
    );
    page.blank();
    for s in mine {
        let style = if s.kind.good() { GOOD } else { WARN };
        let mut line = vec![span(format!("{} ", words::signal(s)), style)];
        if let Some(t) = s.task.and_then(|t| c.p.task(t)) {
            line.push(span(format!("· {}", t.task.title), DIM));
        }
        page.line(spans(line));
    }
    page
}

#[cfg(test)]
mod tests {
    use x100_core::fold::{DaemonState, ProjectState};
    use x100_core::git::CommitId;
    use x100_core::skill::{SkillName, SkillOrigin, SkillVersion};
    use x100_proto::SkillInfo;

    use super::*;

    fn ctx<'a>(p: &'a ProjectState, d: &'a DaemonState) -> Ctx<'a> {
        Ctx {
            p,
            d,
            width: 80,
            colours: crate::look::Colours::Basic,
        }
    }

    #[test]
    fn skills_are_grouped_by_project_and_library_with_revision_and_shadowing() {
        let (p, d) = (ProjectState::default(), DaemonState::default());
        let skill = |origin, shadows, name: &str, version, rev: &str| SkillInfo {
            name: SkillName(name.into()),
            origin,
            version: SkillVersion(version),
            revision: Some(CommitId(rev.into())),
            shadows,
            shadowed: false,
            description: format!("When to use {name}"),
            body: String::new(),
            assets_path: None,
        };
        let list = Skills {
            skills: vec![
                skill(
                    SkillOrigin::Library,
                    None,
                    "deploy",
                    3,
                    "abcdef1234567890",
                ),
                skill(
                    SkillOrigin::Project,
                    Some(SkillOrigin::Library),
                    "triage",
                    2,
                    "1234567890abcdef",
                ),
            ],
        };
        let text = super::skills(&ctx(&p, &d), &Some(Ok(list))).plain();
        let proj = text
            .find("triage · version 2 · shadows library · 1234567")
            .expect("project override");
        let lib = text
            .find("deploy · version 3 · abcdef1")
            .expect("library skill");
        assert!(proj < lib, "project skills come first:\n{text}");
        assert!(text.contains("When to use deploy"), "{text}");

        let failed = super::skills(&ctx(&p, &d), &Some(Err("no repository".into()))).plain();
        assert!(
            failed.contains("Skills could not be read: no repository"),
            "{failed}"
        );
    }

    #[test]
    fn a_steering_comment_shows_on_the_agents_page() {
        use x100_core::comment::{Comment, Target};
        use x100_core::event::{Envelope, ProjectEvent, Seq};
        use x100_core::id::CommentId;
        use x100_core::party::{Actor, Party};
        let f = x100_core::testing::fernleaf();
        let mut p = ProjectState::fold(&f.log).expect("the scenario folds");
        let seq = Seq(p.seq().unwrap().0 + 1);
        p.apply(&Envelope {
            seq,
            at: f.log.last().unwrap().at,
            by: Actor::Builder,
            event: ProjectEvent::Commented(Comment {
                id: CommentId::from_u128(955),
                on: Target::Task(f.site),
                by: Party::Builder,
                body: "The hero image is too tall.".into(),
                in_reply_to: None,
                at: None,
                mentions: vec![],
                evidence: vec![],
                stop: false,
            }),
        })
        .expect("the comment folds");
        let owner = p.task_owner(f.site).unwrap();
        let d = DaemonState::default();
        let text = events(&ctx(&p, &d), owner).plain();
        assert!(
            text.contains(&format!(
                "#{} a steering comment from the builder, weak: The hero image is too tall.",
                seq.0
            )),
            "{text}"
        );
    }
}
