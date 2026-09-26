use kxed::plugins::livecell::{UploadHandler, UploadRequest, UploadedFile};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const MAX_UPLOAD_BYTES: usize = 5 * 1024 * 1024;
pub(crate) const MAX_FILES_PER_PAGE: usize = 4;
pub(crate) const MAX_STORED_FILES: usize = 256;
pub(crate) const MAX_STORED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SEGMENT_BYTES: usize = 128;

/// 共享卷（NFS/EFS）上的同步写可能阻塞数百毫秒，放到阻塞线程池，
/// 不占住处理 HTTP、WebSocket 与 Fabric 探针的 async worker。
pub(crate) fn handler(dir: PathBuf) -> UploadHandler {
    UploadHandler::new(move |request| {
        let dir = dir.clone();
        async move {
            kxed::tokio::task::spawn_blocking(move || store(&dir, request))
                .await
                .map_err(|error| error.to_string())?
        }
    })
}

/// 文件平铺为 `<dir>/<page>-<name>`，同名再次上传覆盖旧文件，每个 page 最多
/// `MAX_FILES_PER_PAGE` 个文件。page id 每次挂载新发，所以另有全目录的文件数与字节预算，
/// 超出时按修改时间淘汰最早的文件；计数与淘汰都扫描共享目录，因此跨节点一致。
pub(crate) fn store(dir: &Path, request: UploadRequest) -> Result<UploadedFile, String> {
    if request.bytes.len() > MAX_UPLOAD_BYTES {
        return Err(format!("upload exceeds {MAX_UPLOAD_BYTES} bytes"));
    }
    let prefix = format!("{}-", checked(&request.page)?);
    let filename = format!("{prefix}{}", checked(&request.name)?);
    std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    let mut stored = listing(dir)?;
    stored.retain(|file| file.name != filename);
    if stored
        .iter()
        .filter(|file| file.name.starts_with(&prefix))
        .count()
        >= MAX_FILES_PER_PAGE
    {
        return Err(format!("a page keeps at most {MAX_FILES_PER_PAGE} uploads"));
    }
    evict(dir, stored, request.bytes.len() as u64)?;
    publish(dir, &filename, &request.bytes)?;
    Ok(UploadedFile {
        token: format!("shared:{filename}"),
        name: request.name,
        content_type: request.content_type,
        size: request.bytes.len() as u64,
    })
}

struct StoredFile {
    name: String,
    bytes: u64,
    modified: SystemTime,
}

/// 以 `.` 开头的是写入中的临时文件，不计入预算，也不会与 `checked` 放行的名字重名。
fn listing(dir: &Path) -> Result<Vec<StoredFile>, String> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|err| err.to_string())? {
        let Ok(entry) = entry else { continue };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if name.starts_with('.') || !metadata.is_file() {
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

fn evict(dir: &Path, mut stored: Vec<StoredFile>, incoming: u64) -> Result<(), String> {
    stored.sort_by(|left, right| {
        left.modified
            .cmp(&right.modified)
            .then_with(|| left.name.cmp(&right.name))
    });
    let mut count = stored.len();
    let mut bytes: u64 = stored.iter().map(|file| file.bytes).sum();
    for oldest in stored {
        if count < MAX_STORED_FILES && bytes.saturating_add(incoming) <= MAX_STORED_BYTES {
            break;
        }
        match std::fs::remove_file(dir.join(&oldest.name)) {
            Ok(()) => {}
            // 另一节点可能同时淘汰了同一个文件。
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.to_string()),
        }
        count -= 1;
        bytes = bytes.saturating_sub(oldest.bytes);
    }
    Ok(())
}

/// 先写独占创建的临时文件再 rename，读方不会看到半写的文件。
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
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| std::fs::rename(&staging, dir.join(filename)));
    if let Err(err) = written {
        let _ = std::fs::remove_file(&staging);
        return Err(err.to_string());
    }
    Ok(())
}

