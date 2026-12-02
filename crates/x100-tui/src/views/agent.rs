//! The pages of an agent beside its output: its notes, its skills and the trials about them.

use x100_client::memory::{memory_history, memory_view};
use x100_client::wording::Names;
use x100_client::words;
use x100_core::id::AgentId;
use x100_core::memory::SkillScope;
use x100_proto::Skills;

use super::Ctx;
use super::settings::{trial_change, trial_state};
use crate::app::MemoryRead;
use crate::page::{BOLD, DIM, GOOD, Page, Target, WARN, span, spans};

/// The agent's memory as two separate sections, long-term notes first and the scratchpad after,
/// each with its history, as `x100_client::memory` lays them out.
pub fn memories(c: &Ctx, loaded: &Option<Result<MemoryRead, String>>) -> Page {
    let mut page = Page::new();
    let read = match loaded {
        None => {
            page.styled("Reading its memory…", DIM);
            return page;
        }
        Some(Err(e)) => {
            page.text(format!("Its memory could not be read: {e}"));
            return page;
        }
        Some(Ok(read)) => read,
    };
    let files = Default::default();
    let names = Names {
        project: c.p,
        daemon: c.d,
        files: &files,
    };
    let view = memory_view(&read.memories).with_history(memory_history(
        &read.events,
        read.agent,
        &names,
        read.partial,
    ));
    for section in view.sections() {
        page.styled(section.title.to_uppercase(), BOLD);
        page.styled(section.hint, DIM);
        if let Some(usage) = &section.usage {
            page.styled(usage.clone(), DIM);
        }
        page.blank();
        if section.rows.is_empty() {
            page.text(section.empty);
            page.blank();
        }
        for r in &section.rows {
            page.styled(format!("{} · {}", r.name, r.detail), BOLD);
            for line in r.body.lines() {
                page.paragraph(line, "  ", c.width);
            }
            page.blank();
        }
        page.heading("History");
        if section.history.is_empty() {
            page.text(section.history_empty);
        }
        for h in &section.history {
            page.paragraph(
                &format!("#{} {} {}: {}", h.seq.0, h.at, h.who, h.text),
                "  ",
                c.width,
            );
        }
        page.blank();
    }
    if let Some(note) = view.history_note() {
        page.styled(note, DIM);
    }
    page
}

pub fn skills(c: &Ctx, agent: AgentId, loaded: &Option<Result<Skills, String>>) -> Page {
    let mut page = Page::new();
    match loaded {
        None => {
            page.styled("Reading its skills…", DIM);
        }
        Some(Err(e)) => {
            page.text(format!("Its skills could not be read: {e}"));
        }
        Some(Ok(s)) if s.skills.is_empty() => {
            page.text("No skills yet. n writes one.");
        }
        Some(Ok(s)) => {
            page.styled("n writes a new skill. e rewrites the selected one.", DIM);
            page.blank();
            for scope in [SkillScope::Agent(agent), SkillScope::Shared] {
                let mine: Vec<_> = s.skills.iter().filter(|k| k.skill.scope == scope).collect();
                if mine.is_empty() {
                    continue;
                }
                page.heading(match scope {
                    SkillScope::Shared => "Shared skills",
                    SkillScope::Agent(_) => "Its own skills",
                });
                for k in mine {
                    page.row(
                        spans(vec![span(
                            format!("  {} · version {}", k.skill.name.0, k.version.0),
                            BOLD,
                        )]),
                        Target::Skill(k.skill.clone()),
                    );
                    page.paragraph(&k.description, "    ", c.width);
                }
                page.blank();
            }
        }
    }
    page
}

pub fn trials(c: &Ctx, agent: AgentId) -> Page {
    let mut page = Page::new();
    let mut any = false;
    for t in c.p.trials_about(agent) {
        any = true;
        page.styled(
            format!(
                "{} · {}",
                trial_change(c, &t.trial.change),
                trial_state(t.state)
            ),
            BOLD,
        );
        if let Some(why) = &t.why {
            page.paragraph(why, "  ", c.width);
        }
    }
    if !any {
        page.text("No trial is about its skills or notes.");
    }
    page
}

