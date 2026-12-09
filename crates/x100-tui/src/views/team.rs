use ratatui::text::Line;
use x100_client::team_view::TeamRow;
use x100_client::{output_log, words};
use x100_core::agent::AgentState;
use x100_core::id::AgentId;

use super::Ctx;
use crate::page::{ACCENT, DIM, GOOD, Page, Target, WARN, cell, clip, span, spans};

fn dot(state: &AgentState) -> ratatui::text::Span<'static> {
    match state {
        AgentState::Working => span("● ", GOOD),
        AgentState::Retired => span("○ ", DIM),
        AgentState::Waiting(_) => span("◐ ", WARN),
        _ => span("○ ", ACCENT),
    }
}

pub fn agent_line(c: &Ctx, id: AgentId, depth: usize) -> Option<Line<'static>> {
    let agent = c.p.agent(id)?;
    let task = c.p.current_task(id);
    let title = task.map_or_else(String::new, |t| t.task.title.clone());
    let progress = task
        .and_then(|t| t.progress.as_ref()?.done)
        .map_or_else(String::new, |p| format!("{}%", p.value()));
    let lease =
        c.p.acting_lease(id)
            .and_then(|l| c.p.lease(l))
            .map_or_else(String::new, |d| output_log::lease_label(c.d, &d.grant));
    let indent = depth * 2;
    let mut line = vec![
        span(" ".repeat(indent), DIM),
        dot(&agent.state),
        span(
            cell(&agent.name, 20usize.saturating_sub(indent)),
            crate::page::BOLD,
        ),
        span(cell(words::agent_state(&agent.state), 17), DIM),
        span(cell(&title, 24), Default::default()),
        span(cell(&progress, 5), DIM),
    ];
    if c.width >= 120 {
        line.push(span(cell(&lease, 38), DIM));
        if let Some(builds) =
            words::builds(agent.build_output.as_ref(), c.d.settings().build_output_cap)
        {
            line.push(span(format!("  {builds}"), DIM));
        }
    }
    Some(spans(line))
}

fn run_line(c: &Ctx, row: &TeamRow) -> Option<Line<'static>> {
    let agent = c.p.agent(row.agent)?;
    let lease =
        c.p.leases_of_run(row.run)
            .last()
            .map_or_else(String::new, |d| output_log::lease_label(c.d, &d.grant));
    let indent = row.depth * 2;
    let mut line = vec![
        span(" ".repeat(indent), DIM),
        dot(&agent.state),
        span(
            format!("{} ", cell(&row.title, 31usize.saturating_sub(indent))),
            crate::page::BOLD,
        ),
        span(format!("{} ", cell(&row.name, 15)), Default::default()),
        span(cell(words::agent_state(&agent.state), 17), DIM),
    ];
    if c.width >= 120 {
        line.push(span(cell(&lease, 38), DIM));
    }
    if let Some(from) = row.continues {
        line.push(span(format!("continues {from}"), DIM));
    }
    let mut line = spans(line);
    if row.idle {
        for span in &mut line.spans {
            span.style = DIM;
        }
    }
    Some(line)
}

fn lineage(c: &Ctx, page: &mut Page, expanded: bool) {
    let (rows, more) = x100_client::team_view::hierarchy(c.p, expanded);
    for row in &rows {
        if let Some(line) = run_line(c, row) {
            page.row(line, Target::Agent(row.agent));
        }
    }
    if more {
        page.row(
            Line::styled(if expanded { "Show fewer" } else { "…" }, DIM),
            Target::IdleAgents,
        );
    }
}

pub fn page(c: &Ctx) -> Page {
    let mut page = Page::new();
    if c.p.project().is_none() {
        return page;
    }
    page.styled(
        "Each row is a run, under the run that delegated it.  Enter opens its agent.  d lists connections.",
        DIM,
    );
    page.blank();
    lineage(c, &mut page, true);
    page
}

