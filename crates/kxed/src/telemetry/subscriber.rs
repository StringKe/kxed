use super::{build, install_hooks, mark_traces_installed, Providers, TelemetrySettings};
use crate::logging::{LogFormat, LoggingError};
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use tracing_appender::non_blocking::NonBlocking;
use tracing_subscriber::filter::{filter_fn, EnvFilter, FilterExt, LevelFilter};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Layer, Registry};

/// exporter 自身与 HTTP 客户端栈的 span 和日志不再导出：导出请求会产生新的 span 与日志，形成自激。
const EXCLUDED_TARGETS: [&str; 5] = ["opentelemetry", "hyper", "h2", "reqwest", "tower"];

pub(crate) fn install(
    settings: &TelemetrySettings,
    filter: &str,
    format: LogFormat,
    writer: NonBlocking,
) -> Result<Providers, LoggingError> {
    let env_filter = || {
        EnvFilter::builder()
            .parse(filter)
            .map_err(|source| LoggingError::InvalidFilter { source })
    };
    let fmt = tracing_subscriber::fmt::layer().with_writer(writer);
    let fmt: Box<dyn Layer<Registry> + Send + Sync> = match format {
        LogFormat::Json => fmt.json().with_filter(env_filter()?).boxed(),
        _ => fmt.with_filter(env_filter()?).boxed(),
    };
    let (providers, tracer) = build(settings).map_err(LoggingError::Exporter)?;
    let mut layers = vec![fmt];
    let traced = tracer.is_some();
    if let Some(tracer) = tracer {
        layers.push(
            tracing_opentelemetry::layer()
                .with_tracer(tracer)
                .with_filter(env_filter()?.and(filter_fn(exported)))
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
    tracing_subscriber::registry()
        .with(layers)
        .try_init()
        .map_err(|_| LoggingError::AlreadyInstalled)?;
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