/// The signals on the agent's work, newest first: what went well and badly, from the log.
pub fn signals(c: &Ctx, agent: AgentId) -> Page {
    let mut page = Page::new();
    let mine: Vec<_> =
        c.p.signals()
            .iter()
            .rev()
            .filter(|s| s.agent == Some(agent))
            .collect();
    if mine.is_empty() {
        page.text("Nothing has been signalled about its work yet.");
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
    use x100_core::memory::{NoteName, SkillName, SkillRef, SkillVersion};
    use x100_core::scratchpad::ScratchId;
    use x100_core::time::Timestamp;
    use x100_proto::{Memories, MemoryNote, ScratchNote, SkillInfo};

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
    fn notes_and_skills_are_listed_with_what_the_daemon_read() {
        let (p, d) = (ProjectState::default(), DaemonState::default());
        let agent = AgentId::from_u128(7);
        let read = MemoryRead {
            agent,
            memories: Memories {
                notes: vec![MemoryNote {
                    name: NoteName("Deploys".into()),
                    commit: CommitId("0123456789abcdef0123456789abcdef01234567".into()),
                    written: Timestamp::from_millis(1_794_387_600_000),
                    sources: vec![],
                    body: "Deploys go through `make ship`.\n\nNever by hand.".into(),
                }],
                scratchpad: vec![ScratchNote {
                    id: ScratchId(3),
                    text: "make ship needs the VPN".into(),
                    written: Timestamp::from_millis(1_794_387_600_000),
                    touched: Timestamp::from_millis(1_794_387_600_000),
                    expires: Some(Timestamp::from_millis(1_794_992_400_000)),
                    source: x100_core::event::Seq(77),
                }],
            },
            events: Vec::new(),
            partial: false,
        };
        let text = memories(&ctx(&p, &d), &Some(Ok(read))).plain();
        let long = text.find("LONG-TERM MEMORY").expect("the notes' section");
        let short = text
            .find("SHORT-TERM SCRATCHPAD")
            .expect("the scratchpad's");
        assert!(long < short, "{text}");
        assert!(text.contains("Deploys · written 11 Nov 09:00:00"), "{text}");
        assert!(text.contains("  Deploys go through `make ship`."), "{text}");
        assert!(text.contains("  Never by hand."), "{text}");
        // The scratchpad's entry is in its own section, with its bounds and its expiry.
        assert!(
            text[short..].contains("Entry 3 · written 11 Nov 09:00:00"),
            "{text}"
        );
        assert!(text[short..].contains("expires 18 Nov 09:00:00"), "{text}");
        assert!(
            text[short..].contains("1 of 24 entries, 23 of 8000 characters"),
            "{text}"
        );
        assert!(
            text[short..].contains("  make ship needs the VPN"),
            "{text}"
        );
        assert!(!text[..short].contains("make ship needs the VPN"), "{text}");
        assert!(!text[short..].contains("Never by hand"), "{text}");

        let skill = |scope, name: &str, version| SkillInfo {
            skill: SkillRef {
                scope,
                name: SkillName(name.into()),
            },
            version: SkillVersion(version),
            description: format!("When to use {name}"),
            body: String::new(),
        };
        let skills = Skills {
            skills: vec![
                skill(SkillScope::Shared, "deploy", 3),
                skill(SkillScope::Agent(agent), "triage", 1),
            ],
        };
        let text = super::skills(&ctx(&p, &d), agent, &Some(Ok(skills))).plain();
        let own = text.find("triage · version 1").expect("its own skill");
        let shared = text.find("deploy · version 3").expect("the shared skill");
        assert!(own < shared, "its own skills come first:\n{text}");
        assert!(text.contains("When to use deploy"), "{text}");

        let failed = memories(&ctx(&p, &d), &Some(Err("no repository".into()))).plain();
        assert!(
            failed.contains("Its memory could not be read: no repository"),
            "{failed}"
        );
    }

    /// The builder's comment on an agent's work shows on its page in its own words, beside the
    /// comment's text.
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
        let text = signals(&ctx(&p, &d), owner).plain();
        assert!(
            text.contains(&format!(
                "#{} a steering comment from the builder, weak: The hero image is too tall.",
                seq.0
            )),
            "{text}"
        );
    }

    /// Promotion and pruning show in the history of both tiers, from the log's events.
    #[test]
    fn the_history_of_each_tier_has_its_promotions_and_prunes() {
        use x100_core::event::{Envelope, ProjectEvent, Seq};
        use x100_core::party::Actor;
        let f = x100_core::testing::fernleaf();
        let p = ProjectState::fold(&f.log).expect("the scenario folds");
        let d = DaemonState::default();
        let (worker, manager) = (f.backend, f.tech);
        let at = Timestamp::from_millis(1_794_387_700_000);
        let event = |seq, by, event| Envelope {
            seq: Seq(seq),
            at,
            by,
            event,
        };
        let events = vec![
            event(
                90,
                Actor::Agent(manager),
                ProjectEvent::ScratchPromoted {
                    agent: worker,
                    entry: ScratchId(1),
                    source: Seq(80),
                    into: worker,
                    note: NoteName("deploys.md".into()),
                    commit: CommitId("0123456789abcdef0123456789abcdef01234567".into()),
                    pruned: false,
                },
            ),
            event(
                91,
                Actor::Agent(manager),
                ProjectEvent::ScratchPruned {
                    agent: worker,
                    entries: vec![ScratchId(1)],
                },
            ),
        ];
        let read = MemoryRead {
            agent: worker,
            memories: Memories {
                notes: Vec::new(),
                scratchpad: Vec::new(),
            },
            events,
            partial: true,
        };
        let text = memories(&ctx(&p, &d), &Some(Ok(read))).plain();
        let short = text
            .find("SHORT-TERM SCRATCHPAD")
            .expect("the scratchpad's");
        let (long_part, short_part) = (&text[..short], &text[short..]);
        assert!(
            long_part.contains("#90") && long_part.contains("to the memory note deploys.md"),
            "{text}"
        );
        assert!(
            !long_part.contains("#91"),
            "a prune is not in the notes' history:\n{text}"
        );
        assert!(
            short_part.contains("#90") && short_part.contains("#91"),
            "{text}"
        );
        assert!(
            short_part.contains("Pruned 1 scratchpad entries of Backend"),
            "{text}"
        );
        assert!(
            text.contains("History covers the newest 2000 log events"),
            "{text}"
        );
    }
}
