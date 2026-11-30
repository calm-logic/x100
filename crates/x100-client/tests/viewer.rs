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

/// A file's own thread has no entry for the file, so the viewer opened there lists the project's
/// files: each once, in the order they were added, with the project's place and who added each.
#[test]
fn a_files_own_thread_lists_the_project_files_in_the_order_they_were_added() {
    use x100_client::viewer::{PROJECT_FILES, project_items};
    use x100_core::event::{Envelope, ProjectEvent, Seq};
    use x100_core::file::{ContentHash, FileRef};
    use x100_core::fold::ProjectState;
    use x100_core::id::FileId;
    use x100_core::party::{Actor, Party};
    use x100_core::testing::fernleaf;
    use x100_core::time::Timestamp;

    // Added after the fixture's own events, so they come last in the order they were added.
    fn add(state: &mut ProjectState, id: u128, name: &str, media_type: &str, by: Party) {
        let seq = Seq(state.seq().unwrap().0 + 1);
        let last = state.seq().map_or(0, |s| s.0);
        state
            .apply(&Envelope {
                seq,
                at: Timestamp::from_millis(9_000_000_000_000 + 1_000 * last),
                by: Actor::Builder,
                event: ProjectEvent::FileAdded(FileRef {
                    id: FileId::from_u128(id),
                    name: name.into(),
                    media_type: media_type.into(),
                    size: 4,
                    hash: ContentHash(format!("sha256:{id}")),
                    added_by: by,
                    attached_to: None,
                    evidence: None,
                }),
            })
            .unwrap();
    }

    let f = fernleaf();
    let mut state = ProjectState::fold(&f.log).unwrap();
    // The fixture already holds files: the two added here come after them, in this order. The id
    // order is the reverse of the order they were added in.
    let before = project_items(&state).len();
    add(&mut state, 31, "notes.txt", "text/plain", Party::Builder);
    add(
        &mut state,
        30,
        "form.gif",
        "image/gif",
        Party::Agent(f.tech),
    );

    let items = project_items(&state);
    let added = &items[before..];
    let names: Vec<&str> = added.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["notes.txt", "form.gif"], "added order: {items:?}");
    assert_eq!(added[0].kind, Kind::Text);
    assert_eq!(added[1].kind, Kind::Gif);
    assert!(
        items
            .iter()
            .all(|i| i.what == "File" && i.task == PROJECT_FILES)
    );
    assert_eq!(
        added[0].caption(),
        "File · the project's files · made by You"
    );
    assert_eq!(added[1].by, "Tech", "the agent that added it");

    // Opened on the second added file, the arrow keys go back to the first, and no further than
    // the list's start.
    let mut viewing = Viewing::open(items.clone(), FileId::from_u128(30)).expect("listed");
    assert_eq!(viewing.position(), (before + 2, items.len()));
    assert!(viewing.step(-1));
    assert_eq!(viewing.current().file, FileId::from_u128(31));
    let mut back = 0;
    while viewing.step(-1) {
        back += 1;
    }
    assert_eq!(
        viewing.position(),
        (1, items.len()),
        "stops at the first file"
    );
    assert_eq!(back, before + 1 - 1);
}
