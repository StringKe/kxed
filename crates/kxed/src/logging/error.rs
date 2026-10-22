use super::FORMAT_VARIABLE;
use tracing_subscriber::filter::ParseError;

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
    Config(kxed_core::ConfigError),
    /// OTLP exporter 无法构建。
    Exporter(String),
    /// [`Logging::file`](super::Logging::file) 的目录建不出或写不进，或保留份数为 0。
    File(String),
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
            Self::Exporter(error) | Self::File(error) => formatter.write_str(error),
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
