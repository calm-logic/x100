//! Which evidence shows inline in chat and which files it names, once each (PRD-103): a recording
//! or a screenshot with a file shows; a command log, a metric or a file-less item does not; and
//! one file posted twice is one card.

use x100_core::evidence::{EvidenceItem, EvidenceKind, inline_files, shows_inline};
use x100_core::id::{CommentId, EnvironmentId, EvidenceId, FileId, TaskId};
use x100_core::party::Party;

fn item(n: u128, kind: EvidenceKind, file: Option<FileId>) -> EvidenceItem {
    EvidenceItem {
        id: EvidenceId::from_u128(n),
        task: TaskId::from_u128(1),
        comment: None::<CommentId>,
        captured_on: EnvironmentId::from_u128(1),
        by: Party::Builder,
        kind,
        file,
        summary: format!("item {n}"),
    }
}

fn shot() -> EvidenceKind {
    EvidenceKind::Screenshot {
        of: "index.html".into(),
    }
}

#[test]
fn a_recording_or_screenshot_with_a_file_shows_and_nothing_else_does() {
    let f = FileId::from_u128(9);
    assert!(shows_inline(&item(1, shot(), Some(f))));
    assert!(shows_inline(&item(
        2,
        EvidenceKind::BrowserRecording {
            of: "index.html".into(),
            steps: vec![]
        },
        Some(f)
    )));
    assert!(
        !shows_inline(&item(3, shot(), None)),
        "no file, nothing to show"
    );
    assert!(
        !shows_inline(&item(
            4,
            EvidenceKind::CommandLog {
                command: "cargo test".into(),
                exit_code: Some(0)
            },
            Some(f)
        )),
        "a command log stays on its task"
    );
}

#[test]
fn one_file_posted_twice_is_one_card_in_the_order_given() {
    let a = FileId::from_u128(10);
    let b = FileId::from_u128(11);
    let items = [
        item(1, shot(), Some(a)),
        item(2, shot(), Some(b)),
        item(3, shot(), Some(a)),
        item(
            4,
            EvidenceKind::Metric {
                name: "p99".into(),
                value: "4".into(),
                unit: None,
            },
            Some(b),
        ),
    ];
    assert_eq!(inline_files(&items), vec![a, b]);
}
