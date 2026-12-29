use x100_core::file::FileRef;
use x100_core::id::FileId;
use x100_core::repo_file::sniff;
use x100_orch::READ_IMAGES;
use x100_proto::{
    Bytes, Done, ErrorCode, FileContent, FileUploaded, ReadFile, RemoveFile, RpcError, UploadFile,
};

use super::{blocking, project, refused, store_error};
use crate::gateway::image::Image;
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

fn image_type(name: &str, bytes: &[u8]) -> Result<&'static str, RpcError> {
    let media_type = sniff(name, bytes).media_type;
    if READ_IMAGES.contains(&media_type) {
        return Ok(media_type);
    }
    Err(RpcError::new(
        ErrorCode::Rejected,
        format!(
            "{name} is not a PNG, JPEG, GIF or WebP image, the only files a paired phone sends or reads"
        ),
    ))
}

pub async fn upload_image(hub: &Hub, image: Image) -> Result<FileUploaded, RpcError> {
    let media_type = image_type(&image.name, &image.bytes)?.to_owned();
    let upload = UploadFile {
        project: image.project,
        name: image.name,
        media_type,
        data: Bytes(image.bytes),
    };
    self::upload(hub, upload).await
}

pub async fn read_image(hub: &Hub, p: ReadFile) -> Result<FileContent, RpcError> {
    let content = read(hub, p).await?;
    image_type(&content.file.name, &content.data.0)?;
    Ok(content)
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
