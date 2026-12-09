//! `/metrics` 文本到 OTLP 的转换：counter 是单调 Sum，gauge 是 Gauge，histogram 保留桶界，summary 保留分位数，名字与标签不变。

use super::otlp::{request, Clock};
use crate::server::metrics::model::{parse_families as parse, MetricKind as Kind};
use opentelemetry_proto::tonic::common::v1::any_value;
use opentelemetry_proto::tonic::metrics::v1::{metric, number_data_point, Metric};

const TEXT: &str = r#"# HELP kxed_ready 1 when /readyz answers 200.
# TYPE kxed_ready gauge
kxed_ready 1
# HELP kxed_http_responses_total Responses by status class.
# TYPE kxed_http_responses_total counter
kxed_http_responses_total{class="2xx"} 7
kxed_http_responses_total{class="5xx"} 1
# TYPE kxed_task_duration_seconds histogram
kxed_task_duration_seconds_bucket{mode="normal",name="a \"b\"",le="0.5"} 2
kxed_task_duration_seconds_bucket{mode="normal",name="a \"b\"",le="1"} 5
kxed_task_duration_seconds_bucket{mode="normal",name="a \"b\"",le="+Inf"} 6
kxed_task_duration_seconds_sum{mode="normal",name="a \"b\""} 4.5
kxed_task_duration_seconds_count{mode="normal",name="a \"b\""} 6
# TYPE orders_query_seconds summary
orders_query_seconds{operation="select",quantile="0.5"} 0.01
orders_query_seconds{operation="select",quantile="0.95"} 0.2
orders_query_seconds_sum{operation="select"} 1.5
orders_query_seconds_count{operation="select"} 30
orders_untyped 3
"#;

fn metrics() -> Vec<Metric> {
    let clock = Clock {
        start_unix_nano: 1,
        now_unix_nano: 2,
    };
    let mut request = request("orders", "instance-a", None, "kxed", &parse(TEXT), clock);
    request
        .resource_metrics
        .remove(0)
        .scope_metrics
        .remove(0)
        .metrics
}

fn named<'a>(metrics: &'a [Metric], name: &str) -> &'a metric::Data {
    let metric = metrics.iter().find(|metric| metric.name == name);
    metric
        .and_then(|metric| metric.data.as_ref())
        .unwrap_or_else(|| panic!("{name} missing: {metrics:?}"))
}

fn label(
    attributes: &[opentelemetry_proto::tonic::common::v1::KeyValue],
    key: &str,
) -> Option<String> {
    let value = attributes.iter().find(|attribute| attribute.key == key)?;
    match value.value.as_ref()?.value.as_ref()? {
        any_value::Value::StringValue(text) => Some(text.clone()),
        _ => None,
    }
}

#[test]
fn otlp_bridge_parses_every_family_with_its_type_and_help() {
    let families = parse(TEXT);
    let kinds: Vec<_> = families
        .iter()
        .map(|family| (family.name.as_str(), family.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("kxed_ready", Kind::Gauge),
            ("kxed_http_responses_total", Kind::Counter),
            ("kxed_task_duration_seconds", Kind::Histogram),
            ("orders_query_seconds", Kind::Summary),
            ("orders_untyped", Kind::Untyped),
        ]
    );
    assert_eq!(families[0].help, "1 when /readyz answers 200.");
    assert_eq!(
        families[2].samples[0].labels[1],
        ("name".to_owned(), "a \"b\"".to_owned())
    );
}

