use x100_core::event::ProjectEvent;
use x100_core::file::FileRef;
use x100_core::id::{FileId, ProjectId};
use x100_core::party::{Actor, Party};

use crate::ctx::Writer;
use crate::{Orchestrator, Refused, blocking, ids::new_id};

impl Orchestrator {
    pub async fn upload_file(
        &self,
        project: ProjectId,
        name: String,
        media_type: String,
        bytes: Vec<u8>,
    ) -> Result<FileRef, Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || add(&ctx.writer(), name, media_type, &bytes)).await
    }

    pub async fn remove_file(
        &self,
        project: ProjectId,
        file: FileId,
        unless_used: bool,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || remove(&ctx.writer(), file, unless_used)).await
    }
}

fn add(w: &Writer, name: String, media_type: String, bytes: &[u8]) -> Result<FileRef, Refused> {
    let file = FileRef {
        id: new_id(w.clock(), FileId::new),
        name,
        media_type,
        size: bytes.len() as u64,
        hash: w.keep_bytes(bytes)?,
        added_by: Party::Builder,
        attached_to: None,
        evidence: None,
    };
    w.append(vec![(
        Actor::Builder,
        ProjectEvent::FileAdded(file.clone()),
    )])?;
    Ok(file)
}

fn remove(w: &Writer, file: FileId, unless_used: bool) -> Result<(), Refused> {
    let hash = w
        .read(|s| s.file(file).map(|f| f.file.hash.clone()))
        .ok_or_else(|| Refused::NotFound(format!("no file {file}")))?;
    if unless_used && w.read(|s| s.file_in_use(file)) {
        return Err(Refused::WrongState(format!("file {file} is used")));
    }
    w.append(vec![(Actor::Builder, ProjectEvent::FileRemoved { file })])?;
    w.drop_bytes(&hash)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use x100_core::action::{Action, ActionState};
    use x100_core::evidence::{Evidence, Step};
    use x100_core::git::CommitId;
    use x100_core::project::SettingChange;
    use x100_core::review::{CheckCommand, CheckOutcome, CheckRun, MergeKey};
    use x100_core::task::TaskEvent;
    use x100_core::testing::{LogBuilder, fernleaf};
    use x100_recorder::{Record, Recording, Start};

    use super::*;
    use crate::ctx::ProjectCtx;
    use crate::evidence::{Pending, finish};
    use crate::tools::RecordJob;

    const SAME: &[u8] = b"The same bytes";

    struct Recorded;

    #[async_trait]
    impl Record for Recorded {
        async fn record(&self, _: Start, _: Vec<Step>) -> Result<Recording, String> {
            Ok(Recording {
                gif: SAME.to_vec(),
                frames: 1,
            })
        }
    }

    struct Race {
        ctx: Arc<ProjectCtx>,
        upload: FileRef,
        merge: Action,
        key: MergeKey,
        command: CheckCommand,
        commit: CommitId,
        _dir: tempfile::TempDir,
    }

    impl Race {
        fn new() -> Race {
            let log = fernleaf().log;
            let (at, task) = log
                .iter()
                .enumerate()
                .find_map(|(i, e)| match e.event {
                    ProjectEvent::Task {
                        task,
                        event: TaskEvent::Merged { .. },
                    } => Some((i, task)),
                    _ => None,
                })
                .unwrap();
            let mut b = LogBuilder::after(log[..at].to_vec());
            let key = b.state().merge_key(task).unwrap();
            let merge = b
                .state()
                .actions()
                .find(|a| a.state == ActionState::Allowed)
                .unwrap()
                .action
                .clone();
            let command = CheckCommand {
                command: "make check".into(),
                dir: Default::default(),
                limit: std::time::Duration::from_secs(60),
                network: false,
            };
            let commit = CommitId("c".repeat(40));
            b.push(
                Actor::Builder,
                ProjectEvent::SettingChanged(SettingChange::Check(Some(command.clone()))),
            );
            b.push(
                Actor::Daemon,
                ProjectEvent::MergePrepared {
                    run: key.run,
                    task: key.task,
                    commit: commit.clone(),
                },
            );
            let dir = tempfile::tempdir().unwrap();
            let ctx = ProjectCtx::holding(dir.path(), b.finish());
            let upload = add(
                &ctx.writer(),
                "upload.txt".into(),
                "text/plain".into(),
                SAME,
            )
            .unwrap();
            Race {
                ctx,
                upload,
                merge,
                key,
                command,
                commit,
                _dir: dir,
            }
        }

        fn checked(&self, commit: CommitId) {
            let run = CheckRun {
                run: self.key.run,
                task: self.key.task,
                commit,
                tree: "t".repeat(40),
                of: self.command.runs(),
                outcome: CheckOutcome::Passed,
                output: "ok".into(),
                took: Default::default(),
                reused: None,
                log: None,
            };
            crate::check::record(&self.ctx, run, Some(SAME.to_vec())).unwrap();
        }

        fn recorded(&self) {
            let evidence = Evidence {
                task: self.key.task.unwrap(),
                of: "index.html".into(),
                steps: vec![],
            };
            let pending = Pending {
                action: self.merge.clone(),
                job: RecordJob {
                    start: Start::Url("http://127.0.0.1".into()),
                    evidence,
                    name: "page.gif".into(),
                },
                tell: false,
            };
            let finished = finish(
                Arc::clone(&self.ctx),
                Some(Arc::new(Recorded)),
                Box::new(pending),
            );
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(finished).unwrap();
        }

        fn upload_removed_while_at_the_writer(&self, work: impl FnOnce() + Send) {
            std::thread::scope(|threads| {
                let writer = self.ctx.writer();
                let (arrived, arrivals) = std::sync::mpsc::channel();
                self.ctx.at_the_writer.set(arrived).unwrap();
                threads.spawn(work);
                arrivals.recv().unwrap();
                remove(&writer, self.upload.id, true).unwrap();
            });
        }

        fn names_with_the_same_bytes(&self) -> Vec<String> {
            self.ctx.store.log.with_state(|s| {
                s.files()
                    .filter(|f| f.file.hash == self.upload.hash)
                    .map(|f| f.file.name.clone())
                    .collect()
            })
        }

        fn bytes(&self) -> Option<Vec<u8>> {
            self.ctx.store.files.read(&self.upload.hash).ok()
        }
    }

    #[test]
    fn a_recording_keeps_its_bytes_when_the_last_upload_of_them_is_removed_meanwhile() {
        let race = Race::new();
        race.upload_removed_while_at_the_writer(|| race.recorded());
        assert_eq!(race.names_with_the_same_bytes(), ["page.gif"]);
        assert_eq!(race.bytes().as_deref(), Some(SAME));
    }

    #[test]
    fn a_checks_output_keeps_its_bytes_when_the_last_upload_of_them_is_removed_meanwhile() {
        let race = Race::new();
        race.upload_removed_while_at_the_writer(|| race.checked(race.commit.clone()));
        let names = race.names_with_the_same_bytes();
        assert!(
            matches!(names.as_slice(), [only] if only.starts_with("check-")),
            "{names:?}"
        );
        assert_eq!(race.bytes().as_deref(), Some(SAME));
    }

    #[test]
    fn a_check_nobody_waits_for_leaves_only_the_bytes_another_file_has() {
        let race = Race::new();
        let stale = || race.checked(CommitId("d".repeat(40)));
        stale();
        assert_eq!(race.names_with_the_same_bytes(), ["upload.txt"]);
        assert_eq!(race.bytes().as_deref(), Some(SAME));
        remove(&race.ctx.writer(), race.upload.id, true).unwrap();
        stale();
        assert_eq!(race.bytes(), None);
    }
}
