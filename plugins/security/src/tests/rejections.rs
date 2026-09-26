use super::support::{repository, secured};
use axum::body::{Body, Bytes};
use axum::extract::ws::WebSocketUpgrade;
use axum::http::header::{CONNECTION, CONTENT_LENGTH, ORIGIN, UPGRADE};
use axum::http::{Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use metrics::{Counter, Gauge, Histogram, Key, KeyName, Metadata, Recorder, SharedString, Unit};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

#[derive(Default)]
struct RejectRecorder(Mutex<BTreeMap<String, Arc<AtomicU64>>>);

impl Recorder for RejectRecorder {
    fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn register_counter(&self, key: &Key, _: &Metadata<'_>) -> Counter {
        let labels = key
            .labels()
            .map(|label| format!("{}={}", label.key(), label.value()))
            .collect::<Vec<_>>()
            .join(",");
        let series = format!("{}{{{labels}}}", key.name());
        Counter::from_arc(self.0.lock().unwrap().entry(series).or_default().clone())
    }

    fn register_gauge(&self, _: &Key, _: &Metadata<'_>) -> Gauge {
        Gauge::noop()
    }

    fn register_histogram(&self, _: &Key, _: &Metadata<'_>) -> Histogram {
        Histogram::noop()
    }
}

// local recorder 只对当前线程生效；current-thread runtime 让 plugin 的计数都在本线程发生，
// 并行用例之间互不串数。
fn rejections(scenario: impl Future<Output = ()>) -> BTreeMap<String, u64> {
    let recorder = RejectRecorder::default();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    metrics::with_local_recorder(&recorder, || runtime.block_on(scenario));
    let series = recorder.0.lock().unwrap();
    series
        .iter()
        .map(|(name, value)| (name.clone(), value.load(Ordering::Relaxed)))
        .collect()
}

fn only(reason: &str) -> BTreeMap<String, u64> {
    BTreeMap::from([(format!("kxed_security_reject_total{{reason={reason}}}"), 1)])
}

async fn expect_status(
    overrides: &[(&str, Value)],
    routes: Router,
    request: Request<Body>,
    status: StatusCode,
) {
    let mut app = secured(repository(overrides), routes, None).await;
    let response = app.http.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), status);
    app.manager.shutdown().await.unwrap();
}

fn get_root() -> Request<Body> {
    Request::builder().uri("/").body(Body::empty()).unwrap()
}

fn ok_routes() -> Router {
    Router::new().route("/", get(|| async { "ok" }))
}

#[test]
fn rate_limit_rejections_are_counted() {
    let counts = rejections(async {
        let overrides = [
            ("security.rate_limit.requests_per_second", json!(1)),
            ("security.rate_limit.burst", json!(1)),
        ];
        let mut app = secured(repository(&overrides), ok_routes(), None).await;
        let first = app.http.clone().oneshot(get_root()).await.unwrap();
        assert_eq!(first.status(), StatusCode::OK);
        let limited = app.http.clone().oneshot(get_root()).await.unwrap();
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
        app.manager.shutdown().await.unwrap();
    });
    assert_eq!(counts, only("rate_limit"));
}

#[test]
fn body_limit_rejections_are_counted() {
    let counts = rejections(async {
        let routes = Router::new().route("/", post(|_: Bytes| async { "accepted" }));
        let oversized = Request::builder()
            .method(Method::POST)
            .uri("/")
            .header(CONTENT_LENGTH, "5")
            .body(Body::from("12345"))
            .unwrap();
        expect_status(
            &[("security.body_limit_bytes", json!(4))],
            routes,
            oversized,
            StatusCode::PAYLOAD_TOO_LARGE,
        )
        .await;
    });
    assert_eq!(counts, only("body_limit"));
}

#[test]
fn handler_timeouts_are_counted() {
    let counts = rejections(async {
        let routes = Router::new().route(
            "/",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                "late"
            }),
        );
        expect_status(
            &[("security.request_timeout_ms", json!(1))],
            routes,
            get_root(),
            StatusCode::SERVICE_UNAVAILABLE,
        )
        .await;
    });
    assert_eq!(counts, only("timeout"));
}

#[test]
fn unusable_forwarded_headers_are_counted() {
    let counts = rejections(async {
        let overrides = [("security.trusted_proxy.policy", json!("forwarded_headers"))];
        expect_status(
            &overrides,
            ok_routes(),
            get_root(),
            StatusCode::SERVICE_UNAVAILABLE,
        )
        .await;
    });
    assert_eq!(counts, only("forwarded_header"));
}

#[test]
fn cross_origin_websocket_upgrades_are_counted() {
    let counts = rejections(async {
        let overrides = [
            (
                "security.cors.allow_origins",
                json!(["https://client.example"]),
            ),
            ("security.cors.enforce_websocket_origin", json!(true)),
        ];
        let websocket = Router::new().route(
            "/ws",
            get(|upgrade: WebSocketUpgrade| async move { upgrade.on_upgrade(|_| async {}) }),
        );
        let mut app = secured(repository(&overrides), Router::new(), Some(websocket)).await;
        let upgrade = Request::builder()
            .uri("/ws")
            .header(CONNECTION, "upgrade")
            .header(UPGRADE, "websocket")
            .header(ORIGIN, "https://evil.example")
            .body(Body::empty())
            .unwrap();
        let response = app
            .websocket
            .take()
            .unwrap()
            .oneshot(upgrade)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        app.manager.shutdown().await.unwrap();
    });
    assert_eq!(counts, only("websocket_origin"));
}
