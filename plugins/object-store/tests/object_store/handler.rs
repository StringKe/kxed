use crate::{in_memory, stalled_reads};
use axum::body::{Body, Bytes};
use axum::extract::Path as Key;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::{AppCtxObjectStore, ObjectStorePlugin, ObjectStores};
use std::time::Duration;
use tower::ServiceExt;

async fn read(ctx: AppCtx, Key(key): Key<String>) -> Result<Bytes, AppErr> {
    Ok(ctx.object_stores()?.get(&Path::from(key)).await?)
}

async fn write(ctx: AppCtx, Key(key): Key<String>, body: Bytes) -> Result<StatusCode, AppErr> {
    ctx.object_stores()?.put(&Path::from(key), body).await?;
    Ok(StatusCode::CREATED)
}

async fn remove(ctx: AppCtx, Key(key): Key<String>) -> Result<StatusCode, AppErr> {
    ctx.object_stores()?.delete(&Path::from(key)).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn router() -> Router {
    Router::new().route("/objects/{key}", get(read).put(write).delete(remove))
}

async fn send(http: &Router, method: &str, body: &'static str) -> (StatusCode, String) {
    let request = Request::builder()
        .method(method)
        .uri("/objects/report.txt")
        .body(Body::from(body))
        .unwrap();
    let response = http.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn handlers_put_get_and_delete_objects_through_the_app_context() {
    let mut running = PluginHarness::new()
        .plugin(in_memory())
        .boot_http(router(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    assert_eq!(send(&http, "GET", "").await.0, StatusCode::NOT_FOUND);
    assert_eq!(send(&http, "PUT", "quarterly").await.0, StatusCode::CREATED);
    assert_eq!(
        send(&http, "GET", "").await,
        (StatusCode::OK, "quarterly".to_string())
    );
    assert_eq!(send(&http, "DELETE", "").await.0, StatusCode::NO_CONTENT);
    assert_eq!(send(&http, "GET", "").await.0, StatusCode::NOT_FOUND);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_stalled_store_answers_503_once_the_timeout_expires() {
    let plugin = ObjectStorePlugin::stores(stalled_reads(Duration::from_millis(100)));
    let mut running = PluginHarness::new()
        .plugin(plugin)
        .boot_http(router(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    assert_eq!(
        send(&http, "GET", "").await,
        (
            StatusCode::SERVICE_UNAVAILABLE,
            r#"{"error":"object_store_unavailable","message":"object store is unavailable"}"#
                .to_string()
        )
    );
    let error = running
        .state::<ObjectStores>()
        .unwrap()
        .get(&Path::from("report.txt"))
        .await
        .unwrap_err();
    assert!(error.is_unavailable() && !error.is_not_found(), "{error}");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn handlers_without_the_plugin_get_state_missing() {
    let mut running = PluginHarness::new()
        .boot_http(router(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    assert_eq!(
        send(&http, "GET", "").await,
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            r#"{"error":"state_missing","message":"internal error"}"#.to_string()
        )
    );
    running.shutdown().await.unwrap();
}

/// 内存存储不读 `object_store.s3.*`：没有 bucket 也能启动，签名 URL 明确返回 `Unsigned`。
#[tokio::test]
async fn the_memory_store_boots_without_s3_settings_and_cannot_sign_urls() {
    let mut running = PluginHarness::new()
        .config_override("object_store.s3.bucket", "")
        .plugin(ObjectStorePlugin::memory())
        .boot()
        .await
        .unwrap();
    let stores = running.state::<ObjectStores>().unwrap();
    let path = Path::from("drafts/a.txt");
    stores
        .put(&path, Bytes::from_static(b"draft"))
        .await
        .unwrap();
    assert_eq!(
        stores.get(&path).await.unwrap(),
        Bytes::from_static(b"draft")
    );
    let method = kxed_plugin_object_store::object_store::signer::Method::GET;
    let unsigned = stores
        .signed_url(method, &path, Duration::from_secs(60))
        .await
        .unwrap_err();
    assert!(
        matches!(
            unsigned,
            kxed_plugin_object_store::ObjectStoreError::Unsigned
        ),
        "{unsigned}"
    );
    running.shutdown().await.unwrap();
}

async fn download(ctx: AppCtx, Key(key): Key<String>) -> Result<Response, AppErr> {
    let stores = ctx.object_stores()?;
    Ok(stores.download(&Path::from(key), "季度报表.csv").await?)
}

#[tokio::test]
async fn download_streams_the_object_as_an_attachment_and_answers_404_when_missing() {
    let http = Router::new().route("/files/{key}", get(download));
    let mut running = PluginHarness::new()
        .plugin(in_memory())
        .boot_http(http, None)
        .await
        .unwrap();
    let stores = running.state::<ObjectStores>().unwrap();
    let content = "a".repeat(9 * 1024 * 1024);
    stores
        .put(&Path::from("report"), content.clone())
        .await
        .unwrap();
    let request = |uri: &'static str| Request::builder().uri(uri).body(Body::empty()).unwrap();
    let http = running.http().unwrap();
    let response = http
        .clone()
        .oneshot(request("/files/report"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let headers = response.headers().clone();
    assert_eq!(headers["content-type"], "application/octet-stream");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(
        headers["content-length"],
        content.len().to_string().as_str()
    );
    assert_eq!(
        headers["content-disposition"],
        "attachment; filename=\"____.csv\"; filename*=UTF-8''%E5%AD%A3%E5%BA%A6%E6%8A%A5%E8%A1%A8%2Ecsv"
    );
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body.len(), content.len());
    assert!(body.iter().all(|byte| *byte == b'a'));

    let missing = http.oneshot(request("/files/absent")).await.unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn exists_and_list_see_only_objects_under_the_prefix() {
    let stores = ObjectStores::memory();
    for key in ["reports/2026/a.csv", "reports/2026/b.csv", "reportsx/c.csv"] {
        stores.put(&Path::from(key), "x").await.unwrap();
    }
    assert!(stores
        .exists(&Path::from("reports/2026/a.csv"))
        .await
        .unwrap());
    assert!(!stores
        .exists(&Path::from("reports/2026/z.csv"))
        .await
        .unwrap());

    let prefix = Path::from("reports");
    let mut listed: Vec<String> = stores
        .list(Some(&prefix), 10)
        .await
        .unwrap()
        .into_iter()
        .map(|meta| meta.location.to_string())
        .collect();
    listed.sort();
    assert_eq!(listed, ["reports/2026/a.csv", "reports/2026/b.csv"]);
    assert_eq!(stores.list(Some(&prefix), 1).await.unwrap().len(), 1);
    assert_eq!(stores.list(None, 10).await.unwrap().len(), 3);
}

#[tokio::test]
async fn exists_reports_a_stalled_store_as_an_error_not_as_missing() {
    let stores = stalled_reads(Duration::from_millis(100));
    stores.put(&Path::from("a"), "x").await.unwrap();
    let error = stores.exists(&Path::from("a")).await.unwrap_err();
    assert!(error.is_unavailable() && !error.is_not_found(), "{error}");
}

#[test]
fn injected_stores_have_no_signer_and_keep_their_timeout() {
    let stores = ObjectStores::new(std::sync::Arc::new(
        kxed_plugin_object_store::object_store::memory::InMemory::new(),
    ))
    .with_timeout(Duration::from_secs(3));
    assert!(stores.signer().is_none());
    assert_eq!(stores.timeout(), Duration::from_secs(3));
    let _ = ObjectStorePlugin::stores(stores);
}
