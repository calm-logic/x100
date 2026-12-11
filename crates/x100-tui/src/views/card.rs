use x100_client::{waiting, words};
use x100_core::need::Need;

use super::Ctx;
use crate::page::{ACCENT, BOLD, DIM, Page, Target, WARN, clip, span, spans};

pub fn draw(page: &mut Page, c: &Ctx, need: &Need) {
    let w = &need.waiting;
    let when = words::when(w.since, words::now(), &words::local_zone());
    let label = format!("■ {} · {when}", waiting::label(w));
    page.blank();
    match &need.settled {
        Some(_) => page.styled(label, DIM),
        None => page.row(
            spans(vec![span(label, WARN.patch(BOLD))]),
            Target::Card(Box::new(w.clone())),
        ),
    };
    page.paragraph(&waiting::title(Some(c.p), c.d, w), "  ", c.width);
    for line in waiting::detail(Some(c.p), c.d, w)
        .iter()
        .flat_map(|d| d.lines())
    {
        page.styled(clip(&format!("    {line}"), c.width), DIM);
    }
    if let Some(settled) = &need.settled {
        page.styled(format!("  {}", waiting::settled(c.p, c.d, settled)), DIM);
        return;
    }
    let mut buttons = vec![span(" ", DIM)];
    for (key, act) in crate::cards::keys(w) {
        buttons.push(span(format!(" [{key}] "), ACCENT));
        buttons.push(span(waiting::act(act), BOLD));
    }
    if buttons.len() > 1 {
        page.line(spans(buttons));
    }
}
