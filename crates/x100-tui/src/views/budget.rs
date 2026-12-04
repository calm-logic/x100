//! The Budget tab: spend against the total, the objective's rounds where the project has one,
//! capacity (each login's usage windows, the work queued for it, and the machine's room), each
//! lead's budget and each agent's spend.

use x100_client::capacity::CapacityView;
use x100_client::objective::{self, Plot, Rounds};
use x100_client::words;
use x100_core::fold::{BudgetLine, CacheSummary};
use x100_core::money::Money;

use super::Ctx;
use crate::page::{ACCENT, BAD, BOLD, DIM, Page, Target, cell, span, spans};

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
    for r in &c.by_role {
        if r.drivers == 0 && r.usage.all_input() == 0 {
            continue;
        }
        let pct = r.hit_rate.map_or(0, |p| usize::from(p.value()));
        let rate = r
            .hit_rate
            .map_or_else(|| "no input".into(), |p| format!("{}%", p.value()));
        let starts = if r.resumed > 0 {
            format!("{} drivers ({} resumed)", r.drivers, r.resumed)
        } else {
            format!("{} drivers", r.drivers)
        };
        page.line(spans(vec![
            span(
                format!("  {}", cell(r.role.label(), 14)),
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
    if let Some(r) = Rounds::read(c.p) {
        rounds(&mut page, &r, c.width);
    }
    prompt_cache(&mut page, &v.cache);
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

/// The curve's size in cells, inside the labels on its left.
const CHART_ROWS: usize = 8;
const LABEL: usize = 9;

fn rounds(page: &mut Page, r: &Rounds, width: usize) {
    page.blank().heading("Objective");
    page.line(spans(vec![
        span(format!("{}  ", r.best_line()), BOLD),
        span(words::direction(r.direction), DIM),
    ]));
    if let Some(now) = &r.current {
        let mut parts = vec![
            span(format!("  {} ", meter(usize::from(now.percent()))), DIM),
            span(now.line(), Default::default()),
        ];
        if let Some(note) = now.stopped_note() {
            parts.push(span(format!("  {note}"), BAD));
        }
        page.line(spans(parts));
    }
    let cols = width.saturating_sub(LABEL + 2).clamp(20, 72);
    match r.plot((cols * 2 - 1) as f64, (CHART_ROWS * 4 - 1) as f64) {
        None => {
            page.styled("  No round has been scored yet.", DIM);
        }
        Some(plot) => chart(page, &plot, cols),
    }
    page.line(spans(vec![span(
        format!(
            "  {}{}{}{}{}{}{}",
            cell("Round", 7),
            cell("Ended", 22),
            cell("Score", 16),
            cell("Best", 9),
            cell("Spent", 10),
            cell("In all", 10),
            "Eval"
        ),
        DIM,
    )]));
    for row in &r.rows {
        page.text(format!(
            "  {}{}{}{}{}{}{}",
            cell(&row.round.to_string(), 7),
            cell(&row.ended, 22),
            cell(&row.score, 16),
            cell(&row.best, 9),
            cell(&row.spent, 10),
            cell(&row.total, 10),
            row.took
        ));
        for line in &row.summary {
            page.styled(format!("         {line}"), DIM);
        }
    }
}

/// The curve in Braille, two dots across and four down to a cell: the best score so far as a step
/// line, and each round's own score lit where it falls.
fn chart(page: &mut Page, plot: &Plot, cols: usize) {
    let mut dots = vec![vec![0u8; cols]; CHART_ROWS];
    let mut marked = vec![vec![false; cols]; CHART_ROWS];
    let mut set = |x: usize, y: usize| {
        const BITS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
        if let Some(cell) = dots.get_mut(y / 4).and_then(|r| r.get_mut(x / 2)) {
            *cell |= BITS[x % 2][y % 4];
        }
    };
    let at = |v: f64| v.round().max(0.0) as usize;
    for pair in plot.steps.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        let (xa, xb) = (at(x0.min(x1)), at(x0.max(x1)));
        let (ya, yb) = (at(y0.min(y1)), at(y0.max(y1)));
        for x in xa..=xb {
            for y in ya..=yb {
                set(x, y);
            }
        }
    }
    for (_, x, y) in &plot.marks {
        let (x, y) = (at(*x), at(*y));
        set(x, y);
        if let Some(m) = marked.get_mut(y / 4).and_then(|r| r.get_mut(x / 2)) {
            *m = true;
        }
    }
    let label = |v: f64| {
        cell(
            &format!("{:>w$} ", objective::axis(v), w = LABEL - 1),
            LABEL,
        )
    };
    for (i, row) in dots.iter().enumerate() {
        let side = match i {
            0 => label(plot.high),
            _ if i == CHART_ROWS - 1 => label(plot.low),
            _ => " ".repeat(LABEL),
        };
        let mut parts = vec![span(side, DIM), span("\u{2502}", DIM)];
        for (x, bits) in row.iter().enumerate() {
            let ch = char::from_u32(0x2800 + u32::from(*bits)).unwrap_or(' ');
            parts.push(span(
                ch.to_string(),
                if marked[i][x] { ACCENT } else { BOLD },
            ));
        }
        page.line(spans(parts));
    }
    let right = words::money(plot.right);
    page.styled(
        format!("{}\u{2514}{}", " ".repeat(LABEL), "\u{2500}".repeat(cols)),
        DIM,
    );
    page.styled(
        format!(
            "{}$0{}{right}   spent",
            " ".repeat(LABEL + 1),
            " ".repeat(cols.saturating_sub(2 + right.chars().count()))
        ),
        DIM,
    );
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use x100_core::action::AskMeAbout;
    use x100_core::effort::EffortRange;
    use x100_core::event::{Envelope, ProjectEvent, Seq};
    use x100_core::fold::{DaemonState, ProjectState};
    use x100_core::id::{AgentId, OneOffCallId};
    use x100_core::ledger::{Charge, ChargeSource, CostBasis, Payer};
    use x100_core::money::{Percent, Usage};
    use x100_core::objective::{
        Direction, EvalOutcome, Objective, Round, RoundEnd, RoundEvent, RoundNo, Score, Scored,
    };
    use x100_core::party::Actor;
    use x100_core::project::{Identity, Settings};
    use x100_core::time::Timestamp;

    use super::*;

    /// Rounds scoring 10, 30 and 20, a dollar each, and a fourth open with a dollar spent: the
    /// best is 30 from round 2 on, above round 3's own score.
    fn setback() -> ProjectState {
        let dollar = |n: u128| {
            ProjectEvent::Charged(Charge {
                payer: Payer::Project,
                source: ChargeSource::OneOff {
                    call: OneOffCallId::from_u128(n),
                },
                usage: Usage::default(),
                cost: Money::from_dollars(1),
                basis: CostBasis::Reported,
            })
        };
        let mut events = vec![
            ProjectEvent::Created {
                name: "Fernleaf".into(),
                ceo: AgentId::from_u128(1),
                charter: "Own the outcome.".into(),
                effort: EffortRange::FULL,
                settings: Settings {
                    ask_me_about: AskMeAbout::HighRiskOnly,
                    budget: Money::from_dollars(50),
                    lab_share: Percent::new(10).unwrap(),
                    review: Default::default(),
                    sandbox: Default::default(),
                    trial_before_commit: false,
                    remote_repo: false,
                    after_merge: None,
                    reflection: Default::default(),
                    allowed: Default::default(),
                },
            },
            ProjectEvent::CodeDirSet {
                dir: "/code/climb".into(),
            },
            ProjectEvent::Renamed(Identity {
                name: "Climb".into(),
                intent: "Raise a number.".into(),
            }),
            ProjectEvent::ObjectiveSet {
                objective: Objective {
                    command: "cat score.txt".into(),
                    dir: "".into(),
                    direction: Direction::Higher,
                    eval_limit: Duration::from_secs(60),
                    round_budget: Money::from_dollars(5),
                    round_time: None,
                    network: false,
                },
                hidden: "/data/projects/p/objective".into(),
            },
        ];
        let round = |n: u32, event| ProjectEvent::Round {
            round: RoundNo(n),
            event,
        };
        let opened = |n: u32| {
            ProjectEvent::RoundOpened(Round {
                number: RoundNo(n),
                budget: Money::from_dollars(5),
                time: None,
            })
        };
        for (n, (score, best)) in [(10.0, 10.0), (30.0, 30.0), (20.0, 30.0)]
            .into_iter()
            .enumerate()
        {
            let n = n as u32 + 1;
            events.extend([
                opened(n),
                dollar(n.into()),
                round(n, RoundEvent::Ended(RoundEnd::Budget)),
                round(
                    n,
                    RoundEvent::Scored(Scored {
                        commit: None,
                        outcome: EvalOutcome::Score(Score::new(score).unwrap()),
                        best: Score::new(best),
                        spent: Money::from_dollars(n.into()),
                        round_spent: Money::from_dollars(1),
                        took: Duration::from_secs(3),
                        summary: vec![],
                    }),
                ),
            ]);
        }
        events.extend([opened(4), dollar(4)]);
        let mut state = ProjectState::default();
        for (i, event) in events.into_iter().enumerate() {
            let envelope = Envelope {
                seq: Seq(i as u64 + 1),
                at: Timestamp::from_millis(1_000 + i as u64),
                by: Actor::Daemon,
                event,
            };
            state.apply(&envelope).expect("the log folds");
        }
        state
    }

    /// The dots lit in the chart's Braille cells, as (x, y) from its top left.
    fn lit(text: &str) -> BTreeSet<(usize, usize)> {
        const BITS: [[u32; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
        let rows = text
            .lines()
            .filter_map(|l| l.split_once('\u{2502}').map(|(_, chart)| chart))
            .filter(|chart| {
                chart
                    .chars()
                    .all(|c| ('\u{2800}'..='\u{28ff}').contains(&c))
            });
        let mut dots = BTreeSet::new();
        for (row, chart) in rows.enumerate() {
            for (col, c) in chart.chars().enumerate() {
                let bits = c as u32 - 0x2800;
                for (dx, column) in BITS.iter().enumerate() {
                    for (dy, bit) in column.iter().enumerate() {
                        if bits & bit != 0 {
                            dots.insert((col * 2 + dx, row * 4 + dy));
                        }
                    }
                }
            }
        }
        dots
    }

    #[test]
    fn the_curve_follows_the_best_score_not_a_round_that_scored_below_it() {
        let (p, d) = (setback(), DaemonState::default());
        let c = Ctx {
            p: &p,
            d: &d,
            width: 80,
            colours: crate::look::Colours::Basic,
        };
        let text = page(&c, None).plain();
        assert!(
            text.contains("Best 30, after $2.00 spent, in round 2"),
            "{text}"
        );
        let dots = lit(&text);
        // At width 80 the chart is 69 cells, 137 dots across from $0 to the $4 spent now, and 31
        // down from 30 to 10. Round 1 scored 10 after $1 (x 34), round 2 30 after $2 (x 69) and
        // round 3 20 after $3 (x 103, y 16).
        let (one, two, three, now) = (34, 69, 103, 137);
        for x in one..=two {
            assert!(dots.contains(&(x, 31)), "best 10 at x {x}:\n{text}");
        }
        for y in 0..=31 {
            assert!(
                dots.contains(&(two, y)),
                "the step up to 30 at y {y}:\n{text}"
            );
        }
        for x in two..=now {
            assert!(dots.contains(&(x, 0)), "best 30 at x {x}:\n{text}");
        }
        assert!(dots.contains(&(three, 16)), "round 3's own score:\n{text}");
        let at_twenty: Vec<_> = dots.iter().filter(|(_, y)| *y == 16).collect();
        assert_eq!(
            at_twenty,
            [&(two, 16), &(three, 16)],
            "no line runs at round 3's score:\n{text}"
        );
    }

    #[test]
    fn prompt_cache_section_is_rendered_on_the_budget_page() {
        let f = x100_core::testing::fernleaf();
        let p = ProjectState::fold(&f.log).unwrap();
        let d = DaemonState::default();
        let c = Ctx {
            p: &p,
            d: &d,
            width: 80,
            colours: crate::look::Colours::Basic,
        };
        let text = page(&c, None).plain();
        assert!(text.contains("PROMPT CACHE"), "{text}");
        assert!(text.contains("74% cache hit"), "{text}");
        assert!(text.contains("13 of 24 turns warm"), "{text}");
        assert!(text.contains("Chief"), "{text}");
        assert!(text.contains("Leads"), "{text}");
        assert!(text.contains("Workers"), "{text}");
    }
}
