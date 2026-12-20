//! CloudFront KeyValueStore 批量原子更新（`UpdateKeys`）与 stale ETag 自动重试用例。

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use kxed_plugins::aws_sigv4::AwsCredentials;
use kxed_plugins::cloudfront::{CloudFrontErrorKind, CloudFrontKvsClient};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const KVS_ARN: &str = "arn:aws:cloudfront::123456789012:key-value-store/store-1";

#[derive(Default)]
struct KvsMockState {
    items: BTreeMap<String, String>,
    version: u32,
    bump_etag_before_post: u32,
    reject_next_post_with: Option<(StatusCode, &'static str, &'static str)>,
    requests: Vec<(String, String, HashMap<String, String>, String)>,
}

type SharedKvs = Arc<Mutex<KvsMockState>>;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct UpdateReq {
    #[serde(default)]
    puts: Vec<PutReq>,
    #[serde(default)]
    deletes: Vec<DeleteReq>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PutReq {
    key: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DeleteReq {
    key: String,
}

fn total_size(items: &BTreeMap<String, String>) -> u64 {
    items.iter().map(|(k, v)| (k.len() + v.len()) as u64).sum()
}

fn record(state: &SharedKvs, method: &str, path: &str, headers: &HeaderMap, body: &str) {
    let headers = headers
        .iter()
        .map(|(k, v)| (k.as_str().to_owned(), v.to_str().unwrap_or("").to_owned()))
        .collect();
    state.lock().unwrap().requests.push((
        method.to_owned(),
        path.to_owned(),
        headers,
        body.to_owned(),
    ));
}

async fn describe(
    State(state): State<SharedKvs>,
    Path(arn): Path<String>,
    headers: HeaderMap,
) -> Response {
    record(
        &state,
        "GET",
        &format!("/key-value-stores/{arn}"),
        &headers,
        "",
    );
    let mut guard = state.lock().unwrap();
    let etag = format!("E{}", guard.version);
    let body = serde_json::json!({
        "ItemCount": guard.items.len(),
        "TotalSizeInBytes": total_size(&guard.items),
        "Status": "READY",
    })
    .to_string();
    if guard.bump_etag_before_post > 0 {
        guard.bump_etag_before_post -= 1;
        guard.version += 1;
    }
    (
        StatusCode::OK,
        [
            ("etag", etag),
            ("content-type", "application/json".to_owned()),
        ],
        body,
    )
        .into_response()
}

async fn update_keys(
    State(state): State<SharedKvs>,
    Path(arn): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let body_str = String::from_utf8_lossy(&body).into_owned();
    record(
        &state,
        "POST",
        &format!("/key-value-stores/{arn}/keys"),
        &headers,
        &body_str,
    );
    let mut guard = state.lock().unwrap();
    if let Some((status, error_type, message)) = guard.reject_next_post_with.take() {
        return (
            status,
            [
                ("x-amzn-errortype", error_type.to_owned()),
                ("x-amzn-requestid", "req-kvs-reject".to_owned()),
                ("content-type", "application/json".to_owned()),
            ],
            serde_json::json!({ "Message": message }).to_string(),
        )
            .into_response();
    }
    let expected = format!("E{}", guard.version);
    if headers.get("if-match").and_then(|v| v.to_str().ok()) != Some(expected.as_str()) {
        return (
            StatusCode::PRECONDITION_FAILED,
            [
                (
                    "x-amzn-errortype",
                    "ConflictException:http://internal.amazon.com/coral/com.amazonaws.cloudfront.kvs/"
                        .to_owned(),
                ),
                ("x-amzn-requestid", "req-kvs-conflict".to_owned()),
                ("content-type", "application/json".to_owned()),
            ],
            serde_json::json!({ "Message": "ETag mismatch" }).to_string(),
        )
            .into_response();
    }
    let req: UpdateReq = serde_json::from_str(&body_str).unwrap();
    for item in req.puts {
        guard.items.insert(item.key, item.value);
    }
    for item in req.deletes {
        guard.items.remove(&item.key);
    }
    guard.version += 1;
    let etag = format!("E{}", guard.version);
    let resp_body = serde_json::json!({
        "ItemCount": guard.items.len(),
        "TotalSizeInBytes": total_size(&guard.items),
    })
    .to_string();
    (
        StatusCode::OK,
        [
            ("etag", etag),
            ("content-type", "application/json".to_owned()),
        ],
        resp_body,
    )
        .into_response()
}

async fn start_kvs(initial: &[(&str, &str)]) -> (CloudFrontKvsClient, SharedKvs) {
    let mut items = BTreeMap::new();
    for &(k, v) in initial {
        items.insert(k.to_owned(), v.to_owned());
    }
    let state: SharedKvs = Arc::new(Mutex::new(KvsMockState {
        items,
        version: 1,
        ..Default::default()
    }));
    let app = Router::new()
        .route("/key-value-stores/{arn}", get(describe))
        .route(
            "/key-value-stores/{arn}/keys",
            axum::routing::post(update_keys),
        )
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let client = CloudFrontKvsClient::new(AwsCredentials::new("AKIDEXAMPLE", "secret"))
        .unwrap()
        .with_endpoint(format!("http://{addr}"))
        .with_retry_base(Duration::from_millis(5));
    (client, state)
}

#[tokio::test]
async fn update_keys_latest_applies_multi_put_and_delete_atomically() {
    let (client, state) = start_kvs(&[
        ("route:old.example.com", "r0"),
        ("route:keep.example.com", "r1"),
        ("route:swap.example.com", "r1"),
    ])
    .await;

    let desc = client
        .update_keys_latest(
            KVS_ARN,
            &[
                ("route:new.example.com", "r2"),
                ("route:swap.example.com", "r2"),
            ],
            &["route:old.example.com"],
        )
        .await
        .unwrap();

    assert_eq!(desc.etag.0, "E2");
    assert_eq!(desc.item_count, 3);

    let guard = state.lock().unwrap();
    assert_eq!(guard.items.get("route:old.example.com"), None);
    assert_eq!(
        guard
            .items
            .get("route:keep.example.com")
            .map(String::as_str),
        Some("r1")
    );
    assert_eq!(
        guard
            .items
            .get("route:swap.example.com")
            .map(String::as_str),
        Some("r2")
    );
    assert_eq!(
        guard.items.get("route:new.example.com").map(String::as_str),
        Some("r2")
    );
    assert_eq!(desc.total_size_in_bytes, total_size(&guard.items));

    let posts: Vec<_> = guard.requests.iter().filter(|r| r.0 == "POST").collect();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].2["if-match"], "E1");
    assert_eq!(posts[0].2["content-type"], "application/json");
    assert!(posts[0].2["authorization"].starts_with("AWS4-ECDSA-P256-SHA256 "));
    let body: serde_json::Value = serde_json::from_str(&posts[0].3).unwrap();
    assert_eq!(body["Puts"].as_array().unwrap().len(), 2);
    assert_eq!(body["Deletes"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn update_keys_latest_handles_empty_puts_empty_deletes_and_both_empty() {
    let (client, state) = start_kvs(&[("k1", "v1")]).await;

    let desc_puts = client
        .update_keys_latest(KVS_ARN, &[("k2", "v2")], &[])
        .await
        .unwrap();
    assert_eq!(desc_puts.etag.0, "E2");
    assert_eq!(desc_puts.item_count, 2);

    let desc_deletes = client
        .update_keys_latest(KVS_ARN, &[], &["k1"])
        .await
        .unwrap();
    assert_eq!(desc_deletes.etag.0, "E3");
    assert_eq!(desc_deletes.item_count, 1);

    let posts_before_noop = state
        .lock()
        .unwrap()
        .requests
        .iter()
        .filter(|r| r.0 == "POST")
        .count();
    let desc_noop = client.update_keys_latest(KVS_ARN, &[], &[]).await.unwrap();
    assert_eq!(desc_noop.etag.0, "E3");
    assert_eq!(desc_noop.item_count, 1);
    assert_eq!(desc_noop.status.as_deref(), Some("READY"));

    let guard = state.lock().unwrap();
    let posts: Vec<_> = guard.requests.iter().filter(|r| r.0 == "POST").collect();
    assert_eq!(posts.len(), posts_before_noop);
    assert_eq!(posts.len(), 2);
    let put_only_body: serde_json::Value = serde_json::from_str(&posts[0].3).unwrap();
    assert!(put_only_body.get("Puts").is_some());
    assert!(put_only_body.get("Deletes").is_none());
    let delete_only_body: serde_json::Value = serde_json::from_str(&posts[1].3).unwrap();
    assert!(delete_only_body.get("Puts").is_none());
    assert!(delete_only_body.get("Deletes").is_some());
}

#[tokio::test]
async fn update_keys_latest_retries_on_stale_etag_until_success() {
    let (client, state) = start_kvs(&[("k1", "v1")]).await;
    state.lock().unwrap().bump_etag_before_post = 3;

    let desc = client
        .update_keys_latest(KVS_ARN, &[("k2", "v2")], &["k1"])
        .await
        .unwrap();
    assert_eq!(desc.etag.0, "E5");
    assert_eq!(desc.item_count, 1);

    let guard = state.lock().unwrap();
    let posts: Vec<_> = guard.requests.iter().filter(|r| r.0 == "POST").collect();
    assert_eq!(posts.len(), 4);
    assert_eq!(posts[0].2["if-match"], "E1");
    assert_eq!(posts[1].2["if-match"], "E2");
    assert_eq!(posts[2].2["if-match"], "E3");
    assert_eq!(posts[3].2["if-match"], "E4");
    assert_eq!(guard.items.get("k1"), None);
    assert_eq!(guard.items.get("k2").map(String::as_str), Some("v2"));
}

#[tokio::test]
async fn update_keys_latest_returns_conflict_after_exhausting_stale_etag_retries() {
    let (client, state) = start_kvs(&[("k1", "v1")]).await;
    state.lock().unwrap().bump_etag_before_post = 10;

    let error = client
        .update_keys_latest(KVS_ARN, &[("k2", "v2")], &[])
        .await
        .unwrap_err();
    assert_eq!(error.kind(), CloudFrontErrorKind::Conflict);
    assert!(error.is_stale_etag());
    assert_eq!(error.aws_code(), Some("ConflictException"));

    let guard = state.lock().unwrap();
    let posts: Vec<_> = guard.requests.iter().filter(|r| r.0 == "POST").collect();
    assert_eq!(posts.len(), 6, "1 initial attempt + 5 stale-ETag retries");
}

#[tokio::test]
async fn update_keys_latest_does_not_retry_non_stale_errors() {
    let (client, state) = start_kvs(&[]).await;
    state.lock().unwrap().reject_next_post_with = Some((
        StatusCode::BAD_REQUEST,
        "ValidationException",
        "key too long",
    ));

    let error = client
        .update_keys_latest(KVS_ARN, &[("bad", "v")], &[])
        .await
        .unwrap_err();
    assert_eq!(error.kind(), CloudFrontErrorKind::Invalid);
    assert!(!error.is_stale_etag());
    assert_eq!(error.aws_code(), Some("ValidationException"));

    let guard = state.lock().unwrap();
    let posts: Vec<_> = guard.requests.iter().filter(|r| r.0 == "POST").collect();
    assert_eq!(posts.len(), 1);
}
