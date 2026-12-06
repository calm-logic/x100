use gpui::{Context, Entity, FontWeight, SharedString, Subscription, Window, div, prelude::*, px};
use x100_client::Change;
use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::git::CommitId;
use x100_core::id::{AgentId, ProjectId};
use x100_core::skill::{SkillName, SkillOrigin, SkillScope};
use x100_proto::Skills;

use crate::markdown::Markdown;
use crate::notice::{self, Outcome};
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::theme;

enum Fetch<T> {
    Loading,
    Ready(T),
    Said(Outcome),
}

impl<T> Fetch<T> {
    fn note(&self) -> Option<&Outcome> {
        match self {
            Fetch::Said(o) => Some(o),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Signature {
    skills: Vec<(SkillName, SkillOrigin, u32, Option<CommitId>)>,
    committed: Vec<(SkillScope, SkillName, u32, String)>,
    signals: usize,
}

impl Signature {
    fn read(p: &ProjectState, agent: AgentId) -> Option<Signature> {
        let a = p.agent(agent)?;
        Some(Signature {
            skills: a
                .skills
                .iter()
                .map(|s| {
                    (
                        s.skill.clone(),
                        s.origin,
                        s.version.0,
                        s.revision.clone(),
                    )
                })
                .collect(),
            committed: p
                .skills()
                .iter()
                .map(|s| (s.scope, s.skill.clone(), s.version.0, s.commit.0.clone()))
                .collect(),
            signals: p
                .signals()
                .iter()
                .filter(|s| s.agent == Some(agent))
                .count(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Skills,
    Events,
}

impl Pane {
    pub const ALL: [(Self, &'static str, &'static str); 2] = [
        (Self::Skills, "Skills", "✧"),
        (Self::Events, "Events", "◷"),
    ];
}

pub struct Reflection {
    session: Entity<Session>,
    project: ProjectId,
    agent: AgentId,
    seen: Option<Signature>,
    skills: Fetch<Skills>,
    pub pane: Option<Pane>,
    _subscription: Subscription,
}

impl Reflection {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        agent: AgentId,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project && changes.parts.contains(&ProjectPart::Team)
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        });
        let mut view = Self {
            session,
            project,
            agent,
            seen: None,
            skills: Fetch::Loading,
            pane: None,
            _subscription: subscription,
        };
        view.refresh(cx);
        view
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let agent = self.agent;
        let now = self
            .session
            .read(cx)
            .project(self.project, |p, _| Signature::read(p, agent))
            .flatten();
        if now == self.seen {
            return;
        }
        self.seen = now;
        let (client, project) = (self.session.read(cx).client().clone(), self.project);
        notice::run(
            cx,
            async move { client.list_skills(Some(project), None).await },
            |this, r, cx| {
                this.skills = r.map_or_else(Fetch::Said, Fetch::Ready);
                cx.notify();
            },
        );
        cx.notify();
    }
}

fn card(title: String, subtitle: String, body: Option<AnyBody>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(10.))
        .rounded(px(10.))
        .bg(theme::raised())
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(theme::TEXT))
                        .font_weight(FontWeight::MEDIUM)
                        .child(select::text(title)),
                )
                .child(
                    div()
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .child(select::text(subtitle)),
                ),
        )
        .children(body.map(|b| {
            div()
                .text_size(px(theme::SMALL))
                .text_color(theme::body())
                .child(b.0)
        }))
}

struct AnyBody(gpui::AnyElement);

