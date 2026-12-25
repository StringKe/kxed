//! 本机目录的权限、写满与上传中断必须正确分类，且不残留对象或暂存文件。

use kxed_core::http::StatusCode;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_plugins::object_store::object_store::path::Path;
use kxed_plugins::object_store::{ObjectStoreClient, ObjectStoreError, ObjectStorePlugin};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path as FsPath, PathBuf};

#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    feature = "object-store-multipart"
))]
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
#[cfg(any(target_os = "macos", target_os = "linux"))]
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

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod full_volume {
    use super::{MIB, assert_unavailable, boot, files};
    use kxed_core::testing::STORAGE_SETTLE;
    use kxed_plugins::object_store::ObjectStoreClient;
    use kxed_plugins::object_store::object_store::path::Path;
    use std::path::{Path as FsPath, PathBuf};
    use std::process::Command;

    struct Volume {
        mountpoint: PathBuf,
        #[cfg(target_os = "linux")]
        _directory: tempfile::TempDir,
    }

    #[cfg(target_os = "macos")]
    fn hdiutil(arguments: &[&std::ffi::OsStr]) {
        let output = Command::new("hdiutil")
            .args(arguments)
            .output()
            .expect("hdiutil runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "hdiutil {arguments:?}: {stderr}");
    }

    impl Volume {
        #[cfg(target_os = "linux")]
        fn attach(_: &FsPath) -> Self {
            let root = std::env::var("KXED_TEST_OBJECT_STORE_FULL_VOLUME")
                .expect("set KXED_TEST_OBJECT_STORE_FULL_VOLUME to an isolated 2 MiB tmpfs");
            let directory = tempfile::tempdir_in(root).unwrap();
            let mountpoint = directory.path().to_owned();
            assert!(available_kib(&mountpoint) <= 2048, "requires a 2 MiB tmpfs");
            Self {
                mountpoint,
                _directory: directory,
            }
        }

        #[cfg(target_os = "macos")]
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

    #[cfg(target_os = "macos")]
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
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires KXED_TEST_OBJECT_STORE_FULL_VOLUME pointing to an isolated 2 MiB tmpfs"
    )]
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

        #[cfg(feature = "object-store-multipart")]
        {
            let (status, body) = super::upload::send(&stores, super::upload::whole(9 * MIB)).await;
            assert_eq!(
                status,
                kxed_core::http::StatusCode::SERVICE_UNAVAILABLE,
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

#[cfg(feature = "object-store-multipart")]
mod upload;
