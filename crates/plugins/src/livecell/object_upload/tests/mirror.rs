//! 缺省存储为带 `mirror_to` 的 disk 且镜像写失败时：中转上传与直传回报均返回终局 `Internal`（500，浏览器不重发），并删除主存储上刚写入的对象及直传暂存对象，不留无 token 指向的孤儿对象。

use super::{anonymous, request};
use crate::livecell::object_upload::ObjectStoreUploads;
use crate::livecell::{LivecellPlugin, runtime_error_of};
use crate::object_store::{AppCtxObjectStore, ObjectStoreClient, ObjectStorePlugin};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kxed_core::AppCtx;
use kxed_core::http::StatusCode;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::{LiveError, LiveErrorKind, RuntimeError};
use object_store::ObjectStoreExt;
use object_store::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

const PAGE: &str = "0123456789abcdef0123456789abcdef";
const FIELD: &str = "field:attachment";
const MIRROR_FAILED: &str = "object_store_mirror_failed";

struct Mirrored {
    root: PathBuf,
    primary: Arc<ObjectStoreClient>,
    uploads: Arc<ObjectStoreUploads>,
    running: RunningPluginHarness,
}

/// `primary` 镜像到 `backup`，各用一个本机目录；镜像目录里的 `uploads` 是普通文件，上传前缀下的 key 在镜像里写不进去。
async fn blocked_mirror() -> Mirrored {
    let root =
        std::env::temp_dir().join(format!("kxed-upload-mirror-{}", kxed_utils::id::next_id()));
    let (primary, backup) = (root.join("primary"), root.join("backup"));
    std::fs::create_dir_all(&primary).unwrap();
    std::fs::create_dir_all(&backup).unwrap();
    std::fs::write(backup.join("uploads"), "file").unwrap();
    let running = PluginHarness::new()
        .config_override(
            "app.key",
            STANDARD.encode(std::array::from_fn::<u8, 64, _>(|i| {
                1u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
            })),
        )
        .config_override("object_store.default", "primary")
        .config_override(
            "object_store.disks.primary.local.root",
            primary.display().to_string(),
        )
        .config_override(
            "object_store.disks.backup.local.root",
            backup.display().to_string(),
        )
        .config_override("object_store.disks.primary.mirror_to", "backup")
        .plugin(ObjectStorePlugin::new())
        .plugin(LivecellPlugin::new().with_object_store_uploads())
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    Mirrored {
        root,
        primary: ctx.object_store_of("primary").unwrap(),
        uploads: running.state::<ObjectStoreUploads>().unwrap(),
        running,
    }
}

impl Mirrored {
    async fn primary_uploads(&self) -> usize {
        let page = self
            .primary
            .list(Some(&Path::from("uploads")), None, 10)
            .await
            .unwrap();
        page.objects.len()
    }

    async fn finish(mut self) {
        self.running.shutdown().await.unwrap();
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}

#[tokio::test]
async fn a_relayed_upload_whose_mirror_write_fails_is_final_and_leaves_no_object() {
    let mirrored = blocked_mirror().await;
    let error = mirrored
        .uploads
        .put(request("a.txt", b"a"))
        .await
        .unwrap_err();
    assert_mirror_failed(error);
    assert_eq!(mirrored.primary_uploads().await, 0);
    mirrored.finish().await;
}

#[tokio::test]
async fn a_direct_completion_whose_mirror_copy_fails_removes_the_staged_and_final_objects() {
    let mirrored = blocked_mirror().await;
    let viewer = anonymous();
    let staged = Path::from(format!("uploads/_staging/{PAGE}/grant-a.pdf"));
    mirrored
        .primary
        .store()
        .put(&staged, "%PDF".into())
        .await
        .unwrap();
    let reference = format!("{staged}/4");
    let token = mirrored
        .uploads
        .token_key
        .sign_scoped(&reference, &[PAGE, FIELD], &viewer);
    let error = mirrored
        .uploads
        .complete(&token, PAGE, FIELD, "a.pdf", &viewer)
        .await
        .unwrap_err();
    assert_mirror_failed(error);
    assert_eq!(mirrored.primary_uploads().await, 0);
    mirrored.finish().await;
}

/// 浏览器与 JSON 客户端拿到的是对象存储的具体 code，不是笼统的 `component_internal`。
fn assert_mirror_failed(error: LiveError) {
    assert_eq!(error.kind(), LiveErrorKind::Internal, "{error:?}");
    assert_eq!(error.code(), MIRROR_FAILED, "{error:?}");
    let command = runtime_error_of(RuntimeError::Upload(error));
    assert_eq!(command.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(command.code(), Some(MIRROR_FAILED));
}
