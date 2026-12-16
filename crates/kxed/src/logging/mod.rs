//! 进程日志的默认安装入口。框架只写 `tracing` 事件，没有 subscriber 时 warn 与 error 全部丢失；
//! 应用也可以不调用这里，自行安装 subscriber。

mod error;
mod file;
mod layers;
mod panic_hook;
mod textfile;

pub use error::LoggingError;
pub use file::LogRotation;
use file::{FileOutput, DEFAULT_MAX_FILES};
pub(crate) use layers::{filtered_layers, install_layers, parse_filter, BoxedLayer};
pub use panic_hook::{
    install_panic_hook, install_tracing_panic_hook, PanicHookGuard, PanicHookOptions, PanicReport,
};
use std::path::PathBuf;
use std::str::FromStr;
pub use textfile::{
    render_prometheus_text, PrometheusMetric, PrometheusMetricKind, PrometheusSample,
    PrometheusTextfile,
};
use tracing_appender::non_blocking::{ErrorCounter, NonBlocking, NonBlockingBuilder, WorkerGuard};
use tracing_subscriber::{EnvFilter, Layer, Registry};

/// [`Logging::layer`] 接受 `Layer<Registry>`；自写 Layer 时从这里取 trait 与 `Context`，不必另加依赖。
pub use tracing_subscriber;

const DEFAULT_FILTER: &str = "info";
/// stdout 落在慢盘或阻塞的日志驱动上时写入线程跟不上就丢新行，不阻塞 tokio worker；
/// tracing-appender 默认 128000 行的缓冲在慢盘下会长期占内存。
const DEFAULT_BUFFERED_LINES: usize = 8192;
const FILTER_VARIABLE: &str = "RUST_LOG";
const FORMAT_VARIABLE: &str = "KXED_LOG_FORMAT";

/// 按 `RUST_LOG`（默认 `info`）与 `KXED_LOG_FORMAT`（`text` 或 `json`，默认 `text`）安装全局 subscriber。
/// 返回的 guard 要活到 `main` 结束，drop 时刷出缓冲。
pub fn init() -> Result<LogGuard, LoggingError> {
    Logging::from_env()?.init()
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LogFormat {
    #[default]
    Text,
    Json,
}

impl FromStr for LogFormat {
    type Err = LoggingError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            other => Err(LoggingError::InvalidFormat(other.to_owned())),
        }
    }
}

pub struct Logging {
    filter: String,
    format: LogFormat,
    buffered_lines: usize,
    file: Option<FileOutput>,
    max_files: usize,
    layers: Vec<BoxedLayer>,
    #[cfg(feature = "otel")]
    telemetry: Option<crate::telemetry::TelemetrySettings>,
}

impl Default for Logging {
    fn default() -> Self {
        Self {
            filter: DEFAULT_FILTER.to_owned(),
            format: LogFormat::Text,
            buffered_lines: DEFAULT_BUFFERED_LINES,
            file: None,
            max_files: DEFAULT_MAX_FILES,
            layers: Vec::new(),
            #[cfg(feature = "otel")]
            telemetry: None,
        }
    }
}

impl std::fmt::Debug for Logging {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut debug = formatter.debug_struct("Logging");
        debug
            .field("filter", &self.filter)
            .field("format", &self.format)
            .field("buffered_lines", &self.buffered_lines)
            .field("file", &self.file)
            .field("max_files", &self.max_files)
            .field("layers", &self.layers.len());
        #[cfg(feature = "otel")]
        debug.field("otlp", &self.telemetry.is_some());
        debug.finish()
    }
}

impl Logging {
    /// 不读环境变量与配置的默认值：`info`、`text`、8192 行缓冲，不导出 OTLP。
    pub fn new() -> Self {
        Self::default()
    }

    /// 在默认值之上读取 `RUST_LOG` 与 `KXED_LOG_FORMAT`；空值视为未设置，非法值报错而不是静默回退。
    /// `otel` 构建另按 `ConfigLoader::new()` 读取 `telemetry` 配置段；`App` 入口则使用 `App::config` 指定的 loader。
    pub fn from_env() -> Result<Self, LoggingError> {
        let logging = Self::from_variables()?;
        #[cfg(feature = "otel")]
        let logging = logging.telemetry(
            &kxed_core::ConfigLoader::new()
                .load()
                .map_err(LoggingError::Config)?,
        )?;
        Ok(logging)
    }