/// 文件名直接拼接客户端给的 page 与 name，只放行不含路径分隔符、也不以 `.` 开头的安全字符集。
fn checked(text: &str) -> Result<&str, String> {
    let safe = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-');
    if text.is_empty()
        || text.len() > MAX_SEGMENT_BYTES
        || text.starts_with('.')
        || !text.bytes().all(safe)
    {
        return Err(format!("upload page and name must be 1..={MAX_SEGMENT_BYTES} bytes of [A-Za-z0-9._-] and must not start with '.'"));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed::plugins::livecell::Viewer;
    use std::sync::atomic::{AtomicU64, Ordering};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let name = format!(
                "kxed-livecell-cluster-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            Self(std::env::temp_dir().join(name).join("shared"))
        }

        fn files(&self) -> Vec<PathBuf> {
            let root = self.0.parent().unwrap();
            let mut pending = vec![root.to_path_buf()];
            let mut files = Vec::new();
            while let Some(dir) = pending.pop() {
                for entry in std::fs::read_dir(dir).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        pending.push(path)
                    } else {
                        files.push(path)
                    }
                }
            }
            files
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    fn request(page: &str, name: &str, bytes: &[u8]) -> UploadRequest {
        UploadRequest {
            page: page.to_owned(),
            field: "field:avatar".to_owned(),
            name: name.to_owned(),
            content_type: "image/png".to_owned(),
            bytes: bytes.to_vec(),
            viewer: Viewer::default(),
        }
    }

    #[test]
    fn upload_size_is_bounded() {
        let scratch = Scratch::new();
        let mut big = PNG.to_vec();
        big.resize(MAX_UPLOAD_BYTES + 1, 0);
        assert!(store(&scratch.0, request("p", "a.png", &big)).is_err());
        let stored = store(&scratch.0, request("p", "a.png", PNG)).unwrap();
        assert_eq!(stored.token, "shared:p-a.png");
        assert_eq!(std::fs::read(scratch.0.join("p-a.png")).unwrap(), PNG);
    }

    #[test]
    fn client_names_never_leave_the_shared_directory() {
        let scratch = Scratch::new();
        store(&scratch.0, request("p", "kept.png", PNG)).unwrap();
        for (page, name) in [
            ("p", "../../escaped"),
            ("../x", "a"),
            ("p", "a/../../b"),
            ("p", ".hidden"),
        ] {
            assert!(
                store(&scratch.0, request(page, name, PNG)).is_err(),
                "{page} {name}"
            );
        }
        let files = scratch.files();
        assert_eq!(files, [scratch.0.join("p-kept.png")]);
    }

    #[test]
    fn each_page_keeps_a_bounded_number_of_files() {
        let scratch = Scratch::new();
        for _ in 0..3 {
            for index in 0..MAX_FILES_PER_PAGE {
                store(&scratch.0, request("p", &format!("{index}.png"), PNG)).unwrap();
            }
        }
        assert_eq!(scratch.files().len(), MAX_FILES_PER_PAGE);
        assert!(store(&scratch.0, request("p", "extra.png", PNG)).is_err());
        store(&scratch.0, request("q", "extra.png", PNG)).unwrap();
    }

    #[test]
    fn fresh_pages_cannot_grow_the_shared_directory_without_bound() {
        let scratch = Scratch::new();
        let pages = MAX_STORED_FILES / MAX_FILES_PER_PAGE + 8;
        for page in 0..pages {
            for index in 0..MAX_FILES_PER_PAGE {
                store(
                    &scratch.0,
                    request(&format!("page{page}"), &format!("{index}.png"), PNG),
                )
                .unwrap();
                assert!(scratch.files().len() <= MAX_STORED_FILES);
            }
        }
        let newest = format!("page{}-{}.png", pages - 1, MAX_FILES_PER_PAGE - 1);
        assert_eq!(std::fs::read(scratch.0.join(newest)).unwrap(), PNG);
    }
}
