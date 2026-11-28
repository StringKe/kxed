//! `download` 与 `inline` 经 handler 下发：分块流式、整段、单段 `Range`、`If-Range`、越界 416、内联白名单与 CSP `sandbox`，内存存储与本机目录同一结论。

use axum::body::Body;
use axum::extract::Path as Key;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::object_store::{
    AppCtxObjectStore, ObjectPath, ObjectStoreClient, ObjectStorePlugin,
};
use tower::ServiceExt;

const MIB: usize = 1024 * 1024;

async fn download(
    ctx: AppCtx,
    Key(key): Key<String>,
    headers: HeaderMap,
) -> Result<Response, AppErr> {
    let stores = ctx.object_store()?;
    Ok(stores
        .download(&ObjectPath::from(key), "季度报表.csv", &headers)
        .await?)
}

async fn inline(
    ctx: AppCtx,
    Key(key): Key<String>,
    headers: HeaderMap,
) -> Result<Response, AppErr> {
    let content_type = if key.ends_with(".png") {
        "image/png"
    } else {
        "text/html"
    };
    let stores = ctx.object_store()?;
    Ok(stores
        .inline(&ObjectPath::from(key), content_type, &headers)
        .await?)
}

async fn send(http: &Router, uri: &str, headers: &[(&str, &str)]) -> (Response, Vec<u8>) {
    let mut request = Request::builder().uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = http
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes().to_vec();
    (Response::from_parts(parts, Body::empty()), bytes)
}

/// 9 MiB 跨过逐段翻倍的分段边界，`Range` 的区间也跨过 8 MiB 处；整段下发的第一帧只有首段 256 KiB。
async fn ranges_and_inline_types(plugin: ObjectStorePlugin) {
    let http = Router::new()
        .route("/files/{key}", get(download))
        .route("/inline/{key}", get(inline));
    let mut running = PluginHarness::new()
        .plugin(plugin)
        .boot_http(http, None)
        .await
        .unwrap();
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let content: Vec<u8> = (0..9 * MIB).map(|index| (index % 251) as u8).collect();
    let size = content.len();
    stores
        .put(&ObjectPath::from("report"), content.clone())
        .await
        .unwrap();
    let http = running.http().unwrap();

    let (whole, body) = send(&http, "/files/report", &[]).await;
    assert_eq!(whole.status(), StatusCode::OK);
    let headers = whole.headers();
    assert_eq!(headers["content-type"], "application/octet-stream");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["content-security-policy"], "sandbox");
    assert_eq!(headers["accept-ranges"], "bytes");
    assert_eq!(headers["content-length"], size.to_string().as_str());
    assert_eq!(
        headers["content-disposition"],
        "attachment; filename=\"____.csv\"; filename*=UTF-8''%E5%AD%A3%E5%BA%A6%E6%8A%A5%E8%A1%A8%2Ecsv"
    );
    assert!(body == content, "the whole body differs from the object");
    let e_tag = headers["etag"].to_str().unwrap().to_owned();
    assert!(e_tag.starts_with('"') && e_tag.ends_with('"'), "{e_tag}");

    let request = Request::builder().uri("/files/report").body(Body::empty());
    let mut streaming = http
        .clone()
        .oneshot(request.unwrap())
        .await
        .unwrap()
        .into_body();
    let first = streaming
        .frame()
        .await
        .unwrap()
        .unwrap()
        .into_data()
        .unwrap();
    assert_eq!(
        first.len(),
        256 * 1024,
        "the first frame is one small chunk"
    );

    let boundary = 8 * MIB - 8;
    let span = format!("bytes={boundary}-{}", boundary + 15);
    let (part, body) = send(&http, "/files/report", &[("range", span.as_str())]).await;
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        part.headers()["content-range"],
        format!("bytes {boundary}-{}/{size}", boundary + 15).as_str()
    );
    assert_eq!(part.headers()["content-length"], "16");
    assert_eq!(body, &content[boundary..boundary + 16]);

    let (suffix, body) = send(&http, "/files/report", &[("range", "bytes=-5")]).await;
    assert_eq!(suffix.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(body, &content[size - 5..]);

    let (matched, body) = send(
        &http,
        "/files/report",
        &[("range", "bytes=0-3"), ("if-range", e_tag.as_str())],
    )
    .await;
    assert_eq!(matched.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(body, &content[..4]);
    for ignored in [
        vec![("range", "bytes=0-3"), ("if-range", "\"another-version\"")],
        vec![("range", "bytes=0-1,4-5")],
        vec![("range", "bytes=5-2")],
    ] {
        let (response, body) = send(&http, "/files/report", &ignored).await;
        assert_eq!(response.status(), StatusCode::OK, "{ignored:?}");
        assert_eq!(body.len(), size, "{ignored:?}");
    }

    let beyond = format!("bytes={size}-");
    let (refused, body) = send(&http, "/files/report", &[("range", beyond.as_str())]).await;
    assert_eq!(refused.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        refused.headers()["content-range"],
        format!("bytes */{size}").as_str()
    );
    assert!(body.is_empty());

    let (missing, _) = send(&http, "/files/absent", &[("range", "bytes=0-3")]).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    stores
        .put(&ObjectPath::from("avatar.png"), "png")
        .await
        .unwrap();
    stores
        .put(&ObjectPath::from("page.html"), "<script>alert(1)</script>")
        .await
        .unwrap();
    let (shown, body) = send(&http, "/inline/avatar.png", &[]).await;
    assert_eq!(shown.status(), StatusCode::OK);
    assert_eq!(shown.headers()["content-type"], "image/png");
    assert_eq!(shown.headers()["content-disposition"], "inline");
    assert_eq!(shown.headers()["x-content-type-options"], "nosniff");
    assert_eq!(shown.headers()["content-security-policy"], "sandbox");
    assert_eq!(body, b"png");
    let (shown, _) = send(&http, "/inline/avatar.png", &[("range", "bytes=1-")]).await;
    assert_eq!(shown.status(), StatusCode::PARTIAL_CONTENT);
    let (refused, _) = send(&http, "/inline/page.html", &[]).await;
    assert_eq!(
        refused.headers()["content-type"],
        "application/octet-stream"
    );
    assert_eq!(refused.headers()["content-disposition"], "attachment");
    assert_eq!(refused.headers()["x-content-type-options"], "nosniff");
    assert_eq!(refused.headers()["content-security-policy"], "sandbox");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn memory_answers_ranges_and_inline_types() {
    ranges_and_inline_types(ObjectStorePlugin::memory()).await;
}

/// 本机目录的 ETag 不带引号，下发与 `If-Range` 比较都用带引号的形式。
#[tokio::test]
async fn a_local_directory_answers_ranges_and_inline_types_like_memory() {
    let directory = tempfile::tempdir().unwrap();
    let stores = ObjectStoreClient::local(directory.path().join("objects")).unwrap();
    ranges_and_inline_types(ObjectStorePlugin::with_stores(stores)).await;
}
