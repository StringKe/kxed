//! `telemetry.otlp`：入站 traceparent 成为导出 span 的父节点，HTTP semconv 指标经 OTLP 导出，`/metrics` 不受影响。
//! 每个用例安装一次进程级 subscriber，只在 nextest 的单测试单进程模式下成立。

use crate::transport_limits::{http_get, transport_config};
use kxed::axum::body::Bytes;
use kxed::axum::extract::State;
use kxed::axum::http::{HeaderMap, Uri};
use kxed::logging::Logging;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use parking_lot::Mutex;
use std::net::SocketAddr;
use std::sync::Arc;

const TRACE_ID: &str = "4bf92f3577b34da6a3ce929d0e0e4736";
const PARENT_ID: &str = "00f067aa0ba902b7";

#[derive(Clone, Default)]
struct Received(Arc<Mutex<Vec<(String, String, Bytes)>>>);

impl Received {
    fn bodies(&self, path: &str) -> Vec<(String, Bytes)> {
        let received = self.0.lock();
        received
            .iter()
            .filter(|(seen, _, _)| seen == path)
            .map(|(_, content_type, body)| (content_type.clone(), body.clone()))
            .collect()
    }
}

async fn collector() -> (SocketAddr, Received) {
    let received = Received::default();
    let router = kxed::axum::Router::new()
        .fallback(|State(received): State<Received>, uri: Uri, headers: HeaderMap, body: Bytes| async move {
            let content_type = headers
                .get("content-type")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            received.0.lock().push((uri.path().to_owned(), content_type, body));
            "{}"
        })
        .with_state(received.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { kxed::axum::serve(listener, router).await });
    (addr, received)
}

fn install(collector: SocketAddr, protocol: &str) -> kxed::logging::LogGuard {
    let repository = ConfigLoader::testing()
        .with_override("telemetry.service_name", "kxed-otel-test")
        .unwrap()
        .with_override("telemetry.otlp.enabled", true)
        .unwrap()
        .with_override("telemetry.otlp.endpoint", format!("http://{collector}"))
        .unwrap()
        .with_override("telemetry.otlp.protocol", protocol)
        .unwrap()
        .load()
        .unwrap();
    Logging::new()
        .telemetry(&repository)
        .expect("telemetry settings")
        .init()
        .expect("install")
}

fn app() -> App {
    App::new().config(transport_config(&[])).routes(|router| {
        router.get("/orders/{id}", || async { "order" });
    })
}

/// LogGuard 析构时同步刷出 batch，collector 在同一 runtime 上，所以放到阻塞线程里析构。
async fn flush(guard: kxed::logging::LogGuard) {
    tokio::task::spawn_blocking(move || drop(guard))
        .await
        .unwrap();
}

