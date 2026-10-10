use super::App;
use crate::logging::{LogGuard, Logging};

/// `run`、`supervise` 与 `run_command` 入口在启动前安装的进程日志；`start` 不安装，测试与嵌入场景自行决定。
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
        let logging = match &self.logging {
            LogSetup::Disabled => None,
            LogSetup::FromEnv if tracing::dispatcher::has_been_set() => None,
            LogSetup::FromEnv => Some(self.env_logging()?),
            LogSetup::Custom(logging) => Some(logging.clone()),
        };
        self.logging = LogSetup::Disabled;
        Ok(logging.map(Logging::init).transpose()?)
    }

    /// 预检报出入口安装日志时才会遇到的解析错误；`telemetry` 段已由 section 校验覆盖，这里不重复报。
    pub(super) fn logging_error(&self) -> Option<String> {
        let parsed = match &self.logging {
            LogSetup::FromEnv if !tracing::dispatcher::has_been_set() => {
                Logging::from_variables().map(drop)
            }
            LogSetup::Custom(logging) => logging.env_filter().map(drop),
            LogSetup::FromEnv | LogSetup::Disabled => Ok(()),
        };
        parsed.err().map(|error| error.to_string())
    }

    /// `telemetry` 与 App 读同一个 loader，`App::config` 换了配置目录时 OTLP 跟着换。
    fn env_logging(&self) -> crate::Result<Logging> {
        let logging = Logging::from_variables()?;
        #[cfg(feature = "otel")]
        let logging = logging.telemetry(&self.loader().load()?)?;
        Ok(logging)
    }
}

#[cfg(all(test, feature = "otel"))]
mod tests {
    use crate::App;
    use kxed_core::ConfigLoader;

    #[test]
    fn default_logging_reads_telemetry_through_the_loader_given_to_the_app() {
        let loader = ConfigLoader::testing()
            .with_override("telemetry.otlp.enabled", true)
            .unwrap()
            .with_override("telemetry.service_name", "orders")
            .unwrap();
        let logging = App::new().config(loader).env_logging().unwrap();
        assert!(format!("{logging:?}").contains("otlp: true"), "{logging:?}");
    }
}
