//! `object_store.local.root` 运行中失去写权限（500 终局）、所在卷写满（503 暂不可用），以及上传途中请求体出错：写入在 `timeout` 之前失败，
//! 目录里不留下对象或 `<key>#<n>` 暂存文件。写满用例只在 macOS 上编译：`hdiutil` 不需要 root 就能挂小磁盘镜像，Linux 的小 tmpfs 与 loop 设备都要 root。

use axum::http::StatusCode;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::{ObjectStoreClient, ObjectStoreError, ObjectStorePlugin};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path as FsPath, PathBuf};

#[cfg(any(target_os = "macos", feature = "multipart"))]
const MIB: usize = 1024 * 1024;

async fn boot(root: &FsPath) -> RunningPluginHarness {
    PluginHarness::new()
        .config_override("object_store.local.root", root.display().to_string())
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await
        .unwrap()
}

/// `root` 下全部普通文件的相对路径，包括 `LocalFileSystem` 的暂存文件。
fn files(root: &FsPath) -> Vec<String> {
    let mut found: Vec<String> = walkdir::WalkDir::new(root)
        .into_iter()
        .map(Result::unwrap)
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| {
            entry
                .path()
                .strip_prefix(root)
                .unwrap()
                .display()
                .to_string()
        })
        .collect();
    found.sort();
    found
}

/// 卷写满这类 IO 错误是 `Generic`：按暂不可用回 503，且不是等满 `timeout` 的 `TimedOut`。
#[cfg(target_os = "macos")]
fn assert_unavailable(error: ObjectStoreError) {
    assert!(
        error.is_unavailable() && !matches!(error, ObjectStoreError::TimedOut),
        "{error:?}"
    );
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.code(), Some("object_store_unavailable"));
}

/// 没有写权限重试也不会成功：500 `object_store_failed`，`Settled`。
fn assert_denied(error: ObjectStoreError) {
    assert!(!error.is_unavailable(), "{error:?}");
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(response.code(), Some("object_store_failed"));
    assert_eq!(response.class(), FailureClass::Settled);
}

/// 把目录改成只读，丢弃时改回，临时目录才删得掉。
struct ReadOnlyDirectory(PathBuf);

impl ReadOnlyDirectory {
    fn set(directory: &FsPath) -> Self {
        let mode = std::fs::Permissions::from_mode(0o555);
        std::fs::set_permissions(directory, mode).unwrap();
        Self(directory.to_owned())
    }
}

impl Drop for ReadOnlyDirectory {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[tokio::test]
async fn a_directory_that_loses_write_permission_fails_writes_and_leaves_no_files() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("objects");
    let mut running = boot(&root).await;
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let kept = Path::from("kept.txt");
    stores.put(&kept, "before").await.unwrap();

    let _read_only = ReadOnlyDirectory::set(&root);
    assert!(
        std::fs::write(root.join("probe"), "x").is_err(),
        "run this case as a non-root user: root ignores directory permissions"
    );
    assert_denied(stores.put(&Path::from("new.txt"), "x").await.unwrap_err());
    assert_denied(
        stores
            .put(&Path::from("nested/new.txt"), "x")
            .await
            .unwrap_err(),
    );
    assert_denied(stores.writer(&Path::from("large.bin")).await.unwrap_err());
    assert_eq!(stores.get(&kept).await.unwrap().as_ref(), b"before");
    assert_eq!(files(&root), ["kept.txt"]);
    running.shutdown().await.unwrap();
}

#[cfg(target_os = "macos")]
mod full_volume {
    use super::{assert_unavailable, boot, files, MIB};
    use kxed_core::testing::STORAGE_SETTLE;
    use kxed_plugin_object_store::object_store::path::Path;
    use kxed_plugin_object_store::ObjectStoreClient;
    use std::path::{Path as FsPath, PathBuf};
    use std::process::Command;

    /// 2 MiB 的 HFS+ 磁盘镜像，`-nobrowse` 挂载不出现在 Finder 里，丢弃时卸载。
    struct Volume {
        mountpoint: PathBuf,
    }

