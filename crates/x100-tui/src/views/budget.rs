//! The Budget tab: spend against the total, each lead's budget and each agent's spend, and
//! capacity: each login's usage windows, the work queued for it, and the machine's room.

use x100_client::capacity::CapacityView;
use x100_client::words;
use x100_core::fold::BudgetLine;
use x100_core::money::Money;

use super::Ctx;
use crate::page::{BAD, BOLD, DIM, Page, Target, cell, span, spans};

fn share(spent: Money, of: Money) -> usize {
    if of.micros() == 0 {
        return if spent.micros() > 0 { 100 } else { 0 };
    }
    (u128::from(spent.micros()) * 100 / u128::from(of.micros())).min(100) as usize
}

fn meter(percent: usize) -> String {
    let filled = percent / 5;
    format!("[{}{}]", "█".repeat(filled), "░".repeat(20 - filled))
}

fn of(l: &BudgetLine) -> String {
    format!("{} of {}", words::money(l.spent), words::money(l.budget))
}

fn capacity(page: &mut Page, c: &Ctx, room: Option<&x100_proto::MachineRoom>) {
    let view = CapacityView::read(c.p, c.d, room);
    page.blank().heading("Usage windows");
    for a in &view.allowances {
        page.text(format!("  {}", a.name));
        if a.windows.is_empty() {
            page.styled(
                "    It reports no windows; a limit is learned when a turn stops on one.",
                DIM,
            );
        }
        for w in &a.windows {
            let style = if w.holding { BAD } else { Default::default() };
            page.line(spans(vec![
                span(format!("    {}", cell(&w.name, 12)), Default::default()),
                span(format!("{} ", meter(usize::from(w.used))), DIM),
                span(w.summary(), style),
            ]));
            if let Some(said) = &w.limit {
                page.styled(format!("      It said: {said}"), DIM);
            }
        }
    }
    page.blank().heading("Queued");
    if view.queue.is_empty() {
        page.text("  Nothing is waiting for capacity.");
    }
    for q in &view.queue {
        page.line(spans(vec![
            span(format!("  {}", cell(&q.agent, 14)), Default::default()),
            span(cell(q.task.as_deref().unwrap_or(""), 24), DIM),
            span(q.expected(), Default::default()),
        ]));
        page.paragraph(&q.why, "    ", c.width);
    }
    if let Some(m) = &view.machine {
        page.blank().heading("Machine");
        page.text(format!(
            "  {}: {} of {} drivers live",
            m.name, m.live, m.cap
        ));
        for (name, used, words, low) in [
            ("Memory", m.memory_used(), m.memory(), m.memory_low()),
            ("Disk", m.disk_used(), m.disk(), m.disk_low()),
        ] {
            page.line(spans(vec![
                span(format!("  {}", cell(name, 14)), Default::default()),
                span(format!("{} ", meter(usize::from(used))), DIM),
                span(words, if low { BAD } else { Default::default() }),
            ]));
        }
    }
}

pub fn page(c: &Ctx, room: Option<&x100_proto::MachineRoom>) -> Page {
    let mut page = Page::new();
    let Some(v) = c.p.budget() else {
        return page;
    };
    page.line(spans(vec![
        span(words::money(v.project.spent), BOLD),
        span(
            format!(
                " spent of this project's {} budget",
                words::money(v.project.budget)
            ),
            Default::default(),
        ),
    ]));
    page.text(meter(share(v.project.spent, v.project.budget)));
    if v.project.stopped {
        page.styled(
            "The project has reached its budget. No new turns start until it is raised.",
            BAD,
        );
    }
    page.styled(
        "b sets the project budget, e sets the selected lead's.",
        DIM,
    );
    let u = &v.usage;
    page.paragraph(
        &format!(
            "{} tokens so far: {} in, {} out, {} read from cache, {} written to cache.",
            words::tokens(u.all_input() + u.output),
            words::tokens(u.input),
            words::tokens(u.output),
            words::tokens(u.cache_read),
            words::tokens(u.cache_write_short + u.cache_write_long),
        ),
        "",
        c.width,
    );
    capacity(&mut page, c, room);
    page.blank().heading("Leads");
    if v.leads.is_empty() {
        page.text("  No leads yet.");
    }
    let mut leads: Vec<_> = v.leads.iter().collect();
    leads.sort_by_key(|(id, _)| c.p.agent(**id).map(|a| (a.joined, a.role.clone())));
    for (id, l) in leads {
        let mut parts = vec![
            span(
                format!("  {}", cell(&super::role(c.p, *id), 14)),
                Default::default(),
            ),
            span(format!("{} ", meter(share(l.spent, l.budget))), DIM),
            span(of(l), Default::default()),
        ];
        if l.stopped {
            parts.push(span("  Stopped at its budget", BAD));
        }
        page.row(spans(parts), Target::Lead(*id));
    }
    page.blank().heading("Lab");
    let mut lab = vec![
        span(
            format!("  {}", meter(share(v.lab.spent, v.lab.budget))),
            DIM,
        ),
        span(format!(" {}", of(&v.lab)), Default::default()),
    ];
    if v.lab.stopped {
        lab.push(span("  Stopped at its budget", BAD));
    }
    page.line(spans(lab));
    page.blank().heading("Spend per agent");
    let mut agents: Vec<_> = c.p.agents().collect();
    let ceo = c.p.project().map(|p| p.ceo);
    agents.sort_by_key(|a| (Some(a.id) != ceo, a.joined, a.role.clone()));
    for a in agents {
        let spent = v.agents.get(&a.id).map(|s| s.cost).unwrap_or_default();
        page.text(format!("  {}{}", cell(&a.role, 14), words::money(spent)));
    }
    page
}
