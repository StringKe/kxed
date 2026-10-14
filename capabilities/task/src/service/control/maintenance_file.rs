//! 没有打开 Task 存储时维护状态的落点：工作目录下的一个文件，内容与共享控制行的 payload 相同，
//! 文件不存在就是没有维护。同一台机器、同一工作目录的进程读到同一份，跨机器的进程读不到。

use super::maintenance::MaintenanceError;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub(super) async fn read(path: PathBuf) -> Result<Option<String>, MaintenanceError> {
    blocking(path, |path| match std::fs::read_to_string(path) {
        Ok(payload) => Ok(Some(payload.trim().to_owned())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    })
    .await
}

/// `None` 删除文件。先写同目录的临时文件再改名，读取方不会读到写了一半的内容。
pub(super) async fn write(path: PathBuf, payload: Option<String>) -> Result<(), MaintenanceError> {
    blocking(path, move |path| {
        let Some(payload) = payload else {
            return match std::fs::remove_file(path) {
                Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        };
        let staging = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&staging, payload)
            .and_then(|()| std::fs::rename(&staging, path))
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&staging);
            })
    })
    .await
}

async fn blocking<T: Send + 'static>(
    path: PathBuf,
    work: impl FnOnce(&Path) -> std::io::Result<T> + Send + 'static,
) -> Result<T, MaintenanceError> {
    let shown = path.display().to_string();
    let reason = match tokio::task::spawn_blocking(move || work(&path)).await {
        Ok(Ok(value)) => return Ok(value),
        Ok(Err(error)) => error.to_string(),
        Err(error) => error.to_string(),
    };
    Err(MaintenanceError::File {
        path: shown,
        reason,
    })
}
