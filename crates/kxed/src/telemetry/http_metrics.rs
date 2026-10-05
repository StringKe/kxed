//! OTel semantic conventions 的 HTTP server 指标。`metrics` crate 的全局 recorder 已被 Prometheus
//! 占用，这里直接用 OTel Meter 记录；未启用导出时每次调用只读一次空指针。

use arc_swap::ArcSwapOption;
use opentelemetry::metrics::{Histogram, Meter, UpDownCounter};
use opentelemetry::KeyValue;
use std::sync::Arc;
use std::time::Duration;

const DURATION_BUCKETS: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
];

struct HttpInstruments {
    duration: Histogram<f64>,
    active: UpDownCounter<i64>,
}

static INSTRUMENTS: ArcSwapOption<HttpInstruments> = ArcSwapOption::const_empty();

pub(super) fn install(meter: &Meter) {
    INSTRUMENTS.store(Some(Arc::new(HttpInstruments {
        duration: meter
            .f64_histogram("http.server.request.duration")
            .with_unit("s")
            .with_description("Duration of HTTP server requests.")
            .with_boundaries(DURATION_BUCKETS.to_vec())
            .build(),
        active: meter
            .i64_up_down_counter("http.server.active_requests")
            .with_unit("{request}")
            .with_description("Number of active HTTP server requests.")
            .build(),
    })));
}

pub(super) fn uninstall() {
    INSTRUMENTS.store(None);
}

/// 返回是否计入了在途数，调用方据此在结束时对称地减回。
pub(crate) fn request_started(method: &axum::http::Method) -> bool {
    let instruments = INSTRUMENTS.load();
    let Some(instruments) = instruments.as_ref() else {
        return false;
    };
    instruments.active.add(1, &[method_attribute(method)]);
    true
}

pub(crate) fn request_finished(method: &axum::http::Method) {
    if let Some(instruments) = INSTRUMENTS.load().as_ref() {
        instruments.active.add(-1, &[method_attribute(method)]);
    }
}

pub(crate) fn record_duration(
    method: &axum::http::Method,
    route: &str,
    status: axum::http::StatusCode,
    elapsed: Duration,
) {
    if let Some(instruments) = INSTRUMENTS.load().as_ref() {
        instruments.duration.record(
            elapsed.as_secs_f64(),
            &[
                method_attribute(method),
                KeyValue::new("http.route", route.to_owned()),
                KeyValue::new("http.response.status_code", i64::from(status.as_u16())),
            ],
        );
    }
}

fn method_attribute(method: &axum::http::Method) -> KeyValue {
    KeyValue::new("http.request.method", method.as_str().to_owned())
}