pub fn leases(c: &Ctx) -> Page {
    let mut page = Page::new();
    page.styled("d lists agents.", DIM);
    page.styled(
        format!(
            "{}{}{}{}{}{}{}{}",
            cell("AGENT", 14),
            cell("HARNESS", 22),
            cell("MODEL", 14),
            cell("EFFORT", 8),
            cell("MACHINE", 12),
            cell("STATE", 12),
            cell("CONTEXT", 9),
            "COST"
        ),
        DIM,
    );
    let mut live: Vec<_> = c.p.live_leases().collect();
    live.sort_by_key(|d| (d.started, d.lease));
    for d in live {
        let agent = super::role(c.p, d.run.agent);
        let line = format!(
            "{}{}{}{}{}{}{}{}",
            cell(&agent, 14),
            cell(&words::harness(c.d, d.grant.harness), 22),
            cell(&d.grant.model.0, 14),
            cell(words::effort(d.grant.effort), 8),
            cell(&words::machine(c.d, d.grant.machine), 12),
            cell(words::lease_state(&d.state), 12),
            cell(&words::context(d.context), 9),
            words::money(d.spent.cost)
        );
        page.row(Line::raw(line), Target::Lease(d.lease));
    }
    if page.targets().is_empty() {
        page.text("No connection is live.");
    }
    page
}

pub fn children(c: &Ctx, agent: AgentId, expanded: bool) -> Page {
    let mut page = Page::new();
    if c.p.is_lead(agent) {
        lineage(c, &mut page, expanded);
        return page;
    }
    for child in c.p.children(agent) {
        if let Some(line) = agent_line(c, child, 0) {
            page.row(line, Target::Agent(child));
        }
    }
    if page.items.is_empty() {
        page.text("It runs no agents.");
    }
    page
}

pub fn header(c: &Ctx, agent: AgentId) -> Vec<Line<'static>> {
    let trail =
        c.p.trail(agent)
            .into_iter()
            .map(|a| super::role(c.p, a))
            .collect::<Vec<_>>()
            .join(" > ");
    let mut lines = vec![Line::styled(clip(&trail, c.width), crate::page::BOLD)];
    if let Some(l) = agent_line(c, agent, 0) {
        lines.push(l);
    }
    lines
}

pub fn waits(c: &Ctx, agent: AgentId) -> Page {
    let mut page = Page::new();
    let files = Default::default();
    let n = x100_client::wording::Names {
        project: c.p,
        daemon: c.d,
        files: &files,
    };
    let Some(a) = c.p.agent(agent) else {
        return page;
    };
    page.heading("Waiting");
    if a.waits.is_empty() {
        page.text("  Not waiting.");
    }
    for w in a.waits.values() {
        page.text(format!(
            "  {}",
            x100_client::wording::waiting_on_inbox(w.deadline)
        ));
    }
    page.blank().heading("Jobs it scheduled");
    let mut any = false;
    for j in c.p.jobs_of(agent) {
        any = true;
        let x100_core::job::JobState::Scheduled { due, .. } = &j.state else {
            continue;
        };
        page.text(format!(
            "  {} at {}",
            x100_client::wording::job(&n, &j.job.does),
            words::moment(*due)
        ));
    }
    if !any {
        page.text("  None.");
    }
    page.blank().heading("In its inbox");
    let waiting = a.inbox.waiting().count();
    if waiting == 0 {
        page.text("  Nothing waiting.");
    }
    for item in a.inbox.waiting() {
        if let Some(i) = a.items.get(&item) {
            page.text(format!("  {}", x100_client::wording::inbox(&n, i)));
        }
    }
    page.blank().heading("Running in its sandbox");
    if a.processes.is_empty() {
        page.text("  Nothing.");
    }
    for (name, pr) in &a.processes {
        page.text(format!("  {} {}", name.0, clip(&pr.command, c.width)));
    }
    page
}
