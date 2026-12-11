use std::collections::BTreeSet;

use ratatui::text::Line;
use x100_client::team_view::{self, RunNode};
use x100_client::{output_log, words};
use x100_core::fold::RunPhase;
use x100_core::id::{AgentId, RunId};

use super::Ctx;
use crate::page::{ACCENT, BAD, BOLD, DIM, GOOD, Page, Target, cell, clip, span, spans};

fn dot(phase: RunPhase) -> ratatui::text::Span<'static> {
    match phase {
        RunPhase::Working => span("● ", GOOD),
        RunPhase::Waiting | RunPhase::Opened => span("◐ ", ACCENT),
        RunPhase::Failed => span("● ", BAD),
        RunPhase::Warm | RunPhase::Ended => span("○ ", DIM),
    }
}

fn node_line(c: &Ctx, node: &RunNode) -> Line<'static> {
    let indent = node.depth * 2;
    let chevron = match (node.children, node.collapsed) {
        (0, _) => "  ",
        (_, true) => "▸ ",
        (_, false) => "▾ ",
    };
    let label = cell(&node.label, 40usize.saturating_sub(indent));
    let mut line = vec![
        span(" ".repeat(indent), DIM),
        span(chevron, DIM),
        dot(node.phase),
        span(format!("{label} "), BOLD),
        span(cell(team_view::phase_word(node.phase), 8), DIM),
        span(cell(&node.name, 16), DIM),
    ];
    if c.width >= 120
        && let Some(d) = c.p.leases_of_run(node.run).last()
    {
        line.push(span(cell(&output_log::lease_label(c.d, &d.grant), 38), DIM));
    }
    if let Some(from) = node.continues {
        line.push(span(format!("continues {from}"), DIM));
    }
    let mut line = spans(line);
    if node.idle {
        for span in &mut line.spans {
            span.style = DIM;
        }
    }
    line
}

pub fn page(c: &Ctx, collapsed: &BTreeSet<RunId>) -> Page {
    let mut page = Page::new();
    if c.p.project().is_none() {
        return page;
    }
    page.styled(
        "Each run is named by its task, under the run that delegated it.  Enter opens its thread.  ←/→ fold.  d lists connections.",
        DIM,
    );
    page.blank();
    for node in team_view::tree(c.p, collapsed) {
        let line = node_line(c, &node);
        page.row(line, Target::Run(node.key()));
    }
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
