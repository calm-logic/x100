use x100_core::file::FileRef;
use x100_core::id::FileId;
use x100_proto::{
    Bytes, Done, ErrorCode, FileContent, FileUploaded, ReadFile, RemoveFile, RpcError, UploadFile,
};

use super::{blocking, project, refused, store_error};
use crate::hub::Hub;

pub async fn upload(hub: &Hub, p: UploadFile) -> Result<FileUploaded, RpcError> {
    if p.name.trim().is_empty() {
        return Err(RpcError::new(
            ErrorCode::InvalidParams,
            "a file needs a name",
        ));
    }
    let file = hub
        .orch
        .upload_file(p.project, p.name, p.media_type, p.data.0)
        .await
        .map_err(refused)?;
    Ok(FileUploaded { file })
}

fn record(store: &x100_store::ProjectStore, id: FileId) -> Result<FileRef, RpcError> {
    store
        .log
        .with_state(|s| s.file(id).map(|f| f.file.clone()))
        .ok_or_else(|| RpcError::new(ErrorCode::NotFound, format!("no file {id}")))
}

pub async fn read(hub: &Hub, p: ReadFile) -> Result<FileContent, RpcError> {
    let store = project(hub, p.project)?;
    let file = record(&store, p.file)?;
    let (files, hash) = (store.files.clone(), file.hash.clone());
    let data = blocking(move || files.read(&hash))
        .await
        .map_err(|e| store_error(&e))?;
    Ok(FileContent {
        file,
        data: Bytes(data),
    })
}

pub async fn remove(hub: &Hub, p: RemoveFile) -> Result<Done, RpcError> {
    hub.orch
        .remove_file(p.project, p.file, p.unless_used)
        .await
        .map_err(refused)?;
    Ok(Done {})
}