    pub(crate) fn from_variables() -> Result<Self, LoggingError> {
        Self::from_values(variable(FILTER_VARIABLE)?, variable(FORMAT_VARIABLE)?)
    }

    fn from_values(filter: Option<String>, format: Option<String>) -> Result<Self, LoggingError> {
        let mut logging = Self::new();
        if let Some(filter) = filter {
            logging.filter = filter;
        }
        if let Some(format) = format {
            logging.format = format.parse()?;
        }
        logging.env_filter()?;
        Ok(logging)
    }

    /// 只解析不安装，配置预检据此在启动前报出非法的过滤器。
    pub(crate) fn env_filter(&self) -> Result<EnvFilter, LoggingError> {
        parse_filter(&self.filter)
    }

    /// 按给定配置的 `telemetry` 段决定是否导出 OTLP traces 与 HTTP 指标。
    #[cfg(feature = "otel")]
    #[cfg_attr(docsrs, doc(cfg(feature = "otel")))]
    pub fn telemetry(
        mut self,
        repository: &kxed_core::ConfigRepository,
    ) -> Result<Self, LoggingError> {
        self.telemetry = repository
            .config::<crate::telemetry::TelemetryConfig>()
            .and_then(|section| section.settings())
            .map_err(LoggingError::Config)?;
        Ok(self)
    }

    pub fn filter(mut self, directives: impl Into<String>) -> Self {
        self.filter = directives.into();
        self
    }

    pub fn format(mut self, format: LogFormat) -> Self {
        self.format = format;
        self
    }

    pub fn buffered_lines(mut self, lines: usize) -> Self {
        self.buffered_lines = lines;
        self
    }

    /// 日志输出到 `directory` 下按 `rotation` 滚动的文件（替代 stdout）；目录不存在时自动创建，无法创建或写入时 [`Logging::init`] 返回错误。
    pub fn file(mut self, directory: impl Into<PathBuf>, rotation: LogRotation) -> Self {
        self.file = Some(FileOutput {
            directory: directory.into(),
            rotation,
        });
        self
    }

    /// [`Logging::file`] 保留的文件份数（含正在写的一份），缺省 7，更早的在启动与滚动时删除；为 0 时 [`Logging::init`] 返回错误。
    pub fn max_files(mut self, files: usize) -> Self {
        self.max_files = files;
        self
    }

    /// 在 stdout 输出之外追加一层，例如 `sentry_tracing::layer()` 或自写的计数 Layer；可多次调用。
    /// 追加的 Layer 与 stdout 用同一个过滤器，丢行计数与 OTel 导出照常。
    pub fn layer<L>(mut self, layer: L) -> Self
    where
        L: Layer<Registry> + Send + Sync + 'static,
    {
        self.layers.push(Box::new(layer));
        self
    }

    pub(crate) fn into_filter_and_layers(self) -> (String, Vec<BoxedLayer>) {
        (self.filter, self.layers)
    }

    /// 文件与 stdout 共用同一个 lossy 写入线程，丢行计数口径不变。
    fn writer(&self) -> Result<(NonBlocking, WorkerGuard), LoggingError> {
        let builder = NonBlockingBuilder::default()
            .lossy(true)
            .buffered_lines_limit(self.buffered_lines);
        Ok(match &self.file {
            None => builder.finish(std::io::stdout()),
            Some(file) => builder.finish(file.appender(self.max_files)?),
        })
    }

