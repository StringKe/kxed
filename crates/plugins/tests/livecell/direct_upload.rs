//! `FileUpload::direct()` 的两个 HTTP 端点：授权按 page 凭据签发，回报只认本次签发、对象确已写入的授权。
//! 签名器是本地签名的 S3 客户端，对象落在进程内存储，浏览器的 PUT 由直接写存储代替。

#![cfg(feature = "livecell-object-store")]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellPlugin, MountedPage,
    ObjectStoreUploads, RenderCtx, RenderSink, UploadTokenKey, Viewer,
};
use kxed_plugins::object_store::object_store::aws::AmazonS3Builder;
use kxed_plugins::object_store::object_store::memory::InMemory;
use kxed_plugins::object_store::object_store::path::Path;
use kxed_plugins::object_store::object_store::{ObjectStore, ObjectStoreExt, PutPayload};
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;

struct Probe;

impl LiveComponent for Probe {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    /// 与 `FileUpload::make("report").direct()` 渲染时的登记相同；`field:notes` 是普通上传字段。
    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        kxed_plugins::livecell::store::rendered::direct_upload("field:report");
        kxed_plugins::livecell::store::rendered::direct_upload("field:other");
        sink.buf.push_escaped("direct-upload-probe");
    }
}

fn uploads(store: Arc<dyn ObjectStore>) -> ObjectStoreUploads {
    let signer = AmazonS3Builder::new()
        .with_bucket_name("media")
        .with_region("us-east-1")
        .with_endpoint("http://127.0.0.1:9")
        .with_allow_http(true)
        .with_access_key_id("direct")
        .with_secret_access_key("direct-secret")
        .build()
        .expect("local S3 signer");
    let key = UploadTokenKey::from_secret(&[7; 32]).expect("token key");
    ObjectStoreUploads::new(store, "uploads", key)
        .expect("uploads")
        .with_signer(Arc::new(signer))
}

fn request(path: &str, page: &MountedPage, csrf: &str, extra: &[(&str, &str)]) -> Request<Body> {
    let mut builder = Request::post(path)
        .header("x-kxed-page", &page.page)
        .header("x-kxed-connection", &page.connection)
        .header("x-kxed-csrf", csrf)
        .header("x-kxed-revision", page.revision.to_string())
        .header("x-kxed-upload-field", "field%3Areport")
        .header("x-kxed-upload-name", "Q3%20report.pdf")
        .header("x-kxed-upload-type", "application%2Fpdf");
    for (name, value) in extra {
        builder = builder.header(*name, *value);
    }
    builder.body(Body::empty()).unwrap()
}

async fn send(router: &axum::Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_direct_grant_needs_page_credentials_and_completes_only_for_its_own_object() {
    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let livecell = LivecellPlugin::new().page("/probe", || Probe).unwrap();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .state(uploads(store.clone()))
        .plugin(livecell)
        .boot_http(axum::Router::new(), None)
        .await
        .expect("boot livecell with http");
    let router = running.http().expect("http router");
    let page = runtime
        .mount("/probe", None, Viewer::anonymous())
        .await
        .unwrap();
    let pdf: &[u8] = b"%PDF-1.7 direct";
    let size = pdf.len().to_string();
    let sized = [("x-kxed-upload-size", size.as_str())];

    let (status, _) = send(
        &router,
        request("/_livecell/upload/direct", &page, "forged", &sized),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a forged CSRF token gets no grant"
    );
    let huge = [("x-kxed-upload-size", "5368709121")];
    let (status, _) = send(
        &router,
        request("/_livecell/upload/direct", &page, &page.csrf, &huge),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let mut relayed = request("/_livecell/upload/direct", &page, &page.csrf, &sized);
    relayed
        .headers_mut()
        .insert("x-kxed-upload-field", "field%3Anotes".parse().unwrap());
    let (status, _) = send(&router, relayed).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a field without direct() gets no grant"
    );

    let (status, grant) = send(
        &router,
        request("/_livecell/upload/direct", &page, &page.csrf, &sized),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{grant}");
    let url = grant["url"].as_str().unwrap();
    assert!(
        url.contains("X-Amz-SignedHeaders=content-type%3Bhost"),
        "{url}"
    );
    assert_eq!(grant["content_type"], "application/octet-stream");
    let token = grant["token"].as_str().unwrap().to_owned();
    let (reference, mac) = token.rsplit_once('/').unwrap();
    let (key, _) = reference.rsplit_once('/').unwrap();
    assert!(
        key.starts_with(&format!("uploads/_staging/{}/", page.page)),
        "{key}"
    );

    let complete = |token: &str, field: &str| {
        let mut request = request(
            "/_livecell/upload/direct/complete",
            &page,
            &page.csrf,
            &[("x-kxed-upload-token", token)],
        );
        request
            .headers_mut()
            .insert("x-kxed-upload-field", field.parse().unwrap());
        request
    };
    let (status, _) = send(&router, complete(&token, "field%3Areport")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "nothing was put yet");
    store
        .put(
            &Path::from(key),
            PutPayload::from_static(b"%PDF-1.7 direct"),
        )
        .await
        .unwrap();
    let forged = format!("{key}/999/{mac}");
    for (token, field) in [
        (forged.as_str(), "field%3Areport"),
        (token.as_str(), "field%3Aother"),
    ] {
        let (status, _) = send(&router, complete(token, field)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{token} {field}");
    }
    let (status, _) = send(&router, complete(&token, "field%3Anotes")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let bad_csrf = request(
        "/_livecell/upload/direct/complete",
        &page,
        "forged",
        &[("x-kxed-upload-token", token.as_str())],
    );
    let (status, _) = send(&router, bad_csrf).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let cross_site = request(
        "/_livecell/upload/direct/complete",
        &page,
        &page.csrf,
        &[
            ("x-kxed-upload-token", token.as_str()),
            ("sec-fetch-site", "cross-site"),
        ],
    );
    let (status, _) = send(&router, cross_site).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, file) = send(&router, complete(&token, "field%3Areport")).await;
    assert_eq!(status, StatusCode::OK, "{file}");
    assert_eq!(file["name"], "Q3 report.pdf");
    assert_eq!(file["size"], pdf.len());
    assert_eq!(file["content_type"], "application/pdf");
    let stored = running.state::<ObjectStoreUploads>().unwrap();
    assert!(stored.accepts(file["token"].as_str().unwrap(), &Viewer::anonymous()));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn without_object_store_uploads_the_direct_endpoints_are_unavailable() {
    let livecell = LivecellPlugin::new().page("/probe", || Probe).unwrap();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .plugin(livecell)
        .boot_http(axum::Router::new(), None)
        .await
        .expect("boot livecell with http");
    let router = running.http().expect("http router");
    let page = runtime
        .mount("/probe", None, Viewer::anonymous())
        .await
        .unwrap();
    let sized = [("x-kxed-upload-size", "4")];
    let (status, _) = send(
        &router,
        request("/_livecell/upload/direct", &page, &page.csrf, &sized),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    running.shutdown().await.unwrap();
}
