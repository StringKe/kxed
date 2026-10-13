use super::{LogFormat, LoggingError};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer, Registry};

/// 装进全局 subscriber 的一层；fmt 输出、应用追加的 Layer 与 OTel 导出都按这个类型组合。
pub(crate) type BoxedLayer = Box<dyn Layer<Registry> + Send + Sync + 'static>;

/// fmt 输出在前、应用追加的 Layer 在后，每层各挂一份同样指令的过滤器：OTel 层另有自己的过滤，不能用全局过滤器。
pub(crate) fn filtered_layers<W>(
    directives: &str,
    format: LogFormat,
    writer: W,
    extra: Vec<BoxedLayer>,
) -> Result<Vec<BoxedLayer>, LoggingError>
where
    W: for<'writer> MakeWriter<'writer> + Send + Sync + 'static,
{
    let filter = || parse_filter(directives);
    let fmt = tracing_subscriber::fmt::layer().with_writer(writer);
    let fmt: BoxedLayer = match format {
        LogFormat::Json => fmt.json().with_filter(filter()?).boxed(),
        LogFormat::Text => fmt.with_filter(filter()?).boxed(),
    };
    let mut layers = Vec::with_capacity(extra.len() + 1);
    layers.push(fmt);
    for layer in extra {
        layers.push(layer.with_filter(filter()?).boxed());
    }
    Ok(layers)
}

pub(crate) fn install_layers(layers: Vec<BoxedLayer>) -> Result<(), LoggingError> {
    tracing_subscriber::registry()
        .with(layers)
        .try_init()
        .map_err(|_| LoggingError::AlreadyInstalled)
}

pub(crate) fn parse_filter(directives: &str) -> Result<EnvFilter, LoggingError> {
    EnvFilter::builder()
        .parse(directives)
        .map_err(|source| LoggingError::InvalidFilter { source })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tracing_subscriber::layer::Context;

    struct Counting(Arc<AtomicUsize>);

    impl<S: tracing::Subscriber> Layer<S> for Counting {
        fn on_event(&self, _: &tracing::Event<'_>, _: Context<'_, S>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// 追加的 Layer 与 stdout 用同一份过滤指令：低于指令级别的事件两边都看不到。
    #[test]
    fn added_layers_share_the_output_filter() {
        let seen = Arc::new(AtomicUsize::new(0));
        let extra: Vec<BoxedLayer> = vec![Box::new(Counting(seen.clone()))];
        let layers =
            filtered_layers("warn", LogFormat::Json, std::io::sink, extra).expect("layers");
        assert_eq!(layers.len(), 2);
        let subscriber = tracing_subscriber::registry().with(layers);
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!("filtered out");
            tracing::warn!("kept");
        });
        assert_eq!(seen.load(Ordering::SeqCst), 1);
        let invalid = filtered_layers("kxed=[", LogFormat::Text, std::io::sink, Vec::new());
        assert!(matches!(invalid, Err(LoggingError::InvalidFilter { .. })));
    }
}
