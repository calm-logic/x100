use super::*;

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
            RemoveFile {
                project: prj,
                file: fil,
                unless_used: true,
            },
            Done {},
        ),
    ]
}
