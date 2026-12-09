//! family 到 OTLP 的映射：counter 为单调 cumulative Sum，gauge 与无类型为 Gauge，histogram 保留桶界，summary 保留分位数；
//! 名字、标签与 HELP 原样写入，单位留空。

use crate::server::metrics::model::{
    MetricFamily as Family, MetricKind as Kind, MetricSample as Sample,
};
use opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsServiceRequest;
use opentelemetry_proto::tonic::common::v1::{any_value, AnyValue, InstrumentationScope, KeyValue};
use opentelemetry_proto::tonic::metrics::v1::{
    metric, number_data_point, summary_data_point, AggregationTemporality, Gauge, Histogram,
    HistogramDataPoint, Metric, NumberDataPoint, ResourceMetrics, ScopeMetrics, Sum, Summary,
    SummaryDataPoint,
};
use opentelemetry_proto::tonic::resource::v1::Resource;
use std::collections::BTreeMap;

/// 一轮导出的时间口径：cumulative 的起点是桥接开始的时刻，`now` 是这次读数的时刻。
#[derive(Clone, Copy)]
pub(super) struct Clock {
    pub(super) start_unix_nano: u64,
    pub(super) now_unix_nano: u64,
}

pub(super) fn request(
    service_name: &str,
    service_instance_id: &str,
    service_namespace: Option<&str>,
    scope: &str,
    families: &[Family],
    clock: Clock,
) -> ExportMetricsServiceRequest {
    let metrics = families
        .iter()
        .filter(|family| !family.samples.is_empty())
        .map(|family| Metric {
            name: family.name.clone(),
            description: family.help.clone(),
            data: Some(data(family, clock)),
            ..Metric::default()
        })
        .collect();
    let mut resource_attributes = vec![
        attribute("service.name", service_name),
        attribute("service.instance.id", service_instance_id),
    ];
    if let Some(namespace) = service_namespace.map(str::trim).filter(|ns| !ns.is_empty()) {
        resource_attributes.push(attribute("service.namespace", namespace));
    }
    ExportMetricsServiceRequest {
        resource_metrics: vec![ResourceMetrics {
            resource: Some(Resource {
                attributes: resource_attributes,
                ..Resource::default()
            }),
            scope_metrics: vec![ScopeMetrics {
                scope: Some(InstrumentationScope {
                    name: scope.to_owned(),
                    ..InstrumentationScope::default()
                }),
                metrics,
                ..ScopeMetrics::default()
            }],
            ..ResourceMetrics::default()
        }],
    }
}

fn data(family: &Family, clock: Clock) -> metric::Data {
    let cumulative = AggregationTemporality::Cumulative as i32;
    match family.kind {
        Kind::Counter => metric::Data::Sum(Sum {
            data_points: numbers(family, clock),
            aggregation_temporality: cumulative,
            is_monotonic: true,
        }),
        Kind::Gauge | Kind::Untyped => metric::Data::Gauge(Gauge {
            data_points: numbers(family, clock),
        }),
        Kind::Histogram => metric::Data::Histogram(Histogram {
            data_points: histogram_points(family, clock),
            aggregation_temporality: cumulative,
        }),
        Kind::Summary => metric::Data::Summary(Summary {
            data_points: summary_points(family, clock),
        }),
    }
}

fn numbers(family: &Family, clock: Clock) -> Vec<NumberDataPoint> {
    family
        .samples
        .iter()
        .map(|sample| NumberDataPoint {
            attributes: attributes(&sample.labels),
            start_time_unix_nano: clock.start_unix_nano,
            time_unix_nano: clock.now_unix_nano,
            value: Some(number_data_point::Value::AsDouble(sample.value)),
            ..NumberDataPoint::default()
        })
        .collect()
}

/// 同一组标签（去掉 `le` 或 `quantile`）的 bucket、`_sum`、`_count` 合成一个数据点。
#[derive(Default)]
struct Series {
    labels: Vec<(String, String)>,
    points: Vec<(f64, f64)>,
    sum: f64,
    count: Option<f64>,
}

fn series(family: &Family, special: &str) -> Vec<Series> {
    let mut grouped: BTreeMap<Vec<(String, String)>, Series> = BTreeMap::new();
    for Sample {
        suffix,
        labels,
        value,
    } in &family.samples
    {
        let mut key = labels.clone();
        let mark = key
            .iter()
            .position(|(name, _)| name == special)
            .map(|at| key.remove(at).1);
        let entry = grouped.entry(key.clone()).or_insert_with(|| Series {
            labels: key,
            ..Series::default()
        });
        match (*suffix, mark) {
            ("_sum", _) => entry.sum = *value,
            ("_count", _) => entry.count = Some(*value),
            (_, Some(mark)) => {
                if let Ok(bound) = mark.parse::<f64>() {
                    entry.points.push((bound, *value));
                }
            }
            _ => {}
        }
    }
    grouped.into_values().collect()
}

fn histogram_points(family: &Family, clock: Clock) -> Vec<HistogramDataPoint> {
    series(family, "le")
        .into_iter()
        .map(|mut series| {
            series
                .points
                .sort_by(|left, right| left.0.total_cmp(&right.0));
            let mut previous = 0.0;
            let mut bucket_counts = Vec::with_capacity(series.points.len());
            for (_, cumulative) in &series.points {
                bucket_counts.push(count(cumulative - previous));
                previous = *cumulative;
            }
            let mut explicit_bounds: Vec<f64> =
                series.points.iter().map(|(bound, _)| *bound).collect();
            if explicit_bounds
                .last()
                .is_some_and(|bound| bound.is_infinite())
            {
                explicit_bounds.pop();
            } else {
                bucket_counts.push(0);
            }
            HistogramDataPoint {
                attributes: attributes(&series.labels),
                start_time_unix_nano: clock.start_unix_nano,
                time_unix_nano: clock.now_unix_nano,
                count: count(series.count.unwrap_or(previous)),
                sum: Some(series.sum),
                bucket_counts,
                explicit_bounds,
                ..HistogramDataPoint::default()
            }
        })
        .collect()
}

fn summary_points(family: &Family, clock: Clock) -> Vec<SummaryDataPoint> {
    series(family, "quantile")
        .into_iter()
        .map(|series| SummaryDataPoint {
            attributes: attributes(&series.labels),
            start_time_unix_nano: clock.start_unix_nano,
            time_unix_nano: clock.now_unix_nano,
            count: count(series.count.unwrap_or_default()),
            sum: series.sum,
            quantile_values: series
                .points
                .iter()
                .map(|(quantile, value)| summary_data_point::ValueAtQuantile {
                    quantile: *quantile,
                    value: *value,
                })
                .collect(),
            ..SummaryDataPoint::default()
        })
        .collect()
}

/// Prometheus 文本里的计数是浮点数，负值与 NaN 按 0 处理。
fn count(value: f64) -> u64 {
    if value.is_finite() && value > 0.0 {
        value.round() as u64
    } else {
        0
    }
}

fn attributes(labels: &[(String, String)]) -> Vec<KeyValue> {
    labels
        .iter()
        .map(|(name, value)| attribute(name, value))
        .collect()
}

fn attribute(name: &str, value: &str) -> KeyValue {
    KeyValue {
        key: name.to_owned(),
        value: Some(AnyValue {
            value: Some(any_value::Value::StringValue(value.to_owned())),
        }),
        ..KeyValue::default()
    }
}
