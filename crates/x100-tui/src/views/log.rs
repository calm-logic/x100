//! The Log tab: every action by every agent, newest first.

use crate::logfeed::LogFeed;
use crate::page::{BOLD, DIM, Page, cell, clip, span, spans};

pub fn page(feed: &LogFeed, width: usize) -> Page {
    let mut page = Page::new();
    page.text(if feed.audit {
        "Audit: every event · a: compact outcomes"
    } else {
        "Compact outcomes · a: audit"
    });
    if feed.lines.is_empty() {
        page.text("Nothing has happened yet. Every action by every agent is listed here.");
        return page;
    }
    use x100_client::loglines::View;
    page.text(if feed.housekeeping {
        "h: hide housekeeping"
    } else {
        "h: show housekeeping"
    });
    let rows = feed.lines.view(if feed.audit {
        View::Audit
    } else if feed.housekeeping {
        View::Housekeeping
    } else {
        View::Compact
    });
    for r in rows {
        let used = 17 + 16;
        page.line(spans(vec![
            span(cell(&r.at, 16), DIM),
            span(" ", Default::default()),
            span(cell(&r.who, 14), BOLD),
            span(
                clip(&r.text, width.saturating_sub(used + 1)),
                Default::default(),
            ),
        ]));
    }
    page
}

#[cfg(test)]
#[path = "../../../x100-client/tests/common/outcomes.rs"]
mod outcomes;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_housekeeping_and_audit_share_the_outcome_matrix() {
        let (events, p, start) = outcomes::fixture();
        let d = x100_core::fold::DaemonState::default();
        let mut feed = LogFeed::default();
        feed.lines.add_newer(
            &events[start..],
            &x100_client::wording::Names {
                project: &p,
                daemon: &d,
                files: &Default::default(),
            },
        );
        assert_eq!(page(&feed, 10000).plain().lines().count(), 21);
        feed.housekeeping = true;
        assert_eq!(page(&feed, 10000).plain().lines().count(), 21);
        feed.audit = true;
        let raw = page(&feed, 10000).plain();
        assert_eq!(raw.lines().count(), 34);
        for word in ["medium", "high", "held", "denied", "parity failure"] {
            assert!(raw.to_lowercase().contains(word), "{word}: {raw}");
        }
    }
}
