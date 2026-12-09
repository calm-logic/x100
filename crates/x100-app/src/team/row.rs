use crate::zoom::px;
use gpui::{Context, Entity, FontWeight, Window, div, prelude::*};
use x100_core::effort::{Effort, EffortRange};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{AgentId, ProjectId};

use crate::select;
use crate::session::Session;
use crate::{theme, widgets, words};

pub const HEADER_HEIGHT: f32 = 110.;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentModel {
    pub name: String,
    pub lead: bool,
    pub working: bool,
    pub retired: bool,
    pub doing: String,
    pub progress: Option<u8>,
    pub lease: Option<String>,
    pub lease_effort: Option<Effort>,
    pub range: EffortRange,
    pub agents: usize,
    pub builds: Option<String>,
}

impl AgentModel {
    pub fn read(p: &ProjectState, daemon: &DaemonState, agent: AgentId) -> Option<AgentModel> {
        let record = p.agent(agent)?;
        let task = p.current_task(agent);
        let doing = match task {
            Some(task) => task.task.title.clone(),
            None => words::agent_state(&record.state).to_owned(),
        };
        let lease = p.acting_lease(agent).and_then(|l| p.lease(l));
        Some(AgentModel {
            name: record.name.clone(),
            lead: p.is_lead(agent),
            working: record.state == x100_core::agent::AgentState::Working,
            retired: record.state == x100_core::agent::AgentState::Retired,
            doing,
            progress: task
                .and_then(|t| t.progress.as_ref()?.done)
                .map(|p| p.value()),
            lease: lease.map(|d| {
                format!(
                    "{} · {} · {}",
                    words::harness(daemon, d.grant.harness),
                    d.grant.model.0,
                    words::effort(d.grant.effort)
                )
            }),
            lease_effort: lease.map(|d| d.grant.effort),
            range: p.project()?.settings.effort,
            agents: p.children(agent).len(),
            builds: words::builds(
                record.build_output.as_ref(),
                daemon.settings().build_output_cap,
            ),
        })
    }
}

fn refresh<V: 'static>(
    session: &Entity<Session>,
    project: ProjectId,
    agent: AgentId,
    model: &mut Option<AgentModel>,
    cx: &mut Context<V>,
) {
    let now = session
        .read(cx)
        .project(project, |p, d| AgentModel::read(p, d, agent))
        .flatten();
    if now != *model {
        *model = now;
        cx.notify();
    }
}

pub struct AgentHeader {
    session: Entity<Session>,
    project: ProjectId,
    agent: AgentId,
    model: Option<AgentModel>,
}

impl AgentHeader {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        agent: AgentId,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut header = Self {
            session,
            project,
            agent,
            model: None,
        };
        header.refresh(cx);
        header
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        refresh(&self.session, self.project, self.agent, &mut self.model, cx);
    }

    pub fn agent(&self) -> AgentId {
        self.agent
    }

    pub fn shown(&self) -> Option<&AgentModel> {
        self.model.as_ref()
    }
}

impl Render for AgentHeader {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let Some(m) = self.model.clone() else {
            return div().into_any_element();
        };
        div()
            .h(px(HEADER_HEIGHT))
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .gap(px(3.))
            .text_size(px(theme::ROW_TEXT))
            .child(
                div().flex().items_center().gap(px(6.)).child(
                    div()
                        .debug_selector(|| "drill-name".into())
                        .text_size(px(theme::ROW_TEXT))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child(select::text(m.name.clone())),
                ),
            )
            .child(
                div()
                    .text_size(px(theme::SMALL))
                    .text_color(theme::muted())
                    .child(select::text(match &m.builds {
                        Some(builds) => format!("{} · {builds}", m.doing),
                        None => m.doing.clone(),
                    })),
            )
            .when_some(m.lease.clone(), |d, label| {
                d.child(
                    div()
                        .mt(px(8.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(6.))
                        .child(widgets::pill(label))
                        .child(widgets::pips(m.range, m.lease_effort)),
                )
            })
            .into_any_element()
    }
}
