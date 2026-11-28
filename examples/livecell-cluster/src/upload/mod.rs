use kxed::plugins::livecell::{
    LiveError, LiveResult, LiveResultExt, UploadHandler, UploadLocality, UploadRequest,
    UploadTokenKey, UploadedFile, Viewer,
};
use kxed::tokio::sync::Semaphore;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(test)]
mod concurrency;
#[cfg(test)]
mod tests;

pub(crate) const MAX_UPLOAD_BYTES: usize = 5 * 1024 * 1024;
pub(crate) const MAX_FILES_PER_PAGE: usize = 4;
pub(crate) const MAX_STORED_FILES: usize = 256;
pub(crate) const MAX_STORED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SEGMENT_BYTES: usize = 128;
const LOCK_FILE: &str = ".upload.lock";

/// 同时落盘的上传数上限：共享卷挂起时阻塞线程无法取消，限制并发避免占满 tokio 阻塞池而饿死同池的 Fabric `lookup_host`。
const MAX_CONCURRENT_WRITES: usize = 16;

/// 共享卷（NFS/EFS）同步写放到阻塞线程池，避免占用处理 HTTP、WebSocket 与 Fabric 探针的 async worker；名额满时立即回 `Unavailable`（503 带 `Retry-After`）而不排队。
pub(crate) fn handler(dir: PathBuf, key: UploadTokenKey) -> UploadHandler {
    let writes = Arc::new(Semaphore::new(MAX_CONCURRENT_WRITES));
    let (discard_dir, discard_key) = (dir.clone(), key.clone());
    UploadHandler::new(move |request| {
        let dir = dir.clone();
        let key = key.clone();
        let permit = writes.clone().try_acquire_owned();
        async move {
            let Ok(permit) = permit else {
                return Err(LiveError::unavailable(format!(
                    "all {MAX_CONCURRENT_WRITES} upload writers are in use"
                )));
            };
            kxed::tokio::task::spawn_blocking(move || {
                let _permit = permit;
                store(&dir, &key, request)
            })
            .await
            .or_internal()?
        }
    })
    .on_discard(move |file, viewer| {
        let dir = discard_dir.clone();
        let key = discard_key.clone();
        async move {
            kxed::tokio::task::spawn_blocking(move || discard(&dir, &key, &file, &viewer))
                .await
                .or_internal()?
        }
    })
    .locality(UploadLocality::Shared)
}

/// 写完之后、浏览器拿到 200 之前失败的上传（例如 commit 时 page owner 已死）：按 token 里的文件名删除。
/// token 只认本集群为同一租户签发的，文件名再按 `checked` 核对一次，删不到共享目录之外。
pub(crate) fn discard(
    dir: &Path,
    key: &UploadTokenKey,
    file: &UploadedFile,
    viewer: &Viewer,
) -> LiveResult {
    let filename = key
        .open(&file.token, viewer)
        .and_then(|reference| reference.strip_prefix("shared:"))
        .ok_or_else(|| LiveError::not_found("upload not found"))?;
    let filename = checked(filename)?;
    let _lock = lock_directory(dir).or_internal()?;
    remove(dir, filename).or_internal()
}

/// page id 每次挂载新发，除每页限制外还需共享目录的全局预算。
/// 锁必须覆盖扫描、淘汰与发布，避免其他进程同时消费同一份剩余容量。
pub(crate) fn store(
    dir: &Path,
    key: &UploadTokenKey,
    request: UploadRequest,
) -> LiveResult<UploadedFile> {
    if request.bytes.len() > MAX_UPLOAD_BYTES {
        return Err(LiveError::invalid(format!(
            "upload exceeds {MAX_UPLOAD_BYTES} bytes"
        )));
    }
    let prefix = format!("{}-", checked(&request.page)?);
    let filename = format!("{prefix}{}", checked(&request.name)?);
    let _lock = lock_directory(dir).or_internal()?;
    let stored = listing(dir).or_internal()?;
    if stored
        .iter()
        .filter(|file| file.name != filename && file.name.starts_with(&prefix))
        .count()
        >= MAX_FILES_PER_PAGE
    {
        return Err(LiveError::invalid(format!(
            "a page keeps at most {MAX_FILES_PER_PAGE} uploads"
        )));
    }
    evict(dir, stored, request.bytes.len() as u64).or_internal()?;
    publish(dir, &filename, &request.bytes).or_internal()?;
    Ok(UploadedFile {
        // 字段值由浏览器写回，签名绑定文件与租户，页面的 `verify_token` 据此拒绝伪造或别家的 token。
        token: key.sign(&format!("shared:{filename}"), &request.viewer),
        name: request.name,
        content_type: request.content_type,
        size: request.bytes.len() as u64,
    })
}

