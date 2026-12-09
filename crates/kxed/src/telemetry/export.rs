use super::config::{OtlpProtocol, TelemetrySettings};
use kxed_core::ExposeSecret;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_otlp::{Protocol, WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::trace::{Sampler, SdkTracer, SdkTracerProvider};
use opentelemetry_sdk::Resource;
use std::collections::HashMap;
use std::time::Duration;

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
const INSTRUMENTATION_SCOPE: &str = "kxed";

/// 持有导出线程；drop 时刷出 batch 并关闭 exporter，所以随 `LogGuard` 活到 `main` 结束。
pub(crate) struct Providers {
    tracer: Option<SdkTracerProvider>,
    meter: Option<SdkMeterProvider>,
    bridge: Option<super::bridge::MetricsBridge>,
    pub(super) logger: Option<SdkLoggerProvider>,
}

impl Drop for Providers {
    fn drop(&mut self) {
        drop(self.bridge.take());
        crate::server::metrics::uninstall_sink();
        if let Some(tracer) = self.tracer.take() {
            let _ = tracer.shutdown_with_timeout(SHUTDOWN_TIMEOUT);
        }
        if let Some(meter) = self.meter.take() {
            let _ = meter.shutdown_with_timeout(SHUTDOWN_TIMEOUT);
        }
        if let Some(logger) = self.logger.take() {
            let _ = logger.shutdown_with_timeout(SHUTDOWN_TIMEOUT);
        }
    }
}

fn logger_provider(
    settings: &TelemetrySettings,
    resource: &Resource,
) -> Result<Option<SdkLoggerProvider>, String> {
    if settings.logs.is_none() {
        return Ok(None);
    }
    let exporter = opentelemetry_otlp::LogExporter::builder()
        .with_http()
        .with_endpoint(format!("{}/v1/logs", settings.endpoint))
        .with_protocol(protocol(settings.protocol))
        .with_timeout(settings.timeout)
        .with_headers(headers(settings))
        .build()
        .map_err(|error| format!("OTLP log exporter cannot be built: {error}"))?;
    Ok(Some(
        SdkLoggerProvider::builder()
            .with_batch_exporter(exporter)
            .with_resource(resource.clone())
            .build(),
    ))
}

/// 构建 traces、metrics 与 logs 的 provider；metrics 的 instrument 在这里一次建好，请求热路径只读。
pub(crate) fn build(
    settings: &TelemetrySettings,
) -> Result<(Providers, Option<SdkTracer>), String> {
    let resource = Resource::builder()
        .with_service_name(settings.service_name.clone())
        .with_attribute(opentelemetry::KeyValue::new(
            "service.instance.id",
            settings.service_instance_id.clone(),
        ))
        .build();
    let tracer_provider = settings
        .traces
        .map(|ratio| -> Result<SdkTracerProvider, String> {
            let exporter = opentelemetry_otlp::SpanExporter::builder()
                .with_http()
                .with_endpoint(format!("{}/v1/traces", settings.endpoint))
                .with_protocol(protocol(settings.protocol))
                .with_timeout(settings.timeout)
                .with_headers(headers(settings))
                .build()
                .map_err(|error| format!("OTLP trace exporter cannot be built: {error}"))?;
            Ok(SdkTracerProvider::builder()
                .with_batch_exporter(exporter)
                .with_sampler(Sampler::ParentBased(Box::new(Sampler::TraceIdRatioBased(
                    ratio,
                ))))
                .with_resource(resource.clone())
                .build())
        })
        .transpose()?;
    let meter_provider = settings
        .metrics
        .map(|interval| -> Result<SdkMeterProvider, String> {
            let exporter = opentelemetry_otlp::MetricExporter::builder()
                .with_http()
                .with_endpoint(format!("{}/v1/metrics", settings.endpoint))
                .with_protocol(protocol(settings.protocol))
                .with_timeout(settings.timeout)
                .with_headers(headers(settings))
                .build()
                .map_err(|error| format!("OTLP metric exporter cannot be built: {error}"))?;
            let reader = PeriodicReader::builder(exporter)
                .with_interval(interval)
                .build();
            Ok(SdkMeterProvider::builder()
                .with_reader(reader)
                .with_resource(resource.clone())
                .build())
        })
        .transpose()?;
    if let Some(meter) = &meter_provider {
        use opentelemetry::metrics::MeterProvider as _;
        crate::server::metrics::install_sink(std::sync::Arc::new(
            super::otel_sink::OtelMetricSink::new(&meter.meter(INSTRUMENTATION_SCOPE)),
        ));
    }
    let service_namespace = extract_service_namespace(&resource);
    let bridge = settings
        .metrics
        .map(|interval| {
            super::bridge::MetricsBridge::start(settings, interval, service_namespace.clone())
        })
        .transpose()?;
    let tracer = tracer_provider
        .as_ref()
        .map(|provider| provider.tracer(INSTRUMENTATION_SCOPE));
    Ok((
        Providers {
            tracer: tracer_provider,
            meter: meter_provider,
            bridge,
            logger: logger_provider(settings, &resource)?,
        },
        tracer,
    ))
}

fn protocol(protocol: OtlpProtocol) -> Protocol {
    match protocol {
        OtlpProtocol::HttpProtobuf => Protocol::HttpBinary,
        OtlpProtocol::HttpJson => Protocol::HttpJson,
    }
}

fn headers(settings: &TelemetrySettings) -> HashMap<String, String> {
    settings
        .headers
        .iter()
        .map(|(name, value)| (name.clone(), value.expose_secret().to_owned()))
        .collect()
}

/// 从 SDK `Resource` 读取 `service.namespace`（如经 `OTEL_RESOURCE_ATTRIBUTES` 注入），供指标桥接对齐 Resource 属性。
pub(super) fn extract_service_namespace(resource: &Resource) -> Option<String> {
    resource
        .get(&opentelemetry::Key::from_static_str("service.namespace"))
        .map(|value| value.as_str().trim().to_owned())
        .filter(|value| !value.is_empty())
}
