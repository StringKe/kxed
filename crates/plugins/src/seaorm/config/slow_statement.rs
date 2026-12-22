use serde::Deserialize;

/// 慢语句日志的级别，日志 target 是 `sqlx::query`。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SlowStatementLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl SlowStatementLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

impl From<SlowStatementLevel> for log::LevelFilter {
    fn from(level: SlowStatementLevel) -> Self {
        match level {
            SlowStatementLevel::Trace => Self::Trace,
            SlowStatementLevel::Debug => Self::Debug,
            SlowStatementLevel::Info => Self::Info,
            SlowStatementLevel::Warn => Self::Warn,
            SlowStatementLevel::Error => Self::Error,
        }
    }
}
