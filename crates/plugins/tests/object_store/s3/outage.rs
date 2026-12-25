//! RustFS 冻结（`docker pause`）时的分片上传：冻结长于 `object_store.s3.timeout` 时请求在期限内以 503 结束，解冻后该 key 不可见、服务端没有未完成的分片上传；冻结短于期限时上传成功。

use super::upload::{KEY, MIB, form, send_observed, streamed};
use super::{SERIAL, harness, required};
use kxed_core::http::StatusCode;
use kxed_core::testing::{EVENT_LIMIT, STORAGE_SETTLE};
use kxed_plugins::object_store::{ObjectPath as Path, ObjectStoreClient};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 轮次 compose 里 rustfs 服务固定的容器名。
const CONTAINER: &str = "kxed-test-rustfs";
const S3_TIMEOUT: &str = "3s";
/// 短于 `S3_TIMEOUT`：在途的分片请求在期限内等到存储恢复。
const BRIEF_PAUSE: Duration = Duration::from_secs(1);
/// 64 KiB 一块，第 140 块时第一片（8 MiB）已经在上传途中；总长不超过 `receive` 的 10 MiB 上限。
const LEN: usize = 9 * MIB + MIB / 2;
const PAUSE_AT_CHUNK: usize = 140;

/// Docker 一暂停就把容器标成 unhealthy，解冻后要等下一次 healthcheck（compose 里每 2s）才恢复。
const HEALTH_POLLS: u32 = 120;
const HEALTH_POLL: Duration = Duration::from_millis(250);

/// 冻结期间用例失败时也要解冻并等到健康，否则之后的用例连不上存储，紧接着的轮次 `compose up --wait` 会看到 unhealthy。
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

/// 客户端句柄没有列举未完成分片上传的接口，这里用 curl 对 bucket 发签名的 `ListMultipartUploads`，返回 `KEY` 的 upload id。
fn incomplete_uploads() -> Vec<String> {
    let user = format!(
        "user = \"{}:{}\"\n",
        required("KXED_TEST_S3_ACCESS_KEY_ID"),
        required("KXED_TEST_S3_SECRET_ACCESS_KEY")
    );
    let url = format!(
        "{}/{}?uploads",
        required("KXED_TEST_S3_ENDPOINT").trim_end_matches('/'),
        required("KXED_TEST_S3_BUCKET")
    );
    let mut curl = Command::new("curl")
        .args([
            "-fsS",
            "--aws-sigv4",
            "aws:amz:us-east-1:s3",
            "-K",
            "-",
            &url,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("curl is installed");
    curl.stdin
        .take()
        .unwrap()
        .write_all(user.as_bytes())
        .unwrap();
    let output = curl.wait_with_output().unwrap();
    assert!(output.status.success(), "ListMultipartUploads failed");
    let listing = String::from_utf8(output.stdout).unwrap();
    listing
        .split("<Upload>")
        .filter(|upload| upload.contains(&format!("<Key>{KEY}</Key>")))
        .filter_map(|upload| {
            upload
                .split("<UploadId>")
                .nth(1)?
                .split("</UploadId>")
                .next()
        })
        .map(str::to_owned)
        .collect()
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

fn content() -> Vec<u8> {
    let mut content = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    content.extend((content.len()..LEN).map(|index| (index % 251) as u8));
    content
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the upload-s3 round's RustFS container: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn a_paused_endpoint_bounds_a_multipart_upload_and_leaves_nothing_behind() {
    let _serial = SERIAL.lock().await;
    let mut running = harness(required("KXED_TEST_S3_BUCKET"))
        .config_override("object_store.s3.timeout", S3_TIMEOUT)
        .boot()
        .await
        .expect("the readiness probe reaches the bucket");
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let path = Path::from(KEY);
    let whole = form(&content());
    let earlier = incomplete_uploads();

    let slot: Arc<Mutex<Option<Paused>>> = Arc::default();
    let hold = slot.clone();
    let stalled = tokio::time::timeout(
        EVENT_LIMIT,
        send_observed(&stores, streamed(&whole), move |index| {
            if index == PAUSE_AT_CHUNK {
                *hold.lock().unwrap() = Some(Paused::new());
            }
        }),
    )
    .await
    .expect("the upload to a paused store ends on its own");
    assert!(
        slot.lock().unwrap().take().is_some(),
        "the store was paused mid-upload"
    );
    assert_eq!(stalled, StatusCode::SERVICE_UNAVAILABLE);

    assert!(stores.head(&path).await.unwrap_err().is_not_found());
    until_async("the incomplete multipart upload is gone", async || {
        incomplete_uploads().iter().all(|id| earlier.contains(id))
    })
    .await;

    let slot: Arc<Mutex<Option<Paused>>> = Arc::default();
    let hold = slot.clone();
    let release = slot.clone();
    let resumed = tokio::time::timeout(
        EVENT_LIMIT,
        send_observed(&stores, streamed(&whole), move |index| {
            if index == PAUSE_AT_CHUNK {
                *hold.lock().unwrap() = Some(Paused::new());
                let release = release.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(BRIEF_PAUSE).await;
                    drop(release.lock().unwrap().take());
                });
            }
        }),
    )
    .await
    .expect("the upload resumes once the store does");
    assert_eq!(resumed, StatusCode::OK);
    assert_eq!(stores.head(&path).await.unwrap().size, LEN as u64);
    stores.delete(&path).await.unwrap();
    running.shutdown().await.unwrap();
}
