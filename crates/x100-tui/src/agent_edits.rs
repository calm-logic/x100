use x100_core::git::CommitId;
use x100_core::id::{AgentId, ProjectId};
use x100_core::skill::{SkillName, SkillScope};

use crate::app::{App, Then};
use crate::msg::Msg;

#[derive(Debug, Clone)]
pub enum SkillAsked {
    Name(AgentId),
    Scope {
        agent: AgentId,
        name: String,
    },
    About {
        agent: AgentId,
        scope: SkillScope,
        name: SkillName,
        base_revision: Option<CommitId>,
    },
    Text {
        agent: AgentId,
        scope: SkillScope,
        name: SkillName,
        base_revision: Option<CommitId>,
        about: String,
    },
}

impl App {
    pub(crate) fn ask_new_skill(&mut self, agent: AgentId) {
        self.ask(
            "Name of the skill, such as deploy",
            Then::Agent(SkillAsked::Name(agent)),
        );
    }

    pub(crate) fn ask_edit_skill(&mut self, agent: AgentId, scope: SkillScope, name: SkillName) {
        let (about, base_revision) = self
            .skill_entry(agent, &name)
            .map(|(about, _, rev)| (about, rev))
            .unwrap_or_default();
        self.ask_with(
            &format!("When to use {}", name.0),
            Then::Agent(SkillAsked::About {
                agent,
                scope,
                name,
                base_revision,
            }),
            &about,
        );
    }

    fn skill_entry(
        &self,
        agent: AgentId,
        name: &SkillName,
    ) -> Option<(String, String, Option<CommitId>)> {
        let a = self
            .project_ui()?
            .agent
            .as_ref()
            .filter(|a| a.id == agent)?;
        let k = a
            .skills
            .as_ref()?
            .as_ref()
            .ok()?
            .skills
            .iter()
            .find(|k| k.name == *name)?;
        Some((
            k.description.clone(),
            instructions(&k.body).to_owned(),
            k.revision.clone(),
        ))
    }

    pub(crate) fn agent_answered(&mut self, project: ProjectId, asked: SkillAsked, text: String) {
        match asked {
            SkillAsked::Name(_) if text.is_empty() => {}
            SkillAsked::Name(agent) => self.ask(
                "Only for this project, or in the shared library? (p/l)",
                Then::Agent(SkillAsked::Scope { agent, name: text }),
            ),
            SkillAsked::Scope { agent, name } => {
                let scope = match text.to_ascii_lowercase().as_str() {
                    "p" | "project" => SkillScope::Project,
                    "l" | "library" => SkillScope::Library,
                    _ => return self.fail("Answer p for this project, or l for the library"),
                };
                let name = SkillName(name);
                self.ask(
                    &format!("When to use {}", name.0),
                    Then::Agent(SkillAsked::About {
                        agent,
                        scope,
                        name,
                        base_revision: None,
                    }),
                );
            }
            SkillAsked::About { .. } if text.is_empty() => self.fail("A skill says when to use it"),
            SkillAsked::About {
                agent,
                scope,
                name,
                base_revision,
            } => {
                let body = self
                    .skill_entry(agent, &name)
                    .map(|(_, body, _)| body)
                    .unwrap_or_default();
                self.ask_with(
                    "What it says (Alt-Enter starts a new line)",
                    Then::Agent(SkillAsked::Text {
                        agent,
                        scope,
                        name,
                        base_revision,
                        about: text,
                    }),
                    &body,
                );
            }
            SkillAsked::Text {
                agent,
                scope,
                name,
                base_revision,
                about,
            } => self.write_skill(project, agent, scope, name, base_revision, &about, &text),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn write_skill(
        &mut self,
        project: ProjectId,
        agent: AgentId,
        scope: SkillScope,
        name: SkillName,
        base_revision: Option<CommitId>,
        about: &str,
        body: &str,
    ) {
        let text = skill_md(&name.0, about, body);
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let label = name.0.clone();
            let notice = match client
                .write_skill(Some(project), scope, name, text, base_revision)
                .await
            {
                Ok(w) => format!("Wrote the skill {label}, version {}", w.version.0),
                Err(e) => format!("! {e}"),
            };
            let result = client.list_skills(Some(project), None).await;
            let _ = tx.send(Msg::Skills { agent, result });
            let _ = tx.send(Msg::Notice(notice));
        });
    }
}

pub fn skill_md(name: &str, about: &str, body: &str) -> String {
    let about = about.split_whitespace().collect::<Vec<_>>().join(" ");
    format!(
        "---\nname: {name}\ndescription: {about}\n---\n\n{}\n",
        body.trim_end()
    )
}

pub fn instructions(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---\n") else {
        return text.trim();
    };
    match rest.find("\n---") {
        Some(end) => {
            let after = &rest[end + 4..];
            after.trim()
        }
        None => text.trim(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_is_written_with_its_front_matter_and_read_back_without_it() {
        let text = skill_md(
            "deploy",
            "How to\ndeploy  it.",
            "Run `make ship`.\nThen look.\n",
        );
        assert_eq!(
            text,
            "---\nname: deploy\ndescription: How to deploy it.\n---\n\nRun `make ship`.\nThen look.\n"
        );
        let stored = "---\nname: deploy\ndescription: How to deploy it.\nversion: 3\n---\n\nRun `make ship`.\nThen look.\n";
        assert_eq!(instructions(stored), "Run `make ship`.\nThen look.");
        assert_eq!(instructions("no front matter"), "no front matter");
    }
}
