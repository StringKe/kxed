use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use http_body_util::BodyExt;
use kxed_core::testing::{PluginHarness, PluginHarnessError, RunningPluginHarness};
use kxed_plugins::object_store::{ObjectPath, ObjectStoreClient, ObjectStorePlugin};
use kxed_plugins::site_mount::{SiteMountPlugin, SiteMountRegistry};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use tempfile::TempDir;
use tower::ServiceExt;

pub fn sha256_hex(bytes: &[u8]) -> String {
    const_hex::encode(Sha256::digest(bytes))
}

pub fn local_stores() -> (ObjectStoreClient, TempDir) {
    let dir = tempfile::tempdir().expect("temp store dir");
    let stores = ObjectStoreClient::local(dir.path()).expect("local object store");
    (stores, dir)
}

pub fn site_plugin(registry: &SiteMountRegistry, cache: &TempDir) -> SiteMountPlugin {
    SiteMountPlugin::new()
        .with_registry(registry.clone())
        .with_cache_dir(cache.path().join("cache"))
}

pub async fn boot_with_config(
    stores: ObjectStoreClient,
    plugin: SiteMountPlugin,
    overrides: &[(&str, &str)],
    app: Router,
) -> Result<RunningPluginHarness, PluginHarnessError> {
    let mut harness = PluginHarness::new()
        .plugin(ObjectStorePlugin::with_stores(stores))
        .plugin(plugin);
    for (key, value) in overrides {
        harness = harness.config_override(key, *value);
    }
    harness.boot_http(app, None).await
}

pub async fn boot(
    stores: ObjectStoreClient,
    plugin: SiteMountPlugin,
    app: Router,
) -> RunningPluginHarness {
    boot_with_config(stores, plugin, &[], app)
        .await
        .expect("boot site mount plugin")
}

pub async fn put_object(stores: &ObjectStoreClient, key: &str, bytes: &[u8]) {
    stores
        .put(&ObjectPath::from(key.to_owned()), bytes.to_vec())
        .await
        .expect("put object");
}

pub async fn put_site(
    stores: &ObjectStoreClient,
    prefix: &str,
    version: &str,
    files: &[(&str, &[u8])],
) {
    let mut manifest = BTreeMap::new();
    for (rel, bytes) in files {
        put_object(stores, &format!("{prefix}/{version}/{rel}"), bytes).await;
        manifest.insert((*rel).to_owned(), sha256_hex(bytes));
    }
    let manifest = serde_json::json!({ "files": manifest });
    put_object(
        stores,
        &format!("{prefix}/{version}/release.json"),
        &serde_json::to_vec(&manifest).expect("manifest json"),
    )
    .await;
}

pub async fn put_raw_manifest(
    stores: &ObjectStoreClient,
    prefix: &str,
    version: &str,
    body: &[u8],
) {
    put_object(stores, &format!("{prefix}/{version}/release.json"), body).await;
}

pub async fn send(
    http: &Router,
    method: Method,
    uri: &str,
    host: Option<&str>,
    headers: &[(&str, &str)],
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(host) = host {
        builder = builder.header("host", host);
    }
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let response = http
        .clone()
        .oneshot(builder.body(Body::empty()).expect("request"))
        .await
        .expect("response");
    let status = response.status();
    let headers = response.headers().clone();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("response body")
        .to_bytes()
        .to_vec();
    (status, headers, body)
}

pub fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_else(|| panic!("missing header {name}"))
}

pub fn error_code(body: &[u8]) -> String {
    let value: serde_json::Value = serde_json::from_slice(body).expect("json error body");
    value["error"].as_str().expect("error code").to_owned()
}
