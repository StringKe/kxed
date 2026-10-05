//! 进程日志的默认安装入口。框架只写 `tracing` 事件，没有 subscriber 时 warn 与 error 全部丢失；
//! 应用也可以不调用这里，自行安装 subscriber。

use std::str::FromStr;
use tracing_appender::non_blocking::{ErrorCounter, NonBlockingBuilder, WorkerGuard};
use tracing_subscriber::filter::ParseError;
use tracing_subscriber::EnvFilter;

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

#[derive(Clone)]
pub struct Logging {
    filter: String,
    format: LogFormat,
    buffered_lines: usize,
    #[cfg(feature = "otel")]
    telemetry: Option<crate::telemetry::TelemetrySettings>,
}

impl Default for Logging {
    fn default() -> Self {
        Self {
            filter: DEFAULT_FILTER.to_owned(),
            format: LogFormat::Text,
            buffered_lines: DEFAULT_BUFFERED_LINES,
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
            .field("buffered_lines", &self.buffered_lines);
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
    /// `otel` 构建另按 `ConfigLoader::new()` 读取 `telemetry` 配置段。
    pub fn from_env() -> Result<Self, LoggingError> {
        let mut logging = Self::new();
        if let Some(filter) = variable(FILTER_VARIABLE)? {
            logging.filter = filter;
        }
        if let Some(format) = variable(FORMAT_VARIABLE)? {
            logging.format = format.parse()?;
        }
        #[cfg(feature = "otel")]
        {
            let repository = crate::ConfigLoader::new()
                .load()
                .map_err(LoggingError::Config)?;
            logging = logging.telemetry(&repository)?;
        }
        Ok(logging)
    }

    /// 按给定配置的 `telemetry` 段决定是否导出 OTLP traces 与 HTTP 指标。
    #[cfg(feature = "otel")]
    #[cfg_attr(docsrs, doc(cfg(feature = "otel")))]
    pub fn telemetry(mut self, repository: &crate::ConfigRepository) -> Result<Self, LoggingError> {
        self.telemetry = repository
            .section::<crate::telemetry::TelemetrySection>()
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

    /// 写 stdout，非阻塞，缓冲满时丢新行并计入 [`LogGuard::dropped_lines`]。
    pub fn init(self) -> Result<LogGuard, LoggingError> {
        let filter = EnvFilter::builder()
            .parse(&self.filter)
            .map_err(|source| LoggingError::InvalidFilter { source })?;
        let (writer, worker) = NonBlockingBuilder::default()
            .lossy(true)
            .buffered_lines_limit(self.buffered_lines)
            .finish(std::io::stdout());
        let counter = LogDropCounter(writer.error_counter());
        #[cfg(feature = "otel")]
        if let Some(settings) = &self.telemetry {
            let telemetry = crate::telemetry::install(settings, &self.filter, self.format, writer)?;
            return Ok(LogGuard {
                _telemetry: Some(telemetry),
                _worker: worker,
                counter,
            });
        }
        let builder = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(writer);
        let installed = match self.format {
            LogFormat::Text => builder.try_init(),
            LogFormat::Json => builder.json().try_init(),
        };
        installed.map_err(|_| LoggingError::AlreadyInstalled)?;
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
    pub fn dropped_lines(&self) -> usize {
        self.counter.dropped_lines()
    }

    /// 供 metrics 渲染等不持有 guard 的地方读取丢行数。
    pub fn drop_counter(&self) -> LogDropCounter {
        self.counter.clone()
    }
}

#[derive(Clone, Debug)]
pub struct LogDropCounter(ErrorCounter);

impl LogDropCounter {
    pub fn dropped_lines(&self) -> usize {
        self.0.dropped_lines()
    }
}

#[non_exhaustive]
#[derive(Debug)]
pub enum LoggingError {
    InvalidFilter {
        source: ParseError,
    },
    InvalidFormat(String),
    NonUnicodeEnvironment(&'static str),
    AlreadyInstalled,
    /// `telemetry` 配置段无法加载或校验失败。
    Config(crate::ConfigError),
    /// OTLP exporter 无法构建。
    Exporter(String),
}

impl std::fmt::Display for LoggingError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidFilter { source } => write!(formatter, "log filter is invalid: {source}"),
            Self::InvalidFormat(format) => write!(
                formatter,
                "{FORMAT_VARIABLE} {format:?} is invalid; expected \"text\" or \"json\""
            ),
            Self::NonUnicodeEnvironment(name) => write!(
                formatter,
                "environment variable {name} must contain valid UTF-8"
            ),
            Self::AlreadyInstalled => {
                formatter.write_str("a global tracing subscriber is already installed")
            }
            Self::Config(error) => write!(formatter, "telemetry configuration is invalid: {error}"),
            Self::Exporter(error) => formatter.write_str(error),
        }
    }
}

impl std::error::Error for LoggingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidFilter { source } => Some(source),
            Self::Config(error) => Some(error),
            _ => None,
        }
    }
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
