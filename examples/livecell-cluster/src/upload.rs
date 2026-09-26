use kxed::plugins::livecell::{UploadHandler, UploadRequest, UploadedFile};
use std::path::{Path, PathBuf};

pub(crate) const MAX_UPLOAD_BYTES: usize = 5 * 1024 * 1024;
pub(crate) const MAX_FILES_PER_PAGE: usize = 4;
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
/// `MAX_FILES_PER_PAGE` 个文件；计数按前缀扫描共享目录，因此跨节点一致。
pub(crate) fn store(dir: &Path, request: UploadRequest) -> Result<UploadedFile, String> {
    if request.bytes.len() > MAX_UPLOAD_BYTES {
        return Err(format!("upload exceeds {MAX_UPLOAD_BYTES} bytes"));
    }
    let prefix = format!("{}-", checked(&request.page)?);
    let filename = format!("{prefix}{}", checked(&request.name)?);
    std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    let target = dir.join(&filename);
    if !target.exists() {
        let stored = std::fs::read_dir(dir)
            .map_err(|err| err.to_string())?
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with(&prefix))
            })
            .count();
        if stored >= MAX_FILES_PER_PAGE {
            return Err(format!("a page keeps at most {MAX_FILES_PER_PAGE} uploads"));
        }
    }
    std::fs::write(&target, &request.bytes).map_err(|err| err.to_string())?;
    Ok(UploadedFile {
        token: format!("shared:{filename}"),
        name: request.name,
        content_type: request.content_type,
        size: request.bytes.len() as u64,
    })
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
}
