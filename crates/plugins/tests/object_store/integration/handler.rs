use crate::{in_memory, stalled_reads};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::Path as Key;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use http_body_util::BodyExt;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::object_store::object_store::path::Path;
use kxed_plugins::object_store::{AppCtxObjectStore, ObjectStoreClient, ObjectStorePlugin};
use std::time::Duration;
use tower::ServiceExt;

async fn read(ctx: AppCtx, Key(key): Key<String>) -> Result<Bytes, AppErr> {
    Ok(ctx.object_store()?.get(&Path::from(key)).await?)
}

async fn write(ctx: AppCtx, Key(key): Key<String>, body: Bytes) -> Result<StatusCode, AppErr> {
    ctx.object_store()?.put(&Path::from(key), body).await?;
    Ok(StatusCode::CREATED)
}

async fn remove(ctx: AppCtx, Key(key): Key<String>) -> Result<StatusCode, AppErr> {
    ctx.object_store()?.delete(&Path::from(key)).await?;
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
    let plugin = ObjectStorePlugin::with_stores(stalled_reads(Duration::from_millis(100)));
    let mut running = PluginHarness::new()
        .plugin(plugin)
        .boot_http(router(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let (status, body) = send(&http, "GET", "").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap(),
        serde_json::json!({
            "error": "object_store_unavailable",
            "failure": {"class": "not_executed", "executed": false},
            "message": "object store is unavailable",
            "request_id": "plugin-harness-1",
            "retry_after": 1,
            "status": 503
        })
    );
    let error = running
        .state::<ObjectStoreClient>()
        .unwrap()
        .get(&Path::from("report.txt"))
        .await
        .unwrap_err();
    assert!(error.is_unavailable() && !error.is_not_found(), "{error}");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn handlers_without_the_plugin_get_state_not_registered() {
    let mut running = PluginHarness::new()
        .boot_http(router(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let (status, body) = send(&http, "GET", "").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap(),
        serde_json::json!({
            "error": "state_not_registered",
            "failure": {"class": "settled", "executed": false},
            "message": "internal error",
            "request_id": "plugin-harness-1",
            "status": 500
        })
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
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let path = Path::from("drafts/a.txt");
    stores
        .put(&path, Bytes::from_static(b"draft"))
        .await
        .unwrap();
    assert_eq!(
        stores.get(&path).await.unwrap(),
        Bytes::from_static(b"draft")
    );
    let method = kxed_plugins::object_store::object_store::signer::Method::GET;
    let unsigned = stores
        .signed_url(method, &path, Duration::from_secs(60))
        .await
        .unwrap_err();
    assert!(
        matches!(
            unsigned,
            kxed_plugins::object_store::ObjectStoreError::Unsigned
        ),
        "{unsigned}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn exists_and_list_see_only_objects_under_the_prefix() {
    let stores = ObjectStoreClient::memory();
    for key in ["reports/2026/a.csv", "reports/2026/b.csv", "reportsx/c.csv"] {
        stores.put(&Path::from(key), "x").await.unwrap();
    }
    assert!(
        stores
            .exists(&Path::from("reports/2026/a.csv"))
            .await
            .unwrap()
    );
    assert!(
        !stores
            .exists(&Path::from("reports/2026/z.csv"))
            .await
            .unwrap()
    );

    let prefix = Path::from("reports");
    let listed: Vec<String> = stores
        .list(Some(&prefix), None, 10)
        .await
        .unwrap()
        .objects
        .into_iter()
        .map(|meta| meta.location.to_string())
        .collect();
    assert_eq!(listed, ["reports/2026/a.csv", "reports/2026/b.csv"]);
    assert_eq!(stores.list(None, None, 10).await.unwrap().objects.len(), 3);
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
    let stores = ObjectStoreClient::new(std::sync::Arc::new(
        kxed_plugins::object_store::object_store::memory::InMemory::new(),
    ))
    .with_timeout(Duration::from_secs(3));
    assert!(stores.signer().is_none());
    assert_eq!(stores.timeout(), Duration::from_secs(3));
    let _ = ObjectStorePlugin::with_stores(stores);
}
