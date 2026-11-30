//! Seeds a running daemon for the evidence viewer's recording: uploads a recording and a text
//! file, then comments on a task with both as evidence, so the task's thread shows a recording
//! card and an artifact. Used by `screenshots/capture-viewer.sh`; not part of the app.
//!
//! With a video as well, the task's thread first gets that video as evidence, so its name line is
//! near the top, where the native capture of the video's playback can reach it.
//!
//! Usage: seed_viewer SOCKET PROJECT TASK RECORDING.gif [VIDEO.mp4]

use x100_client::{Client, Options};
use x100_core::comment::Target;
use x100_core::evidence::{EvidenceDraft, EvidenceKind};
use x100_core::id::{ProjectId, TaskId};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert!(
        args.len() == 5 || args.len() == 6,
        "usage: seed_viewer SOCKET PROJECT TASK RECORDING.gif [VIDEO.mp4]"
    );
    let project: ProjectId = args[2].parse().expect("a project id");
    let task: TaskId = args[3].parse().expect("a task id");
    let gif = std::fs::read(&args[4]).expect("the recording");
    let rt = tokio::runtime::Runtime::new().expect("a runtime");
    rt.block_on(async {
        let client = Client::connect(Options::new(args[1].clone(), "seed-viewer"))
            .await
            .expect("the daemon answers");
        if let Some(video) = args.get(5) {
            let clip = std::fs::read(video).expect("the video");
            let clip = client
                .upload_file(project, "clip.mp4", "video/mp4", clip)
                .await
                .expect("the video is held");
            client
                .comment_with_evidence(
                    project,
                    Target::Task(task),
                    "The clip from the run.",
                    None,
                    vec![EvidenceDraft {
                        kind: EvidenceKind::Artifact {
                            media_type: "video/mp4".into(),
                        },
                        summary: "The clip".into(),
                        file: Some(clip.id),
                        captured_on: None,
                    }],
                )
                .await
                .expect("the video is attached");
        }
        let recording = client
            .upload_file(project, "walkthrough.gif", "image/gif", gif)
            .await
            .expect("the recording is held");
        client
            .comment_with_evidence(
                project,
                Target::Task(task),
                "Recorded the walkthrough.",
                None,
                vec![EvidenceDraft {
                    kind: EvidenceKind::BrowserRecording {
                        of: "index.html".into(),
                        steps: vec![],
                    },
                    summary: "Walkthrough".into(),
                    file: Some(recording.id),
                    captured_on: None,
                }],
            )
            .await
            .expect("the recording is attached");
        let notes = client
            .upload_file(
                project,
                "run.log",
                "text/plain",
                b"step one: opened the page\nstep two: added the item\nstep three: the list shows it\n"
                    .to_vec(),
            )
            .await
            .expect("the log is held");
        client
            .comment_with_evidence(
                project,
                Target::Task(task),
                "The log from the run.",
                None,
                vec![EvidenceDraft {
                    kind: EvidenceKind::Artifact {
                        media_type: "text/plain".into(),
                    },
                    summary: "Run log".into(),
                    file: Some(notes.id),
                    captured_on: None,
                }],
            )
            .await
            .expect("the log is attached");
    });
    println!("seeded");
}