#[test]
fn otlp_bridge_maps_counters_gauges_histograms_and_summaries() {
    let metrics = metrics();
    let metric::Data::Gauge(ready) = named(&metrics, "kxed_ready") else {
        panic!("kxed_ready is a Gauge");
    };
    assert_eq!(
        ready.data_points[0].value,
        Some(number_data_point::Value::AsDouble(1.0))
    );
    let metric::Data::Sum(responses) = named(&metrics, "kxed_http_responses_total") else {
        panic!("a counter is a Sum");
    };
    assert!(responses.is_monotonic);
    assert_eq!(responses.aggregation_temporality, 2, "cumulative");
    assert_eq!(
        label(&responses.data_points[1].attributes, "class").as_deref(),
        Some("5xx")
    );
    let metric::Data::Histogram(duration) = named(&metrics, "kxed_task_duration_seconds") else {
        panic!("a histogram stays a Histogram");
    };
    let point = &duration.data_points[0];
    assert_eq!(point.explicit_bounds, [0.5, 1.0]);
    assert_eq!(point.bucket_counts, [2, 3, 1]);
    assert_eq!((point.count, point.sum), (6, Some(4.5)));
    assert_eq!(label(&point.attributes, "le"), None);
    assert_eq!(label(&point.attributes, "name").as_deref(), Some("a \"b\""));
    let metric::Data::Summary(query) = named(&metrics, "orders_query_seconds") else {
        panic!("a summary stays a Summary");
    };
    let point = &query.data_points[0];
    assert_eq!((point.count, point.sum), (30, 1.5));
    let quantiles: Vec<_> = point
        .quantile_values
        .iter()
        .map(|value| (value.quantile, value.value))
        .collect();
    assert_eq!(quantiles, [(0.5, 0.01), (0.95, 0.2)]);
    assert!(matches!(
        named(&metrics, "orders_untyped"),
        metric::Data::Gauge(_)
    ));
}

#[test]
fn otlp_bridge_sets_non_empty_service_instance_id_on_resource() {
    let clock = Clock {
        start_unix_nano: 1,
        now_unix_nano: 2,
    };
    let instance_id = crate::telemetry::config::resolve_service_instance_id_from(None);
    assert!(!instance_id.is_empty());
    assert_eq!(
        instance_id,
        crate::telemetry::config::resolve_service_instance_id_from(None),
        "process-level service.instance.id must remain stable across exports"
    );
    let request = request("orders", &instance_id, None, "kxed", &parse(TEXT), clock);
    let resource = request.resource_metrics[0]
        .resource
        .as_ref()
        .expect("resource");
    assert_eq!(
        label(&resource.attributes, "service.name").as_deref(),
        Some("orders")
    );
    let emitted = label(&resource.attributes, "service.instance.id")
        .expect("service.instance.id must be present on OTLP Resource");
    assert_eq!(emitted, instance_id);
    assert!(!emitted.is_empty());

    assert_eq!(
        crate::telemetry::config::resolve_service_instance_id_from(Some(
            "deployment.environment=prod, service.instance.id = pod-orders-0 , region=us-east"
        )),
        "pod-orders-0"
    );
    assert_eq!(
        crate::telemetry::config::resolve_service_instance_id_from(Some("service.instance.id=  ")),
        instance_id
    );
}

#[test]
fn otlp_bridge_propagates_service_namespace_from_sdk_resource() {
    use opentelemetry_sdk::Resource;

    let clock = Clock {
        start_unix_nano: 1,
        now_unix_nano: 2,
    };

    let without_ns = Resource::builder_empty()
        .with_service_name("orders")
        .build();
    assert_eq!(
        crate::telemetry::export::extract_service_namespace(&without_ns),
        None
    );

    let with_ns = Resource::builder_empty()
        .with_service_name("orders")
        .with_attribute(opentelemetry::KeyValue::new(
            "service.namespace",
            "payments-prod",
        ))
        .build();
    let namespace = crate::telemetry::export::extract_service_namespace(&with_ns);
    assert_eq!(namespace.as_deref(), Some("payments-prod"));

    let emitted_with_ns = request(
        "orders",
        "instance-a",
        namespace.as_deref(),
        "kxed",
        &parse(TEXT),
        clock,
    );
    let attrs_with_ns = &emitted_with_ns.resource_metrics[0]
        .resource
        .as_ref()
        .expect("resource")
        .attributes;
    assert_eq!(
        label(attrs_with_ns, "service.namespace").as_deref(),
        Some("payments-prod")
    );

    let emitted_without_ns = request("orders", "instance-a", None, "kxed", &parse(TEXT), clock);
    let attrs_without_ns = &emitted_without_ns.resource_metrics[0]
        .resource
        .as_ref()
        .expect("resource")
        .attributes;
    assert_eq!(label(attrs_without_ns, "service.namespace"), None);
}