fn empty(text: &'static str) -> impl IntoElement {
    div()
        .text_size(px(theme::SMALL))
        .text_color(theme::dim())
        .child(text)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub subtitle: String,
    pub body: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listed {
    pub skills: Vec<Card>,
    pub signals: Vec<SignalCard>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalCard {
    pub kind: String,
    pub good: bool,
    pub subtitle: String,
    pub words: String,
}

impl SignalCard {
    fn of(p: &ProjectState, s: &x100_core::signal::Signal) -> SignalCard {
        let strength = match s.strength {
            x100_core::signal::Strength::Weak => "weak",
            x100_core::signal::Strength::Medium => "medium",
            x100_core::signal::Strength::Strong => "strong",
        };
        let mut subtitle = format!("{strength} \u{b7} event {}", s.seq.0);
        if let Some(t) = s.task.and_then(|t| p.task(t)) {
            subtitle.push_str(&format!(" \u{b7} {}", t.task.title));
        }
        if let Some(r) = s.round {
            subtitle.push_str(&format!(" \u{b7} round {r}"));
        }
        let mut kind = s.kind.words().to_owned();
        if let Some(first) = kind.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        SignalCard {
            kind,
            good: s.kind.good(),
            subtitle,
            words: s.words.clone(),
        }
    }
}

fn origin_name(origin: SkillOrigin) -> &'static str {
    match origin {
        SkillOrigin::Project => "project",
        SkillOrigin::Library => "library",
        SkillOrigin::Shipped => "shipped",
    }
}

fn short_rev(rev: &CommitId) -> &str {
    let end = rev.0.len().min(7);
    &rev.0[..end]
}

fn without_front_matter(text: &str) -> &str {
    text.strip_prefix("---\n")
        .and_then(|rest| {
            rest.split_once("\n---\n")
                .map(|(_, body)| body.trim_start())
        })
        .unwrap_or(text)
}

impl Reflection {
    pub fn listed(&self, cx: &gpui::App) -> Listed {
        let agent = self.agent;
        let (loaded, signals) = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                let a = p.agent(agent);
                (
                    a.map(|a| a.skills.clone()).unwrap_or_default(),
                    p.signals()
                        .iter()
                        .rev()
                        .filter(|s| s.agent == Some(agent))
                        .map(|s| SignalCard::of(p, s))
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap_or_default();
        let skills = match &self.skills {
            Fetch::Ready(all) => all
                .skills
                .iter()
                .map(|k| {
                    let used = loaded.iter().any(|l| l.skill == k.name);
                    let mut parts = vec![origin_name(k.origin).to_owned()];
                    if let Some(shadowed) = k.shadows {
                        parts.push(format!("shadows {}", origin_name(shadowed)));
                    }
                    parts.push(format!("version {}", k.version.0));
                    if let Some(rev) = &k.revision {
                        parts.push(short_rev(rev).to_owned());
                    }
                    if used {
                        parts.push("loaded".to_owned());
                    }
                    Card {
                        name: k.name.0.clone(),
                        subtitle: parts.join(" \u{b7} "),
                        body: Some(format!(
                            "{}\n\n{}",
                            k.description,
                            without_front_matter(&k.body)
                        )),
                    }
                })
                .collect(),
            _ => loaded
                .iter()
                .map(|l: &x100_core::fold::LoadedSkill| Card {
                    name: l.skill.0.clone(),
                    subtitle: format!(
                        "{} \u{b7} version {}",
                        origin_name(l.origin),
                        l.version.0
                    ),
                    body: None,
                })
                .collect(),
        };
        Listed { skills, signals }
    }
}

impl Render for Reflection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let listed = self.listed(cx);

        let card_of = |prefix: &str, i: usize, c: &Card| {
            let body = c.body.as_ref().map(|text| {
                let id: SharedString = format!("{prefix}-{i}").into();
                AnyBody(Markdown::parse(text).render(&id))
            });
            card(c.name.clone(), c.subtitle.clone(), body)
        };
        let skill_cards: Vec<_> = listed
            .skills
            .iter()
            .enumerate()
            .map(|(i, c)| card_of("skill", i, c).debug_selector(move || format!("skill-{i}")))
            .collect();
        let signal_cards: Vec<_> = listed
            .signals
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let colour = if s.good { theme::live() } else { theme::ask() };
                let body = div()
                    .debug_selector(move || format!("signal-{i}"))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_color(colour).child(select::text(s.kind.clone())))
                    .when(!s.words.is_empty(), |d| {
                        d.child(select::text(s.words.clone()))
                    });
                card(
                    s.subtitle.clone(),
                    String::new(),
                    Some(AnyBody(body.into_any_element())),
                )
            })
            .collect();
        let mut sections = Vec::new();
        let mut section = |name: &'static str,
                           note: Option<&Outcome>,
                           cards: Vec<gpui::Div>,
                           empty_text: &'static str| {
            sections.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                    .children(note.map(notice::line))
                    .when(cards.is_empty(), |d| d.child(empty(empty_text)))
                    .children(cards),
            );
        };
        match self.pane {
            Some(Pane::Skills) => section(
                "Skills",
                self.skills.note(),
                skill_cards,
                "No skills yet.",
            ),
            Some(Pane::Events) => section(
                "Events",
                None,
                signal_cards,
                "No events about its work yet.",
            ),
            None => {}
        }
        div()
            .id("reflection")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(sections)
    }
}

#[cfg(test)]
mod tests {
    use x100_core::comment::{Comment, Target};
    use x100_core::event::{Envelope, ProjectEvent, Seq};
    use x100_core::id::CommentId;
    use x100_core::party::{Actor, Party};
    use x100_core::signal::SignalKind;

    use super::*;

    #[test]
    fn a_steering_comment_is_a_card_in_its_own_words() {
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
        let signal = p
            .signals()
            .iter()
            .find(|s| s.kind == SignalKind::SteeringComment)
            .expect("the comment is a signal");
        let card = SignalCard::of(&p, signal);
        assert_eq!(card.kind, "A steering comment from the builder");
        assert!(!card.good);
        assert_eq!(card.words, "The hero image is too tall.");
        assert!(
            card.subtitle
                .starts_with(&format!("weak \u{b7} event {}", seq.0)),
            "{}",
            card.subtitle
        );
    }
}
