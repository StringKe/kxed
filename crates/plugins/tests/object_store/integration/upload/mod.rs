mod recording;

use futures_util::stream::{self, StreamExt};
use http_body_util::BodyExt;
use kxed_core::http::body::Bytes;
use kxed_core::http::extract::State;
use kxed_core::http::middleware::map_request;
use kxed_core::http::{Body, BodyLimit, Request, Router, StatusCode, header, post};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use kxed_core::{AppCtx, AppErr, FileRule, FormPart, Multipart};
use kxed_plugins::object_store::object_store::path::Path;
use kxed_plugins::object_store::object_store::throttle::ThrottleConfig;
use kxed_plugins::object_store::{AppCtxObjectStore, FilePartStore, ObjectStoreClient};
use recording::{Counts, Recording, Seen};
use std::sync::Arc;
use std::time::Duration;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";
const KEY: &str = "uploads/report";
const MIB: usize = 1024 * 1024;

#[derive(Clone)]
struct Upload {
    stores: ObjectStoreClient,
    rule: FileRule,
}

async fn receive(State(upload): State<Upload>, mut form: Multipart) -> Result<String, AppErr> {
    while let Some(part) = form.next_part(&upload.rule).await? {
        if let FormPart::File(file) = part {
            let stored = file.store(&upload.stores, &Path::from(KEY)).await?;
            let tagged = stored.e_tag.is_some();
            return Ok(format!(
                "{} {} {} {tagged}",
                stored.path, stored.size, stored.mime
            ));
        }
    }
    Err(AppErr::bad_request("file is required"))
}

/// 测试的文件大于缺省的 2 MiB 请求体上限，这里关掉它；正式进程由 `server.http.max_body_bytes` 设置。
fn app(stores: &ObjectStoreClient, rule: FileRule) -> Router {
    let stores = stores.clone();
    Router::new()
        .route("/files", post(receive))
        .layer(map_request(|mut req| async move {
            req.extensions_mut().insert(BodyLimit(usize::MAX));
            req
        }))
        .with_state(Upload { stores, rule })
}

fn recorded() -> (ObjectStoreClient, Arc<Counts>) {
    let store = Recording::default();
    let counts = store.counts();
    (ObjectStoreClient::new(Arc::new(store)), counts)
}

/// PNG 头加不含 `\r\n` 的填充，判定类型是 `image/png`。
fn png(len: usize) -> Vec<u8> {
    let mut content = PNG.to_vec();
    content.extend((content.len()..len).map(|index| (index % 251) as u8));
    content
}

/// 文件名与自报类型都是客户端伪造的值，存储结果不应受它们影响。
fn form(content: &[u8]) -> Vec<u8> {
    let mut body = b"--X\r\nContent-Disposition: form-data; name=\"file\"; \
        filename=\"../../etc/passwd\"\r\nContent-Type: text/html\r\n\r\n"
        .to_vec();
    body.extend_from_slice(content);
    body.extend_from_slice(b"\r\n--X--\r\n");
    body
}

fn streamed(bytes: &[u8]) -> Vec<Result<Bytes, std::io::Error>> {
    bytes
        .chunks(64 * 1024)
        .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
        .collect()
}

/// multer 会一次读完所有已就绪的块，块之间让出一次才像网络那样逐块到达，错误也才出现在文件中途。
fn paced(
    chunks: Vec<Result<Bytes, std::io::Error>>,
) -> impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static {
    stream::iter(chunks).then(|chunk| async move {
        tokio::task::yield_now().await;
        chunk
    })
}

fn request(body: Body) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/files")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=X")
        .body(body)
        .unwrap()
}

async fn send(app: Router, body: Body) -> (StatusCode, String) {
    let response = app.call_oneshot(request(body)).await;
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let polled = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(EVENT_LIMIT, polled)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

async fn absent(stores: &ObjectStoreClient) -> bool {
    stores
        .head(&Path::from(KEY))
        .await
        .is_err_and(|error| error.is_not_found())
}

#[tokio::test]
async fn a_file_below_one_part_is_stored_with_a_single_put() {
    let (stores, counts) = recorded();
    let content = png(20_000);
    let (status, body) = send(
        app(&stores, FileRule::new().mime(&["image/png"])),
        Body::from(form(&content)),
    )
    .await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::OK, "uploads/report 20000 image/png true")
    );
    assert!(stores.get(&Path::from(KEY)).await.unwrap() == content);
    let seen = counts.seen();
    assert_eq!((seen.puts, seen.opened), (1, 0), "{seen:?}");
}

