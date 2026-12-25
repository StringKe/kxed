//! 真实 S3 兼容存储上的 `ObjectStoreUploads`：经 UploadHandler 写入、读回、签名下载与删除，浏览器直传的往返，以及 `docker pause` 轮次的 RustFS 容器时上传的结局。
//! 需要 `KXED_TEST_S3_ENDPOINT`、`KXED_TEST_S3_BUCKET`、`KXED_TEST_S3_ACCESS_KEY_ID` 与 `KXED_TEST_S3_SECRET_ACCESS_KEY`，bucket 须已存在；缺任何一个直接失败。

#![cfg(feature = "livecell-object-store")]

mod outage;

use kxed_core::testing::PluginHarness;
use kxed_plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveErrorKind, LiveResult, LivecellPlugin,
    MountedPage, ObjectStoreUploads, RenderCtx, RenderSsr, UploadCredentials, UploadedFile, Viewer,
};
use kxed_plugins::object_store::ObjectStorePlugin;
use std::time::Duration;

/// 冻结用例让整个端点不可达，同一二进制里的用例不能与它并行。
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn required(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set for the S3 upload round"))
}

#[tokio::test]
#[ignore = "needs an S3-compatible endpoint: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn upload_s3_round_trips_signs_and_discards() {
    let _serial = SERIAL.lock().await;
    let endpoint = required("KXED_TEST_S3_ENDPOINT");
    let livecell = LivecellPlugin::new().with_object_store_uploads();
    let runtime = livecell.runtime();
    let mut running = s3_harness(&endpoint)
        .plugin(ObjectStorePlugin::new())
        .plugin(livecell)
        .boot()
        .await
        .expect("boot against the S3 endpoint");
    let uploads = running
        .state::<ObjectStoreUploads>()
        .expect("ObjectStoreUploads in AppState");
    let viewer = kxed_plugins::livecell::Viewer::anonymous();
    let credentials = UploadCredentials {
        page: "0123456789abcdef0123456789abcdef".to_string(),
        connection: "connection".to_string(),
        csrf: "csrf".to_string(),
        revision: 0,
        field: "attachment".to_string(),
        name: "round trip.txt".to_string(),
        content_type: "text/plain".to_string(),
    };
    let stored = runtime
        .upload_via_handler(credentials, b"kxed".to_vec(), &viewer)
        .await
        .expect("upload through the handler");
    assert!(stored.token.starts_with("kxed-test/"), "{}", stored.token);
    assert_eq!(
        uploads.get(&stored.token, &viewer).await.unwrap().as_ref(),
        b"kxed"
    );
    let url = uploads
        .signed_url(&stored.token, &viewer, Duration::from_secs(60))
        .await
        .expect("signed URL");
    assert!(url.contains("X-Amz-Signature="), "{url}");
    discard(&runtime, stored.clone()).await;
    let gone = uploads.get(&stored.token, &viewer).await.unwrap_err();
    assert_eq!(gone.kind(), LiveErrorKind::NotFound);
    running.shutdown().await.unwrap();
}

struct Probe;

impl LiveComponent for Probe {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        kxed_plugins::livecell::store::rendered::direct_upload("field:attachment");
        "direct-upload-probe"
    }
}

