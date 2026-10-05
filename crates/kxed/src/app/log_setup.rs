use super::App;
use crate::logging::{LogGuard, Logging};

/// `run`、`run_blocking` 与 `supervise` 入口在启动前安装的进程日志；`start` 不安装，测试与嵌入场景自行决定。
pub(crate) enum LogSetup {
    /// 按 `RUST_LOG` 与 `KXED_LOG_FORMAT`；进程已有全局 subscriber 时沿用它。
    FromEnv,
    Custom(Logging),
    Disabled,
}

impl App {
    /// 替换入口安装的默认日志设置。已有全局 subscriber 时启动失败，而不是静默丢掉这份设置。
    pub fn logging(mut self, logging: Logging) -> Self {
        self.logging = LogSetup::Custom(logging);
        self
    }

    /// 入口不安装 subscriber，由应用自己安装或不记录日志。
    pub fn without_logging(mut self) -> Self {
        self.logging = LogSetup::Disabled;
        self
    }

    pub(super) fn install_logging(&mut self) -> crate::Result<Option<LogGuard>> {
        match std::mem::replace(&mut self.logging, LogSetup::Disabled) {
            LogSetup::Disabled => Ok(None),
            LogSetup::FromEnv if tracing::dispatcher::has_been_set() => Ok(None),
            LogSetup::FromEnv => Ok(Some(Logging::from_env()?.init()?)),
            LogSetup::Custom(logging) => Ok(Some(logging.init()?)),
        }
    }
}
