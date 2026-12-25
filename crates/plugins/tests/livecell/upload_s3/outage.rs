//! RustFS 冻结（`docker pause`）时经 HTTP 上传：冻结长于 `livecell.uploads.timeout` 的请求在期限内以 503 加 `Retry-After` 结束，它已发出的 PUT 在解冻后照样落盘，由接管它的清理删掉；冻结短于期限时请求在解冻后成功。
//! livecell 上传经 `mirrored_store` 单次 PUT，不走分片上传，所以残留只可能是整个对象。

use super::{Probe, SERIAL, discard, required, s3_harness};
use kxed_core::testing::{EVENT_LIMIT, STORAGE_SETTLE};
use kxed_plugins::livecell::{LivecellPlugin, MountedPage, UploadedFile, Viewer};
use kxed_plugins::object_store::object_store::{ObjectStore, path::Path};
use kxed_plugins::object_store::{ObjectStoreClient, ObjectStorePlugin};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

/// 轮次 compose 里 rustfs 服务固定的容器名。
const CONTAINER: &str = "kxed-test-rustfs";
const UPLOAD_TIMEOUT: &str = "3s";
/// 短于 `UPLOAD_TIMEOUT` 的冻结：请求发出后在途期间恢复。
const BRIEF_PAUSE: Duration = Duration::from_secs(1);
/// 远大于套接字缓冲，冻结时请求停在发送 body 的中途。
const BODY_BYTES: usize = 1024 * 1024;
/// Docker 一暂停就把容器标成 unhealthy，解冻后要等下一次 healthcheck（compose 里每 2s）才恢复。
const HEALTH_POLLS: u32 = 120;
const HEALTH_POLL: Duration = Duration::from_millis(250);

/// 冻结期间用例失败时也要解冻并等到健康，否则紧接着的轮次 `compose up --wait` 会看到 unhealthy。
struct Paused;

impl Paused {
    fn new() -> Self {
        let status = docker("pause").expect("docker pause the round's RustFS container");
        assert!(
            status.success(),
            "docker pause {CONTAINER} exited with {status}"
        );
        Self
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        match docker("unpause") {
            Ok(status) if status.success() => tokio::task::block_in_place(await_healthy),
            outcome => eprintln!("docker unpause {CONTAINER} failed: {outcome:?}"),
        }
    }
}

fn await_healthy() {
    for _ in 0..HEALTH_POLLS {
        let inspected = Command::new("docker")
            .args(["inspect", "--format", "{{.State.Health.Status}}", CONTAINER])
            .output();
        if inspected.is_ok_and(|output| output.stdout.trim_ascii() == b"healthy") {
            return;
        }
        std::thread::sleep(HEALTH_POLL);
    }
    eprintln!("{CONTAINER} is not healthy again after docker unpause");
}

fn docker(action: &str) -> std::io::Result<std::process::ExitStatus> {
    Command::new("docker").args([action, CONTAINER]).status()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the upload-s3 round's RustFS container: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn a_paused_endpoint_bounds_the_upload_and_keeps_no_object() {
    let _serial = SERIAL.lock().await;
    let endpoint = required("KXED_TEST_S3_ENDPOINT");
    let livecell = LivecellPlugin::new()
        .with_object_store_uploads()
        .page("/probe", || Probe)
        .unwrap();
    let runtime = livecell.runtime();
    let mut running = s3_harness(&endpoint)
        .config_override("livecell.uploads.timeout", UPLOAD_TIMEOUT)
        .plugin(ObjectStorePlugin::new())
        .plugin(livecell)
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .expect("boot against the S3 endpoint");
    let router = running.http().expect("http router");
    let store = running
        .state::<ObjectStoreClient>()
        .expect("ObjectStoreClient in AppState")
        .mirrored_store();
    let viewer = Viewer::anonymous();

    let stalled = runtime.mount("/probe", None, viewer.clone()).await.unwrap();
    let paused = Paused::new();
    let response = tokio::time::timeout(EVENT_LIMIT, router.call_oneshot(upload(&stalled)))
        .await
        .expect("the upload to a paused store ends on its own");
    drop(paused);
    assert_eq!(
        response.status(),
        kxed_core::http::StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(
        response
            .headers()
            .contains_key(kxed_core::http::header::RETRY_AFTER),
        "the 503 carries Retry-After"
    );

    let brief = runtime.mount("/probe", None, viewer.clone()).await.unwrap();
    let paused = Paused::new();
    let pending = {
        let router = router.clone();
        let req = upload(&brief);
        tokio::spawn(async move { router.call_oneshot(req).await })
    };
    tokio::time::sleep(BRIEF_PAUSE).await;
    drop(paused);
    let response = tokio::time::timeout(EVENT_LIMIT, pending)
        .await
        .expect("the upload resumes once the store does")
        .unwrap();
    assert_eq!(response.status(), kxed_core::http::StatusCode::OK);
    let body = kxed_core::http::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let file: UploadedFile = serde_json::from_slice(&body).unwrap();
    assert_eq!(objects(&store, &brief.page).await, 1);
    discard(&runtime, file).await;

    // 被拒那次的清理登记在 plugin task group 里，停机等它看到原 PUT 的结局并删除之后才返回。
    running.shutdown().await.unwrap();
    until_async("the stalled upload's late object is removed", async || {
        objects(&store, &stalled.page).await == 0
    })
    .await;
}

async fn until_async(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(STORAGE_SETTLE, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} did not settle within STORAGE_SETTLE"));
}

fn upload(page: &MountedPage) -> kxed_core::http::Request<kxed_core::http::body::Body> {
    kxed_core::http::Request::post("/_livecell/upload")
        .header("content-type", "application/octet-stream")
        .header("content-length", BODY_BYTES)
        .header("x-kxed-page", &page.page)
        .header("x-kxed-connection", &page.connection)
        .header("x-kxed-csrf", &page.csrf)
        .header("x-kxed-revision", page.revision.to_string())
        .header("x-kxed-upload-field", "field%3Aattachment")
        .header("x-kxed-upload-name", "paused.bin")
        .header("x-kxed-upload-type", "application%2Foctet-stream")
        .body(kxed_core::http::body::Body::from(vec![b'k'; BODY_BYTES]))
        .unwrap()
}

async fn objects(store: &Arc<dyn ObjectStore>, page: &str) -> usize {
    let prefix = Path::from_iter(["kxed-test", page]);
    store
        .list_with_delimiter(Some(&prefix))
        .await
        .unwrap()
        .objects
        .len()
}
