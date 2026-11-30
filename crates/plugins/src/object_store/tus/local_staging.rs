use super::TusError;
use crate::object_store::{ObjectPath, ObjectStoreError};
use bytes::Bytes;
use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

pub(crate) fn resolve_local_staging(
    root: &Path,
    staging_prefix: &str,
    staging_name: &str,
) -> Result<PathBuf, TusError> {
    let mut path = root.to_path_buf();
    for segment in staging_prefix.trim_matches('/').split('/') {
        path.push(clean_local_segment(segment)?);
    }
    path.push(clean_local_segment(staging_name)?);
    Ok(path)
}

pub(crate) fn resolve_local_target(
    root: &Path,
    target_path: &ObjectPath,
) -> Result<PathBuf, TusError> {
    let mut path = root.to_path_buf();
    let mut empty = true;
    for part in target_path.parts() {
        path.push(clean_local_segment(part.as_ref())?);
        empty = false;
    }
    if empty {
        return Err(TusError::Rejected(
            "target object path must not be empty".to_owned(),
        ));
    }
    Ok(path)
}

fn clean_local_segment(segment: &str) -> Result<&str, TusError> {
    if segment.is_empty() || matches!(segment, "." | "..") || segment.contains(['/', '\\', ':']) {
        return Err(TusError::Rejected(format!(
            "invalid local object path segment {segment:?}"
        )));
    }
    let mut components = Path::new(segment).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(segment),
        _ => Err(TusError::Rejected(format!(
            "invalid local object path segment {segment:?}"
        ))),
    }
}

pub(crate) async fn create_local_staging_file(path: PathBuf) -> Result<(), TusError> {
    tokio::task::spawn_blocking(move || {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let _ = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)?;
        Ok::<(), std::io::Error>(())
    })
    .await
    .map_err(join_error)?
    .map_err(io_store_error)
}

pub(crate) async fn write_local_chunk(
    path: PathBuf,
    offset: u64,
    chunk: Bytes,
) -> Result<(), TusError> {
    tokio::task::spawn_blocking(move || {
        let mut file = OpenOptions::new().write(true).open(&path)?;
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(&chunk)?;
        file.sync_data()?;
        Ok::<(), std::io::Error>(())
    })
    .await
    .map_err(join_error)?
    .map_err(io_store_error)
}

pub(crate) async fn rename_local_file(staging: PathBuf, target: PathBuf) -> Result<(), TusError> {
    tokio::task::spawn_blocking(move || {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(&staging, &target)
    })
    .await
    .map_err(join_error)?
    .map_err(io_store_error)
}

pub(crate) async fn remove_local_file(path: PathBuf) -> Result<(), TusError> {
    tokio::task::spawn_blocking(move || match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    })
    .await
    .map_err(join_error)?
    .map_err(io_store_error)
}

fn join_error(error: tokio::task::JoinError) -> TusError {
    TusError::Store(ObjectStoreError::Store(object_store::Error::Generic {
        store: "LocalFileSystem",
        source: Box::new(error),
    }))
}

fn io_store_error(error: std::io::Error) -> TusError {
    TusError::Store(ObjectStoreError::Store(object_store::Error::Generic {
        store: "LocalFileSystem",
        source: Box::new(error),
    }))
}
