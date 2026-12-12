use x100_client::capacity::CapacityView;
use x100_client::words;
use x100_core::fold::CacheSummary;
use x100_core::money::Money;

use super::Ctx;
use crate::page::{BAD, BOLD, DIM, Page, cell, span, spans};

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

fn prompt_cache(page: &mut Page, c: &CacheSummary) {
    page.blank().heading("Prompt cache");
    match c.hit_rate {
        Some(rate) => {
            page.text(format!(
                "  {}% cache hit · {} of {} turns warm · {} cold, {} resumed starts",
                rate.value(),
                c.warm_turns,
                c.turns,
                c.cold_starts,
                c.resumed_starts
            ));
        }
        None => {
            page.styled("  No input tokens yet.", DIM);
            return;
        }
    }
    for r in &c.by_group {
        if r.leases == 0 && r.usage.all_input() == 0 {
            continue;
        }
        let pct = r.hit_rate.map_or(0, |p| usize::from(p.value()));
        let rate = r
            .hit_rate
            .map_or_else(|| "no input".into(), |p| format!("{}%", p.value()));
        let starts = if r.resumed > 0 {
            format!("{} connections ({} resumed)", r.leases, r.resumed)
        } else {
            format!("{} connections", r.leases)
        };
        page.line(spans(vec![
            span(
                format!("  {}", cell(r.group.label(), 14)),
                Default::default(),
            ),
            span(format!("{} ", meter(pct)), DIM),
            span(
                format!(
                    "{rate} · {}/{} turns warm · {starts}",
                    r.warm_turns, r.turns
                ),
                Default::default(),
            ),
        ]));
    }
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
            "  {}: {} of {} connections live",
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
    page.styled("b sets the project budget.", DIM);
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
    prompt_cache(&mut page, &v.cache);
    capacity(&mut page, c, room);
    page.blank().heading("Spend per agent");
    let mut agents: Vec<_> = c.p.agents().collect();
    let lead = c.p.project().map(|p| p.lead);
    agents.sort_by_key(|a| (Some(a.id) != lead, a.joined, a.name.clone()));
    for a in agents {
        let spent = v.agents.get(&a.id).map(|s| s.cost).unwrap_or_default();
        page.text(format!("  {} {}", cell(&a.name, 16), words::money(spent)));
    }
    page
}

#[cfg(test)]
mod tests {
    use x100_core::fold::{DaemonState, ProjectState};

    use super::*;

    #[test]
    fn prompt_cache_section_is_rendered_on_the_budget_page() {
        let f = x100_core::testing::fernleaf();
        let p = ProjectState::fold(&f.log).unwrap();
        let d = DaemonState::default();
        let c = Ctx {
            p: &p,
            d: &d,
            width: 80,
            files: &Default::default(),
        };
        let text = page(&c, None).plain();
        assert!(text.contains("PROMPT CACHE"), "{text}");
        assert!(text.contains("74% cache hit"), "{text}");
        assert!(text.contains("13 of 32 turns warm"), "{text}");
        assert!(text.contains("Project lead"), "{text}");
        assert!(text.contains("Other agents"), "{text}");
    }
}
