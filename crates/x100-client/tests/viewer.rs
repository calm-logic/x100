//! The evidence viewer's list and caption, from a thread's entries: each file once, what it is,
//! its task and who made it, and where the arrow keys go.

use x100_client::roadmap::{AttachedEvidence, AttachedFile, Entry, What, Who};
use x100_client::viewer::{Kind, Viewing, kind, thread_items};
use x100_core::id::{AgentId, EvidenceId, FileId};

const TECH: AgentId = AgentId::from_u128(2);
const FIRST: FileId = FileId::from_u128(10);
const SECOND: FileId = FileId::from_u128(11);
const THIRD: FileId = FileId::from_u128(12);

fn recording(file: FileId, name: &str, media_type: &str) -> Entry {
    Entry {
        at: "10:00".into(),
        who: Who::Agent {
            id: TECH,
            role: "Tech".into(),
        },
        what: What::Recording {
            file,
            name: name.into(),
            media_type: media_type.into(),
            how: String::new(),
            comments: 0,
        },
    }
}

fn comment_with(file: FileId, name: &str, media_type: &str) -> Entry {
    Entry {
        at: "10:05".into(),
        who: Who::Builder,
        what: What::Comment {
            body: "Look at this".into(),
            answers: None,
            line: None,
            evidence: vec![AttachedEvidence {
                id: EvidenceId::from_u128(100),
                environment: "Local".into(),
                kind: "Screenshot".into(),
                detail: None,
                summary: name.into(),
                file: Some(AttachedFile {
                    id: file,
                    name: name.into(),
                    media_type: media_type.into(),
                }),
            }],
        },
    }
}

#[test]
fn kinds_follow_the_media_type() {
    assert_eq!(kind("image/gif"), Kind::Gif);
    assert_eq!(kind("image/png"), Kind::Image);
    assert_eq!(kind("video/mp4"), Kind::Video);
    assert_eq!(kind("text/plain"), Kind::Text);
    assert_eq!(kind("application/json"), Kind::Text);
    assert_eq!(kind("application/zip"), Kind::Other);
}

#[test]
fn a_file_shared_by_two_entries_is_listed_once_in_order() {
    // Two evidence items on one file, as the duplicate card on T-005 has them: one list entry.
    let entries = vec![
        recording(FIRST, "run.gif", "image/gif"),
        comment_with(FIRST, "run.gif", "image/gif"),
        comment_with(SECOND, "log.txt", "text/plain"),
    ];
    let items = thread_items("T-005 Evidence", &entries);
    let files: Vec<FileId> = items.iter().map(|i| i.file).collect();
    assert_eq!(files, [FIRST, SECOND]);
    assert_eq!(items[0].what, "Recording");
    assert_eq!(items[1].what, "Evidence");
    assert_eq!(items[1].kind, Kind::Text);
}

#[test]
fn the_caption_says_what_task_and_who_made_it() {
    let items = thread_items(
        "T-005 Evidence",
        &[recording(FIRST, "run.gif", "image/gif")],
    );
    assert_eq!(
        items[0].caption(),
        "Recording · T-005 Evidence · made by Tech"
    );
}

#[test]
fn arrows_step_through_the_list_and_stop_at_both_ends() {
    let items = thread_items(
        "T-005",
        &[
            recording(FIRST, "a.gif", "image/gif"),
            recording(SECOND, "b.png", "image/png"),
            recording(THIRD, "c.txt", "text/plain"),
        ],
    );
    let mut v = Viewing::open(items, SECOND).expect("the file is in the list");
    assert_eq!(v.position(), (2, 3));
    assert_eq!(v.current().file, SECOND);
    assert!(v.step(1));
    assert_eq!(v.current().file, THIRD);
    assert!(!v.step(1), "no wrap past the last item");
    assert_eq!(v.position(), (3, 3));
    assert!(v.step(-2));
    assert!(!v.step(-1), "no wrap before the first item");
    assert_eq!(v.current().file, FIRST);
}

#[test]
fn a_file_not_in_the_list_does_not_open() {
    let items = thread_items("T-005", &[recording(FIRST, "a.gif", "image/gif")]);
    assert!(Viewing::open(items, SECOND).is_none());
    assert!(Viewing::open(Vec::new(), FIRST).is_none());
}