/// 锁文件不可删除或替换，否则等待者可能锁住已解绑的 inode。关闭句柄即释放内核锁。
fn lock_directory(dir: &Path) -> std::io::Result<std::fs::File> {
    std::fs::create_dir_all(dir)?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))?;
    file.lock()?;
    Ok(file)
}

struct StoredFile {
    name: String,
    bytes: u64,
    modified: SystemTime,
}

impl StoredFile {
    /// 以 `.` 开头的是 `publish` 的临时文件，`checked` 放行的名字不会与它重名。
    fn staging(&self) -> bool {
        self.name.starts_with('.')
    }
}

/// 扫描失败必须终止写入，否则未计入的文件会绕过容量限制。
fn listing(dir: &Path) -> Result<Vec<StoredFile>, String> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|err| err.to_string())? {
        let entry = entry.map_err(|err| err.to_string())?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "upload directory contains a non-UTF-8 filename".to_owned())?;
        if name == LOCK_FILE {
            continue;
        }
        let metadata = entry.metadata().map_err(|err| err.to_string())?;
        if !metadata.is_file() {
            continue;
        }
        let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
        files.push(StoredFile {
            name,
            bytes: metadata.len(),
            modified,
        });
    }
    Ok(files)
}

fn evict(dir: &Path, stored: Vec<StoredFile>, incoming: u64) -> Result<(), String> {
    let mut kept = Vec::with_capacity(stored.len());
    for file in stored {
        // 持有独占锁时不可能有活跃写入，临时文件只能来自已结束的写入。
        if file.staging() {
            remove(dir, &file.name)?;
        } else {
            kept.push(file);
        }
    }
    kept.sort_by(|left, right| {
        left.modified
            .cmp(&right.modified)
            .then_with(|| left.name.cmp(&right.name))
    });
    let mut count = kept.len();
    let mut bytes = kept
        .iter()
        .fold(0_u64, |total, file| total.saturating_add(file.bytes));
    for oldest in kept {
        if count < MAX_STORED_FILES && bytes.saturating_add(incoming) <= MAX_STORED_BYTES {
            break;
        }
        remove(dir, &oldest.name)?;
        count -= 1;
        bytes = bytes.saturating_sub(oldest.bytes);
    }
    Ok(())
}

fn remove(dir: &Path, name: &str) -> Result<(), String> {
    match std::fs::remove_file(dir.join(name)) {
        Ok(()) => Ok(()),
        // 另一节点可能同时淘汰了同一个文件。
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.to_string()),
    }
}

/// 先写独占创建的临时文件并 fsync 后再 rename，随后 fsync 目录，确保读方与崩溃恢复都不会看到残缺文件。
fn publish(dir: &Path, filename: &str, bytes: &[u8]) -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let staging = dir.join(format!(
        ".{filename}.{}.{nanos}.{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&staging, dir.join(filename)));
    if let Err(err) = written {
        let _ = std::fs::remove_file(&staging);
        return Err(err.to_string());
    }
    std::fs::File::open(dir)
        .and_then(|directory| directory.sync_all())
        .map_err(|err| err.to_string())
}

/// 文件名直接拼接客户端给的 page 与 name，只放行不含路径分隔符、也不以 `.` 开头的安全字符集。
fn checked(text: &str) -> LiveResult<&str> {
    let safe = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-');
    if text.is_empty()
        || text.len() > MAX_SEGMENT_BYTES
        || text.starts_with('.')
        || !text.bytes().all(safe)
    {
        return Err(LiveError::invalid(format!(
            "upload page and name must be 1..={MAX_SEGMENT_BYTES} bytes of [A-Za-z0-9._-] and must not start with '.'"
        )));
    }
    Ok(text)
}