/// 浏览器直传的完整往返：签发授权、按签名 URL 直接 PUT 进暂存前缀、回报后读回最终对象；类型固定签成 octet-stream，换类型的 PUT 被存储拒绝；签名下载带 attachment。
#[tokio::test]
#[ignore = "needs an S3-compatible endpoint: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn direct_upload_puts_to_s3_and_completes_into_a_token() {
    let _serial = SERIAL.lock().await;
    let endpoint = required("KXED_TEST_S3_ENDPOINT");
    let livecell = LivecellPlugin::new()
        .with_object_store_uploads()
        .page("/probe", || Probe)
        .unwrap();
    let runtime = livecell.runtime();
    let mut running = s3_harness(&endpoint)
        .plugin(ObjectStorePlugin::new())
        .plugin(livecell)
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .expect("boot against the S3 endpoint");
    let router = running.http().expect("http router");
    let viewer = Viewer::anonymous();
    let page = runtime.mount("/probe", None, viewer.clone()).await.unwrap();
    let body = b"kxed direct upload";
    let grant = post(
        &router,
        direct(
            &page,
            "/_livecell/upload/direct",
            ("x-kxed-upload-size", &body.len().to_string()),
        ),
    )
    .await;
    let url = grant["url"].as_str().unwrap().to_owned();
    assert_eq!(grant["content_type"], "application/octet-stream");
    assert_eq!(
        put(&url, "text/html", body).await,
        403,
        "the content type is signed"
    );
    assert_eq!(put(&url, "application/octet-stream", body).await, 200);
    let token = grant["token"].as_str().unwrap();
    let file = post(
        &router,
        direct(
            &page,
            "/_livecell/upload/direct/complete",
            ("x-kxed-upload-token", token),
        ),
    )
    .await;
    assert_eq!(file["size"], body.len());
    let uploads = running.state::<ObjectStoreUploads>().unwrap();
    let stored = file["token"].as_str().unwrap();
    assert_eq!(uploads.get(stored, &viewer).await.unwrap().as_ref(), body);
    let download = uploads
        .signed_url(stored, &viewer, Duration::from_secs(60))
        .await
        .unwrap();
    assert!(
        download.contains("response-content-disposition=attachment"),
        "{download}"
    );
    let written = UploadedFile {
        token: stored.to_owned(),
        name: "direct.txt".to_owned(),
        content_type: "text/plain".to_owned(),
        size: body.len() as u64,
    };
    discard(&runtime, written).await;
    running.shutdown().await.unwrap();
}

fn s3_harness(endpoint: &str) -> PluginHarness {
    PluginHarness::new()
        .config_override("object_store.s3.endpoint", endpoint)
        .config_override("object_store.s3.bucket", required("KXED_TEST_S3_BUCKET"))
        .config_override(
            "object_store.s3.access_key_id",
            required("KXED_TEST_S3_ACCESS_KEY_ID"),
        )
        .config_override(
            "object_store.s3.secret_access_key",
            required("KXED_TEST_S3_SECRET_ACCESS_KEY"),
        )
        .config_override(
            "object_store.s3.allow_http",
            endpoint.starts_with("http://"),
        )
        .config_override("livecell.uploads.prefix", "kxed-test")
        .config_override(
            "livecell.uploads.token_key",
            "a2tra2tra2tra2tra2tra2tra2tra2tra2tra2tra2s=",
        )
}

fn direct(
    page: &MountedPage,
    path: &str,
    extra: (&str, &str),
) -> kxed_core::http::Request<kxed_core::http::body::Body> {
    kxed_core::http::Request::post(path)
        .header("x-kxed-page", &page.page)
        .header("x-kxed-connection", &page.connection)
        .header("x-kxed-csrf", &page.csrf)
        .header("x-kxed-revision", page.revision.to_string())
        .header("x-kxed-upload-field", "field%3Aattachment")
        .header("x-kxed-upload-name", "direct.txt")
        .header("x-kxed-upload-type", "text%2Fplain")
        .header(extra.0, extra.1)
        .body(kxed_core::http::body::Body::empty())
        .unwrap()
}

async fn post(
    router: &kxed_core::http::Router,
    request: kxed_core::http::Request<kxed_core::http::body::Body>,
) -> serde_json::Value {
    let response = router.clone().call_oneshot(request).await;
    let status = response.status();
    let body = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        status,
        kxed_core::http::StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&body)
    );
    serde_json::from_slice(&body).unwrap()
}

/// 浏览器那一步：只按签名 URL 发一次 PUT，不带任何存储凭据。轮次的存储是 `http://` 端点。
async fn put(url: &str, content_type: &str, body: &[u8]) -> u16 {
    let url = kxed_plugins::object_store::object_store::signer::Url::parse(url).unwrap();
    let host = url.host_str().unwrap().to_owned();
    let port = url.port_or_known_default().unwrap();
    let target = format!("{}?{}", url.path(), url.query().unwrap_or_default());
    let authority = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.clone(),
    };
    let length = body.len();
    let head = format!(
        "PUT {target} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: {content_type}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
    );
    let body = body.to_vec();
    tokio::task::spawn_blocking(move || {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect((host.as_str(), port)).unwrap();
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(&body).unwrap();
        let mut response = String::new();
        let _ = stream.read_to_string(&mut response);
        response
            .split(' ')
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or(0)
    })
    .await
    .unwrap()
}

async fn discard(runtime: &kxed_plugins::livecell::LivecellRuntime, file: UploadedFile) {
    runtime
        .upload_discard(file, &kxed_plugins::livecell::Viewer::anonymous())
        .await
        .expect("discard through the handler");
}