fn spans(received: &Received) -> Vec<Value> {
    received
        .bodies("/v1/traces")
        .iter()
        .flat_map(|(_, body)| {
            let export: Value = kxed::serde_json::from_slice(body).expect("OTLP JSON");
            let mut spans = Vec::new();
            for resource in export["resourceSpans"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                for scope in resource["scopeSpans"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                {
                    spans.extend(scope["spans"].as_array().cloned().unwrap_or_default());
                }
            }
            spans
        })
        .collect()
}

fn attribute(span: &Value, key: &str) -> Option<String> {
    let value = span["attributes"]
        .as_array()?
        .iter()
        .find(|attribute| attribute["key"] == key)?["value"]
        .clone();
    ["stringValue", "intValue"]
        .iter()
        .find_map(|kind| match &value[kind] {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn inbound_traceparent_is_the_exported_parent_and_metrics_are_exported() {
    let (collector, received) = collector().await;
    let guard = install(collector, "http/json");
    let running = app().start().await.expect("start");
    let traceparent =
        format!("traceparent: 00-{TRACE_ID}-{PARENT_ID}-01\r\nx-request-id: lb-77\r\n");
    let response = http_get(running.http_addr(), "/orders/7", &traceparent).await;
    let metrics = http_get(running.http_addr(), "/metrics", "").await;
    running.shutdown().await.expect("shutdown");
    flush(guard).await;
    assert!(response.ends_with("order"), "{response}");
    assert!(metrics.contains("kxed_ready"), "{metrics}");
    let spans = spans(&received);
    let span = spans
        .iter()
        .find(|span| attribute(span, "request_id").as_deref() == Some("lb-77"))
        .unwrap_or_else(|| panic!("no exported span for the request: {spans:?}"));
    assert_eq!(span["traceId"], json!(TRACE_ID));
    assert_eq!(span["parentSpanId"], json!(PARENT_ID));
    assert_eq!(span["name"], json!("GET /orders/{id}"));
    assert_eq!(
        attribute(span, "http.response.status_code").as_deref(),
        Some("200")
    );
    let exported_metrics = received.bodies("/v1/metrics");
    assert!(
        exported_metrics.iter().any(|(_, body)| String::from_utf8_lossy(body).contains("http.server.request.duration")),
        "{exported_metrics:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_without_traceparent_logs_the_exported_trace_id() {
    let (collector, received) = collector().await;
    let guard = install(collector, "http/json");
    let running = app().start().await.expect("start");
    let response = http_get(
        running.http_addr(),
        "/orders/8",
        "x-request-id: fresh-8\r\n",
    )
    .await;
    running.shutdown().await.expect("shutdown");
    flush(guard).await;
    assert!(response.ends_with("order"), "{response}");
    let spans = spans(&received);
    let span = spans
        .iter()
        .find(|span| attribute(span, "request_id").as_deref() == Some("fresh-8"))
        .unwrap_or_else(|| panic!("no exported span for the request: {spans:?}"));
    let trace_id = span["traceId"].as_str().expect("trace id");
    assert_eq!(trace_id.len(), 32);
    assert_eq!(attribute(span, "trace_id").as_deref(), Some(trace_id));
    assert!(
        span["parentSpanId"].as_str().unwrap_or_default().is_empty(),
        "{span}"
    );
}

/// `/metrics` 的同一份文本经 OTLP 导出：HTTP semconv 两项之外的 `kxed_*` 与应用 `metrics::` 埋点都在，counter 是单调 Sum，
/// histogram 带桶界。guard 在停机前析构，导出线程退出前的最后一轮还能读到 runtime。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn otlp_exports_every_metric_family_of_the_metrics_endpoint() {
    let (collector, received) = collector().await;
    let guard = install(collector, "http/json");
    let running = App::new()
        .config(transport_config(&[]))
        .routes(|router| {
            router.get("/orders/{id}", || async {
                kxed::metrics::counter!("orders_viewed_total").increment(1);
                "order"
            });
        })
        .start()
        .await
        .expect("start");
    http_get(running.http_addr(), "/orders/10", "").await;
    flush(guard).await;
    running.shutdown().await.expect("shutdown");
    let metrics: Vec<Value> = received
        .bodies("/v1/metrics")
        .iter()
        .flat_map(|(_, body)| {
            let export: Value = kxed::serde_json::from_slice(body).expect("OTLP JSON");
            let mut metrics = Vec::new();
            for resource in export["resourceMetrics"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                for scope in resource["scopeMetrics"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                {
                    metrics.extend(scope["metrics"].as_array().cloned().unwrap_or_default());
                }
            }
            metrics
        })
        .collect();
    let named = |name: &str| {
        metrics
            .iter()
            .find(|metric| metric["name"] == name)
            .unwrap_or_else(|| panic!("{name} was not exported: {metrics:?}"))
            .clone()
    };
    assert!(named("kxed_ready")["gauge"]["dataPoints"].is_array());
    let viewed = named("orders_viewed_total");
    assert_eq!(viewed["sum"]["isMonotonic"], json!(true), "{viewed}");
    let latency = named("kxed_http_request_duration_seconds");
    let bounds = &latency["histogram"]["dataPoints"][0]["explicitBounds"];
    assert!(
        bounds.as_array().is_some_and(|bounds| !bounds.is_empty()),
        "{latency}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_protobuf_protocol_posts_binary_payloads() {
    let (collector, received) = collector().await;
    let guard = install(collector, "http/protobuf");
    let running = app().start().await.expect("start");
    http_get(running.http_addr(), "/orders/9", "").await;
    running.shutdown().await.expect("shutdown");
    flush(guard).await;
    let traces = received.bodies("/v1/traces");
    assert!(!traces.is_empty());
    for (content_type, body) in traces {
        assert_eq!(content_type, "application/x-protobuf");
        assert!(!body.is_empty());
    }
}