#[tokio::test]
async fn a_larger_file_is_streamed_as_a_multipart_upload() {
    let (stores, counts) = recorded();
    let content = png(9 * MIB);
    let body = Body::from_stream(paced(streamed(&form(&content))));
    let (status, body) = send(app(&stores, FileRule::new()), body).await;
    assert_eq!(
        (status, body),
        (
            StatusCode::OK,
            format!("uploads/report {} image/png true", 9 * MIB)
        )
    );
    assert!(stores.get(&Path::from(KEY)).await.unwrap() == content);
    let expected = Seen {
        puts: 0,
        opened: 1,
        parts: 2,
        completed: 1,
        aborted: 0,
    };
    assert_eq!(counts.seen(), expected);
}

#[tokio::test]
async fn a_file_over_the_limit_aborts_the_parts_already_written() {
    let (stores, counts) = recorded();
    let rule = FileRule::new().max_bytes(9 * MIB as u64);
    let body = Body::from_stream(paced(streamed(&form(&png(10 * MIB)))));
    let (status, body) = send(app(&stores, rule), body).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert!(body.contains(r#""error":"file_too_large""#), "{body}");
    let seen = counts.seen();
    assert_eq!(
        (seen.opened, seen.completed, seen.aborted),
        (1, 0, 1),
        "{seen:?}"
    );
    assert!(absent(&stores).await);
}

#[tokio::test]
async fn a_body_that_fails_mid_file_aborts_the_upload() {
    let reset = || std::io::Error::new(std::io::ErrorKind::ConnectionReset, "client went away");
    let whole = form(&png(10 * MIB));
    for (sent, opened) in [(MIB, 0), (9 * MIB, 1)] {
        let (stores, counts) = recorded();
        let mut chunks = streamed(&whole[..sent]);
        chunks.push(Err(reset()));
        let body = Body::from_stream(paced(chunks));
        let (status, body) = send(app(&stores, FileRule::new()), body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body.contains(r#""error":"invalid_body""#), "{body}");
        let seen = counts.seen();
        assert_eq!(
            (seen.puts, seen.opened, seen.completed, seen.aborted),
            (0, opened, 0, opened),
            "{seen:?}"
        );
        assert!(absent(&stores).await);
    }
}

/// 客户端断开时 handler 的 future 被丢弃，没有任何错误分支会运行；分片上传由后台任务放弃。
#[tokio::test]
async fn a_dropped_request_aborts_the_upload_in_the_background() {
    let (stores, counts) = recorded();
    let whole = form(&png(10 * MIB));
    let body = stream::iter(streamed(&whole[..9 * MIB])).chain(stream::pending());
    let router = app(&stores, FileRule::new());
    let req = request(Body::from_stream(body));
    let handler = tokio::spawn(async move { router.call_oneshot(req).await });
    until("the first part to be uploaded", || counts.seen().parts >= 1).await;
    handler.abort();
    assert!(handler.await.unwrap_err().is_cancelled());
    until("the abandoned upload to be aborted", || {
        counts.seen().aborted == 1
    })
    .await;
    assert_eq!(counts.seen().completed, 0);
    assert!(absent(&stores).await);
}

#[tokio::test]
async fn a_stalled_store_fails_the_upload_as_unavailable() {
    let stalled = ThrottleConfig {
        wait_put_per_call: Duration::from_secs(30),
        ..ThrottleConfig::default()
    };
    let stores = crate::throttled(stalled, Duration::from_millis(100));
    let (status, body) = send(
        app(&stores, FileRule::new()),
        Body::from(form(&png(20_000))),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap(),
        serde_json::json!({
            "error": "object_store_unavailable",
            "failure": {"class": "not_executed", "executed": false},
            "message": "object store is unavailable",
            "retry_after": 1,
            "status": 503
        })
    );
}

async fn avatar(ctx: AppCtx, mut form: Multipart) -> Result<StatusCode, AppErr> {
    let rule = FileRule::new().max_bytes(16 * 1024).mime(&["image/png"]);
    let stores = ctx.object_store()?;
    while let Some(part) = form.next_part(&rule).await? {
        if let FormPart::File(file) = part {
            file.store(&stores, &Path::from(KEY)).await?;
        }
    }
    Ok(StatusCode::CREATED)
}

#[tokio::test]
async fn handlers_store_uploads_through_the_app_context_and_rules_reject_before_writing() {
    let mut running = PluginHarness::new()
        .plugin(crate::in_memory())
        .boot_http(Router::new().route("/files", post(avatar)), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let stores = running.state::<ObjectStoreClient>().unwrap();

    let html = b"<!DOCTYPE html><html><script>alert(1)</script></html>";
    let (status, body) = send(http.clone(), Body::from(form(html))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains(r#""error":"validation_failed""#), "{body}");
    let (status, body) = send(http.clone(), Body::from(form(&png(20_000)))).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert!(body.contains(r#""error":"file_too_large""#), "{body}");
    assert!(absent(&stores).await);

    let content = png(12_000);
    let (status, body) = send(http, Body::from(form(&content))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(stores.get(&Path::from(KEY)).await.unwrap() == content);
    running.shutdown().await.unwrap();
}
