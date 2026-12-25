//! OpenTelemetry `MetricSink` 实现：挂入统一指标采集槽 `runtime::metrics::sink`，
//! 自动承接 OTel semantic conventions 的 HTTP 指标，不再由请求上下文双写。

use crate::server::metrics::MetricSink;
use kxed_core::http::{Method, StatusCode};
use opentelemetry::KeyValue;
use opentelemetry::metrics::{Histogram, Meter, UpDownCounter};
use std::time::Duration;

const DURATION_BUCKETS: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
];

pub(super) struct OtelMetricSink {
    duration: Histogram<f64>,
    active: UpDownCounter<i64>,
}

impl OtelMetricSink {
    pub(super) fn new(meter: &Meter) -> Self {
        Self {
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
        }
    }
}

impl MetricSink for OtelMetricSink {
    fn on_http_request_started(&self, method: &Method) {
        self.active.add(1, &[method_attribute(method)]);
    }

    fn on_http_request_finished(&self, method: &Method) {
        self.active.add(-1, &[method_attribute(method)]);
    }

    fn on_http_request_duration(
        &self,
        method: &Method,
        route: &str,
        status: StatusCode,
        elapsed: Duration,
    ) {
        self.duration.record(
            elapsed.as_secs_f64(),
            &[
                method_attribute(method),
                KeyValue::new("http.route", route.to_owned()),
                KeyValue::new("http.response.status_code", i64::from(status.as_u16())),
            ],
        );
    }
}

fn method_attribute(method: &Method) -> KeyValue {
    KeyValue::new("http.request.method", method.as_str().to_owned())
}
