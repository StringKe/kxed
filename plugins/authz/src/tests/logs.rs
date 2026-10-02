use super::support::{boot, config, harness, request, response, send, GUARD};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::routing::get;
use axum::Router;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<Fields>>>);

struct Visitor(Fields);

impl Visit for Visitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Logs {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_plugin_authz")
    }

    fn event(&self, event: &Event<'_>) {
        let mut visitor = Visitor(Fields::new());
        visitor
            .0
            .insert("level".into(), event.metadata().level().to_string());
        event.record(&mut visitor);
        self.0.lock().unwrap().push(visitor.0);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// 503 对外不带细节，运维必须能从日志看出是哪个 guard 的哪类故障。
#[tokio::test]
async fn unavailable_decisions_are_logged_with_guard_and_cause() {
    // 只有一个 Dispatch 时 tracing-core 按注册线程的默认 subscriber 缓存 callsite interest，
    // 并行测试先触发同一 callsite 会把它缓存成 never；多保留一个 Dispatch 让 interest 按全部 Dispatch 计算。
    let _second = tracing::Dispatch::new(Logs::default());
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    tracing::callsite::rebuild_interest_cache();
    let mut harness = boot(config()).await;
    for _ in 0..3 {
        let mut request = request(Method::GET, "/reports", Some(("3", None)));
        request
            .headers_mut()
            .insert(&GUARD, HeaderValue::from_static("admin"));
        let result = send(harness.http(), request).await;
        assert_eq!(response(result).await.0, StatusCode::SERVICE_UNAVAILABLE);
    }

    let events = logs.0.lock().unwrap().clone();
    let unavailable = events
        .iter()
        .filter(|fields| fields["message"] == "authorization unavailable")
        .collect::<Vec<_>>();
    // 故障期间日志不随请求量放大：同一 guard 在窗口内只写一条。
    let [event] = unavailable.as_slice() else {
        panic!("expected exactly one unavailable log for three failures: {events:?}");
    };
    assert_eq!(event["level"], "WARN");
    assert_eq!(event["guard"], "admin");
    assert_eq!(event["error"], "authorization grants are unavailable");
    assert_eq!(event["timed_out"], "false");
    assert_eq!(event["suppressed"], "0");
    harness.shutdown().await.unwrap();
}

/// 超过登记期限与来源返回错误对外同为 503，日志用 `timed_out` 区分慢依赖与故障依赖。
#[tokio::test]
async fn a_timed_out_guard_access_is_logged_as_timed_out() {
    let _second = tracing::Dispatch::new(Logs::default());
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    tracing::callsite::rebuild_interest_cache();
    let main = Router::new().route("/reports", get(|| async { "ok" }));
    let mut harness = harness(config())
        .config_override("auth.stateful.operation_timeout_seconds", 1)
        .boot_http(main, None)
        .await
        .unwrap();
    let mut hanging = request(Method::GET, "/reports", Some(("hang", None)));
    hanging
        .headers_mut()
        .insert(&GUARD, HeaderValue::from_static("admin"));
    let result = send(harness.http(), hanging).await;
    assert_eq!(response(result).await.0, StatusCode::SERVICE_UNAVAILABLE);

    let events = logs.0.lock().unwrap().clone();
    let event = events
        .iter()
        .find(|fields| fields["message"] == "authorization unavailable")
        .unwrap_or_else(|| panic!("missing unavailable log: {events:?}"));
    assert_eq!(event["guard"], "admin");
    assert_eq!(event["timed_out"], "true");
    assert!(event["elapsed"].starts_with('1'), "{event:?}");
    harness.shutdown().await.unwrap();
}
