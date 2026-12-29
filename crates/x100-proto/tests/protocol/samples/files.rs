use x100_core::git::CommitSummary;
use x100_core::review::{Changed, DiffLine, FileBody, FileDiff, FileStatus, Hunk, LineKind};

use super::*;

fn studies() -> CommitSummary {
    CommitSummary {
        commit: CommitId("b345a9ed0c8f4be2a1d7c65930e84f1b2a6d9c07".into()),
        parents: vec![CommitId("5a6f2203c1d94e7fb08a36c2e517d4980fb2c6ae".into())],
        author: "Ada Countess".into(),
        at: at(30),
        subject: "Add the brand studies".into(),
    }
}

pub(super) fn samples(prj: ProjectId, agt: AgentId, fil: FileId) -> Vec<Sample> {
    let run = id(RunId::new, 4);
    vec![
        s(
            UploadFile {
                project: prj,
                name: "sketch.png".into(),
                media_type: "image/png".into(),
                data: Bytes(b"\x89PNG not really".to_vec()),
            },
            FileUploaded { file: file_ref() },
        ),
        s(
            UploadImagePart {
                project: prj,
                name: "sketch.png".into(),
                size: 48213,
                offset: 45000,
                data: Bytes(b"the last bytes".to_vec()),
            },
            ImagePartTaken {
                file: Some(file_ref()),
            },
        ),
        s(
            ReadFile {
                project: prj,
                file: fil,
            },
            FileContent {
                file: file_ref(),
                data: Bytes(b"\x89PNG not really".to_vec()),
            },
        ),
        s(
            ReadPath {
                project: prj,
                path: "src/main.rs".into(),
                from: FileFrom::Run { agent: agt, run },
                offset: 0,
            },
            PathContent {
                path: "src/main.rs".into(),
                absolute: "/home/ada/fernleaf/.x100/worktrees/0000000002-0000000004/src/main.rs"
                    .into(),
                read_from: ReadFrom::Run { agent: agt, run },
                size: 13,
                kind: x100_core::repo_file::FileKind::Text,
                media_type: "text/plain".into(),
                offset: 0,
                data: Bytes(b"fn main() {}\n".to_vec()),
                cut: false,
            },
        ),
        s(
            FindPaths {
                readable: false,
                project: prj,
                from: FileFrom::Main,
                paths: vec!["src/main.rs".into(), "src/gone.rs".into()],
            },
            FoundPaths {
                found: vec![
                    Some(FoundPath {
                        path: "src/main.rs".into(),
                        from: FileFrom::Main,
                    }),
                    None,
                ],
            },
        ),
        s(
            ListFolder {
                project: prj,
                path: "brand".into(),
                from: FileFrom::Main,
            },
            Folder {
                path: "brand".into(),
                read_from: ReadFrom::Main {
                    commit: studies().commit,
                },
                entries: vec![
                    FolderEntry {
                        name: "marks".into(),
                        kind: EntryKind::Folder,
                    },
                    FolderEntry {
                        name: "studies.md".into(),
                        kind: EntryKind::File,
                    },
                ],
                withheld: 1,
                cut: false,
            },
        ),
        s(
            ReadHistory {
                project: prj,
                head: None,
                skip: 0,
            },
            History {
                head: studies().commit,
                skip: 0,
                commits: vec![studies()],
                more: true,
            },
        ),
        s(
            ReadCommit {
                project: prj,
                commit: studies().commit,
                page: 0,
            },
            CommitDiff {
                commit: studies(),
                message: "Three directions for the mark.".into(),
                base: studies().parents.first().cloned(),
                changed: vec![Changed {
                    path: "brand/studies.md".into(),
                    old_path: None,
                    status: FileStatus::Added,
                    added: Some(1),
                    removed: Some(0),
                    page: 0,
                }],
                files: vec![FileDiff {
                    path: "brand/studies.md".into(),
                    old_path: None,
                    status: FileStatus::Added,
                    body: FileBody::Hunks(vec![Hunk {
                        old_start: 0,
                        new_start: 1,
                        header: String::new(),
                        lines: vec![DiffLine {
                            kind: LineKind::Added,
                            old: None,
                            new: Some(1),
                            text: "# Studies".into(),
                        }],
                    }]),
                }],
                total: ChangeTotal {
                    files: 1,
                    added: 1,
                    removed: 0,
                },
                page: 0,
                pages: 1,
            },
        ),
        s(
            FindCommits {
                project: prj,
                names: vec![studies().commit.0[..7].into(), "0000000".into()],
            },
            FoundCommits {
                found: vec![Some(studies().commit), None],
            },
        ),
        s(
            RemoveFile {
                project: prj,
                file: fil,
                unless_used: true,
            },
            Done {},
        ),
    ]
}
