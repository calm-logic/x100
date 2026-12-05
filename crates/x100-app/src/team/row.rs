//! The focused worker’s header and appearance.

use gpui::{Context, Entity, EventEmitter, FontWeight, Window, div, prelude::*, px};
use x100_core::agent::Position;
use x100_core::effort::{Effort, EffortRange};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{AgentId, ProjectId};

use crate::select;
use crate::session::Session;
use crate::{face, theme, widgets, words};
use x100_core::appearance::Appearance;

pub const HEADER_HEIGHT: f32 = 196.;

/// What a row shows, read from the folded state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentModel {
    pub name: String,
    pub ceo: bool,
    pub manager: bool,
    pub max_concurrency: u32,
    pub look: Appearance,
    /// True while the agent is actively working (drives the perimeter wave animation).
    pub working: bool,
    /// Retired: its look can no longer change.
    pub retired: bool,
    /// Its current task's title, or what it is doing without one.
    pub doing: String,
    pub progress: Option<u8>,
    /// The driver its task is running on: harness, model and effort.
    pub driver: Option<String>,
    pub driver_effort: Option<Effort>,
    /// Its effort range: its own, or for a worker without one its parent's.
    pub range: EffortRange,
    /// How many agents it runs.
    pub agents: usize,
    /// What its builds take on the disk, once measured.
    pub builds: Option<String>,
}

impl AgentModel {
    pub fn read(p: &ProjectState, daemon: &DaemonState, agent: AgentId) -> Option<AgentModel> {
        let row = p.row(agent)?;
        let doing = match row.task {
            Some(task) => task.task.title.clone(),
            None => words::agent_state(&row.agent.state).to_owned(),
        };
        let driver = row.driver.map(|d| {
            format!(
                "{} · {} · {}",
                words::harness(daemon, d.driver.harness),
                d.driver.model.0,
                words::effort(d.driver.effort)
            )
        });
        Some(AgentModel {
            name: row.agent.role.clone(),
            ceo: matches!(row.position, Position::Ceo { .. }),
            manager: row.position.is_manager() && !matches!(row.position, Position::Ceo { .. }),
            max_concurrency: row.agent.max_concurrency,
            look: row.agent.appearance,
            working: row.agent.state == x100_core::agent::AgentState::Working,
            retired: row.agent.state == x100_core::agent::AgentState::Retired,
            doing,
            progress: row.progress.map(|p| p.value()),
            driver,
            driver_effort: row.driver.map(|d| d.driver.effort),
            range: row.effort,
            agents: p.children(agent).len(),
            builds: words::builds(
                row.agent.build_output.as_ref(),
                daemon.settings().build_output_cap,
            ),
        })
    }
}

pub enum RowEvent {
    PickLook,
}

fn agent_seed(id: AgentId) -> u64 {
    let raw = id.ulid().0;
    (raw as u64) ^ ((raw >> 64) as u64)
}

/// Reads what `agent` shows now, and asks for a redraw if that differs from `model`.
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

impl EventEmitter<RowEvent> for AgentHeader {}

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

    /// What it shows.
    pub fn shown(&self) -> Option<&AgentModel> {
        self.model.as_ref()
    }
}

impl Render for AgentHeader {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(m) = self.model.clone() else {
            return div().into_any_element();
        };
        let head = div()
            .id("head")
            .debug_selector(|| "head".into())
            .mb(px(6.))
            .rounded_full()
            .when(!m.retired, |d| {
                d.cursor_pointer()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(RowEvent::PickLook)))
            })
            .child(face::face_working(
                76.,
                m.look,
                m.working,
                agent_seed(self.agent),
            ));
        div()
            .h(px(HEADER_HEIGHT))
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .gap(px(3.))
            .text_size(px(theme::ROW_TEXT))
            .child(head)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .debug_selector(|| "drill-name".into())
                            .text_size(px(theme::ROW_TEXT))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(select::text(m.name.clone())),
                    )
                    .when(m.manager, |d| d.child(widgets::pill("Manager")))
                    .when(m.max_concurrency > 1, |d| {
                        d.child(widgets::pill(format!("x{}", m.max_concurrency)))
                    }),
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
            .when_some(m.driver.clone(), |d, label| {
                d.child(
                    div()
                        .mt(px(8.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(6.))
                        .child(widgets::pill(label))
                        .child(widgets::pips(m.range, m.driver_effort)),
                )
            })
            .into_any_element()
    }
}