    /// 写 stdout 或 [`Logging::file`] 给的文件，非阻塞，缓冲满时丢新行并计入 [`LogGuard::line_drop_total`]；
    /// `inspect` feature 下同时装上 `kxed::plugins::inspect::layer()`。
    pub fn init(self) -> Result<LogGuard, LoggingError> {
        self.env_filter()?;
        let (writer, worker) = self.writer()?;
        let counter = LogDropCounter(writer.error_counter());
        #[cfg_attr(
            not(any(feature = "inspect", feature = "debug-bar")),
            allow(unused_mut)
        )]
        let mut layers = filtered_layers(&self.filter, self.format, writer, self.layers)?;
        // 请求记录层带自己的过滤器，不受上面的日志过滤器约束；没有 `InspectPlugin` 在记录时它挡下全部事件。
        #[cfg(feature = "inspect")]
        layers.push(Box::new(kxed_plugins::inspect::layer()));
        // 调试条采集层带自己的过滤器；`DebugBarPlugin` 未开启或请求未受权时在过滤器内直接拦截。
        #[cfg(feature = "debug-bar")]
        layers.push(Box::new(kxed_plugins::debug_bar::layer()));
        #[cfg(feature = "otel")]
        if let Some(settings) = &self.telemetry {
            let telemetry = crate::telemetry::install(settings, &self.filter, layers)?;
            record_installed(counter.clone());
            return Ok(LogGuard {
                _telemetry: Some(telemetry),
                _worker: worker,
                counter,
            });
        }
        install_layers(layers)?;
        record_installed(counter.clone());
        Ok(LogGuard {
            #[cfg(feature = "otel")]
            _telemetry: None,
            _worker: worker,
            counter,
        })
    }
}

/// 持有后台写入线程与 OTLP 导出；drop 时先刷出 trace 与指标再刷出日志缓冲，所以要活到 `main` 结束。
#[must_use = "dropping the guard stops the log writer"]
pub struct LogGuard {
    #[cfg(feature = "otel")]
    _telemetry: Option<crate::telemetry::Providers>,
    _worker: WorkerGuard,
    counter: LogDropCounter,
}

impl LogGuard {
    pub fn line_drop_total(&self) -> u64 {
        self.counter.line_drop_total()
    }

    /// 供 metrics 渲染等不持有 guard 的地方读取丢行数。
    pub fn drop_counter(&self) -> LogDropCounter {
        self.counter.clone()
    }
}

#[derive(Clone, Debug)]
pub struct LogDropCounter(pub(crate) ErrorCounter);

impl LogDropCounter {
    pub fn line_drop_total(&self) -> u64 {
        u64::try_from(self.0.dropped_lines()).unwrap_or(u64::MAX)
    }
}

/// 全局 subscriber 每进程只能装一次，所以 `/metrics` 从这里读丢行数，不经 App 传递 guard。
static INSTALLED: parking_lot::RwLock<Option<LogDropCounter>> = parking_lot::RwLock::new(None);

pub(crate) fn record_installed(counter: LogDropCounter) {
    *INSTALLED.write() = Some(counter);
}

/// 本进程经 [`Logging::init`] 安装的 stdout 或文件 writer 的丢行计数；应用自装 subscriber 时为 `None`。
pub(crate) fn installed_drop_counter() -> Option<LogDropCounter> {
    INSTALLED.read().clone()
}

fn variable(name: &'static str) -> Result<Option<String>, LoggingError> {
    match std::env::var_os(name) {
        None => Ok(None),
        Some(value) => match value.into_string() {
            Ok(value) if value.trim().is_empty() => Ok(None),
            Ok(value) => Ok(Some(value)),
            Err(_) => Err(LoggingError::NonUnicodeEnvironment(name)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{LogFormat, Logging};

    #[test]
    fn invalid_variables_fail_while_parsing_before_any_subscriber_is_installed() {
        let format = Logging::from_values(None, Some("jsonl".to_owned())).unwrap_err();
        assert!(
            format.to_string().contains("KXED_LOG_FORMAT \"jsonl\""),
            "{format}"
        );
        let filter = Logging::from_values(Some("kxed=[".to_owned()), None).unwrap_err();
        assert!(
            filter.to_string().starts_with("log filter is invalid"),
            "{filter}"
        );
        let parsed =
            Logging::from_values(Some("warn".to_owned()), Some("json".to_owned())).unwrap();
        assert_eq!(
            (parsed.filter.as_str(), parsed.format),
            ("warn", LogFormat::Json)
        );
    }
}
