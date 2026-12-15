use x100_core::event::ProjectEvent;
use x100_core::file::FileRef;
use x100_core::id::{FileId, ProjectId};
use x100_core::party::{Actor, Party};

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
        blocking(move || {
            let w = ctx.writer();
            let file = FileRef {
                id: new_id(w.clock(), FileId::new),
                name,
                media_type,
                size: bytes.len() as u64,
                hash: ctx.store.files.put(&bytes)?,
                added_by: Party::Builder,
                attached_to: None,
                evidence: None,
            };
            w.append(vec![(
                Actor::Builder,
                ProjectEvent::FileAdded(file.clone()),
            )])?;
            Ok(file)
        })
        .await
    }

    pub async fn remove_file(
        &self,
        project: ProjectId,
        file: FileId,
        unless_used: bool,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || {
            let w = ctx.writer();
            let hash = w
                .read(|s| s.file(file).map(|f| f.file.hash.clone()))
                .ok_or_else(|| Refused::NotFound(format!("no file {file}")))?;
            if unless_used && w.read(|s| s.file_in_use(file)) {
                return Err(Refused::WrongState(format!("file {file} is used")));
            }
            w.append(vec![(Actor::Builder, ProjectEvent::FileRemoved { file })])?;
            if !w.read(|s| s.files().any(|f| f.file.hash == hash)) {
                ctx.store.files.remove(&hash)?;
            }
            Ok(())
        })
        .await
    }
}
