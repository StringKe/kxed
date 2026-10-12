use super::App;
use crate::logging::{LogFormat, LogGuard, Logging, LoggingError};
use tracing_subscriber::EnvFilter;

const FILTER_VARIABLE: &str = "RUST_LOG";
const FORMAT_VARIABLE: &str = "KXED_LOG_FORMAT";
/// `-v` 与 `-vv` 的过滤器，`serve` 与命令进程共用。
const VERBOSE_FILTER: &str = "info";
const VERY_VERBOSE_FILTER: &str = "debug";

/// `run` 与 `supervise` 入口在启动前安装的进程日志；`start` 不安装，测试与嵌入场景自行决定。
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

    /// `serve -v` 为 info、`-vv` 为 debug，与命令进程同一含义，盖过 `RUST_LOG` 与 `App::logging` 给的过滤器。
    pub(super) fn install_logging(&mut self) -> crate::Result<Option<LogGuard>> {
        let logging = match &self.logging {
            LogSetup::Disabled => None,
            LogSetup::FromEnv if tracing::dispatcher::has_been_set() => None,
            LogSetup::FromEnv => Some(self.env_logging()?),
            LogSetup::Custom(logging) => Some(logging.clone()),
        };
        let logging = logging.map(|logging| match self.log_verbosity {
            0 => logging,
            1 => logging.filter(VERBOSE_FILTER),
            _ => logging.filter(VERY_VERBOSE_FILTER),
        });
        self.logging = LogSetup::Disabled;
        Ok(logging.map(Logging::init).transpose()?)
    }

    /// 命令进程的 stdout 只放结果，日志写 stderr，`--json` 的输出因此能整体交给管道。缺省 `warn`，设了 `RUST_LOG` 时以它为准，
    /// `-v` 为 info、`-vv` 为 debug；`App::logging` 给的过滤器照常生效，`without_logging` 时不安装。命令进程短命，不导出 OTLP。
    pub(crate) fn install_command_logging(&mut self, verbose: u8) -> crate::Result<()> {
        let setup = std::mem::replace(&mut self.logging, LogSetup::Disabled);
        if matches!(setup, LogSetup::Disabled) {
            return Ok(());
        }
        let filter = match (&setup, verbose) {
            (_, 1) => EnvFilter::new(VERBOSE_FILTER),
            (_, 2..) => EnvFilter::new(VERY_VERBOSE_FILTER),
            (LogSetup::Custom(logging), _) => logging.env_filter()?,
            _ if is_set(FILTER_VARIABLE) => Logging::from_variables()?.env_filter()?,
            _ => EnvFilter::new("warn"),
        };
        if tracing::dispatcher::has_been_set() {
            return Ok(());
        }
        let format = match std::env::var(FORMAT_VARIABLE) {
            Ok(format) if !format.trim().is_empty() => format.parse()?,
            _ => LogFormat::Text,
        };
        let builder = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(std::io::stderr);
        let installed = match format {
            LogFormat::Json => builder.json().try_init(),
            _ => builder.try_init(),
        };
        installed.map_err(|_| LoggingError::AlreadyInstalled)?;
        Ok(())
    }

    /// 预检报出入口安装日志时才会遇到的解析错误；`telemetry` 段已由 section 校验覆盖，这里不重复报。
    pub(crate) fn logging_error(&self) -> Option<String> {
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

fn is_set(variable: &str) -> bool {
    std::env::var(variable).is_ok_and(|value| !value.trim().is_empty())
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
