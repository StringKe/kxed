use super::{build, install_hooks, mark_traces_installed, Providers, TelemetrySettings};
use crate::logging::{install_layers, parse_filter, BoxedLayer, LoggingError};
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use tracing_subscriber::filter::{filter_fn, FilterExt, LevelFilter};
use tracing_subscriber::Layer;

/// exporter 自身与 HTTP 客户端栈的 span 和日志不再导出：导出请求会产生新的 span 与日志，形成自激。
const EXCLUDED_TARGETS: [&str; 5] = ["opentelemetry", "hyper", "h2", "reqwest", "tower"];

/// `layers` 是已挂好过滤器的 stdout 输出与应用追加的 Layer，这里在其后接上 OTel trace 与日志导出。
pub(crate) fn install(
    settings: &TelemetrySettings,
    filter: &str,
    mut layers: Vec<BoxedLayer>,
) -> Result<Providers, LoggingError> {
    let (providers, tracer) = build(settings).map_err(LoggingError::Exporter)?;
    let traced = tracer.is_some();
    if let Some(tracer) = tracer {
        layers.push(
            tracing_opentelemetry::layer()
                .with_tracer(tracer)
                .with_filter(parse_filter(filter)?.and(filter_fn(exported)))
                .boxed(),
        );
    }
    if let (Some(level), Some(logger)) = (settings.logs, providers.logger.as_ref()) {
        layers.push(
            OpenTelemetryTracingBridge::new(logger)
                .with_filter(LevelFilter::from_level(level).and(filter_fn(exported)))
                .boxed(),
        );
    }
    install_layers(layers)?;
    if traced {
        mark_traces_installed();
        install_hooks();
    }
    Ok(providers)
}

fn exported(metadata: &tracing::Metadata<'_>) -> bool {
    let target = metadata.target();
    !EXCLUDED_TARGETS.iter().any(|excluded| {
        target
            .strip_prefix(excluded)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
    })
}