    fn hdiutil(arguments: &[&std::ffi::OsStr]) {
        let output = Command::new("hdiutil")
            .args(arguments)
            .output()
            .expect("hdiutil runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "hdiutil {arguments:?}: {stderr}");
    }

    impl Volume {
        fn attach(directory: &FsPath) -> Self {
            let image = directory.join("full.dmg");
            let mountpoint = directory.join("volume");
            std::fs::create_dir(&mountpoint).unwrap();
            let create = [
                "create",
                "-size",
                "2m",
                "-fs",
                "HFS+",
                "-volname",
                "kxed-full",
                "-layout",
                "NONE",
            ];
            let mut arguments: Vec<&std::ffi::OsStr> =
                create.iter().map(|word| word.as_ref()).collect();
            arguments.push(image.as_os_str());
            hdiutil(&arguments);
            let attach = ["attach", "-nobrowse", "-noautoopen", "-mountpoint"];
            let mut arguments: Vec<&std::ffi::OsStr> =
                attach.iter().map(|word| word.as_ref()).collect();
            arguments.extend([mountpoint.as_os_str(), image.as_os_str()]);
            hdiutil(&arguments);
            Self { mountpoint }
        }
    }

    fn available_kib(mountpoint: &FsPath) -> u64 {
        let output = Command::new("df")
            .arg("-k")
            .arg(mountpoint)
            .output()
            .expect("df runs");
        let table = String::from_utf8_lossy(&output.stdout);
        let row = table.lines().nth(1).expect("df row");
        row.split_whitespace().nth(3).unwrap().parse().unwrap()
    }

    /// 失败写入的暂存文件被 unlink 后，空间要等持有它的 fd 关闭才归还；以可用空间回到基线作为因果见证。
    async fn until_space_returned(mountpoint: &FsPath, baseline: u64) {
        let deadline = std::time::Instant::now() + STORAGE_SETTLE;
        while available_kib(mountpoint) < baseline {
            assert!(
                std::time::Instant::now() < deadline,
                "空间未归还：{} < {baseline} KiB",
                available_kib(mountpoint)
            );
            tokio::task::yield_now().await;
        }
    }

    impl Drop for Volume {
        fn drop(&mut self) {
            let _ = Command::new("hdiutil")
                .args(["detach", "-force"])
                .arg(&self.mountpoint)
                .output();
        }
    }

    /// 写满后失败的写入不留暂存文件，空间随之归还：之后的小对象照常写入。
    #[tokio::test]
    async fn a_full_volume_fails_writes_and_uploads_and_leaves_no_files() {
        let directory = tempfile::tempdir().unwrap();
        let volume = Volume::attach(directory.path());
        let root = volume.mountpoint.join("objects");
        let mut running = boot(&root).await;
        let stores = running.state::<ObjectStoreClient>().unwrap();
        let baseline = available_kib(&volume.mountpoint);

        let large = vec![7u8; 4 * MIB];
        let error = stores
            .put(&Path::from("exports/large.bin"), large)
            .await
            .unwrap_err();
        assert_unavailable(error);
        assert!(files(&root).is_empty(), "{:?}", files(&root));

        #[cfg(feature = "multipart")]
        {
            let (status, body) = super::upload::send(&stores, super::upload::whole(9 * MIB)).await;
            assert_eq!(
                status,
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "{body}"
            );
            assert!(
                body.contains(r#""error":"object_store_unavailable""#),
                "{body}"
            );
            assert!(files(&root).is_empty(), "{:?}", files(&root));
        }

        until_space_returned(&volume.mountpoint, baseline).await;
        stores.put(&Path::from("small.txt"), "ok").await.unwrap();
        assert_eq!(files(&root), ["small.txt"]);
        running.shutdown().await.unwrap();
    }
}

#[cfg(feature = "multipart")]
mod upload {
    use super::{boot, files, MIB};
    use axum::body::{Body, Bytes};
    use axum::extract::{DefaultBodyLimit, State};
    use axum::http::{header, Request, StatusCode};
    use axum::routing::post;
    use axum::Router;
    use futures_util::StreamExt;
    use http_body_util::BodyExt;
    use kxed_core::{AppErr, FileRule, FormPart, Multipart};
    use kxed_plugin_object_store::object_store::path::Path;
    use kxed_plugin_object_store::{FilePartStore, ObjectStoreClient};
    use std::sync::Arc;
    use tower::ServiceExt;

    type Chunks = Vec<Result<Bytes, std::io::Error>>;

    async fn receive(
        State(stores): State<Arc<ObjectStoreClient>>,
        mut form: Multipart,
    ) -> Result<String, AppErr> {
        while let Some(part) = form.next_part(&FileRule::new()).await? {
            if let FormPart::File(file) = part {
                let stored = file.store(&stores, &Path::from("uploads/report")).await?;
                return Ok(stored.size.to_string());
            }
        }
        Err(AppErr::bad_request("file is required"))
    }

    /// PNG 头加填充的整个 multipart 请求体，按 64 KiB 切块。
    pub(super) fn whole(len: usize) -> Chunks {
        let mut body =
            b"--X\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.png\"\r\n\r\n"
                .to_vec();
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        body.extend_from_slice(png);
        body.extend((png.len()..len).map(|index| (index % 251) as u8));
        body.extend_from_slice(b"\r\n--X--\r\n");
        body.chunks(64 * 1024)
            .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
            .collect()
    }

    /// multer 会一次读完已就绪的块，逐块让出后错误才出现在文件中途。
    pub(super) async fn send(
        stores: &Arc<ObjectStoreClient>,
        chunks: Chunks,
    ) -> (StatusCode, String) {
        let app = Router::new()
            .route("/files", post(receive))
            .layer(DefaultBodyLimit::disable())
            .with_state(stores.clone());
        let paced = futures_util::stream::iter(chunks).then(|chunk| async move {
            tokio::task::yield_now().await;
            chunk
        });
        let request = Request::builder()
            .method("POST")
            .uri("/files")
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=X")
            .body(Body::from_stream(paced))
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    /// 1 MiB 走一次 PUT，出错时还没写；9 MiB 走分片上传，出错时暂存文件已经建好，abort 要把它删掉。
    #[tokio::test]
    async fn an_upload_whose_body_breaks_midway_leaves_no_files() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("objects");
        let mut running = boot(&root).await;
        let stores = running.state::<ObjectStoreClient>().unwrap();
        for len in [MIB, 9 * MIB] {
            let mut broken = whole(len);
            broken.truncate(broken.len() - 1);
            broken.push(Err(std::io::Error::other("client went away")));
            let (status, body) = send(&stores, broken).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{len}: {body}");
            assert!(body.contains(r#""error":"invalid_body""#), "{len}: {body}");
            assert!(files(&root).is_empty(), "{len}: {:?}", files(&root));
        }
        running.shutdown().await.unwrap();
    }
}
